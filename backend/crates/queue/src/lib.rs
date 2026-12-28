//! Thin layer over apalis-postgres holding the ADR-001 rules, so API and worker cannot forget them.

use anyhow::{Context, Result};
use apalis::prelude::{TaskBuilder, TaskSink, TaskSinkError};
use apalis_postgres::{Config, PgPool, PostgresStorage};
use common::AppConfig;
use contracts::MessageEnvelope;

/// Name of the unique index apalis-postgres puts on `(job_type, idempotency_key)`.
const IDEMPOTENCY_INDEX: &str = "idx_jobs_idempotency_key";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueOutcome {
    /// Committed to `apalis.jobs`: safe to answer HTTP 200.
    Accepted,
    /// Same idempotency key already queued. Also answer 200, otherwise the provider retries forever.
    Duplicate,
}

/// Returns only after the INSERT is committed. Idempotency key = stable message key: queued once.
pub async fn enqueue(
    storage: &mut IngestStorage,
    envelope: MessageEnvelope,
    max_attempts: usize,
) -> Result<EnqueueOutcome, TaskSinkError<apalis_postgres::Error>> {
    let key = envelope.message_key();
    let task = TaskBuilder::new(envelope)
        .idempotency_key(key)
        .max_attempts(max_attempts)
        .build();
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

pub const INGEST_QUEUE: &str = "ingest";

pub type IngestStorage = PostgresStorage<MessageEnvelope>;

/// Idempotent.
pub async fn run_migrations(pool: &PgPool) -> Result<()> {
    PostgresStorage::setup(pool).await.context("apalis migrations failed")?;
    tracing::info!(stage = "migrate", "apalis queue migrations applied");
    Ok(())
}

/// Values always set explicitly (ADR-001 rule 6: docs and code defaults differ).
pub fn storage_config(cfg: &AppConfig) -> Config {
    Config::default()
        .queue(INGEST_QUEUE)
        .batch_size(cfg.queue_fetch_batch)
        .heartbeat_interval(cfg.queue_heartbeat)
        .missed_heartbeats(cfg.queue_missed_heartbeats)
}

/// Apalis `AFTER INSERT` trigger on `apalis.jobs` calling `pg_notify`. A NOTIFY takes one global lock at
/// commit, so concurrent webhook commits serialize behind it (`Lock:object`).
pub const NOTIFY_TRIGGER: &str = "notify_workers";

/// Returns true if it had to change. Checks first: ALTER TABLE takes an exclusive lock on `apalis.jobs`.
pub async fn set_insert_notify(pool: &PgPool, enabled: bool) -> Result<bool> {
    // tgenabled: 'O' = enabled (origin), 'D' = disabled.
    let state = sqlx::query_scalar!(
        r#"SELECT tgenabled::text AS "state!" FROM pg_trigger
         WHERE tgrelid = 'apalis.jobs'::regclass AND tgname = 'notify_workers' AND NOT tgisinternal"#,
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
    let change = if enabled {
        sqlx::query!("ALTER TABLE apalis.jobs ENABLE TRIGGER notify_workers")
            .execute(pool)
            .await
    } else {
        sqlx::query!("ALTER TABLE apalis.jobs DISABLE TRIGGER notify_workers")
            .execute(pool)
            .await
    };
    change.context("cannot change the apalis notify trigger")?;
    Ok(true)
}

/// A job of the DLQ: failed on every attempt it had.
#[derive(Debug, serde::Serialize)]
pub struct FailedJob {
    pub id: String,
    pub job_type: String,
    pub attempts: i32,
    pub run_at: chrono::DateTime<chrono::Utc>,
    /// apalis' record of the last attempt (its error), as JSON.
    pub last_result: Option<serde_json::Value>,
}

/// The DLQ, oldest first. Its message is not stored, and a platform sending it again is a duplicate of the job, so
/// only [`replay_failed`] gets it in.
pub async fn failed_jobs(pool: &PgPool, limit: i64) -> Result<Vec<FailedJob>> {
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            i32,
            chrono::DateTime<chrono::Utc>,
            Option<serde_json::Value>,
        ),
    >(
        "SELECT id, job_type, attempts, run_at, last_result::jsonb FROM apalis.jobs
         WHERE status = 'Failed' AND attempts >= max_attempts ORDER BY run_at LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .context("cannot read the failed jobs")?;
    Ok(rows
        .into_iter()
        .map(|(id, job_type, attempts, run_at, last_result)| FailedJob {
            id,
            job_type,
            attempts,
            run_at,
            last_result,
        })
        .collect())
}

/// Gives jobs of the DLQ (`id`, or all of them) `attempts` more attempts, from now. apalis takes a `Failed` job
/// again while it has attempts left; the attempts already made stay on record. The number replayed.
pub async fn replay_failed(pool: &PgPool, id: Option<&str>, attempts: i32) -> Result<u64> {
    let done = sqlx::query(
        "UPDATE apalis.jobs SET max_attempts = attempts + $2, run_at = now()
         WHERE status = 'Failed' AND attempts >= max_attempts AND ($1::text IS NULL OR id = $1)",
    )
    .bind(id)
    .bind(attempts.max(1))
    .execute(pool)
    .await
    .context("cannot replay the failed jobs")?;
    Ok(done.rows_affected())
}

// A job waits without holding a worker slot (concurrency): instead of sleeping in its handler, it moves its own
// `run_at`, which `apalis.get_jobs` and the lock of a fetched job both require to be past. apalis 1.2 does not touch
// `run_at` when it records a result, so the job is fetched again only then. The handler runs these while its job is
// `Queued` or `Running`; its Lock event, if not yet written, then no longer matches (`run_at` is ahead), and is
// dropped anyway when written with the result.

/// The failed attempt being finished is tried again only after `delay`. Then the handler returns its error, and
/// apalis records `Failed` with one attempt more, as before. `false`: the job was not found running.
pub async fn retry_after(pool: &PgPool, job_id: &str, delay: std::time::Duration) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "UPDATE apalis.jobs SET run_at = now() + make_interval(secs => $2)
         WHERE id = $1 AND status IN ('Queued', 'Running')",
        job_id,
        delay.as_secs_f64(),
    )
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Key of the job's metadata (apalis keeps it as text) holding when it started to wait, in ms since 1970.
const WAITING_SINCE: &str = "mtm_waiting_since_ms";

/// Since when the job has been waiting ([`wait_again`]), `None` if it never has.
pub async fn waiting_since(pool: &PgPool, job_id: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>, sqlx::Error> {
    let ms = sqlx::query_scalar!(
        r#"SELECT (metadata -> $2)::bigint AS "ms" FROM apalis.jobs WHERE id = $1"#,
        job_id,
        WAITING_SINCE,
    )
    .fetch_optional(pool)
    .await?
    .flatten();
    Ok(ms.and_then(chrono::DateTime::from_timestamp_millis))
}

/// Puts the job back as not started, to run again after `delay`, without an attempt more: waiting is not failing.
/// The first time, notes when it started to wait. Then the handler returns `Ok`: apalis' record of that result looks
/// for the job under this worker, finds it under none, and changes nothing. `false`: the job was not found running.
pub async fn wait_again(pool: &PgPool, job_id: &str, delay: std::time::Duration) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "UPDATE apalis.jobs SET status = 'Pending', lock_by = NULL, lock_at = NULL,
             run_at = now() + make_interval(secs => $2),
             metadata = COALESCE(metadata, ''::hstore)
                 || hstore($3, COALESCE(metadata -> $3, (extract(epoch FROM now()) * 1000)::bigint::text))
         WHERE id = $1 AND status IN ('Queued', 'Running')",
        job_id,
        delay.as_secs_f64(),
        WAITING_SINCE,
    )
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Only one worker process cleans at a time.
const CLEANUP_LOCK_KEY: i64 = 0x4D54_4D43_4C4E; // "MTMCLN"

/// Only `Done` jobs: their message is already committed. `Failed` (DLQ) is kept for replay.
/// `None` if another process holds the cleanup lock. A provider retry after deletion is enqueued again
/// and stopped by the unique `(channel_id, external_message_id)` on `messages`.
pub async fn delete_done_jobs(pool: &PgPool, retention: std::time::Duration, limit: i64) -> Result<Option<u64>> {
    let mut tx = pool.begin().await?;
    let locked = sqlx::query_scalar!(r#"SELECT pg_try_advisory_xact_lock($1) AS "locked!""#, CLEANUP_LOCK_KEY)
        .fetch_one(&mut *tx)
        .await?;
    if !locked {
        return Ok(None);
    }
    // SKIP LOCKED: never waits on rows another session is updating.
    let deleted = sqlx::query!(
        "DELETE FROM apalis.jobs WHERE id IN (
           SELECT id FROM apalis.jobs
           WHERE status = 'Done' AND done_at < now() - make_interval(secs => $1)
           ORDER BY done_at LIMIT $2 FOR UPDATE SKIP LOCKED)",
        retention.as_secs_f64(),
        limit,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(Some(deleted))
}

/// Only workers no job references (`jobs.lock_by` FK). Every start registers a new id (ADR-001 rule 1).
pub async fn delete_dead_workers(pool: &PgPool, retention: std::time::Duration) -> Result<u64> {
    let deleted = sqlx::query!(
        "DELETE FROM apalis.workers w
         WHERE w.last_seen < now() - make_interval(secs => $1)
           AND NOT EXISTS (SELECT 1 FROM apalis.jobs j WHERE j.lock_by = w.id)",
        retention.as_secs_f64(),
    )
    .execute(pool)
    .await?
    .rows_affected();
    Ok(deleted)
}

pub fn ingest_storage(pool: &PgPool, cfg: &AppConfig) -> IngestStorage {
    PostgresStorage::new(pool).with_config(storage_config(cfg))
}

/// New id per start (ADR-001 rule 1): apalis recovers a dead worker's jobs only when its id stops
/// heartbeating, so reusing the id would leave old jobs stuck in `Running`.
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
        assert_eq!(
            c.orphaned_duration(),
            cfg.queue_heartbeat * cfg.queue_missed_heartbeats as u32
        );
    }
}
