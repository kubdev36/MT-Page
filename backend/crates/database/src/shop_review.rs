//! Durable evidence for ambiguous echoes. Resolved records retain the original event for audit.
//!
//! When a shop event may be the echo of one of our replies left "Chưa rõ đã gửi" (one rule, both ways: from the event,
//! [`suspected_reply`]; from the reply an agent confirms, [`take_as_echo`]):
//! - same conversation, the reply not dismissed ("Bỏ qua");
//! - the same words, or both with files (the platforms do not give our files back as we sent them);
//! - sent near the time the reply's part was sent: from 5 minutes before (clocks) to 15 minutes after (the sender
//!   looks for an answer for up to 10). Later, the same words are a new message: "Dạ" a week on is not that reply.
use contracts::MessageEnvelope;
use sqlx::{PgConnection, PgExecutor, PgPool};

use crate::outbound::{ShopMessage, persist_shop_message_checked};

/// Our reply left "Chưa rõ đã gửi" that the shop event `env` may be the echo of, the oldest first (echoes come in
/// order), locked: an agent's "Đã gửi" on it waits for the caller's transaction and then sees what it held.
pub(crate) async fn suspected_reply(
    tx: &mut PgConnection,
    conversation_id: i64,
    env: &MessageEnvelope,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id = $1 AND direction = 'outbound'
           AND delivery_status = 'unknown' AND NOT delivery_dismissed AND unsure_sent_at IS NOT NULL
           AND $4 BETWEEN unsure_sent_at - interval '5 minutes' AND unsure_sent_at + interval '15 minutes'
           AND ((content <> '' AND content = $2)
                OR ($3 AND jsonb_array_length(COALESCE(attachments, '[]'::jsonb)) > 0))
         ORDER BY id LIMIT 1
         FOR UPDATE",
    )
    .bind(conversation_id)
    .bind(&env.content)
    .bind(!env.attachments.is_empty())
    .bind(env.sent_at)
    .fetch_optional(tx)
    .await
}

/// Keeps the event for later. `suspected`: the reply of ours ("Chưa rõ đã gửi") it looks like, if any. An event held
/// already without one (first while the reply was still being sent) gets it now; one that has one keeps it.
pub async fn defer<'e>(
    exec: impl PgExecutor<'e>,
    event: &MessageEnvelope,
    reason: &str,
    suspected: Option<i64>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO shop_message_review(channel_id, external_message_id, envelope, reason, suspected_reply_id)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (channel_id, external_message_id) DO UPDATE SET
             suspected_reply_id = COALESCE(shop_message_review.suspected_reply_id, EXCLUDED.suspected_reply_id),
             reason = CASE WHEN shop_message_review.suspected_reply_id IS NULL AND EXCLUDED.suspected_reply_id IS NOT NULL
                           THEN EXCLUDED.reason ELSE shop_message_review.reason END
         WHERE shop_message_review.resolved_at IS NULL",
    )
    .bind(&event.channel_id)
    .bind(&event.external_message_id)
    .bind(sqlx::types::Json(event))
    .bind(reason)
    .bind(suspected)
    .execute(exec)
    .await?;
    Ok(())
}

/// A short lease lets several workers share the work and retry it after a crash.
pub async fn reconcile(pool: &PgPool) -> Result<usize, sqlx::Error> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "UPDATE shop_message_review SET next_check_at = now() + interval '30 seconds'
         WHERE id IN (SELECT id FROM shop_message_review WHERE resolved_at IS NULL AND next_check_at <= now()
                      ORDER BY next_check_at, id LIMIT 50 FOR UPDATE SKIP LOCKED) RETURNING id",
    )
    .fetch_all(pool)
    .await?;
    let mut resolved = 0;
    for id in ids {
        if resolve(pool, id, false).await? {
            resolved += 1;
        }
    }
    Ok(resolved)
}

/// Operator decisions use the same deduplication and outbox transaction as normal ingestion.
///
/// While the reply it looks like is dismissed ("Bỏ qua") without anyone saying whether it arrived, the event is
/// left for an operator (`mtm-api review store`): it may be that reply, or a separate message. Looked at again
/// every hour, so that it is not read again every 30 s.
pub async fn resolve(pool: &PgPool, id: i64, separate: bool) -> Result<bool, sqlx::Error> {
    let row: Option<(sqlx::types::Json<MessageEnvelope>, Option<i64>)> = sqlx::query_as(
        "SELECT envelope, suspected_reply_id FROM shop_message_review WHERE id = $1 AND resolved_at IS NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some((event, suspected)) = row else {
        return Ok(false);
    };
    if !separate && let Some(reply) = suspected {
        let dismissed: Option<bool> =
            sqlx::query_scalar("SELECT delivery_status = 'unknown' AND delivery_dismissed FROM messages WHERE id = $1")
                .bind(reply)
                .fetch_optional(pool)
                .await?;
        // Already known as ours (the echo of a later reply with the same words): settled below, not held.
        let ours: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE channel_id = $1 AND direction = 'outbound'
                            AND external_message_id <> $2
                            AND (provider_message_id = $2 OR $2 = ANY(provider_part_ids)))",
        )
        .bind(&event.0.channel_id)
        .bind(&event.0.external_message_id)
        .fetch_one(pool)
        .await?;
        if dismissed == Some(true) && !ours {
            sqlx::query(
                "UPDATE shop_message_review SET next_check_at = now() + interval '1 hour'
                 WHERE id = $1 AND resolved_at IS NULL",
            )
            .bind(id)
            .execute(pool)
            .await?;
            return Ok(false);
        }
    }
    let outcome = persist_shop_message_checked(pool, &event.0, separate).await?;
    let resolution = match outcome {
        ShopMessage::Ours => "confirmed_echo",
        ShopMessage::Stored(_) | ShopMessage::Known if separate => "operator_separate_message",
        ShopMessage::Stored(_) | ShopMessage::Known => "separate_message",
        ShopMessage::Wait | ShopMessage::Deferred => return Ok(false),
    };
    sqlx::query(
        "UPDATE shop_message_review SET resolved_at = now(), resolution = $2 WHERE id = $1 AND resolved_at IS NULL",
    )
    .bind(id)
    .bind(resolution)
    .execute(pool)
    .await?;
    Ok(true)
}

/// An agent confirmed reply `reply_id` as sent (`confirm_sent`): the event held as looking like it is its echo, by the
/// rule of the module, also one held before the reply was "Chưa rõ" and so pointing at no reply yet. The event's
/// platform id becomes the id of the part just confirmed, so the event, and Zalo sending it again, are known as ours;
/// the event is resolved and never stored as a second copy. In the transaction of the confirm.
pub(crate) async fn take_as_echo(tx: &mut PgConnection, reply_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH rep AS (
             SELECT m.id, m.channel_id, c.external_conversation_id, m.content, m.attachments, m.unsure_sent_at
             FROM messages m JOIN conversations c ON c.id = m.conversation_id WHERE m.id = $1),
         r AS (
             UPDATE shop_message_review SET resolved_at = now(), resolution = 'confirmed_echo_by_agent'
             WHERE id = (
                 SELECT v.id FROM shop_message_review v, rep
                 WHERE v.resolved_at IS NULL AND v.channel_id = rep.channel_id
                   AND (v.suspected_reply_id = rep.id
                        OR (v.suspected_reply_id IS NULL
                            AND v.envelope->>'external_conversation_id' = rep.external_conversation_id
                            AND rep.unsure_sent_at IS NOT NULL
                            AND (v.envelope->>'sent_at')::timestamptz
                                BETWEEN rep.unsure_sent_at - interval '5 minutes'
                                    AND rep.unsure_sent_at + interval '15 minutes'
                            AND ((rep.content <> '' AND v.envelope->>'content' = rep.content)
                                 OR (jsonb_array_length(COALESCE(v.envelope->'attachments', '[]'::jsonb)) > 0
                                     AND jsonb_array_length(COALESCE(rep.attachments, '[]'::jsonb)) > 0))))
                 ORDER BY v.suspected_reply_id IS NULL, v.id LIMIT 1
                 FOR UPDATE OF v)
             RETURNING external_message_id)
         UPDATE messages SET provider_part_ids[cardinality(provider_part_ids)] = r.external_message_id
         FROM r WHERE messages.id = $1 AND cardinality(messages.provider_part_ids) > 0
           AND messages.provider_part_ids[cardinality(messages.provider_part_ids)] = ''",
    )
    .bind(reply_id)
    .execute(tx)
    .await?;
    Ok(())
}
