//! MTMPage worker: consumes the `ingest` queue.
//!
//! Runs three things in one process:
//! - the apalis worker for the `ingest` queue (handler in `ingest.rs`)
//! - the outbox dispatcher (PG outbox -> Redis Pub/Sub, `dispatcher.rs`)
//! - the outbound sender (agent replies -> platform, `sender.rs`, ADR-009)
//!
//! Supervisor loop: an apalis worker goes `Dead` and exits on the first failed fetch
//! (e.g. PG restart). We rebuild it after a backoff, always with a NEW name (ADR-001 rule 1),
//! so jobs claimed by the dead instance are recovered by the orphan timeout.

mod batch;
mod cleanup;
mod dispatcher;
mod ingest;
mod sender;
mod wakeup;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use apalis::prelude::*;
use apalis_postgres::PgPool;
use common::{AppConfig, ProcessingMode};
use tokio::sync::{Notify, watch};

use crate::ingest::{IngestDeps, handle_ingest};

const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

#[tokio::main]
async fn main() -> Result<()> {
    common::telemetry::init("worker");
    let cfg = AppConfig::load()?;

    // Lazy pool: the process starts even if PG is down; the supervisor retries until it is back.
    let pool = database::connect_lazy(&cfg)?;
    let redis = redis::Client::open(cfg.redis_url.as_str()).context("invalid REDIS_URL")?;

    let outbox_notify = Arc::new(Notify::new());
    // Both modes persist with micro-batches (job Done only after COMMIT). Mode C additionally lets
    // the API show messages early from the Redis pending cache; the worker clears it after each commit.
    let pending = match cfg.processing_mode {
        ProcessingMode::Batch => None,
        ProcessingMode::WriteBehind => Some(Arc::new(realtime::PendingStore::new(redis.clone()))),
    };
    let batch = batch::spawn(pool.clone(), batch::BatchLimits::from_config(&cfg), outbox_notify.clone(), pending);
    let fault_sleep_after_commit = std::env::var("FAULT_SLEEP_AFTER_COMMIT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    if let Some(d) = fault_sleep_after_commit {
        tracing::warn!(stage = "startup", pause_ms = d.as_millis() as u64, "FAULT INJECTION ENABLED: sleep after commit (test only)");
    }
    let deps = IngestDeps { batch, fault_sleep_after_commit };

    // Ctrl+C flips this flag; the running worker instance and the backoff sleep both watch it.
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            tracing::info!(stage = "shutdown", "ctrl+c received, stopping worker");
            let _ = shutdown_tx.send(true);
        }
    });
    // Process-wide wake source (Redis hint or PG LISTEN); survives worker instance restarts.
    let wake = wakeup::spawn_source(&cfg, redis.clone(), pool.clone());

    // The dispatcher lives for the whole process, independent of worker instance restarts.
    let outbox_notify_for_sender = outbox_notify.clone();
    let redis_for_sender = redis.clone();
    tokio::spawn(dispatcher::run(pool.clone(), redis, outbox_notify, shutdown_rx.clone()));
    // Delete old Done jobs and dead worker rows (apalis keeps them forever).
    tokio::spawn(cleanup::run(pool.clone(), cfg.clone(), shutdown_rx.clone()));

    // Agent replies -> platform (ADR-009). Woken by the API over Redis, polls as a fallback.
    let fault_sleep_after_send = std::env::var("FAULT_SLEEP_AFTER_SEND_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    if let Some(d) = fault_sleep_after_send {
        tracing::warn!(stage = "startup", pause_ms = d.as_millis() as u64, "FAULT INJECTION ENABLED: sleep after send (test only)");
    }
    let sender = sender::Sender::new(pool.clone(), &cfg, outbox_notify_for_sender, fault_sleep_after_send)?;
    let outbound_wake = wakeup::spawn_redis_source(redis_for_sender, contracts::OUTBOUND_WAKE_CHANNEL);
    tokio::spawn(sender.run(outbound_wake, cfg.outbound_poll, shutdown_rx.clone()));

    let mut backoff = BACKOFF_START;
    loop {
        let started = std::time::Instant::now();
        let result = run_instance(&pool, &cfg, deps.clone(), wake.clone(), shutdown_rx.clone()).await;

        if *shutdown_rx.borrow() {
            tracing::info!(stage = "shutdown", "worker stopped");
            return Ok(());
        }
        match result {
            Ok(()) => tracing::warn!(stage = "supervisor", "worker instance exited without error"),
            Err(e) => tracing::error!(stage = "supervisor", error = %format!("{e:#}"), "worker instance died"),
        }
        // An instance that ran for a while was healthy: restart quickly next time.
        if started.elapsed() > BACKOFF_MAX {
            backoff = BACKOFF_START;
        }
        tracing::info!(stage = "supervisor", backoff_ms = backoff.as_millis() as u64, "restarting worker instance");
        let mut rx = shutdown_rx.clone();
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = rx.wait_for(|stop| *stop) => {
                tracing::info!(stage = "shutdown", "worker stopped during backoff");
                return Ok(());
            }
        }
        backoff = (backoff * 2).min(BACKOFF_MAX);
    }
}

/// Build and run one apalis worker instance until it stops or dies.
async fn run_instance(
    pool: &PgPool,
    cfg: &AppConfig,
    deps: IngestDeps,
    wake: Arc<Notify>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<()> {
    // Do not register a worker while PG is unreachable: it would die immediately anyway.
    database::ping(pool, Duration::from_secs(2)).await?;

    let worker_name = queue::unique_worker_name("ingest");
    // Fetch on a wake-up hint or every QUEUE_POLL_MS, whichever comes first (see wakeup.rs).
    let storage = PollWith::new(
        queue::ingest_storage(pool, cfg),
        StreamStrategy::new(wakeup::stream(wake, cfg.queue_poll)),
    );
    tracing::info!(
        stage = "startup",
        worker_id = %worker_name,
        mode = %cfg.processing_mode,
        queue_wakeup = %cfg.queue_wakeup,
        queue_poll_ms = cfg.queue_poll.as_millis() as u64,
        concurrency = cfg.worker_concurrency,
        orphan_timeout_s = (cfg.queue_heartbeat * cfg.queue_missed_heartbeats as u32).as_secs(),
        "worker instance starting"
    );

    let ctx = WorkerContext::new(worker_name.as_str());
    let worker = WorkerBuilder::new(&ctx)
        .backend(storage)
        .catch_panic()
        .concurrency(cfg.worker_concurrency)
        .parallelize(tokio::spawn)
        .data(deps)
        .on_event(log_worker_event)
        .build(handle_ingest);

    // Graceful stop: stop claiming; apalis re-enqueues claimed-but-unstarted jobs on close.
    // Jobs of a killed process are recovered by the orphan timeout instead.
    let stop_ctx = ctx.clone();
    let stopper = tokio::spawn(async move {
        if shutdown.wait_for(|stop| *stop).await.is_ok() {
            if let Err(e) = stop_ctx.stop() {
                tracing::error!(stage = "shutdown", error = ?e, "stop failed");
            }
        }
    });

    let result = worker.run().await;
    stopper.abort();
    result.map_err(|e| anyhow::anyhow!("{e:?}"))
}

fn log_worker_event(ctx: &WorkerContext, ev: &Event) {
    match ev {
        Event::HeartBeat | Event::Success(_) => {}
        Event::Error(e) => tracing::error!(stage = "worker.event", worker_id = %ctx.name(), error = %e, "job error"),
        other => tracing::info!(stage = "worker.event", worker_id = %ctx.name(), event = ?other, "worker event"),
    }
}
