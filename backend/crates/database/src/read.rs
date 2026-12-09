//! Read side for the REST API (history, resync after F5/reconnect) and the mock "mark as read".
//! Every query is filtered by the caller's channel scope.

use chrono::{DateTime, Utc};
use contracts::{ConversationDto, MessageDto};
use sqlx::PgPool;

use crate::{
    ingest::DEFAULT_READER,
    rows::{ConversationRow, MessageRow},
};

/// Shared SELECT for conversations, as a macro so `concat!` keeps every query a `&'static str`
/// (sqlx 0.9 rejects runtime-built SQL strings).
macro_rules! conversation_select {
    () => {
        "
    SELECT c.id, c.channel_id, c.external_conversation_id, cu.external_customer_id,
           c.last_message_at, c.last_message_external_id, m.content AS last_message_preview,
           c.unread_count, c.updated_at
    FROM conversations c
    JOIN customers cu ON cu.id = c.customer_id
    LEFT JOIN messages m ON m.id = c.last_message_id"
    };
}

pub async fn list_conversations(
    pool: &PgPool,
    channels: &[String],
    limit: i64,
) -> Result<Vec<ConversationDto>, sqlx::Error> {
    let rows: Vec<ConversationRow> = sqlx::query_as(concat!(
        conversation_select!(),
        " WHERE c.channel_id = ANY($1)
          ORDER BY c.last_message_at DESC NULLS LAST, c.id DESC
          LIMIT $2"
    ))
    .bind(channels)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Keyset cursor: position of the last item of the previous page, `(sent_at, id)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MessageCursor {
    pub sent_at: DateTime<Utc>,
    pub id: i64,
}

impl MessageCursor {
    /// Format: `<rfc3339>|<id>`.
    pub fn encode(&self) -> String {
        format!("{}|{}", self.sent_at.to_rfc3339(), self.id)
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (ts, id) = raw.split_once('|')?;
        Some(Self {
            sent_at: DateTime::parse_from_rfc3339(ts).ok()?.with_timezone(&Utc),
            id: id.parse().ok()?,
        })
    }
}

pub struct MessagePage {
    /// Newest first.
    pub items: Vec<MessageDto>,
    /// Pass back as `before` to get older messages. None = no more.
    pub next_cursor: Option<String>,
}

/// One page of history, newest first. `None` if the conversation is outside the caller's scope.
pub async fn list_messages(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    before: Option<MessageCursor>,
    limit: i64,
) -> Result<Option<MessagePage>, sqlx::Error> {
    let in_scope: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM conversations WHERE id = $1 AND channel_id = ANY($2))",
    )
    .bind(conversation_id)
    .bind(channels)
    .fetch_one(pool)
    .await?;
    if !in_scope {
        return Ok(None);
    }

    let rows: Vec<MessageRow> = sqlx::query_as(
        "SELECT m.id, m.channel_id, m.conversation_id, c.external_conversation_id, m.external_message_id,
                m.sender_id, m.direction, m.content, m.sent_at, m.received_at, m.persisted_at, m.trace_id
         FROM messages m
         JOIN conversations c ON c.id = m.conversation_id
         WHERE m.conversation_id = $1
           AND ($2::timestamptz IS NULL OR (m.sent_at, m.id) < ($2, $3))
         ORDER BY m.sent_at DESC, m.id DESC
         LIMIT $4",
    )
    .bind(conversation_id)
    .bind(before.map(|c| c.sent_at))
    .bind(before.map(|c| c.id).unwrap_or(0))
    .bind(limit)
    .fetch_all(pool)
    .await?;

    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|r| MessageCursor { sent_at: r.sent_at, id: r.id }.encode())
    } else {
        None
    };
    Ok(Some(MessagePage { items: rows.into_iter().map(Into::into).collect(), next_cursor }))
}

// ---- Mode C read merge helpers (PG side) ----

/// `(channel_id, external_conversation_id)` of a conversation in scope.
pub async fn conversation_key(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, external_conversation_id FROM conversations WHERE id = $1 AND channel_id = ANY($2)",
    )
    .bind(conversation_id)
    .bind(channels)
    .fetch_optional(pool)
    .await
}

/// Which of these `(channel_id, external_message_id)` are already stored (= no longer pending).
pub async fn existing_messages(
    pool: &PgPool,
    keys: &[(String, String)],
) -> Result<std::collections::HashSet<(String, String)>, sqlx::Error> {
    if keys.is_empty() {
        return Ok(Default::default());
    }
    let (ch, ext): (Vec<String>, Vec<String>) = keys.iter().cloned().unzip();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT m.channel_id, m.external_message_id FROM messages m
         JOIN UNNEST($1::text[], $2::text[]) AS k(ch, ext) ON m.channel_id = k.ch AND m.external_message_id = k.ext",
    )
    .bind(ch)
    .bind(ext)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Conversations stored for these `(channel_id, external_conversation_id)` keys, in scope.
pub async fn conversations_by_keys(
    pool: &PgPool,
    channels: &[String],
    keys: &[(String, String)],
) -> Result<Vec<ConversationDto>, sqlx::Error> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let (ch, ext): (Vec<String>, Vec<String>) = keys.iter().cloned().unzip();
    let rows: Vec<ConversationRow> = sqlx::query_as(concat!(
        conversation_select!(),
        " JOIN UNNEST($2::text[], $3::text[]) AS k(ch, ext)
            ON c.channel_id = k.ch AND c.external_conversation_id = k.ext
          WHERE c.channel_id = ANY($1)"
    ))
    .bind(channels)
    .bind(ch)
    .bind(ext)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Mock read acknowledgement: move the durable read watermark to the current last message
/// (only forward) and reset unread. `None` if out of scope.
pub async fn mark_read(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
) -> Result<Option<ConversationDto>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let last: Option<(Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as(
        "SELECT last_message_at, last_message_external_id FROM conversations
         WHERE id = $1 AND channel_id = ANY($2) FOR UPDATE",
    )
    .bind(conversation_id)
    .bind(channels)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((last_at, last_ext)) = last else {
        return Ok(None);
    };

    if let (Some(at), Some(ext)) = (last_at, last_ext) {
        sqlx::query(
            "INSERT INTO read_receipts (conversation_id, reader_scope, last_read_at, last_read_external_id)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (conversation_id, reader_scope) DO UPDATE
             SET last_read_at = EXCLUDED.last_read_at,
                 last_read_external_id = EXCLUDED.last_read_external_id,
                 updated_at = now()
             WHERE (read_receipts.last_read_at, read_receipts.last_read_external_id)
                 < (EXCLUDED.last_read_at, EXCLUDED.last_read_external_id)",
        )
        .bind(conversation_id)
        .bind(DEFAULT_READER)
        .bind(at)
        .bind(&ext)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE conversations SET unread_count = 0, updated_at = now() WHERE id = $1")
        .bind(conversation_id)
        .execute(&mut *tx)
        .await?;

    let row: ConversationRow = sqlx::query_as(concat!(conversation_select!(), " WHERE c.id = $1"))
        .bind(conversation_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(row.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_roundtrip() {
        let c = MessageCursor { sent_at: "2026-12-08T06:00:00Z".parse().unwrap(), id: 42 };
        assert_eq!(MessageCursor::decode(&c.encode()), Some(c));
        assert_eq!(MessageCursor::decode("garbage"), None);
    }
}
