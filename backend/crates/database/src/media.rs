//! Image rows (ADR-011). Inbound: `pending` -> `stored` | `failed`, downloaded by the worker.
//! Agent uploads are inserted as `stored` and linked to a message when the reply is created.

use std::time::Duration;

use contracts::{AttachmentDto, MessageEnvelope};
use sqlx::{PgPool, Postgres, Transaction};

/// A claimed download is retried after this if nobody recorded its result (worker died).
/// Must stay well above the download timeout.
pub const DOWNLOAD_LEASE_SECS: u64 = 60;

/// Schedules the downloads of newly stored messages, in the message transaction.
pub(crate) async fn insert_pending(
    tx: &mut Transaction<'_, Postgres>,
    messages: &[(i64, &MessageEnvelope)],
) -> Result<(), sqlx::Error> {
    let (mut ids, mut channels, mut message_ids, mut urls) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (message_id, env) in messages {
        for a in &env.attachments {
            ids.push(a.id.as_str());
            channels.push(env.channel_id.as_str());
            message_ids.push(*message_id);
            urls.push(a.source_url.as_str());
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query!(
        "INSERT INTO media (id, channel_id, message_id, source_url, status)
         SELECT id, ch, msg, url, 'pending'
         FROM UNNEST($1::text[], $2::text[], $3::int8[], $4::text[]) AS t(id, ch, msg, url)",
        &ids as &[&str],
        &channels as &[&str],
        &message_ids,
        &urls as &[&str],
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DownloadJob {
    pub id: String,
    pub source_url: String,
    /// Attempts including this one.
    pub attempts: i32,
}

pub async fn claim_downloads(pool: &PgPool, limit: i64) -> Result<Vec<DownloadJob>, sqlx::Error> {
    sqlx::query_as!(
        DownloadJob,
        r#"UPDATE media SET attempts = attempts + 1, next_attempt_at = now() + make_interval(secs => $2)
         WHERE id IN (
             SELECT id FROM media WHERE status = 'pending' AND next_attempt_at <= now()
             ORDER BY next_attempt_at LIMIT $1 FOR UPDATE SKIP LOCKED
         )
         RETURNING id, source_url AS "source_url!", attempts"#,
        limit,
        DOWNLOAD_LEASE_SECS as f64,
    )
    .fetch_all(pool)
    .await
}

/// Call after the file is on disk. Harmless if a second worker downloaded the same image.
pub async fn mark_stored(pool: &PgPool, id: &str, content_type: &str, size: i64) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE media SET status = 'stored', content_type = $2, size_bytes = $3, stored_at = now(), last_error = NULL
         WHERE id = $1 AND status <> 'stored'",
        id,
        content_type,
        size,
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_retry(pool: &PgPool, id: &str, error: &str, delay: Duration) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE media SET last_error = $2, next_attempt_at = now() + make_interval(secs => $3)
         WHERE id = $1 AND status = 'pending'",
        id,
        error,
        delay.as_secs_f64(),
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_failed(pool: &PgPool, id: &str, error: &str) -> Result<(), sqlx::Error> {
    sqlx::query!("UPDATE media SET status = 'failed', last_error = $2 WHERE id = $1 AND status = 'pending'", id, error)
        .execute(pool)
        .await?;
    Ok(())
}

/// Id the image already has at a platform that keeps uploads (Zalo).
pub async fn provider_attachment(pool: &PgPool, id: &str) -> Result<Option<String>, sqlx::Error> {
    let found = sqlx::query_scalar!("SELECT provider_attachment_id FROM media WHERE id = $1", id).fetch_optional(pool).await?;
    Ok(found.flatten())
}

/// `None` = the platform no longer knows it.
pub async fn set_provider_attachment(pool: &PgPool, id: &str, attachment_id: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query!("UPDATE media SET provider_attachment_id = $2 WHERE id = $1", id, attachment_id).execute(pool).await?;
    Ok(())
}

/// An agent upload whose file is already on disk.
pub async fn insert_upload(
    pool: &PgPool,
    id: &str,
    channel_id: &str,
    content_type: &str,
    size: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO media (id, channel_id, status, content_type, size_bytes, stored_at)
         VALUES ($1, $2, 'stored', $3, $4, now())",
        id,
        channel_id,
        content_type,
        size,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// `false` = some image is unknown, of another channel, or already sent; the caller must roll back.
pub(crate) async fn link_uploads(
    tx: &mut Transaction<'_, Postgres>,
    channel_id: &str,
    message_id: i64,
    attachments: &[AttachmentDto],
) -> Result<bool, sqlx::Error> {
    if attachments.is_empty() {
        return Ok(true);
    }
    let ids: Vec<&str> = attachments.iter().map(|a| a.id.as_str()).collect();
    let linked = sqlx::query!(
        "UPDATE media SET message_id = $1
         WHERE id = ANY($2) AND channel_id = $3 AND status = 'stored' AND message_id IS NULL",
        message_id,
        &ids as &[&str],
        channel_id,
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok(linked == ids.len() as u64)
}

pub enum MediaState {
    Pending,
    Failed,
    Stored { content_type: String },
}

/// `None` = unknown or out of the caller's scope.
pub async fn find(pool: &PgPool, channels: &[String], id: &str) -> Result<Option<MediaState>, sqlx::Error> {
    let row = sqlx::query!(
        "SELECT status, content_type FROM media WHERE id = $1 AND channel_id = ANY($2)",
        id,
        channels,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| match (r.status.as_str(), r.content_type) {
        ("stored", Some(content_type)) => MediaState::Stored { content_type },
        ("failed", _) => MediaState::Failed,
        _ => MediaState::Pending,
    }))
}
