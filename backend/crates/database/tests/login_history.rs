//! Cài đặt > Lịch sử đăng nhập/đăng xuất. Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. The events of the test are moved to a second of their own, weeks
//! ago, so that logins of tests running alongside do not count.

use chrono::{Duration, DurationRound, Utc};
use database::{
    login_history::{self, Kind},
    staff::{self, AddStaff, GroupRef, Role},
};

fn unique(tag: &str) -> String {
    format!(
        "it-{tag}-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default() % 1_000_000_000_000
    )
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn sign_ins_outs_and_refusals_newest_first() {
    let pool = database::testing::pool().await.expect("test database");
    let name = unique("lh");
    let AddStaff::Added(id) = staff::add(&pool, &name, "Trần Lệ Mai Anh", "hash", GroupRef::BuiltIn(Role::Agent))
        .await
        .unwrap()
    else {
        panic!("added")
    };
    let ghost = unique("ghost");
    let agent = Some("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    staff::record_login(&pool, &ghost, None, Some("1.2.3.4"), agent, "wrong")
        .await
        .unwrap();
    staff::record_login(&pool, &name, Some(id), Some("42.118.188.225"), agent, "ok")
        .await
        .unwrap();
    staff::record_login(&pool, &name, Some(id), Some("42.118.188.225"), agent, "hours")
        .await
        .unwrap();
    staff::record_login(&pool, &name, Some(id), None, None, "logout")
        .await
        .unwrap();

    // A second of their own, 40 days ago, in the order they were recorded.
    let at = (Utc::now() - Duration::days(40) - Duration::seconds(i64::from(rand_second())))
        .duration_trunc(Duration::seconds(1))
        .unwrap();
    sqlx::query(
        "UPDATE login_events SET created_at = $1 + (id - (SELECT min(id) FROM login_events WHERE username IN ($2, $3)))
                                                     * interval '1 millisecond'
         WHERE username IN ($2, $3)",
    )
    .bind(at)
    .bind(&name)
    .bind(&ghost)
    .execute(&pool)
    .await
    .unwrap();
    let to = at + Duration::seconds(1);

    let all = login_history::list(&pool, at, to, None, 0, 50).await.unwrap();
    assert_eq!(all.total, 4);
    let shown: Vec<_> = all
        .items
        .iter()
        .map(|e| (e.result.as_str(), e.display_name.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("logout", Some("Trần Lệ Mai Anh")),
            ("hours", Some("Trần Lệ Mai Anh")),
            ("ok", Some("Trần Lệ Mai Anh")),
            ("wrong", None),
        ]
    );
    assert_eq!(
        (all.items[2].ip.as_deref(), all.items[2].user_agent.as_deref()),
        (Some("42.118.188.225"), agent)
    );
    assert_eq!(all.items[3].username, ghost);

    let kinds = |k| {
        let pool = pool.clone();
        async move {
            let r = login_history::list(&pool, at, to, Some(k), 0, 50).await.unwrap();
            (r.total, r.items.into_iter().map(|e| e.result).collect::<Vec<_>>())
        }
    };
    assert_eq!(kinds(Kind::Login).await, (1, vec!["ok".to_string()]));
    assert_eq!(kinds(Kind::Logout).await, (1, vec!["logout".to_string()]));
    assert_eq!(
        kinds(Kind::Refused).await,
        (2, vec!["hours".to_string(), "wrong".to_string()])
    );

    // A page: the total stays the count of all.
    let page = login_history::list(&pool, at, to, None, 1, 2).await.unwrap();
    assert_eq!(page.total, 4);
    assert_eq!(
        page.items.iter().map(|e| e.result.as_str()).collect::<Vec<_>>(),
        ["hours", "ok"]
    );
}

/// 0..86400 from the clock: tests of other runs land on other seconds.
fn rand_second() -> u32 {
    (Utc::now().timestamp_subsec_nanos() / 1000) % 86_400
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn a_wrong_password_recorded_without_the_account_still_shows_its_name() {
    let pool = database::testing::pool().await.expect("test database");
    let name = unique("old");
    let AddStaff::Added(_) = staff::add(&pool, &name, "Phạm Nhật Duy", "hash", GroupRef::BuiltIn(Role::Agent))
        .await
        .unwrap()
    else {
        panic!("added")
    };
    staff::record_login(&pool, &name, None, None, None, "wrong")
        .await
        .unwrap();
    let at = (Utc::now() - Duration::days(30) - Duration::seconds(i64::from(rand_second())))
        .duration_trunc(Duration::seconds(1))
        .unwrap();
    sqlx::query("UPDATE login_events SET created_at = $1 WHERE username = $2")
        .bind(at)
        .bind(&name)
        .execute(&pool)
        .await
        .unwrap();
    let r = login_history::list(&pool, at, at + Duration::seconds(1), Some(Kind::Refused), 0, 50)
        .await
        .unwrap();
    let mine: Vec<_> = r.items.iter().filter(|e| e.username == name).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].display_name.as_deref(), Some("Phạm Nhật Duy"));
}
