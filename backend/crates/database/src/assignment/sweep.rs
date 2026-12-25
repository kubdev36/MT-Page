//! The automatic split, run by the worker every few seconds.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use contracts::{AssignmentSettings, AssignmentShiftDto};
use sqlx::{PgPool, Postgres, Transaction};

use super::*;

/// One round over every configuration of the mode in use. Returns how many conversations changed hands.
pub async fn sweep(pool: &PgPool) -> Result<usize, sqlx::Error> {
    let s = settings(pool).await?;
    if !s.enabled {
        return Ok(0);
    }
    if s.mode != "manual" && s.hours.enabled && !in_window(Utc::now(), s.hours.from, s.hours.to) {
        return Ok(0);
    }
    let ids = sqlx::query_scalar!(
        "SELECT id FROM assignment_configs WHERE mode = $1 ORDER BY position, id",
        s.mode
    )
    .fetch_all(pool)
    .await?;
    let mut changed = 0;
    for id in ids {
        changed += sweep_config(pool, &s, id).await?;
    }
    Ok(changed)
}

/// One configuration, with these settings. Skipped (0) while another worker is on it.
pub async fn sweep_config(pool: &PgPool, s: &AssignmentSettings, config_id: i64) -> Result<usize, sqlx::Error> {
    // Before any split: what someone holds on a page that was taken away from them goes back to the waiting list
    // (of its team, if any), whatever the mode, so that a customer does not wait on someone who cannot open it.
    // Each step in a transaction of its own: it locks its conversations in one go and in the order the ingest
    // locks them (`lock_in_order`); two steps in one transaction would lock a second set after the first.
    let Some((mut tx, c)) = begin_config(pool, config_id).await? else {
        return Ok(0);
    };
    let released = release_off_page(&mut tx, config_id, &c.channels).await?;
    tx.commit().await?;
    let Some((mut tx, c)) = begin_config(pool, config_id).await? else {
        return Ok(released);
    };
    let split = match c.mode.as_str() {
        "staff" => staff_split(&mut tx, &Rules::staff(s), config_id, &c.channels).await?,
        "shift" => staff_split(&mut tx, &Rules::shift(s), config_id, &c.channels).await?,
        "team" => team_split(&mut tx, config_id, &c.channels).await?,
        _ => manual_return(&mut tx, s, config_id, &c.channels).await?,
    };
    tx.commit().await?;
    Ok(released + split)
}

struct ConfigRow {
    mode: String,
    channels: Vec<String>,
}

/// A transaction holding the lock of the configuration, with it. `None`: another worker is on it, or it is gone.
async fn begin_config(
    pool: &PgPool,
    config_id: i64,
) -> Result<Option<(Transaction<'static, Postgres>, ConfigRow)>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let locked = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock($1, $2::int8::int4) AS "ok!""#,
        LOCK_SPACE,
        config_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if !locked {
        return Ok(None);
    }
    let Some(c) = sqlx::query!("SELECT mode, channels FROM assignment_configs WHERE id = $1", config_id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(None);
    };
    Ok(Some((
        tx,
        ConfigRow {
            mode: c.mode,
            channels: c.channels,
        },
    )))
}

/// Locks these conversations at once, in the order the ingest of messages locks them: the page, then the
/// platform's id of the conversation, compared byte by byte (a sorted map in `ingest_batch`; `COLLATE "C"` here).
/// One by one in the order of the split (oldest message first) the two could each hold a row the other waits for:
/// a deadlock, which costs the ingest one of its job's attempts.
async fn lock_in_order(tx: &mut Transaction<'_, Postgres>, ids: &[i64]) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        r#"SELECT id FROM conversations WHERE id = ANY($1)
           ORDER BY channel_id COLLATE "C", external_conversation_id COLLATE "C" FOR UPDATE"#,
    )
    .bind(ids)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Conversations of `channels` where a customer waits on someone who may no longer work on that page (Phân quyền
/// page): back to the waiting list, keeping their team.
async fn release_off_page(
    tx: &mut Transaction<'_, Postgres>,
    config_id: i64,
    channels: &[String],
) -> Result<usize, sqlx::Error> {
    let stuck = sqlx::query!(
        r#"SELECT c.id, c.team_id, c.assignment_version AS version
           FROM conversations c JOIN messages lm ON lm.id = c.last_message_id
           WHERE c.channel_id = ANY($1) AND c.assignee_id IS NOT NULL AND lm.direction = 'inbound'
             AND NOT staff_on_page(c.assignee_id, c.channel_id)
           ORDER BY c.last_message_at
           LIMIT $2"#,
        channels,
        SWEEP_LIMIT,
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut changed = 0;
    lock_in_order(tx, &stuck.iter().map(|w| w.id).collect::<Vec<_>>()).await?;
    for w in stuck {
        if let Applied::Done(_) = apply(tx, w.id, w.version, None, w.team_id, None, "page", Some(config_id)).await? {
            changed += 1;
        }
    }
    Ok(changed)
}

/// The pages each member may work on (Phân quyền page), `None` = every page: the rule of `staff_on_page` in SQL.
type Pages = HashMap<i64, Option<Vec<String>>>;

/// [`Pages`] of these people.
pub(super) async fn pages_of(pool: &PgPool, ids: &[i64]) -> Result<Pages, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT s.id,
                  CASE WHEN g.kind = 'director' OR s.all_pages THEN NULL
                       ELSE ARRAY(SELECT a.channel_id FROM staff_page_access a WHERE a.staff_id = s.id) END AS pages
           FROM staff s JOIN permission_groups g ON g.id = s.group_id
           WHERE s.id = ANY($1)"#,
        ids
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.pages)).collect())
}

/// Those of `ids` (in their order) who may work on `channel`.
pub async fn on_page(pool: &PgPool, ids: &[i64], channel: &str) -> Result<Vec<i64>, sqlx::Error> {
    let pages = pages_of(pool, ids).await?;
    Ok(ids
        .iter()
        .copied()
        .filter(|&id| works_on(&pages, id, channel))
        .collect())
}

pub(super) fn works_on(pages: &Pages, staff_id: i64, channel: &str) -> bool {
    match pages.get(&staff_id) {
        Some(None) => true,
        Some(Some(list)) => list.iter().any(|c| c == channel),
        None => false,
    }
}

/// Someone a configuration can give conversations to.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub staff_id: i64,
    pub ratio: i64,
    /// Given today (since "Ngày cài đặt" if later).
    pub got: i64,
    /// Conversations they hold that count against the limit.
    pub load: i64,
}

/// Lowest share used (got / ratio) first; a tie goes to the one higher in the list. `candidates` are in list order.
pub fn pick(candidates: &[Candidate], exclude: Option<i64>, limit: Option<i64>) -> Option<usize> {
    pick_where(candidates, exclude, limit, |_| true)
}

/// [`pick`] among those `ok` lets through (Phân quyền page: those who may work on the conversation's page).
pub fn pick_where(
    candidates: &[Candidate],
    exclude: Option<i64>,
    limit: Option<i64>,
    ok: impl Fn(&Candidate) -> bool,
) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, c) in candidates.iter().enumerate() {
        if c.ratio <= 0 || Some(c.staff_id) == exclude || limit.is_some_and(|l| c.load >= l) || !ok(c) {
            continue;
        }
        best = match best {
            // got_i / ratio_i < got_b / ratio_b
            Some(b) if c.got * candidates[b].ratio >= candidates[b].got * c.ratio => Some(b),
            _ => Some(i),
        };
    }
    best
}

struct Waiting {
    id: i64,
    channel_id: String,
    assignee_id: Option<i64>,
    version: i32,
    previous: Option<i64>,
}

/// How Chia theo nhân viên and Chia theo ca split: the same, but for the shifts.
struct Rules<'a> {
    by_shift: bool,
    online_only: bool,
    away_minutes: i32,
    self_status: bool,
    limit: Option<i64>,
    limit_kind: &'a str,
    transfer_enabled: bool,
    transfer_kind: &'a str,
    transfer_minutes: i32,
    fallback_all: bool,
}

impl<'a> Rules<'a> {
    fn staff(s: &'a AssignmentSettings) -> Self {
        let st = &s.staff;
        Self {
            by_shift: false,
            online_only: st.online_only,
            away_minutes: st.away_minutes,
            self_status: st.self_status,
            limit: st.limit_enabled.then_some(i64::from(st.limit)),
            limit_kind: &st.limit_kind,
            transfer_enabled: st.transfer_enabled,
            transfer_kind: &st.transfer_kind,
            transfer_minutes: st.transfer_minutes,
            fallback_all: st.fallback_all,
        }
    }

    fn shift(s: &'a AssignmentSettings) -> Self {
        let sh = &s.shift;
        Self {
            by_shift: true,
            online_only: sh.online_only,
            away_minutes: sh.away_minutes,
            self_status: sh.self_status,
            limit: None,
            limit_kind: "unread",
            transfer_enabled: sh.transfer_enabled,
            transfer_kind: &sh.transfer_kind,
            transfer_minutes: sh.transfer_minutes,
            fallback_all: false,
        }
    }
}

/// The shifts of a configuration, with their staff.
async fn config_shifts(
    tx: &mut Transaction<'_, Postgres>,
    config_id: i64,
) -> Result<Vec<AssignmentShiftDto>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT s.id, s.name, s.weekdays, s.from_min, s.to_min,
                  COALESCE(array_agg(sm.staff_id) FILTER (WHERE sm.staff_id IS NOT NULL), '{}') AS "staff!"
           FROM assignment_shifts s LEFT JOIN assignment_shift_members sm ON sm.shift_id = s.id
           WHERE s.config_id = $1 GROUP BY s.id ORDER BY s.position, s.id"#,
        config_id
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| AssignmentShiftDto {
            id: Some(r.id),
            name: r.name,
            weekdays: r.weekdays,
            from: r.from_min,
            to: r.to_min,
            staff: r.staff,
        })
        .collect())
}

async fn staff_split(
    tx: &mut Transaction<'_, Postgres>,
    st: &Rules<'_>,
    config_id: i64,
    channels: &[String],
) -> Result<usize, sqlx::Error> {
    let since = day_start(Utc::now());
    let members = sqlx::query!(
        r#"SELECT m.staff_id, COALESCE(m.ratio, 0)::int8 AS "ratio!", m.paused, m.days_off,
                  COALESCE(s.online_until > now() AND s.active_at > now() - make_interval(mins => $2), false) AS "online!",
                  s.receiving, s.locked_at IS NULL AS "unlocked!",
                  staff_in_hours(g.kind, s.login_hours, s.login_from, s.login_to) AS "in_hours!",
                  CASE WHEN g.kind = 'director' OR s.all_pages THEN NULL
                       ELSE ARRAY(SELECT a.channel_id FROM staff_page_access a WHERE a.staff_id = s.id) END AS pages,
                  (SELECT count(*) FROM assignment_events e
                   WHERE e.config_id = m.config_id AND e.to_staff = m.staff_id AND e.reason = ANY($3)
                     AND e.at >= GREATEST(m.since, $4)) AS "got!",
                  (SELECT count(*) FROM conversations c JOIN messages lm ON lm.id = c.last_message_id
                   WHERE c.assignee_id = m.staff_id
                     AND CASE WHEN $5 = 'unread' THEN c.unread_count > 0 ELSE lm.direction = 'inbound' END) AS "load!"
           FROM assignment_members m JOIN staff s ON s.id = m.staff_id JOIN permission_groups g ON g.id = s.group_id
           WHERE m.config_id = $1 AND m.member
           ORDER BY m.position"#,
        config_id,
        st.away_minutes,
        SHARE_REASONS as &[&str],
        since,
        st.limit_kind,
    )
    .fetch_all(&mut **tx)
    .await?;

    // Chia theo ca: who is in a shift now.
    let shifts = if st.by_shift {
        config_shifts(tx, config_id).await?
    } else {
        Vec::new()
    };
    let now = Utc::now();
    let on_shift: Vec<bool> = members
        .iter()
        .map(|m| !st.by_shift || crate::shifts::on_shift(now, &shifts, m.staff_id, &m.days_off))
        .collect();
    // Can work now: account open, in its login hours and (if they choose) receiving.
    let base: Vec<bool> = members
        .iter()
        .map(|m| m.unlocked && m.in_hours && (!st.self_status || m.receiving))
        .collect();
    let nobody_online = !members
        .iter()
        .zip(&base)
        .zip(&on_shift)
        .any(|((m, b), on)| *b && *on && m.online);
    let present: Vec<bool> = members
        .iter()
        .zip(&base)
        .zip(&on_shift)
        .map(|((m, b), on)| *b && *on && (!st.online_only || m.online || (st.fallback_all && nobody_online)))
        .collect();
    // Those who are not there lose the conversations where a customer is waiting. Not those whose shift is over:
    // what they hold stays with them, unless the transfer below moves it (as on Vpage).
    let gone: Vec<i64> = members
        .iter()
        .zip(&present)
        .zip(&on_shift)
        .filter(|((_, p), on)| !**p && **on)
        .map(|((m, _), _)| m.staff_id)
        .collect();
    let staying: HashSet<i64> = members
        .iter()
        .zip(&present)
        .filter(|(_, p)| **p)
        .map(|(m, _)| m.staff_id)
        .collect();
    let mut candidates: Vec<Candidate> = members
        .iter()
        .zip(&present)
        .filter(|(m, p)| **p && !m.paused && m.ratio > 0)
        .map(|(m, _)| Candidate {
            staff_id: m.staff_id,
            ratio: m.ratio,
            got: m.got,
            load: m.load,
        })
        .collect();
    let limit = st.limit;
    let pages: Pages = members.iter().map(|m| (m.staff_id, m.pages.clone())).collect();

    let waiting = sqlx::query_as!(
        Waiting,
        r#"SELECT c.id, c.channel_id, c.assignee_id, c.assignment_version AS version,
                  (SELECT e.to_staff FROM assignment_events e
                   WHERE e.conversation_id = c.id AND e.to_staff IS NOT NULL ORDER BY e.id DESC LIMIT 1) AS previous
           FROM conversations c JOIN messages lm ON lm.id = c.last_message_id
           WHERE c.channel_id = ANY($1) AND c.team_id IS NULL AND lm.direction = 'inbound'
             AND c.last_message_at > now() - make_interval(days => $3)
             AND (c.assignee_id IS NULL OR c.assignee_id = ANY($2)
                  OR ($4 AND GREATEST(c.assigned_at, c.last_message_at) < now() - make_interval(mins => $5)
                      AND ($6 <> 'unread' OR c.unread_count > 0)))
           ORDER BY c.last_message_at
           LIMIT $7"#,
        channels,
        &gone,
        WAITING_DAYS,
        st.transfer_enabled,
        st.transfer_minutes,
        st.transfer_kind,
        SWEEP_LIMIT,
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut changed = 0;
    lock_in_order(tx, &waiting.iter().map(|w| w.id).collect::<Vec<_>>()).await?;
    for w in waiting {
        // Only to those who may work on its page.
        let on_page = |id: i64| works_on(&pages, id, &w.channel_id);
        let choose = |exclude: Option<i64>| {
            pick_where(&candidates, exclude, limit, |c| on_page(c.staff_id)).map(|i| candidates[i].staff_id)
        };
        let (to, reason) = match w.assignee_id {
            None => match w.previous.filter(|p| staying.contains(p) && on_page(*p)) {
                Some(p) => (Some(p), "returning"),
                None => (choose(None), "auto"),
            },
            Some(a) if gone.contains(&a) => (choose(Some(a)), "auto"),
            // Held by someone still there, but not answered in time.
            Some(a) => (choose(Some(a)), "reclaim"),
        };
        let Some(to) = to else { continue };
        if let Applied::Done(_) = apply(tx, w.id, w.version, Some(to), None, None, reason, Some(config_id)).await? {
            changed += 1;
            if let Some(c) = candidates.iter_mut().find(|c| c.staff_id == to) {
                c.got += 1;
                c.load += 1;
            }
        }
    }
    Ok(changed)
}

async fn team_split(
    tx: &mut Transaction<'_, Postgres>,
    config_id: i64,
    channels: &[String],
) -> Result<usize, sqlx::Error> {
    let since = day_start(Utc::now());
    let teams = sqlx::query!(
        r#"SELECT t.id, COALESCE(t.ratio, 0)::int8 AS "ratio!",
                  (SELECT count(*) FROM assignment_events e
                   WHERE e.config_id = t.config_id AND e.to_team = t.id AND e.reason = ANY($2) AND e.at >= $3) AS "got!"
           FROM assignment_teams t WHERE t.config_id = $1 ORDER BY t.position, t.id"#,
        config_id,
        SHARE_REASONS as &[&str],
        since,
    )
    .fetch_all(&mut **tx)
    .await?;
    // Same choice as for staff, with team ids.
    let mut candidates: Vec<Candidate> = teams
        .iter()
        .map(|t| Candidate {
            staff_id: t.id,
            ratio: t.ratio,
            got: t.got,
            load: 0,
        })
        .collect();
    let open: HashSet<i64> = teams.iter().filter(|t| t.ratio > 0).map(|t| t.id).collect();
    let waiting = sqlx::query!(
        r#"SELECT c.id, c.assignment_version AS version,
                  (SELECT e.to_team FROM assignment_events e
                   WHERE e.conversation_id = c.id AND e.to_team IS NOT NULL ORDER BY e.id DESC LIMIT 1) AS previous
           FROM conversations c JOIN messages lm ON lm.id = c.last_message_id
           WHERE c.channel_id = ANY($1) AND c.assignee_id IS NULL AND c.team_id IS NULL AND lm.direction = 'inbound'
             AND c.last_message_at > now() - make_interval(days => $2)
           ORDER BY c.last_message_at
           LIMIT $3"#,
        channels,
        WAITING_DAYS,
        SWEEP_LIMIT,
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut changed = 0;
    lock_in_order(tx, &waiting.iter().map(|w| w.id).collect::<Vec<_>>()).await?;
    for w in waiting {
        let (to, reason) = match w.previous.filter(|p| open.contains(p)) {
            Some(p) => (Some(p), "returning"),
            None => (pick(&candidates, None, None).map(|i| candidates[i].staff_id), "auto"),
        };
        let Some(to) = to else { continue };
        if let Applied::Done(_) = apply(tx, w.id, w.version, None, Some(to), None, reason, Some(config_id)).await? {
            changed += 1;
            if let Some(c) = candidates.iter_mut().find(|c| c.staff_id == to) {
                c.got += 1;
            }
        }
    }
    Ok(changed)
}

/// Chia thủ công: nothing is split; a conversation not answered in time goes back to the waiting list.
async fn manual_return(
    tx: &mut Transaction<'_, Postgres>,
    s: &AssignmentSettings,
    config_id: i64,
    channels: &[String],
) -> Result<usize, sqlx::Error> {
    if !s.manual.return_enabled {
        return Ok(0);
    }
    let late = sqlx::query!(
        "SELECT c.id, c.assignment_version AS version
         FROM conversations c JOIN messages lm ON lm.id = c.last_message_id
         WHERE c.channel_id = ANY($1) AND c.assignee_id IS NOT NULL AND lm.direction = 'inbound'
           AND GREATEST(c.assigned_at, c.last_message_at) < now() - make_interval(mins => $2)
         ORDER BY c.last_message_at
         LIMIT $3",
        channels,
        s.manual.return_minutes,
        SWEEP_LIMIT,
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut changed = 0;
    lock_in_order(tx, &late.iter().map(|w| w.id).collect::<Vec<_>>()).await?;
    for w in late {
        if let Applied::Done(_) = apply(tx, w.id, w.version, None, None, None, "return", Some(config_id)).await? {
            changed += 1;
        }
    }
    Ok(changed)
}
