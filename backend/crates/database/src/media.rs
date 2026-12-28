//! Rows of images, files, stickers, videos and voice messages (ADR-011, ADR-013, ADR-014, ADR-017, ADR-018). Inbound: `pending` -> `stored` | `failed`, downloaded by the worker.
//! Agent uploads are inserted as `stored` and linked to a message when the reply is created.

use std::time::Duration;

use contracts::{AttachmentDto, AttachmentKind, MessageEnvelope};
use sqlx::{PgPool, Postgres, Transaction};

/// A claimed download is retried after this if nobody recorded its result (worker died). The worker extends it
/// while the download goes on ([`extend_lease`]), so a large file on a slow link is not taken by a second worker.
pub const DOWNLOAD_LEASE_SECS: u64 = 60;
/// Claims of one file, the last included. A file still pending after that many (the worker died each time, or its
/// task panicked, before recording a result) is failed at the next claim instead of being tried forever.
pub const MAX_DOWNLOAD_ATTEMPTS: i32 = 12;

/// Schedules the downloads of newly stored messages, in the message transaction.
pub(crate) async fn insert_pending(
    tx: &mut Transaction<'_, Postgres>,
    messages: &[(i64, &MessageEnvelope)],
) -> Result<(), sqlx::Error> {
    let (mut ids, mut channels, mut message_ids, mut urls) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut kinds, mut names) = (Vec::new(), Vec::new());
    for (message_id, env) in messages {
        for a in &env.attachments {
            // Nothing to download for a location, a link without a picture or an unsupported one.
            let main = a.source_url.as_ref().map(|url| (a.id.as_str(), url, a.kind));
            let poster_id = a.video.as_ref().and_then(|v| v.poster_id.as_deref());
            let poster = poster_id
                .zip(a.poster_url.as_ref())
                .map(|(id, url)| (id, url, AttachmentKind::Image));
            for (id, url, kind) in main.into_iter().chain(poster) {
                ids.push(id);
                channels.push(env.channel_id.as_str());
                message_ids.push(*message_id);
                urls.push(url.as_str());
                kinds.push(kind.as_str());
                names.push(a.name.as_deref());
            }
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query!(
        "INSERT INTO media (id, channel_id, message_id, source_url, kind, name, status)
         SELECT id, ch, msg, url, kind, name, 'pending'
         FROM UNNEST($1::text[], $2::text[], $3::int8[], $4::text[], $5::text[], $6::text[])
             AS t(id, ch, msg, url, kind, name)",
        &ids as &[&str],
        &channels as &[&str],
        &message_ids,
        &urls as &[&str],
        &kinds as &[&str],
        &names as &[Option<&str>],
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DownloadJob {
    pub id: String,
    pub source_url: String,
    /// [`AttachmentKind::as_str`]; for a link, its picture.
    pub kind: String,
    /// Attempts including this one.
    pub attempts: i32,
}

/// Up to `limit` downloads that are due, each leased for [`DOWNLOAD_LEASE_SECS`]. In the same statement, a due file
/// already claimed [`MAX_DOWNLOAD_ATTEMPTS`] times is failed: its last claim ended without a result.
pub async fn claim_downloads(pool: &PgPool, limit: i64) -> Result<Vec<DownloadJob>, sqlx::Error> {
    sqlx::query_as!(
        DownloadJob,
        r#"WITH exhausted AS (
             UPDATE media SET status = 'failed',
                 last_error = 'no result after ' || attempts || ' tries (the worker stopped during the download)'
             WHERE id IN (
                 SELECT id FROM media WHERE status = 'pending' AND next_attempt_at <= now() AND attempts >= $3
                 FOR UPDATE SKIP LOCKED
             )
         )
         UPDATE media SET attempts = attempts + 1, next_attempt_at = now() + make_interval(secs => $2)
         WHERE id IN (
             SELECT id FROM media WHERE status = 'pending' AND next_attempt_at <= now() AND attempts < $3
             ORDER BY next_attempt_at LIMIT $1 FOR UPDATE SKIP LOCKED
         )
         RETURNING id, source_url AS "source_url!", kind AS "kind!", attempts"#,
        limit,
        DOWNLOAD_LEASE_SECS as f64,
        MAX_DOWNLOAD_ATTEMPTS,
    )
    .fetch_all(pool)
    .await
}

/// Keeps the claim of a download that is still going on. `false`: the claim is no longer this one (it ran out and
/// another worker took the file, or a result was recorded).
pub async fn extend_lease(pool: &PgPool, id: &str, attempts: i32) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "UPDATE media SET next_attempt_at = now() + make_interval(secs => $3)
         WHERE id = $1 AND status = 'pending' AND attempts = $2",
        id,
        attempts,
        DOWNLOAD_LEASE_SECS as f64,
    )
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Call after the file is on disk. Harmless if a second worker downloaded it too.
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
    sqlx::query!(
        "UPDATE media SET status = 'failed', last_error = $2 WHERE id = $1 AND status = 'pending'",
        id,
        error
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Id an upload already has at a platform that keeps uploads (Zalo).
pub async fn provider_attachment(pool: &PgPool, id: &str) -> Result<Option<String>, sqlx::Error> {
    let found = sqlx::query_scalar!("SELECT provider_attachment_id FROM media WHERE id = $1", id)
        .fetch_optional(pool)
        .await?;
    Ok(found.flatten())
}

/// `None` = the platform no longer knows it.
pub async fn set_provider_attachment(pool: &PgPool, id: &str, attachment_id: Option<&str>) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE media SET provider_attachment_id = $2 WHERE id = $1",
        id,
        attachment_id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The channel of an upload for quick messages: they are used in every channel.
pub const QUICK_CHANNEL: &str = "";

/// An agent upload whose bytes are already on disk. `file_name`: set for a file, `None` for an image.
/// `channel_id` [`QUICK_CHANNEL`] = for quick messages.
pub async fn insert_upload(
    pool: &PgPool,
    id: &str,
    channel_id: &str,
    content_type: &str,
    size: i64,
    file_name: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO media (id, channel_id, status, content_type, size_bytes, stored_at, kind, name, quick)
         VALUES ($1, $2, 'stored', $3, $4, now(), CASE WHEN $5::text IS NULL THEN 'image' ELSE 'file' END, $5, $2 = '')",
        id,
        channel_id,
        content_type,
        size,
        file_name,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Describes uploads for a reply, in the order of `ids`. `None` = one is unknown. Whether the reply may use them is
/// decided later, in its transaction (`link_uploads`).
pub async fn uploads(pool: &PgPool, ids: &[String]) -> Result<Option<Vec<AttachmentDto>>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let rows = sqlx::query!(
        "SELECT id, kind, name, size_bytes FROM media WHERE id = ANY($1) AND source_url IS NULL",
        ids,
    )
    .fetch_all(pool)
    .await?;
    let describe = |id: &String| {
        let r = rows.iter().find(|r| &r.id == id)?;
        let file = r.kind == AttachmentKind::File.as_str();
        Some(AttachmentDto {
            id: id.clone(),
            kind: if file {
                AttachmentKind::File
            } else {
                AttachmentKind::Image
            },
            name: r.name.clone(),
            size: r.size_bytes.filter(|_| file).map(|n| n as u64),
            ..Default::default()
        })
    };
    Ok(ids.iter().map(describe).collect())
}

/// Like [`uploads`], for a quick message: only uploads made for quick messages.
pub async fn quick_uploads(pool: &PgPool, ids: &[String]) -> Result<Option<Vec<AttachmentDto>>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let quick: Vec<String> = sqlx::query_scalar!("SELECT id FROM media WHERE id = ANY($1) AND quick", ids)
        .fetch_all(pool)
        .await?;
    if quick.len() != ids.len() {
        return Ok(None);
    }
    uploads(pool, ids).await
}

/// A picture or file of a quick message, to be copied for a reply.
pub struct QuickSource {
    pub content_type: String,
    pub size: i64,
    pub name: Option<String>,
}

pub async fn quick_source(pool: &PgPool, id: &str) -> Result<Option<QuickSource>, sqlx::Error> {
    sqlx::query_as!(
        QuickSource,
        r#"SELECT content_type AS "content_type!", size_bytes AS "size!", name FROM media
           WHERE id = $1 AND quick AND status = 'stored'"#,
        id,
    )
    .fetch_optional(pool)
    .await
}

/// `false` = some attachment is unknown, of another channel, already sent, or in a note; the caller must roll back.
pub(crate) async fn link_uploads(
    tx: &mut Transaction<'_, Postgres>,
    channel_id: &str,
    message_id: i64,
    attachments: &[AttachmentDto],
) -> Result<bool, sqlx::Error> {
    // A sticker is not an upload.
    let uploads = attachments.iter().filter(|a| a.kind != AttachmentKind::Sticker);
    let ids: Vec<&str> = uploads.map(|a| a.id.as_str()).collect();
    if ids.is_empty() {
        return Ok(true);
    }
    let linked = sqlx::query!(
        "UPDATE media SET message_id = $1
         WHERE id = ANY($2) AND channel_id = $3 AND status = 'stored' AND message_id IS NULL AND note_id IS NULL AND NOT quick",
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
    /// `file_name`: only of a file.
    Stored {
        content_type: String,
        file_name: Option<String>,
    },
}

/// `None` = unknown or out of the caller's scope. Those of quick messages are in every scope.
pub async fn find(pool: &PgPool, channels: &[String], id: &str) -> Result<Option<MediaState>, sqlx::Error> {
    let row = sqlx::query!(
        "SELECT status, content_type, name FROM media WHERE id = $1 AND (channel_id = ANY($2) OR quick)",
        id,
        channels,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| match (r.status.as_str(), r.content_type) {
        ("stored", Some(content_type)) => MediaState::Stored {
            content_type,
            file_name: r.name,
        },
        ("failed", _) => MediaState::Failed,
        _ => MediaState::Pending,
    }))
}
