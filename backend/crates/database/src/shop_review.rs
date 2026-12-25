//! Durable evidence for ambiguous echoes. Resolved records retain the original event for audit.
use contracts::MessageEnvelope;
use sqlx::PgPool;

use crate::outbound::{ShopMessage, persist_shop_message_checked};

/// Keeps the event for later. `suspected`: the reply of ours ("Chưa rõ đã gửi") it looks like, if any. An event held
/// already (first while the reply was still being sent) gets it now, so that confirming the reply takes it as its echo.
pub async fn defer(
    pool: &PgPool,
    event: &MessageEnvelope,
    reason: &str,
    suspected: Option<i64>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO shop_message_review(channel_id, external_message_id, envelope, reason, suspected_reply_id)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (channel_id, external_message_id) DO UPDATE SET
             suspected_reply_id = COALESCE(EXCLUDED.suspected_reply_id, shop_message_review.suspected_reply_id),
             reason = CASE WHEN EXCLUDED.suspected_reply_id IS NULL THEN shop_message_review.reason
                           ELSE EXCLUDED.reason END
         WHERE shop_message_review.resolved_at IS NULL",
    )
    .bind(&event.channel_id)
    .bind(&event.external_message_id)
    .bind(sqlx::types::Json(event))
    .bind(reason)
    .bind(suspected)
    .execute(pool)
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
        if dismissed == Some(true) {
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

/// An agent confirmed reply `reply_id` as sent (`confirm_sent`): the event held as looking like it is its echo.
/// The event's platform id becomes the id of the part just confirmed, so the event, and Zalo sending it again,
/// are known as ours; the event is resolved and never stored as a second copy. In the transaction of the confirm.
pub(crate) async fn take_as_echo(tx: &mut sqlx::PgConnection, reply_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH r AS (
             UPDATE shop_message_review SET resolved_at = now(), resolution = 'confirmed_echo_by_agent'
             WHERE id = (SELECT id FROM shop_message_review WHERE suspected_reply_id = $1 AND resolved_at IS NULL
                         ORDER BY id LIMIT 1 FOR UPDATE)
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
