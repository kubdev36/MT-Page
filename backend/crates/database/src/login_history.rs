//! Cài đặt > Lịch sử đăng nhập/đăng xuất: the sign-ins, sign-outs and refused sign-ins of `login_events`, kept
//! [`crate::staff::LOGIN_EVENTS_KEEP_DAYS`] days.

use chrono::{DateTime, Utc};
use contracts::{LoginEventDto, LoginHistoryDto};
use sqlx::PgPool;

/// "Xem lịch sử đăng nhập/đăng xuất" (Phân quyền).
pub const RIGHT: &str = "settings.login_history";

/// "Loại log".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Login,
    Logout,
    /// Wrong password or no such account, account locked, outside its hours.
    Refused,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "login" => Some(Self::Login),
            "logout" => Some(Self::Logout),
            "refused" => Some(Self::Refused),
            _ => None,
        }
    }

    /// The `login_events.result` values of this kind.
    fn results(self) -> &'static [&'static str] {
        match self {
            Self::Login => &["ok"],
            Self::Logout => &["logout"],
            Self::Refused => &["wrong", "locked", "hours"],
        }
    }
}

/// The events in `[from, to)`, newest first: `limit` of them after skipping `offset`, and how many there are in all.
/// `kind` None: every kind shown ("throttled" is never recorded).
pub async fn list(
    pool: &PgPool,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    kind: Option<Kind>,
    offset: i64,
    limit: i64,
) -> Result<LoginHistoryDto, sqlx::Error> {
    let results: Vec<String> = kind
        .map_or(&["ok", "logout", "wrong", "locked", "hours"][..], Kind::results)
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM login_events
           WHERE created_at >= $1 AND created_at < $2 AND result = ANY($3)"#,
        from,
        to,
        &results,
    )
    .fetch_one(pool)
    .await?;
    let items = sqlx::query_as!(
        LoginEventDto,
        r#"SELECT e.id, e.result, e.username, st.display_name AS "display_name?", e.ip, e.user_agent,
                  e.created_at AS at
           -- Wrong passwords recorded before they carried the account: found by the name typed.
           FROM login_events e
           LEFT JOIN staff st ON st.id = e.staff_id OR (e.staff_id IS NULL AND st.username = e.username)
           WHERE e.created_at >= $1 AND e.created_at < $2 AND e.result = ANY($3)
           ORDER BY e.created_at DESC, e.id DESC
           OFFSET $4 LIMIT $5"#,
        from,
        to,
        &results,
        offset,
        limit,
    )
    .fetch_all(pool)
    .await?;
    Ok(LoginHistoryDto { total, items })
}
