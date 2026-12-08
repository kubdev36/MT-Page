//! M0 storage spike: verify apalis-postgres behaviour with real runs, not assumptions.
//!
//! Subcommands:
//!   setup                         run apalis migrations, wipe the spike queue
//!   push <n> [action] [key]       push n jobs, measure latency, check the row exists right after push returns
//!   txpush <commit|rollback>      enqueue inside our own transaction (transactional enqueue)
//!   worker <name> [concurrency]   run a worker; job.action decides handler behaviour
//!   status                        job counts by status + details
//!   wait-done <n> <timeout_s>     wait until n jobs are Done, print elapsed
//!
//! Job actions: ok | err | panic | sleep:<ms>

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use apalis::prelude::*;
use apalis_postgres::{Config, PgPool, PostgresStorage};
use serde::{Deserialize, Serialize};

const QUEUE: &str = "spike";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SpikeJob {
    id: String,
    action: String,
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

fn log(msg: impl AsRef<str>) {
    println!("[{}] {}", now_ms(), msg.as_ref());
}

fn config() -> Config {
    // Short heartbeat so orphan recovery can be observed within seconds:
    // orphaned_duration = 2s * 3 = 6s.
    Config::default()
        .queue(QUEUE)
        .batch_size(10)
        .heartbeat_interval(Duration::from_secs(2))
        .missed_heartbeats(3)
}

async fn pool() -> Result<PgPool> {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://poc:poc@127.0.0.1:55432/mtmpage".to_string());
    PgPool::connect(&url).await.context("connect postgres")
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "setup" => setup().await,
        "push" => {
            let n: usize = args.get(1).map(|s| s.parse()).transpose()?.unwrap_or(1);
            let action = args.get(2).cloned().unwrap_or_else(|| "ok".to_string());
            let key = args.get(3).cloned();
            push(n, &action, key).await
        }
        "txpush" => txpush(args.get(1).map(String::as_str) == Some("commit")).await,
        "worker" => {
            let name = args.get(1).cloned().context("worker <name>")?;
            let conc: usize = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(4);
            worker(name, conc).await
        }
        "status" => status().await,
        "wait-done" => {
            let n: i64 = args.get(1).context("n")?.parse()?;
            let t: u64 = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(30);
            wait_done(n, t).await
        }
        _ => {
            println!("usage: setup | push <n> [action] [key] | txpush <commit|rollback> | worker <name> [conc] | status | wait-done <n> <timeout_s>");
            Ok(())
        }
    }
}

async fn setup() -> Result<()> {
    let pool = pool().await?;
    PostgresStorage::setup(&pool).await.context("apalis migrations")?;
    sqlx::query("DELETE FROM apalis.jobs WHERE job_type = $1")
        .bind(QUEUE)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM apalis.workers WHERE worker_type = $1")
        .bind(QUEUE)
        .execute(&pool)
        .await?;
    log("setup done: migrations applied, spike queue wiped");
    Ok(())
}

async fn push(n: usize, action: &str, key: Option<String>) -> Result<()> {
    let pool = pool().await?;
    let mut storage = PostgresStorage::<SpikeJob>::new(&pool).with_config(config());
    let run = now_ms();
    let mut latencies = Vec::with_capacity(n);
    for i in 0..n {
        let id = format!("job-{run}-{i}");
        let job = SpikeJob { id: id.clone(), action: action.to_string() };
        let mut builder = TaskBuilder::new(job).max_attempts(3);
        if let Some(k) = &key {
            builder = builder.idempotency_key(k);
        }
        let started = Instant::now();
        let res = storage.push_task(builder.build()).await;
        let elapsed = started.elapsed();
        match res {
            Ok(()) => {
                latencies.push(elapsed);
                // Durability check: right after push returns, the row must be visible from another connection.
                let visible: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM apalis.jobs WHERE job_type = $1 AND convert_from(job, 'UTF8')::jsonb->>'id' = $2",
                )
                .bind(QUEUE)
                .bind(&id)
                .fetch_one(&pool)
                .await?;
                if visible != 1 {
                    log(format!("PUSH-NOT-VISIBLE id={id} visible={visible}"));
                }
            }
            Err(e) => log(format!("PUSH-ERROR id={id} err={e:?}")),
        }
    }
    if !latencies.is_empty() {
        latencies.sort();
        let p = |q: f64| latencies[((latencies.len() as f64 - 1.0) * q) as usize];
        log(format!(
            "pushed ok={} of {n}; latency p50={:?} p95={:?} max={:?}",
            latencies.len(),
            p(0.5),
            p(0.95),
            latencies[latencies.len() - 1]
        ));
    }
    Ok(())
}

async fn txpush(commit: bool) -> Result<()> {
    let pool = pool().await?;
    let job = SpikeJob { id: format!("tx-{}", now_ms()), action: "ok".into() };
    let bytes = serde_json::to_vec(&job)?;
    let task = TaskBuilder::new(bytes).build();
    let mut tx = pool.begin().await?;
    apalis_postgres::queries::push_tasks(&mut *tx, QUEUE, vec![task]).await?;
    if commit {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    let visible: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM apalis.jobs WHERE job_type = $1 AND convert_from(job, 'UTF8')::jsonb->>'id' = $2",
    )
    .bind(QUEUE)
    .bind(&job.id)
    .fetch_one(&pool)
    .await?;
    log(format!("txpush commit={commit} -> rows visible={visible}"));
    Ok(())
}

async fn handle(job: SpikeJob, wrk: WorkerContext) -> Result<(), BoxDynError> {
    log(format!("HANDLER-START worker={} job={} action={}", wrk.name(), job.id, job.action));
    match job.action.as_str() {
        "ok" => {}
        "err" => {
            log(format!("HANDLER-ERR job={}", job.id));
            return Err("simulated error".into());
        }
        "panic" => panic!("simulated panic for {}", job.id),
        a if a.starts_with("sleep:") => {
            let ms: u64 = a.trim_start_matches("sleep:").parse()?;
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        other => return Err(format!("unknown action {other}").into()),
    }
    log(format!("HANDLER-OK worker={} job={}", wrk.name(), job.id));
    Ok(())
}

async fn worker(name: String, concurrency: usize) -> Result<()> {
    let pool = pool().await?;
    let storage = PostgresStorage::<SpikeJob>::new(&pool)
        .with_config(config())
        .with_pubsub();
    // SPIKE_LAYER_ORDER=parallel-first puts catch_panic inside the spawned task.
    let parallel_first = std::env::var("SPIKE_LAYER_ORDER").as_deref() == Ok("parallel-first");
    log(format!("worker {name} starting, concurrency={concurrency}, parallel_first={parallel_first}"));
    let on_event = |ctx: &WorkerContext, ev: &Event| match ev {
        Event::HeartBeat => {}
        other => log(format!("EVENT worker={} {other:?}", ctx.name())),
    };
    if parallel_first {
        let w = WorkerBuilder::new(name.as_str())
            .backend(storage)
            .concurrency(concurrency)
            .parallelize(tokio::spawn)
            .catch_panic()
            .on_event(on_event)
            .build(handle);
        w.run().await.map_err(|e| anyhow::anyhow!("worker exited: {e:?}"))?;
    } else {
        let w = WorkerBuilder::new(name.as_str())
            .backend(storage)
            .catch_panic()
            .concurrency(concurrency)
            .parallelize(tokio::spawn)
            .on_event(on_event)
            .build(handle);
        w.run().await.map_err(|e| anyhow::anyhow!("worker exited: {e:?}"))?;
    }
    Ok(())
}

async fn status() -> Result<()> {
    let pool = pool().await?;
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT status, count(*) FROM apalis.jobs WHERE job_type = $1 GROUP BY status ORDER BY status",
    )
    .bind(QUEUE)
    .fetch_all(&pool)
    .await?;
    log(format!("status counts: {rows:?}"));
    let detail: Vec<(String, String, i32, i32, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id, status, attempts, max_attempts, lock_by, last_result::text
         FROM apalis.jobs WHERE job_type = $1 ORDER BY run_at DESC LIMIT 10",
    )
    .bind(QUEUE)
    .fetch_all(&pool)
    .await?;
    for d in detail {
        println!("  {d:?}");
    }
    let workers: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, (now() - last_seen)::text FROM apalis.workers WHERE worker_type = $1",
    )
    .bind(QUEUE)
    .fetch_all(&pool)
    .await?;
    println!("  workers (id, since_last_seen): {workers:?}");
    Ok(())
}

async fn wait_done(n: i64, timeout_s: u64) -> Result<()> {
    let pool = pool().await?;
    let started = Instant::now();
    loop {
        let done: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM apalis.jobs WHERE job_type = $1 AND status = 'Done'",
        )
        .bind(QUEUE)
        .fetch_one(&pool)
        .await?;
        if done >= n {
            log(format!("wait-done: {done} Done after {:?}", started.elapsed()));
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(timeout_s) {
            bail!("wait-done timeout: only {done}/{n} Done after {timeout_s}s");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
