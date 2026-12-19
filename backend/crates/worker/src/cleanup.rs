//! Periodic cleanup of old Done jobs, dead worker rows and published outbox events (ADR-008),
//! old login attempts and ended sessions (ADR-027);
//! apalis never deletes finished jobs. Unpublished events are never touched.
//! An advisory lock lets one worker process clean per round; the others skip it.

use std::time::{Duration, Instant};

use common::AppConfig;
use sqlx::PgPool;
use tokio::sync::watch;

const FIRST_DELAY: Duration = Duration::from_secs(5);
/// Pause between batches so the cleanup never competes hard with ingest.
const BATCH_PAUSE: Duration = Duration::from_millis(50);

pub async fn run(pool: PgPool, cfg: AppConfig, mut shutdown: watch::Receiver<bool>) {
    if cfg.jobs_cleanup_interval.is_zero() {
        tracing::info!(
            stage = "jobs.cleanup",
            "disabled (JOBS_CLEANUP_INTERVAL_SECS=0)"
        );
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

async fn round(
    pool: &PgPool,
    cfg: &AppConfig,
    shutdown: &watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let started = Instant::now();
    let limit = cfg.jobs_cleanup_batch;
    let Some((jobs, job_batches)) = drain(shutdown, limit, || {
        queue::delete_done_jobs(pool, cfg.jobs_retention, limit)
    })
    .await?
    else {
        tracing::info!(
            stage = "jobs.cleanup",
            "another process is cleaning, skip this round"
        );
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
    // Login attempts can be sent by anyone, so they must not pile up (ADR-027). No lock needed:
    // two workers deleting the same old rows at once only find fewer.
    let (login_events, login_batches) = drain(shutdown, limit, || async {
        Ok(Some(
            database::staff::delete_old_login_events(pool, limit).await?,
        ))
    })
    .await?
    .unwrap_or((0, 0));
    let sessions = database::staff::delete_ended_sessions(pool).await?;
    tracing::info!(
        stage = "jobs.cleanup",
        deleted_jobs = jobs,
        deleted_workers = workers,
        deleted_outbox = outbox,
        deleted_login_events = login_events,
        deleted_sessions = sessions,
        batches = job_batches + outbox_batches + login_batches,
        duration_ms = started.elapsed().as_millis() as u64,
        "cleanup round done"
    );
    Ok(())
}

/// Returns (rows deleted, batches), or `None` when the first batch found the lock held by another process.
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
            return Ok(if batches == 0 {
                None
            } else {
                Some((total, batches))
            });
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
