//! Ghim hội thoại and Tắt thông báo, each staff member's own (migration 20261222000001). Who may see a conversation
//! is checked before (api auth::guard); a pin of a conversation no longer seen is kept but not listed.

use contracts::ConversationDto;
use sqlx::PgPool;

use crate::assignment::Visibility;

/// Vpage keeps the list short; so does this.
pub const MAX_PINS: i64 = 20;

#[derive(Debug, PartialEq)]
pub enum Pin {
    Pinned,
    /// [`MAX_PINS`] already.
    TooMany,
    ConversationNotFound,
}

/// Safe to repeat: pinning again keeps the first time. Only the pins `vis` still sees count towards [`MAX_PINS`]:
/// one given to someone else is out of the person's list, where they could not take it off.
pub async fn pin(
    pool: &PgPool,
    vis: &Visibility,
    channels: &[String],
    conversation_id: i64,
) -> Result<Pin, sqlx::Error> {
    let staff_id = vis.staff_id;
    let mut tx = pool.begin().await?;
    // One person's pins at a time, so that two at once cannot both pass the limit.
    sqlx::query!("SELECT id FROM staff WHERE id = $1 FOR UPDATE", staff_id)
        .fetch_optional(&mut *tx)
        .await?;
    let known = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM conversations WHERE id = $1 AND channel_id = ANY($2)) AS \"known!\"",
        conversation_id,
        channels,
    )
    .fetch_one(&mut *tx)
    .await?;
    if !known {
        return Ok(Pin::ConversationNotFound);
    }
    let row = sqlx::query!(
        r#"SELECT count(*) AS "pins!",
                  EXISTS (SELECT 1 FROM conversation_pins WHERE staff_id = $1 AND conversation_id = $2) AS "already!"
           FROM conversation_pins p JOIN conversations c ON c.id = p.conversation_id
           WHERE p.staff_id = $1 AND c.channel_id = ANY($3)
             AND ($4 OR c.channel_id = ANY($5) OR c.assignee_id = $1 OR c.team_id = ANY($6))"#,
        staff_id,
        conversation_id,
        channels,
        vis.all,
        &vis.channels,
        &vis.teams,
    )
    .fetch_one(&mut *tx)
    .await?;
    if row.already {
        return Ok(Pin::Pinned);
    }
    if row.pins >= MAX_PINS {
        return Ok(Pin::TooMany);
    }
    sqlx::query!(
        "INSERT INTO conversation_pins (staff_id, conversation_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        staff_id,
        conversation_id,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Pin::Pinned)
}

/// Safe to repeat.
pub async fn unpin(pool: &PgPool, staff_id: i64, conversation_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM conversation_pins WHERE staff_id = $1 AND conversation_id = $2",
        staff_id,
        conversation_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Safe to repeat. `false`: no such conversation in `channels`.
pub async fn mute(
    pool: &PgPool,
    staff_id: i64,
    channels: &[String],
    conversation_id: i64,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "INSERT INTO conversation_mutes (staff_id, conversation_id)
         SELECT $1, id FROM conversations WHERE id = $2 AND channel_id = ANY($3)
         ON CONFLICT DO NOTHING",
        staff_id,
        conversation_id,
        channels,
    )
    .execute(pool)
    .await?;
    if done.rows_affected() == 1 {
        return Ok(true);
    }
    // Muted already, or unknown.
    sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM conversations WHERE id = $1 AND channel_id = ANY($2)) AS \"known!\"",
        conversation_id,
        channels,
    )
    .fetch_one(pool)
    .await
}

/// Safe to repeat.
pub async fn unmute(pool: &PgPool, staff_id: i64, conversation_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM conversation_mutes WHERE staff_id = $1 AND conversation_id = $2",
        staff_id,
        conversation_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// A muted conversation, also by channel and external id: a message may come before its conversation is loaded.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Muted {
    pub id: i64,
    pub channel_id: String,
    pub external_conversation_id: String,
}

pub struct Marks {
    /// Newest pin first, only those `vis` sees.
    pub pinned: Vec<ConversationDto>,
    pub muted: Vec<Muted>,
}

/// The person's pins (with their conversations, which may be far down the paged list) and mutes.
pub async fn marks(pool: &PgPool, staff_id: i64, channels: &[String], vis: &Visibility) -> Result<Marks, sqlx::Error> {
    let pinned = select_conversations!(
        " JOIN conversation_pins p ON p.conversation_id = c.id AND p.staff_id = $1
          WHERE c.channel_id = ANY($2)
            AND ($3 OR c.channel_id = ANY($4) OR c.assignee_id = $5 OR c.team_id = ANY($6))
          ORDER BY p.pinned_at DESC, c.id DESC",
        staff_id,
        channels,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(Into::into)
    .collect();
    let muted = sqlx::query_as!(
        Muted,
        "SELECT c.id, c.channel_id, c.external_conversation_id FROM conversation_mutes m
         JOIN conversations c ON c.id = m.conversation_id
         WHERE m.staff_id = $1 AND c.channel_id = ANY($2)",
        staff_id,
        channels,
    )
    .fetch_all(pool)
    .await?;
    Ok(Marks { pinned, muted })
}
