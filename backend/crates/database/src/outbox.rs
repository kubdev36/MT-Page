//! At-least-once: a crash between publish and `mark_published` publishes again; the UI upserts by stable key.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

/// Older claims are abandoned (dispatcher died) and re-claimed.
const CLAIM_TIMEOUT_SECS: f64 = 30.0;

pub struct OutboxRow {
    pub id: i64,
    pub payload: serde_json::Value,
}

/// Oldest first; SKIP LOCKED makes it safe with several dispatchers.
pub async fn claim(pool: &PgPool, claimer: &str, limit: i64) -> Result<Vec<OutboxRow>, sqlx::Error> {
    let mut rows: Vec<(i64, serde_json::Value)> = sqlx::query_as(
        "UPDATE outbox_events o
         SET claimed_by = $1, claimed_at = now(), attempts = o.attempts + 1
         FROM (
             SELECT id FROM outbox_events
             WHERE published_at IS NULL
               AND (claimed_at IS NULL OR claimed_at < now() - make_interval(secs => $3))
             ORDER BY id
             LIMIT $2
             FOR UPDATE SKIP LOCKED
         ) s
         WHERE o.id = s.id
         RETURNING o.id, o.payload",
    )
    .bind(claimer)
    .bind(limit)
    .bind(CLAIM_TIMEOUT_SECS)
    .fetch_all(pool)
    .await?;
    rows.sort_by_key(|(id, _)| *id); // RETURNING order is not guaranteed
    Ok(rows.into_iter().map(|(id, payload)| OutboxRow { id, payload }).collect())
}

/// `published[i]` = when `ids[i]` was handed to Redis, not the time of this UPDATE.
pub async fn mark_published(pool: &PgPool, ids: &[i64], published: &[DateTime<Utc>]) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE outbox_events o SET published_at = t.at, claimed_by = NULL, claimed_at = NULL, last_error = NULL
         FROM UNNEST($1::int8[], $2::timestamptz[]) AS t(id, at)
         WHERE o.id = t.id",
    )
    .bind(ids)
    .bind(published)
    .execute(pool)
    .await?;
    Ok(())
}

/// Publish failed: release the claim so the next round retries.
pub async fn release(pool: &PgPool, ids: &[i64], error: &str) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE outbox_events SET claimed_by = NULL, claimed_at = NULL, last_error = $2 WHERE id = ANY($1)",
    )
    .bind(ids)
    .bind(error)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn backlog(pool: &PgPool) -> Result<(i64, Option<f64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT count(*), extract(epoch FROM now() - min(created_at))::float8
         FROM outbox_events WHERE published_at IS NULL",
    )
    .fetch_one(pool)
    .await
}

/// "MTMOBX": only one worker process cleans at a time.
const CLEANUP_LOCK_KEY: i64 = 0x4D54_4D4F_4258;

/// ADR-008. `None` when another process holds the cleanup lock. Safe: unpublished events are never deleted,
/// a replayed webhook is stopped by the `messages` unique key before an event is rewritten, and nothing
/// reads a published event back (the UI catches up from `messages`).
pub async fn delete_published(
    pool: &PgPool,
    retention: std::time::Duration,
    limit: i64,
) -> Result<Option<u64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(CLEANUP_LOCK_KEY)
        .fetch_one(&mut *tx)
        .await?;
    if !locked {
        return Ok(None);
    }
    // Uses idx_outbox_published_at; SKIP LOCKED never waits on a row the dispatcher is updating.
    let deleted = sqlx::query(
        "DELETE FROM outbox_events WHERE id IN (
           SELECT id FROM outbox_events
           WHERE published_at IS NOT NULL AND published_at < now() - make_interval(secs => $1)
           ORDER BY published_at LIMIT $2 FOR UPDATE SKIP LOCKED)",
    )
    .bind(retention.as_secs_f64())
    .bind(limit)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(Some(deleted))
}
