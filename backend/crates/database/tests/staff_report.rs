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
        direction: Default::default(),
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

/// The report as it was computed before `staff_report_daily`: straight from the messages. The oracle of
/// [`kept_up_numbers_match_counting_the_messages`]. One change: "since our last message" goes by message order
/// (sent_at, id), not by the second, so a customer message of the same second stored before our reply is answered
/// by it.
const FROM_MESSAGES: &str = r#"WITH sent AS (
        SELECT m.id, m.staff_id, m.conversation_id, m.sent_at, c.customer_id,
               (m.sent_at AT TIME ZONE 'Asia/Ho_Chi_Minh')::date AS day
        FROM messages m JOIN conversations c ON c.id = m.conversation_id
        WHERE m.staff_id IS NOT NULL AND m.direction = 'outbound' AND m.delivery_status <> 'failed'
          AND m.sent_at >= $1 AND m.sent_at < $2 AND c.channel_id = ANY($3)
    ), people AS (
        SELECT s.staff_id, GROUPING(s.staff_id) AS g,
               count(DISTINCT (s.conversation_id, s.day)) AS interactions,
               count(DISTINCT s.customer_id) AS customers,
               count(DISTINCT s.customer_id) FILTER (WHERE cu.created_at >= $1) AS new_customers,
               count(DISTINCT s.customer_id) FILTER (WHERE cu.created_at < $1) AS old_customers
        FROM sent s JOIN customers cu ON cu.id = s.customer_id
        GROUP BY GROUPING SETS ((s.staff_id), ())
    ), waits AS (
        SELECT s.staff_id, EXTRACT(EPOCH FROM s.sent_at - w.first_in)::float8 AS secs
        FROM sent s
        CROSS JOIN LATERAL (
            SELECT p.direction FROM messages p
            WHERE p.conversation_id = s.conversation_id AND (p.sent_at, p.id) < (s.sent_at, s.id)
              AND p.delivery_status IS DISTINCT FROM 'failed'
            ORDER BY p.sent_at DESC, p.id DESC LIMIT 1) prev
        CROSS JOIN LATERAL (
            SELECT min(i.sent_at) AS first_in FROM messages i
            WHERE i.conversation_id = s.conversation_id AND i.direction = 'inbound'
              AND (i.sent_at, i.id) < (s.sent_at, s.id)
              AND NOT EXISTS (SELECT 1 FROM messages o
                              WHERE o.conversation_id = s.conversation_id AND o.direction = 'outbound'
                                AND o.delivery_status IS DISTINCT FROM 'failed'
                                AND (o.sent_at, o.id) > (i.sent_at, i.id) AND (o.sent_at, o.id) < (s.sent_at, s.id))) w
        WHERE prev.direction = 'inbound' AND w.first_in IS NOT NULL
    ), answers AS (
        SELECT staff_id, GROUPING(staff_id) AS g, round(avg(GREATEST(secs, 0)))::bigint AS avg_secs,
               count(*) AS replies
        FROM waits GROUP BY GROUPING SETS ((staff_id), ())
    )
    SELECT p.staff_id, p.interactions, p.customers, p.new_customers, p.old_customers, a.avg_secs,
           COALESCE(a.replies, 0)
    FROM people p LEFT JOIN answers a ON a.g = p.g AND a.staff_id IS NOT DISTINCT FROM p.staff_id
    ORDER BY p.g DESC, p.interactions DESC, p.staff_id"#;

type Row = (Option<i64>, i64, i64, i64, i64, Option<i64>, i64);

/// Messages written out of order, across Vietnam days, failing and sent again afterwards: the numbers the triggers
/// keep are those of counting the messages.
#[tokio::test]
#[ignore = "needs postgres"]
async fn kept_up_numbers_match_counting_the_messages() {
    let pool = database::testing::pool().await.expect("test database");
    let ch = unique("ch");
    let people = [
        staff(&pool, "An").await,
        staff(&pool, "Bình").await,
        staff(&pool, "Chi").await,
    ];
    let mut conversations = Vec::new();
    for _ in 0..4 {
        conversations.push(conversation(&pool, &ch).await.0);
    }
    // xorshift: the same messages on every run.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let start = Utc::now() - Duration::hours(60);
    let mut planned = Vec::new();
    for _ in 0..120 {
        let conv = conversations[next(4) as usize];
        let by = (next(2) == 0).then(|| people[next(3) as usize]);
        // Some at the same second, so the id decides.
        let at = start + Duration::seconds((next(3000) * 60) as i64);
        planned.push((conv, by, at));
    }
    // Written in an order of their own, as webhooks and replies arrive.
    for (conv, by, at) in &planned {
        say(&pool, &ch, *conv, *by, *at).await;
    }
    let ours: Vec<i64> = sqlx::query_scalar(
        "SELECT m.id FROM messages m JOIN conversations c ON c.id = m.conversation_id
         WHERE c.channel_id = $1 AND m.staff_id IS NOT NULL ORDER BY m.id",
    )
    .bind(&ch)
    .fetch_all(&pool)
    .await
    .unwrap();
    // Some fail after they were stored, some of those are sent again; then one person leaves.
    for id in &ours {
        if next(4) == 0 {
            sqlx::query("UPDATE messages SET delivery_status = 'failed' WHERE id = $1")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
            if next(3) == 0 {
                sqlx::query("UPDATE messages SET delivery_status = 'sending' WHERE id = $1")
                    .bind(id)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        }
    }
    let today = (Utc::now() + Duration::hours(7)).date_naive();
    let (from, to) = (
        database::assignment::vietnam_day(today - Duration::days(4)),
        database::assignment::vietnam_day(today + Duration::days(1)),
    );
    // Counted from the messages while every sender is known: the messages forget who sent them once the account is
    // deleted, the report does not (a_deleted_account_keeps_its_work_in_the_report).
    let expected: Vec<Row> = sqlx::query_as(FROM_MESSAGES)
        .bind(from)
        .bind(to)
        .bind(vec![ch.clone()])
        .fetch_all(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM staff WHERE id = $1")
        .bind(people[2])
        .execute(&pool)
        .await
        .unwrap();
    let r = staff_report::report(&pool, std::slice::from_ref(&ch), from, to)
        .await
        .unwrap();
    let got: Vec<Row> = std::iter::once(&r.total)
        .chain(&r.rows)
        .map(|x| {
            (
                x.staff_id,
                x.interactions,
                x.customers,
                x.new_customers,
                x.old_customers,
                x.avg_response_secs,
                x.replies,
            )
        })
        .collect();
    assert!(expected[0].6 > 5, "the test should have answers: {expected:?}");
    assert_eq!(got, expected);

    // The backfill of the migration (one pass, window functions) gives the waits the triggers kept.
    let differ: i64 = sqlx::query_scalar(BACKFILL_DIFFERS)
        .bind(&ch)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(differ, 0);
}

/// Counted replies of a channel whose kept wait is not what the backfill of migration 20261223000001 computes.
const BACKFILL_DIFFERS: &str = r#"SELECT count(*) FROM messages m
    JOIN conversations c ON c.id = m.conversation_id
    LEFT JOIN message_reply_waits k ON k.message_id = m.id
    LEFT JOIN (
        SELECT id, GREATEST(EXTRACT(EPOCH FROM sent_at - first_in), 0)::float8 AS w
        FROM (
            SELECT id, sent_at, staff_id, direction, prev,
                   min(sent_at) FILTER (WHERE direction = 'inbound') OVER (PARTITION BY conversation_id, run) AS first_in
            FROM (
                SELECT x.id, x.conversation_id, x.sent_at, x.direction, x.staff_id,
                       lag(x.direction) OVER w AS prev,
                       count(*) FILTER (WHERE x.direction = 'outbound')
                           OVER (w ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS run
                FROM messages x JOIN conversations xc ON xc.id = x.conversation_id
                WHERE xc.channel_id = $1 AND x.delivery_status IS DISTINCT FROM 'failed'
                WINDOW w AS (PARTITION BY x.conversation_id ORDER BY x.sent_at, x.id)
            ) s
        ) r
        WHERE r.staff_id IS NOT NULL AND r.direction = 'outbound' AND r.prev = 'inbound'
    ) b ON b.id = m.id
    WHERE c.channel_id = $1 AND m.staff_id IS NOT NULL AND m.direction = 'outbound'
      AND m.delivery_status <> 'failed' AND k.secs IS DISTINCT FROM b.w"#;

#[tokio::test]
#[ignore = "needs postgres"]
async fn a_deleted_account_keeps_its_work_in_the_report() {
    let pool = database::testing::pool().await.expect("test database");
    let ch = unique("ch");
    let (an, binh) = (staff(&pool, "An").await, staff(&pool, "Bình").await);
    let (conv, _, _) = conversation(&pool, &ch).await;
    let t0 = Utc::now() - Duration::minutes(30);
    let s = Duration::seconds;
    say(&pool, &ch, conv, None, t0).await;
    say(&pool, &ch, conv, Some(an), t0 + s(60)).await;
    say(&pool, &ch, conv, None, t0 + s(100)).await;
    say(&pool, &ch, conv, Some(binh), t0 + s(130)).await;
    let report = || async {
        staff_report::report(
            &pool,
            std::slice::from_ref(&ch),
            Utc::now() - Duration::hours(2),
            Utc::now() + Duration::hours(1),
        )
        .await
        .unwrap()
    };
    let before = report().await;
    assert_eq!((before.total.replies, before.total.avg_response_secs), (2, Some(45)));

    // An leaves and the account is deleted: the replies An sent stay counted, under "Nhân viên đã xóa".
    sqlx::query("DELETE FROM staff WHERE id = $1")
        .bind(an)
        .execute(&pool)
        .await
        .unwrap();
    let after = report().await;
    assert_eq!(
        (
            after.total.replies,
            after.total.avg_response_secs,
            after.total.interactions
        ),
        (
            before.total.replies,
            before.total.avg_response_secs,
            before.total.interactions
        ),
        "the totals do not change"
    );
    let gone = after.rows.iter().find(|r| r.staff_id == Some(an)).expect("still a row");
    assert_eq!(
        (gone.name.as_str(), gone.replies, gone.avg_response_secs),
        ("Nhân viên đã xóa", 1, Some(60))
    );
    let kept = after.rows.iter().find(|r| r.staff_id == Some(binh)).unwrap();
    assert_eq!((kept.name.as_str(), kept.replies), ("Bình", 1));
}
