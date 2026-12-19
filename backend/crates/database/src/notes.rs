//! Internal notes on a conversation (ADR-025). Every change commits together with its event for the clients.

use contracts::{AttachmentDto, NoteDto, NoteInput, RealtimeEvent};
use sqlx::{PgPool, Postgres, Transaction, types::Json};

use crate::labels::insert_event;

pub enum CreateNote {
    Created(NoteDto),
    /// The same `client_note_id` was stored before, with this content.
    Existing(NoteDto),
    ConversationNotFound,
    /// Unknown, of another channel, or already in a message or a note.
    InvalidAttachment,
}

/// `attachments`: the uploads of `input.attachment_ids`, see [`crate::media::uploads`].
pub async fn create(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    input: &NoteInput,
    attachments: &[AttachmentDto],
    actor: &str,
) -> Result<CreateNote, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(channel_id) = channel_of(&mut tx, channels, conversation_id).await? else {
        return Ok(CreateNote::ConversationNotFound);
    };
    let stored = sqlx::query_as!(
        NoteRow,
        r#"INSERT INTO conversation_notes (conversation_id, client_note_id, content, color, attachments, actor)
           VALUES ($1, $2, $3, $4, $5, $6)
           ON CONFLICT (conversation_id, client_note_id) DO NOTHING
           RETURNING id, content, color, attachments AS "attachments: Json<Vec<AttachmentDto>>", actor, created_at"#,
        conversation_id,
        input.client_note_id,
        input.content,
        input.color,
        Json(attachments) as _,
        actor,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(note) = stored else {
        let note = sqlx::query_as!(
            NoteRow,
            r#"SELECT id, content, color, attachments AS "attachments: Json<Vec<AttachmentDto>>", actor, created_at
               FROM conversation_notes WHERE conversation_id = $1 AND client_note_id = $2"#,
            conversation_id,
            input.client_note_id,
        )
        .fetch_one(&mut *tx)
        .await?;
        return Ok(CreateNote::Existing(note.into()));
    };
    if !attachments.is_empty() {
        let linked = sqlx::query!(
            "UPDATE media SET note_id = $1
             WHERE id = ANY($2) AND channel_id = $3 AND status = 'stored' AND source_url IS NULL
               AND message_id IS NULL AND note_id IS NULL AND NOT quick",
            note.id,
            &input.attachment_ids,
            channel_id,
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if linked != attachments.len() as u64 {
            return Ok(CreateNote::InvalidAttachment);
        }
    }
    commit_with_event(tx, channel_id, conversation_id, note.id, "created").await?;
    Ok(CreateNote::Created(note.into()))
}

/// Hidden, not removed. `false` = no such note in scope. Deleting it again changes nothing.
pub async fn delete(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    note_id: i64,
    actor: &str,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(channel_id) = channel_of(&mut tx, channels, conversation_id).await? else {
        return Ok(false);
    };
    let deleted = sqlx::query!(
        "UPDATE conversation_notes SET deleted_at = now(), deleted_by = $3
         WHERE id = $1 AND conversation_id = $2 AND deleted_at IS NULL",
        note_id,
        conversation_id,
        actor,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if deleted == 0 {
        return sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM conversation_notes WHERE id = $1 AND conversation_id = $2) AS "found!""#,
            note_id,
            conversation_id,
        )
        .fetch_one(&mut *tx)
        .await;
    }
    commit_with_event(tx, channel_id, conversation_id, note_id, "deleted").await?;
    Ok(true)
}

/// Newest first. Empty when out of scope.
pub async fn list(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    limit: i64,
) -> Result<Vec<NoteDto>, sqlx::Error> {
    let rows = sqlx::query_as!(
        NoteRow,
        r#"SELECT n.id, n.content, n.color, n.attachments AS "attachments: Json<Vec<AttachmentDto>>", n.actor, n.created_at
           FROM conversation_notes n JOIN conversations c ON c.id = n.conversation_id
           WHERE n.conversation_id = $1 AND c.channel_id = ANY($2) AND n.deleted_at IS NULL
           ORDER BY n.id DESC LIMIT $3"#,
        conversation_id,
        channels,
        limit,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

struct NoteRow {
    id: i64,
    content: String,
    color: Option<String>,
    attachments: Json<Vec<AttachmentDto>>,
    actor: String,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<NoteRow> for NoteDto {
    fn from(r: NoteRow) -> Self {
        Self {
            id: r.id,
            content: r.content,
            color: r.color,
            attachments: r.attachments.0,
            actor: r.actor,
            created_at: r.created_at,
        }
    }
}

async fn channel_of(
    tx: &mut Transaction<'_, Postgres>,
    channels: &[String],
    id: i64,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT channel_id FROM conversations WHERE id = $1 AND channel_id = ANY($2)",
        id,
        channels
    )
    .fetch_optional(&mut **tx)
    .await
}

async fn commit_with_event(
    mut tx: Transaction<'_, Postgres>,
    channel_id: String,
    conversation_id: i64,
    note_id: i64,
    change: &str,
) -> Result<(), sqlx::Error> {
    let event_id = format!("conversation.notes:{note_id}:{change}");
    let (assignee_id, team_id) = crate::outbound::owners(&mut tx, conversation_id).await?;
    let event = RealtimeEvent::ConversationNotes {
        event_id: event_id.clone(),
        channel_id,
        conversation_id,
        assignee_id,
        team_id,
    };
    insert_event(
        &mut tx,
        &event_id,
        "conversation.notes",
        conversation_id,
        &event,
    )
    .await?;
    tx.commit().await
}
