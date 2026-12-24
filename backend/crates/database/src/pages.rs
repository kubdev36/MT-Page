//! Chọn các pages cần quản lý (as in Vpage): the connected pages, and the ones each person works on. The inbox, the
//! reports and the settings of the web show the chosen ones. Which pages a person may work on at all (Phân quyền
//! page) is `staff::Staff::pages`: the API passes only those here.

use chrono::{DateTime, Utc};
use contracts::{PageDto, PagesDto};
use sqlx::{PgPool, Postgres, Transaction};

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
    /// The last webhook event of the page, noted at most once a minute.
    pub last_event_at: Option<DateTime<Utc>>,
    /// When the worker renews its token next; `None`: it cannot.
    pub refresh_at: Option<DateTime<Utc>>,
}

/// Every page that has a row, connected or not, by name.
pub async fn all(pool: &PgPool) -> Result<Vec<PageRow>, sqlx::Error> {
    sqlx::query_as!(
        PageRow,
        r#"SELECT channel_id, platform, name, source, external_id, status, status_detail, status_checked_at,
                  credentials IS NOT NULL AS "has_credentials!", credentials_expires_at, last_event_at,
                  refresh_at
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

/// A page as the worker's sender needs it (ADR-030). `credentials` are still sealed.
#[derive(Clone, PartialEq)]
pub struct SendingPage {
    pub channel_id: String,
    pub platform: String,
    pub source: String,
    pub status: String,
    pub credentials: Option<Vec<u8>>,
}

/// Every page that has a row, for the sender to choose how each page's replies go out.
pub async fn for_sending(pool: &PgPool) -> Result<Vec<SendingPage>, sqlx::Error> {
    sqlx::query_as!(
        SendingPage,
        "SELECT channel_id, platform, source, status, credentials FROM pages ORDER BY channel_id"
    )
    .fetch_all(pool)
    .await
}

/// `active` or `token_invalid`, with what the platform said. `false` = no such page, or already in that status.
pub async fn set_status(
    pool: &PgPool,
    channel_id: &str,
    status: &str,
    detail: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        // A token the platform no longer takes is renewed at once, if it can be.
        "UPDATE pages SET status = $2, status_detail = $3, status_checked_at = now(),
             refresh_at = CASE WHEN $2 = 'token_invalid' AND refresh_at IS NOT NULL THEN now() ELSE refresh_at END
         WHERE channel_id = $1 AND status <> 'disconnected' AND status <> $2",
        channel_id,
        status,
        detail,
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

pub struct ConnectPage<'a> {
    pub channel_id: &'a str,
    pub platform: &'a str,
    pub external_id: &'a str,
    /// `None`: the page keeps its name; a new one is named by its channel id.
    pub name: Option<&'a str>,
    /// Sealed with CHANNEL_SECRET_KEY for `channel_id`.
    pub credentials: &'a [u8],
    /// With a refresh token: the worker renews the access token at once, which also tells when it expires.
    pub renewable: bool,
}

pub enum Connect {
    Done,
    /// The platform's page is already connected under another channel id.
    TakenBy(String),
}

/// Connects a page, or connects it again with new credentials: a page of the configuration becomes a connected one.
/// The page is `active` again until the platform says otherwise.
pub async fn connect(pool: &PgPool, page: &ConnectPage<'_>) -> Result<Connect, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let other = sqlx::query_scalar!(
        "SELECT channel_id FROM pages WHERE platform = $1 AND external_id = $2 AND channel_id <> $3",
        page.platform,
        page.external_id,
        page.channel_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(other) = other {
        return Ok(Connect::TakenBy(other));
    }
    sqlx::query!(
        "INSERT INTO pages (channel_id, platform, name, source, external_id, status, status_detail, status_checked_at,
                            credentials, credentials_expires_at, refresh_at)
         VALUES ($1, $2, COALESCE($3, $1), 'connected', $4, 'active', NULL, now(), $5, NULL,
                 CASE WHEN $6 THEN now() END)
         ON CONFLICT (channel_id) DO UPDATE SET
             platform = EXCLUDED.platform, name = COALESCE($3, pages.name), source = 'connected',
             external_id = EXCLUDED.external_id, status = 'active', status_detail = NULL, status_checked_at = now(),
             credentials = EXCLUDED.credentials, credentials_expires_at = NULL, refresh_at = EXCLUDED.refresh_at",
        page.channel_id,
        page.platform,
        page.name,
        page.external_id,
        page.credentials,
        page.renewable,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Connect::Done)
}

/// A connected page is taken off: its credentials are dropped, its conversations stay. `false` = no connected page.
pub async fn disconnect(pool: &PgPool, channel_id: &str) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "UPDATE pages SET status = 'disconnected', status_detail = NULL, status_checked_at = now(), credentials = NULL,
             credentials_expires_at = NULL, refresh_at = NULL
         WHERE channel_id = $1 AND source = 'connected' AND status <> 'disconnected'",
        channel_id,
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

/// A page whose access token is due for renewal, locked for the transaction: a refresh token works once, so two
/// workers must never renew the same page.
pub struct DueRenewal {
    pub channel_id: String,
    pub platform: String,
    pub credentials: Vec<u8>,
}

/// The next page due, of a platform, skipping those another worker is renewing. Keep the transaction open while
/// renewing, then end it with [`renewed`], [`renew_later`] or [`renewal_refused`].
pub async fn next_renewal(
    tx: &mut Transaction<'_, Postgres>,
    platform: &str,
) -> Result<Option<DueRenewal>, sqlx::Error> {
    sqlx::query_as!(
        DueRenewal,
        r#"SELECT channel_id, platform, credentials AS "credentials!" FROM pages
           WHERE platform = $1 AND refresh_at <= now() AND source = 'connected' AND status <> 'disconnected'
             AND credentials IS NOT NULL
           ORDER BY refresh_at
           LIMIT 1
           FOR UPDATE SKIP LOCKED"#,
        platform,
    )
    .fetch_optional(&mut **tx)
    .await
}

/// New credentials, sealed: the page works again, and is renewed next at `next`.
pub async fn renewed(
    tx: &mut Transaction<'_, Postgres>,
    channel_id: &str,
    credentials: &[u8],
    expires_at: DateTime<Utc>,
    next: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE pages SET credentials = $2, credentials_expires_at = $3, refresh_at = $4, status = 'active',
             status_detail = NULL, status_checked_at = now()
         WHERE channel_id = $1",
        channel_id,
        credentials,
        expires_at,
        next,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Not renewed this time (the platform did not answer): tried again at `at`.
pub async fn renew_later(
    tx: &mut Transaction<'_, Postgres>,
    channel_id: &str,
    at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query!("UPDATE pages SET refresh_at = $2 WHERE channel_id = $1", channel_id, at)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The platform refused the refresh token: the page must be connected again. `reason` is for the agent.
pub async fn renewal_refused(
    tx: &mut Transaction<'_, Postgres>,
    channel_id: &str,
    reason: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE pages SET refresh_at = NULL, status = 'token_invalid', status_detail = $2, status_checked_at = now()
         WHERE channel_id = $1",
        channel_id,
        reason,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A connected page as the webhooks find it: by the platform's id of it.
#[derive(Debug, Clone, PartialEq)]
pub struct InboundPage {
    pub platform: String,
    pub external_id: String,
    pub channel_id: String,
}

/// The connected pages that take events: every one but the disconnected.
pub async fn inbound(pool: &PgPool) -> Result<Vec<InboundPage>, sqlx::Error> {
    sqlx::query_as!(
        InboundPage,
        r#"SELECT platform, external_id AS "external_id!", channel_id FROM pages
           WHERE source = 'connected' AND status <> 'disconnected' AND external_id IS NOT NULL
           ORDER BY channel_id"#
    )
    .fetch_all(pool)
    .await
}

/// The platform sent an event for these pages.
pub async fn events_seen(pool: &PgPool, channels: &[String]) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE pages SET last_event_at = now() WHERE channel_id = ANY($1)",
        channels
    )
    .execute(pool)
    .await?;
    Ok(())
}
