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
                avatar_url: None,
                credentials: sealed,
                renewable: false,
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

/// ADR-030: a page with a refresh token is renewed by one worker at a time, at once after it is connected and when
/// its token is refused; a refused refresh token ends the renewals.
#[tokio::test]
#[ignore = "needs postgres"]
async fn a_token_is_renewed_by_one_worker_at_a_time() {
    let pool = database::testing::pool().await.expect("test database");
    // A platform no other test connects; pages left by an interrupted run are not due.
    let platform = "facebook".to_string();
    sqlx::query!("UPDATE pages SET refresh_at = NULL WHERE platform = 'facebook' AND channel_id LIKE 'it-%'")
        .execute(&pool)
        .await
        .unwrap();
    let (page, plain) = (unique("rn"), unique("pl"));
    for (channel, renewable) in [(&page, true), (&plain, false)] {
        let row = pages::ConnectPage {
            channel_id: channel,
            platform: &platform,
            external_id: channel,
            name: None,
            avatar_url: None,
            credentials: b"sealed-1",
            renewable,
        };
        pages::connect(&pool, &row).await.unwrap();
    }
    let state =
        || async {
            sqlx::query!(
            r#"SELECT status, refresh_at IS NOT NULL AS "renews!", refresh_at <= now() AS due, credentials_expires_at
               FROM pages WHERE channel_id = $1"#,
            page
        )
        .fetch_one(&pool)
        .await
        .map(|r| (r.status, r.renews, r.due.unwrap_or(false), r.credentials_expires_at.is_some()))
        .unwrap()
        };
    assert_eq!(state().await, ("active".into(), true, true, false), "due at once");

    // Two workers: the second one skips the page the first one has taken, with no lock held meanwhile.
    let lease = std::time::Duration::from_secs(120);
    let due = pages::take_renewal(&pool, &platform, lease)
        .await
        .unwrap()
        .expect("due");
    assert_eq!(
        (due.channel_id.as_str(), due.credentials.as_slice()),
        (page.as_str(), &b"sealed-1"[..])
    );
    assert!(
        pages::take_renewal(&pool, &platform, lease).await.unwrap().is_none(),
        "taken, and the other never due"
    );
    // The sender finds the token refused while it is being renewed: still not taken twice.
    assert!(
        pages::set_status(&pool, &page, "token_invalid", Some("-216"))
            .await
            .unwrap()
    );
    assert!(
        pages::take_renewal(&pool, &platform, lease).await.unwrap().is_none(),
        "still taken"
    );
    let in_a_day = Utc::now() + chrono::Duration::hours(24);
    assert!(
        pages::renewed(&pool, &due, b"sealed-2", in_a_day, in_a_day)
            .await
            .unwrap()
    );
    assert_eq!(state().await, ("active".into(), true, false, true));

    // The sender finds the token refused: renewed at once.
    assert!(
        pages::set_status(&pool, &page, "token_invalid", Some("-216"))
            .await
            .unwrap()
    );
    assert_eq!(state().await, ("token_invalid".into(), true, true, true));
    let due = pages::take_renewal(&pool, &platform, lease)
        .await
        .unwrap()
        .expect("due again");
    assert!(
        pages::renew_later(&pool, &due, Utc::now() + chrono::Duration::minutes(1))
            .await
            .unwrap()
    );
    assert_eq!(
        state().await,
        ("token_invalid".into(), true, false, true),
        "no answer: in a minute"
    );

    // A worker that died while renewing: the page is taken again once its lease has passed.
    sqlx::query!("UPDATE pages SET refresh_at = now() WHERE channel_id = $1", page)
        .execute(&pool)
        .await
        .unwrap();
    let lost = pages::take_renewal(&pool, &platform, std::time::Duration::ZERO)
        .await
        .unwrap()
        .expect("due");
    let due = pages::take_renewal(&pool, &platform, lease)
        .await
        .unwrap()
        .expect("lease passed");
    assert_eq!(due.channel_id, lost.channel_id);

    // Connected again while it was renewed: what the renewal found is not written over the new connection.
    sqlx::query!("UPDATE pages SET credentials = 'sealed-3' WHERE channel_id = $1", page)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !pages::renewed(&pool, &due, b"sealed-old", in_a_day, in_a_day)
            .await
            .unwrap()
    );
    assert!(!pages::renewal_refused(&pool, &due, "refused").await.unwrap());
    assert_eq!(state().await.0, "token_invalid", "untouched");
    sqlx::query!("UPDATE pages SET renewing_until = NULL WHERE channel_id = $1", page)
        .execute(&pool)
        .await
        .unwrap();

    // The platform refuses the refresh token: never renewed again, until connected again.
    let due = pages::take_renewal(&pool, &platform, lease)
        .await
        .unwrap()
        .expect("due");
    assert!(pages::renewal_refused(&pool, &due, "refused").await.unwrap());
    assert_eq!(state().await, ("token_invalid".into(), false, false, true));
    assert!(
        pages::take_renewal(&pool, &platform, lease).await.unwrap().is_none(),
        "nothing left to renew"
    );
    // Its access token still works for a while: a reply that goes out does not hide "Cần kết nối lại".
    assert!(!pages::set_status(&pool, &page, "active", None).await.unwrap());
    assert_eq!(state().await.0, "token_invalid", "still to be connected again");
    // Connecting it again clears the refusal: from then on the sender's marks count again.
    let row = pages::ConnectPage {
        channel_id: &page,
        platform: &platform,
        external_id: &page,
        name: None,
        avatar_url: None,
        credentials: b"sealed-4",
        renewable: true,
    };
    pages::connect(&pool, &row).await.unwrap();
    assert!(
        pages::set_status(&pool, &page, "token_invalid", Some("-216"))
            .await
            .unwrap()
    );
    assert!(pages::set_status(&pool, &page, "active", None).await.unwrap());
    assert!(pages::disconnect(&pool, &page).await.unwrap());
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn a_consent_attempt_is_used_once_by_the_one_who_opened_it() {
    let pool = database::testing::pool().await.expect("test database");
    let director: i64 = sqlx::query_scalar(
        "INSERT INTO staff (username, display_name, group_id)
         VALUES ($1, 'GĐ', (SELECT id FROM permission_groups WHERE kind = 'director' LIMIT 1)) RETURNING id",
    )
    .bind(unique("d"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let (state, late) = (unique("st"), unique("late"));
    let start = |state: String, lasts: std::time::Duration| {
        let pool = pool.clone();
        async move {
            let a = pages::Attempt {
                state: &state,
                platform: "zalo_oa",
                staff_id: director,
                verifier: "v-43",
                channel_id: None,
                lasts,
            };
            pages::start_attempt(&pool, &a).await.unwrap();
        }
    };
    start(state.clone(), std::time::Duration::from_secs(600)).await;
    start(late.clone(), std::time::Duration::ZERO).await;

    assert_eq!(
        pages::take_attempt(&pool, &state, director + 1, "zalo_oa")
            .await
            .unwrap(),
        None,
        "another person"
    );
    assert_eq!(
        pages::take_attempt(&pool, &state, director, "facebook").await.unwrap(),
        None,
        "another platform"
    );
    assert_eq!(
        pages::take_attempt(&pool, &state, director, "zalo_oa").await.unwrap(),
        Some(pages::TakenAttempt {
            verifier: "v-43".into(),
            channel_id: None
        })
    );
    assert_eq!(
        pages::take_attempt(&pool, &state, director, "zalo_oa").await.unwrap(),
        None,
        "once"
    );
    assert_eq!(
        pages::take_attempt(&pool, &late, director, "zalo_oa").await.unwrap(),
        None,
        "expired"
    );
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn directors_see_every_page_with_its_status_and_the_disconnected_last() {
    let pool = database::testing::pool().await.expect("test database");
    let (test_page, live, gone, oa) = (unique("dt"), unique("dl"), unique("dg"), unique("doa"));
    for (channel, external) in [(&live, oa.clone()), (&gone, unique("dx"))] {
        let page = pages::ConnectPage {
            channel_id: channel,
            platform: "zalo_oa",
            external_id: &external,
            name: Some(channel),
            avatar_url: Some("https://zalo.example/a.png"),
            credentials: b"sealed",
            renewable: true,
        };
        pages::connect(&pool, &page).await.unwrap();
    }
    assert!(pages::disconnect(&pool, &gone).await.unwrap());
    sqlx::query(
        "UPDATE pages SET status = 'token_invalid', status_detail = 'Invalid refresh token' WHERE channel_id = $1",
    )
    .bind(&live)
    .execute(&pool)
    .await
    .unwrap();
    pages::list(&pool, 0, std::slice::from_ref(&test_page)).await.unwrap(); // gives the configured page its row

    let seen = pages::for_directors(&pool, std::slice::from_ref(&test_page))
        .await
        .unwrap();
    let mine: Vec<_> = seen
        .iter()
        .filter(|p| [&test_page, &live, &gone].contains(&&p.id))
        .collect();
    let pos = |id: &str| seen.iter().position(|p| p.id == id).unwrap();
    assert_eq!(mine.len(), 3);
    assert!(
        pos(&gone) > pos(&live) && pos(&gone) > pos(&test_page),
        "disconnected pages last"
    );
    let live_row = &seen[pos(&live)];
    assert_eq!(live_row.status, "token_invalid");
    assert_eq!(live_row.status_detail.as_deref(), Some("Invalid refresh token"));
    assert_eq!(live_row.avatar_url.as_deref(), Some("https://zalo.example/a.png"));
    assert!(live_row.renewed);
    assert_eq!(seen[pos(&gone)].status, "disconnected");
    assert!(!seen[pos(&gone)].renewed, "a disconnected page has no token to renew");
    assert_eq!(seen[pos(&test_page)].source, "config");

    assert_eq!(
        pages::channel_of(&pool, "zalo_oa", &oa).await.unwrap(),
        Some(live.clone())
    );
    assert_eq!(pages::external_id_of(&pool, &live).await.unwrap(), Some(Some(oa)));
    assert_eq!(pages::external_id_of(&pool, &test_page).await.unwrap(), Some(None));
    assert_eq!(pages::external_id_of(&pool, "it-none").await.unwrap(), None);
}
