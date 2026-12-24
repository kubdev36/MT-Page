//! Conversation list keyset paging. Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. Each test uses its own channel, so other data is invisible.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{
    ingest_batch::persist_batch,
    outbound::{CreateReply, NewReply, create_reply},
    read::{ConversationCursor, count_unread_among, count_unread_conversations, list_conversations, mark_read},
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn channel(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn env(channel: &str, conv: u32, n: u32, sent_at: DateTime<Utc>) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: format!("trace-{conv}-{n}"),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: format!("c{conv}-m{n}"),
        external_customer_id: format!("cust{conv}"),
        external_conversation_id: format!("conv{conv}"),
        content: format!("msg {n}"),
        sent_at,
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    }
}

/// Every page until the end, as external conversation ids.
async fn all_pages(pool: &PgPool, scope: &[String], limit: i64) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    let mut cursor: Option<ConversationCursor> = None;
    loop {
        let page = list_conversations(pool, scope, cursor.as_ref(), limit)
            .await
            .expect("page");
        pages.push(page.items.iter().map(|c| c.external_conversation_id.clone()).collect());
        match page.next_cursor {
            Some(raw) => cursor = Some(ConversationCursor::decode(&raw).expect("cursor")),
            None => return pages,
        }
    }
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn pages_cover_every_conversation_once_newest_first() {
    let pool = pool().await;
    let ch = channel("pages");
    let t = Utc::now() - Duration::hours(1);
    // conv0 is the oldest, conv6 the newest; conv3 and conv4 share a timestamp (tie broken by id DESC).
    let batch: Vec<_> = (0..7u32)
        .map(|i| env(&ch, i, 0, t + Duration::seconds(if i == 4 { 3 } else { i as i64 })))
        .collect();
    persist_batch(&pool, &batch).await.expect("seed");

    let scope = vec![ch.clone()];
    let pages = all_pages(&pool, &scope, 3).await;
    let flat: Vec<String> = pages.concat();
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), vec![3, 3, 1]);
    assert_eq!(flat.len(), 7, "{flat:?}");
    assert_eq!(
        flat.iter().collect::<HashSet<_>>().len(),
        7,
        "no conversation twice: {flat:?}"
    );
    assert_eq!(flat[0], "conv6");
    assert_eq!(flat[6], "conv0");
    // Tie on last_message_at: conv4 was inserted after conv3 (higher id), so it comes first.
    let p3 = flat.iter().position(|c| c == "conv3").unwrap();
    let p4 = flat.iter().position(|c| c == "conv4").unwrap();
    assert!(p4 < p3, "{flat:?}");

    // An exact multiple of the page size ends with an empty page, not an error.
    let pages = all_pages(&pool, &scope, 7).await;
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), vec![7, 0]);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_conversation_bumped_while_paging_is_not_served_again() {
    let pool = pool().await;
    let ch = channel("bump");
    let t = Utc::now() - Duration::hours(1);
    let batch: Vec<_> = (0..6u32)
        .map(|i| env(&ch, i, 0, t + Duration::seconds(i as i64)))
        .collect();
    persist_batch(&pool, &batch).await.expect("seed");
    let scope = vec![ch.clone()];

    let first = list_conversations(&pool, &scope, None, 2).await.expect("page 1");
    let firsts: Vec<_> = first.items.iter().map(|c| c.external_conversation_id.clone()).collect();
    assert_eq!(firsts, vec!["conv5", "conv4"]);

    // conv0 (on the last page) gets a new message: it now sorts above the cursor.
    persist_batch(&pool, &[env(&ch, 0, 1, Utc::now())]).await.expect("bump");

    let mut rest = Vec::new();
    let mut cursor = first.next_cursor;
    while let Some(raw) = cursor {
        let page = list_conversations(&pool, &scope, Some(&ConversationCursor::decode(&raw).unwrap()), 2)
            .await
            .expect("next page");
        rest.extend(page.items.into_iter().map(|c| c.external_conversation_id));
        cursor = page.next_cursor;
    }
    assert_eq!(
        rest,
        vec!["conv3", "conv2", "conv1"],
        "conv0 moved up and is not repeated"
    );

    let fresh = list_conversations(&pool, &scope, None, 1).await.expect("fresh page 1");
    assert_eq!(
        fresh.items[0].external_conversation_id, "conv0",
        "a reload shows it on top"
    );
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn unread_counter_follows_reads() {
    let pool = pool().await;
    let ch = channel("unread");
    let t = Utc::now() - Duration::hours(1);
    let batch: Vec<_> = (0..3u32)
        .map(|i| env(&ch, i, 0, t + Duration::seconds(i as i64)))
        .collect();
    persist_batch(&pool, &batch).await.expect("seed");
    let scope = vec![ch.clone()];
    assert_eq!(count_unread_conversations(&pool, &scope).await.unwrap(), 3);

    let conv0 = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .into_iter()
        .find(|c| c.external_conversation_id == "conv0")
        .unwrap();
    mark_read(&pool, &scope, conv0.id).await.unwrap().expect("in scope");
    assert_eq!(count_unread_conversations(&pool, &scope).await.unwrap(), 2);

    // conv0 is read now, conv1 unread, conv9 does not exist: only conv1 counts.
    let keys: Vec<(String, String)> = ["conv0", "conv1", "conv9"]
        .iter()
        .map(|c| (ch.clone(), c.to_string()))
        .collect();
    assert_eq!(count_unread_among(&pool, &scope, &keys, 0).await.unwrap(), 1);
    assert_eq!(
        count_unread_among(&pool, &["other".to_string()], &keys, 0)
            .await
            .unwrap(),
        0,
        "out of scope"
    );
}

async fn receipt(pool: &PgPool, conversation_id: i64) -> Option<String> {
    sqlx::query_scalar!(
        "SELECT last_read_external_id FROM read_receipts WHERE conversation_id = $1",
        conversation_id
    )
    .fetch_optional(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn mark_read_writes_only_when_something_is_unread() {
    let pool = pool().await;
    let ch = channel("read");
    let t = Utc::now() - Duration::hours(1);
    persist_batch(&pool, &[env(&ch, 0, 0, t)]).await.expect("seed");
    let scope = vec![ch.clone()];
    let id = list_conversations(&pool, &scope, None, 1).await.unwrap().items[0].id;

    let read = mark_read(&pool, &scope, id).await.unwrap().expect("in scope");
    assert_eq!(
        (read.unread_count, receipt(&pool, id).await.as_deref()),
        (0, Some("c0-m0"))
    );
    let again = mark_read(&pool, &scope, id)
        .await
        .unwrap()
        .expect("already read: still returned");
    assert_eq!(again.unread_count, 0);
    assert!(
        mark_read(&pool, &["other".to_string()], id).await.unwrap().is_none(),
        "out of scope"
    );

    // An agent reply moves the last message without touching unread: the watermark must still follow it.
    let reply = NewReply {
        client_message_id: "cm-1",
        content: "hi",
        attachments: &[],
        quote: None,
        trace_id: "trace-r",
        staff_id: None,
    };
    let reply = create_reply(&pool, &scope, id, &reply).await.unwrap();
    let CreateReply::Created(reply) = reply else {
        panic!("reply not created")
    };
    mark_read(&pool, &scope, id).await.unwrap().expect("in scope");
    assert_eq!(receipt(&pool, id).await, Some(reply.external_message_id));
}
