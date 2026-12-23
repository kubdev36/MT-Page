//! Báo cáo nhân viên > Tương tác theo nhân viên. Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. The test uses its own channel, so its totals are its own.

use chrono::{DateTime, Duration, Utc};
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{ingest_batch::persist_batch, staff_report};
use sqlx::PgPool;

fn unique(tag: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("it-{tag}-{}{n}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

/// A conversation of a new customer, with their first message now. Returns (conversation, customer, message).
async fn conversation(pool: &PgPool, channel: &str) -> (i64, i64, i64) {
    let who = unique("c");
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: unique("m"),
        external_customer_id: who.clone(),
        external_conversation_id: who.clone(),
        content: "hi".into(),
        sent_at: Utc::now(),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
    };
    persist_batch(pool, &[env]).await.unwrap();
    sqlx::query_as(
        "SELECT c.id, c.customer_id, m.id FROM conversations c JOIN messages m ON m.conversation_id = c.id
         WHERE c.channel_id = $1 AND c.external_conversation_id = $2",
    )
    .bind(channel)
    .bind(&who)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn staff(pool: &PgPool, name: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO staff (username, display_name, group_id)
         VALUES ($1, $2, (SELECT id FROM permission_groups WHERE kind = 'agent' LIMIT 1)) RETURNING id",
    )
    .bind(unique("s"))
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// A message: from the customer (`by: None`) or from a person.
async fn say(pool: &PgPool, channel: &str, conversation: i64, by: Option<i64>, at: DateTime<Utc>) {
    sqlx::query(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction, content,
                               sent_at, received_at, source, trace_id, raw_payload, staff_id, delivery_status)
         VALUES ($1, $2, $3, 'x', $4, 'tin', $5, $5, 'test', 't', '{}', $6, CASE WHEN $6 IS NULL THEN NULL ELSE 'sent' END)",
    )
    .bind(channel)
    .bind(unique("m"))
    .bind(conversation)
    .bind(if by.is_some() { "outbound" } else { "inbound" })
    .bind(at)
    .bind(by)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn counted_by_person_and_once_in_the_total() {
    let pool = database::testing::pool().await.expect("test database");
    let ch = unique("ch");
    let (a, b) = (staff(&pool, "An").await, staff(&pool, "Bình").await);
    let (new_conv, new_customer, first) = conversation(&pool, &ch).await;
    let (old_conv, old_customer, _) = conversation(&pool, &ch).await;
    sqlx::query("UPDATE customers SET created_at = now() - interval '10 days' WHERE id = $1")
        .bind(old_customer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO customer_phones (customer_id, phone, first_message_id, first_seen_at) VALUES ($1, '0901234567', $2, now())")
        .bind(new_customer)
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();

    let t0 = Utc::now() - Duration::minutes(30);
    let s = Duration::seconds;
    // An answers after 2 minutes and writes again (no answer), Bình answers the next message after 1 minute.
    say(&pool, &ch, new_conv, None, t0).await;
    say(&pool, &ch, new_conv, Some(a), t0 + s(120)).await;
    say(&pool, &ch, new_conv, Some(a), t0 + s(130)).await;
    say(&pool, &ch, new_conv, None, t0 + s(200)).await;
    say(&pool, &ch, new_conv, None, t0 + s(230)).await;
    say(&pool, &ch, new_conv, Some(b), t0 + s(260)).await;
    // The old customer: An answers after 10 seconds.
    say(&pool, &ch, old_conv, None, t0).await;
    say(&pool, &ch, old_conv, Some(a), t0 + s(10)).await;

    let r = staff_report::report(
        &pool,
        std::slice::from_ref(&ch),
        Utc::now() - Duration::hours(2),
        Utc::now() + Duration::hours(1),
    )
    .await
    .unwrap();
    assert_eq!(r.rows.len(), 2);
    let (ra, rb) = (&r.rows[0], &r.rows[1]);
    assert_eq!((ra.staff_id, ra.name.as_str()), (Some(a), "An"));
    assert_eq!(
        (ra.interactions, ra.customers, ra.new_customers, ra.old_customers),
        (2, 2, 1, 1)
    );
    assert_eq!((ra.phones, ra.replies, ra.avg_response_secs), (1, 2, Some(65)));
    assert_eq!(rb.staff_id, Some(b));
    assert_eq!(
        (rb.interactions, rb.customers, rb.new_customers, rb.old_customers),
        (1, 1, 1, 0)
    );
    assert_eq!((rb.phones, rb.replies, rb.avg_response_secs), (1, 1, Some(60)));
    // A customer, a phone, a conversation's day: once.
    let t = &r.total;
    assert_eq!((t.staff_id, t.name.as_str()), (None, "Tổng"));
    assert_eq!(
        (t.interactions, t.customers, t.new_customers, t.old_customers, t.phones),
        (2, 2, 1, 1, 1)
    );
    assert_eq!((t.replies, t.avg_response_secs), (3, Some(63)));

    // Another page: nothing, the total still there.
    let none = staff_report::report(&pool, &[unique("ch")], Utc::now() - Duration::hours(2), Utc::now())
        .await
        .unwrap();
    assert!(none.rows.is_empty());
    assert_eq!((none.total.interactions, none.total.avg_response_secs), (0, None));
}

/// A reply of a person that failed to go out: the customer never got it.
async fn failed(pool: &PgPool, channel: &str, conversation: i64, by: i64, at: DateTime<Utc>) {
    sqlx::query(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction, content,
                               sent_at, received_at, source, trace_id, raw_payload, staff_id, delivery_status)
         VALUES ($1, $2, $3, 'x', 'outbound', 'tin', $4, $4, 'test', 't', '{}', $5, 'failed')",
    )
    .bind(channel)
    .bind(unique("m"))
    .bind(conversation)
    .bind(at)
    .bind(by)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "needs postgres"]
async fn a_reply_that_failed_does_not_hide_the_one_sent_again() {
    let pool = database::testing::pool().await.expect("test database");
    let ch = unique("ch");
    let a = staff(&pool, "An").await;
    let (conv, _, _) = conversation(&pool, &ch).await;

    let t0 = Utc::now() - Duration::minutes(30);
    let s = Duration::seconds;
    // The customer at t0, An's reply fails after 5 minutes, An sends it again after 6: answered in 6 minutes.
    say(&pool, &ch, conv, None, t0).await;
    failed(&pool, &ch, conv, a, t0 + s(300)).await;
    say(&pool, &ch, conv, Some(a), t0 + s(360)).await;

    let r = staff_report::report(
        &pool,
        std::slice::from_ref(&ch),
        Utc::now() - Duration::hours(2),
        Utc::now() + Duration::hours(1),
    )
    .await
    .unwrap();
    assert_eq!(r.rows.len(), 1);
    assert_eq!(
        (r.rows[0].interactions, r.rows[0].replies, r.rows[0].avg_response_secs),
        (1, 1, Some(360))
    );
}
