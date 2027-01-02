//! Labels, the groups they belong to, and the labels of a conversation (ADR-023).
//! Every change commits together with its event for the clients.

use std::collections::HashMap;

use contracts::{ConversationDto, LabelDto, LabelEventDto, LabelGroupDto, LabelInput, RealtimeEvent};
use sqlx::{PgPool, Postgres, Transaction};

/// All groups, oldest first, each with its labels in display order.
pub async fn groups(pool: &PgPool) -> Result<Vec<LabelGroupDto>, sqlx::Error> {
    // One snapshot, or a label could belong to a group that is not listed.
    let mut tx = pool.begin().await?;
    sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let groups = sqlx::query!(
        r#"SELECT g.id, g.name,
                  ARRAY(SELECT channel_id FROM label_group_channels c WHERE c.group_id = g.id ORDER BY 1) AS "channels!"
           FROM label_groups g ORDER BY g.id"#
    )
    .fetch_all(&mut *tx)
    .await?;
    let labels = sqlx::query!(
        // xmin: the transaction that wrote the row last, so it changes on every save. The version of edit forms.
        r#"SELECT id, group_id, name, shortcut, background, color, position, enabled, created_at,
                  xmin::text::bigint AS "version!"
           FROM labels ORDER BY position, id"#
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut by_group: HashMap<i64, Vec<LabelDto>> = HashMap::new();
    for l in labels {
        by_group.entry(l.group_id).or_default().push(LabelDto {
            id: l.id,
            name: l.name,
            shortcut: l.shortcut,
            background: l.background,
            color: l.color,
            position: l.position,
            enabled: l.enabled,
            created_at: l.created_at,
            version: l.version,
        });
    }
    Ok(groups
        .into_iter()
        .map(|g| LabelGroupDto {
            labels: by_group.remove(&g.id).unwrap_or_default(),
            id: g.id,
            name: g.name,
            channels: g.channels,
        })
        .collect())
}

pub async fn create_group(pool: &PgPool, name: &str) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar!("INSERT INTO label_groups (name) VALUES ($1) RETURNING id", name)
        .fetch_one(&mut *tx)
        .await?;
    labels_changed(tx).await?;
    Ok(id)
}

/// Sets the name and all the channels. `false` = no such group.
pub async fn update_group(pool: &PgPool, id: i64, name: &str, channels: &[String]) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query!("UPDATE label_groups SET name = $2 WHERE id = $1", id, name)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if found == 0 {
        return Ok(false);
    }
    sqlx::query!(
        "DELETE FROM label_group_channels WHERE group_id = $1 AND channel_id <> ALL($2)",
        id,
        channels
    )
    .execute(&mut *tx)
    .await?;
    // Only those not here yet, so that a channel of another group is a conflict and not silently left out.
    sqlx::query!(
        "INSERT INTO label_group_channels (channel_id, group_id)
         SELECT DISTINCT ch, $1::bigint FROM unnest($2::text[]) AS ch
         WHERE NOT EXISTS (SELECT 1 FROM label_group_channels x WHERE x.channel_id = ch AND x.group_id = $1)",
        id,
        channels,
    )
    .execute(&mut *tx)
    .await?;
    labels_changed(tx).await?;
    Ok(true)
}

/// With its labels.
pub async fn delete_group(pool: &PgPool, id: i64) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let deleted = sqlx::query!("DELETE FROM label_groups WHERE id = $1", id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    labels_changed(tx).await?;
    Ok(deleted > 0)
}

/// `None` = no such group.
pub async fn create_label(pool: &PgPool, group_id: i64, label: &LabelInput) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO labels (group_id, name, shortcut, background, color, position, enabled)
         SELECT g.id, $2, $3, $4, $5, COALESCE($6, (SELECT max(position) + 1 FROM labels WHERE group_id = g.id), 1), $7
         FROM label_groups g WHERE g.id = $1
         RETURNING id",
        group_id,
        label.name,
        label.shortcut,
        label.background,
        label.color,
        label.position,
        label.enabled,
    )
    .fetch_optional(&mut *tx)
    .await?;
    labels_changed(tx).await?;
    Ok(id)
}

/// What became of an edit.
#[derive(Debug, PartialEq)]
pub enum Edit {
    Saved,
    Missing,
    /// Someone saved it after the version sent: nothing changed.
    Stale,
}

pub async fn update_label(pool: &PgPool, id: i64, label: &LabelInput) -> Result<Edit, sqlx::Error> {
    let mut tx = pool.begin().await?;
    // The row locked first: its version is then the one the UPDATE sees.
    let Some(version) = sqlx::query_scalar!(
        r#"SELECT xmin::text::bigint AS "version!" FROM labels WHERE id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(Edit::Missing);
    };
    if label.version.is_some_and(|v| v != version) {
        return Ok(Edit::Stale);
    }
    sqlx::query!(
        "UPDATE labels SET name = $2, shortcut = $3, background = $4, color = $5, position = COALESCE($6, position), enabled = $7
         WHERE id = $1",
        id,
        label.name,
        label.shortcut,
        label.background,
        label.color,
        label.position,
        label.enabled,
    )
    .execute(&mut *tx)
    .await?;
    labels_changed(tx).await?;
    Ok(Edit::Saved)
}

/// Conversations lose them at once: an id without a label means nothing.
pub async fn delete_labels(pool: &PgPool, ids: &[i64]) -> Result<u64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let deleted = sqlx::query!("DELETE FROM labels WHERE id = ANY($1)", ids)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    labels_changed(tx).await?;
    Ok(deleted)
}

/// Copies to another group, after its own labels. Skips names that it has already; a shortcut in use there is left out.
/// `None` = no such group.
pub async fn copy_labels(pool: &PgPool, ids: &[i64], to_group: i64) -> Result<Option<u64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query_scalar!("SELECT id FROM label_groups WHERE id = $1 FOR UPDATE", to_group)
        .fetch_optional(&mut *tx)
        .await?;
    if found.is_none() {
        return Ok(None);
    }
    let copied = sqlx::query!(
        "INSERT INTO labels (group_id, name, shortcut, background, color, position, enabled)
         SELECT $2, l.name,
                CASE WHEN NOT EXISTS (SELECT 1 FROM labels t WHERE t.group_id = $2 AND t.shortcut = l.shortcut) THEN l.shortcut END,
                l.background, l.color,
                COALESCE((SELECT max(position) FROM labels WHERE group_id = $2), 0) + row_number() OVER (ORDER BY l.position, l.id),
                l.enabled
         FROM labels l
         WHERE l.id = ANY($1) AND NOT EXISTS (SELECT 1 FROM labels t WHERE t.group_id = $2 AND lower(t.name) = lower(l.name))",
        ids,
        to_group,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    labels_changed(tx).await?;
    Ok(Some(copied))
}

pub enum LabelChange {
    Changed(ConversationDto),
    /// It had the label already, or did not have it.
    Unchanged(ConversationDto),
    ConversationNotFound,
    /// Deleted, switched off, or of a group that the channel does not use.
    LabelNotUsable,
}

/// `actor`: the name of who did it, kept in the history as it was then.
pub async fn add_label(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    label_id: i64,
    actor: &str,
) -> Result<LabelChange, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = update_conversations!(
        "UPDATE conversations c SET labels_version = c.labels_version + 1,
             label_ids = ARRAY(SELECT id FROM labels WHERE id = ANY(c.label_ids)) || $3::bigint
         WHERE c.id = $1 AND c.channel_id = ANY($2) AND NOT c.label_ids @> ARRAY[$3::bigint]
           AND EXISTS (SELECT 1 FROM labels l JOIN label_group_channels g ON g.group_id = l.group_id
                       WHERE l.id = $3 AND l.enabled AND g.channel_id = c.channel_id)",
        conversation_id,
        channels,
        label_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = row {
        return finish_change(tx, row.into(), label_id, "added", actor).await;
    }
    Ok(match current(&mut tx, channels, conversation_id).await? {
        None => LabelChange::ConversationNotFound,
        Some(c) if c.label_ids.contains(&label_id) => LabelChange::Unchanged(c),
        Some(_) => LabelChange::LabelNotUsable,
    })
}

/// Also a label that is switched off.
pub async fn remove_label(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    label_id: i64,
    actor: &str,
) -> Result<LabelChange, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let row = update_conversations!(
        "UPDATE conversations c SET labels_version = c.labels_version + 1, label_ids = array_remove(c.label_ids, $3)
         WHERE c.id = $1 AND c.channel_id = ANY($2) AND c.label_ids @> ARRAY[$3::bigint]",
        conversation_id,
        channels,
        label_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = row {
        return finish_change(tx, row.into(), label_id, "removed", actor).await;
    }
    Ok(match current(&mut tx, channels, conversation_id).await? {
        None => LabelChange::ConversationNotFound,
        Some(c) => LabelChange::Unchanged(c),
    })
}

async fn current(
    tx: &mut Transaction<'_, Postgres>,
    channels: &[String],
    id: i64,
) -> Result<Option<ConversationDto>, sqlx::Error> {
    let row = select_conversations!(" WHERE c.id = $1 AND c.channel_id = ANY($2)", id, channels)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.map(Into::into))
}

async fn finish_change(
    mut tx: Transaction<'_, Postgres>,
    conversation: ConversationDto,
    label_id: i64,
    action: &str,
    actor: &str,
) -> Result<LabelChange, sqlx::Error> {
    // Nothing to record for a label that was deleted in the meantime.
    sqlx::query!(
        "INSERT INTO conversation_label_events (conversation_id, label_id, label_name, action, actor)
         SELECT $1, id, name, $3, $4 FROM labels WHERE id = $2",
        conversation.id,
        label_id,
        action,
        actor,
    )
    .execute(&mut *tx)
    .await?;
    let event_id = format!(
        "conversation.labels:{}:{}",
        conversation.id, conversation.labels_version
    );
    let event = RealtimeEvent::ConversationLabels {
        event_id: event_id.clone(),
        channel_id: conversation.channel_id.clone(),
        conversation: conversation.clone(),
    };
    insert_event(&mut tx, &event_id, "conversation.labels", conversation.id, &event).await?;
    tx.commit().await?;
    Ok(LabelChange::Changed(conversation))
}

/// Newest first. Empty when out of scope.
pub async fn history(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    limit: i64,
) -> Result<Vec<LabelEventDto>, sqlx::Error> {
    sqlx::query_as!(
        LabelEventDto,
        "SELECT e.id, e.label_id, e.label_name, e.action, e.actor, e.created_at
         FROM conversation_label_events e JOIN conversations c ON c.id = e.conversation_id
         WHERE e.conversation_id = $1 AND c.channel_id = ANY($2)
         ORDER BY e.id DESC LIMIT $3",
        conversation_id,
        channels,
        limit,
    )
    .fetch_all(pool)
    .await
}

/// Commits, and tells every client to load the labels again.
async fn labels_changed(mut tx: Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
    let event_id = sqlx::query_scalar!(r#"SELECT 'labels.changed:' || gen_random_uuid() AS "id!""#)
        .fetch_one(&mut *tx)
        .await?;
    insert_event(
        &mut tx,
        &event_id,
        "labels.changed",
        0,
        &RealtimeEvent::LabelsChanged {
            event_id: event_id.clone(),
        },
    )
    .await?;
    tx.commit().await
}

pub(crate) async fn insert_event(
    tx: &mut Transaction<'_, Postgres>,
    key: &str,
    event_type: &str,
    aggregate_id: i64,
    event: &RealtimeEvent,
) -> Result<(), sqlx::Error> {
    let payload = serde_json::to_value(event).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    sqlx::query!(
        "INSERT INTO outbox_events (event_key, event_type, aggregate_id, payload) VALUES ($1, $2, $3, $4)",
        key,
        event_type,
        aggregate_id,
        payload,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
