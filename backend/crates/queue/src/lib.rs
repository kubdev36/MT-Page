//! Thin layer over apalis-postgres. Holds the rules from ADR-001 so API and worker cannot forget them.
//! Deliberately not a generic "queue abstraction": the backend is chosen, abstraction can come later.

use anyhow::{Context, Result};
use apalis::prelude::{TaskBuilder, TaskSink, TaskSinkError};
use apalis_postgres::{Config, PgPool, PostgresStorage};
use common::AppConfig;
use contracts::MessageEnvelope;

/// Name of the unique index apalis-postgres puts on `(job_type, idempotency_key)`.
const IDEMPOTENCY_INDEX: &str = "idx_jobs_idempotency_key";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueOutcome {
    /// Job committed to `apalis.jobs`. Safe to answer HTTP 200.
    Accepted,
    /// A job with the same idempotency key already exists: the message was accepted before.
    /// Also answer 200, otherwise the provider would retry forever (spike S5).
    Duplicate,
}

/// Enqueue one message durably. Returns only after the INSERT is committed (spike S1).
/// Idempotency key = stable message key, so the same provider message is queued once.
pub async fn enqueue(
    storage: &mut IngestStorage,
    envelope: MessageEnvelope,
    max_attempts: usize,
) -> Result<EnqueueOutcome, TaskSinkError<apalis_postgres::Error>> {
    let key = envelope.message_key();
    let task = TaskBuilder::new(envelope).idempotency_key(key).max_attempts(max_attempts).build();
    match storage.push_task(task).await {
        Ok(()) => Ok(EnqueueOutcome::Accepted),
        Err(e) if is_duplicate_key(&e) => Ok(EnqueueOutcome::Duplicate),
        Err(e) => Err(e),
    }
}

fn is_duplicate_key(err: &TaskSinkError<apalis_postgres::Error>) -> bool {
    match err {
        TaskSinkError::PushError(apalis_postgres::Error::Database(sqlx::Error::Database(db))) => {
            db.code().as_deref() == Some("23505") && db.constraint() == Some(IDEMPOTENCY_INDEX)
        }
        _ => false,
    }
}

/// Queue holding one job per received webhook message.
pub const INGEST_QUEUE: &str = "ingest";

/// Storage type for the ingest queue.
pub type IngestStorage = PostgresStorage<MessageEnvelope>;

/// Create/upgrade the `apalis` schema (jobs, workers tables). Safe to run repeatedly.
pub async fn run_migrations(pool: &PgPool) -> Result<()> {
    PostgresStorage::setup(pool).await.context("apalis migrations failed")?;
    tracing::info!(stage = "migrate", "apalis queue migrations applied");
    Ok(())
}

/// Storage config. Values are always set explicitly (ADR-001 rule 6: docs and code defaults differ).
pub fn storage_config(cfg: &AppConfig) -> Config {
    Config::default()
        .queue(INGEST_QUEUE)
        .batch_size(cfg.queue_fetch_batch)
        .heartbeat_interval(cfg.queue_heartbeat)
        .missed_heartbeats(cfg.queue_missed_heartbeats)
}

/// Trigger apalis creates on `apalis.jobs`: `AFTER INSERT ... FOR EACH ROW` -> `pg_notify(...)`.
/// Every transaction that NOTIFYs takes one global lock at commit, so concurrent webhook commits
/// queue behind each other (`Lock:object`). That capped ingest at ~250/s (benchmark-results section 8).
pub const NOTIFY_TRIGGER: &str = "notify_workers";

/// Make the NOTIFY trigger match the wake-up mode. Returns true if it had to change.
/// Checks first: ALTER TABLE takes a short exclusive lock on `apalis.jobs`, skip it when possible.
pub async fn set_insert_notify(pool: &PgPool, enabled: bool) -> Result<bool> {
    // tgenabled: 'O' = enabled (origin), 'D' = disabled.
    let state: Option<String> = sqlx::query_scalar(
        "SELECT tgenabled::text FROM pg_trigger \
         WHERE tgrelid = 'apalis.jobs'::regclass AND tgname = 'notify_workers' AND NOT tgisinternal",
    )
    .fetch_optional(pool)
    .await
    .context("cannot read the apalis notify trigger")?;
    let Some(state) = state else {
        anyhow::bail!("trigger {NOTIFY_TRIGGER} not found on apalis.jobs (apalis migrations not applied?)");
    };
    if (state != "D") == enabled {
        return Ok(false);
    }
    let sql = if enabled {
        "ALTER TABLE apalis.jobs ENABLE TRIGGER notify_workers"
    } else {
        "ALTER TABLE apalis.jobs DISABLE TRIGGER notify_workers"
    };
    sqlx::query(sql).execute(pool).await.context("cannot change the apalis notify trigger")?;
    Ok(true)
}

/// Advisory lock key held (per transaction) by the job cleanup, so only one worker process cleans at a time.
const CLEANUP_LOCK_KEY: i64 = 0x4D54_4D43_4C4E; // "MTMCLN"

/// One cleanup batch: delete up to `limit` jobs that are `Done` for longer than `retention`.
///
/// Only `Done`: the message is committed to `messages` before a job becomes Done (modes A/B/C).
/// Never `Pending`/`Queued`/`Running` (not persisted yet) nor `Failed` (DLQ, may not be in `messages`;
/// kept for investigation and replay).
///
/// Returns `None` if another process holds the cleanup lock (skip this round).
/// Deleting a Done job also frees its idempotency key: a provider retry after that is enqueued again,
/// and the second dedup layer (unique `(channel, external_message_id)` on `messages`) stops it.
pub async fn delete_done_jobs(pool: &PgPool, retention: std::time::Duration, limit: i64) -> Result<Option<u64>> {
    let mut tx = pool.begin().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(CLEANUP_LOCK_KEY)
        .fetch_one(&mut *tx)
        .await?;
    if !locked {
        return Ok(None);
    }
    // Oldest first, small batch, SKIP LOCKED: never waits on rows another session is updating.
    let deleted = sqlx::query(
        "DELETE FROM apalis.jobs WHERE id IN ( \
           SELECT id FROM apalis.jobs \
           WHERE status = 'Done' AND done_at < now() - make_interval(secs => $1) \
           ORDER BY done_at LIMIT $2 FOR UPDATE SKIP LOCKED)",
    )
    .bind(retention.as_secs_f64())
    .bind(limit)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(Some(deleted))
}

/// Delete worker rows that stopped heartbeating longer than `retention` ago and that no job
/// references any more (`jobs.lock_by` has a foreign key to `workers.id`).
/// Every worker start registers a new id (ADR-001 rule 1), so these pile up otherwise.
pub async fn delete_dead_workers(pool: &PgPool, retention: std::time::Duration) -> Result<u64> {
    let deleted = sqlx::query(
        "DELETE FROM apalis.workers w \
         WHERE w.last_seen < now() - make_interval(secs => $1) \
           AND NOT EXISTS (SELECT 1 FROM apalis.jobs j WHERE j.lock_by = w.id)",
    )
    .bind(retention.as_secs_f64())
    .execute(pool)
    .await?
    .rows_affected();
    Ok(deleted)
}

pub fn ingest_storage(pool: &PgPool, cfg: &AppConfig) -> IngestStorage {
    PostgresStorage::new(pool).with_config(storage_config(cfg))
}

/// Unique worker name per process start (ADR-001 rule 1).
///
/// Apalis recovers a dead worker's jobs only when that worker id stops heartbeating.
/// Restarting with the SAME id refreshes the heartbeat and leaves old jobs stuck in `Running` (spike S4b).
/// The ULID suffix makes every start a new id.
pub fn unique_worker_name(role: &str) -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "local".to_string());
    format!("{role}-{}-{}", host.to_lowercase(), ulid::Ulid::generate())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_names_are_unique_per_call() {
        let a = unique_worker_name("ingest");
        let b = unique_worker_name("ingest");
        assert_ne!(a, b);
        assert!(a.starts_with("ingest-"));
    }

    #[test]
    fn config_is_explicit() {
        let cfg = AppConfig::from_lookup(|_| None).unwrap();
        let c = storage_config(&cfg);
        assert_eq!(c.queue.as_ref(), INGEST_QUEUE);
        assert_eq!(c.orphaned_duration(), cfg.queue_heartbeat * cfg.queue_missed_heartbeats as u32);
    }
}
