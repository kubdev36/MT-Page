//! Supervisor: an apalis worker goes `Dead` on the first failed fetch (e.g. PG restart). We rebuild
//! it after a backoff with a NEW name (ADR-001 rule 1), so its claimed jobs are recovered by the orphan timeout.

mod appointments;
mod assigner;
mod batch;
mod channels;
mod cleanup;
mod dispatcher;
mod ingest;
mod media;
mod profiles;
mod renewal;
mod sender;
mod shop_review;
mod voice;
mod wakeup;
mod watchdog;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use apalis::prelude::*;
use apalis_postgres::PgPool;
use common::AppConfig;
use tokio::sync::{Notify, watch};

use crate::ingest::{IngestDeps, handle_ingest};

const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// Longer than the longest platform request (PLATFORM_TIMEOUT_MS ≤ 20 s, a token renewal too), shorter than Docker's
/// grace period.
const DRAIN: Duration = Duration::from_secs(25);

#[tokio::main]
async fn main() -> Result<()> {
    common::telemetry::init("worker");
    let cfg = AppConfig::load()?;

    // Lazy: the process starts even if PG is down; the supervisor retries until it is back.
    let pool = database::connect_lazy(&cfg)?;
    let redis = realtime::client(&cfg).context("invalid REDIS_URL")?;

    let outbox_notify = Arc::new(Notify::new());
    // Write-behind (ADR-004, ADR-010): the pending cache is cleared only after each COMMIT.
    let pending = Arc::new(realtime::PendingStore::new(redis.clone()));
    let batch = batch::spawn(
        pool.clone(),
        batch::BatchLimits::from_config(&cfg),
        outbox_notify.clone(),
        pending,
    );
    let fault_sleep_after_commit = std::env::var("FAULT_SLEEP_AFTER_COMMIT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    if let Some(d) = fault_sleep_after_commit {
        tracing::warn!(
            stage = "startup",
            pause_ms = d.as_millis() as u64,
            "FAULT INJECTION ENABLED: sleep after commit (test only)"
        );
    }
    let deps = IngestDeps {
        pool: pool.clone(),
        batch,
        fault_sleep_after_commit,
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        let signal = stop_signal().await;
        tracing::info!(stage = "shutdown", signal, "stop signal received, stopping worker");
        let _ = shutdown_tx.send(true);
    });
    // Process-wide, survives worker instance restarts.
    let wake = wakeup::spawn_source(&cfg, redis.clone(), pool.clone());

    let outbox_notify_for_sender = outbox_notify.clone();
    tokio::spawn(assigner::run(
        pool.clone(),
        assigner::every(),
        outbox_notify.clone(),
        shutdown_rx.clone(),
    ));
    tokio::spawn(appointments::run(
        pool.clone(),
        appointments::every(),
        outbox_notify.clone(),
        shutdown_rx.clone(),
    ));
    let redis_for_sender = redis.clone();
    tokio::spawn(dispatcher::run(pool.clone(), redis, outbox_notify, shutdown_rx.clone()));
    tokio::spawn(cleanup::run(pool.clone(), cfg.clone(), shutdown_rx.clone()));
    tokio::spawn(shop_review::run(pool.clone(), shutdown_rx.clone()));
    // Not fatal: downloads fail and are retried until it is fixed; the log says what is wrong.
    let store = ::media::MediaStore::configured(&cfg)?;
    match store.check().await {
        Ok(()) => tracing::info!(stage = "startup", media = %store.describe(), "media store reachable"),
        Err(e) => {
            tracing::error!(stage = "media.unreachable", media = %store.describe(), error = %e, "images and files cannot be stored")
        }
    }
    tokio::spawn(media::Downloader::new(pool.clone(), &cfg)?.run(shutdown_rx.clone()));

    // Agent replies (ADR-009): woken over Redis, polls as a fallback when a hint is lost.
    let fault_sleep_after_send = std::env::var("FAULT_SLEEP_AFTER_SEND_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    if let Some(d) = fault_sleep_after_send {
        tracing::warn!(
            stage = "startup",
            pause_ms = d.as_millis() as u64,
            "FAULT INJECTION ENABLED: sleep after send (test only)"
        );
    }
    // Which platform each page's replies go to (ADR-030), read from the pages again every few seconds.
    let registry = Arc::new(channels::Registry::new(pool.clone(), &cfg, store.clone())?);
    let sender = sender::Sender::new(
        pool.clone(),
        &cfg,
        registry.clone(),
        outbox_notify_for_sender,
        fault_sleep_after_send,
    );
    let outbound_wake = wakeup::spawn_redis_source(redis_for_sender, contracts::OUTBOUND_WAKE_CHANNEL);
    let mut sending = tokio::spawn(sender.run(outbound_wake, cfg.outbound_poll, shutdown_rx.clone()));
    // The names of Zalo customers, which webhooks do not carry.
    tokio::spawn(profiles::run(registry.clone(), pool.clone(), shutdown_rx.clone()));
    // Access tokens of connected pages, renewed before they expire.
    let mut renewing = tokio::spawn(renewal::run(registry, pool.clone(), cfg.clone(), shutdown_rx.clone()));

    let mut backoff = BACKOFF_START;
    loop {
        let started = std::time::Instant::now();
        let result = run_instance(&pool, &cfg, deps.clone(), wake.clone(), shutdown_rx.clone()).await;

        if *shutdown_rx.borrow() {
            finish_work(&mut sending, &mut renewing).await;
            tracing::info!(stage = "shutdown", "worker stopped");
            return Ok(());
        }
        match result {
            Ok(()) => tracing::warn!(stage = "supervisor", "worker instance exited without error"),
            Err(e) => tracing::error!(stage = "supervisor", error = %format!("{e:#}"), "worker instance died"),
        }
        if started.elapsed() > BACKOFF_MAX {
            backoff = BACKOFF_START;
        }
        tracing::info!(
            stage = "supervisor",
            backoff_ms = backoff.as_millis() as u64,
            "restarting worker instance"
        );
        let mut rx = shutdown_rx.clone();
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = rx.wait_for(|stop| *stop) => {
                finish_work(&mut sending, &mut renewing).await;
                tracing::info!(stage = "shutdown", "worker stopped during backoff");
                return Ok(());
            }
        }
        backoff = (backoff * 2).min(BACKOFF_MAX);
    }
}

/// Replies already handed to the platform finish (the sender stops between rounds), so a stop does not
/// leave them "Chưa rõ đã gửi". Bounded: a request ends within PLATFORM_TIMEOUT_MS (at most 20 s), and
/// Docker waits `stop_grace_period` (30 s in deploy/docker-compose.prod.yml) before it kills.
/// A token renewal under way finishes too: once Zalo has answered, the old refresh token is used up and the new pair
/// exists only in this process, so stopping before it is saved would leave the page to be connected again.
async fn finish_work(sending: &mut tokio::task::JoinHandle<()>, renewing: &mut tokio::task::JoinHandle<()>) {
    let both = async {
        let _ = tokio::join!(&mut *sending, &mut *renewing);
    };
    if tokio::time::timeout(DRAIN, both).await.is_err() {
        tracing::warn!(
            stage = "shutdown",
            "replies or a token renewal still under way after the wait, stopping anyway"
        );
    }
}

/// Ctrl+C on a terminal, SIGTERM from `docker stop` (and `compose up -d`, `down`). Without SIGTERM the
/// worker was killed at once on every deploy: held batches waited for their lease, a reply being sent
/// could end up "Chưa rõ đã gửi".
async fn stop_signal() -> &'static str {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = tokio::signal::ctrl_c() => "SIGINT",
                _ = term.recv() => "SIGTERM",
            },
            Err(e) => {
                tracing::warn!(stage = "startup", error = %e, "SIGTERM handler not installed, ctrl+c only");
                let _ = tokio::signal::ctrl_c().await;
                "SIGINT"
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        "ctrl+c"
    }
}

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
    let storage = PollWith::new(
        queue::ingest_storage(pool, cfg),
        StreamStrategy::new(wakeup::stream(wake, cfg.queue_poll)),
    );
    tracing::info!(
        stage = "startup",
        worker_id = %worker_name,
        queue_wakeup = %cfg.queue_wakeup,
        queue_poll_ms = cfg.queue_poll.as_millis() as u64,
        concurrency = cfg.worker_concurrency,
        orphan_timeout_s = (cfg.queue_heartbeat * cfg.queue_missed_heartbeats as u32).as_secs(),
        "worker instance starting"
    );

    let heartbeat = Arc::new(watchdog::Heartbeat::new());
    let beat = heartbeat.clone();
    let ctx = WorkerContext::new(worker_name.as_str());
    let worker = WorkerBuilder::new(&ctx)
        .backend(storage)
        .catch_panic()
        .concurrency(cfg.worker_concurrency)
        .parallelize(tokio::spawn)
        .data(deps)
        .on_event(move |ctx, ev| {
            if matches!(ev, Event::HeartBeat) {
                beat.beat();
            }
            log_worker_event(ctx, ev);
        })
        .build(handle_ingest);

    // Graceful stop re-enqueues claimed-but-unstarted jobs; a killed process relies on the orphan timeout.
    let stop_ctx = ctx.clone();
    let stopper = tokio::spawn(async move {
        if shutdown.wait_for(|stop| *stop).await.is_ok()
            && let Err(e) = stop_ctx.stop()
        {
            tracing::error!(stage = "shutdown", error = ?e, "stop failed");
        }
    });

    // A hung `run` can only be dropped: a graceful stop goes through the same stuck loop.
    let silence_limit = cfg.queue_heartbeat * cfg.queue_missed_heartbeats as u32;
    let result = tokio::select! {
        r = worker.run() => r.map_err(|e| anyhow::anyhow!("{e:?}")),
        silent = watchdog::wait_for_silence(&heartbeat, silence_limit) => {
            tracing::error!(
                stage = "watchdog.restart", worker_id = %worker_name, silent_ms = silent.as_millis() as u64,
                "no heartbeat: the worker instance is hung, dropping it",
            );
            Err(anyhow::anyhow!("no heartbeat for {} ms", silent.as_millis()))
        }
    };
    stopper.abort();
    result
}

fn log_worker_event(ctx: &WorkerContext, ev: &Event) {
    match ev {
        Event::HeartBeat | Event::Success(_) => {}
        Event::Error(e) => tracing::error!(stage = "worker.event", worker_id = %ctx.name(), error = %e, "job error"),
        other => tracing::info!(stage = "worker.event", worker_id = %ctx.name(), event = ?other, "worker event"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(secs: u64) -> tokio::task::JoinHandle<()> {
        tokio::spawn(tokio::time::sleep(Duration::from_secs(secs)))
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_waits_for_the_replies_and_the_token_renewal_under_way() {
        let start = tokio::time::Instant::now();
        let (mut sending, mut renewing) = (after(2), after(7));
        finish_work(&mut sending, &mut renewing).await;
        assert_eq!(start.elapsed(), Duration::from_secs(7), "until the later of the two");
        assert!(sending.is_finished() && renewing.is_finished());
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_does_not_wait_past_the_drain_time() {
        let start = tokio::time::Instant::now();
        let (mut sending, mut renewing) = (after(1), after(3600));
        finish_work(&mut sending, &mut renewing).await;
        assert_eq!(start.elapsed(), DRAIN, "Docker kills after its grace period anyway");
    }
}
