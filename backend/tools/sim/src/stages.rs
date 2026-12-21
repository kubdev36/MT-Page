//! `mtm-sim stages --run <id>`: latency of every pipeline stage, per message, then percentiles.
//!
//!   received (API)          webhook arrived                          host clock, messages.received_at
//!   +enqueue                API committed the job to the queue      API log `queue.enqueue.ok` duration_ms
//!   picked (worker)         job handler started                     host clock, messages.picked_at
//!   write start             writing transaction began (batch/pool)  PG clock,   messages.persisted_at
//!   committed               COMMIT of that transaction              PG clock,   pg_xact_commit_timestamp(xmin)
//!   published               outbox event handed to Redis           host clock, outbox_events.published_at
//!   ws                      client received it on the WebSocket     host clock, runs/<run>/ws.csv (mtm-sim listen)
//!
//! Host and PostgreSQL (Docker VM) clocks can drift; the skew is measured and PG times are corrected.

use std::{collections::HashMap, time::Instant};

use anyhow::Context;
use chrono::{DateTime, Utc};
use clap::Args;
use common::AppConfig;
use sqlx::PgPool;

use crate::{percentile, run_dir};

#[derive(Args)]
pub struct StagesArgs {
    #[arg(long)]
    pub run: String,
    /// API JSON log (for the enqueue duration).
    #[arg(long, default_value = "logs/api.out.log")]
    pub api_log: String,
}

type Row = (
    String,
    String,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
);

pub async fn run(args: StagesArgs) -> anyhow::Result<()> {
    let cfg = AppConfig::load()?;
    let pool = PgPool::connect(&cfg.database_url).await.context("connect postgres")?;
    let skew_ms = clock_skew_ms(&pool).await?;

    // Nullability follows the query plan, which changes with the data: every column is forced (`!` / `?`).
    let rows: Vec<Row> = sqlx::query!(
        r#"SELECT m.channel_id AS "channel_id!", m.external_message_id AS "external_message_id!",
                m.received_at AS "received_at!", m.picked_at AS "picked_at?", m.persisted_at AS "persisted_at!",
                pg_xact_commit_timestamp(m.xmin) AS "committed_at?", o.published_at AS "published_at?"
         FROM messages m LEFT JOIN outbox_events o ON o.message_id = m.id
         WHERE m.external_message_id LIKE $1"#,
        format!("{}-%", args.run),
    )
    .fetch_all(&pool)
    .await?
    .into_iter()
    .map(|r| {
        (
            r.channel_id,
            r.external_message_id,
            r.received_at,
            r.picked_at,
            r.persisted_at,
            r.committed_at,
            r.published_at,
        )
    })
    .collect();
    anyhow::ensure!(!rows.is_empty(), "no message of run {} in the database", args.run);

    let enqueue = read_enqueue_ms(&args.api_log, &args.run);
    let ws = read_ws(&args.run);

    // ms between two instants; PG timestamps are shifted onto the host clock.
    let host = |t: DateTime<Utc>| t.timestamp_micros() as f64 / 1000.0;
    let pg = |t: DateTime<Utc>| host(t) - skew_ms;

    let mut s: HashMap<&str, Vec<f64>> = HashMap::new();
    let mut no_commit_ts = 0;
    {
        let mut push = |k: &'static str, v: Option<f64>| {
            if let Some(v) = v.filter(|v| v.is_finite()) {
                s.entry(k).or_default().push(v);
            }
        };
        for (ch, ext, received, picked, write_start, committed, published) in &rows {
            let key = format!("{ch}:{ext}");
            let r = host(*received);
            let enq = enqueue.get(ext.as_str()).copied();
            let picked = picked.map(host);
            let ws_persisted = ws.get(&(key.clone(), "persisted")).copied();
            let ws_pending = ws.get(&(key.clone(), "pending")).copied();
            if committed.is_none() {
                no_commit_ts += 1;
            }
            let committed = committed.map(pg);
            let published = published.map(host); // set by the dispatcher (host clock)

            push("1 enqueue (API -> job committed)", enq);
            push(
                "2 queue wait (job committed -> worker picked)",
                picked.map(|p| p - r - enq.unwrap_or(0.0)),
            );
            push(
                "3 batch wait (picked -> write tx start)",
                picked.map(|p| pg(*write_start) - p),
            );
            push(
                "4 db write (tx start -> COMMIT)",
                committed.map(|c| c - pg(*write_start)),
            );
            push(
                "5 outbox (COMMIT -> published to Redis)",
                committed.zip(published).map(|(c, p)| p - c),
            );
            push(
                "6 websocket (published -> client)",
                published.zip(ws_persisted).map(|(p, w)| w - p),
            );
            push("= total DB (received -> COMMIT)", committed.map(|c| c - r));
            push("= total UI persisted (received -> client)", ws_persisted.map(|w| w - r));
            push("= total UI pending (received -> client)", ws_pending.map(|w| w - r));
            push(
                "= total UI first shown (pending or persisted)",
                match (ws_pending, ws_persisted) {
                    (Some(a), Some(b)) => Some(a.min(b) - r),
                    (a, b) => a.or(b).map(|w| w - r),
                },
            );
        }
    }

    println!(
        "--- stages {} ({} messages, host-PG clock skew {skew_ms:+.1} ms corrected)",
        args.run,
        rows.len()
    );
    if no_commit_ts > 0 {
        println!("WARN {no_commit_ts} rows without commit timestamp (track_commit_timestamp off?)");
    }
    if enqueue.is_empty() {
        println!(
            "note: no enqueue durations found in {} (enqueue included in queue wait)",
            args.api_log
        );
    }
    if ws.is_empty() {
        println!(
            "note: no runs/{}/ws.csv (run mtm-sim listen during the test for the websocket stages)",
            args.run
        );
    }
    let mut stages: Vec<(&str, Vec<f64>)> = s.into_iter().collect();
    stages.sort_by(|a, b| a.0.cmp(b.0));
    for (k, mut v) in stages {
        v.sort_by(|a, b| a.total_cmp(b));
        let v = &v;
        println!(
            "stage {:<50} n={:<6} p50={:>8.1}ms p95={:>8.1}ms p99={:>8.1}ms max={:>8.1}ms",
            k,
            v.len(),
            percentile(v, 0.50),
            percentile(v, 0.95),
            percentile(v, 0.99),
            v.last().copied().unwrap_or(f64::NAN)
        );
    }
    Ok(())
}

/// PG clock minus host clock (ms), from the round trip with the smallest latency out of 20.
pub async fn clock_skew_ms(pool: &PgPool) -> anyhow::Result<f64> {
    let mut best: Option<(f64, f64)> = None; // (round trip, skew)
    for _ in 0..20 {
        let t0 = Utc::now();
        let i0 = Instant::now();
        let pg_now = sqlx::query_scalar!(r#"SELECT clock_timestamp() AS "now!""#)
            .fetch_one(pool)
            .await?;
        let rtt = i0.elapsed().as_secs_f64() * 1000.0;
        let mid = t0.timestamp_micros() as f64 / 1000.0 + rtt / 2.0;
        let skew = pg_now.timestamp_micros() as f64 / 1000.0 - mid;
        if best.is_none_or(|(r, _)| rtt < r) {
            best = Some((rtt, skew));
        }
    }
    Ok(best.map(|(_, s)| s).unwrap_or(0.0))
}

/// external message id -> enqueue duration (ms) from the API log of this run.
fn read_enqueue_ms(path: &str, run: &str) -> HashMap<String, f64> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let marker = format!("\"message_id\":\"{run}-");
    text.lines()
        .filter(|l| l.contains("\"queue.enqueue.ok\"") && l.contains(&marker))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| Some((v["message_id"].as_str()?.to_string(), v["duration_ms"].as_f64()?)))
        .collect()
}

/// (messageKey, state) -> host time (ms since epoch) of the first WebSocket delivery, from `listen`.
fn read_ws(run: &str) -> HashMap<(String, &'static str), f64> {
    let Ok(text) = std::fs::read_to_string(run_dir(run).join("ws.csv")) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut p = line.split(',');
        let (Some(key), Some(state), Some(us)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        let state: &'static str = match state {
            "pending" => "pending",
            "persisted" => "persisted",
            _ => continue,
        };
        if let Ok(us) = us.parse::<f64>() {
            out.entry((key.to_string(), state)).or_insert(us / 1000.0);
        }
    }
    out
}
