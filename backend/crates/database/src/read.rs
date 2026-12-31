//! Every query is filtered by the caller's channel scope.

use chrono::{DateTime, Utc};
use contracts::{ConversationDto, MessageDto};
use sqlx::PgPool;

use crate::{
    assignment::Visibility,
    ingest::DEFAULT_READER,
    rows::{ConversationRow, MessageRow},
};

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
        Some(Self {
            at,
            id: id.parse().ok()?,
        })
    }

    /// Bound as text and cast in SQL, because chrono cannot hold `-infinity`.
    fn sql_at(&self) -> String {
        self.at.map_or_else(|| "-infinity".to_string(), |t| t.to_rfc3339())
    }
}

/// "Lọc hội thoại được phân công": a conversation is kept if one of the choices holds. Nothing chosen keeps all.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AssigneeFilter {
    /// "Hội thoại chưa được phân công": neither a staff member nor a team has it.
    pub unassigned: bool,
    /// Had by one of these staff members.
    pub staff: Vec<i64>,
    /// Had by one of these teams.
    pub teams: Vec<i64>,
}

impl AssigneeFilter {
    /// Only those waiting to be given.
    pub fn unassigned() -> Self {
        Self {
            unassigned: true,
            ..Self::default()
        }
    }
}

/// "Lọc hội thoại theo nhãn": how the labels chosen are matched.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LabelMatch {
    /// "Có 1 trong số các nhãn chọn".
    #[default]
    Any,
    /// "Có đủ các nhãn đã chọn".
    All,
    /// "Chỉ chứa các nhãn đã chọn": at least one of them, and no other label (deleted ones do not count).
    Only,
}

impl LabelMatch {
    fn sql(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::All => "all",
            Self::Only => "only",
        }
    }
}

/// The filters of a list of conversations: by owner, "Có SĐT" (the customer has a phone), how labels match.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ListFilter {
    pub who: AssigneeFilter,
    pub with_phone: bool,
    /// "Chưa trả lời": the last message is the customer's.
    pub unreplied: bool,
    /// Only for [`list_labelled_for`].
    pub label_match: LabelMatch,
}

impl From<AssigneeFilter> for ListFilter {
    fn from(who: AssigneeFilter) -> Self {
        Self { who, ..Self::default() }
    }
}

pub struct ConversationPage {
    pub items: Vec<ConversationDto>,
    pub next_cursor: Option<String>,
}

/// Most recent first. A conversation that gets a new message while the client pages moves above the
/// cursor, so it is never served twice by the DB; the client gets it from the realtime event.
/// Every conversation of the scope, whoever has it.
pub async fn list_conversations(
    pool: &PgPool,
    channels: &[String],
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    list_conversations_for(
        pool,
        channels,
        &Visibility::everything(0),
        AssigneeFilter::default(),
        before,
        limit,
    )
    .await
}

/// [`list_conversations`] of those `vis` sees and `filter` keeps.
pub async fn list_conversations_for(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    filter: impl Into<ListFilter>,
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    let ListFilter {
        who,
        with_phone,
        unreplied,
        ..
    } = filter.into();
    // The ORDER BY expression must stay identical to idx_conversations_recent.
    let rows = select_conversations!(
        " WHERE c.channel_id = ANY($1)
            AND ($5 OR c.channel_id = ANY($6) OR c.assignee_id = $7 OR c.team_id = ANY($8))
            AND ((NOT $11 AND cardinality($9::int8[]) = 0 AND cardinality($10::int8[]) = 0)
                 OR ($11 AND c.assignee_id IS NULL AND c.team_id IS NULL)
                 OR c.assignee_id = ANY($9) OR c.team_id = ANY($10))
            AND (NOT $12 OR cu.phone IS NOT NULL)
            AND (NOT $13 OR m.direction = 'inbound')
            AND ($2::text IS NULL
                 OR (COALESCE(c.last_message_at, '-infinity'::timestamptz), c.id) < ($2::timestamptz, $3))
          ORDER BY COALESCE(c.last_message_at, '-infinity'::timestamptz) DESC, c.id DESC
          LIMIT $4",
        channels,
        before.map(ConversationCursor::sql_at),
        before.map_or(0, |c| c.id),
        limit,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
        &who.staff,
        &who.teams,
        who.unassigned,
        with_phone,
        unreplied,
    )
    .fetch_all(pool)
    .await?;
    Ok(conversation_page(rows, limit))
}

fn conversation_page(rows: Vec<ConversationRow>, limit: i64) -> ConversationPage {
    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|r| {
            ConversationCursor {
                at: r.last_message_at,
                id: r.id,
            }
            .encode()
        })
    } else {
        None
    };
    ConversationPage {
        items: rows.into_iter().map(Into::into).collect(),
        next_cursor,
    }
}

/// [`list_conversations`] of those with at least one of these labels.
pub async fn list_labelled(
    pool: &PgPool,
    channels: &[String],
    label_ids: &[i64],
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    list_labelled_for(
        pool,
        channels,
        &Visibility::everything(0),
        AssigneeFilter::default(),
        label_ids,
        before,
        limit,
    )
    .await
}

/// [`list_labelled`] of those `vis` sees and `filter` keeps.
pub async fn list_labelled_for(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    filter: impl Into<ListFilter>,
    label_ids: &[i64],
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    let ListFilter {
        who,
        with_phone,
        unreplied,
        label_match,
    } = filter.into();
    let rows = select_conversations!(
        " WHERE c.channel_id = ANY($1) AND c.label_ids && $5 AND c.label_ids <> '{}'
            AND ($6 OR c.channel_id = ANY($7) OR c.assignee_id = $8 OR c.team_id = ANY($9))
            AND ((NOT $12 AND cardinality($10::int8[]) = 0 AND cardinality($11::int8[]) = 0)
                 OR ($12 AND c.assignee_id IS NULL AND c.team_id IS NULL)
                 OR c.assignee_id = ANY($10) OR c.team_id = ANY($11))
            AND (NOT $13 OR cu.phone IS NOT NULL)
            AND (NOT $15 OR m.direction = 'inbound')
            AND ($14 <> 'all' OR c.label_ids @> $5)
            AND ($14 <> 'only' OR NOT EXISTS (
                SELECT 1 FROM unnest(c.label_ids) AS x (id) JOIN labels l ON l.id = x.id WHERE x.id <> ALL($5)))
            AND ($2::text IS NULL
                 OR (COALESCE(c.last_message_at, '-infinity'::timestamptz), c.id) < ($2::timestamptz, $3))
          ORDER BY COALESCE(c.last_message_at, '-infinity'::timestamptz) DESC, c.id DESC
          LIMIT $4",
        channels,
        before.map(ConversationCursor::sql_at),
        before.map_or(0, |c| c.id),
        limit,
        label_ids,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
        &who.staff,
        &who.teams,
        who.unassigned,
        with_phone,
        label_match.sql(),
        unreplied,
    )
    .fetch_all(pool)
    .await?;
    Ok(conversation_page(rows, limit))
}

/// [`list_conversations`] of those without a label. Ids of deleted labels do not count.
pub async fn list_unlabelled(
    pool: &PgPool,
    channels: &[String],
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    list_unlabelled_for(
        pool,
        channels,
        &Visibility::everything(0),
        AssigneeFilter::default(),
        before,
        limit,
    )
    .await
}

/// [`list_unlabelled`] of those `vis` sees and `filter` keeps.
pub async fn list_unlabelled_for(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    filter: impl Into<ListFilter>,
    before: Option<&ConversationCursor>,
    limit: i64,
) -> Result<ConversationPage, sqlx::Error> {
    let ListFilter {
        who,
        with_phone,
        unreplied,
        ..
    } = filter.into();
    let rows = select_conversations!(
        " WHERE c.channel_id = ANY($1) AND NOT c.label_ids && ARRAY(SELECT id FROM labels)
            AND ($5 OR c.channel_id = ANY($6) OR c.assignee_id = $7 OR c.team_id = ANY($8))
            AND ((NOT $11 AND cardinality($9::int8[]) = 0 AND cardinality($10::int8[]) = 0)
                 OR ($11 AND c.assignee_id IS NULL AND c.team_id IS NULL)
                 OR c.assignee_id = ANY($9) OR c.team_id = ANY($10))
            AND (NOT $12 OR cu.phone IS NOT NULL)
            AND (NOT $13 OR m.direction = 'inbound')
            AND ($2::text IS NULL
                 OR (COALESCE(c.last_message_at, '-infinity'::timestamptz), c.id) < ($2::timestamptz, $3))
          ORDER BY COALESCE(c.last_message_at, '-infinity'::timestamptz) DESC, c.id DESC
          LIMIT $4",
        channels,
        before.map(ConversationCursor::sql_at),
        before.map_or(0, |c| c.id),
        limit,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
        &who.staff,
        &who.teams,
        who.unassigned,
        with_phone,
        unreplied,
    )
    .fetch_all(pool)
    .await?;
    Ok(conversation_page(rows, limit))
}

/// "Lọc hội thoại theo nhãn": how many conversations `vis` sees have each label. Labels on none are absent.
pub async fn label_counts(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT x.id AS "label_id!", count(*) AS "count!"
           FROM conversations c, unnest(c.label_ids) AS x (id)
           WHERE c.channel_id = ANY($1) AND c.label_ids <> '{}'
             AND ($2 OR c.channel_id = ANY($3) OR c.assignee_id = $4 OR c.team_id = ANY($5))
           GROUP BY x.id"#,
        channels,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| (r.label_id, r.count)).collect())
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
    if !in_scope(pool, channels, conversation_id).await? {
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
    Ok(Some(message_page(rows, limit)))
}

/// [`list_messages`] of those with an image, video, file or link, also a link typed in the text.
/// Reads the conversation's messages through their index until the page is full, so it is bounded by the conversation.
pub async fn list_shared(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    before: Option<MessageCursor>,
    limit: i64,
) -> Result<Option<MessagePage>, sqlx::Error> {
    if !in_scope(pool, channels, conversation_id).await? {
        return Ok(None);
    }
    let rows: Vec<MessageRow> = query_messages!(
        "SELECT ",
        r#" FROM messages m
         WHERE m.conversation_id = $1
           AND ($2::timestamptz IS NULL OR (m.sent_at, m.id) < ($2, $3))
           AND (m.attachments @? '$[*] ? (@.type == "image" || @.type == "video" || @.type == "file" || @.type == "link")'
                OR m.content ~* 'https?://')
         ORDER BY m.sent_at DESC, m.id DESC
         LIMIT $4"#,
        conversation_id,
        before.map(|c| c.sent_at),
        before.map(|c| c.id).unwrap_or(0),
        limit,
    )
    .fetch_all(pool)
    .await?;
    Ok(Some(message_page(rows, limit)))
}

async fn in_scope(pool: &PgPool, channels: &[String], conversation_id: i64) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM conversations WHERE id = $1 AND channel_id = ANY($2)) AS "in_scope!""#,
        conversation_id,
        channels,
    )
    .fetch_one(pool)
    .await
}

fn message_page(rows: Vec<MessageRow>, limit: i64) -> MessagePage {
    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|r| {
            MessageCursor {
                sent_at: r.sent_at,
                id: r.id,
            }
            .encode()
        })
    } else {
        None
    };
    MessagePage {
        items: rows.into_iter().map(Into::into).collect(),
        next_cursor,
    }
}

/// Conversations with unread messages in scope (uses `idx_conversations_unread`).
pub async fn count_unread_conversations(pool: &PgPool, channels: &[String]) -> Result<i64, sqlx::Error> {
    count_unread_for(pool, channels, &Visibility::everything(0)).await
}

/// [`count_unread_conversations`] of those `vis` sees.
pub async fn count_unread_for(pool: &PgPool, channels: &[String], vis: &Visibility) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM conversations c WHERE c.channel_id = ANY($1) AND c.unread_count > 0
             AND ($2 OR c.channel_id = ANY($3) OR c.assignee_id = $4 OR c.team_id = ANY($5))
             AND NOT EXISTS (SELECT 1 FROM conversation_mutes m WHERE m.staff_id = $4 AND m.conversation_id = c.id)"#,
        channels,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
    )
    .fetch_one(pool)
    .await
}

/// Conversations with a reply that did not reach the customer, or may not have, and that no agent has dealt with.
/// Only those `vis` sees, filtered before the limit: an agent who sees only their own must not get an empty list
/// because other agents' conversations took the slots.
pub async fn undelivered_conversations(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    limit: i64,
) -> Result<Vec<ConversationDto>, sqlx::Error> {
    let rows = select_conversations!(
        " WHERE c.channel_id = ANY($1)
            AND ($3 OR c.channel_id = ANY($4) OR c.assignee_id = $5 OR c.team_id = ANY($6))
            AND c.id IN (SELECT conversation_id FROM messages
                         WHERE delivery_status IN ('failed', 'unknown') AND NOT delivery_dismissed)
          ORDER BY c.last_message_at DESC NULLS LAST, c.id DESC
          LIMIT $2",
        channels,
        limit,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

// ---- Read merge helpers (write-behind) ----

/// How many of these conversations (channel, external id) are stored with unread messages.
pub async fn count_unread_among(
    pool: &PgPool,
    channels: &[String],
    keys: &[(String, String)],
    muted_by: i64,
) -> Result<i64, sqlx::Error> {
    if keys.is_empty() {
        return Ok(0);
    }
    let (ch, ext): (Vec<String>, Vec<String>) = keys.iter().cloned().unzip();
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM conversations c
         JOIN UNNEST($2::text[], $3::text[]) AS k(ch, ext)
           ON c.channel_id = k.ch AND c.external_conversation_id = k.ext
         WHERE c.channel_id = ANY($1)
           AND (c.unread_count > 0
                OR EXISTS (SELECT 1 FROM conversation_mutes m WHERE m.staff_id = $4 AND m.conversation_id = c.id))"#,
        channels,
        &ch,
        &ext,
        muted_by,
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
    Ok(rows
        .into_iter()
        .map(|r| (r.channel_id, r.external_message_id))
        .collect())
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
/// Something read: a `conversation.read` event in the same statement (transactional outbox), so the other screens
/// clear it too. Its payload is built here: tests/read_events.rs reads it back as a [`contracts::RealtimeEvent`].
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
             RETURNING id, channel_id, last_message_at, last_message_external_id, assignee_id, team_id,
                       'conversation.read:' || id || ':' || (extract(epoch FROM clock_timestamp()) * 1000000)::bigint AS key
         ),
         r AS (
             INSERT INTO read_receipts (conversation_id, reader_scope, last_read_at, last_read_external_id)
             SELECT id, $3, last_message_at, last_message_external_id FROM c
             WHERE last_message_at IS NOT NULL AND last_message_external_id IS NOT NULL
             ON CONFLICT (conversation_id, reader_scope) DO UPDATE
             SET last_read_at = EXCLUDED.last_read_at,
                 last_read_external_id = EXCLUDED.last_read_external_id,
                 updated_at = now()
             WHERE (read_receipts.last_read_at, read_receipts.last_read_external_id)
                 < (EXCLUDED.last_read_at, EXCLUDED.last_read_external_id)
         )
         INSERT INTO outbox_events (event_key, event_type, aggregate_id, payload)
         SELECT key, 'conversation.read', id, jsonb_build_object(
                    'type', 'conversation.read', 'eventId', key, 'channelId', channel_id, 'conversationId', id,
                    'lastMessageAt', last_message_at, 'assigneeId', assignee_id, 'teamId', team_id)
         FROM c",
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
        let c = MessageCursor {
            sent_at: "2026-12-08T06:00:00Z".parse().unwrap(),
            id: 42,
        };
        assert_eq!(MessageCursor::decode(&c.encode()), Some(c));
        assert_eq!(MessageCursor::decode("garbage"), None);
    }

    #[test]
    fn conversation_cursor_roundtrip() {
        let c = ConversationCursor {
            at: Some("2026-12-08T06:00:00+00:00".parse().unwrap()),
            id: 42,
        };
        assert_eq!(ConversationCursor::decode(&c.encode()), Some(c));
        let none = ConversationCursor { at: None, id: 7 };
        assert_eq!(none.encode(), "-infinity|7");
        assert_eq!(ConversationCursor::decode("-infinity|7"), Some(none));
        assert_eq!(ConversationCursor::decode("garbage"), None);
        assert_eq!(ConversationCursor::decode("2026-12-08T06:00:00Z|x"), None);
    }
}
