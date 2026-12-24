//! `persist_one` and `persist_batch` must apply the same business rules.
//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.
//! Random ids per test, so it runs against a database that already has data.

use chrono::{DateTime, Duration, Utc};
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{ingest::persist_one, ingest_batch::persist_batch};
use sqlx::PgPool;

const CHANNEL: &str = "oa-test-001";

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn env(run: &str, n: u32, sent_at: DateTime<Utc>) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: format!("trace-{run}-{n}"),
        platform: "mock".into(),
        channel_id: CHANNEL.into(),
        external_message_id: format!("{run}-m{n}"),
        external_customer_id: format!("{run}-cust"),
        external_conversation_id: format!("{run}-conv"),
        content: format!("msg {n}"),
        sent_at,
        received_at: Utc::now(),
        raw_payload: serde_json::json!({ "n": n }),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    }
}

/// (unread_count, last_message_external_id, outbox events)
async fn state(pool: &PgPool, run: &str) -> (i32, Option<String>, i64) {
    let r = sqlx::query!(
        r#"SELECT c.unread_count, c.last_message_external_id,
                (SELECT count(*) FROM outbox_events o WHERE o.aggregate_id = c.id) AS "events!"
         FROM conversations c WHERE c.channel_id = $1 AND c.external_conversation_id = $2"#,
        CHANNEL,
        format!("{run}-conv"),
    )
    .fetch_one(pool)
    .await
    .expect("conversation");
    (r.unread_count, r.last_message_external_id, r.events)
}

fn run_id(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn batch_dedups_inside_the_batch_and_against_the_db() {
    let pool = pool().await;
    let run = run_id("dedup");
    let t = Utc::now() - Duration::minutes(10);

    // m1 twice in the same batch + m2.
    let r = persist_batch(
        &pool,
        &[env(&run, 1, t), env(&run, 1, t), env(&run, 2, t + Duration::seconds(1))],
    )
    .await
    .expect("batch 1");
    assert_eq!(r.inserted, 2);
    assert!(r.outcomes[0].inserted && !r.outcomes[1].inserted && r.outcomes[2].inserted);

    // Job redelivery: nothing changes.
    let r = persist_batch(&pool, &[env(&run, 1, t), env(&run, 2, t + Duration::seconds(1))])
        .await
        .expect("replay");
    assert_eq!(r.inserted, 0);

    assert_eq!(state(&pool, &run).await, (2, Some(format!("{run}-m2")), 2));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn batch_last_message_only_moves_forward() {
    let pool = pool().await;
    let run = run_id("order");
    let t = Utc::now() - Duration::minutes(10);

    // Newest first, then an older message arrives late in a second batch.
    persist_batch(
        &pool,
        &[
            env(&run, 3, t + Duration::seconds(3)),
            env(&run, 2, t + Duration::seconds(2)),
        ],
    )
    .await
    .expect("batch 1");
    persist_batch(&pool, &[env(&run, 1, t)]).await.expect("late batch");

    let (unread, last, events) = state(&pool, &run).await;
    assert_eq!((unread, events), (3, 3));
    assert_eq!(
        last,
        Some(format!("{run}-m3")),
        "a late message must not become the last message"
    );
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn both_modes_respect_the_read_watermark() {
    for mode in ["one", "batch"] {
        let pool = pool().await;
        let run = run_id(mode);
        let t = Utc::now() - Duration::minutes(10);
        let store = |e: MessageEnvelope| {
            let pool = pool.clone();
            async move {
                if mode == "one" {
                    persist_one(&pool, &e).await.expect("persist_one");
                } else {
                    persist_batch(&pool, &[e]).await.expect("persist_batch");
                }
            }
        };

        store(env(&run, 2, t + Duration::seconds(2))).await;
        let conv_id = sqlx::query_scalar!(
            "SELECT id FROM conversations WHERE external_conversation_id = $1",
            format!("{run}-conv")
        )
        .fetch_one(&pool)
        .await
        .expect("conv id");
        database::read::mark_read(&pool, &[CHANNEL.to_string()], conv_id)
            .await
            .expect("mark read");

        // Older than the watermark: already "read", must not bump unread.
        store(env(&run, 1, t + Duration::seconds(1))).await;
        assert_eq!(
            state(&pool, &run).await.0,
            0,
            "mode {mode}: message below watermark counted as unread"
        );

        // Newer than the watermark: unread.
        store(env(&run, 3, t + Duration::seconds(3))).await;
        assert_eq!(state(&pool, &run).await.0, 1, "mode {mode}: new message not counted");
    }
}
