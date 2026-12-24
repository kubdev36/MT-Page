//! Receipts (ADR-020). Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::{DateTime, Duration, SubsecRound, Utc};
use contracts::{DeliveryDto, ENVELOPE_SCHEMA_VERSION, MessageEnvelope, ReceiptKind::*};
use database::{
    ingest::persist_one,
    outbound::{CreateReply, NewReply, create_reply, mark_sent},
    read::{list_conversations, list_messages},
    receipts::{ids_up_to, record},
};

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn receipts_come_in_any_order_count_once_and_need_every_part() {
    let pool = database::testing::pool().await.expect("test database");
    let channel = format!("it-receipt-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = [channel.clone()];
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.clone(),
        external_message_id: "m1".into(),
        external_customer_id: "cust".into(),
        external_conversation_id: "conv".into(),
        content: "hi".into(),
        sent_at: Utc::now(),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    };
    persist_one(&pool, &env).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 1)
        .await
        .unwrap()
        .items
        .remove(0)
        .id;
    let reply = async |client_id: &str| -> i64 {
        let reply = NewReply {
            client_message_id: client_id,
            content: "dạ",
            attachments: &[],
            quote: None,
            trace_id: "t",
            staff_id: None,
        };
        let CreateReply::Created(m) = create_reply(&pool, &scope, conversation, &reply).await.unwrap() else {
            panic!()
        };
        sqlx::query!("UPDATE messages SET claimed_by = 'test' WHERE id = $1", m.id)
            .execute(&pool)
            .await
            .unwrap();
        m.id.unwrap()
    };
    let delivery = async |id: i64| -> DeliveryDto {
        let items = list_messages(&pool, &scope, conversation, None, 20)
            .await
            .unwrap()
            .unwrap()
            .items;
        items.into_iter().find(|m| m.id == Some(id)).unwrap().delivery.unwrap()
    };
    let events = async |id: i64| -> i64 {
        let n = sqlx::query_scalar!(
            "SELECT count(*) FROM outbox_events WHERE message_id = $1 AND event_type = 'message.updated'",
            id
        );
        n.fetch_one(&pool).await.unwrap().unwrap()
    };
    let tell = async |conversation: &str, kind, ids: &[&str], at: DateTime<Utc>| -> usize {
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        record(&pool, &channel, conversation, kind, &ids, at).await.unwrap()
    };
    let t = Utc::now().trunc_subsecs(3);
    let later = t + Duration::seconds(5);

    // Before the platform's id is recorded: kept, and there once the reply is sent.
    let first = reply("cm-000001").await;
    assert_eq!(tell("conv", Received, &["pm-1"], t).await, 0);
    assert!(mark_sent(&pool, first, "test", "pm-1").await.unwrap());
    let d = delivery(first).await;
    assert_eq!((d.receipts.received_at, d.receipts.seen_at), (Some(t), None));

    let (version, before) = (d.version, events(first).await);
    assert_eq!(tell("conv", Seen, &["pm-1", "pm-1", "other"], later).await, 1);
    assert_eq!(
        tell("conv", Seen, &["pm-1"], later + Duration::seconds(9)).await,
        0,
        "told again"
    );
    let d = delivery(first).await;
    assert_eq!(
        (d.receipts.received_at, d.receipts.seen_at, d.version),
        (Some(t), Some(later), version + 1)
    );
    assert_eq!(events(first).await, before + 1);

    // Two parts; "seen" without "received"; another conversation cannot change it.
    let second = reply("cm-000002").await;
    assert!(mark_sent(&pool, second, "test", "z-1").await.unwrap());
    sqlx::query!(
        "UPDATE messages SET provider_part_ids = '{z-1,z-2,\"\"}' WHERE id = $1",
        second
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(tell("conv", Seen, &["z-1"], t).await, 1);
    assert_eq!(delivery(second).await.receipts, Default::default(), "only a part of it");
    assert_eq!(tell("conv", Seen, &["z-2"], later).await, 1);
    let d = delivery(second).await;
    assert_eq!((d.receipts.received_at, d.receipts.seen_at), (Some(later), Some(later)));
    let third = reply("cm-000003").await;
    assert!(mark_sent(&pool, third, "test", "pm-3").await.unwrap());
    assert_eq!(delivery(third).await.receipts, Default::default());
    assert_eq!(tell("elsewhere", Received, &["pm-3"], t).await, 0);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_watermark_covers_the_replies_sent_up_to_it_that_lack_the_receipt() {
    let pool = database::testing::pool().await.expect("test database");
    let channel = format!("it-watermark-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = [channel.clone()];
    let t = Utc::now().trunc_subsecs(3) - Duration::minutes(10);
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.clone(),
        external_message_id: "m1".into(),
        external_customer_id: "psid".into(),
        external_conversation_id: "psid".into(),
        content: "hi".into(),
        sent_at: t - Duration::minutes(1),
        received_at: t,
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    };
    persist_one(&pool, &env).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 1)
        .await
        .unwrap()
        .items
        .remove(0)
        .id;
    // A reply sent (or not) by the platform at `at`, with its parts.
    let reply = async |client_id: &str, parts: &[&str], at: Option<DateTime<Utc>>| {
        let reply = NewReply {
            client_message_id: client_id,
            content: "dạ",
            attachments: &[],
            quote: None,
            trace_id: "t",
            staff_id: None,
        };
        let CreateReply::Created(m) = create_reply(&pool, &scope, conversation, &reply).await.unwrap() else {
            panic!()
        };
        let parts: Vec<String> = parts.iter().map(|s| s.to_string()).collect();
        sqlx::query!(
            "UPDATE messages SET sent_at = $2, delivered_at = $3, provider_part_ids = $4,
                    delivery_status = CASE WHEN $3::timestamptz IS NULL THEN 'sending' ELSE 'sent' END
             WHERE id = $1",
            m.id,
            at.unwrap_or(t) - Duration::milliseconds(300),
            at,
            &parts,
        )
        .execute(&pool)
        .await
        .unwrap();
    };
    reply("cm-000001", &["a1"], Some(t)).await;
    reply("cm-000002", &["b1", "b2", ""], Some(t + Duration::seconds(1))).await;
    // Answered 2 s after the platform's time of it: still under a watermark of that time.
    reply("cm-000003", &["c1"], Some(t + Duration::seconds(62))).await;
    reply("cm-000004", &["d1"], Some(t + Duration::seconds(120))).await;
    reply("cm-000005", &["e1"], None).await;

    let up_to = async |kind, at: DateTime<Utc>| ids_up_to(&pool, &channel, "psid", kind, at, 200).await.unwrap();
    let watermark = t + Duration::seconds(60);
    assert_eq!(up_to(Seen, watermark).await, ["a1", "b1", "b2", "c1"]);
    assert_eq!(
        ids_up_to(&pool, &channel, "psid", Seen, watermark, 2).await.unwrap(),
        ["a1", "b1"],
        "oldest first"
    );
    assert!(
        ids_up_to(&pool, &channel, "other", Seen, watermark, 200)
            .await
            .unwrap()
            .is_empty()
    );

    let tell = async |kind, ids: &[&str], at| {
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        record(&pool, &channel, "psid", kind, &ids, at).await.unwrap()
    };
    tell(Received, &["a1", "b1"], watermark).await;
    assert_eq!(up_to(Received, watermark).await, ["b2", "c1"], "received already");
    assert_eq!(
        up_to(Seen, watermark).await,
        ["a1", "b1", "b2", "c1"],
        "received is not seen"
    );
    tell(Seen, &["a1"], watermark).await;
    assert_eq!(
        up_to(Received, watermark).await,
        ["b2", "c1"],
        "what was seen was received"
    );
    assert_eq!(up_to(Seen, watermark).await, ["b1", "b2", "c1"]);
    assert_eq!(
        up_to(Seen, t + Duration::hours(1)).await,
        ["b1", "b2", "c1", "d1"],
        "a reply still being sent waits for a later watermark"
    );
}
