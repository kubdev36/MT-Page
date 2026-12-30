//! Staff and sessions (ADR-027). Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::Utc;
use database::staff::{self, AddStaff, GroupRef, Role};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!(
        "it-{tag}-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default() % 1_000_000_000_000
    )
}

fn token(n: u8) -> Vec<u8> {
    vec![n; 32].into_iter().chain(unique("t").into_bytes()).collect()
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_session_ends_with_logout_lock_or_new_password() {
    let pool = pool().await;
    let name = unique("nv");
    let AddStaff::Added(id) = staff::add(&pool, &name, "Thu Hà", "hash-1", GroupRef::BuiltIn(Role::Agent))
        .await
        .unwrap()
    else {
        panic!("added")
    };
    assert!(matches!(
        staff::add(&pool, &name, "Again", "hash-2", GroupRef::BuiltIn(Role::Agent))
            .await
            .unwrap(),
        AddStaff::UsernameTaken
    ));
    let creds = staff::credentials(&pool, &name).await.unwrap().unwrap();
    assert_eq!(
        (creds.id, creds.password_hash.as_deref(), creds.locked),
        (id, Some("hash-1"), false)
    );
    assert!(staff::credentials(&pool, &unique("nobody")).await.unwrap().is_none());

    // Logout ends only that session.
    let (a, b) = (token(1), token(2));
    staff::create_session(&pool, id, &a, Some("1.2.3.4"), Some("test"))
        .await
        .unwrap();
    staff::create_session(&pool, id, &b, Some("1.2.3.4"), None)
        .await
        .unwrap();
    let s = staff::session(&pool, &a).await.unwrap().expect("session");
    assert_eq!((s.staff.id, s.staff.display_name.as_str()), (id, "Thu Hà"));
    assert_eq!(staff::end_session(&pool, &a).await.unwrap(), Some((id, name.clone())));
    assert_eq!(staff::end_session(&pool, &a).await.unwrap(), None);
    assert!(staff::session(&pool, &a).await.unwrap().is_none());
    assert!(staff::session(&pool, &b).await.unwrap().is_some());

    // Locking ends all of them, and none works while locked.
    assert_eq!(staff::set_locked(&pool, &name, true).await.unwrap(), Some(id));
    assert!(staff::session(&pool, &b).await.unwrap().is_none());
    assert!(staff::credentials(&pool, &name).await.unwrap().unwrap().locked);
    let c = token(3);
    staff::create_session(&pool, id, &c, Some("1.2.3.4"), None)
        .await
        .unwrap();
    assert!(staff::session(&pool, &c).await.unwrap().is_none(), "locked");
    staff::set_locked(&pool, &name, false).await.unwrap();
    assert!(
        staff::session(&pool, &c).await.unwrap().is_some(),
        "unlocked: a session made while locked was never handed out by the API"
    );

    // A new password ends them too.
    assert!(staff::set_password(&pool, &name, "hash-3").await.unwrap());
    assert!(staff::session(&pool, &c).await.unwrap().is_none());
    assert!(!staff::set_password(&pool, &unique("nobody"), "x").await.unwrap());

    // An old session is not used any more, and the next login clears it away.
    let d = token(4);
    staff::create_session(&pool, id, &d, Some("1.2.3.4"), None)
        .await
        .unwrap();
    sqlx::query("UPDATE staff_sessions SET last_seen_at = now() - interval '13 hours' WHERE token_hash = $1")
        .bind(&d)
        .execute(&pool)
        .await
        .unwrap();
    assert!(staff::session(&pool, &d).await.unwrap().is_none(), "idle");
    staff::create_session(&pool, id, &token(5), Some("1.2.3.4"), None)
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM staff_sessions WHERE token_hash = $1")
        .bind(&d)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
    // Not left on the staff page of the dev database.
    assert!(matches!(
        staff::delete(&pool, &name).await.unwrap(),
        staff::StaffUpdate::Done
    ));
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn wrong_passwords_are_counted_by_name_and_by_address() {
    let pool = pool().await;
    let (name, ip) = (unique("guess"), unique("ip"));
    for _ in 0..3 {
        staff::record_login(&pool, &name, None, Some(&ip), None, "wrong")
            .await
            .unwrap();
    }
    staff::record_login(&pool, &unique("other"), None, Some(&ip), None, "wrong")
        .await
        .unwrap();
    staff::record_login(&pool, &name, None, Some(&ip), None, "ok")
        .await
        .unwrap();
    // Address not known (through Next): counted by name only.
    staff::record_login(&pool, &name, None, None, None, "wrong")
        .await
        .unwrap();
    let failures = |by_user, by_user_and_ip, by_ip| staff::Failures {
        by_user,
        by_user_and_ip,
        by_ip,
    };
    // 3 of the 4 from this address; the 4th from this address is for another username.
    assert_eq!(
        staff::recent_failures(&pool, &name, Some(&ip), 15).await.unwrap(),
        failures(4, 3, 4)
    );
    assert_eq!(
        staff::recent_failures(&pool, &name, Some(&unique("ip")), 15)
            .await
            .unwrap(),
        failures(4, 0, 0)
    );
    assert_eq!(
        staff::recent_failures(&pool, &name, None, 15).await.unwrap(),
        failures(4, 0, 0)
    );
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn old_login_attempts_and_ended_sessions_are_deleted() {
    let pool = pool().await;
    let (old, new) = (unique("old"), unique("new"));
    staff::record_login(&pool, &old, None, None, None, "wrong")
        .await
        .unwrap();
    staff::record_login(&pool, &new, None, None, None, "wrong")
        .await
        .unwrap();
    sqlx::query("UPDATE login_events SET created_at = now() - interval '91 days' WHERE username = $1")
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
    let name = unique("idle");
    let AddStaff::Added(id) = staff::add(&pool, &name, "Idle", "hash", GroupRef::BuiltIn(Role::Agent))
        .await
        .unwrap()
    else {
        panic!("added")
    };
    let idle = token(9);
    staff::create_session(&pool, id, &idle, None, None).await.unwrap();
    sqlx::query("UPDATE staff_sessions SET last_seen_at = now() - interval '13 hours' WHERE token_hash = $1")
        .bind(&idle)
        .execute(&pool)
        .await
        .unwrap();

    while staff::delete_old_login_events(&pool, 1000).await.unwrap() == 1000 {}
    // Not "deleted 1": a login in a test running alongside clears idle sessions too.
    staff::delete_ended_sessions(&pool).await.unwrap();
    let left = |u: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM login_events WHERE username = $1")
                .bind(u)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!((left(old).await, left(new).await), (0, 1));
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM staff_sessions WHERE token_hash = $1")
        .bind(&idle)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 0);
    assert!(matches!(
        staff::delete(&pool, &name).await.unwrap(),
        staff::StaffUpdate::Done
    ));
}

/// Cài đặt › Nhân viên changes an account whole or not at all: a stopped or unknown group leaves the new name unset.
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_staff_change_is_made_whole_or_not_at_all() {
    let pool = pool().await;
    let name = unique("nv-change");
    let AddStaff::Added(_) = staff::add(&pool, &name, "Trước", "hash", GroupRef::BuiltIn(Role::Agent))
        .await
        .unwrap()
    else {
        panic!("added")
    };
    let display = async || -> String {
        sqlx::query_scalar("SELECT display_name FROM staff WHERE username = $1")
            .bind(&name)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let change = staff::StaffChange {
        group_id: Some(-1),
        display_name: Some("Sau"),
        locked: Some(true),
        ..Default::default()
    };
    assert!(matches!(
        staff::update(&pool, &name, &change).await.unwrap(),
        staff::StaffUpdate::NoGroup
    ));
    assert_eq!(display().await, "Trước");
    assert!(!staff::credentials(&pool, &name).await.unwrap().unwrap().locked);

    let change = staff::StaffChange {
        display_name: Some("Sau"),
        login_hours: Some((true, 480, 1020)),
        locked: Some(true),
        ..Default::default()
    };
    assert!(matches!(
        staff::update(&pool, &name, &change).await.unwrap(),
        staff::StaffUpdate::Done
    ));
    assert_eq!(display().await, "Sau");
    let creds = staff::credentials(&pool, &name).await.unwrap().unwrap();
    assert_eq!((creds.locked, creds.login_from, creds.login_to), (true, 480, 1020));
    assert!(matches!(
        staff::update(&pool, &unique("nobody"), &change).await.unwrap(),
        staff::StaffUpdate::NoAccount
    ));
    assert!(matches!(
        staff::delete(&pool, &name).await.unwrap(),
        staff::StaffUpdate::Done
    ));
}
