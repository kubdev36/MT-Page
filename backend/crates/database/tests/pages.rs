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

/// ADR-030: the pages of the configuration while it names them, the connected ones until disconnected.
#[tokio::test]
#[ignore = "needs postgres"]
async fn the_connected_pages_are_the_configured_ones_and_those_connected_from_the_app() {
    let pool = database::testing::pool().await.expect("test database");
    let (named, dropped) = (unique("cfg"), unique("cfg-dropped"));
    let (live, broken, off) = (unique("live"), unique("broken"), unique("off"));
    // The configuration once named `dropped`, and names `named` now.
    pages::connected(&pool, std::slice::from_ref(&dropped)).await.unwrap();
    for (id, status) in [(&live, "active"), (&broken, "token_invalid"), (&off, "disconnected")] {
        sqlx::query(
            "INSERT INTO pages (channel_id, platform, name, source, external_id, status, credentials)
             VALUES ($1, 'facebook', $1, 'connected', $1, $2, '\\x01'::bytea)",
        )
        .bind(id)
        .bind(status)
        .execute(&pool)
        .await
        .unwrap();
    }

    let ids = pages::connected(&pool, std::slice::from_ref(&named)).await.unwrap();
    assert!(ids.contains(&named), "configured, and given its row");
    assert!(!ids.contains(&dropped), "no longer configured");
    assert!(ids.contains(&live));
    assert!(ids.contains(&broken), "still connected, waiting for a person to fix it");
    assert!(!ids.contains(&off), "disconnected");

    let rows = pages::all(&pool).await.unwrap();
    let row = |id: &str| rows.iter().find(|r| r.channel_id == id).unwrap().clone();
    assert_eq!(
        (row(&named).source.as_str(), row(&named).has_credentials),
        ("config", false)
    );
    assert_eq!(row(&named).platform, "zalo_oa");
    assert!(row(&live).has_credentials && row(&live).external_id.as_deref() == Some(live.as_str()));

    // A connected page names its page on the platform, and a page of a platform is there once.
    let no_external =
        sqlx::query("INSERT INTO pages (channel_id, platform, name, source) VALUES ($1, 'facebook', $1, 'connected')")
            .bind(unique("bad"))
            .execute(&pool)
            .await;
    assert!(no_external.is_err());
    let twice = sqlx::query(
        "INSERT INTO pages (channel_id, platform, name, source, external_id)
         VALUES ($1, 'facebook', $1, 'connected', $2)",
    )
    .bind(unique("again"))
    .bind(&live)
    .execute(&pool)
    .await;
    assert!(twice.is_err());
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

/// ADR-030: `mtm-api page connect` and `disconnect`, and the status the worker keeps.
#[tokio::test]
#[ignore = "needs postgres"]
async fn a_page_is_connected_again_disconnected_and_marked_by_the_sender() {
    let pool = database::testing::pool().await.expect("test database");
    let (page, other, oa) = (unique("cn"), unique("co"), unique("oa"));
    let connect = |channel: String, external: String, sealed: &'static [u8]| {
        let pool = pool.clone();
        async move {
            let page = pages::ConnectPage {
                channel_id: &channel,
                platform: "zalo_oa",
                external_id: &external,
                name: Some("Shop A"),
                credentials: sealed,
            };
            pages::connect(&pool, &page).await.unwrap()
        }
    };
    let row = |channel: String| {
        let pool = pool.clone();
        async move {
            pages::for_sending(&pool)
                .await
                .unwrap()
                .into_iter()
                .find(|p| p.channel_id == channel)
                .unwrap()
        }
    };

    assert!(matches!(
        connect(page.clone(), oa.clone(), b"s1").await,
        pages::Connect::Done
    ));
    let first = row(page.clone()).await;
    assert_eq!((first.source.as_str(), first.status.as_str()), ("connected", "active"));
    assert_eq!(first.credentials.as_deref(), Some(&b"s1"[..]));
    // The same OA under another channel id is refused.
    assert!(matches!(connect(other.clone(), oa.clone(), b"s2").await, pages::Connect::TakenBy(c) if c == page));

    // The sender marks a bad token once, then the page works again.
    assert!(
        pages::set_status(&pool, &page, "token_invalid", Some("-216"))
            .await
            .unwrap()
    );
    assert!(
        !pages::set_status(&pool, &page, "token_invalid", Some("-216"))
            .await
            .unwrap()
    );
    assert_eq!(row(page.clone()).await.status, "token_invalid");
    // Connecting again brings it back with the new token.
    connect(page.clone(), oa.clone(), b"s3").await;
    let again = row(page.clone()).await;
    assert_eq!(again.status, "active");
    assert_eq!(again.credentials.as_deref(), Some(&b"s3"[..]));

    // Disconnected: the token is gone and the sender's marks no longer change it.
    assert!(pages::disconnect(&pool, &page).await.unwrap());
    assert!(!pages::disconnect(&pool, &page).await.unwrap());
    assert!(!pages::set_status(&pool, &page, "active", None).await.unwrap());
    let off = row(page.clone()).await;
    assert_eq!((off.status.as_str(), off.credentials), ("disconnected", None));
    let listed = pages::connected(&pool, &[]).await.unwrap();
    assert!(!listed.contains(&page));
}
