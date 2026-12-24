//! ADR-030: what a page sends from outside MTMPage is shown once, and the platform's echo of our own reply is not
//! shown twice; the platform's name of a customer never replaces a staff member's.
//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::Utc;
use contracts::{AttachmentKind, Direction, ENVELOPE_SCHEMA_VERSION, EnvelopeAttachment, MessageEnvelope};
use database::{
    contacts,
    ingest::persist_one,
    outbound::{self, CreateReply, NewReply, ShopMessage, create_reply, persist_shop_message},
    read::list_conversations,
};

fn envelope(channel: &str, id: &str, content: &str, direction: Direction) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "zalo_oa".into(),
        channel_id: channel.into(),
        external_message_id: id.into(),
        external_customer_id: "u1".into(),
        external_conversation_id: "u1".into(),
        content: content.into(),
        sent_at: Utc::now(),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction,
    }
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_shop_message_is_stored_once_and_our_echo_never() {
    let pool = database::testing::pool().await.expect("test database");
    let channel = format!("it-shop-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = [channel.clone()];
    persist_one(
        &pool,
        &envelope(&channel, "in-1", "còn hàng không?", Direction::Inbound),
    )
    .await
    .unwrap();
    let conversation = list_conversations(&pool, &scope, None, 1).await.unwrap().items[0].id;

    // Written in the platform's own inbox: shown as sent, by nobody.
    let outside = envelope(&channel, "oa-1", "Dạ còn ạ", Direction::Outbound);
    let ShopMessage::Stored(id) = persist_shop_message(&pool, &outside).await.unwrap() else {
        panic!("not stored");
    };
    let row = sqlx::query!(
        "SELECT direction, delivery_status, staff_id, provider_message_id FROM messages WHERE id = $1",
        id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.direction, "outbound");
    assert_eq!(row.delivery_status.as_deref(), Some("sent"));
    assert_eq!(row.staff_id, None);
    assert_eq!(row.provider_message_id.as_deref(), Some("oa-1"));
    assert_eq!(persist_shop_message(&pool, &outside).await.unwrap(), ShopMessage::Known);
    let last = list_conversations(&pool, &scope, None, 1).await.unwrap().items[0].clone();
    assert_eq!(last.last_message_preview.as_deref(), Some("Dạ còn ạ"));

    // A reply of MTMPage on its way: its echo may come before its id is recorded.
    let reply = NewReply {
        client_message_id: "shop-1",
        content: "Giá 5 triệu",
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id: None,
    };
    let CreateReply::Created(created) = create_reply(&pool, &scope, conversation, &reply).await.unwrap() else {
        panic!("reply not created");
    };
    let reply_id = created.id.unwrap();
    sqlx::query!(
        "UPDATE messages SET claimed_by = 'test', claimed_at = now() WHERE id = $1",
        reply_id
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(outbound::begin_send(&pool, reply_id, "test", 1).await.unwrap());
    let echo = envelope(&channel, "oa-2", "Giá 5 triệu", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Wait);
    assert!(outbound::mark_sent(&pool, reply_id, "test", "oa-2").await.unwrap());
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Ours);

    // A reply whose outcome is unknown: an echo that looks like it is left to the agent, another message is not.
    let reply = NewReply {
        client_message_id: "shop-2",
        content: "Shop gửi ảnh nhé",
        ..reply
    };
    let CreateReply::Created(created) = create_reply(&pool, &scope, conversation, &reply).await.unwrap() else {
        panic!("reply not created");
    };
    let unsure_id = created.id.unwrap();
    sqlx::query!(
        "UPDATE messages SET claimed_by = 'test', claimed_at = now() WHERE id = $1",
        unsure_id
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(outbound::begin_send(&pool, unsure_id, "test", 1).await.unwrap());
    assert!(outbound::mark_unknown(&pool, unsure_id, "test", "lost").await.unwrap());
    let same = envelope(&channel, "oa-3", "Shop gửi ảnh nhé", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &same).await.unwrap(), ShopMessage::Ours);
    let other = envelope(&channel, "oa-4", "Cảm ơn anh", Direction::Outbound);
    assert!(matches!(
        persist_shop_message(&pool, &other).await.unwrap(),
        ShopMessage::Stored(_)
    ));
    let mut picture = envelope(&channel, "oa-5", "", Direction::Outbound);
    picture.attachments = vec![EnvelopeAttachment {
        id: format!("{channel}-att-5"),
        kind: AttachmentKind::Image,
        source_url: Some("https://example.test/a.jpg".into()),
        ..Default::default()
    }];
    assert!(
        matches!(
            persist_shop_message(&pool, &picture).await.unwrap(),
            ShopMessage::Stored(_)
        ),
        "the unknown reply has no attachment"
    );
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn the_platform_name_is_taken_once_and_never_over_a_staff_one() {
    let pool = database::testing::pool().await.expect("test database");
    let channel = format!("it-names-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
    let scope = [channel.clone()];
    for user in ["u1", "u2", "u3"] {
        let mut env = envelope(&channel, &format!("in-{user}"), "chào shop", Direction::Inbound);
        env.external_customer_id = user.into();
        env.external_conversation_id = user.into();
        persist_one(&pool, &env).await.unwrap();
    }
    let unnamed = contacts::unnamed(&pool, &scope, 10).await.unwrap();
    assert_eq!(
        unnamed
            .iter()
            .map(|c| c.external_customer_id.as_str())
            .collect::<Vec<_>>(),
        ["u3", "u2", "u1"]
    );
    let id = |user: &str| unnamed.iter().find(|c| c.external_customer_id == user).unwrap().id;

    assert!(
        contacts::platform_name(&pool, id("u1"), Some("  Lan Anh  "))
            .await
            .unwrap()
    );
    // Zalo would not tell: not asked again.
    assert!(!contacts::platform_name(&pool, id("u2"), None).await.unwrap());
    // A staff member named this one in between.
    sqlx::query!("UPDATE customers SET name = 'Chị Hoa' WHERE id = $1", id("u3"))
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !contacts::platform_name(&pool, id("u3"), Some("Hoa Nguyễn"))
            .await
            .unwrap()
    );

    let names: Vec<(String, Option<String>)> = sqlx::query!(
        "SELECT external_customer_id, name FROM customers WHERE channel_id = $1 ORDER BY external_customer_id",
        channel
    )
    .fetch_all(&pool)
    .await
    .unwrap()
    .into_iter()
    .map(|r| (r.external_customer_id, r.name))
    .collect();
    assert_eq!(
        names,
        [
            ("u1".to_string(), Some("Lan Anh".to_string())),
            ("u2".to_string(), None),
            ("u3".to_string(), Some("Chị Hoa".to_string())),
        ]
    );
    assert!(contacts::unnamed(&pool, &scope, 10).await.unwrap().is_empty());
    let events = sqlx::query_scalar!(
        "SELECT count(*) FROM outbox_events WHERE event_type = 'customer.updated' AND aggregate_id IN
             (SELECT id FROM conversations WHERE channel_id = $1)",
        channel
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, Some(1), "only the name taken is announced");
}
