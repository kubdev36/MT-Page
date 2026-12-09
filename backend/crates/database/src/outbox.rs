//! Transactional outbox: rows are written in the same transaction as the message (see ingest.rs),
//! then a dispatcher claims, publishes and marks them.
//!
//! Delivery is at-least-once: a crash after publish but before `mark_published` publishes again.
//! Consumers (the UI) upsert by stable key, so a repeat is harmless.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

/// A claim older than this is considered abandoned (dispatcher died) and can be claimed again.
const CLAIM_TIMEOUT_SECS: f64 = 30.0;

pub struct OutboxRow {
    pub id: i64,
    pub payload: serde_json::Value,
}

/// Claim up to `limit` unpublished events, oldest first. Safe with several dispatchers (SKIP LOCKED).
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

/// `published[i]` = moment event `ids[i]` was handed to Redis (dispatcher clock), so `published_at`
/// is the real publish time of each event, not the time of this UPDATE (latency breakdown).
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

/// Give claimed events back (publish failed) so the next round retries them.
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

/// Backlog size and age of the oldest unpublished event (seconds), for monitoring/debug.
pub async fn backlog(pool: &PgPool) -> Result<(i64, Option<f64>), sqlx::Error> {
    sqlx::query_as(
        "SELECT count(*), extract(epoch FROM now() - min(created_at))::float8
         FROM outbox_events WHERE published_at IS NULL",
    )
    .fetch_one(pool)
    .await
}
