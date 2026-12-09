//! Periodic cleanup of the apalis queue tables. Apalis never deletes finished jobs: after one day
//! of tests `apalis.jobs` held 428k rows (614 MB) and webhook ingest got measurably slower
//! (benchmark-results section 9).
//!
//! Every `JOBS_CLEANUP_INTERVAL_SECS`:
//! 1. delete `Done` jobs older than `JOBS_RETENTION_SECS`, `JOBS_CLEANUP_BATCH` rows per transaction,
//!    oldest first, until nothing is left (rules and safety argument in `queue::delete_done_jobs`);
//! 2. delete dead worker rows no job references any more.
//!
//! Several worker processes may run this: a transaction-level advisory lock lets one clean, the
//! others skip the round. Errors are logged and retried next round; they never stop the worker.

use std::time::{Duration, Instant};

use common::AppConfig;
use sqlx::PgPool;
use tokio::sync::watch;

/// First round shortly after start, not immediately: startup is busy enough (recovery, backlog).
const FIRST_DELAY: Duration = Duration::from_secs(5);
/// Pause between batches so the cleanup never competes hard with ingest.
const BATCH_PAUSE: Duration = Duration::from_millis(50);

pub async fn run(pool: PgPool, cfg: AppConfig, mut shutdown: watch::Receiver<bool>) {
    if cfg.jobs_cleanup_interval.is_zero() {
        tracing::info!(stage = "jobs.cleanup", "disabled (JOBS_CLEANUP_INTERVAL_SECS=0)");
        return;
    }
    tracing::info!(
        stage = "jobs.cleanup",
        retention_s = cfg.jobs_retention.as_secs(),
        interval_s = cfg.jobs_cleanup_interval.as_secs(),
        batch = cfg.jobs_cleanup_batch,
        "enabled"
    );
    let mut wait = FIRST_DELAY;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
        wait = cfg.jobs_cleanup_interval;
        if let Err(e) = round(&pool, &cfg, &shutdown).await {
            tracing::warn!(stage = "jobs.cleanup", error = %format!("{e:#}"), "cleanup round failed, retry next round");
        }
    }
}

async fn round(pool: &PgPool, cfg: &AppConfig, shutdown: &watch::Receiver<bool>) -> anyhow::Result<()> {
    let started = Instant::now();
    let mut jobs = 0u64;
    let mut batches = 0u32;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let Some(deleted) = queue::delete_done_jobs(pool, cfg.jobs_retention, cfg.jobs_cleanup_batch).await? else {
            tracing::info!(stage = "jobs.cleanup", "another process is cleaning, skip this round");
            return Ok(());
        };
        jobs += deleted;
        batches += 1;
        if (deleted as i64) < cfg.jobs_cleanup_batch {
            break;
        }
        tokio::time::sleep(BATCH_PAUSE).await;
    }
    let workers = queue::delete_dead_workers(pool, cfg.jobs_retention).await?;
    tracing::info!(
        stage = "jobs.cleanup",
        deleted_jobs = jobs,
        deleted_workers = workers,
        batches,
        duration_ms = started.elapsed().as_millis() as u64,
        "cleanup round done"
    );
    Ok(())
}
