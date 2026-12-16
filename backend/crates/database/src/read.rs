//! Every query is filtered by the caller's channel scope.

use chrono::{DateTime, Utc};
use contracts::{ConversationDto, MessageDto};
use sqlx::PgPool;

use crate::{
    ingest::DEFAULT_READER,
    rows::{ConversationRow, MessageRow},
};

/// `query_as!` into [`ConversationRow`]: the conversation SELECT + `$tail`.
/// sqlx infers nullability from the query plan, which changes with the data, so every column is forced:
/// `!` never NULL, `?` may be NULL.
macro_rules! select_conversations {
    ($tail:literal $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            ConversationRow,
            r#"SELECT c.id AS "id!", c.channel_id AS "channel_id!",
                    c.external_conversation_id AS "external_conversation_id!",
                    cu.external_customer_id AS "external_customer_id!",
                    c.last_message_at AS "last_message_at?", c.last_message_external_id AS "last_message_external_id?",
                    CASE WHEN m.content = '' AND m.attachments <> '[]' THEN '[Hình ảnh]' ELSE m.content END
                        AS "last_message_preview?",
                    c.unread_count AS "unread_count!", c.updated_at AS "updated_at!"
             FROM conversations c
             JOIN customers cu ON cu.id = c.customer_id
             LEFT JOIN messages m ON m.id = c.last_message_id"#
                + $tail
            $(, $arg)*
        )
    };
}

/// Keyset cursor `(last_message_at, id)` of the last conversation of the previous page.
/// `at = None` (no message yet) sorts last, as `-infinity`, matching `idx_conversations_recent`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationCursor {
    pub at: Option<DateTime<Utc>>,
    pub id: i64,
}

impl ConversationCursor {
    /// Format: `<rfc3339 | -infinity>|<id>`.
    pub fn encode(&self) -> String {
        let at = self.at.map_or_else(|| "-infinity".to_string(), |t| t.to_rfc3339());
        format!("{at}|{}", self.id)
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (ts, id) = raw.rsplit_once('|')?;
        let at = match ts {
            "-infinity" => None,
            _ => Some(DateTime::parse_from_rfc3339(ts).ok()?.with_timezone(&Utc)),
        };
        Some(Self { at, id: id.parse().ok()? })
    }

    /// Bound as text and cast in SQL, because chrono cannot hold `-infinity`.
    fn sql_at(&self) -> String {
        self.at.map_or_else(|| "-infinity".to_string(), |t| t.to_rfc3339())
    }
}

pub struct ConversationPage {
    pub items: Vec<ConversationDto>,
    pub next_cursor: Option<String>,
}

/// Most recent first. A conversation that gets a new message while the client pages moves above the
/// cursor, so it is never served twice by the DB; the client gets it from the realtime event.
pub async fn list_conversations(
    pool: &PgPool,
    channels: &[String],
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    // The ORDER BY expression must stay identical to idx_conversations_recent.
    let rows = select_conversations!(
        " WHERE c.channel_id = ANY($1)
            AND ($2::text IS NULL
                 OR (COALESCE(c.last_message_at, '-infinity'::timestamptz), c.id) < ($2::timestamptz, $3))
          ORDER BY COALESCE(c.last_message_at, '-infinity'::timestamptz) DESC, c.id DESC
          LIMIT $4",
        channels,
        before.map(ConversationCursor::sql_at),
        before.map_or(0, |c| c.id),
        limit,
    )
    .fetch_all(pool)
    .await?;

    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|r| ConversationCursor { at: r.last_message_at, id: r.id }.encode())
    } else {
        None
    };
    Ok(ConversationPage { items: rows.into_iter().map(Into::into).collect(), next_cursor })
}

/// Keyset cursor `(sent_at, id)` of the last item of the previous page.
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
    pub items: Vec<MessageDto>,
    pub next_cursor: Option<String>,
}

/// Newest first. `None` if the conversation is out of scope.
pub async fn list_messages(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    before: Option<MessageCursor>,
    limit: i64,
) -> Result<Option<MessagePage>, sqlx::Error> {
    let in_scope = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM conversations WHERE id = $1 AND channel_id = ANY($2)) AS "in_scope!""#,
        conversation_id,
        channels,
    )
    .fetch_one(pool)
    .await?;
    if !in_scope {
        return Ok(None);
    }

    let rows: Vec<MessageRow> = query_messages!(
        "SELECT ",
        " FROM messages m
         WHERE m.conversation_id = $1
           AND ($2::timestamptz IS NULL OR (m.sent_at, m.id) < ($2, $3))
         ORDER BY m.sent_at DESC, m.id DESC
         LIMIT $4",
        conversation_id,
        before.map(|c| c.sent_at),
        before.map(|c| c.id).unwrap_or(0),
        limit,
    )
    .fetch_all(pool)
    .await?;

    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|r| MessageCursor { sent_at: r.sent_at, id: r.id }.encode())
    } else {
        None
    };
    Ok(Some(MessagePage { items: rows.into_iter().map(Into::into).collect(), next_cursor }))
}

/// Conversations with unread messages in scope (uses `idx_conversations_unread`).
pub async fn count_unread_conversations(pool: &PgPool, channels: &[String]) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM conversations WHERE channel_id = ANY($1) AND unread_count > 0"#,
        channels,
    )
    .fetch_one(pool)
    .await
}

// ---- Read merge helpers (write-behind) ----

/// How many of these conversations (channel, external id) are stored with unread messages.
pub async fn count_unread_among(
    pool: &PgPool,
    channels: &[String],
    keys: &[(String, String)],
) -> Result<i64, sqlx::Error> {
    if keys.is_empty() {
        return Ok(0);
    }
    let (ch, ext): (Vec<String>, Vec<String>) = keys.iter().cloned().unzip();
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM conversations c
         JOIN UNNEST($2::text[], $3::text[]) AS k(ch, ext)
           ON c.channel_id = k.ch AND c.external_conversation_id = k.ext
         WHERE c.channel_id = ANY($1) AND c.unread_count > 0"#,
        channels,
        &ch,
        &ext,
    )
    .fetch_one(pool)
    .await
}

pub async fn conversation_key(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
) -> Result<Option<(String, String)>, sqlx::Error> {
    let row = sqlx::query!(
        "SELECT channel_id, external_conversation_id FROM conversations WHERE id = $1 AND channel_id = ANY($2)",
        conversation_id,
        channels,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| (r.channel_id, r.external_conversation_id)))
}

/// Keys already stored, i.e. no longer pending.
pub async fn existing_messages(
    pool: &PgPool,
    keys: &[(String, String)],
) -> Result<std::collections::HashSet<(String, String)>, sqlx::Error> {
    if keys.is_empty() {
        return Ok(Default::default());
    }
    let (ch, ext): (Vec<String>, Vec<String>) = keys.iter().cloned().unzip();
    let rows = sqlx::query!(
        "SELECT m.channel_id, m.external_message_id FROM messages m
         JOIN UNNEST($1::text[], $2::text[]) AS k(ch, ext) ON m.channel_id = k.ch AND m.external_message_id = k.ext",
        &ch,
        &ext,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| (r.channel_id, r.external_message_id)).collect())
}

pub async fn conversations_by_keys(
    pool: &PgPool,
    channels: &[String],
    keys: &[(String, String)],
) -> Result<Vec<ConversationDto>, sqlx::Error> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let (ch, ext): (Vec<String>, Vec<String>) = keys.iter().cloned().unzip();
    let rows = select_conversations!(
        " JOIN UNNEST($2::text[], $3::text[]) AS k(ch, ext)
            ON c.channel_id = k.ch AND c.external_conversation_id = k.ext
          WHERE c.channel_id = ANY($1)",
        channels,
        &ch,
        &ext,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Move the read watermark to the last message (only forward) and reset unread. `None` if out of scope.
/// One statement, no explicit transaction: the row lock lasts one round trip. A conversation already read
/// up to its last message fails the WHERE, so it is neither written nor locked (no wait on the worker).
pub async fn mark_read(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
) -> Result<Option<ConversationDto>, sqlx::Error> {
    sqlx::query!(
        "WITH c AS (
             UPDATE conversations SET unread_count = 0, updated_at = now()
             WHERE id = $1 AND channel_id = ANY($2)
               AND (unread_count > 0
                    OR (last_message_at IS NOT NULL AND NOT EXISTS (
                        SELECT 1 FROM read_receipts r
                        WHERE r.conversation_id = $1 AND r.reader_scope = $3
                          AND (r.last_read_at, r.last_read_external_id)
                              >= (conversations.last_message_at, conversations.last_message_external_id))))
             RETURNING id, last_message_at, last_message_external_id
         )
         INSERT INTO read_receipts (conversation_id, reader_scope, last_read_at, last_read_external_id)
         SELECT id, $3, last_message_at, last_message_external_id FROM c
         WHERE last_message_at IS NOT NULL AND last_message_external_id IS NOT NULL
         ON CONFLICT (conversation_id, reader_scope) DO UPDATE
         SET last_read_at = EXCLUDED.last_read_at,
             last_read_external_id = EXCLUDED.last_read_external_id,
             updated_at = now()
         WHERE (read_receipts.last_read_at, read_receipts.last_read_external_id)
             < (EXCLUDED.last_read_at, EXCLUDED.last_read_external_id)",
        conversation_id,
        channels,
        DEFAULT_READER,
    )
    .execute(pool)
    .await?;

    let row = select_conversations!(" WHERE c.id = $1 AND c.channel_id = ANY($2)", conversation_id, channels)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(Into::into))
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

    #[test]
    fn conversation_cursor_roundtrip() {
        let c = ConversationCursor { at: Some("2026-12-08T06:00:00+00:00".parse().unwrap()), id: 42 };
        assert_eq!(ConversationCursor::decode(&c.encode()), Some(c));
        let none = ConversationCursor { at: None, id: 7 };
        assert_eq!(none.encode(), "-infinity|7");
        assert_eq!(ConversationCursor::decode("-infinity|7"), Some(none));
        assert_eq!(ConversationCursor::decode("garbage"), None);
        assert_eq!(ConversationCursor::decode("2026-12-08T06:00:00Z|x"), None);
    }
}
