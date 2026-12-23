//! Chọn các pages cần quản lý. Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. The test uses pages of its own.

use chrono::Utc;
use database::pages;

fn unique(tag: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("it-{tag}-{}{n}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn a_person_chooses_among_the_connected_pages() {
    let pool = database::testing::pool().await.expect("test database");
    let person: i64 = sqlx::query_scalar(
        "INSERT INTO staff (username, display_name, group_id)
         VALUES ($1, 'An', (SELECT id FROM permission_groups WHERE kind = 'agent' LIMIT 1)) RETURNING id",
    )
    .bind(unique("s"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let (a, b, gone) = (unique("pa"), unique("pb"), unique("pg"));
    let connected = vec![b.clone(), a.clone()];

    // First time: every connected page gets its row, named by its id, none chosen yet.
    let first = pages::list(&pool, person, &connected).await.unwrap();
    let ids: Vec<&str> = first.pages.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec![a.as_str(), b.as_str()], "by name");
    assert!(
        first
            .pages
            .iter()
            .all(|p| !p.selected && p.platform == "zalo_oa" && p.name == p.id)
    );

    // A page chosen, then no longer connected: left out, the other choice stays.
    pages::select(&pool, person, &[b.clone(), gone.clone()]).await.unwrap();
    let now = pages::list(&pool, person, &connected).await.unwrap();
    let selected: Vec<&str> = now.pages.iter().filter(|p| p.selected).map(|p| p.id.as_str()).collect();
    assert_eq!(selected, vec![b.as_str()]);

    // Choosing again replaces the choice.
    pages::select(&pool, person, std::slice::from_ref(&a)).await.unwrap();
    let again = pages::list(&pool, person, &[a.clone(), b.clone(), gone.clone()])
        .await
        .unwrap();
    let selected: Vec<&str> = again
        .pages
        .iter()
        .filter(|p| p.selected)
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(selected, vec![a.as_str()]);
}

/// Phân quyền page: what a session carries, what the staff list shows.
#[tokio::test]
#[ignore = "needs postgres"]
async fn a_session_carries_the_pages_its_account_may_work_on() {
    use database::staff;
    let pool = database::testing::pool().await.expect("test database");
    let account = |kind: &'static str| {
        let pool = pool.clone();
        async move {
            let username = unique("u");
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO staff (username, display_name, group_id)
                 VALUES ($1, 'Bình', (SELECT id FROM permission_groups WHERE kind = $2 LIMIT 1)) RETURNING id",
            )
            .bind(&username)
            .bind(kind)
            .fetch_one(&pool)
            .await
            .unwrap();
            let token = unique("t").into_bytes();
            staff::create_session(&pool, id, &token, None, None).await.unwrap();
            (username, token)
        }
    };
    let pages_of = |token: Vec<u8>| {
        let pool = pool.clone();
        async move {
            staff::session(&pool, &token)
                .await
                .unwrap()
                .expect("session")
                .staff
                .pages
        }
    };
    let (a, b) = (unique("pa"), unique("pb"));

    // An account there before keeps every page.
    let (agent, agent_token) = account("agent").await;
    assert_eq!(pages_of(agent_token.clone()).await, None);

    // Given one page: only that one, also in the staff list.
    assert!(
        staff::set_pages(&pool, &agent, false, std::slice::from_ref(&a))
            .await
            .unwrap()
    );
    assert_eq!(pages_of(agent_token.clone()).await, Some(vec![a.clone()]));
    let row = staff::list(&pool)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.username == agent)
        .unwrap();
    assert!(!row.all_pages);
    assert_eq!(row.pages, vec![a.clone()]);

    // Another set replaces it; every page again forgets the list.
    assert!(
        staff::set_pages(&pool, &agent, false, std::slice::from_ref(&b))
            .await
            .unwrap()
    );
    assert_eq!(pages_of(agent_token.clone()).await, Some(vec![b.clone()]));
    assert!(staff::set_pages(&pool, &agent, true, &[]).await.unwrap());
    assert_eq!(pages_of(agent_token).await, None);

    // A director always has every page, whatever is stored.
    let (director, director_token) = account("director").await;
    assert!(
        staff::set_pages(&pool, &director, false, std::slice::from_ref(&a))
            .await
            .unwrap()
    );
    assert_eq!(pages_of(director_token).await, None);
    let row = staff::list(&pool)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.username == director)
        .unwrap();
    assert!(row.all_pages);

    assert!(!staff::set_pages(&pool, &unique("nobody"), true, &[]).await.unwrap());
}
