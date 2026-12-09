//! Periodic cleanup of tables that only grow. Apalis never deletes finished jobs: after one day
//! of tests `apalis.jobs` held 428k rows (614 MB) and webhook ingest got measurably slower
//! (benchmark-results section 9). The outbox keeps every published event the same way
//! (920 MB for 567k messages, benchmark-results section 11).
//!
//! Every `JOBS_CLEANUP_INTERVAL_SECS`:
//! 1. delete `Done` jobs older than `JOBS_RETENTION_SECS`, `JOBS_CLEANUP_BATCH` rows per transaction,
//!    oldest first, until nothing is left (rules and safety argument in `queue::delete_done_jobs`);
//! 2. delete dead worker rows no job references any more;
//! 3. delete published outbox events older than `OUTBOX_RETENTION_SECS`, same batching
//!    (`database::outbox::delete_published`, ADR-008). Unpublished events are never touched.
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
        outbox_retention_s = cfg.outbox_retention.as_secs(),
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
    let limit = cfg.jobs_cleanup_batch;
    let Some((jobs, job_batches)) =
        drain(shutdown, limit, || queue::delete_done_jobs(pool, cfg.jobs_retention, limit)).await?
    else {
        tracing::info!(stage = "jobs.cleanup", "another process is cleaning, skip this round");
        return Ok(());
    };
    let workers = queue::delete_dead_workers(pool, cfg.jobs_retention).await?;
    let (outbox, outbox_batches) = if cfg.outbox_retention.is_zero() {
        (0, 0)
    } else {
        drain(shutdown, limit, || async {
            Ok(database::outbox::delete_published(pool, cfg.outbox_retention, limit).await?)
        })
        .await?
        .unwrap_or((0, 0)) // another process holds the outbox lock: it cleans the outbox this round
    };
    tracing::info!(
        stage = "jobs.cleanup",
        deleted_jobs = jobs,
        deleted_workers = workers,
        deleted_outbox = outbox,
        batches = job_batches + outbox_batches,
        duration_ms = started.elapsed().as_millis() as u64,
        "cleanup round done"
    );
    Ok(())
}

/// Call `delete_batch` until a batch deletes fewer than `limit` rows (nothing old is left) or the
/// worker shuts down, pausing between batches. Returns (rows deleted, batches), or `None` when the
/// first batch found the lock held by another process.
async fn drain<F, Fut>(
    shutdown: &watch::Receiver<bool>,
    limit: i64,
    mut delete_batch: F,
) -> anyhow::Result<Option<(u64, u32)>>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<Option<u64>>>,
{
    let (mut total, mut batches) = (0u64, 0u32);
    loop {
        if *shutdown.borrow() {
            break;
        }
        let Some(deleted) = delete_batch().await? else {
            return Ok(if batches == 0 { None } else { Some((total, batches)) });
        };
        total += deleted;
        batches += 1;
        if (deleted as i64) < limit {
            break;
        }
        tokio::time::sleep(BATCH_PAUSE).await;
    }
    Ok(Some((total, batches)))
}
