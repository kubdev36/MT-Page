//! Mode B (micro-batch): persist MANY messages in ONE transaction with a fixed number of statements
//! (5 per batch instead of 5 per message). Same business rules as `ingest::persist_one`:
//!
//! - message stored once per (channel_id, external_message_id): duplicates in the batch or already in
//!   the DB produce no row, no unread increment, no outbox event;
//! - unread += number of NEW messages not covered by the read watermark;
//! - last message only moves forward by (sent_at, external_message_id);
//! - one outbox event per new message, in the same transaction.
//!
//! Deadlocks: customers and conversations are upserted in sorted key order, so two concurrent batches
//! (two worker processes) lock rows in the same order.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use contracts::{ConversationDto, MessageEnvelope};
use sqlx::PgPool;

use crate::{
    ingest::{DEFAULT_READER, PersistOutcome, persisted_event},
    rows::ConversationRow,
};

/// Result of one batch: one outcome per input envelope, same order as the input.
#[derive(Debug)]
pub struct BatchOutcome {
    pub outcomes: Vec<PersistOutcome>,
    pub inserted: usize,
}

pub async fn persist_batch(pool: &PgPool, envs: &[MessageEnvelope]) -> Result<BatchOutcome, sqlx::Error> {
    persist_batch_at(pool, envs, &[]).await
}

/// Same as [`persist_batch`]; `picked_at[i]` = when the worker picked envelope i (latency breakdown).
/// Empty slice = not recorded.
pub async fn persist_batch_at(
    pool: &PgPool,
    envs: &[MessageEnvelope],
    picked_at: &[DateTime<Utc>],
) -> Result<BatchOutcome, sqlx::Error> {
    if envs.is_empty() {
        return Ok(BatchOutcome { outcomes: Vec::new(), inserted: 0 });
    }
    let mut tx = pool.begin().await?;

    // 1. Customers (distinct, sorted).
    let customers: BTreeMap<(&str, &str), ()> =
        envs.iter().map(|e| ((e.channel_id.as_str(), e.external_customer_id.as_str()), ())).collect();
    let (c_channel, c_ext): (Vec<&str>, Vec<&str>) = customers.keys().copied().unzip();
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "INSERT INTO customers (channel_id, external_customer_id)
         SELECT * FROM UNNEST($1::text[], $2::text[])
         ON CONFLICT ON CONSTRAINT uq_customers_channel_external
         DO UPDATE SET updated_at = now()
         RETURNING id, channel_id, external_customer_id",
    )
    .bind(&c_channel)
    .bind(&c_ext)
    .fetch_all(&mut *tx)
    .await?;
    let customer_ids: HashMap<(String, String), i64> = rows.into_iter().map(|(id, ch, ext)| ((ch, ext), id)).collect();

    // 2. Conversations (distinct, sorted). The first message of a conversation decides its customer.
    let mut conversations: BTreeMap<(&str, &str), i64> = BTreeMap::new();
    for e in envs {
        let customer = customer_ids[&(e.channel_id.clone(), e.external_customer_id.clone())];
        conversations.entry((e.channel_id.as_str(), e.external_conversation_id.as_str())).or_insert(customer);
    }
    let mut v_channel = Vec::with_capacity(conversations.len());
    let mut v_ext = Vec::with_capacity(conversations.len());
    let mut v_customer = Vec::with_capacity(conversations.len());
    for ((ch, ext), customer) in &conversations {
        v_channel.push(*ch);
        v_ext.push(*ext);
        v_customer.push(*customer);
    }
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "INSERT INTO conversations (channel_id, external_conversation_id, customer_id)
         SELECT * FROM UNNEST($1::text[], $2::text[], $3::int8[])
         ON CONFLICT ON CONSTRAINT uq_conversations_channel_external
         DO UPDATE SET updated_at = now()
         RETURNING id, channel_id, external_conversation_id",
    )
    .bind(&v_channel)
    .bind(&v_ext)
    .bind(&v_customer)
    .fetch_all(&mut *tx)
    .await?;
    let conversation_ids: HashMap<(String, String), i64> =
        rows.into_iter().map(|(id, ch, ext)| ((ch, ext), id)).collect();
    let conv_of = |e: &MessageEnvelope| conversation_ids[&(e.channel_id.clone(), e.external_conversation_id.clone())];

    // 3. Messages. In-batch duplicates are dropped here (first occurrence wins); DB duplicates by ON CONFLICT.
    let mut first_index: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, e) in envs.iter().enumerate() {
        first_index.entry((e.channel_id.as_str(), e.external_message_id.as_str())).or_insert(i);
    }
    let unique: Vec<usize> = {
        let mut v: Vec<usize> = first_index.values().copied().collect();
        v.sort_unstable();
        v
    };
    let pick = |f: fn(&MessageEnvelope) -> String| unique.iter().map(|&i| f(&envs[i])).collect::<Vec<_>>();
    let m_conv: Vec<i64> = unique.iter().map(|&i| conv_of(&envs[i])).collect();
    let m_sent: Vec<DateTime<Utc>> = unique.iter().map(|&i| envs[i].sent_at).collect();
    let m_received: Vec<DateTime<Utc>> = unique.iter().map(|&i| envs[i].received_at).collect();
    let m_raw: Vec<serde_json::Value> = unique.iter().map(|&i| envs[i].raw_payload.clone()).collect();
    let m_picked: Vec<Option<DateTime<Utc>>> = unique.iter().map(|&i| picked_at.get(i).copied()).collect();
    let inserted_rows: Vec<(i64, String, String, DateTime<Utc>)> = sqlx::query_as(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction,
                               content, sent_at, received_at, source, trace_id, raw_payload, picked_at)
         SELECT ch, ext, conv, sender, 'inbound', content, sent, received, source, trace, raw, picked
         FROM UNNEST($1::text[], $2::text[], $3::int8[], $4::text[], $5::text[],
                     $6::timestamptz[], $7::timestamptz[], $8::text[], $9::text[], $10::jsonb[],
                     $11::timestamptz[])
              AS t(ch, ext, conv, sender, content, sent, received, source, trace, raw, picked)
         ON CONFLICT ON CONSTRAINT uq_messages_channel_external DO NOTHING
         RETURNING id, channel_id, external_message_id, persisted_at",
    )
    .bind(pick(|e| e.channel_id.clone()))
    .bind(pick(|e| e.external_message_id.clone()))
    .bind(&m_conv)
    .bind(pick(|e| e.external_customer_id.clone()))
    .bind(pick(|e| e.content.clone()))
    .bind(&m_sent)
    .bind(&m_received)
    .bind(pick(|e| e.source.clone()))
    .bind(pick(|e| e.trace_id.clone()))
    .bind(&m_raw)
    .bind(&m_picked)
    .fetch_all(&mut *tx)
    .await?;

    // envelope index -> (message id, persisted_at) for messages actually inserted now
    let mut new_rows: HashMap<usize, (i64, DateTime<Utc>)> = HashMap::with_capacity(inserted_rows.len());
    for (id, ch, ext, persisted_at) in inserted_rows {
        if let Some(&i) = first_index.get(&(ch.as_str(), ext.as_str())) {
            new_rows.insert(i, (id, persisted_at));
        }
    }

    if !new_rows.is_empty() {
        // 4. Conversation counters, aggregated per conversation over the NEW messages only.
        let mut a_conv = Vec::with_capacity(new_rows.len());
        let mut a_msg = Vec::with_capacity(new_rows.len());
        let mut a_sent = Vec::with_capacity(new_rows.len());
        let mut a_ext = Vec::with_capacity(new_rows.len());
        for (&i, &(id, _)) in &new_rows {
            a_conv.push(conv_of(&envs[i]));
            a_msg.push(id);
            a_sent.push(envs[i].sent_at);
            a_ext.push(envs[i].external_message_id.as_str());
        }
        let updated: Vec<ConversationRow> = sqlx::query_as(
            "WITH ins AS (
                 SELECT * FROM UNNEST($1::int8[], $2::int8[], $3::timestamptz[], $4::text[])
                     AS t(conversation_id, message_id, sent_at, ext_id)
             ), agg AS (
                 SELECT i.conversation_id,
                        count(*) FILTER (WHERE NOT EXISTS (
                            SELECT 1 FROM read_receipts r
                            WHERE r.conversation_id = i.conversation_id AND r.reader_scope = $5
                              AND (r.last_read_at, r.last_read_external_id) >= (i.sent_at, i.ext_id)
                        ))::int AS unread_add,
                        (array_agg(i.message_id ORDER BY i.sent_at DESC, i.ext_id DESC))[1] AS top_id,
                        (array_agg(i.sent_at    ORDER BY i.sent_at DESC, i.ext_id DESC))[1] AS top_at,
                        (array_agg(i.ext_id     ORDER BY i.sent_at DESC, i.ext_id DESC))[1] AS top_ext
                 FROM ins i GROUP BY i.conversation_id
             )
             UPDATE conversations c SET
                 unread_count = c.unread_count + a.unread_add,
                 last_message_id = CASE WHEN c.last_message_at IS NULL
                     OR (a.top_at, a.top_ext) > (c.last_message_at, c.last_message_external_id) THEN a.top_id ELSE c.last_message_id END,
                 last_message_external_id = CASE WHEN c.last_message_at IS NULL
                     OR (a.top_at, a.top_ext) > (c.last_message_at, c.last_message_external_id) THEN a.top_ext ELSE c.last_message_external_id END,
                 last_message_at = CASE WHEN c.last_message_at IS NULL
                     OR (a.top_at, a.top_ext) > (c.last_message_at, c.last_message_external_id) THEN a.top_at ELSE c.last_message_at END,
                 updated_at = now()
             FROM agg a
             WHERE c.id = a.conversation_id
             RETURNING c.id, c.channel_id, c.external_conversation_id,
                       (SELECT external_customer_id FROM customers WHERE id = c.customer_id) AS external_customer_id,
                       c.last_message_at, c.last_message_external_id,
                       (SELECT content FROM messages WHERE id = c.last_message_id) AS last_message_preview,
                       c.unread_count, c.updated_at",
        )
        .bind(&a_conv)
        .bind(&a_msg)
        .bind(&a_sent)
        .bind(&a_ext)
        .bind(DEFAULT_READER)
        .fetch_all(&mut *tx)
        .await?;
        let conversation_dtos: HashMap<i64, ConversationDto> =
            updated.into_iter().map(|r| (r.id, ConversationDto::from(r))).collect();

        // 5. Outbox: one event per new message (each carries the conversation state after the batch).
        let mut o_key = Vec::with_capacity(new_rows.len());
        let mut o_conv = Vec::with_capacity(new_rows.len());
        let mut o_msg = Vec::with_capacity(new_rows.len());
        let mut o_payload = Vec::with_capacity(new_rows.len());
        let mut ordered: Vec<(&usize, &(i64, DateTime<Utc>))> = new_rows.iter().collect();
        ordered.sort_by_key(|(_, (id, _))| *id);
        for (&i, &(id, persisted_at)) in ordered {
            let conv_id = conv_of(&envs[i]);
            let Some(dto) = conversation_dtos.get(&conv_id) else {
                return Err(sqlx::Error::RowNotFound); // cannot happen: every new message's conversation was updated
            };
            let (key, payload) = persisted_event(&envs[i], id, conv_id, persisted_at, dto.clone())?;
            o_key.push(key);
            o_conv.push(conv_id);
            o_msg.push(id);
            o_payload.push(payload);
        }
        sqlx::query(
            "INSERT INTO outbox_events (event_key, event_type, aggregate_id, message_id, payload)
             SELECT key, 'message.persisted', conv, msg, payload
             FROM UNNEST($1::text[], $2::int8[], $3::int8[], $4::jsonb[]) AS t(key, conv, msg, payload)
             ON CONFLICT (event_key) DO NOTHING",
        )
        .bind(&o_key)
        .bind(&o_conv)
        .bind(&o_msg)
        .bind(&o_payload)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    let outcomes = envs
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let conversation_id = conv_of(e);
            match new_rows.get(&i) {
                Some(&(id, _)) => PersistOutcome { inserted: true, message_id: Some(id), conversation_id },
                None => PersistOutcome { inserted: false, message_id: None, conversation_id },
            }
        })
        .collect();
    Ok(BatchOutcome { outcomes, inserted: new_rows.len() })
}
