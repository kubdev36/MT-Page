//! `conversation.read`: reading a conversation tells the other screens (transactional outbox). Needs
//! `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`. Own channel per test.

use chrono::{DateTime, Duration, Utc};
use contracts::{Audience, ENVELOPE_SCHEMA_VERSION, MessageEnvelope, RealtimeEvent};
use database::{
    ingest_batch::persist_batch,
    read::{list_conversations, mark_read},
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn env(channel: &str, n: u32, sent_at: DateTime<Utc>) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: format!("trace-{n}"),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: format!("m{n}"),
        external_customer_id: "cust".into(),
        external_conversation_id: "conv".into(),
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

/// The `conversation.read` events of a conversation, oldest first, as the dispatcher would publish them.
async fn read_events(pool: &PgPool, id: i64) -> Vec<(String, RealtimeEvent)> {
    sqlx::query_as::<_, (String, serde_json::Value)>(
        "SELECT event_key, payload FROM outbox_events
         WHERE aggregate_id = $1 AND event_type = 'conversation.read' ORDER BY id",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|(key, payload)| (key, serde_json::from_value(payload).expect("a RealtimeEvent")))
    .collect()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn reading_tells_the_other_screens_once_per_read() {
    let pool = pool().await;
    let ch = format!("it-readev-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = vec![ch.clone()];
    let first = Utc::now() - Duration::hours(1);
    persist_batch(&pool, &[env(&ch, 0, first)]).await.expect("seed");
    let conv = list_conversations(&pool, &scope, None, 1)
        .await
        .unwrap()
        .items
        .remove(0);
    assert!(conv.unread_count > 0);

    mark_read(&pool, &scope, conv.id).await.unwrap().expect("in scope");
    let events = read_events(&pool, conv.id).await;
    assert_eq!(events.len(), 1, "one read, one event");
    let (key, event) = &events[0];
    let RealtimeEvent::ConversationRead {
        event_id,
        channel_id,
        conversation_id,
        last_message_at,
        ..
    } = event
    else {
        panic!("not conversation.read: {event:?}")
    };
    assert_eq!((event_id, channel_id, *conversation_id), (key, &ch, conv.id));
    assert_eq!(
        *last_message_at, conv.last_message_at,
        "the last message as it was read"
    );
    assert_eq!(event.channel_id(), Some(ch.as_str()));
    assert_eq!(
        event.audience(),
        Audience::Owners {
            staff: vec![],
            teams: vec![]
        },
        "not assigned: only those who see the whole channel"
    );

    // Read again with nothing new: nothing written, nothing told.
    mark_read(&pool, &scope, conv.id).await.unwrap().expect("in scope");
    assert_eq!(read_events(&pool, conv.id).await.len(), 1);

    // A new message, read: a second event, carrying the newer last message.
    persist_batch(&pool, &[env(&ch, 1, first + Duration::minutes(5))])
        .await
        .expect("second message");
    mark_read(&pool, &scope, conv.id).await.unwrap().expect("in scope");
    let events = read_events(&pool, conv.id).await;
    assert_eq!(events.len(), 2);
    assert_ne!(events[0].0, events[1].0, "keys are unique");
    let RealtimeEvent::ConversationRead { last_message_at, .. } = &events[1].1 else {
        panic!("not conversation.read")
    };
    assert!(*last_message_at > conv.last_message_at);

    // Out of scope: nothing.
    assert!(
        mark_read(&pool, &["other".to_string()], conv.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(read_events(&pool, conv.id).await.len(), 2);
}
