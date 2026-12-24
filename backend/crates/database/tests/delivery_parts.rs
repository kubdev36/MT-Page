//! ADR-030: how many platform messages a reply takes is the adapter's choice, stored when its first part starts.
//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::Utc;
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{
    ingest::persist_one,
    outbound::{self, CreateReply, NewReply, ReplyChange, create_reply},
    read::list_conversations,
};

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn the_parts_stored_by_the_sender_decide_when_a_reply_is_sent() {
    let pool = database::testing::pool().await.expect("test database");
    let channel = format!("it-parts-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = [channel.clone()];
    persist_one(
        &pool,
        &MessageEnvelope {
            schema_version: ENVELOPE_SCHEMA_VERSION,
            trace_id: "t".into(),
            platform: "mock".into(),
            channel_id: channel.clone(),
            external_message_id: "in-1".into(),
            external_customer_id: "c".into(),
            external_conversation_id: "c".into(),
            content: "hi".into(),
            sent_at: Utc::now(),
            received_at: Utc::now(),
            raw_payload: serde_json::json!({}),
            source: "test".into(),
            attachments: Vec::new(),
            quoted_id: None,
            direction: Default::default(),
        },
    )
    .await
    .unwrap();
    let conversation = list_conversations(&pool, &scope, None, 1).await.unwrap().items[0].id;
    let reply = NewReply {
        client_message_id: "parts-1",
        content: "dạ",
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id: None,
    };
    let CreateReply::Created(created) = create_reply(&pool, &scope, conversation, &reply).await.unwrap() else {
        panic!("reply not created");
    };
    let id = created.id.unwrap();
    let claim = || async {
        sqlx::query!(
            "UPDATE messages SET claimed_by = 'test', claimed_at = now() WHERE id = $1",
            id
        )
        .execute(&pool)
        .await
        .unwrap();
    };
    let status = || async {
        sqlx::query!(
            r#"SELECT delivery_status, delivery_parts, cardinality(provider_part_ids) AS "sent!" FROM messages WHERE id = $1"#,
            id
        )
        .fetch_one(&pool)
        .await
        .map(|r| (r.delivery_status.unwrap_or_default(), r.delivery_parts, r.sent))
        .unwrap()
    };

    // A text alone is one Zalo message, but this adapter split it in two.
    claim().await;
    assert!(outbound::begin_send(&pool, id, "test", 2).await.unwrap());
    assert!(outbound::mark_unknown(&pool, id, "test", "lost").await.unwrap());
    // The agent saw the first part arrive: the second one is still to go.
    assert!(matches!(
        outbound::confirm_sent(&pool, &scope, id).await.unwrap(),
        ReplyChange::Changed(_)
    ));
    assert_eq!(status().await, ("sending".to_string(), Some(2), 1));

    claim().await;
    assert!(outbound::begin_send(&pool, id, "test", 2).await.unwrap());
    assert!(outbound::mark_part_sent(&pool, id, "test", "p-2", 2).await.unwrap());
    assert_eq!(status().await, ("sent".to_string(), Some(2), 2));
}
