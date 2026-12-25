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
    // A worker timing out must keep the full event, including a different message sent from the platform.
    let simultaneous = envelope(&channel, "oa-parallel", "outside while sending", Direction::Outbound);
    database::shop_review::defer(&pool, &simultaneous, "reply_still_in_flight", None)
        .await
        .unwrap();
    database::shop_review::defer(&pool, &echo, "reply_still_in_flight", None)
        .await
        .unwrap();
    assert!(outbound::mark_sent(&pool, reply_id, "test", "oa-2").await.unwrap());
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Ours);
    database::shop_review::reconcile(&pool).await.unwrap();
    assert_eq!(
        persist_shop_message(&pool, &simultaneous).await.unwrap(),
        ShopMessage::Known
    );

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
    assert_eq!(persist_shop_message(&pool, &same).await.unwrap(), ShopMessage::Deferred);
    assert_eq!(persist_shop_message(&pool, &same).await.unwrap(), ShopMessage::Deferred);
    let review_id: i64 =
        sqlx::query_scalar("SELECT id FROM shop_message_review WHERE channel_id = $1 AND external_message_id = 'oa-3'")
            .bind(&channel)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !database::shop_review::resolve(&pool, review_id, false).await.unwrap(),
        "matching text is not proof"
    );
    assert!(
        database::shop_review::resolve(&pool, review_id, true).await.unwrap(),
        "an operator can retain a separate identical message"
    );
    assert!(
        !database::shop_review::resolve(&pool, review_id, true).await.unwrap(),
        "resolving twice does not insert twice"
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM messages WHERE channel_id = $1 AND external_message_id = 'oa-3'")
            .bind(&channel)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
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
    // Two pictures with different platform ids cannot be declared duplicates just because both are pictures.
    sqlx::query(
        "UPDATE messages SET attachments = '[{\"id\":\"other-picture\",\"type\":\"image\"}]'::jsonb WHERE id = $1",
    )
    .bind(unsure_id)
    .execute(&pool)
    .await
    .unwrap();
    picture.external_message_id = "oa-6".into();
    picture.attachments[0].id = format!("{channel}-att-6");
    assert_eq!(
        persist_shop_message(&pool, &picture).await.unwrap(),
        ShopMessage::Deferred
    );
    let saved: (i64, sqlx::types::Json<MessageEnvelope>) = sqlx::query_as(
        "SELECT id, envelope FROM shop_message_review WHERE channel_id = $1 AND external_message_id = 'oa-6'",
    )
    .bind(&channel)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved.1.0, picture, "the complete event and media source survive");
    // Only a subsequently confirmed platform id is sufficient to discard the separate inbox copy.
    sqlx::query("UPDATE messages SET provider_message_id = 'oa-6' WHERE id = $1")
        .bind(unsure_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(database::shop_review::resolve(&pool, saved.0, false).await.unwrap());
    let copies: i64 =
        sqlx::query_scalar("SELECT count(*) FROM messages WHERE channel_id = $1 AND external_message_id = 'oa-6'")
            .bind(&channel)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(copies, 0, "the confirmed echo is not inserted again");

    // The agent's own way to settle it: "Đã gửi" on the unknown reply takes the held event as its echo.
    let count_of = |id: &'static str| {
        let pool = pool.clone();
        let channel = channel.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM messages WHERE channel_id = $1 AND external_message_id = $2",
            )
            .bind(&channel)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    // The reply of the picture tests above is unknown still: settled first, the next replies are sent one by one.
    outbound::dismiss(&pool, &scope, unsure_id).await.unwrap();
    let confirmed_id = unknown_reply(&pool, &scope, conversation, "shop-3", "Dạ shop gửi giá ạ").await;
    let echo = envelope(&channel, "oa-7", "Dạ shop gửi giá ạ", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Deferred);
    assert!(matches!(
        outbound::confirm_sent(&pool, &scope, confirmed_id).await.unwrap(),
        outbound::ReplyChange::Changed(_)
    ));
    let resolution: Option<String> = sqlx::query_scalar(
        "SELECT resolution FROM shop_message_review WHERE channel_id = $1 AND external_message_id = 'oa-7'",
    )
    .bind(&channel)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(resolution.as_deref(), Some("confirmed_echo_by_agent"));
    assert_eq!(
        persist_shop_message(&pool, &echo).await.unwrap(),
        ShopMessage::Ours,
        "Zalo sending it again is known as ours"
    );
    database::shop_review::reconcile(&pool).await.unwrap();
    assert_eq!(count_of("oa-7").await, 0, "confirmed: never a second copy of the reply");

    // "Bỏ qua" says nothing about whether it arrived: the held event waits for an operator, it is not stored.
    let dismissed_id = unknown_reply(&pool, &scope, conversation, "shop-4", "Shop đã nhận ạ").await;
    let echo = envelope(&channel, "oa-8", "Shop đã nhận ạ", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Deferred);
    assert!(matches!(
        outbound::dismiss(&pool, &scope, dismissed_id).await.unwrap(),
        outbound::ReplyChange::Changed(_)
    ));
    let held: i64 =
        sqlx::query_scalar("SELECT id FROM shop_message_review WHERE channel_id = $1 AND external_message_id = 'oa-8'")
            .bind(&channel)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!database::shop_review::resolve(&pool, held, false).await.unwrap());
    assert_eq!(count_of("oa-8").await, 0, "dismissed: not stored by itself");
    assert!(database::shop_review::resolve(&pool, held, true).await.unwrap());
    assert_eq!(count_of("oa-8").await, 1, "an operator stores it once");

    // The echo first comes while the reply is still being sent, and is held without a reply to point at. The reply
    // then ends "Chưa rõ đã gửi": looked at again, the held event points at it, and "Đã gửi" takes it as its echo.
    let reply = NewReply {
        client_message_id: "shop-6",
        content: "Dạ shop kiểm tra kho ạ",
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id: None,
    };
    let CreateReply::Created(created) = create_reply(&pool, &scope, conversation, &reply).await.unwrap() else {
        panic!("reply not created");
    };
    let late_id = created.id.unwrap();
    sqlx::query("UPDATE messages SET claimed_by = 'test', claimed_at = now() WHERE id = $1")
        .bind(late_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(outbound::begin_send(&pool, late_id, "test", 1).await.unwrap());
    let echo = envelope(&channel, "oa-11", "Dạ shop kiểm tra kho ạ", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Wait);
    database::shop_review::defer(&pool, &echo, "reply_still_in_flight", None)
        .await
        .unwrap();
    assert!(outbound::mark_unknown(&pool, late_id, "test", "lost").await.unwrap());
    sqlx::query(
        "UPDATE shop_message_review SET next_check_at = now() WHERE channel_id = $1 AND external_message_id = 'oa-11'",
    )
    .bind(&channel)
    .execute(&pool)
    .await
    .unwrap();
    database::shop_review::reconcile(&pool).await.unwrap();
    let suspected: Option<i64> = sqlx::query_scalar(
        "SELECT suspected_reply_id FROM shop_message_review WHERE channel_id = $1 AND external_message_id = 'oa-11'",
    )
    .bind(&channel)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(suspected, Some(late_id), "the held event now points at the reply");
    assert!(matches!(
        outbound::confirm_sent(&pool, &scope, late_id).await.unwrap(),
        outbound::ReplyChange::Changed(_)
    ));
    database::shop_review::reconcile(&pool).await.unwrap();
    assert_eq!(
        count_of("oa-11").await,
        0,
        "held while sending, confirmed later: never a second copy"
    );

    // Held while the reply was being sent, the reply then "Chưa rõ", and the agent says "Đã gửi" before the held
    // event is looked at again (so it points at no reply yet): taken as the echo all the same.
    let quick_id = sending_reply(&pool, &scope, conversation, "shop-8", "Dạ mai shop giao ạ").await;
    let echo = envelope(&channel, "oa-13", "Dạ mai shop giao ạ", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Wait);
    database::shop_review::defer(&pool, &echo, "reply_still_in_flight", None)
        .await
        .unwrap();
    assert!(outbound::mark_unknown(&pool, quick_id, "test", "lost").await.unwrap());
    assert!(matches!(
        outbound::confirm_sent(&pool, &scope, quick_id).await.unwrap(),
        outbound::ReplyChange::Changed(_)
    ));
    sqlx::query("UPDATE shop_message_review SET next_check_at = now() WHERE channel_id = $1")
        .bind(&channel)
        .execute(&pool)
        .await
        .unwrap();
    database::shop_review::reconcile(&pool).await.unwrap();
    assert_eq!(
        count_of("oa-13").await,
        0,
        "confirmed before it was looked at again: still one copy"
    );

    // "Bỏ qua" first, the echo after: a reply nobody waits for any more holds nothing; stored as the shop's.
    let dismissed_first = unknown_reply(&pool, &scope, conversation, "shop-7", "Dạ shop hẹn mai giao ạ").await;
    outbound::dismiss(&pool, &scope, dismissed_first).await.unwrap();
    let echo = envelope(&channel, "oa-12", "Dạ shop hẹn mai giao ạ", Direction::Outbound);
    assert!(matches!(
        persist_shop_message(&pool, &echo).await.unwrap(),
        ShopMessage::Stored(_)
    ));

    // The same words long after the reply was sent: a new message of the shop, not held. "Dạ" a day later.
    let old_id = unknown_reply(&pool, &scope, conversation, "shop-9", "Dạ").await;
    sqlx::query("UPDATE messages SET unsure_sent_at = now() - interval '1 day' WHERE id = $1")
        .bind(old_id)
        .execute(&pool)
        .await
        .unwrap();
    let later = envelope(&channel, "oa-14", "Dạ", Direction::Outbound);
    assert!(matches!(
        persist_shop_message(&pool, &later).await.unwrap(),
        ShopMessage::Stored(_)
    ));
    outbound::dismiss(&pool, &scope, old_id).await.unwrap();

    // Held as looking like R1, R1 then dismissed, but the event turns out to be the echo of a later reply R2 with
    // the same words: settled as ours, not held for an operator.
    let r1 = unknown_reply(&pool, &scope, conversation, "shop-10", "Dạ vâng").await;
    let echo = envelope(&channel, "oa-15", "Dạ vâng", Direction::Outbound);
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Deferred);
    outbound::dismiss(&pool, &scope, r1).await.unwrap();
    let r2 = sending_reply(&pool, &scope, conversation, "shop-11", "Dạ vâng").await;
    assert!(outbound::mark_part_sent(&pool, r2, "test", "oa-15", 1).await.unwrap());
    let held: i64 = sqlx::query_scalar(
        "SELECT id FROM shop_message_review WHERE channel_id = $1 AND external_message_id = 'oa-15'",
    )
    .bind(&channel)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        database::shop_review::resolve(&pool, held, false).await.unwrap(),
        "settled, not held"
    );
    assert_eq!(count_of("oa-15").await, 0);

    // Messenger: a picture sent from the Page inbox has none of our keys, so it is never taken for a reply of ours,
    // not even one left "Chưa rõ" with pictures.
    let pictures = unknown_reply(&pool, &scope, conversation, "shop-12", "Ảnh shop gửi").await;
    sqlx::query("UPDATE messages SET attachments = (SELECT attachments FROM messages WHERE id = $2) WHERE id = $1")
        .bind(pictures)
        .bind(unsure_id)
        .execute(&pool)
        .await
        .unwrap();
    let mut page_inbox = envelope(&channel, "m_20", "", Direction::Outbound);
    page_inbox.platform = "facebook".into();
    page_inbox.attachments = vec![contracts::EnvelopeAttachment {
        kind: contracts::AttachmentKind::Image,
        ..Default::default()
    }];
    assert!(matches!(
        persist_shop_message(&pool, &page_inbox).await.unwrap(),
        ShopMessage::Stored(_)
    ));
    outbound::dismiss(&pool, &scope, pictures).await.unwrap();

    // Messenger: the echo carries our key of the part (metadata). Ours whatever its words, and proof that the part
    // left "Chưa rõ đã gửi" arrived.
    let lost = unknown_reply(&pool, &scope, conversation, "shop-5", "Dạ em gửi địa chỉ").await;
    let key: String = sqlx::query_scalar("SELECT external_message_id FROM messages WHERE id = $1")
        .bind(lost)
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut echo = envelope(&channel, "m_9", "Messenger shows other words", Direction::Outbound);
    echo.raw_payload =
        serde_json::json!({ "message": { "is_echo": true, "mid": "m_9", "metadata": format!("{channel}:{key}#0") } });
    assert_eq!(persist_shop_message(&pool, &echo).await.unwrap(), ShopMessage::Ours);
    let (status, parts): (String, Vec<String>) =
        sqlx::query_as("SELECT delivery_status, provider_part_ids FROM messages WHERE id = $1")
            .bind(lost)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), parts), ("sent", vec!["m_9".to_string()]));
    assert_eq!(count_of("m_9").await, 0, "never a copy of its own");
    assert_eq!(
        persist_shop_message(&pool, &echo).await.unwrap(),
        ShopMessage::Ours,
        "sent again: still ours"
    );
    // A key of another channel is not ours.
    let mut stranger = envelope(&channel, "m_10", "Khác", Direction::Outbound);
    stranger.raw_payload = serde_json::json!({ "message": { "metadata": format!("other-channel:{key}#0") } });
    assert!(matches!(
        persist_shop_message(&pool, &stranger).await.unwrap(),
        ShopMessage::Stored(_)
    ));
}

/// A reply of the conversation being sent: its part is on its way, no answer yet.
async fn sending_reply(pool: &sqlx::PgPool, scope: &[String], conversation: i64, client: &str, content: &str) -> i64 {
    let reply = NewReply {
        client_message_id: client,
        content,
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id: None,
    };
    let CreateReply::Created(created) = create_reply(pool, scope, conversation, &reply).await.unwrap() else {
        panic!("reply not created");
    };
    let id = created.id.unwrap();
    sqlx::query("UPDATE messages SET claimed_by = 'test', claimed_at = now() WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert!(outbound::begin_send(pool, id, "test", 1).await.unwrap());
    id
}

/// A reply of the conversation sent and lost: "Chưa rõ đã gửi".
async fn unknown_reply(pool: &sqlx::PgPool, scope: &[String], conversation: i64, client: &str, content: &str) -> i64 {
    let id = sending_reply(pool, scope, conversation, client, content).await;
    assert!(outbound::mark_unknown(pool, id, "test", "lost").await.unwrap());
    id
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
