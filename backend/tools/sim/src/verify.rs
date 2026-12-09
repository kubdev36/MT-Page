use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use anyhow::Context;
use clap::Args;
use common::AppConfig;
use sqlx::PgPool;

use crate::{percentile, run_dir};

#[derive(Args)]
pub struct VerifyArgs {
    #[arg(long)]
    pub run: String,
    /// Max seconds to wait for the queue and outbox to drain before checking.
    #[arg(long, default_value_t = 60)]
    pub wait: u64,
}

pub async fn run(args: VerifyArgs) -> anyhow::Result<()> {
    let cfg = AppConfig::load()?;
    let pool = PgPool::connect(&cfg.database_url).await.context("connect postgres")?;
    let run = &args.run;
    let like = format!("{run}-%");
    let key_like = format!("%:{run}-%");

    let accepted_path = run_dir(run).join("accepted.txt");
    let accepted: BTreeSet<String> = std::fs::read_to_string(&accepted_path)
        .with_context(|| format!("read {}", accepted_path.display()))?
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();

    // 1. Wait until no job of this run is still pending/running and the outbox is empty.
    let started = Instant::now();
    loop {
        let (open_jobs, unpublished): (i64, i64) = sqlx::query_as(
            "SELECT
               (SELECT count(*) FROM apalis.jobs WHERE idempotency_key LIKE $1
                  AND (status IN ('Pending','Queued','Running') OR (status = 'Failed' AND attempts < max_attempts))),
               (SELECT count(*) FROM outbox_events o JOIN messages m ON m.id = o.message_id
                  WHERE m.external_message_id LIKE $2 AND o.published_at IS NULL)",
        )
        .bind(&key_like)
        .bind(&like)
        .fetch_one(&pool)
        .await?;
        if open_jobs == 0 && unpublished == 0 {
            println!("drained after {:.1}s", started.elapsed().as_secs_f64());
            break;
        }
        if started.elapsed() > Duration::from_secs(args.wait) {
            println!("WARN not drained after {}s: open_jobs={open_jobs} unpublished_outbox={unpublished}", args.wait);
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // 2. Compare ID sets.
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT external_message_id FROM messages WHERE external_message_id LIKE $1")
            .bind(&like)
            .fetch_all(&pool)
            .await?;
    let stored_set: BTreeSet<String> = stored.iter().cloned().collect();
    let missing: Vec<&String> = accepted.difference(&stored_set).collect();
    let extra: Vec<&String> = stored_set.difference(&accepted).collect();
    let dup_rows = stored.len() - stored_set.len();

    // 3. Side effects exactly once.
    let (outbox_events, outbox_unpublished): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE o.published_at IS NULL)
         FROM outbox_events o JOIN messages m ON m.id = o.message_id
         WHERE m.external_message_id LIKE $1",
    )
    .bind(&like)
    .fetch_one(&pool)
    .await?;
    let (conversations, unread_sum, wrong_last): (i64, i64, i64) = sqlx::query_as(
        "WITH conv AS (
            SELECT c.id, c.unread_count, c.last_message_external_id,
                   (SELECT m.external_message_id FROM messages m WHERE m.conversation_id = c.id
                     ORDER BY m.sent_at DESC, m.external_message_id DESC LIMIT 1) AS expected_last
            FROM conversations c WHERE c.external_conversation_id LIKE $1
         )
         SELECT count(*), coalesce(sum(unread_count), 0)::bigint,
                count(*) FILTER (WHERE last_message_external_id IS DISTINCT FROM expected_last)
         FROM conv",
    )
    .bind(&like)
    .fetch_one(&pool)
    .await?;
    let failed_jobs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM apalis.jobs WHERE idempotency_key LIKE $1 AND status IN ('Failed','Killed') AND attempts >= max_attempts",
    )
    .bind(&key_like)
    .fetch_one(&pool)
    .await?;

    // 4. Persistence latency: API received (host clock) -> COMMIT (PG clock, exact commit time when
    //    track_commit_timestamp is on; otherwise falls back to the start of the writing transaction).
    let skew_ms = crate::stages::clock_skew_ms(&pool).await?;
    let mut persist_ms: Vec<f64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM coalesce(pg_xact_commit_timestamp(xmin), persisted_at) - received_at)::float8 * 1000 - $2
         FROM messages WHERE external_message_id LIKE $1",
    )
    .bind(&like)
    .bind(skew_ms)
    .fetch_all(&pool)
    .await?;
    persist_ms.sort_by(|a, b| a.total_cmp(b));
    // Throughput: messages / (first webhook received -> last message committed).
    let span_s: Option<f64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM max(coalesce(pg_xact_commit_timestamp(xmin), persisted_at)) - min(received_at))::float8 - $2 / 1000
         FROM messages WHERE external_message_id LIKE $1",
    )
    .bind(&like)
    .bind(skew_ms)
    .fetch_one(&pool)
    .await?;

    let stored_n = stored_set.len() as i64;
    let checks = [
        ("every accepted id is stored (missing = 0)", missing.is_empty()),
        ("no duplicate message rows", dup_rows == 0),
        ("exactly one outbox event per message", outbox_events == stored_n),
        ("outbox fully published", outbox_unpublished == 0),
        ("unread sum == messages (no reads in test)", unread_sum == stored_n),
        ("last message of each conversation is the newest", wrong_last == 0),
        ("no job ended in DLQ", failed_jobs == 0),
    ];

    println!("--- verify {run}");
    println!(
        "accepted={} stored={} missing={} extra={} dup_rows={dup_rows} outbox={outbox_events} (unpublished {outbox_unpublished}) conversations={conversations} unread_sum={unread_sum} dlq_jobs={failed_jobs}",
        accepted.len(),
        stored_set.len(),
        missing.len(),
        extra.len()
    );
    if !missing.is_empty() {
        println!("missing ids (first 20): {:?}", missing.iter().take(20).collect::<Vec<_>>());
    }
    if !extra.is_empty() {
        println!("note: {} stored ids never got a 200 (e.g. response lost/timeout); not a loss", extra.len());
    }
    println!(
        "persistence latency (received -> committed) p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
        percentile(&persist_ms, 0.50),
        percentile(&persist_ms, 0.95),
        percentile(&persist_ms, 0.99),
        persist_ms.last().copied().unwrap_or(f64::NAN)
    );
    if let Some(span) = span_s.filter(|s| *s > 0.0) {
        println!(
            "throughput: {} messages committed in {span:.2}s (first received -> last committed) = {:.0} msg/s",
            stored_set.len(),
            stored_set.len() as f64 / span
        );
    }
    let mut all_ok = true;
    for (name, ok) in checks {
        println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        all_ok &= ok;
    }
    println!("RESULT {}", if all_ok { "PASS" } else { "FAIL" });
    if !all_ok {
        std::process::exit(1);
    }
    Ok(())
}
