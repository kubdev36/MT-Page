//! Chọn các pages cần quản lý (as in Vpage): the connected pages, and the ones each person works on. The inbox, the
//! reports and the settings of the web show the chosen ones. Which pages a person may work on at all (Phân quyền
//! page) is `staff::Staff::pages`: the API passes only those here.

use chrono::{DateTime, Utc};
use contracts::{PageDto, PagesDto};
use sqlx::PgPool;

/// The connected pages, by name (ADR-030): the pages of the configuration that MOCK_CHANNELS (`configured`) still
/// names, and the pages connected from the app that are not disconnected. A configured page without a row yet
/// gets one, as [`list`] does.
pub async fn connected(pool: &PgPool, configured: &[String]) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query!(
        "INSERT INTO pages (channel_id, platform, name)
         SELECT c, 'zalo_oa', c FROM UNNEST($1::text[]) AS c
         ON CONFLICT (channel_id) DO NOTHING",
        configured,
    )
    .execute(pool)
    .await?;
    sqlx::query_scalar!(
        "SELECT channel_id FROM pages
         WHERE (source = 'config' AND channel_id = ANY($1))
            OR (source = 'connected' AND status <> 'disconnected')
         ORDER BY lower(name), channel_id",
        configured,
    )
    .fetch_all(pool)
    .await
}

/// A page as `mtm-api page list` shows it. Never the credentials themselves.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRow {
    pub channel_id: String,
    pub platform: String,
    pub name: String,
    pub source: String,
    pub external_id: Option<String>,
    pub status: String,
    pub status_detail: Option<String>,
    pub status_checked_at: Option<DateTime<Utc>>,
    pub has_credentials: bool,
    pub credentials_expires_at: Option<DateTime<Utc>>,
}

/// Every page that has a row, connected or not, by name.
pub async fn all(pool: &PgPool) -> Result<Vec<PageRow>, sqlx::Error> {
    sqlx::query_as!(
        PageRow,
        r#"SELECT channel_id, platform, name, source, external_id, status, status_detail, status_checked_at,
                  credentials IS NOT NULL AS "has_credentials!", credentials_expires_at
           FROM pages
           ORDER BY lower(name), channel_id"#
    )
    .fetch_all(pool)
    .await
}

/// The connected pages (`configured`: of MOCK_CHANNELS, those `staff_id` may work on), with what they chose. A configured page without a
/// row yet gets one (a Zalo OA named by its id); a row no longer configured is left out.
pub async fn list(pool: &PgPool, staff_id: i64, configured: &[String]) -> Result<PagesDto, sqlx::Error> {
    sqlx::query!(
        "INSERT INTO pages (channel_id, platform, name)
         SELECT c, 'zalo_oa', c FROM UNNEST($1::text[]) AS c
         ON CONFLICT (channel_id) DO NOTHING",
        configured,
    )
    .execute(pool)
    .await?;
    let pages = sqlx::query_as!(
        PageDto,
        r#"SELECT p.channel_id AS id, p.platform, p.name, p.avatar_url,
                  EXISTS (SELECT 1 FROM staff_pages s WHERE s.staff_id = $1 AND s.channel_id = p.channel_id)
                      AS "selected!"
           FROM pages p
           WHERE p.channel_id = ANY($2)
           ORDER BY lower(p.name), p.channel_id"#,
        staff_id,
        configured,
    )
    .fetch_all(pool)
    .await?;
    Ok(PagesDto { pages })
}

/// `staff_id` works on `channels` from now on, and on no other page. The caller checks they are connected pages
/// (and that there is at least one).
pub async fn select(pool: &PgPool, staff_id: i64, channels: &[String]) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "INSERT INTO pages (channel_id, platform, name)
         SELECT c, 'zalo_oa', c FROM UNNEST($1::text[]) AS c
         ON CONFLICT (channel_id) DO NOTHING",
        channels,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM staff_pages WHERE staff_id = $1 AND NOT (channel_id = ANY($2))",
        staff_id,
        channels,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO staff_pages (staff_id, channel_id)
         SELECT $1, c FROM UNNEST($2::text[]) AS c
         ON CONFLICT DO NOTHING",
        staff_id,
        channels,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}
