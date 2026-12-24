//! Ghim hội thoại, Tắt thông báo (each person's own), "Chưa trả lời" and "Tìm tin nhắn" in one conversation.
//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.
//! Each test uses its own channel and staff, so other data does not matter.

use chrono::{Duration, Utc};
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{
    assignment::Visibility,
    ingest::persist_one,
    marks::{self, MAX_PINS, Pin},
    outbound::{CreateReply, NewReply, create_reply},
    read::{AssigneeFilter, ListFilter, count_unread_for, list_conversations_for, mark_read},
    search::search_conversation,
    staff::{self, AddStaff, GroupRef, Role},
};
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

async fn someone(pool: &PgPool) -> i64 {
    let AddStaff::Added(id) = staff::add(pool, &unique("nv"), "Thu Hà", "hash", GroupRef::BuiltIn(Role::Agent))
        .await
        .unwrap()
    else {
        panic!("added")
    };
    id
}

/// A customer of `channel` writes `content`; answers the conversation id.
async fn says(pool: &PgPool, channel: &str, who: &str, content: &str, minutes_ago: i64) -> i64 {
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: unique("m"),
        external_customer_id: who.into(),
        external_conversation_id: who.into(),
        content: content.into(),
        sent_at: Utc::now() - Duration::minutes(minutes_ago),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    };
    persist_one(pool, &env).await.unwrap();
    sqlx::query_scalar("SELECT id FROM conversations WHERE channel_id = $1 AND external_conversation_id = $2")
        .bind(channel)
        .bind(who)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn pins_are_each_persons_own_newest_first_and_limited() {
    let pool = pool().await;
    let ch = unique("pins");
    let scope = [ch.clone()];
    let (lan, minh) = (someone(&pool).await, someone(&pool).await);
    let vis = |id| Visibility::everything(id);
    let (a, b) = (
        says(&pool, &ch, "a", "hi", 5).await,
        says(&pool, &ch, "b", "hi", 4).await,
    );

    assert_eq!(marks::pin(&pool, &vis(lan), &scope, a).await.unwrap(), Pin::Pinned);
    assert_eq!(marks::pin(&pool, &vis(lan), &scope, b).await.unwrap(), Pin::Pinned);
    // Again: the first time stays.
    assert_eq!(marks::pin(&pool, &vis(lan), &scope, a).await.unwrap(), Pin::Pinned);
    let mine: Vec<i64> = marks::marks(&pool, lan, &scope, &vis(lan))
        .await
        .unwrap()
        .pinned
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(mine, [b, a]);
    // Not someone else's.
    assert!(
        marks::marks(&pool, minh, &scope, &vis(minh))
            .await
            .unwrap()
            .pinned
            .is_empty()
    );
    // Out of scope: unknown.
    assert_eq!(
        marks::pin(&pool, &vis(lan), &["other".to_string()], a).await.unwrap(),
        Pin::ConversationNotFound
    );

    marks::unpin(&pool, lan, b).await.unwrap();
    marks::unpin(&pool, lan, b).await.unwrap();
    let mine: Vec<i64> = marks::marks(&pool, lan, &scope, &vis(lan))
        .await
        .unwrap()
        .pinned
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(mine, [a]);

    // Up to MAX_PINS.
    for n in 1..MAX_PINS {
        let id = says(&pool, &ch, &format!("p{n}"), "hi", 3).await;
        assert_eq!(marks::pin(&pool, &vis(lan), &scope, id).await.unwrap(), Pin::Pinned);
    }
    assert_eq!(marks::pin(&pool, &vis(lan), &scope, b).await.unwrap(), Pin::TooMany);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_pin_out_of_sight_does_not_count_towards_the_limit() {
    let pool = pool().await;
    let ch = unique("pins-sight");
    let scope = [ch.clone()];
    let (lan, minh) = (someone(&pool).await, someone(&pool).await);
    // Lan sees only the conversations given to her.
    let hers = Visibility {
        all: false,
        channels: Vec::new(),
        staff_id: lan,
        teams: Vec::new(),
    };
    let mut ids = Vec::new();
    for n in 0..=MAX_PINS {
        let id = says(&pool, &ch, &format!("s{n}"), "hi", 3).await;
        sqlx::query("UPDATE conversations SET assignee_id = $1 WHERE id = $2")
            .bind(lan)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        ids.push(id);
    }
    let (last, full) = ids.split_last().unwrap();
    for &id in full {
        assert_eq!(marks::pin(&pool, &hers, &scope, id).await.unwrap(), Pin::Pinned);
    }
    assert_eq!(marks::pin(&pool, &hers, &scope, *last).await.unwrap(), Pin::TooMany);

    // One goes to Minh: out of her list, so it no longer takes a place.
    sqlx::query("UPDATE conversations SET assignee_id = $1 WHERE id = $2")
        .bind(minh)
        .bind(full[0])
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(marks::pin(&pool, &hers, &scope, *last).await.unwrap(), Pin::Pinned);
    let listed = marks::marks(&pool, lan, &scope, &hers).await.unwrap().pinned;
    assert_eq!(listed.len() as i64, MAX_PINS);
    assert!(listed.iter().all(|c| c.id != full[0]));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_muted_conversation_is_not_counted_as_unread_for_who_muted_it() {
    let pool = pool().await;
    let ch = unique("mutes");
    let scope = [ch.clone()];
    let (lan, minh) = (someone(&pool).await, someone(&pool).await);
    let a = says(&pool, &ch, "a", "hi", 5).await;
    says(&pool, &ch, "b", "hi", 4).await;
    let unread = async |id| {
        count_unread_for(&pool, &scope, &Visibility::everything(id))
            .await
            .unwrap()
    };
    assert_eq!((unread(lan).await, unread(minh).await), (2, 2));

    assert!(marks::mute(&pool, lan, &scope, a).await.unwrap());
    assert!(marks::mute(&pool, lan, &scope, a).await.unwrap());
    assert!(!marks::mute(&pool, lan, &["other".to_string()], a).await.unwrap());
    assert_eq!((unread(lan).await, unread(minh).await), (1, 2));
    let m = marks::marks(&pool, lan, &scope, &Visibility::everything(lan))
        .await
        .unwrap();
    assert_eq!(m.muted.iter().map(|x| x.id).collect::<Vec<_>>(), [a]);

    marks::unmute(&pool, lan, a).await.unwrap();
    assert_eq!(unread(lan).await, 2);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn unreplied_keeps_those_whose_last_message_is_the_customers() {
    let pool = pool().await;
    let ch = unique("unreplied");
    let scope = [ch.clone()];
    let waiting = says(&pool, &ch, "waiting", "còn hàng không", 5).await;
    let answered = says(&pool, &ch, "answered", "giá bao nhiêu", 6).await;
    // The page answered the second one.
    let reply = NewReply {
        client_message_id: "cm-1",
        content: "dạ còn ạ",
        attachments: &[],
        quote: None,
        trace_id: "trace-r",
        staff_id: None,
    };
    let CreateReply::Created(_) = create_reply(&pool, &scope, answered, &reply).await.unwrap() else {
        panic!("reply not created")
    };
    mark_read(&pool, &scope, waiting).await.unwrap();

    let filter = ListFilter {
        unreplied: true,
        ..AssigneeFilter::default().into()
    };
    let ids: Vec<i64> = list_conversations_for(&pool, &scope, &Visibility::everything(0), filter, None, 10)
        .await
        .unwrap()
        .items
        .iter()
        .map(|c| c.id)
        .collect();
    // Read or not: not answered yet.
    assert_eq!(ids, [waiting]);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn search_in_a_conversation_finds_its_messages_without_accents_newest_first() {
    let pool = pool().await;
    let ch = unique("search-in");
    let scope = [ch.clone()];
    let a = says(&pool, &ch, "a", "Em muốn đổi màn hình", 10).await;
    says(&pool, &ch, "a", "Còn hàng không shop", 9).await;
    says(&pool, &ch, "a", "MÀN HÌNH bị sọc", 8).await;
    // Another conversation's message does not count.
    says(&pool, &ch, "b", "màn hình", 7).await;

    let found = search_conversation(&pool, &scope, a, "man hinh")
        .await
        .unwrap()
        .unwrap();
    let texts: Vec<&str> = found.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(texts, ["MÀN HÌNH bị sọc", "Em muốn đổi màn hình"]);
    assert!(
        search_conversation(&pool, &scope, a, "100%")
            .await
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert!(
        search_conversation(&pool, &["other".to_string()], a, "man")
            .await
            .unwrap()
            .is_none()
    );
}
