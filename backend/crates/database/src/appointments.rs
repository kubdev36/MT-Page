//! Lịch hẹn (nhắc khách). Staff set a time to come back to a customer; the staff chosen ("Người nhận thông báo") are
//! told when it is due. Every change commits together with its event for them; the worker runs [`sweep`] to tell
//! them on time and to make the next occurrence of a repeating one.

use chrono::{DateTime, Days, FixedOffset, Months, NaiveDate, Utc};
use contracts::{AppointmentDto, AppointmentInput, ConversationDto, RealtimeEvent, Repeat};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{assignment::Visibility, labels::insert_event};

/// "Sắp diễn ra": due within this many minutes.
pub const SOON_MINUTES: i64 = 15;

/// The tabs of the Lịch hẹn list, as in Vpage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// "Tất cả", latest reminder first.
    All,
    /// "Sắp diễn ra": not finished, due within [`SOON_MINUTES`]; soonest first.
    Upcoming,
    /// "Hoàn thành".
    Done,
    /// "Quá hạn": not finished and past its time.
    Overdue,
    /// "Đã hủy".
    Cancelled,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "all" => Self::All,
            "upcoming" => Self::Upcoming,
            "done" => Self::Done,
            "overdue" => Self::Overdue,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Upcoming => "upcoming",
            Self::Done => "done",
            Self::Overdue => "overdue",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]  
#[serde(rename_all = "camelCase")]
pub struct TabCounts {
    pub all: i64,
    pub upcoming: i64,
    pub done: i64,
    pub overdue: i64,
    pub cancelled: i64,
}

pub enum Save {
    Saved(Box<AppointmentDto>),
    NotFound,
    /// A recipient is unknown or locked.
    InvalidRecipient,
    /// Only one not finished can be changed: its status now.
    Finished(String),
    /// A new time before the earliest allowed (Vpage: not in the past).
    PastTime,
}

pub enum Finish {
    Finished(Box<AppointmentDto>),
    NotFound,
    /// Finished the other way before: its status now.
    Already(String),
}

/// Recipients are deduplicated and checked here; content and times by the caller.
pub async fn create(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    input: &AppointmentInput,
    staff_id: i64,
) -> Result<Save, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let found = sqlx::query_scalar!(
        "SELECT id FROM conversations WHERE id = $1 AND channel_id = ANY($2)",
        conversation_id,
        channels
    )
    .fetch_optional(&mut *tx)
    .await?;
    if found.is_none() {
        return Ok(Save::NotFound);
    }
    let recipients = dedup(&input.recipient_ids);
    if !recipients_valid(&mut tx, &recipients).await? {
        return Ok(Save::InvalidRecipient);
    }
    let id = sqlx::query_scalar!(
        r#"INSERT INTO appointments (conversation_id, content, remind_at, "repeat", repeat_until, series_anchor, created_by)
           VALUES ($1, $2, $3, $4, $5, $3, $6) RETURNING id"#,
        conversation_id,
        input.content,
        input.remind_at,
        input.repeat.as_str(),
        input.repeat_until,
        staff_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    set_recipients(&mut tx, id, &recipients).await?;
    let audience = audience_of(&mut tx, id, &[]).await?;
    event(&mut tx, id, "created", audience).await?;
    let saved = one(&mut tx, id).await?;
    tx.commit().await?;
    Ok(saved.map_or(Save::NotFound, |a| Save::Saved(Box::new(a))))
}

/// Only one not finished. A new time starts the repeat again from it, and is told again when due.
/// `earliest`: a changed time must not be before it; the time it has may stay, even if past.
pub async fn update(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    id: i64,
    input: &AppointmentInput,
    earliest: DateTime<Utc>,
) -> Result<Save, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(status) = status_for_update(&mut tx, channels, vis, id).await? else {
        return Ok(Save::NotFound);
    };
    if status != "pending" {
        return Ok(Save::Finished(status));
    }
    let time = sqlx::query_scalar!("SELECT remind_at FROM appointments WHERE id = $1", id)
        .fetch_one(&mut *tx)
        .await?;
    if time != input.remind_at && input.remind_at < earliest {
        return Ok(Save::PastTime);
    }
    let recipients = dedup(&input.recipient_ids);
    if !recipients_valid(&mut tx, &recipients).await? {
        return Ok(Save::InvalidRecipient);
    }
    let before = recipients_of(&mut tx, id).await?;
    sqlx::query!(
        r#"UPDATE appointments SET content = $2, remind_at = $3, "repeat" = $4, repeat_until = $5,
               series_anchor = CASE WHEN remind_at = $3 AND "repeat" = $4 THEN series_anchor ELSE $3 END,
               notified_at = CASE WHEN remind_at = $3 THEN notified_at END,
               version = version + 1, updated_at = now()
           WHERE id = $1"#,
        id,
        input.content,
        input.remind_at,
        input.repeat.as_str(),
        input.repeat_until,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM appointment_recipients WHERE appointment_id = $1 AND NOT (staff_id = ANY($2))",
        id,
        &recipients,
    )
    .execute(&mut *tx)
    .await?;
    set_recipients(&mut tx, id, &recipients).await?;
    let audience = audience_of(&mut tx, id, &before).await?;
    event(&mut tx, id, "updated", audience).await?;
    let saved = one(&mut tx, id).await?;
    tx.commit().await?;
    Ok(saved.map_or(Save::NotFound, |a| Save::Saved(Box::new(a))))
}

/// "Hoàn thành" or "Hủy". Doing it again is fine; the other one after it is refused.
pub async fn finish(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    id: i64,
    done: bool,
) -> Result<Finish, sqlx::Error> {
    let staff_id = vis.staff_id;
    let wanted = if done { "done" } else { "cancelled" };
    let mut tx = pool.begin().await?;
    let Some(status) = status_for_update(&mut tx, channels, vis, id).await? else {
        return Ok(Finish::NotFound);
    };
    if status == "pending" {
        sqlx::query!(
            "UPDATE appointments SET status = $2, finished_by = $3, finished_at = now(), version = version + 1,
                 updated_at = now()
             WHERE id = $1",
            id,
            wanted,
            staff_id,
        )
        .execute(&mut *tx)
        .await?;
        let audience = audience_of(&mut tx, id, &[]).await?;
        event(&mut tx, id, wanted, audience).await?;
    } else if status != wanted {
        return Ok(Finish::Already(status));
    }
    let saved = one(&mut tx, id).await?;
    tx.commit().await?;
    Ok(saved.map_or(Finish::NotFound, |a| Finish::Finished(Box::new(a))))
}

/// Every one of a conversation, latest reminder first. Empty when out of scope.
pub async fn of_conversation(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    limit: i64,
) -> Result<Vec<AppointmentDto>, sqlx::Error> {
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT a.id, a.conversation_id, a.content, a.remind_at, a."repeat", a.repeat_until, a.status,
                  a.created_by, cs.display_name AS "created_by_name?", a.created_at,
                  fs.display_name AS "finished_by_name?", a.finished_at,
                  ARRAY(SELECT r.staff_id FROM appointment_recipients r WHERE r.appointment_id = a.id
                        ORDER BY r.staff_id) AS "recipient_ids!"
           FROM appointments a
           JOIN conversations c ON c.id = a.conversation_id
           LEFT JOIN staff cs ON cs.id = a.created_by
           LEFT JOIN staff fs ON fs.id = a.finished_by
           WHERE a.conversation_id = $1 AND c.channel_id = ANY($2)
           ORDER BY a.remind_at DESC, a.id DESC LIMIT $3"#,
        conversation_id,
        channels,
        limit,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// The person's own (made by them, or they are told): one tab of the list, and how many each tab has.
pub async fn mine(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    tab: Tab,
    limit: i64,
) -> Result<(Vec<AppointmentDto>, TabCounts), sqlx::Error> {
    let staff_id = vis.staff_id;
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT a.id, a.conversation_id, a.content, a.remind_at, a."repeat", a.repeat_until, a.status,
                  a.created_by, cs.display_name AS "created_by_name?", a.created_at,
                  fs.display_name AS "finished_by_name?", a.finished_at,
                  ARRAY(SELECT r.staff_id FROM appointment_recipients r WHERE r.appointment_id = a.id
                        ORDER BY r.staff_id) AS "recipient_ids!"
           FROM appointments a
           JOIN conversations c ON c.id = a.conversation_id
           LEFT JOIN staff cs ON cs.id = a.created_by
           LEFT JOIN staff fs ON fs.id = a.finished_by
           WHERE c.channel_id = ANY($2)
             AND (a.created_by = $1
                  OR EXISTS (SELECT 1 FROM appointment_recipients r WHERE r.appointment_id = a.id AND r.staff_id = $1))
             AND CASE $3::text
                   WHEN 'upcoming' THEN a.status = 'pending' AND a.remind_at >= now()
                                        AND a.remind_at < now() + make_interval(mins => $5::int)
                   WHEN 'overdue' THEN a.status = 'pending' AND a.remind_at < now()
                   WHEN 'done' THEN a.status = 'done'
                   WHEN 'cancelled' THEN a.status = 'cancelled'
                   ELSE true
                 END
           ORDER BY CASE WHEN $3::text = 'upcoming' THEN a.remind_at END ASC,
                    a.remind_at DESC, a.id DESC
           LIMIT $4"#,
        staff_id,
        channels,
        tab.as_str(),
        limit,
        SOON_MINUTES as i32,
    )
    .fetch_all(pool)
    .await?;
    let counts = sqlx::query_as!(
        TabCounts,
        r#"SELECT count(*) AS "all!",
                  count(*) FILTER (WHERE a.status = 'pending' AND a.remind_at >= now()
                                   AND a.remind_at < now() + make_interval(mins => $3::int)) AS "upcoming!",
                  count(*) FILTER (WHERE a.status = 'done') AS "done!",
                  count(*) FILTER (WHERE a.status = 'pending' AND a.remind_at < now()) AS "overdue!",
                  count(*) FILTER (WHERE a.status = 'cancelled') AS "cancelled!"
           FROM appointments a
           JOIN conversations c ON c.id = a.conversation_id
           WHERE c.channel_id = ANY($2)
             AND (a.created_by = $1
                  OR EXISTS (SELECT 1 FROM appointment_recipients r WHERE r.appointment_id = a.id AND r.staff_id = $1))"#,
        staff_id,
        channels,
        SOON_MINUTES as i32,
    )
    .fetch_one(pool)
    .await?;
    let items = with_conversations(pool, rows, vis).await?;
    Ok((items, counts))
}

/// The next appointment not finished of a conversation, for its mark in the conversation list.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenMark {
    pub conversation_id: i64,
    pub appointment_id: i64,
    pub content: String,
    pub remind_at: DateTime<Utc>,
    /// How many not finished it has.
    pub count: i64,
}

/// Every conversation the person sees that has an appointment not finished (anyone's): the soonest one, and how many.
pub async fn open_marks(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    limit: i64,
) -> Result<Vec<OpenMark>, sqlx::Error> {
    sqlx::query_as!(
        OpenMark,
        r#"SELECT DISTINCT ON (a.conversation_id)
                  a.conversation_id AS "conversation_id!", a.id AS "appointment_id!", a.content AS "content!",
                  a.remind_at AS "remind_at!",
                  count(*) OVER (PARTITION BY a.conversation_id) AS "count!"
           FROM appointments a
           JOIN conversations c ON c.id = a.conversation_id
           WHERE a.status = 'pending' AND c.channel_id = ANY($1)
             AND ($2 OR c.channel_id = ANY($3) OR c.assignee_id = $4 OR c.team_id = ANY($5))
           ORDER BY a.conversation_id, a.remind_at, a.id
           LIMIT $6"#,
        channels,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
        limit,
    )
    .fetch_all(pool)
    .await
}

/// "Bạn có N lịch nhắc hẹn" at the top of the conversation list: the appointments not finished, due or not, that
/// the person is told of.
pub async fn waiting(pool: &PgPool, channels: &[String], staff_id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM appointments a
           JOIN appointment_recipients me ON me.appointment_id = a.id AND me.staff_id = $1
           JOIN conversations c ON c.id = a.conversation_id
           WHERE c.channel_id = ANY($2) AND a.status = 'pending'"#,
        staff_id,
        channels,
    )
    .fetch_one(pool)
    .await
}

/// Tells the recipients of those now due, and makes the next occurrence of a repeating one. Several workers may
/// run it: each appointment is taken by one of them. A cancelled one is not told, and its repeat ends; one
/// finished early still repeats. How many were due.
pub async fn sweep(pool: &PgPool, batch: i64) -> Result<usize, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let due = sqlx::query!(
        r#"SELECT id, remind_at, "repeat", repeat_until, series_anchor, status, next_made FROM appointments
           WHERE notified_at IS NULL AND status <> 'cancelled' AND remind_at <= now()
           ORDER BY remind_at LIMIT $1 FOR UPDATE SKIP LOCKED"#,
        batch,
    )
    .fetch_all(&mut *tx)
    .await?;
    let now = Utc::now();
    for a in &due {
        let next = if a.next_made {
            None
        } else {
            next_occurrence(
                a.series_anchor,
                a.remind_at.max(now),
                Repeat::parse(&a.repeat),
                a.repeat_until,
            )
        };
        // Marked made only once a next occurrence exists: a one-off (or a series past its end) told here and then
        // made to repeat still makes its next one when told again.
        sqlx::query!(
            "UPDATE appointments SET notified_at = now(), next_made = $2 WHERE id = $1",
            a.id,
            a.next_made || next.is_some()
        )
        .execute(&mut *tx)
        .await?;
        if let Some(at) = next {
            let new_id = sqlx::query_scalar!(
                r#"INSERT INTO appointments (conversation_id, content, remind_at, "repeat", repeat_until,
                                             series_anchor, created_by)
                   SELECT conversation_id, content, $2, "repeat", repeat_until, series_anchor, created_by
                   FROM appointments WHERE id = $1
                   RETURNING id"#,
                a.id,
                at,
            )
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query!(
                "INSERT INTO appointment_recipients (appointment_id, staff_id)
                 SELECT $2, staff_id FROM appointment_recipients WHERE appointment_id = $1",
                a.id,
                new_id,
            )
            .execute(&mut *tx)
            .await?;
        }
        if a.status == "pending" || next.is_some() {
            let audience = audience_of(&mut tx, a.id, &[]).await?;
            event(&mut tx, a.id, "due", audience).await?;
        }
    }
    tx.commit().await?;
    Ok(due.len())
}

const VIETNAM: i32 = 7 * 3600;

/// The first occurrence of the series of `anchor` after `after`, if it falls on `until` (Vietnam time) or before.
/// Counted from the anchor: a monthly one on the 31st is on the last day of a shorter month, then the 31st again.
pub fn next_occurrence(
    anchor: DateTime<Utc>,
    after: DateTime<Utc>,
    repeat: Repeat,
    until: Option<NaiveDate>,
) -> Option<DateTime<Utc>> {
    let vn = FixedOffset::east_opt(VIETNAM)?;
    let local = anchor.with_timezone(&vn).naive_local();
    // Jump close to `after` first: a worker stopped for a long time must not loop over years.
    let elapsed_days = u64::try_from((after - anchor).num_days()).unwrap_or(0);
    let start = match repeat {
        Repeat::None => return None,
        Repeat::Daily => elapsed_days.saturating_sub(1),
        Repeat::Weekly => (elapsed_days / 7).saturating_sub(1),
        Repeat::Monthly => (elapsed_days / 31).saturating_sub(1),
    };
    for k in start.max(1)..start.max(1) + 400 {
        let at = match repeat {
            Repeat::None => return None,
            Repeat::Daily => local.checked_add_days(Days::new(k))?,
            Repeat::Weekly => local.checked_add_days(Days::new(k * 7))?,
            Repeat::Monthly => local.checked_add_months(Months::new(u32::try_from(k).ok()?))?,
        };
        if until.is_some_and(|u| at.date() > u) {
            return None;
        }
        let utc = at.and_local_timezone(vn).single()?.with_timezone(&Utc);
        if utc > after {
            return Some(utc);
        }
    }
    None
}

/// Vietnam day of a time, as the repeat end is given.
pub fn vietnam_date(t: DateTime<Utc>) -> NaiveDate {
    let vn = FixedOffset::east_opt(VIETNAM).expect("valid offset");
    t.with_timezone(&vn).date_naive()
}

fn dedup(ids: &[i64]) -> Vec<i64> {
    let mut v = ids.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

async fn recipients_valid(tx: &mut Transaction<'_, Postgres>, ids: &[i64]) -> Result<bool, sqlx::Error> {
    let found = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM staff WHERE id = ANY($1) AND locked_at IS NULL"#,
        ids
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(!ids.is_empty() && found == ids.len() as i64)
}

async fn set_recipients(tx: &mut Transaction<'_, Postgres>, id: i64, ids: &[i64]) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO appointment_recipients (appointment_id, staff_id) SELECT $1, unnest($2::bigint[])
         ON CONFLICT DO NOTHING",
        id,
        ids,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn recipients_of(tx: &mut Transaction<'_, Postgres>, id: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT staff_id FROM appointment_recipients WHERE appointment_id = $1",
        id
    )
    .fetch_all(&mut **tx)
    .await
}

/// Locks the row. `None` = no such appointment in scope, or not one the person may touch: they made it, are told of
/// it, or see its conversation now (Chia hội thoại).
async fn status_for_update(
    tx: &mut Transaction<'_, Postgres>,
    channels: &[String],
    vis: &Visibility,
    id: i64,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT a.status FROM appointments a JOIN conversations c ON c.id = a.conversation_id
         WHERE a.id = $1 AND c.channel_id = ANY($2)
           AND (a.created_by = $5
                OR EXISTS (SELECT 1 FROM appointment_recipients r WHERE r.appointment_id = a.id AND r.staff_id = $5)
                OR $3 OR c.channel_id = ANY($4) OR c.assignee_id = $5 OR c.team_id = ANY($6))
         FOR UPDATE OF a",
        id,
        channels,
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
    )
    .fetch_optional(&mut **tx)
    .await
}

/// Its creator and recipients, and `also` (those just taken off).
async fn audience_of(tx: &mut Transaction<'_, Postgres>, id: i64, also: &[i64]) -> Result<Vec<i64>, sqlx::Error> {
    let mut staff = sqlx::query_scalar!(
        r#"SELECT staff_id AS "id!" FROM appointment_recipients WHERE appointment_id = $1
           UNION SELECT created_by AS "id!" FROM appointments WHERE id = $1 AND created_by IS NOT NULL"#,
        id
    )
    .fetch_all(&mut **tx)
    .await?;
    staff.extend_from_slice(also);
    Ok(dedup(&staff))
}

async fn event(tx: &mut Transaction<'_, Postgres>, id: i64, change: &str, staff: Vec<i64>) -> Result<(), sqlx::Error> {
    let version = sqlx::query_scalar!("SELECT version FROM appointments WHERE id = $1", id)
        .fetch_one(&mut **tx)
        .await?;
    let event_id = format!("appointments:{id}:{version}:{change}");
    let event = RealtimeEvent::AppointmentsChanged {
        event_id: event_id.clone(),
        staff,
    };
    insert_event(tx, &event_id, "appointments.changed", id, &event).await
}

async fn one(tx: &mut Transaction<'_, Postgres>, id: i64) -> Result<Option<AppointmentDto>, sqlx::Error> {
    let row = sqlx::query_as!(
        Row,
        r#"SELECT a.id, a.conversation_id, a.content, a.remind_at, a."repeat", a.repeat_until, a.status,
                  a.created_by, cs.display_name AS "created_by_name?", a.created_at,
                  fs.display_name AS "finished_by_name?", a.finished_at,
                  ARRAY(SELECT r.staff_id FROM appointment_recipients r WHERE r.appointment_id = a.id
                        ORDER BY r.staff_id) AS "recipient_ids!"
           FROM appointments a
           LEFT JOIN staff cs ON cs.id = a.created_by
           LEFT JOIN staff fs ON fs.id = a.finished_by
           WHERE a.id = $1"#,
        id,
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(Into::into))
}

/// Adds the conversations the person sees now.
async fn with_conversations(
    pool: &PgPool,
    rows: Vec<Row>,
    vis: &Visibility,
) -> Result<Vec<AppointmentDto>, sqlx::Error> {
    let mut ids: Vec<i64> = rows.iter().map(|r| r.conversation_id).collect();
    ids.sort_unstable();
    ids.dedup();
    let conversations: Vec<ConversationDto> = select_conversations!(
        " WHERE c.id = ANY($1)
            AND ($2 OR c.channel_id = ANY($3) OR c.assignee_id = $4 OR c.team_id = ANY($5))",
        &ids,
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
    Ok(rows
        .into_iter()
        .map(|r| {
            let conversation = conversations.iter().find(|c| c.id == r.conversation_id).cloned();
            AppointmentDto {
                conversation,
                ..r.into()
            }
        })
        .collect())
}

struct Row {
    id: i64,
    conversation_id: i64,
    content: String,
    remind_at: DateTime<Utc>,
    repeat: String,
    repeat_until: Option<NaiveDate>,
    status: String,
    created_by: Option<i64>,
    created_by_name: Option<String>,
    created_at: DateTime<Utc>,
    finished_by_name: Option<String>,
    finished_at: Option<DateTime<Utc>>,
    recipient_ids: Vec<i64>,
}

impl From<Row> for AppointmentDto {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            conversation_id: r.conversation_id,
            content: r.content,
            remind_at: r.remind_at,
            recipient_ids: r.recipient_ids,
            repeat: Repeat::parse(&r.repeat),
            repeat_until: r.repeat_until,
            status: r.status,
            created_by: r.created_by,
            created_by_name: r.created_by_name,
            created_at: r.created_at,
            finished_by_name: r.finished_by_name,
            finished_at: r.finished_at,
            conversation: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    /// Vietnam local time.
    fn vn(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        FixedOffset::east_opt(VIETNAM)
            .unwrap()
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn no_repeat_has_no_next() {
        let at = vn(2026, 12, 22, 9, 0);
        assert_eq!(next_occurrence(at, at, Repeat::None, None), None);
    }

    #[test]
    fn daily_and_weekly_keep_the_vietnam_time() {
        let at = vn(2026, 12, 22, 9, 0);
        assert_eq!(
            next_occurrence(at, at, Repeat::Daily, None),
            Some(vn(2026, 12, 23, 9, 0))
        );
        assert_eq!(
            next_occurrence(at, at, Repeat::Weekly, None),
            Some(vn(2026, 12, 29, 9, 0))
        );
    }

    #[test]
    fn monthly_on_the_31st_comes_back_to_the_31st() {
        let anchor = vn(2027, 1, 31, 8, 30);
        let feb = next_occurrence(anchor, anchor, Repeat::Monthly, None).unwrap();
        assert_eq!(feb, vn(2027, 2, 28, 8, 30));
        assert_eq!(
            next_occurrence(anchor, feb, Repeat::Monthly, None),
            Some(vn(2027, 3, 31, 8, 30))
        );
    }

    #[test]
    fn the_end_day_is_included_and_nothing_after_it() {
        let at = vn(2026, 12, 22, 23, 30);
        let until = NaiveDate::from_ymd_opt(2026, 12, 23);
        assert_eq!(
            next_occurrence(at, at, Repeat::Daily, until),
            Some(vn(2026, 12, 23, 23, 30))
        );
        assert_eq!(
            next_occurrence(at, vn(2026, 12, 23, 23, 30), Repeat::Daily, until),
            None
        );
    }

    #[test]
    fn missed_occurrences_are_skipped_not_replayed() {
        // The worker was stopped for 10 days: the next one is after now, not the day after the anchor.
        let anchor = vn(2026, 12, 1, 9, 0);
        let now = vn(2026, 12, 11, 10, 0);
        assert_eq!(
            next_occurrence(anchor, now, Repeat::Daily, None),
            Some(vn(2026, 12, 12, 9, 0))
        );
        assert_eq!(
            next_occurrence(anchor, now, Repeat::Weekly, None),
            Some(vn(2026, 12, 15, 9, 0))
        );
        let years = vn(2030, 6, 1, 0, 0);
        assert_eq!(
            next_occurrence(anchor, years, Repeat::Monthly, None),
            Some(vn(2030, 6, 1, 9, 0))
        );
    }

    #[test]
    fn the_vietnam_date_of_a_late_evening() {
        // 23:30 in Vietnam is 16:30 UTC the same day; 00:30 is the day before in UTC.
        assert_eq!(
            vietnam_date(vn(2026, 12, 23, 0, 30)),
            NaiveDate::from_ymd_opt(2026, 12, 23).unwrap()
        );
    }
}
