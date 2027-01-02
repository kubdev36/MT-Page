//! Quick messages and their groups (ADR-026). Every change commits together with an event telling clients to reload.

use std::collections::HashMap;

use contracts::{AttachmentDto, QuickChildDto, QuickMessageDto, QuickMessageGroupDto, RealtimeEvent};
use sqlx::{PgPool, Postgres, Transaction, types::Json};

pub use crate::labels::Edit;
use crate::labels::insert_event;

/// A quick message to store, with its attachments already looked up (see [`crate::media::quick_uploads`]).
pub struct QuickMessage<'a> {
    pub shortcut: Option<&'a str>,
    pub title: &'a str,
    pub background: &'a str,
    pub color: &'a str,
    pub category: Option<&'a str>,
    pub position: Option<i32>,
    pub content: &'a str,
    pub attachments: Vec<AttachmentDto>,
    pub children: Vec<QuickChildDto>,
    pub enabled: bool,
    /// The text alone first, then the pictures and files.
    pub text_first: bool,
}

/// All groups, oldest first, each with its messages in display order.
pub async fn groups(pool: &PgPool) -> Result<Vec<QuickMessageGroupDto>, sqlx::Error> {
    // One snapshot, or a message could belong to a group that is not listed.
    let mut tx = pool.begin().await?;
    sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let groups = sqlx::query!(
        r#"SELECT g.id, g.name, g.auto_numbers,
                  ARRAY(SELECT channel_id FROM quick_message_group_channels c WHERE c.group_id = g.id ORDER BY 1) AS "channels!"
           FROM quick_message_groups g ORDER BY g.id"#
    )
    .fetch_all(&mut *tx)
    .await?;
    let messages = sqlx::query!(
        r#"SELECT id, group_id, shortcut, title, background, color, category, position, content,
                  attachments AS "attachments: Json<Vec<AttachmentDto>>", children AS "children: Json<Vec<QuickChildDto>>",
                  enabled, text_first, created_at, xmin::text::bigint AS "version!"
           FROM quick_messages ORDER BY position, id"#
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut by_group: HashMap<i64, Vec<QuickMessageDto>> = HashMap::new();
    for m in messages {
        by_group.entry(m.group_id).or_default().push(QuickMessageDto {
            id: m.id,
            shortcut: m.shortcut,
            title: m.title,
            background: m.background,
            color: m.color,
            category: m.category,
            position: m.position,
            content: m.content,
            attachments: m.attachments.0,
            children: m.children.0,
            enabled: m.enabled,
            text_first: m.text_first,
            created_at: m.created_at,
            version: m.version,
        });
    }
    Ok(groups
        .into_iter()
        .map(|g| QuickMessageGroupDto {
            messages: by_group.remove(&g.id).unwrap_or_default(),
            id: g.id,
            name: g.name,
            channels: g.channels,
            auto_numbers: g.auto_numbers,
        })
        .collect())
}

pub async fn create_group(pool: &PgPool, name: &str) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar!("INSERT INTO quick_message_groups (name) VALUES ($1) RETURNING id", name)
        .fetch_one(&mut *tx)
        .await?;
    changed(tx).await?;
    Ok(id)
}

/// Sets the name and all the channels. `false` = no such group.
/// `auto_numbers`: `None` leaves it as it is.
pub async fn update_group(
    pool: &PgPool,
    id: i64,
    name: &str,
    channels: &[String],
    auto_numbers: Option<bool>,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query!(
        "UPDATE quick_message_groups SET name = $2, auto_numbers = COALESCE($3, auto_numbers) WHERE id = $1",
        id,
        name,
        auto_numbers,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if found == 0 {
        return Ok(false);
    }
    sqlx::query!(
        "DELETE FROM quick_message_group_channels WHERE group_id = $1 AND channel_id <> ALL($2)",
        id,
        channels
    )
    .execute(&mut *tx)
    .await?;
    // Only those not here yet, so that a channel of another group is a conflict and not silently left out.
    sqlx::query!(
        "INSERT INTO quick_message_group_channels (channel_id, group_id)
         SELECT DISTINCT ch, $1::bigint FROM unnest($2::text[]) AS ch
         WHERE NOT EXISTS (SELECT 1 FROM quick_message_group_channels x WHERE x.channel_id = ch AND x.group_id = $1)",
        id,
        channels,
    )
    .execute(&mut *tx)
    .await?;
    changed(tx).await?;
    Ok(true)
}

/// With its messages.
pub async fn delete_group(pool: &PgPool, id: i64) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let deleted = sqlx::query!("DELETE FROM quick_message_groups WHERE id = $1", id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    changed(tx).await?;
    Ok(deleted > 0)
}

/// All or none, in this order, after the messages the group has. `None` = no such group.
pub async fn create(
    pool: &PgPool,
    group_id: i64,
    messages: &[QuickMessage<'_>],
) -> Result<Option<Vec<i64>>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query_scalar!("SELECT id FROM quick_message_groups WHERE id = $1 FOR UPDATE", group_id)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Ok(None);
    }
    let mut ids = Vec::with_capacity(messages.len());
    for m in messages {
        let id = sqlx::query_scalar!(
            "INSERT INTO quick_messages (group_id, shortcut, title, background, color, category, position, content, attachments, children, enabled, text_first)
             VALUES ($1, $2, $3, $4, $5, $6,
                     COALESCE($7, (SELECT max(position) + 1 FROM quick_messages WHERE group_id = $1), 1), $8, $9, $10, $11, $12)
             RETURNING id",
            group_id,
            m.shortcut,
            m.title,
            m.background,
            m.color,
            m.category,
            m.position,
            m.content,
            Json(&m.attachments) as _,
            Json(&m.children) as _,
            m.enabled,
            m.text_first,
        )
        .fetch_one(&mut *tx)
        .await?;
        ids.push(id);
    }
    changed(tx).await?;
    Ok(Some(ids))
}

/// A position of `None` is left as it is. `version`: the one the form was opened with (`Edit::Stale` if someone
/// saved since); `None` = saved whatever came before.
pub async fn update(pool: &PgPool, id: i64, m: &QuickMessage<'_>, version: Option<i64>) -> Result<Edit, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(current) = sqlx::query_scalar!(
        r#"SELECT xmin::text::bigint AS "version!" FROM quick_messages WHERE id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(Edit::Missing);
    };
    if version.is_some_and(|v| v != current) {
        return Ok(Edit::Stale);
    }
    sqlx::query!(
        "UPDATE quick_messages SET shortcut = $2, title = $3, background = $4, color = $5, category = $6,
             position = COALESCE($7, position), content = $8, attachments = $9, children = $10, enabled = $11, text_first = $12
         WHERE id = $1",
        id,
        m.shortcut,
        m.title,
        m.background,
        m.color,
        m.category,
        m.position,
        m.content,
        Json(&m.attachments) as _,
        Json(&m.children) as _,
        m.enabled,
        m.text_first,
    )
    .execute(&mut *tx)
    .await?;
    changed(tx).await?;
    Ok(Edit::Saved)
}

/// Their pictures and files stay: another quick message may have them too, after a copy.
pub async fn delete(pool: &PgPool, ids: &[i64]) -> Result<u64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let deleted = sqlx::query!("DELETE FROM quick_messages WHERE id = ANY($1)", ids)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    changed(tx).await?;
    Ok(deleted)
}

/// Copies to another group, after its own messages. A shortcut in use there is left out. `None` = no such group.
pub async fn copy(pool: &PgPool, ids: &[i64], to_group: i64) -> Result<Option<u64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query_scalar!("SELECT id FROM quick_message_groups WHERE id = $1 FOR UPDATE", to_group)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Ok(None);
    }
    let copied = sqlx::query!(
        "INSERT INTO quick_messages (group_id, shortcut, title, background, color, category, position, content, attachments, children, enabled, text_first)
         SELECT $2,
                CASE WHEN NOT EXISTS (SELECT 1 FROM quick_messages t WHERE t.group_id = $2 AND t.shortcut = m.shortcut) THEN m.shortcut END,
                m.title, m.background, m.color, m.category,
                COALESCE((SELECT max(position) FROM quick_messages WHERE group_id = $2), 0) + row_number() OVER (ORDER BY m.position, m.id),
                m.content, m.attachments, m.children, m.enabled, m.text_first
         FROM quick_messages m WHERE m.id = ANY($1)",
        ids,
        to_group,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    changed(tx).await?;
    Ok(Some(copied))
}

/// Commits, and tells every client to load the quick messages again.
async fn changed(mut tx: Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
    let event_id = sqlx::query_scalar!(r#"SELECT 'quick_messages.changed:' || gen_random_uuid() AS "id!""#)
        .fetch_one(&mut *tx)
        .await?;
    let event = RealtimeEvent::QuickMessagesChanged {
        event_id: event_id.clone(),
    };
    insert_event(&mut tx, &event_id, "quick_messages.changed", 0, &event).await?;
    tx.commit().await
}
