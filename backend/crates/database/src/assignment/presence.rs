//! Who is online and receiving conversations.

use contracts::PersonDto;
use sqlx::PgPool;

use super::*;

/// From the open inbox. `active`: the person used it since the last report.
pub async fn report_presence(pool: &PgPool, staff_id: i64, active: bool) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE staff SET online_until = now() + make_interval(secs => $3),
             active_at = CASE WHEN $2 OR active_at IS NULL THEN now() ELSE active_at END
         WHERE id = $1",
        staff_id,
        active,
        ONLINE_FOR_SECS,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Signed out: no longer online at once.
pub async fn offline(pool: &PgPool, staff_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query!("UPDATE staff SET online_until = NULL WHERE id = $1", staff_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_receiving(pool: &PgPool, staff_id: i64, receiving: bool) -> Result<(), sqlx::Error> {
    sqlx::query!("UPDATE staff SET receiving = $2 WHERE id = $1", staff_id, receiving)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn receiving(pool: &PgPool, staff_id: i64) -> Result<bool, sqlx::Error> {
    Ok(
        sqlx::query_scalar!("SELECT receiving FROM staff WHERE id = $1", staff_id)
            .fetch_optional(pool)
            .await?
            .unwrap_or(false),
    )
}

/// Every account, by name. `away_minutes`: without using the inbox this long, someone is no longer online.
pub async fn people(pool: &PgPool, away_minutes: i32) -> Result<Vec<PersonDto>, sqlx::Error> {
    sqlx::query_as!(
        PersonDto,
        r#"SELECT s.id, s.username, s.display_name, g.name AS group_name, s.locked_at IS NOT NULL AS "locked!",
                  COALESCE(s.online_until > now() AND s.active_at > now() - make_interval(mins => $1), false) AS "online!",
                  s.receiving
           FROM staff s JOIN permission_groups g ON g.id = s.group_id
           ORDER BY s.display_name, s.id"#,
        away_minutes,
    )
    .fetch_all(pool)
    .await
}
