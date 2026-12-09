//! Persist ONE message in ONE transaction. Used by the batch flusher to isolate a poison message when a
//! whole batch fails (`batch.split`); was also mode A (removed, ADR-007).
//!
//! Idempotent by construction: running the same envelope twice (job redelivery, duplicate webhook)
//! inserts nothing the second time, does not bump unread, does not create a second outbox event.
//!
//! Lock order is always customer -> conversation, so two transactions on the same conversation
//! wait for each other instead of deadlocking.

use chrono::{DateTime, Utc};
use contracts::{ConversationDto, MessageDto, MessageEnvelope, MessageState, RealtimeEvent};
use sqlx::PgPool;

use crate::rows::ConversationRow;

/// Reader scope used for read receipts until real users exist (POC has one mock reader).
pub const DEFAULT_READER: &str = "default";

#[derive(Debug, Clone, PartialEq)]
pub struct PersistOutcome {
    /// false = the message already existed (duplicate), nothing changed.
    pub inserted: bool,
    pub message_id: Option<i64>,
    pub conversation_id: i64,
}

pub async fn persist_one(pool: &PgPool, env: &MessageEnvelope) -> Result<PersistOutcome, sqlx::Error> {
    persist_one_at(pool, env, None).await
}

/// Same as [`persist_one`], also recording when the worker picked the job (latency breakdown).
pub async fn persist_one_at(
    pool: &PgPool,
    env: &MessageEnvelope,
    picked_at: Option<DateTime<Utc>>,
) -> Result<PersistOutcome, sqlx::Error> {
    let mut tx = pool.begin().await?;

    // 1. Customer. DO UPDATE (not DO NOTHING) so RETURNING always yields the id, even under races.
    let customer_id: i64 = sqlx::query_scalar(
        "INSERT INTO customers (channel_id, external_customer_id)
         VALUES ($1, $2)
         ON CONFLICT ON CONSTRAINT uq_customers_channel_external
         DO UPDATE SET updated_at = now()
         RETURNING id",
    )
    .bind(&env.channel_id)
    .bind(&env.external_customer_id)
    .fetch_one(&mut *tx)
    .await?;

    // 2. Conversation (same pattern).
    let conversation_id: i64 = sqlx::query_scalar(
        "INSERT INTO conversations (channel_id, external_conversation_id, customer_id)
         VALUES ($1, $2, $3)
         ON CONFLICT ON CONSTRAINT uq_conversations_channel_external
         DO UPDATE SET updated_at = now()
         RETURNING id",
    )
    .bind(&env.channel_id)
    .bind(&env.external_conversation_id)
    .bind(customer_id)
    .fetch_one(&mut *tx)
    .await?;

    // 3. Message. The unique key is the business-level dedup: a duplicate returns no row.
    let inserted: Option<(i64, DateTime<Utc>)> = sqlx::query_as(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction,
                               content, sent_at, received_at, source, trace_id, raw_payload, picked_at)
         VALUES ($1, $2, $3, $4, 'inbound', $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT ON CONSTRAINT uq_messages_channel_external DO NOTHING
         RETURNING id, persisted_at",
    )
    .bind(&env.channel_id)
    .bind(&env.external_message_id)
    .bind(conversation_id)
    .bind(&env.external_customer_id)
    .bind(&env.content)
    .bind(env.sent_at)
    .bind(env.received_at)
    .bind(&env.source)
    .bind(&env.trace_id)
    .bind(&env.raw_payload)
    .bind(picked_at)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((message_id, persisted_at)) = inserted else {
        // Duplicate: no side effects. Commit only releases the row locks taken above.
        tx.commit().await?;
        return Ok(PersistOutcome { inserted: false, message_id: None, conversation_id });
    };

    // 4. Side effects, only for a message actually inserted.
    //    - unread +1 unless the reader already read past this message (read watermark)
    //    - "last message" moves only forward by (sent_at, external_message_id): late messages never move it back
    //    All SET expressions see the OLD row values, so the CASE conditions are consistent.
    let conversation: ConversationRow = sqlx::query_as(
        "UPDATE conversations c SET
             unread_count = c.unread_count + CASE WHEN EXISTS (
                 SELECT 1 FROM read_receipts r
                 WHERE r.conversation_id = c.id AND r.reader_scope = $5
                   AND (r.last_read_at, r.last_read_external_id) >= ($2, $3)
             ) THEN 0 ELSE 1 END,
             last_message_id = CASE WHEN c.last_message_at IS NULL
                 OR ($2, $3) > (c.last_message_at, c.last_message_external_id) THEN $4 ELSE c.last_message_id END,
             last_message_external_id = CASE WHEN c.last_message_at IS NULL
                 OR ($2, $3) > (c.last_message_at, c.last_message_external_id) THEN $3 ELSE c.last_message_external_id END,
             last_message_at = CASE WHEN c.last_message_at IS NULL
                 OR ($2, $3) > (c.last_message_at, c.last_message_external_id) THEN $2 ELSE c.last_message_at END,
             updated_at = now()
         WHERE c.id = $1
         RETURNING c.id, c.channel_id, c.external_conversation_id,
                   (SELECT external_customer_id FROM customers WHERE id = c.customer_id) AS external_customer_id,
                   c.last_message_at, c.last_message_external_id,
                   (SELECT content FROM messages WHERE id = c.last_message_id) AS last_message_preview,
                   c.unread_count, c.updated_at",
    )
    .bind(conversation_id)
    .bind(env.sent_at)
    .bind(&env.external_message_id)
    .bind(message_id)
    .bind(DEFAULT_READER)
    .fetch_one(&mut *tx)
    .await?;

    // 5. Transactional outbox: the event exists if and only if the message exists.
    let (event_key, payload) =
        persisted_event(env, message_id, conversation_id, persisted_at, ConversationDto::from(conversation))?;
    sqlx::query(
        "INSERT INTO outbox_events (event_key, event_type, aggregate_id, message_id, payload)
         VALUES ($1, 'message.persisted', $2, $3, $4)
         ON CONFLICT (event_key) DO NOTHING",
    )
    .bind(&event_key)
    .bind(conversation_id)
    .bind(message_id)
    .bind(&payload)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(PersistOutcome { inserted: true, message_id: Some(message_id), conversation_id })
}

/// Outbox row for a stored message: `(event_key, payload)`. Same shape in mode A and mode B.
pub(crate) fn persisted_event(
    env: &MessageEnvelope,
    message_id: i64,
    conversation_id: i64,
    persisted_at: DateTime<Utc>,
    conversation: ConversationDto,
) -> Result<(String, serde_json::Value), sqlx::Error> {
    let event_key = format!("message.persisted:{message_id}");
    let event = RealtimeEvent::MessagePersisted {
        event_id: event_key.clone(),
        channel_id: env.channel_id.clone(),
        message: MessageDto {
            message_key: env.message_key(),
            id: Some(message_id),
            channel_id: env.channel_id.clone(),
            conversation_id: Some(conversation_id),
            external_conversation_id: env.external_conversation_id.clone(),
            external_message_id: env.external_message_id.clone(),
            sender_id: env.external_customer_id.clone(),
            direction: "inbound".to_string(),
            content: env.content.clone(),
            sent_at: env.sent_at,
            received_at: env.received_at,
            persisted_at: Some(persisted_at),
            state: MessageState::Persisted,
            trace_id: env.trace_id.clone(),
            delivery: None,
        },
        conversation,
    };
    let payload = serde_json::to_value(&event).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    Ok((event_key, payload))
}
