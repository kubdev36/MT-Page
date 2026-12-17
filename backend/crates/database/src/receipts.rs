//! "Received" and "seen" from the platform (ADR-020). Kept under the platform's message id, whether or not we know that
//! id yet: a receipt can arrive before the worker has recorded what the platform called the message.

use chrono::{DateTime, Utc};
use contracts::ReceiptKind;
use sqlx::PgPool;

use crate::outbound::insert_update;

/// Returns how many replies changed. The first time counts: a repeated receipt changes nothing.
pub async fn record(
    pool: &PgPool,
    channel_id: &str,
    external_conversation_id: &str,
    kind: ReceiptKind,
    message_ids: &[String],
    at: DateTime<Utc>,
) -> Result<usize, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let received = (kind == ReceiptKind::Received).then_some(at);
    let seen = (kind == ReceiptKind::Seen).then_some(at);
    // Sorted, so that two webhooks with the same ids cannot deadlock.
    let news = sqlx::query_scalar!(
        "INSERT INTO message_receipts AS r (channel_id, provider_message_id, received_at, seen_at)
         SELECT $1, id, $3::timestamptz, $4::timestamptz FROM (SELECT DISTINCT unnest($2::text[]) AS id ORDER BY 1) ids
         ON CONFLICT (channel_id, provider_message_id) DO UPDATE
             SET received_at = COALESCE(r.received_at, EXCLUDED.received_at), seen_at = COALESCE(r.seen_at, EXCLUDED.seen_at)
             WHERE (r.received_at IS NULL AND EXCLUDED.received_at IS NOT NULL)
                OR (r.seen_at IS NULL AND EXCLUDED.seen_at IS NOT NULL)
         RETURNING provider_message_id",
        channel_id,
        message_ids,
        received,
        seen,
    )
    .fetch_all(&mut *tx)
    .await?;
    if news.is_empty() {
        tx.commit().await?;
        return Ok(0);
    }
    let rows = query_messages!(
        "UPDATE messages m SET delivery_version = m.delivery_version + 1
         WHERE m.id IN (SELECT x.id FROM messages x JOIN conversations c ON c.id = x.conversation_id
                        WHERE c.channel_id = $1 AND c.external_conversation_id = $2 AND x.direction = 'outbound'
                          AND (x.provider_message_id = ANY($3) OR x.provider_part_ids && $3)
                        ORDER BY x.id FOR UPDATE OF x)
         RETURNING ",
        "",
        channel_id,
        external_conversation_id,
        &news,
    )
    .fetch_all(&mut *tx)
    .await?;
    let changed = rows.len();
    for row in rows {
        insert_update(&mut tx, row).await?;
    }
    tx.commit().await?;
    Ok(changed)
}
