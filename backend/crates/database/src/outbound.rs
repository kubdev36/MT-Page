//! Agent replies (ADR-009): the `messages` row is the send queue; each state change commits with its event.
//! A stale claim is re-claimed (no loss); the client id is the unique key (no duplicate row); every attempt
//! sends the same `Idempotency-Key`; only the oldest `sending` reply of a conversation is claimable (order).
//! A platform WITHOUT idempotency keys (ADR-012) gets each request at most once: [`begin_send`] commits
//! `send_started_at` before the request, and a reply claimed with it set is checked, never sent again.

use std::time::Duration;

use chrono::{DateTime, Utc};
use contracts::{
    AGENT_SENDER, AttachmentDto, ConversationDto, MessageDto, MessageEnvelope, RealtimeEvent, outbound_external_id,
};
use sqlx::{PgPool, Postgres, Transaction, types::Json};

use crate::rows::MessageRow;

/// Older claims are abandoned and re-claimed. Must stay well above `PLATFORM_TIMEOUT_MS` (checked by config).
pub const CLAIM_TIMEOUT_SECS: u64 = 30;

pub enum CreateReply {
    /// Stored now (HTTP 201).
    Created(MessageDto),
    /// Same client id seen before, nothing changed (HTTP 200).
    Existing(MessageDto),
    /// Conversation unknown or outside the caller's channel scope.
    NotFound,
    /// An attachment is unknown, of another channel, or already sent. Nothing stored.
    InvalidAttachment,
    /// The quoted message is not in the conversation, or the platform does not have it. Nothing stored.
    InvalidQuote,
}

pub struct NewReply<'a> {
    pub client_message_id: &'a str,
    pub content: &'a str,
    pub attachments: &'a [AttachmentDto],
    /// Our id of the message to quote.
    pub quote: Option<i64>,
    pub trace_id: &'a str,
    /// The signed-in staff member who sent it.
    pub staff_id: Option<i64>,
}

/// Idempotent on [`NewReply::client_message_id`].
pub async fn create_reply(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    reply: &NewReply<'_>,
) -> Result<CreateReply, sqlx::Error> {
    let &NewReply {
        client_message_id,
        content,
        attachments,
        quote,
        trace_id,
        staff_id,
    } = reply;
    let mut tx = pool.begin().await?;
    // Lock the conversation row first, like ingest does, so a reply and an inbound batch serialize without a lock cycle.
    let channel_id = sqlx::query_scalar!(
        "SELECT channel_id FROM conversations WHERE id = $1 AND channel_id = ANY($2) FOR UPDATE",
        conversation_id,
        channels,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(channel_id) = channel_id else {
        return Ok(CreateReply::NotFound);
    };

    // The platform's id of it, which a reply only has once it was sent.
    let quoted_id = match quote {
        None => None,
        Some(id) => {
            let quoted = sqlx::query_scalar!(
                "SELECT CASE WHEN direction = 'inbound' THEN external_message_id ELSE NULLIF(provider_message_id, '') END
                 FROM messages WHERE id = $1 AND conversation_id = $2",
                id,
                conversation_id,
            )
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            if quoted.is_none() {
                return Ok(CreateReply::InvalidQuote);
            }
            quoted
        }
    };

    let external_id = outbound_external_id(client_message_id);
    let raw = serde_json::json!({
        "clientMessageId": client_message_id, "content": content, "attachments": attachments, "quotedId": quoted_id,
    });
    let inserted = sqlx::query_scalar!(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction, content,
                               sent_at, received_at, persisted_at, source, trace_id, raw_payload,
                               delivery_status, next_attempt_at, attachments, quoted_id, staff_id)
         -- clock_timestamp(), not now(): taken AFTER the conversation lock, so two replies of one
         -- conversation get increasing sent_at in the order they were stored (= sending order).
         VALUES ($1, $2, $3, $4, 'outbound', $5, clock_timestamp(), clock_timestamp(), clock_timestamp(), 'agent',
                 $6, $7, 'sending', now(), $8, $9, $10)
         ON CONFLICT ON CONSTRAINT uq_messages_channel_external DO NOTHING
         RETURNING id",
        channel_id,
        external_id,
        conversation_id,
        AGENT_SENDER,
        content,
        trace_id,
        raw,
        Json(attachments) as _,
        quoted_id,
        staff_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let Some(message_id) = inserted else {
        // Double submit / client retry: return the stored reply.
        let existing = query_messages!(
            "SELECT ",
            " FROM messages m WHERE m.channel_id = $1 AND m.external_message_id = $2",
            channel_id,
            external_id,
        )
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(CreateReply::Existing(existing.into()));
    };
    if !crate::media::link_uploads(&mut tx, &channel_id, message_id, attachments).await? {
        tx.rollback().await?;
        return Ok(CreateReply::InvalidAttachment);
    }

    // Last message moves only forward by (sent_at, external_message_id), same rule as ingest.
    // A reply does not change the unread count.
    let conversation = update_conversations!(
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
             last_staff_id = COALESCE(m.staff_id, c.last_staff_id),
             updated_at = now()
         FROM messages m
         WHERE c.id = $1 AND m.id = $2",
        conversation_id,
        message_id,
    )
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

/// What became of a message the page sent, as the platform reported it (ADR-030).
#[derive(Debug, PartialEq, Eq)]
pub enum ShopMessage {
    /// Confirmed by the platform's message id, never by matching words or attachment kinds.
    Ours,
    /// Stored before.
    Known,
    /// A reply of the conversation is being sent and its platform id is not recorded yet: this may be its echo.
    /// Ask again shortly.
    Wait,
    /// The complete event is kept durably for reconciliation; it has not been discarded.
    Deferred,
    /// Sent from outside MTMPage (the platform's own inbox, a phone): stored as a sent reply of nobody.
    Stored(i64),
}

/// Our key of a reply and its part (from 0) in an echo, as the Messenger sender writes it in `metadata`:
/// `{channel}:{external message id}#{part}`. Only for a key of the echo's own channel.
fn our_part(env: &MessageEnvelope) -> Option<(String, usize)> {
    let metadata = env.raw_payload.get("message")?.get("metadata")?.as_str()?;
    let (key, part) = metadata.rsplit_once('#')?;
    let reply = key.strip_prefix(env.channel_id.as_str())?.strip_prefix(':')?;
    if reply.is_empty() {
        return None;
    }
    Some((reply.to_string(), part.parse().ok()?))
}

/// A message the page itself sent, from a webhook. Our own replies come back this way too: they are recognised by
/// the platform's id the sender recorded, and while a reply of the conversation is on its way the caller waits.
pub async fn persist_shop_message(pool: &PgPool, env: &MessageEnvelope) -> Result<ShopMessage, sqlx::Error> {
    persist_shop_message_checked(pool, env, false).await
}

/// `separate` is an operator's explicit decision that an ambiguous event is a separate message.
pub async fn persist_shop_message_checked(
    pool: &PgPool,
    env: &MessageEnvelope,
    separate: bool,
) -> Result<ShopMessage, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let customer = sqlx::query_scalar!(
        "INSERT INTO customers (channel_id, external_customer_id) VALUES ($1, $2)
         ON CONFLICT ON CONSTRAINT uq_customers_channel_external DO UPDATE SET updated_at = now()
         RETURNING id",
        env.channel_id,
        env.external_customer_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    let conversation_id = sqlx::query_scalar!(
        "INSERT INTO conversations (channel_id, external_conversation_id, customer_id) VALUES ($1, $2, $3)
         ON CONFLICT ON CONSTRAINT uq_conversations_channel_external DO UPDATE SET updated_at = now()
         RETURNING id",
        env.channel_id,
        env.external_conversation_id,
        customer,
    )
    .fetch_one(&mut *tx)
    .await?;
    // Locked like a reply locks it, so the check below and the insert see the same replies.
    sqlx::query!("SELECT id FROM conversations WHERE id = $1 FOR UPDATE", conversation_id)
        .fetch_one(&mut *tx)
        .await?;
    // Messenger: the echo of a part we sent carries our key of it (`metadata`), an exact match. Ours, whatever its
    // words; and when that part was left "Chưa rõ đã gửi", this echo is the proof it arrived.
    if let Some((reply_key, part)) = our_part(env) {
        let reply: Option<(i64, String, i32)> = sqlx::query_as(
            "SELECT id, delivery_status, cardinality(provider_part_ids) FROM messages
             WHERE channel_id = $1 AND external_message_id = $2 AND conversation_id = $3 AND direction = 'outbound'",
        )
        .bind(&env.channel_id)
        .bind(&reply_key)
        .bind(conversation_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((reply_id, status, recorded)) = reply {
            tx.rollback().await?;
            if status == "unknown"
                && usize::try_from(recorded) == Ok(part)
                && matches!(
                    confirm_sent(pool, std::slice::from_ref(&env.channel_id), reply_id).await?,
                    ReplyChange::Changed(_)
                )
            {
                sqlx::query(
                    "UPDATE messages SET provider_part_ids[cardinality(provider_part_ids)] = $2
                     WHERE id = $1 AND provider_part_ids[cardinality(provider_part_ids)] = ''",
                )
                .bind(reply_id)
                .bind(&env.external_message_id)
                .execute(pool)
                .await?;
            }
            return Ok(ShopMessage::Ours);
        }
    }
    // One statement, one snapshot: a reply the sender marks sent in between is seen either sending or with its id.
    let seen = sqlx::query!(
        r#"SELECT
               EXISTS (SELECT 1 FROM messages WHERE conversation_id = $1 AND direction = 'outbound'
                       AND external_message_id <> $2
                       AND (provider_message_id = $2 OR $2 = ANY(provider_part_ids))) AS "ours!",
               EXISTS (SELECT 1 FROM messages WHERE conversation_id = $1 AND direction = 'outbound'
                       AND delivery_status = 'unknown'
                       AND ((content <> '' AND content = $3)
                            OR ($4 AND jsonb_array_length(COALESCE(attachments, '[]'::jsonb)) > 0))) AS "unsure!",
               EXISTS (SELECT 1 FROM messages WHERE conversation_id = $1 AND direction = 'outbound'
                       AND delivery_status = 'sending' AND send_started_at IS NOT NULL) AS "in_flight!""#,
        conversation_id,
        env.external_message_id,
        env.content,
        !env.attachments.is_empty(),
    )
    .fetch_one(&mut *tx)
    .await?;
    if seen.ours {
        tx.rollback().await?;
        return Ok(ShopMessage::Ours);
    }
    if seen.unsure && !separate {
        // The reply it looks like (the same test as `unsure`), so that confirming that reply takes this as its echo.
        let suspected: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM messages WHERE conversation_id = $1 AND direction = 'outbound'
               AND delivery_status = 'unknown'
               AND ((content <> '' AND content = $2)
                    OR ($3 AND jsonb_array_length(COALESCE(attachments, '[]'::jsonb)) > 0))
             ORDER BY id DESC LIMIT 1",
        )
        .bind(conversation_id)
        .bind(&env.content)
        .bind(!env.attachments.is_empty())
        .fetch_optional(&mut *tx)
        .await?;
        tx.rollback().await?;
        crate::shop_review::defer(pool, env, "ambiguous_unknown_reply", suspected).await?;
        return Ok(ShopMessage::Deferred);
    }
    if seen.in_flight && !separate {
        tx.rollback().await?;
        return Ok(ShopMessage::Wait);
    }
    let attachments = env.attachment_dtos();
    let inserted = sqlx::query_scalar!(
        "INSERT INTO messages (channel_id, external_message_id, conversation_id, sender_id, direction, content,
                               sent_at, received_at, persisted_at, source, trace_id, raw_payload, attachments,
                               quoted_id, delivery_status, delivered_at, provider_message_id, provider_part_ids,
                               delivery_parts)
         VALUES ($1, $2, $3, $4, 'outbound', $5, $6, $7, now(), $8, $9, $10, $11, $12, 'sent', $6, $2,
                 ARRAY[$2], 1)
         ON CONFLICT ON CONSTRAINT uq_messages_channel_external DO NOTHING
         RETURNING id",
        env.channel_id,
        env.external_message_id,
        conversation_id,
        AGENT_SENDER,
        env.content,
        env.sent_at,
        env.received_at,
        env.source,
        env.trace_id,
        env.raw_payload,
        Json(&attachments) as _,
        env.quoted_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(message_id) = inserted else {
        tx.rollback().await?;
        return Ok(ShopMessage::Known);
    };
    crate::media::insert_pending(&mut tx, &[(message_id, env)]).await?;
    // Last message moves only forward, as for a reply; the unread count does not change.
    let conversation = update_conversations!(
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
         WHERE c.id = $1 AND m.id = $2",
        conversation_id,
        message_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    let message = fetch_message(&mut tx, message_id).await?;
    let event = RealtimeEvent::MessagePersisted {
        event_id: format!("message.persisted:{message_id}"),
        channel_id: env.channel_id.clone(),
        message,
        conversation: ConversationDto::from(conversation),
    };
    insert_event(&mut tx, "message.persisted", conversation_id, message_id, &event).await?;
    tx.commit().await?;
    Ok(ShopMessage::Stored(message_id))
}

#[derive(Debug, Clone)]
pub struct OutboundJob {
    pub id: i64,
    pub conversation_id: i64,
    pub channel_id: String,
    pub external_message_id: String,
    pub content: String,
    pub attachments: Json<Vec<AttachmentDto>>,
    /// The platform's id of the message to quote. Only with a text and no attachments.
    pub quoted_id: Option<String>,
    /// Attempts including this one. A check is not an attempt.
    pub delivery_attempts: i32,
    /// Set: a request was started and its outcome is unknown.
    pub send_started_at: Option<DateTime<Utc>>,
    pub delivery_checks: i32,
    pub provider_part_ids: Vec<String>,
    /// Platform messages the reply takes, once a part was started (ADR-030).
    pub delivery_parts: Option<i32>,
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
    sqlx::query_as!(
        OutboundJob,
        r#"WITH heads AS (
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
         SET claimed_by = $1, claimed_at = now(),
             delivery_attempts = m.delivery_attempts + CASE WHEN m.send_started_at IS NULL THEN 1 ELSE 0 END
         FROM due
         WHERE m.id = due.id
           AND m.delivery_status = 'sending'
           AND (m.claimed_at IS NULL OR m.claimed_at < now() - make_interval(secs => $3))
         RETURNING m.id, m.conversation_id, m.channel_id, m.external_message_id, m.content, m.delivery_attempts,
                   m.trace_id, m.quoted_id, m.send_started_at, m.delivery_checks, m.provider_part_ids,
                   m.delivery_parts, m.attachments AS "attachments: Json<Vec<AttachmentDto>>",
                   (SELECT c.external_conversation_id FROM conversations c WHERE c.id = m.conversation_id)
                       AS "external_conversation_id!",
                   (SELECT cu.external_customer_id FROM conversations c JOIN customers cu ON cu.id = c.customer_id
                    WHERE c.id = m.conversation_id) AS "recipient_id!""#,
        claimer,
        limit,
        CLAIM_TIMEOUT_SECS as f64,
    )
    .fetch_all(pool)
    .await
}

/// `false` = our claim timed out and another sender took the reply; it resends with the same idempotency key.
pub async fn mark_sent(pool: &PgPool, id: i64, claimer: &str, provider_message_id: &str) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_status = 'sent', delivered_at = now(), provider_message_id = $3,
             delivery_error = NULL, claimed_by = NULL, claimed_at = NULL, next_attempt_at = NULL,
             delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        "",
        id,
        claimer,
        provider_message_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// Call right before a request that may reach the customer. `false` = the claim was lost: do not send.
/// Renews the claim, so the request has the whole claim timeout for itself. `parts`: platform messages the whole
/// reply takes, kept for [`confirm_sent`], which does not know the platform.
pub async fn begin_send(pool: &PgPool, id: i64, claimer: &str, parts: i32) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "UPDATE messages SET send_started_at = now(), delivery_checks = 0, claimed_at = now(), delivery_parts = $3
         WHERE id = $1 AND claimed_by = $2 AND delivery_status = 'sending' AND send_started_at IS NULL",
        id,
        claimer,
        parts,
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

/// The customer has the next part of `parts`. The last one makes the reply `sent`; otherwise the next part is due
/// at once.
pub async fn mark_part_sent(
    pool: &PgPool,
    id: i64,
    claimer: &str,
    provider_message_id: &str,
    parts: i32,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET
             delivery_status = CASE WHEN p.last THEN 'sent' ELSE 'sending' END,
             delivered_at = CASE WHEN p.last THEN now() END,
             next_attempt_at = CASE WHEN p.last THEN NULL ELSE now() END,
             provider_message_id = COALESCE(m.provider_message_id, NULLIF($3, '')),
             provider_part_ids = m.provider_part_ids || $3::text,
             delivery_attempts = CASE WHEN p.last THEN m.delivery_attempts ELSE 0 END,
             send_started_at = NULL, delivery_checks = 0, delivery_error = NULL, delivery_parts = $4,
             claimed_by = NULL, claimed_at = NULL, delivery_version = m.delivery_version + 1
         FROM (SELECT cardinality(provider_part_ids) + 1 >= $4 AS last FROM messages WHERE id = $1) p
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        "",
        id,
        claimer,
        provider_message_id,
        parts,
    )
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// Nothing was decided: gives the claim back without counting an attempt or telling the clients.
/// `checking` keeps `send_started_at`, so the next claim checks again instead of sending.
pub async fn postpone(
    pool: &PgPool,
    id: i64,
    claimer: &str,
    checking: bool,
    delay: Duration,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "UPDATE messages SET claimed_by = NULL, claimed_at = NULL, next_attempt_at = now() + make_interval(secs => $4),
             send_started_at = CASE WHEN $3 THEN send_started_at END,
             delivery_attempts = CASE WHEN $3 THEN delivery_attempts ELSE GREATEST(delivery_attempts - 1, 0) END
         WHERE id = $1 AND claimed_by = $2 AND delivery_status = 'sending'",
        id,
        claimer,
        checking,
        delay.as_secs_f64(),
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

/// The outcome of the started request is unknown: the reply stays `sending` and is checked after `delay`.
/// `checks` = lookups so far that did not find it.
pub async fn schedule_check(
    pool: &PgPool,
    id: i64,
    claimer: &str,
    checks: i32,
    error: &str,
    delay: Duration,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_error = $4, delivery_checks = $3, claimed_by = NULL, claimed_at = NULL,
             next_attempt_at = now() + make_interval(secs => $5), delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        "",
        id,
        claimer,
        checks,
        error,
        delay.as_secs_f64(),
    )
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// Unblocks the next reply of the conversation. An agent decides: [`retry_failed`] or [`confirm_sent`].
pub async fn mark_unknown(pool: &PgPool, id: i64, claimer: &str, error: &str) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_status = 'unknown', delivery_error = $3, send_started_at = NULL,
             delivery_checks = 0, claimed_by = NULL, claimed_at = NULL, next_attempt_at = NULL,
             delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        "",
        id,
        claimer,
        error,
    )
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// Which of these platform ids already belong to a reply of the conversation.
pub async fn known_parts(pool: &PgPool, conversation_id: i64, ids: &[String]) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT DISTINCT p.id AS "id!" FROM messages m, unnest(m.provider_part_ids) AS p(id)
           WHERE m.conversation_id = $1 AND p.id = ANY($2)"#,
        conversation_id,
        ids,
    )
    .fetch_all(pool)
    .await
}

/// Surely not delivered. The reply stays `sending`, keeping its place at the head of its conversation.
pub async fn mark_retry(
    pool: &PgPool,
    id: i64,
    claimer: &str,
    error: &str,
    delay: Duration,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_error = $3, claimed_by = NULL, claimed_at = NULL, send_started_at = NULL,
             next_attempt_at = now() + make_interval(secs => $4), delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        "",
        id,
        claimer,
        error,
        delay.as_secs_f64(),
    )
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// Permanent failure: unblocks the next reply of the conversation. Retry by hand with [`retry_failed`].
pub async fn mark_failed(pool: &PgPool, id: i64, claimer: &str, error: &str) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_status = 'failed', delivery_error = $3,
             claimed_by = NULL, claimed_at = NULL, next_attempt_at = NULL, send_started_at = NULL,
             delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.claimed_by = $2 AND m.delivery_status = 'sending'
         RETURNING ",
        "",
        id,
        claimer,
        error,
    )
    .fetch_optional(&mut *tx)
    .await?;
    publish_update(tx, row).await
}

/// The delivery change and its `message.updated` event commit together.
async fn publish_update(mut tx: Transaction<'_, Postgres>, row: Option<MessageRow>) -> Result<bool, sqlx::Error> {
    let Some(row) = row else {
        tx.rollback().await?;
        return Ok(false);
    };
    insert_update(&mut tx, row).await?;
    tx.commit().await?;
    Ok(true)
}

/// Who has the conversation now (Chia hội thoại): a realtime event about it goes only to them and to those who see
/// the whole channel.
pub(crate) async fn owners(
    tx: &mut Transaction<'_, Postgres>,
    conversation_id: i64,
) -> Result<(Option<i64>, Option<i64>), sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT assignee_id AS "assignee_id?", team_id AS "team_id?" FROM conversations WHERE id = $1"#,
        conversation_id
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map_or((None, None), |r| (r.assignee_id, r.team_id)))
}

/// `message.updated`, after a change that raised `delivery_version`.
pub(crate) async fn insert_update(tx: &mut Transaction<'_, Postgres>, row: MessageRow) -> Result<(), sqlx::Error> {
    let conversation_id = row.conversation_id;
    let (assignee_id, team_id) = owners(tx, conversation_id).await?;
    let message: MessageDto = row.into();
    let (id, version) = (
        message.id.unwrap_or_default(),
        message.delivery.as_ref().map(|d| d.version).unwrap_or(0),
    );
    let event = RealtimeEvent::MessageUpdated {
        event_id: format!("message.delivery:{id}:{version}"),
        channel_id: message.channel_id.clone(),
        message,
        assignee_id,
        team_id,
    };
    insert_event(tx, "message.updated", conversation_id, id, &event).await
}

pub enum ReplyChange {
    Changed(MessageDto),
    /// Not in a state the action applies to: unchanged, so a double click is harmless.
    Unchanged(MessageDto),
    NotFound,
}

/// `failed` or `unknown` back to `sending`, attempts from zero. Parts already sent are not sent again.
pub async fn retry_failed(pool: &PgPool, channels: &[String], id: i64) -> Result<ReplyChange, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_status = 'sending', delivery_attempts = 0, next_attempt_at = now(), delivery_dismissed = FALSE,
             delivery_error = NULL, claimed_by = NULL, claimed_at = NULL, delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.delivery_status IN ('failed', 'unknown') AND m.channel_id = ANY($2)
         RETURNING ",
        "",
        id,
        channels,
    )
    .fetch_optional(&mut *tx)
    .await?;
    finish_change(tx, row, channels, id).await
}

/// An agent saw on the platform that an `unknown` part did arrive. Parts after it are still to be sent. The number of
/// parts is the one the worker stored when it started the part; `reply_part_count` (Zalo's rule) for older replies.
pub async fn confirm_sent(pool: &PgPool, channels: &[String], id: i64) -> Result<ReplyChange, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET
             delivery_status = CASE WHEN p.last THEN 'sent' ELSE 'sending' END,
             delivered_at = CASE WHEN p.last THEN now() END,
             next_attempt_at = CASE WHEN p.last THEN NULL ELSE now() END,
             provider_part_ids = m.provider_part_ids || ''::text,
             delivery_attempts = CASE WHEN p.last THEN m.delivery_attempts ELSE 0 END,
             delivery_error = NULL, delivery_dismissed = FALSE, delivery_version = m.delivery_version + 1
         FROM (SELECT cardinality(provider_part_ids) + 1
                          >= COALESCE(delivery_parts, reply_part_count(content, attachments)) AS last
               FROM messages WHERE id = $1) p
         WHERE m.id = $1 AND m.delivery_status = 'unknown' AND m.channel_id = ANY($2)
         RETURNING ",
        "",
        id,
        channels,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if row.is_some() {
        // A shop event held because it looked like this reply is its echo: not a second copy.
        crate::shop_review::take_as_echo(&mut tx, id).await?;
    }
    finish_change(tx, row, channels, id).await
}

/// An agent has dealt with a `failed` or `unknown` reply in another way: it stops asking for attention.
pub async fn dismiss(pool: &PgPool, channels: &[String], id: i64) -> Result<ReplyChange, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = query_messages!(
        "UPDATE messages m SET delivery_dismissed = TRUE, delivery_version = m.delivery_version + 1
         WHERE m.id = $1 AND m.delivery_status IN ('failed', 'unknown') AND NOT m.delivery_dismissed AND m.channel_id = ANY($2)
         RETURNING ",
        "",
        id,
        channels,
    )
    .fetch_optional(&mut *tx)
    .await?;
    finish_change(tx, row, channels, id).await
}

/// Publishes the change, or reads the reply when nothing changed.
async fn finish_change(
    mut tx: Transaction<'_, Postgres>,
    row: Option<MessageRow>,
    channels: &[String],
    id: i64,
) -> Result<ReplyChange, sqlx::Error> {
    if let Some(row) = row {
        let dto: MessageDto = row.clone().into();
        publish_update(tx, Some(row)).await?;
        return Ok(ReplyChange::Changed(dto));
    }
    let current = query_messages!(
        "SELECT ",
        " FROM messages m WHERE m.id = $1 AND m.direction = 'outbound' AND m.channel_id = ANY($2)",
        id,
        channels,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(match current {
        Some(row) => ReplyChange::Unchanged(row.into()),
        None => ReplyChange::NotFound,
    })
}

async fn fetch_message(tx: &mut Transaction<'_, Postgres>, id: i64) -> Result<MessageDto, sqlx::Error> {
    let row = query_messages!("SELECT ", " FROM messages m WHERE m.id = $1", id)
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
        RealtimeEvent::MessagePersisted { event_id, .. } | RealtimeEvent::MessageUpdated { event_id, .. } => (
            event_id.clone(),
            serde_json::to_value(event).map_err(|e| sqlx::Error::Encode(Box::new(e)))?,
        ),
        _ => return Err(sqlx::Error::Protocol("unexpected outbound event type".into())),
    };
    sqlx::query!(
        "INSERT INTO outbox_events (event_key, event_type, aggregate_id, message_id, payload)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (event_key) DO NOTHING",
        event_key,
        event_type,
        conversation_id,
        message_id,
        payload,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
