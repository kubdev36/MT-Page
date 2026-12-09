//! Agent replies (ADR-009): store, schedule, claim, record the delivery result.
//!
//! The `messages` row IS the send queue (transactional outbox pattern):
//! - the API stores the reply with `delivery_status = 'sending'` and its realtime event in ONE
//!   transaction, so a stored reply is always scheduled for sending and always shown;
//! - the worker's sender claims due replies (`FOR UPDATE`-style claim, re-checked per row), calls the
//!   platform, then records sent / retry / failed together with a `message.updated` event.
//!
//! Guarantees:
//! - **No loss:** a claim older than [`CLAIM_TIMEOUT_SECS`] is abandoned (sender died) and claimed again.
//! - **No duplicate reply in the DB:** `external_message_id` comes from the client's id, so the unique
//!   key `(channel_id, external_message_id)` turns a double submit into the same row.
//! - **No duplicate at the platform:** every attempt carries the same `Idempotency-Key` (message key).
//!   A platform without idempotency could show a reply twice if the sender dies between the platform's
//!   answer and our commit (at-least-once); the window is one HTTP round trip.
//! - **Order per conversation:** only the OLDEST reply still sending in a conversation can be claimed;
//!   the next one waits until it is sent or has failed for good.

use std::time::Duration;

use contracts::{AGENT_SENDER, ConversationDto, MessageDto, RealtimeEvent, outbound_external_id};
use sqlx::{PgPool, Postgres, Transaction};

use crate::rows::{ConversationRow, MessageRow};

/// A claim older than this is considered abandoned and the reply can be claimed again.
/// Must stay well above the platform request timeout (config checks `PLATFORM_TIMEOUT_MS`).
pub const CLAIM_TIMEOUT_SECS: u64 = 30;

pub enum CreateReply {
    /// Stored now (HTTP 201).
    Created(MessageDto),
    /// Same client id seen before: the reply already exists, nothing changed (HTTP 200).
    Existing(MessageDto),
    /// Conversation unknown or outside the caller's channel scope.
    NotFound,
}

/// Store an agent reply and schedule it for sending. Idempotent on `client_message_id`.
pub async fn create_reply(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    client_message_id: &str,
    content: &str,
    trace_id: &str,
) -> Result<CreateReply, sqlx::Error> {
    let mut tx = pool.begin().await?;
    // Lock the conversation row first: the same row the ingest batch updates, so a reply and an
    // inbound batch on one conversation run one after the other (one lock, no lock cycle).
    let channel_id: Option<String> = sqlx::query_scalar(
        "SELECT channel_id FROM conversations WHERE id = $1 AND channel_id = ANY($2) FOR UPDATE",
    )
    .bind(conversation_id)
    .bind(channels)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(channel_id) = channel_id else {
        return Ok(CreateReply::NotFound);
    };

    let external_id = outbound_external_id(client_message_id);
    let raw = serde_json::json!({ "clientMessageId": client_message_id, "content": content });
    let inserted: Option<i64> = sqlx::query_scalar(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction, content,
                               sent_at, received_at, persisted_at, source, trace_id, raw_payload,
                               delivery_status, next_attempt_at)
         -- clock_timestamp(), not now(): taken AFTER the conversation lock, so two replies of one
         -- conversation get increasing sent_at in the order they were stored (= sending order).
         VALUES ($1, $2, $3, $4, 'outbound', $5, clock_timestamp(), clock_timestamp(), clock_timestamp(), 'agent',
                 $6, $7, 'sending', now())
         ON CONFLICT ON CONSTRAINT uq_messages_channel_external DO NOTHING
         RETURNING id",
    )
    .bind(&channel_id)
    .bind(&external_id)
    .bind(conversation_id)
    .bind(AGENT_SENDER)
    .bind(content)
    .bind(trace_id)
    .bind(&raw)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(message_id) = inserted else {
        // Double submit / client retry: return the stored reply as it is now.
        let existing: MessageRow = sqlx::query_as(concat!(
            "SELECT ",
            message_columns!(),
            " FROM messages m WHERE m.channel_id = $1 AND m.external_message_id = $2"
        ))
        .bind(&channel_id)
        .bind(&external_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(CreateReply::Existing(existing.into()));
    };

    // Last message moves only forward by (sent_at, external_message_id), same rule as ingest.
    // A reply does not change the unread count.
    let conversation: ConversationRow = sqlx::query_as(
        "UPDATE conversations c SET
             last_message_id = CASE WHEN c.last_message_at IS NULL
                 OR (m.sent_at, m.external_message_id) > (c.last_message_at, c.last_message_external_id)
                 THEN m.id ELSE c.last_message_id END,
             last_message_external_id = CASE WHEN c.last_message_at IS NULL
                 OR (m.sent_at, m.external_message_id) > (c.last_message_at, c.last_message_external_id)
                 THEN m.external_message_id ELSE c.last_message_external_id END,
             last_message_at = CASE WHEN c.last_message_at IS NULL
                 OR (m.sent_at, m.external_message_id) > (c.last_message_at, c.last_message_external_id)
                 THEN m.sent_at ELSE c.last_message_at END,
             updated_at = now()
         FROM messages m
         WHERE c.id = $1 AND m.id = $2
         RETURNING c.id, c.channel_id, c.external_conversation_id,
                   (SELECT external_customer_id FROM customers WHERE id = c.customer_id) AS external_customer_id,
                   c.last_message_at, c.last_message_external_id,
                   (SELECT content FROM messages WHERE id = c.last_message_id) AS last_message_preview,
                   c.unread_count, c.updated_at",
    )
    .bind(conversation_id)
    .bind(message_id)
    .fetch_one(&mut *tx)
    .await?;

    let message: MessageDto = fetch_message(&mut tx, message_id).await?;
    let event = RealtimeEvent::MessagePersisted {
        event_id: format!("message.persisted:{message_id}"),
        channel_id: channel_id.clone(),
        message: message.clone(),
        conversation: ConversationDto::from(conversation),
    };
    insert_event(&mut tx, "message.persisted", conversation_id, message_id, &event).await?;
    tx.commit().await?;
    Ok(CreateReply::Created(message))
}

/// One reply claimed for sending.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OutboundJob {
    pub id: i64,
    pub channel_id: String,
    pub external_message_id: String,
    pub content: String,
    /// Attempts including this one.
    pub delivery_attempts: i32,
    pub trace_id: String,
    pub external_conversation_id: String,
    pub recipient_id: String,
}

impl OutboundJob {
    /// Stable key of the reply, sent as the platform `Idempotency-Key`.
    pub fn message_key(&self) -> String {
        contracts::message_key(&self.channel_id, &self.external_message_id)
    }
}

/// Claim up to `limit` due replies: the oldest reply still sending of each conversation, if its retry
/// time has come and nobody holds a live claim on it. Safe with several worker processes: the claim
/// conditions are re-checked on the locked row, so a reply is claimed by one sender at a time.
pub async fn claim_due(pool: &PgPool, claimer: &str, limit: i64) -> Result<Vec<OutboundJob>, sqlx::Error> {
    sqlx::query_as(
        "WITH heads AS (
             SELECT DISTINCT ON (conversation_id) id, claimed_at, next_attempt_at
             FROM messages
             WHERE delivery_status = 'sending'
             ORDER BY conversation_id, sent_at, id
         ), due AS (
             SELECT id FROM heads
             WHERE next_attempt_at <= now()
               AND (claimed_at IS NULL OR claimed_at < now() - make_interval(secs => $3))
             ORDER BY next_attempt_at
             LIMIT $2
         )
         UPDATE messages m
         SET claimed_by = $1, claimed_at = now(), delivery_attempts = m.delivery_attempts + 1
         FROM due
         WHERE m.id = due.id
           AND m.delivery_status = 'sending'
           AND (m.claimed_at IS NULL OR m.claimed_at < now() - make_interval(secs => $3))
         RETURNING m.id, m.channel_id, m.external_message_id, m.content, m.delivery_attempts, m.trace_id,
                   (SELECT c.external_conversation_id FROM conversations c WHERE c.id = m.conversation_id)
                       AS external_conversation_id,
                   (SELECT cu.external_customer_id FROM conversations c JOIN customers cu ON cu.id = c.customer_id
                    WHERE c.id = m.conversation_id) AS recipient_id",
    )
    .bind(claimer)
    .bind(limit)
    .bind(CLAIM_TIMEOUT_SECS as f64)
    .fetch_all(pool)
    .await
}

/// The platform accepted the reply. `false` = our claim was lost (it timed out and another sender
/// took the reply); that sender will resend with the same idempotency key, nothing to do here.
pub async fn mark_sent(pool: &PgPool, id: i64, claimer: &str, provider_message_id: &str) -> Result<bool, sqlx::Error> {
    finish(
        pool,
        concat!(
            "UPDATE messages m SET delivery_status = 'sent', delivered_at = now(), provider_message_id = $3,
                 delivery_error = NULL, claimed_by = NULL, claimed_at = NULL, next_attempt_at = NULL,
                 delivery_version = m.delivery_version + 1
             WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
             RETURNING ",
            message_columns!()
        ),
        id,
        claimer,
        provider_message_id,
    )
    .await
}

/// Transient failure: try again after `delay`. The reply stays `sending` (and keeps its place at the
/// head of its conversation).
pub async fn mark_retry(pool: &PgPool, id: i64, claimer: &str, error: &str, delay: Duration) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row: Option<MessageRow> = sqlx::query_as(concat!(
        "UPDATE messages m SET delivery_error = $3, claimed_by = NULL, claimed_at = NULL,
             next_attempt_at = now() + make_interval(secs => $4), delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        message_columns!()
    ))
    .bind(id)
    .bind(claimer)
    .bind(error)
    .bind(delay.as_secs_f64())
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// Permanent failure (platform refused, or attempts exhausted). The next reply of the conversation
/// may go now. An operator or the agent can retry it by hand ([`retry_failed`]).
pub async fn mark_failed(pool: &PgPool, id: i64, claimer: &str, error: &str) -> Result<bool, sqlx::Error> {
    finish(
        pool,
        concat!(
            "UPDATE messages m SET delivery_status = 'failed', delivery_error = $3,
                 claimed_by = NULL, claimed_at = NULL, next_attempt_at = NULL,
                 delivery_version = m.delivery_version + 1
             WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
             RETURNING ",
            message_columns!()
        ),
        id,
        claimer,
        error,
    )
    .await
}

async fn finish(pool: &PgPool, sql: &'static str, id: i64, claimer: &str, text: &str) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row: Option<MessageRow> =
        sqlx::query_as(sql).bind(id).bind(claimer).bind(text).fetch_optional(&mut *tx).await?;
    publish_update(tx, row).await
}

/// Commit the delivery change together with its `message.updated` event.
async fn publish_update(mut tx: Transaction<'_, Postgres>, row: Option<MessageRow>) -> Result<bool, sqlx::Error> {
    let Some(row) = row else {
        tx.rollback().await?;
        return Ok(false);
    };
    let conversation_id = row.conversation_id;
    let message: MessageDto = row.into();
    let (id, version) = (message.id.unwrap_or_default(), message.delivery.as_ref().map(|d| d.version).unwrap_or(0));
    let event = RealtimeEvent::MessageUpdated {
        event_id: format!("message.delivery:{id}:{version}"),
        channel_id: message.channel_id.clone(),
        message,
    };
    insert_event(&mut tx, "message.updated", conversation_id, id, &event).await?;
    tx.commit().await?;
    Ok(true)
}

pub enum RetryReply {
    /// Was failed, scheduled again.
    Rescheduled(MessageDto),
    /// Not failed (sending or sent already): unchanged, so a double click is harmless.
    Unchanged(MessageDto),
    NotFound,
}

/// Manual retry of a failed reply (button "Thử lại"): back to `sending`, attempts from zero.
pub async fn retry_failed(pool: &PgPool, channels: &[String], id: i64) -> Result<RetryReply, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row: Option<MessageRow> = sqlx::query_as(concat!(
        "UPDATE messages m SET delivery_status = 'sending', delivery_attempts = 0, next_attempt_at = now(),
             delivery_error = NULL, claimed_by = NULL, claimed_at = NULL, delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.delivery_status = 'failed' AND m.channel_id = ANY($2)
         RETURNING ",
        message_columns!()
    ))
    .bind(id)
    .bind(channels)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = row {
        let dto: MessageDto = row.clone().into();
        publish_update(tx, Some(row)).await?;
        return Ok(RetryReply::Rescheduled(dto));
    }
    let current: Option<MessageRow> = sqlx::query_as(concat!(
        "SELECT ",
        message_columns!(),
        " FROM messages m WHERE m.id = $1 AND m.direction = 'outbound' AND m.channel_id = ANY($2)"
    ))
    .bind(id)
    .bind(channels)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(match current {
        Some(row) => RetryReply::Unchanged(row.into()),
        None => RetryReply::NotFound,
    })
}

async fn fetch_message(tx: &mut Transaction<'_, Postgres>, id: i64) -> Result<MessageDto, sqlx::Error> {
    let row: MessageRow =
        sqlx::query_as(concat!("SELECT ", message_columns!(), " FROM messages m WHERE m.id = $1"))
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    Ok(row.into())
}

async fn insert_event(
    tx: &mut Transaction<'_, Postgres>,
    event_type: &str,
    conversation_id: i64,
    message_id: i64,
    event: &RealtimeEvent,
) -> Result<(), sqlx::Error> {
    let (event_key, payload) = match event {
        RealtimeEvent::MessagePersisted { event_id, .. } | RealtimeEvent::MessageUpdated { event_id, .. } => {
            (event_id.clone(), serde_json::to_value(event).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
        }
        _ => return Err(sqlx::Error::Protocol("unexpected outbound event type".into())),
    };
    sqlx::query(
        "INSERT INTO outbox_events (event_key, event_type, aggregate_id, message_id, payload)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (event_key) DO NOTHING",
    )
    .bind(event_key)
    .bind(event_type)
    .bind(conversation_id)
    .bind(message_id)
    .bind(payload)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
