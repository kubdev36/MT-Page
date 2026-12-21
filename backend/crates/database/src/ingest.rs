//! One message per transaction; used to isolate a poison message when a whole batch fails (ADR-007).
//! Idempotent: a replay inserts nothing, bumps no unread, writes no second outbox event.
//! Lock order is always customer -> conversation, so concurrent transactions wait instead of deadlocking.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use contracts::{ConversationDto, MessageDto, MessageEnvelope, MessageState, Quote, RealtimeEvent};
use sqlx::{PgPool, Postgres, Transaction, types::Json};

/// The POC has a single mock reader.
pub const DEFAULT_READER: &str = "default";

#[derive(Debug, Clone, PartialEq)]
pub struct PersistOutcome {
    /// false = duplicate, nothing changed.
    pub inserted: bool,
    pub message_id: Option<i64>,
    pub conversation_id: i64,
}

pub async fn persist_one(pool: &PgPool, env: &MessageEnvelope) -> Result<PersistOutcome, sqlx::Error> {
    persist_one_at(pool, env, None).await
}

pub async fn persist_one_at(
    pool: &PgPool,
    env: &MessageEnvelope,
    picked_at: Option<DateTime<Utc>>,
) -> Result<PersistOutcome, sqlx::Error> {
    let mut tx = pool.begin().await?;

    // DO UPDATE (not DO NOTHING) so RETURNING always yields the id, even under races.
    let customer_id = sqlx::query_scalar!(
        "INSERT INTO customers (channel_id, external_customer_id)
         VALUES ($1, $2)
         ON CONFLICT ON CONSTRAINT uq_customers_channel_external
         DO UPDATE SET updated_at = now()
         RETURNING id",
        env.channel_id,
        env.external_customer_id,
    )
    .fetch_one(&mut *tx)
    .await?;

    let conversation_id = sqlx::query_scalar!(
        "INSERT INTO conversations (channel_id, external_conversation_id, customer_id)
         VALUES ($1, $2, $3)
         ON CONFLICT ON CONSTRAINT uq_conversations_channel_external
         DO UPDATE SET updated_at = now()
         RETURNING id",
        env.channel_id,
        env.external_conversation_id,
        customer_id,
    )
    .fetch_one(&mut *tx)
    .await?;

    // The unique key is the business-level dedup: a duplicate returns no row.
    let inserted = sqlx::query!(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction,
                               content, sent_at, received_at, source, trace_id, raw_payload, picked_at, attachments,
                               quoted_id)
         VALUES ($1, $2, $3, $4, 'inbound', $5, $6, $7, $8, $9, $10, $11, $12, $13)
         ON CONFLICT ON CONSTRAINT uq_messages_channel_external DO NOTHING
         RETURNING id, persisted_at",
        env.channel_id,
        env.external_message_id,
        conversation_id,
        env.external_customer_id,
        env.content,
        env.sent_at,
        env.received_at,
        env.source,
        env.trace_id,
        env.raw_payload,
        picked_at,
        Json(env.attachment_dtos()) as _,
        env.quoted_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let Some(row) = inserted else {
        // Duplicate: no side effects.
        tx.commit().await?;
        return Ok(PersistOutcome {
            inserted: false,
            message_id: None,
            conversation_id,
        });
    };
    let (message_id, persisted_at) = (row.id, row.persisted_at);
    crate::media::insert_pending(&mut tx, &[(message_id, env)]).await?;
    // Before the conversation is read back: its event carries the phone the customer just wrote.
    crate::contacts::note(&mut tx, &[(message_id, env)]).await?;

    // Unread +1 unless below the read watermark; last message only moves forward by (sent_at, external_message_id).
    // All SET expressions see the OLD row values, so the CASE conditions are consistent.
    let conversation = update_conversations!(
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
         WHERE c.id = $1",
        conversation_id,
        env.sent_at,
        env.external_message_id,
        message_id,
        DEFAULT_READER,
    )
    .fetch_one(&mut *tx)
    .await?;

    // Transactional outbox: the event exists if and only if the message exists.
    let quote = quotes(&mut tx, &[(message_id, env)]).await?.remove(&message_id);
    let conversation = ConversationDto::from(conversation);
    let (event_key, payload) = persisted_event(env, message_id, conversation_id, persisted_at, conversation, quote)?;
    sqlx::query!(
        "INSERT INTO outbox_events (event_key, event_type, aggregate_id, message_id, payload)
         VALUES ($1, 'message.persisted', $2, $3, $4)
         ON CONFLICT (event_key) DO NOTHING",
        event_key,
        conversation_id,
        message_id,
        payload,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(PersistOutcome {
        inserted: true,
        message_id: Some(message_id),
        conversation_id,
    })
}

/// By message id, for those that quote another message.
pub(crate) async fn quotes(
    tx: &mut Transaction<'_, Postgres>,
    stored: &[(i64, &MessageEnvelope)],
) -> Result<HashMap<i64, Quote>, sqlx::Error> {
    let ids: Vec<i64> = stored
        .iter()
        .filter(|(_, e)| e.quoted_id.is_some())
        .map(|(id, _)| *id)
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query!(
        r#"SELECT id, message_quote(conversation_id, quoted_id) AS "quote!: Json<Quote>" FROM messages WHERE id = ANY($1)"#,
        &ids,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.quote.0)).collect())
}

pub(crate) fn persisted_event(
    env: &MessageEnvelope,
    message_id: i64,
    conversation_id: i64,
    persisted_at: DateTime<Utc>,
    conversation: ConversationDto,
    quote: Option<Quote>,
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
            staff_id: None,
            direction: "inbound".to_string(),
            content: env.content.clone(),
            attachments: env.attachment_dtos(),
            quote,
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
