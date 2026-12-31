//! Chọn các pages cần quản lý (as in Vpage): the connected pages, and the ones each person works on. The inbox, the
//! reports and the settings of the web show the chosen ones. Which pages a person may work on at all (Phân quyền
//! page) is `staff::Staff::pages`: the API passes only those here.

use chrono::{DateTime, Utc};
use contracts::{ConnectionDto, PageDto, PagesDto};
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
        r#"SELECT p.channel_id AS id, p.platform, p.name, p.external_id, p.avatar_url, p.status,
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

/// `active` or `token_invalid`, with what the platform said. `false` = no such page, or already in that status, or
/// `active` for a page whose refresh token was refused: its access token still works for a while, but it must be
/// connected again before that ends, so the warning stays.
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
         WHERE channel_id = $1 AND status <> 'disconnected' AND status <> $2
           AND NOT ($2 = 'active' AND refresh_refused_at IS NOT NULL)",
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
    /// The platform's picture of the page; `None`: it keeps the one it had.
    pub avatar_url: Option<&'a str>,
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
    // Two connections of the same OA finishing together: the second waits here, then finds it taken, instead of
    // both passing the check and the second failing on uq_pages_external (a server error for the director).
    sqlx::query_scalar!(
        r#"SELECT 1 AS "locked!" FROM (SELECT pg_advisory_xact_lock(hashtextextended('pages.external:' || $1 || ':' || $2, 0))) l"#,
        page.platform,
        page.external_id,
    )
    .fetch_one(&mut *tx)
    .await?;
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
        "INSERT INTO pages (channel_id, platform, name, avatar_url, source, external_id, status, status_detail, status_checked_at,
                            credentials, credentials_expires_at, refresh_at)
         VALUES ($1, $2, COALESCE($3, $1), $7, 'connected', $4, 'active', NULL, now(), $5, NULL,
                 CASE WHEN $6 THEN now() END)
         ON CONFLICT (channel_id) DO UPDATE SET
             platform = EXCLUDED.platform, name = COALESCE($3, pages.name), avatar_url = COALESCE($7, pages.avatar_url),
             source = 'connected',
             external_id = EXCLUDED.external_id, status = 'active', status_detail = NULL, status_checked_at = now(),
             credentials = EXCLUDED.credentials, credentials_expires_at = NULL, refresh_at = EXCLUDED.refresh_at,
             renewing_until = NULL, refresh_refused_at = NULL",
        page.channel_id,
        page.platform,
        page.name,
        page.external_id,
        page.credentials,
        page.renewable,
        page.avatar_url,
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

/// A page whose access token is due for renewal, taken by one worker: a refresh token works once, so two workers
/// must never renew the same page. `credentials` are those it was taken with: what is written after the platform
/// answers applies only if they are still the page's (it was not connected again meanwhile).
pub struct DueRenewal {
    pub channel_id: String,
    pub platform: String,
    pub credentials: Vec<u8>,
}

/// The next page due, of a platform, taken until `lease` from now. No lock is held while the platform is asked:
/// other workers skip the page until it is renewed or the lease has passed (this worker died meanwhile).
pub async fn take_renewal(
    pool: &PgPool,
    platform: &str,
    lease: std::time::Duration,
) -> Result<Option<DueRenewal>, sqlx::Error> {
    sqlx::query_as!(
        DueRenewal,
        r#"UPDATE pages p SET renewing_until = now() + make_interval(secs => $2)
           FROM (SELECT channel_id FROM pages
                 WHERE platform = $1 AND refresh_at <= now() AND source = 'connected' AND status <> 'disconnected'
                   AND credentials IS NOT NULL AND (renewing_until IS NULL OR renewing_until <= now())
                 ORDER BY refresh_at
                 LIMIT 1
                 FOR UPDATE SKIP LOCKED) due
           WHERE p.channel_id = due.channel_id
           RETURNING p.channel_id, p.platform, p.credentials AS "credentials!""#,
        platform,
        lease.as_secs_f64(),
    )
    .fetch_optional(pool)
    .await
}

/// New credentials, sealed: the page works again, and is renewed next at `next`. `false`: the page was connected
/// again (or disconnected) meanwhile, its new connection stays.
pub async fn renewed(
    pool: &PgPool,
    taken: &DueRenewal,
    credentials: &[u8],
    expires_at: DateTime<Utc>,
    next: DateTime<Utc>,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "UPDATE pages SET credentials = $3, credentials_expires_at = $4, refresh_at = $5, renewing_until = NULL,
             status = 'active', status_detail = NULL, status_checked_at = now()
         WHERE channel_id = $1 AND credentials = $2 AND status <> 'disconnected'",
        taken.channel_id,
        taken.credentials,
        credentials,
        expires_at,
        next,
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

/// Not renewed this time (the platform did not answer): tried again at `at`.
pub async fn renew_later(pool: &PgPool, taken: &DueRenewal, at: DateTime<Utc>) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "UPDATE pages SET refresh_at = $3, renewing_until = NULL WHERE channel_id = $1 AND credentials = $2",
        taken.channel_id,
        taken.credentials,
        at,
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

/// The platform refused the refresh token: the page must be connected again. `reason` is for the agent.
pub async fn renewal_refused(pool: &PgPool, taken: &DueRenewal, reason: &str) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query!(
        "UPDATE pages SET refresh_at = NULL, renewing_until = NULL, status = 'token_invalid', status_detail = $3,
             status_checked_at = now(), refresh_refused_at = now()
         WHERE channel_id = $1 AND credentials = $2 AND status <> 'disconnected'",
        taken.channel_id,
        taken.credentials,
        reason,
    )
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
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

/// The pages as a director manages them (Cài đặt > Danh sách pages): every page of the configuration MOCK_CHANNELS
/// (`configured`) still names, and every page ever connected from the app, the disconnected ones too (they can be
/// connected again). Never the credentials themselves.
pub async fn for_directors(pool: &PgPool, configured: &[String]) -> Result<Vec<ConnectionDto>, sqlx::Error> {
    sqlx::query_as!(
        ConnectionDto,
        r#"SELECT channel_id AS id, platform, name, avatar_url, source, external_id, status, status_detail,
                  status_checked_at, credentials_expires_at, last_event_at, refresh_at IS NOT NULL AS "renewed!"
           FROM pages
           WHERE (source = 'config' AND channel_id = ANY($1)) OR source = 'connected'
           ORDER BY status = 'disconnected', lower(name), channel_id"#,
        configured,
    )
    .fetch_all(pool)
    .await
}

/// Our channel id of a platform's page, connected (or disconnected) before.
pub async fn channel_of(pool: &PgPool, platform: &str, external_id: &str) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT channel_id FROM pages WHERE platform = $1 AND external_id = $2",
        platform,
        external_id,
    )
    .fetch_optional(pool)
    .await
}

/// The platform's id of a page; `None`: no such page, or one of the configuration (never connected).
pub async fn external_id_of(pool: &PgPool, channel_id: &str) -> Result<Option<Option<String>>, sqlx::Error> {
    sqlx::query_scalar!("SELECT external_id FROM pages WHERE channel_id = $1", channel_id)
        .fetch_optional(pool)
        .await
}

/// Whether the page has any conversation. A page of the configuration has no OA id to check a new connection
/// against: it may take any OA only while nothing of another OA could mix with it.
pub async fn has_conversations(pool: &PgPool, channel_id: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM conversations WHERE channel_id = $1) AS "has!""#,
        channel_id
    )
    .fetch_one(pool)
    .await
}

/// A director opened the platform's consent page.
pub struct Attempt<'a> {
    pub state: &'a str,
    pub platform: &'a str,
    pub staff_id: i64,
    pub verifier: &'a str,
    /// Connecting this page again.
    pub channel_id: Option<&'a str>,
    pub lasts: std::time::Duration,
}

pub async fn start_attempt(pool: &PgPool, a: &Attempt<'_>) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query!("DELETE FROM page_connect_attempts WHERE expires_at <= now()")
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "INSERT INTO page_connect_attempts (state, platform, staff_id, verifier, channel_id, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6))",
        a.state,
        a.platform,
        a.staff_id,
        a.verifier,
        a.channel_id,
        a.lasts.as_secs_f64(),
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// What a code coming back needs: the verifier, and the page connected again.
#[derive(Debug, PartialEq)]
pub struct TakenAttempt {
    pub verifier: String,
    pub channel_id: Option<String>,
}

/// The attempt `state` names, if it is `staff_id`'s, of `platform` and not expired. Taken once: a second use of the
/// same `state` (the page loaded again) finds nothing.
pub async fn take_attempt(
    pool: &PgPool,
    state: &str,
    staff_id: i64,
    platform: &str,
) -> Result<Option<TakenAttempt>, sqlx::Error> {
    sqlx::query_as!(
        TakenAttempt,
        "DELETE FROM page_connect_attempts
         WHERE state = $1 AND staff_id = $2 AND platform = $3 AND expires_at > now()
         RETURNING verifier, channel_id",
        state,
        staff_id,
        platform,
    )
    .fetch_optional(pool)
    .await
}
