//! Quotes (ADR-019). Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::{Duration, Utc};
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageDto, MessageEnvelope};
use database::{
    ingest::persist_one,
    ingest_batch::persist_batch,
    outbound::{CreateReply, NewReply, create_reply, mark_sent},
    read::{list_conversations, list_messages},
};

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_quote_is_found_in_both_directions_and_whatever_the_order() {
    let pool = database::testing::pool().await.expect("test database");
    let channel = format!("it-quote-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = [channel.clone()];
    let env = |conversation: &str, id: &str, seconds: i64, quoted: Option<&str>| MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.clone(),
        external_message_id: id.into(),
        external_customer_id: conversation.into(),
        external_conversation_id: conversation.into(),
        content: format!("text of {id}"),
        sent_at: Utc::now() + Duration::seconds(seconds),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: quoted.map(Into::into),
        direction: Default::default(),
    };
    // Same batch, and both ways of storing; "late" comes after the message that quotes it.
    persist_batch(
        &pool,
        &[
            env("a", "a1", -9, None),
            env("a", "a2", -8, Some("a1")),
            env("b", "b1", -7, None),
        ],
    )
    .await
    .unwrap();
    persist_one(&pool, &env("a", "a3", -6, Some("late"))).await.unwrap();
    persist_one(&pool, &env("a", "a4", -5, Some("b1"))).await.unwrap();
    let conversations = list_conversations(&pool, &scope, None, 10).await.unwrap().items;
    let id_of = |name: &str| {
        conversations
            .iter()
            .find(|c| c.external_conversation_id == name)
            .unwrap()
            .id
    };
    let (a, b) = (id_of("a"), id_of("b"));
    let find = async |conversation: i64, external_id: &str| -> MessageDto {
        let items = list_messages(&pool, &scope, conversation, None, 20)
            .await
            .unwrap()
            .unwrap()
            .items;
        items
            .into_iter()
            .find(|m| m.external_message_id == external_id)
            .unwrap()
    };
    let quoted = |m: &MessageDto| {
        m.quote
            .as_ref()
            .unwrap()
            .message
            .as_ref()
            .map(|q| q.message_key.clone())
    };

    let (a1, a2) = (find(a, "a1").await, find(a, "a2").await);
    assert_eq!(a1.quote, None);
    let quote = a2.quote.clone().unwrap().message.unwrap();
    assert_eq!(
        (Some(quote.id), quote.direction.as_str(), quote.content.as_str()),
        (a1.id, "inbound", "text of a1")
    );
    let event = sqlx::query_scalar!(
        r#"SELECT payload AS "payload!" FROM outbox_events WHERE message_id = $1"#,
        a2.id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        event["message"]["quote"],
        serde_json::to_value(&a2.quote).unwrap(),
        "live and reloaded: the same"
    );

    assert_eq!(quoted(&find(a, "a3").await), None);
    persist_one(&pool, &env("a", "late", -4, None)).await.unwrap();
    assert_eq!(quoted(&find(a, "a3").await), Some(format!("{channel}:late")));
    assert_eq!(
        quoted(&find(a, "a4").await),
        None,
        "a message of another conversation must not be shown"
    );

    let reply = async |client_id: &str, quote: Option<i64>| {
        let reply = NewReply {
            client_message_id: client_id,
            content: "dạ",
            attachments: &[],
            quote,
            trace_id: "t",
            staff_id: None,
        };
        create_reply(&pool, &scope, a, &reply).await.unwrap()
    };
    let CreateReply::Created(first) = reply("cm-000001", a1.id).await else {
        panic!("not created")
    };
    assert_eq!(
        (first.quote.as_ref().unwrap().id.as_str(), quoted(&first)),
        ("a1", Some(a1.message_key))
    );
    assert!(matches!(reply("cm-000001", a1.id).await, CreateReply::Existing(m) if m.quote == first.quote));
    assert!(matches!(
        reply("cm-000002", find(b, "b1").await.id).await,
        CreateReply::InvalidQuote
    ));
    assert!(
        matches!(reply("cm-000003", first.id).await, CreateReply::InvalidQuote),
        "not sent yet"
    );

    // The customer quotes our reply by the platform's id of it; so can we.
    sqlx::query!("UPDATE messages SET claimed_by = 'test' WHERE id = $1", first.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(mark_sent(&pool, first.id.unwrap(), "test", "pm-1").await.unwrap());
    persist_batch(&pool, &[env("a", "a5", 5, Some("pm-1"))]).await.unwrap();
    assert_eq!(quoted(&find(a, "a5").await), Some(first.message_key.clone()));
    let CreateReply::Created(second) = reply("cm-000004", first.id).await else {
        panic!("not created")
    };
    assert_eq!(
        (second.quote.as_ref().unwrap().id.as_str(), quoted(&second)),
        ("pm-1", Some(first.message_key))
    );
}
