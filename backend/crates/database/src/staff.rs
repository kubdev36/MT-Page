//! Staff accounts and their sessions (ADR-027). Passwords are hashed by the caller; tokens arrive here as SHA-256.

use chrono::{DateTime, Utc};
use sqlx::PgPool;

/// A session is dropped after this long without a request...
pub const SESSION_IDLE_HOURS: i32 = 12;
/// ...and after this long in any case.
pub const SESSION_MAX_DAYS: i32 = 7;

#[derive(Debug, Clone)]
pub struct Staff {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    /// Keys of database::permission_groups::RIGHTS this account has.
    pub rights: Vec<String>,
    /// Phân quyền page: the pages this account may work on. None = every connected page (a director, or an account
    /// given all of them).
    pub pages: Option<Vec<String>>,
}

impl Staff {
    pub fn can(&self, right: &str) -> bool {
        self.rights.iter().any(|r| r == right)
    }

    /// The connected pages (`connected`, in their order) this account may work on.
    pub fn allowed_pages(&self, connected: &[String]) -> Vec<String> {
        match &self.pages {
            None => connected.to_vec(),
            Some(mine) => connected.iter().filter(|c| mine.contains(c)).cloned().collect(),
        }
    }
}

/// What an account may do, from the kind of its permission group: 'director' manages staff, anything else
/// ('agent' and the groups the director makes) does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// "Giám đốc doanh nghiệp": manages staff.
    Director,
    /// "Nhân viên trực page".
    Agent,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Director => "director",
            Role::Agent => "agent",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "director" => Some(Role::Director),
            "agent" | "custom" => Some(Role::Agent),
            _ => None,
        }
    }
}

pub struct Credentials {
    pub id: i64,
    pub display_name: String,
    pub role: String,
    pub password_hash: Option<String>,
    pub locked: bool,
    /// Inside the allowed login hours now (always for a director or without a limit).
    pub in_hours: bool,
    pub login_from: i16,
    pub login_to: i16,
}

/// `username` already lowercased.
pub async fn credentials(pool: &PgPool, username: &str) -> Result<Option<Credentials>, sqlx::Error> {
    sqlx::query_as!(
        Credentials,
        r#"SELECT s.id, s.display_name, g.kind AS role, s.password_hash, s.locked_at IS NOT NULL AS "locked!",
                  staff_in_hours(g.kind, s.login_hours, s.login_from, s.login_to) AS "in_hours!", s.login_from, s.login_to
           FROM staff s JOIN permission_groups g ON g.id = s.group_id WHERE s.username = $1"#,
        username,
    )
    .fetch_optional(pool)
    .await
}

/// Wrong passwords of the last few minutes. The counts with an address are 0 when it is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failures {
    /// For this username, from any address.
    pub by_user: i64,
    /// For this username from this address.
    pub by_user_and_ip: i64,
    /// From this address, for any username.
    pub by_ip: i64,
}

/// Failed attempts in the last `minutes`: see [`Failures`].
pub async fn recent_failures(
    pool: &PgPool,
    username: &str,
    ip: Option<&str>,
    minutes: i32,
) -> Result<Failures, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT
             count(*) FILTER (WHERE username = $1) AS "by_user!",
             count(*) FILTER (WHERE username = $1 AND ip = $2) AS "by_user_and_ip!",
             count(*) FILTER (WHERE ip = $2) AS "by_ip!"
           FROM login_events
           WHERE result = 'wrong' AND created_at > now() - make_interval(mins => $3)
             AND (username = $1 OR ip = $2)"#,
        username,
        ip,
        minutes,
    )
    .fetch_one(pool)
    .await?;
    Ok(Failures {
        by_user: row.by_user,
        by_user_and_ip: row.by_user_and_ip,
        by_ip: row.by_ip,
    })
}

/// `ip` None: not known (through a proxy that is not trusted). `user_agent`: the browser's, at most 300 characters.
pub async fn record_login(
    pool: &PgPool,
    username: &str,
    staff_id: Option<i64>,
    ip: Option<&str>,
    user_agent: Option<&str>,
    result: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO login_events (username, staff_id, ip, user_agent, result) VALUES ($1, $2, $3, $4, $5)",
        username,
        staff_id,
        ip,
        user_agent,
        result,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Also clears the sessions that ran out, of anyone.
pub async fn create_session(
    pool: &PgPool,
    staff_id: i64,
    token_hash: &[u8],
    ip: Option<&str>,
    user_agent: Option<&str>,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "DELETE FROM staff_sessions WHERE expires_at < now() OR last_seen_at < now() - make_interval(hours => $1)",
        SESSION_IDLE_HOURS,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO staff_sessions (token_hash, staff_id, expires_at, ip, user_agent)
         VALUES ($1, $2, now() + make_interval(days => $3), $4, $5)",
        token_hash,
        staff_id,
        SESSION_MAX_DAYS,
        ip,
        user_agent,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("UPDATE staff SET last_seen_at = now() WHERE id = $1", staff_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Login attempts are kept this long, for looking into who tried what (Cài đặt > Lịch sử đăng nhập/đăng xuất).
pub const LOGIN_EVENTS_KEEP_DAYS: i32 = 90;

/// One batch of attempts older than [`LOGIN_EVENTS_KEEP_DAYS`]; the caller repeats while a full batch went.
pub async fn delete_old_login_events(pool: &PgPool, limit: i64) -> Result<u64, sqlx::Error> {
    // By id: it grows with created_at and has an index.
    Ok(sqlx::query!(
        "DELETE FROM login_events WHERE id IN (
           SELECT id FROM login_events WHERE created_at < now() - make_interval(days => $1) ORDER BY id LIMIT $2)",
        LOGIN_EVENTS_KEEP_DAYS,
        limit,
    )
    .execute(pool)
    .await?
    .rows_affected())
}

/// Sessions that ran out. Logins clear them too, but there may be no login for a long time.
pub async fn delete_ended_sessions(pool: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM staff_sessions WHERE expires_at < now() OR last_seen_at < now() - make_interval(hours => $1)",
        SESSION_IDLE_HOURS,
    )
    .execute(pool)
    .await?
    .rows_affected())
}

pub struct Session {
    pub staff: Staff,
    pub last_seen_at: DateTime<Utc>,
}

/// None: unknown, run out, the account is locked, or outside its login hours.
pub async fn session(pool: &PgPool, token_hash: &[u8]) -> Result<Option<Session>, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT st.id, st.username, st.display_name, g.kind AS role, s.last_seen_at,
                ARRAY(SELECT r."right" FROM permission_group_rights r WHERE r.group_id = g.id) AS "rights!",
                CASE WHEN g.kind = 'director' OR st.all_pages THEN NULL
                     ELSE ARRAY(SELECT a.channel_id FROM staff_page_access a WHERE a.staff_id = st.id) END AS pages
         FROM staff_sessions s JOIN staff st ON st.id = s.staff_id JOIN permission_groups g ON g.id = st.group_id
         WHERE s.token_hash = $1 AND s.expires_at > now()
           AND s.last_seen_at > now() - make_interval(hours => $2) AND st.locked_at IS NULL
           AND staff_in_hours(g.kind, st.login_hours, st.login_from, st.login_to)"#,
        token_hash,
        SESSION_IDLE_HOURS,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| Session {
        staff: Staff {
            id: r.id,
            username: r.username,
            display_name: r.display_name,
            role: Role::parse(&r.role).unwrap_or(Role::Agent),
            rights: crate::permission_groups::rights_of(&r.role, r.rights),
            pages: r.pages,
        },
        last_seen_at: r.last_seen_at,
    }))
}

/// Keeps the session alive; the caller does it at most once a minute.
pub async fn touch(pool: &PgPool, token_hash: &[u8], staff_id: i64) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query!(
        "UPDATE staff_sessions SET last_seen_at = now() WHERE token_hash = $1",
        token_hash
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("UPDATE staff SET last_seen_at = now() WHERE id = $1", staff_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// The staff member (id, username) whose session it was, if there was one. Also a session that ran out.
pub async fn end_session(pool: &PgPool, token_hash: &[u8]) -> Result<Option<(i64, String)>, sqlx::Error> {
    let row = sqlx::query!(
        "WITH gone AS (DELETE FROM staff_sessions WHERE token_hash = $1 RETURNING staff_id)
         SELECT st.id, st.username FROM gone JOIN staff st ON st.id = gone.staff_id",
        token_hash,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| (r.id, r.username)))
}

pub enum AddStaff {
    Added(i64),
    UsernameTaken,
    /// No such group, or it is stopped.
    NoGroup,
}

/// The group a new or moved account goes to.
#[derive(Debug, Clone, Copy)]
pub enum GroupRef {
    /// The built-in group of this kind.
    BuiltIn(Role),
    Id(i64),
}

impl GroupRef {
    fn parts(self) -> (Option<i64>, Option<&'static str>) {
        match self {
            GroupRef::BuiltIn(r) => (None, Some(r.as_str())),
            GroupRef::Id(id) => (Some(id), None),
        }
    }
}

pub async fn add(
    pool: &PgPool,
    username: &str,
    display_name: &str,
    password_hash: &str,
    group: GroupRef,
) -> Result<AddStaff, sqlx::Error> {
    add_on_pages(pool, username, display_name, password_hash, group, None).await
}

/// [`add`], working only on `pages` when given (instead of every page): both or neither, so an account never
/// exists for a moment with more pages than asked.
pub async fn add_on_pages(
    pool: &PgPool,
    username: &str,
    display_name: &str,
    password_hash: &str,
    group: GroupRef,
    pages: Option<&[String]>,
) -> Result<AddStaff, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let (gid, kind) = group.parts();
    let Some(group_id) = sqlx::query_scalar!(
        "SELECT id FROM permission_groups WHERE active AND (id = $1 OR kind = $2)",
        gid,
        kind,
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(AddStaff::NoGroup);
    };
    let id = sqlx::query_scalar!(
        "INSERT INTO staff (username, display_name, password_hash, group_id) VALUES ($1, $2, $3, $4)
         ON CONFLICT (username) DO NOTHING RETURNING id",
        username,
        display_name,
        password_hash,
        group_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = id else {
        return Ok(AddStaff::UsernameTaken);
    };
    if let Some(pages) = pages {
        write_pages(&mut tx, id, false, pages).await?;
    }
    tx.commit().await?;
    Ok(AddStaff::Added(id))
}

/// Signs the person out everywhere. `false` = no such account.
pub async fn set_password(pool: &PgPool, username: &str, password_hash: &str) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar!(
        "UPDATE staff SET password_hash = $2 WHERE username = $1 RETURNING id",
        username,
        password_hash
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = id {
        sqlx::query!("DELETE FROM staff_sessions WHERE staff_id = $1", id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(id.is_some())
}

/// Locking signs the person out everywhere. `None` = no such account.
pub async fn set_locked(pool: &PgPool, username: &str, locked: bool) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar!(
        "UPDATE staff SET locked_at = CASE WHEN $2 THEN coalesce(locked_at, now()) END WHERE username = $1 RETURNING id",
        username,
        locked,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let (Some(id), true) = (id, locked) {
        sqlx::query!("DELETE FROM staff_sessions WHERE staff_id = $1", id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(id)
}

pub struct StaffRow {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// The kind of its group: 'director', 'agent' or 'custom'.
    pub role: String,
    pub group_id: i64,
    pub group_name: String,
    pub locked: bool,
    /// Last request with a session (written at most once a minute).
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Last successful login still in login_events (kept LOGIN_EVENTS_KEEP_DAYS days).
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub login_hours: bool,
    pub login_from: i16,
    pub login_to: i16,
    /// Phân quyền page: every connected page (a director always), or only `pages`.
    pub all_pages: bool,
    pub pages: Vec<String>,
}

pub async fn list(pool: &PgPool) -> Result<Vec<StaffRow>, sqlx::Error> {
    sqlx::query_as!(
        StaffRow,
        r#"SELECT st.id, st.username, st.display_name, g.kind AS role, st.group_id, g.name AS group_name, st.locked_at IS NOT NULL AS "locked!", st.last_seen_at,
                  (SELECT max(e.created_at) FROM login_events e WHERE e.staff_id = st.id AND e.result = 'ok') AS last_login_at,
                  st.created_at, st.login_hours, st.login_from, st.login_to,
                  st.all_pages OR g.kind = 'director' AS "all_pages!",
                  ARRAY(SELECT a.channel_id FROM staff_page_access a WHERE a.staff_id = st.id ORDER BY a.channel_id) AS "pages!"
           FROM staff st JOIN permission_groups g ON g.id = st.group_id ORDER BY st.created_at, st.id"#
    )
    .fetch_all(pool)
    .await
}

/// What Cài đặt › Nhân viên changes in one account; `None` = left as it is.
#[derive(Default)]
pub struct StaffChange<'a> {
    pub group_id: Option<i64>,
    pub display_name: Option<&'a str>,
    /// Enabled, from, to: minutes after midnight, Vietnam time; `from` differs from `to` (the caller checks).
    pub login_hours: Option<(bool, i16, i16)>,
    /// Every connected page, or only these (the caller checks they are connected pages); see [`set_pages`].
    pub pages: Option<(bool, &'a [String])>,
    /// Locking signs the person out everywhere.
    pub locked: Option<bool>,
}

pub enum StaffUpdate {
    Done,
    NoAccount,
    /// No such group, or it is stopped.
    NoGroup,
    /// It would leave no director who can sign in: no one could give the rights back but the command line.
    LastDirector,
}

/// Every part of `change` or none: a failure halfway does not leave half a change.
pub async fn update(pool: &PgPool, username: &str, change: &StaffChange<'_>) -> Result<StaffUpdate, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_directors(&mut tx).await?;
    let Some(id) = sqlx::query_scalar!("SELECT id FROM staff WHERE username = $1 FOR UPDATE", username)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(StaffUpdate::NoAccount);
    };
    if let Some(group_id) = change.group_id {
        let n = sqlx::query!(
            "UPDATE staff SET group_id = g.id FROM permission_groups g WHERE staff.id = $1 AND g.id = $2 AND g.active",
            id,
            group_id,
        )
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Ok(StaffUpdate::NoGroup);
        }
    }
    if let Some(name) = change.display_name {
        sqlx::query!("UPDATE staff SET display_name = $2 WHERE id = $1", id, name)
            .execute(&mut *tx)
            .await?;
    }
    if let Some((enabled, from, to)) = change.login_hours {
        sqlx::query!(
            "UPDATE staff SET login_hours = $2, login_from = $3, login_to = $4 WHERE id = $1",
            id,
            enabled,
            from,
            to,
        )
        .execute(&mut *tx)
        .await?;
    }
    if let Some((all, channels)) = change.pages {
        write_pages(&mut tx, id, all, channels).await?;
    }
    if let Some(locked) = change.locked {
        sqlx::query!(
            "UPDATE staff SET locked_at = CASE WHEN $2 THEN coalesce(locked_at, now()) END WHERE id = $1",
            id,
            locked,
        )
        .execute(&mut *tx)
        .await?;
        if locked {
            sqlx::query!("DELETE FROM staff_sessions WHERE staff_id = $1", id)
                .execute(&mut *tx)
                .await?;
        }
    }
    if !director_left(&mut tx).await? {
        return Ok(StaffUpdate::LastDirector);
    }
    tx.commit().await?;
    Ok(StaffUpdate::Done)
}

/// The directors who can sign in, locked in id order before any account is changed: two directors taking each
/// other's rights at the same moment then go one after the other, and the second sees the first one gone.
async fn lock_directors(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "SELECT s.id FROM staff s JOIN permission_groups g ON g.id = s.group_id
         WHERE g.kind = 'director' AND s.locked_at IS NULL ORDER BY s.id FOR UPDATE OF s"
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(())
}

async fn director_left(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM staff s JOIN permission_groups g ON g.id = s.group_id
                          WHERE g.kind = 'director' AND s.locked_at IS NULL) AS "left!""#
    )
    .fetch_one(&mut **tx)
    .await
}

pub enum SetGroup {
    Done,
    NoAccount,
    /// No such group, or it is stopped.
    NoGroup,
}

pub async fn set_group(pool: &PgPool, username: &str, group: GroupRef) -> Result<SetGroup, sqlx::Error> {
    let (gid, kind) = group.parts();
    let row = sqlx::query!(
        r#"SELECT (SELECT id FROM staff WHERE username = $1) AS staff_id,
                  (SELECT id FROM permission_groups WHERE active AND (id = $2 OR kind = $3)) AS group_id"#,
        username,
        gid,
        kind,
    )
    .fetch_one(pool)
    .await?;
    let (Some(staff_id), Some(group_id)) = (row.staff_id, row.group_id) else {
        return Ok(if row.staff_id.is_none() {
            SetGroup::NoAccount
        } else {
            SetGroup::NoGroup
        });
    };
    sqlx::query!("UPDATE staff SET group_id = $2 WHERE id = $1", staff_id, group_id)
        .execute(pool)
        .await?;
    Ok(SetGroup::Done)
}

/// Phân quyền page: every connected page (`all`), or only `channels` (the caller checks they are connected pages).
/// The pages it chose to work on (Chọn các pages cần quản lý) stay; those it may no longer work on are left out of
/// its list, so with none left it is asked to choose again. `false` = no such account.
pub async fn set_pages(pool: &PgPool, username: &str, all: bool, channels: &[String]) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(id) = sqlx::query_scalar!(
        "UPDATE staff SET all_pages = $2 WHERE username = $1 RETURNING id",
        username,
        all
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    write_pages(&mut tx, id, all, channels).await?;
    tx.commit().await?;
    Ok(true)
}

/// The pages of account `id`: every one (`all`), or `channels` and no other.
async fn write_pages(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: i64,
    all: bool,
    channels: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query!("UPDATE staff SET all_pages = $2 WHERE id = $1", id, all)
        .execute(&mut **tx)
        .await?;
    let kept: &[String] = if all { &[] } else { channels };
    sqlx::query!(
        "INSERT INTO pages (channel_id, platform, name)
         SELECT c, 'zalo_oa', c FROM UNNEST($1::text[]) AS c
         ON CONFLICT (channel_id) DO NOTHING",
        kept,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "DELETE FROM staff_page_access WHERE staff_id = $1 AND NOT (channel_id = ANY($2))",
        id,
        kept
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "INSERT INTO staff_page_access (staff_id, channel_id) SELECT $1, c FROM UNNEST($2::text[]) AS c ON CONFLICT DO NOTHING",
        id,
        kept,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Its sessions go with it; its login attempts stay, without the link. Not the last director who can sign in
/// ([`StaffUpdate::LastDirector`]).
pub async fn delete(pool: &PgPool, username: &str) -> Result<StaffUpdate, sqlx::Error> {
    let mut tx = pool.begin().await?;
    lock_directors(&mut tx).await?;
    let n = sqlx::query!("DELETE FROM staff WHERE username = $1", username)
        .execute(&mut *tx)
        .await?;
    if n.rows_affected() == 0 {
        return Ok(StaffUpdate::NoAccount);
    }
    if !director_left(&mut tx).await? {
        return Ok(StaffUpdate::LastDirector);
    }
    tx.commit().await?;
    Ok(StaffUpdate::Done)
}

/// What this account may do now (for the login answer; a session gets it from [`session`]).
pub async fn rights(pool: &PgPool, staff_id: i64) -> Result<Vec<String>, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT g.kind, ARRAY(SELECT r."right" FROM permission_group_rights r WHERE r.group_id = g.id) AS "rights!"
           FROM staff s JOIN permission_groups g ON g.id = s.group_id WHERE s.id = $1"#,
        staff_id,
    )
    .fetch_optional(pool)
    .await?;
    Ok(row
        .map(|r| crate::permission_groups::rights_of(&r.kind, r.rights))
        .unwrap_or_default())
}
