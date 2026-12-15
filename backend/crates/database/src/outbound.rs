//! Agent replies (ADR-009): the `messages` row is the send queue; each state change commits with its event.
//! A stale claim is re-claimed (no loss); the client id is the unique key (no duplicate row); every attempt
//! sends the same `Idempotency-Key`; only the oldest `sending` reply of a conversation is claimable (order).
//! Caveat: a platform WITHOUT idempotency may deliver a reply twice if the worker dies between the
//! platform accepting it and `sent` being recorded (at-least-once).

use std::time::Duration;

use contracts::{AGENT_SENDER, ConversationDto, MessageDto, RealtimeEvent, outbound_external_id};
use sqlx::{PgPool, Postgres, Transaction};

use crate::rows::{ConversationRow, MessageRow};

/// Older claims are abandoned and re-claimed. Must stay well above `PLATFORM_TIMEOUT_MS` (checked by config).
pub const CLAIM_TIMEOUT_SECS: u64 = 30;

pub enum CreateReply {
    /// Stored now (HTTP 201).
    Created(MessageDto),
    /// Same client id seen before, nothing changed (HTTP 200).
    Existing(MessageDto),
    /// Conversation unknown or outside the caller's channel scope.
    NotFound,
}

/// Idempotent on `client_message_id`.
pub async fn create_reply(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    client_message_id: &str,
    content: &str,
    trace_id: &str,
) -> Result<CreateReply, sqlx::Error> {
    let mut tx = pool.begin().await?;
    // Lock the conversation row first, like ingest does, so a reply and an inbound batch serialize without a lock cycle.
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
        // Double submit / client retry: return the stored reply.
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

/// DISTINCT ON picks the oldest `sending` reply per conversation (order). The claim conditions are
/// re-checked on the locked row, so with several workers a reply has one sender at a time.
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

/// `false` = our claim timed out and another sender took the reply; it resends with the same idempotency key.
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

/// The reply stays `sending`, keeping its place at the head of its conversation.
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

/// Permanent failure: unblocks the next reply of the conversation. Retry by hand with [`retry_failed`].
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

/// The delivery change and its `message.updated` event commit together.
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
    Rescheduled(MessageDto),
    /// Not failed: unchanged, so a double click is harmless.
    Unchanged(MessageDto),
    NotFound,
}

/// Back to `sending`, attempts from zero.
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
