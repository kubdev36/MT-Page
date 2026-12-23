//! Chia hội thoại (conversation assignment), like Vpage: the settings, who sees which conversations, the
//! automatic split and assigning by hand.
//!
//! The split runs in the worker ([`sweep`]) every few seconds, one configuration at a time under an advisory lock,
//! so several workers never split the same configuration at once. Every change of a conversation's owner goes
//! through [`apply`], which refuses it when the conversation changed hands since it was read
//! (`assignment_version`): a manager and the split can never both win.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, FixedOffset, TimeZone, Timelike, Utc};
use contracts::{
    AssignmentConfigDto, AssignmentEventDto, AssignmentMemberDto, AssignmentSettings, AssignmentSetupDto,
    AssignmentShiftDto, AssignmentStatDto, AssignmentStatsDto, AssignmentTeamDto, ConversationDto, PersonDto,
    RealtimeEvent, TeamMemberDto,
};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{errors::sqlstate, labels::insert_event};

/// Sees every conversation while the split is on (Phân quyền).
pub const VIEW_ALL: &str = "conversation.all";
/// Gives any conversation it sees to anyone.
pub const ASSIGN: &str = "conversation.assign";
/// Cài đặt > Chia hội thoại.
pub const SETTINGS: &str = "settings.assignment";

pub const MODES: [&str; 4] = ["staff", "team", "shift", "manual"];
/// A customer who wrote longer ago than this is not split automatically (Vpage looks at the last 7 days).
const WAITING_DAYS: i32 = 7;
/// Conversations handled per configuration and sweep; the next sweep takes the rest.
const SWEEP_LIMIT: i64 = 200;
/// The inbox reports every 20 s; it counts as open this long after its last report.
const ONLINE_FOR_SECS: f64 = 60.0;
/// Advisory lock namespace of a configuration's split.
const LOCK_SPACE: i32 = 0x4153; // "AS"
/// Reasons that count toward a share (the ratios).
const SHARE_REASONS: &[&str] = &["auto", "returning", "reclaim"];

pub(crate) fn vietnam() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("valid offset")
}

/// Minutes after midnight, Vietnam time.
pub fn minute_of_day(now: DateTime<Utc>) -> i32 {
    let t = now.with_timezone(&vietnam());
    (t.hour() * 60 + t.minute()) as i32
}

/// `from > to` wraps past midnight, as the login hours do.
pub fn in_window(now: DateTime<Utc>, from: i16, to: i16) -> bool {
    let (m, from, to) = (minute_of_day(now), i32::from(from), i32::from(to));
    if from < to {
        m >= from && m < to
    } else {
        m >= from || m < to
    }
}

/// Shares start again every day (Vietnam time).
pub fn day_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let local = now
        .with_timezone(&vietnam())
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("midnight");
    vietnam()
        .from_local_datetime(&local)
        .single()
        .map_or(now, |t| t.with_timezone(&Utc))
}

// ---------------------------------------------------------------------------------------------------------
// Settings

pub async fn settings(pool: &PgPool) -> Result<AssignmentSettings, sqlx::Error> {
    let raw = sqlx::query_scalar!("SELECT settings FROM assignment_settings")
        .fetch_optional(pool)
        .await?;
    Ok(raw.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default())
}

/// Every configuration of every mode, by mode and position.
pub async fn configs(pool: &PgPool) -> Result<Vec<AssignmentConfigDto>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT id, mode, name, channels, transfer_enabled, transfer_staff FROM assignment_configs
         ORDER BY mode, position, id"
    )
    .fetch_all(pool)
    .await?;
    let members = sqlx::query!(
        "SELECT config_id, staff_id, member, leader, ratio, paused, since, days_off FROM assignment_members
         ORDER BY config_id, position, staff_id"
    )
    .fetch_all(pool)
    .await?;
    let teams =
        sqlx::query!("SELECT id, config_id, name, ratio FROM assignment_teams ORDER BY config_id, position, id")
            .fetch_all(pool)
            .await?;
    let team_members = sqlx::query!(
        "SELECT tm.team_id, tm.staff_id, tm.leader FROM assignment_team_members tm
         JOIN staff s ON s.id = tm.staff_id ORDER BY tm.team_id, s.display_name, s.id"
    )
    .fetch_all(pool)
    .await?;

    let shifts = sqlx::query!(
        "SELECT id, config_id, name, weekdays, from_min, to_min FROM assignment_shifts ORDER BY config_id, position, id"
    )
    .fetch_all(pool)
    .await?;
    let shift_members = sqlx::query!(
        "SELECT sm.shift_id, sm.staff_id FROM assignment_shift_members sm
         JOIN staff s ON s.id = sm.staff_id ORDER BY sm.shift_id, s.display_name, s.id"
    )
    .fetch_all(pool)
    .await?;

    let mut in_shift: HashMap<i64, Vec<i64>> = HashMap::new();
    for m in shift_members {
        in_shift.entry(m.shift_id).or_default().push(m.staff_id);
    }
    let mut shift_of: HashMap<i64, Vec<AssignmentShiftDto>> = HashMap::new();
    for r in shifts {
        shift_of.entry(r.config_id).or_default().push(AssignmentShiftDto {
            id: Some(r.id),
            name: r.name,
            weekdays: r.weekdays,
            from: r.from_min,
            to: r.to_min,
            staff: in_shift.remove(&r.id).unwrap_or_default(),
        });
    }
    let mut by_team: HashMap<i64, Vec<TeamMemberDto>> = HashMap::new();
    for m in team_members {
        by_team.entry(m.team_id).or_default().push(TeamMemberDto {
            staff_id: m.staff_id,
            leader: m.leader,
        });
    }
    let mut team_of: HashMap<i64, Vec<AssignmentTeamDto>> = HashMap::new();
    for t in teams {
        team_of.entry(t.config_id).or_default().push(AssignmentTeamDto {
            id: Some(t.id),
            name: t.name,
            ratio: t.ratio,
            members: by_team.remove(&t.id).unwrap_or_default(),
        });
    }
    let mut member_of: HashMap<i64, Vec<AssignmentMemberDto>> = HashMap::new();
    for m in members {
        member_of.entry(m.config_id).or_default().push(AssignmentMemberDto {
            staff_id: m.staff_id,
            member: m.member,
            leader: m.leader,
            ratio: m.ratio,
            paused: m.paused,
            since: Some(m.since),
            days_off: m.days_off,
        });
    }
    Ok(rows
        .into_iter()
        .map(|r| AssignmentConfigDto {
            id: Some(r.id),
            mode: r.mode,
            name: r.name,
            channels: r.channels,
            transfer_enabled: r.transfer_enabled,
            transfer_staff: r.transfer_staff,
            members: member_of.remove(&r.id).unwrap_or_default(),
            teams: team_of.remove(&r.id).unwrap_or_default(),
            shifts: shift_of.remove(&r.id).unwrap_or_default(),
        })
        .collect())
}

pub async fn setup(pool: &PgPool) -> Result<AssignmentSetupDto, sqlx::Error> {
    Ok(AssignmentSetupDto {
        settings: settings(pool).await?,
        configs: configs(pool).await?,
    })
}

#[derive(Debug, PartialEq)]
pub enum Save {
    Saved,
    /// Shown as is to the person saving.
    Invalid(String),
}

/// What is wrong with a setup, in Vietnamese; `None` = it can be saved.
pub fn check(setup: &AssignmentSetupDto, allowed_channels: &[String]) -> Option<String> {
    let s = &setup.settings;
    if !MODES.contains(&s.mode.as_str()) {
        return Some("Chế độ chia không hợp lệ.".into());
    }
    let kinds = ["unread", "unreplied"];
    if !kinds.contains(&s.staff.limit_kind.as_str())
        || !kinds.contains(&s.staff.transfer_kind.as_str())
        || !kinds.contains(&s.shift.transfer_kind.as_str())
    {
        return Some("Loại hội thoại không hợp lệ.".into());
    }
    let minutes = |m: i32| (1..=7 * 24 * 60).contains(&m);
    if !(1..=100_000).contains(&s.staff.limit) {
        return Some("Số hội thoại tối đa phải từ 1 đến 100000.".into());
    }
    if ![
        s.staff.away_minutes,
        s.staff.transfer_minutes,
        s.shift.away_minutes,
        s.shift.transfer_minutes,
        s.manual.return_minutes,
    ]
    .into_iter()
    .all(minutes)
    {
        return Some("Số phút phải từ 1 đến 7 ngày.".into());
    }
    let h = &s.hours;
    if !(0..1440).contains(&h.from) || !(0..1440).contains(&h.to) {
        return Some("Giờ không hợp lệ.".into());
    }
    if h.enabled && h.from == h.to {
        return Some("Giờ bắt đầu và giờ kết thúc phải khác nhau.".into());
    }
    let mut taken: HashMap<(&str, &str), &str> = HashMap::new();
    let ratio_ok = |r: Option<i32>| r.is_none_or(|r| (0..=1000).contains(&r));
    for c in &setup.configs {
        if !MODES.contains(&c.mode.as_str()) {
            return Some("Chế độ chia không hợp lệ.".into());
        }
        let name = c.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Some("Tên cấu hình phải có từ 1 đến 100 ký tự.".into());
        }
        for ch in &c.channels {
            if !allowed_channels.contains(ch) {
                return Some(format!("Không có page {ch}."));
            }
            if let Some(other) = taken.insert((c.mode.as_str(), ch.as_str()), name) {
                return Some(format!(
                    "Page {ch} đã nằm trong cấu hình \"{other}\": một page chỉ được nằm trong một cấu hình."
                ));
            }
        }
        let mut seen = HashSet::new();
        for m in &c.members {
            if !seen.insert(m.staff_id) {
                return Some("Một nhân viên có mặt hai lần trong cấu hình.".into());
            }
            if !ratio_ok(m.ratio) {
                return Some("Tỷ lệ phải từ 0 đến 1000.".into());
            }
        }
        if c.mode == "shift" {
            let listed: Vec<i64> = c.members.iter().filter(|m| m.member).map(|m| m.staff_id).collect();
            if listed.len() > crate::shifts::MAX_STAFF {
                return Some(format!(
                    "Danh sách nhận hội thoại có tối đa {} nhân viên.",
                    crate::shifts::MAX_STAFF
                ));
            }
            if c.members.iter().any(|m| m.days_off.len() > crate::shifts::MAX_DAYS_OFF) {
                return Some(format!(
                    "Mỗi nhân viên có tối đa {} ngày nghỉ.",
                    crate::shifts::MAX_DAYS_OFF
                ));
            }
            if let Some(why) = crate::shifts::check(&c.shifts, &listed) {
                return Some(why);
            }
        }
        for t in &c.teams {
            let tname = t.name.trim();
            if tname.is_empty() || tname.chars().count() > 100 {
                return Some("Tên nhóm phải có từ 1 đến 100 ký tự.".into());
            }
            if !ratio_ok(t.ratio) {
                return Some("Tỷ lệ phải từ 0 đến 1000.".into());
            }
            let mut seen = HashSet::new();
            if t.members.iter().any(|m| !seen.insert(m.staff_id)) {
                return Some("Một nhân viên có mặt hai lần trong nhóm.".into());
            }
        }
    }
    None
}

/// Replaces the settings and every configuration (the Lưu button). Configurations missing from `setup` are
/// deleted; their conversations keep their owner. "Ngày cài đặt" of a member stays unless it is new to the list or
/// was locked and is unlocked now.
pub async fn save(pool: &PgPool, setup: &AssignmentSetupDto, allowed_channels: &[String]) -> Result<Save, sqlx::Error> {
    if let Some(why) = check(setup, allowed_channels) {
        return Ok(Save::Invalid(why));
    }
    let mut tx = pool.begin().await?;
    // One save at a time.
    sqlx::query!("SELECT id FROM assignment_settings FOR UPDATE")
        .fetch_optional(&mut *tx)
        .await?;
    let settings = serde_json::to_value(&setup.settings).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    sqlx::query!(
        "UPDATE assignment_settings SET settings = $1, updated_at = now()",
        settings
    )
    .execute(&mut *tx)
    .await?;

    let existing: HashSet<i64> = sqlx::query_scalar!("SELECT id FROM assignment_configs")
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
    let kept: Vec<i64> = setup.configs.iter().filter_map(|c| c.id).collect();
    if kept.iter().any(|id| !existing.contains(id)) {
        return Ok(Save::Invalid(
            "Một cấu hình vừa bị người khác xóa. Hãy tải lại trang.".into(),
        ));
    }
    sqlx::query!("DELETE FROM assignment_configs WHERE NOT (id = ANY($1))", &kept)
        .execute(&mut *tx)
        .await?;

    for (position, c) in setup.configs.iter().enumerate() {
        let position = position as i32;
        let id = match c.id {
            Some(id) => {
                sqlx::query!(
                    "UPDATE assignment_configs SET mode = $2, name = $3, position = $4, channels = $5,
                         transfer_enabled = $6, transfer_staff = $7
                     WHERE id = $1",
                    id,
                    c.mode,
                    c.name.trim(),
                    position,
                    &c.channels,
                    c.transfer_enabled,
                    &c.transfer_staff,
                )
                .execute(&mut *tx)
                .await?;
                id
            }
            None => {
                sqlx::query_scalar!(
                    "INSERT INTO assignment_configs (mode, name, position, channels, transfer_enabled, transfer_staff)
                     VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                    c.mode,
                    c.name.trim(),
                    position,
                    &c.channels,
                    c.transfer_enabled,
                    &c.transfer_staff,
                )
                .fetch_one(&mut *tx)
                .await?
            }
        };
        if let Some(why) = save_members(&mut tx, id, c).await? {
            return Ok(Save::Invalid(why));
        }
        if let Some(why) = save_teams(&mut tx, id, c).await? {
            return Ok(Save::Invalid(why));
        }
        save_shifts(&mut tx, id, c).await?;
    }
    let event_id = format!("assignment.changed:{}", ulid_like());
    insert_event(
        &mut tx,
        &event_id,
        "assignment.changed",
        0,
        &RealtimeEvent::AssignmentChanged {
            event_id: event_id.clone(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Save::Saved)
}

fn ulid_like() -> String {
    Utc::now().timestamp_nanos_opt().unwrap_or_default().to_string()
}

async fn save_members(
    tx: &mut Transaction<'_, Postgres>,
    config_id: i64,
    c: &AssignmentConfigDto,
) -> Result<Option<String>, sqlx::Error> {
    let old: HashMap<i64, (bool, bool, DateTime<Utc>)> = sqlx::query!(
        "SELECT staff_id, member, paused, since FROM assignment_members WHERE config_id = $1",
        config_id
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|r| (r.staff_id, (r.member, r.paused, r.since)))
    .collect();
    sqlx::query!("DELETE FROM assignment_members WHERE config_id = $1", config_id)
        .execute(&mut **tx)
        .await?;
    let now = Utc::now();
    let rows: Vec<&AssignmentMemberDto> = c.members.iter().filter(|m| m.member || m.leader).collect();
    let since: Vec<DateTime<Utc>> = rows
        .iter()
        .map(|m| match old.get(&m.staff_id) {
            Some(&(was_member, was_paused, since)) if was_member && !(was_paused && !m.paused) => since,
            _ => now,
        })
        .collect();
    let staff: Vec<i64> = rows.iter().map(|m| m.staff_id).collect();
    let position: Vec<i32> = (0..rows.len() as i32).collect();
    let member: Vec<bool> = rows.iter().map(|m| m.member).collect();
    let leader: Vec<bool> = rows.iter().map(|m| m.leader).collect();
    let ratio: Vec<Option<i32>> = rows.iter().map(|m| m.ratio).collect();
    let paused: Vec<bool> = rows.iter().map(|m| m.paused).collect();
    let inserted = sqlx::query!(
        "INSERT INTO assignment_members (config_id, staff_id, position, member, leader, ratio, paused, since)
         SELECT $1, * FROM UNNEST($2::int8[], $3::int4[], $4::bool[], $5::bool[], $6::int4[], $7::bool[], $8::timestamptz[])",
        config_id,
        &staff,
        &position,
        &member,
        &leader,
        &ratio as &[Option<i32>],
        &paused,
        &since,
    )
    .execute(&mut **tx)
    .await;
    match inserted {
        Ok(_) => {}
        Err(e) if sqlstate(&e).as_deref() == Some("23503") => {
            return Ok(Some(
                "Một nhân viên trong danh sách vừa bị xóa. Hãy tải lại trang.".into(),
            ));
        }
        Err(e) => return Err(e),
    }
    // Ngày nghỉ, only in Chia theo ca.
    for m in rows.iter().filter(|m| c.mode == "shift" && !m.days_off.is_empty()) {
        let mut days = m.days_off.clone();
        days.sort_unstable();
        days.dedup();
        sqlx::query!(
            "UPDATE assignment_members SET days_off = $3 WHERE config_id = $1 AND staff_id = $2",
            config_id,
            m.staff_id,
            &days,
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(None)
}

/// The shifts of a configuration of Chia theo ca, replaced. Its staff are checked to be in its list ([`check`]),
/// which was just saved.
async fn save_shifts(
    tx: &mut Transaction<'_, Postgres>,
    config_id: i64,
    c: &AssignmentConfigDto,
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM assignment_shifts WHERE config_id = $1", config_id)
        .execute(&mut **tx)
        .await?;
    if c.mode != "shift" {
        return Ok(());
    }
    for (position, sh) in c.shifts.iter().enumerate() {
        let mut days = sh.weekdays.clone();
        days.sort_unstable();
        let id = sqlx::query_scalar!(
            "INSERT INTO assignment_shifts (config_id, name, weekdays, from_min, to_min, position)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            config_id,
            sh.name.trim(),
            &days,
            sh.from,
            sh.to,
            position as i32,
        )
        .fetch_one(&mut **tx)
        .await?;
        sqlx::query!(
            "INSERT INTO assignment_shift_members (shift_id, staff_id) SELECT $1, * FROM UNNEST($2::int8[])",
            id,
            &sh.staff,
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn save_teams(
    tx: &mut Transaction<'_, Postgres>,
    config_id: i64,
    c: &AssignmentConfigDto,
) -> Result<Option<String>, sqlx::Error> {
    let kept: Vec<i64> = c.teams.iter().filter_map(|t| t.id).collect();
    sqlx::query!(
        "DELETE FROM assignment_teams WHERE config_id = $1 AND NOT (id = ANY($2))",
        config_id,
        &kept
    )
    .execute(&mut **tx)
    .await?;
    for (position, t) in c.teams.iter().enumerate() {
        let position = position as i32;
        let id = match t.id {
            Some(id) => {
                let done = sqlx::query!(
                    "UPDATE assignment_teams SET name = $3, ratio = $4, position = $5 WHERE id = $1 AND config_id = $2",
                    id,
                    config_id,
                    t.name.trim(),
                    t.ratio,
                    position,
                )
                .execute(&mut **tx)
                .await?;
                if done.rows_affected() == 0 {
                    return Ok(Some("Một nhóm vừa bị người khác xóa. Hãy tải lại trang.".into()));
                }
                id
            }
            None => sqlx::query_scalar!(
                "INSERT INTO assignment_teams (config_id, name, ratio, position) VALUES ($1, $2, $3, $4) RETURNING id",
                config_id,
                t.name.trim(),
                t.ratio,
                position,
            )
            .fetch_one(&mut **tx)
            .await?,
        };
        sqlx::query!("DELETE FROM assignment_team_members WHERE team_id = $1", id)
            .execute(&mut **tx)
            .await?;
        let staff: Vec<i64> = t.members.iter().map(|m| m.staff_id).collect();
        let leader: Vec<bool> = t.members.iter().map(|m| m.leader).collect();
        let inserted = sqlx::query!(
            "INSERT INTO assignment_team_members (team_id, staff_id, leader)
             SELECT $1, * FROM UNNEST($2::int8[], $3::bool[])",
            id,
            &staff,
            &leader,
        )
        .execute(&mut **tx)
        .await;
        match inserted {
            Ok(_) => {}
            Err(e) if sqlstate(&e).as_deref() == Some("23503") => {
                return Ok(Some("Một nhân viên trong nhóm vừa bị xóa. Hãy tải lại trang.".into()));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------------------------------------
// Who sees what

/// Which conversations someone sees: all of `channels` (or of every channel when `all`), plus those assigned to
/// them or to one of their `teams`.
#[derive(Debug, Clone, PartialEq)]
pub struct Visibility {
    pub all: bool,
    pub channels: Vec<String>,
    pub staff_id: i64,
    pub teams: Vec<i64>,
}

impl Visibility {
    pub fn everything(staff_id: i64) -> Self {
        Self {
            all: true,
            channels: Vec::new(),
            staff_id,
            teams: Vec::new(),
        }
    }

    pub fn sees(&self, channel: &str, assignee: Option<i64>, team: Option<i64>) -> bool {
        self.all
            || self.channels.iter().any(|c| c == channel)
            || assignee == Some(self.staff_id)
            || team.is_some_and(|t| self.teams.contains(&t))
    }

    pub fn sees_conversation(&self, c: &ConversationDto) -> bool {
        self.sees(&c.channel_id, c.assignee_id, c.team_id)
    }

    /// The channels of `scope` seen whole.
    pub fn whole(&self, scope: &[String]) -> Vec<String> {
        scope
            .iter()
            .filter(|c| self.all || self.channels.contains(c))
            .cloned()
            .collect()
    }
}

/// See [`Visibility`]. With the split off everyone sees everything, as before it existed.
pub fn visibility_with(
    s: &AssignmentSettings,
    configs: &[AssignmentConfigDto],
    staff_id: i64,
    view_all: bool,
    all_channels: &[String],
) -> Visibility {
    if !s.enabled || view_all {
        return Visibility::everything(staff_id);
    }
    let mut channels: Vec<String> = Vec::new();
    let mut teams = Vec::new();
    let mut configured: HashSet<&str> = HashSet::new();
    for c in configs.iter().filter(|c| c.mode == s.mode) {
        configured.extend(c.channels.iter().map(String::as_str));
        let whole = match s.mode.as_str() {
            "team" => {
                let mine: Vec<&AssignmentTeamDto> = c
                    .teams
                    .iter()
                    .filter(|t| t.members.iter().any(|m| m.staff_id == staff_id))
                    .collect();
                teams.extend(mine.iter().filter_map(|t| t.id));
                let leader = mine
                    .iter()
                    .any(|t| t.members.iter().any(|m| m.staff_id == staff_id && m.leader));
                leader || (mine.is_empty() && s.team.outsiders_see_all)
            }
            mode => {
                let me = c.members.iter().find(|m| m.staff_id == staff_id);
                let leader = me.is_some_and(|m| m.leader);
                let member = me.is_some_and(|m| m.member);
                let outsiders = match mode {
                    "staff" => s.staff.outsiders_see_all,
                    "shift" => s.shift.outsiders_see_all,
                    _ => false,
                };
                leader || (!member && outsiders)
            }
        };
        if whole {
            channels.extend(c.channels.iter().cloned());
        }
    }
    let unconfigured = match s.mode.as_str() {
        "staff" => s.staff.unconfigured_visible,
        "team" => s.team.unconfigured_visible,
        "shift" => s.shift.unconfigured_visible,
        _ => true,
    };
    if unconfigured {
        channels.extend(
            all_channels
                .iter()
                .filter(|c| !configured.contains(c.as_str()))
                .cloned(),
        );
    }
    channels.sort();
    channels.dedup();
    Visibility {
        all: false,
        channels,
        staff_id,
        teams,
    }
}

pub async fn visibility(
    pool: &PgPool,
    staff_id: i64,
    view_all: bool,
    all_channels: &[String],
) -> Result<Visibility, sqlx::Error> {
    let s = settings(pool).await?;
    if !s.enabled || view_all {
        return Ok(Visibility::everything(staff_id));
    }
    Ok(visibility_with(
        &s,
        &configs(pool).await?,
        staff_id,
        view_all,
        all_channels,
    ))
}

/// Channel and owner of a stored conversation.
pub async fn owner(
    pool: &PgPool,
    conversation_id: i64,
) -> Result<Option<(String, Option<i64>, Option<i64>)>, sqlx::Error> {
    Ok(sqlx::query!(
        "SELECT channel_id, assignee_id, team_id FROM conversations WHERE id = $1",
        conversation_id
    )
    .fetch_optional(pool)
    .await?
    .map(|r| (r.channel_id, r.assignee_id, r.team_id)))
}

/// [`owner`] of the conversation a message is in.
pub async fn message_owner(
    pool: &PgPool,
    message_id: i64,
) -> Result<Option<(String, Option<i64>, Option<i64>)>, sqlx::Error> {
    Ok(sqlx::query!(
        "SELECT c.channel_id, c.assignee_id, c.team_id FROM messages m JOIN conversations c ON c.id = m.conversation_id WHERE m.id = $1",
        message_id
    )
    .fetch_optional(pool)
    .await?
    .map(|r| (r.channel_id, r.assignee_id, r.team_id)))
}

/// [`owner`] of the conversation a stored file is in, through its message or its note. `None` for a file of a
/// quick message, one uploaded and not sent yet, or an unknown id.
pub async fn media_owner(
    pool: &PgPool,
    media_id: &str,
) -> Result<Option<(String, Option<i64>, Option<i64>)>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"SELECT c.channel_id AS "channel_id!", c.assignee_id AS "assignee_id?", c.team_id AS "team_id?"
           FROM media md
           LEFT JOIN messages m ON m.id = md.message_id
           LEFT JOIN conversation_notes n ON n.id = md.note_id
           JOIN conversations c ON c.id = COALESCE(m.conversation_id, n.conversation_id)
           WHERE md.id = $1"#,
        media_id
    )
    .fetch_optional(pool)
    .await?
    .map(|r| (r.channel_id, r.assignee_id, r.team_id)))
}

/// What someone may do with the owner of a conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Power {
    /// Give it to anyone or any team, or back to the waiting list.
    Any,
    /// It is theirs: they may give it to one of these.
    Transfer(Vec<i64>),
    Nothing,
}

/// See [`Power`]. `can_assign`: has the [`ASSIGN`] right. Leaders (Trưởng nhóm, or "Được phép chia hội thoại"
/// in manual mode) may assign within their configuration.
pub fn power_with(
    s: &AssignmentSettings,
    configs: &[AssignmentConfigDto],
    staff_id: i64,
    can_assign: bool,
    channel: &str,
    assignee: Option<i64>,
) -> Power {
    if can_assign {
        return Power::Any;
    }
    if !s.enabled {
        return Power::Nothing;
    }
    let Some(c) = configs
        .iter()
        .find(|c| c.mode == s.mode && c.channels.iter().any(|ch| ch == channel))
    else {
        return Power::Nothing;
    };
    let leader = match s.mode.as_str() {
        "team" => c
            .teams
            .iter()
            .any(|t| t.members.iter().any(|m| m.staff_id == staff_id && m.leader)),
        _ => c.members.iter().any(|m| m.staff_id == staff_id && m.leader),
    };
    if leader {
        return Power::Any;
    }
    if matches!(s.mode.as_str(), "staff" | "shift")
        && c.transfer_enabled
        && assignee == Some(staff_id)
        && c.transfer_staff.contains(&staff_id)
    {
        return Power::Transfer(c.transfer_staff.iter().copied().filter(|&id| id != staff_id).collect());
    }
    Power::Nothing
}

// ---------------------------------------------------------------------------------------------------------
// Changing the owner

#[derive(Debug)]
pub enum Assign {
    Done(ConversationDto),
    /// Someone else changed it first: here is how it is now.
    Stale(ConversationDto),
    NotFound,
    /// No such staff, locked, or no such team.
    NoTarget,
    /// That person may not work on the conversation's page (Phân quyền page).
    NoPage,
}

/// Gives the conversation to `to_staff` or `to_team` (or back to the waiting list with both `None`), if it is still
/// at `version`. `by`: who does it, `None` = the split.
#[allow(clippy::too_many_arguments)]
pub async fn assign(
    pool: &PgPool,
    conversation_id: i64,
    version: i32,
    to_staff: Option<i64>,
    to_team: Option<i64>,
    by: i64,
    reason: &str,
) -> Result<Assign, sqlx::Error> {
    let mut tx = pool.begin().await?;
    if let Some(id) = to_staff {
        let ok = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM staff WHERE id = $1 AND locked_at IS NULL) AS "ok!""#,
            id
        )
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Ok(Assign::NoTarget);
        }
        let on_page = sqlx::query_scalar!(
            r#"SELECT staff_on_page($1, c.channel_id) AS "ok!" FROM conversations c WHERE c.id = $2"#,
            id,
            conversation_id
        )
        .fetch_optional(&mut *tx)
        .await?;
        if on_page == Some(false) {
            return Ok(Assign::NoPage);
        }
    }
    if let Some(id) = to_team {
        let ok = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM assignment_teams WHERE id = $1) AS "ok!""#,
            id
        )
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Ok(Assign::NoTarget);
        }
    }
    let config = sqlx::query_scalar!(
        "SELECT a.id FROM conversations c
         JOIN assignment_configs a ON c.channel_id = ANY(a.channels)
         WHERE c.id = $1 AND a.mode = COALESCE((SELECT settings->>'mode' FROM assignment_settings), 'staff')",
        conversation_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    match apply(
        &mut tx,
        conversation_id,
        version,
        to_staff,
        to_team,
        Some(by),
        reason,
        config,
    )
    .await?
    {
        Applied::Done(c) => {
            tx.commit().await?;
            Ok(Assign::Done(*c))
        }
        Applied::Stale => {
            drop(tx);
            let now = select_conversations!(" WHERE c.id = $1", conversation_id)
                .fetch_optional(pool)
                .await?;
            Ok(now.map_or(Assign::NotFound, |c| Assign::Stale(c.into())))
        }
        Applied::NotFound => Ok(Assign::NotFound),
    }
}

enum Applied {
    Done(Box<ConversationDto>),
    Stale,
    NotFound,
}

/// The one place an owner changes: version check, history, realtime event.
#[allow(clippy::too_many_arguments)]
async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    conversation_id: i64,
    version: i32,
    to_staff: Option<i64>,
    to_team: Option<i64>,
    by: Option<i64>,
    reason: &str,
    config_id: Option<i64>,
) -> Result<Applied, sqlx::Error> {
    let Some(before) = sqlx::query!(
        "SELECT assignee_id, team_id, assignment_version FROM conversations WHERE id = $1 FOR UPDATE",
        conversation_id
    )
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(Applied::NotFound);
    };
    if before.assignment_version != version {
        return Ok(Applied::Stale);
    }
    let row = update_conversations!(
        "UPDATE conversations c SET assignee_id = $2, team_id = $3, assigned_at = now(),
             assignment_version = c.assignment_version + 1
         WHERE c.id = $1",
        conversation_id,
        to_staff,
        to_team,
    )
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query!(
        "INSERT INTO assignment_events (conversation_id, from_staff, to_staff, from_team, to_team, by_staff, reason, config_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        conversation_id,
        before.assignee_id,
        to_staff,
        before.team_id,
        to_team,
        by,
        reason,
        config_id,
    )
    .execute(&mut **tx)
    .await?;
    let conversation = ConversationDto::from(row);
    let event_id = format!(
        "conversation.assignment:{}:{}",
        conversation.id, conversation.assignment_version
    );
    let event = RealtimeEvent::ConversationAssignment {
        event_id: event_id.clone(),
        channel_id: conversation.channel_id.clone(),
        conversation: conversation.clone(),
        previous_assignee_id: before.assignee_id,
        previous_team_id: before.team_id,
    };
    insert_event(tx, &event_id, "conversation.assignment", conversation.id, &event).await?;
    Ok(Applied::Done(Box::new(conversation)))
}

pub async fn conversation(pool: &PgPool, conversation_id: i64) -> Result<Option<ConversationDto>, sqlx::Error> {
    Ok(select_conversations!(" WHERE c.id = $1", conversation_id)
        .fetch_optional(pool)
        .await?
        .map(Into::into))
}

/// "Chia hội thoại" on several conversations at once. `to` empty = "Chia theo tỉ lệ đã cài đặt": each by the
/// ratios of its page's configuration (Chia theo nhân viên), whoever is online; otherwise evenly among `to`.
/// One answer per conversation, in order: the conversation as it is now, or why it was not split.
pub async fn split(
    pool: &PgPool,
    ids: &[i64],
    to: &[i64],
    by: i64,
) -> Result<Vec<(i64, Result<ConversationDto, String>)>, sqlx::Error> {
    let s = settings(pool).await?;
    let cfgs = configs(pool).await?;
    let since = day_start(Utc::now());
    if !to.is_empty() {
        let open = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!" FROM staff WHERE id = ANY($1) AND locked_at IS NULL"#,
            to
        )
        .fetch_one(pool)
        .await?;
        if open != to.iter().collect::<HashSet<_>>().len() as i64 {
            let why = "Có nhân viên được chọn không còn, hoặc tài khoản đã bị khóa.";
            return Ok(ids.iter().map(|&id| (id, Err(why.to_string()))).collect());
        }
    }
    // Phân quyền page: the pages of those chosen, and of the members of each configuration used below.
    let mut pages = pages_of(pool, to).await?;
    // By configuration: its members in list order, with their shares of today.
    let mut shares: HashMap<i64, Vec<Candidate>> = HashMap::new();
    // "Chia đều" among those of `to` who may work on the page: the next one after the last given.
    let mut turn = 0usize;
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        let Some(c) = conversation(pool, id).await? else {
            out.push((id, Err("Không có hội thoại này.".to_string())));
            continue;
        };
        let (target, reason, config) = if to.is_empty() {
            // By the ratios of Chia theo ca while it is in use, else of Chia theo nhân viên.
            let (ratio_mode, mode_name) = if s.mode == "shift" {
                ("shift", "Chia theo ca")
            } else {
                ("staff", "Chia theo nhân viên")
            };
            let Some(cfg) = cfgs
                .iter()
                .find(|x| x.mode == ratio_mode && x.channels.contains(&c.channel_id))
            else {
                out.push((
                    id,
                    Err(format!("Page của hội thoại chưa nằm trong cấu hình {mode_name} nào.")),
                ));
                continue;
            };
            let cfg_id = cfg.id.unwrap_or_default();
            if let std::collections::hash_map::Entry::Vacant(slot) = shares.entry(cfg_id) {
                let rows = sqlx::query!(
                    r#"SELECT m.staff_id, COALESCE(m.ratio, 0)::int8 AS "ratio!",
                              (SELECT count(*) FROM assignment_events e
                               WHERE e.config_id = m.config_id AND e.to_staff = m.staff_id AND e.reason = ANY($2)
                                 AND e.at >= GREATEST(m.since, $3)) AS "got!"
                       FROM assignment_members m JOIN staff st ON st.id = m.staff_id
                       WHERE m.config_id = $1 AND m.member AND NOT m.paused AND st.locked_at IS NULL
                       ORDER BY m.position"#,
                    cfg_id,
                    SHARE_REASONS as &[&str],
                    since,
                )
                .fetch_all(pool)
                .await?;
                let ids: Vec<i64> = rows.iter().map(|r| r.staff_id).collect();
                pages.extend(pages_of(pool, &ids).await?);
                slot.insert(
                    rows.into_iter()
                        .map(|r| Candidate {
                            staff_id: r.staff_id,
                            ratio: r.ratio,
                            got: r.got,
                            load: 0,
                        })
                        .collect(),
                );
            }
            let list = &shares[&cfg_id];
            match pick_where(list, c.assignee_id, None, |m| {
                works_on(&pages, m.staff_id, &c.channel_id)
            }) {
                Some(k) => (list[k].staff_id, "auto", Some(cfg_id)),
                None => {
                    out.push((
                        id,
                        Err("Không có nhân viên nào nhận hội thoại trong cấu hình.".to_string()),
                    ));
                    continue;
                }
            }
        } else {
            let config = cfgs
                .iter()
                .find(|x| x.mode == s.mode && x.channels.contains(&c.channel_id))
                .and_then(|x| x.id);
            let Some(k) = (0..to.len())
                .map(|k| (turn + k) % to.len())
                .find(|&k| works_on(&pages, to[k], &c.channel_id))
            else {
                out.push((
                    id,
                    Err("Không nhân viên nào được chọn được giao page của hội thoại này.".to_string()),
                ));
                continue;
            };
            turn = k + 1;
            (to[k], "manual", config)
        };
        if c.assignee_id == Some(target) && c.team_id.is_none() {
            out.push((id, Ok(c)));
            continue;
        }
        let mut tx = pool.begin().await?;
        match apply(
            &mut tx,
            id,
            c.assignment_version,
            Some(target),
            None,
            Some(by),
            reason,
            config,
        )
        .await?
        {
            Applied::Done(now) => {
                tx.commit().await?;
                if let Some(list) = config.and_then(|k| shares.get_mut(&k))
                    && let Some(m) = list.iter_mut().find(|m| m.staff_id == target)
                {
                    m.got += 1;
                }
                out.push((id, Ok(*now)));
            }
            Applied::Stale => out.push((id, Err("Hội thoại vừa được người khác chia.".to_string()))),
            Applied::NotFound => out.push((id, Err("Không có hội thoại này.".to_string()))),
        }
    }
    Ok(out)
}

/// Newest first.
pub async fn history(pool: &PgPool, conversation_id: i64, limit: i64) -> Result<Vec<AssignmentEventDto>, sqlx::Error> {
    sqlx::query_as!(
        AssignmentEventDto,
        r#"SELECT e.id, fs.display_name AS "from_staff?", ts.display_name AS "to_staff?", ft.name AS "from_team?",
                  tt.name AS "to_team?", bs.display_name AS "by_staff?", e.reason, e.at
           FROM assignment_events e
           LEFT JOIN staff fs ON fs.id = e.from_staff
           LEFT JOIN staff ts ON ts.id = e.to_staff
           LEFT JOIN assignment_teams ft ON ft.id = e.from_team
           LEFT JOIN assignment_teams tt ON tt.id = e.to_team
           LEFT JOIN staff bs ON bs.id = e.by_staff
           WHERE e.conversation_id = $1
           ORDER BY e.id DESC LIMIT $2"#,
        conversation_id,
        limit,
    )
    .fetch_all(pool)
    .await
}

// ---------------------------------------------------------------------------------------------------------
// Theo dõi nhân viên, Báo cáo > Chia hội thoại

/// What someone sees in the statistics. `channels: None` = every page.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsScope {
    pub channels: Option<Vec<String>>,
    /// Shown even with nothing given: the list of the configurations in use.
    pub staff: Vec<i64>,
    pub teams: Vec<i64>,
}

/// Those with the [`ASSIGN`] right see every page; a leader (Trưởng nhóm, or "Được phép chia hội thoại") the pages
/// of their configurations in the mode in use. `None`: nobody else.
pub fn stats_scope_with(
    s: &AssignmentSettings,
    configs: &[AssignmentConfigDto],
    staff_id: i64,
    can_assign: bool,
) -> Option<StatsScope> {
    let in_use: Vec<&AssignmentConfigDto> = configs.iter().filter(|c| c.mode == s.mode).collect();
    let led = |c: &&AssignmentConfigDto| {
        c.members.iter().any(|m| m.staff_id == staff_id && m.leader)
            || c.teams
                .iter()
                .any(|t| t.members.iter().any(|m| m.staff_id == staff_id && m.leader))
    };
    let shown: Vec<&AssignmentConfigDto> = if can_assign {
        in_use
    } else if s.enabled {
        in_use.into_iter().filter(led).collect()
    } else {
        Vec::new()
    };
    if !can_assign && shown.is_empty() {
        return None;
    }
    let mut staff: Vec<i64> = shown
        .iter()
        .flat_map(|c| c.members.iter().filter(|m| m.member).map(|m| m.staff_id))
        .collect();
    staff.sort_unstable();
    staff.dedup();
    let teams = shown.iter().flat_map(|c| c.teams.iter().filter_map(|t| t.id)).collect();
    let channels = (!can_assign).then(|| {
        let mut v: Vec<String> = shown.iter().flat_map(|c| c.channels.iter().cloned()).collect();
        v.sort();
        v.dedup();
        v
    });
    Some(StatsScope { channels, staff, teams })
}

pub async fn stats_scope(pool: &PgPool, staff_id: i64, can_assign: bool) -> Result<Option<StatsScope>, sqlx::Error> {
    Ok(stats_scope_with(
        &settings(pool).await?,
        &configs(pool).await?,
        staff_id,
        can_assign,
    ))
}

/// Start of a day, Vietnam time.
pub fn vietnam_day(d: chrono::NaiveDate) -> DateTime<Utc> {
    vietnam()
        .from_local_datetime(&d.and_time(chrono::NaiveTime::MIN))
        .single()
        .map_or_else(Utc::now, |t| t.with_timezone(&Utc))
}

/// Báo cáo > Lịch sử nhận / chuyển hội thoại and Theo dõi nhân viên, by person and by team (see
/// [`contracts::AssignmentStatDto`]). "Đã chia" and "Đã chuyển" are of `[from, to)`; "Trạng thái" is now. A person
/// given the same conversation twice in the range counts it once, by the first time.
pub async fn stats(
    pool: &PgPool,
    scope: &StatsScope,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<AssignmentStatsDto, sqlx::Error> {
    let mut tx = crate::report_tx(pool).await?;
    let all = scope.channels.is_none();
    let channels = scope.channels.clone().unwrap_or_default();
    let staff = sqlx::query_as!(
        AssignmentStatDto,
        r#"WITH given AS (
               SELECT DISTINCT ON (e.conversation_id, e.to_staff) e.conversation_id, e.to_staff AS who, e.at,
                      e.from_staff AS came_from, c.first_inbound_at
               FROM assignment_events e JOIN conversations c ON c.id = e.conversation_id
               WHERE e.to_staff IS NOT NULL AND e.at >= $1 AND e.at < $2 AND ($3 OR c.channel_id = ANY($4))
               ORDER BY e.conversation_id, e.to_staff, e.at, e.id
           ), got AS (
               SELECT g.who,
                      count(*) AS assigned,
                      count(*) FILTER (WHERE g.first_inbound_at >= $1) AS new_customers,
                      count(*) FILTER (WHERE g.came_from IS NOT NULL AND g.came_from <> g.who) AS from_others,
                      count(*) FILTER (WHERE EXISTS (SELECT 1 FROM messages m WHERE m.conversation_id = g.conversation_id
                                                     AND m.staff_id = g.who AND m.sent_at >= g.at)) AS handled
               FROM given g
               GROUP BY g.who
           ), moved AS (
               SELECT e.from_staff AS who,
                      count(*) FILTER (WHERE e.by_staff IS NULL AND e.reason IN ('auto', 'returning')) AS offline,
                      count(*) FILTER (WHERE e.by_staff IS NULL AND e.reason IN ('reclaim', 'return')) AS late,
                      count(*) FILTER (WHERE e.by_staff IS NOT NULL) AS manual
               FROM assignment_events e JOIN conversations c ON c.id = e.conversation_id
               WHERE e.from_staff IS NOT NULL AND e.to_staff IS DISTINCT FROM e.from_staff
                 AND e.at >= $1 AND e.at < $2 AND ($3 OR c.channel_id = ANY($4))
               GROUP BY e.from_staff
           ), held AS (
               SELECT c.assignee_id AS who, count(*) AS holding,
                      count(*) FILTER (WHERE c.last_message_direction = 'inbound' AND c.unread_count = 0)
                          AS processing,
                      count(*) FILTER (WHERE c.unread_count > 0) AS unhandled
               FROM conversations c
               WHERE c.assignee_id IS NOT NULL AND ($3 OR c.channel_id = ANY($4))
               GROUP BY c.assignee_id
           )
           SELECT s.id AS "id!", s.display_name AS "name!", s.username AS "username?",
                  COALESCE(g.assigned, 0) AS "assigned!", COALESCE(g.new_customers, 0) AS "new_customers!",
                  COALESCE(g.from_others, 0) AS "from_others!", COALESCE(g.handled, 0) AS "handled!",
                  COALESCE(m.offline, 0) AS "moved_offline!", COALESCE(m.late, 0) AS "moved_late!",
                  COALESCE(m.manual, 0) AS "moved_manual!",
                  COALESCE(h.holding, 0) AS "holding!", COALESCE(h.processing, 0) AS "processing!",
                  COALESCE(h.unhandled, 0) AS "unhandled!"
           FROM staff s
           LEFT JOIN got g ON g.who = s.id
           LEFT JOIN moved m ON m.who = s.id
           LEFT JOIN held h ON h.who = s.id
           WHERE g.who IS NOT NULL OR m.who IS NOT NULL OR h.who IS NOT NULL OR s.id = ANY($5)
           ORDER BY 4 DESC, 11 DESC, s.display_name, s.id"#,
        from,
        to,
        all,
        &channels,
        &scope.staff,
    )
    .fetch_all(&mut *tx)
    .await?;
    let teams = sqlx::query_as!(
        AssignmentStatDto,
        r#"WITH given AS (
               SELECT DISTINCT ON (e.conversation_id, e.to_team) e.conversation_id, e.to_team AS who, e.at,
                      e.from_team AS came_from, c.first_inbound_at
               FROM assignment_events e JOIN conversations c ON c.id = e.conversation_id
               WHERE e.to_team IS NOT NULL AND e.at >= $1 AND e.at < $2 AND ($3 OR c.channel_id = ANY($4))
               ORDER BY e.conversation_id, e.to_team, e.at, e.id
           ), got AS (
               SELECT g.who,
                      count(*) AS assigned,
                      count(*) FILTER (WHERE g.first_inbound_at >= $1) AS new_customers,
                      count(*) FILTER (WHERE g.came_from IS NOT NULL AND g.came_from <> g.who) AS from_others,
                      count(*) FILTER (WHERE EXISTS (SELECT 1 FROM messages m WHERE m.conversation_id = g.conversation_id
                                                     AND m.staff_id IS NOT NULL AND m.sent_at >= g.at)) AS handled
               FROM given g
               GROUP BY g.who
           ), moved AS (
               SELECT e.from_team AS who,
                      count(*) FILTER (WHERE e.by_staff IS NULL AND e.reason IN ('auto', 'returning')) AS offline,
                      count(*) FILTER (WHERE e.by_staff IS NULL AND e.reason IN ('reclaim', 'return')) AS late,
                      count(*) FILTER (WHERE e.by_staff IS NOT NULL) AS manual
               FROM assignment_events e JOIN conversations c ON c.id = e.conversation_id
               WHERE e.from_team IS NOT NULL AND e.to_team IS DISTINCT FROM e.from_team
                 AND e.at >= $1 AND e.at < $2 AND ($3 OR c.channel_id = ANY($4))
               GROUP BY e.from_team
           ), held AS (
               SELECT c.team_id AS who, count(*) AS holding,
                      count(*) FILTER (WHERE c.last_message_direction = 'inbound' AND c.unread_count = 0)
                          AS processing,
                      count(*) FILTER (WHERE c.unread_count > 0) AS unhandled
               FROM conversations c
               WHERE c.team_id IS NOT NULL AND ($3 OR c.channel_id = ANY($4))
               GROUP BY c.team_id
           )
           SELECT t.id AS "id!", t.name AS "name!", NULL::text AS "username?",
                  COALESCE(g.assigned, 0) AS "assigned!", COALESCE(g.new_customers, 0) AS "new_customers!",
                  COALESCE(g.from_others, 0) AS "from_others!", COALESCE(g.handled, 0) AS "handled!",
                  COALESCE(m.offline, 0) AS "moved_offline!", COALESCE(m.late, 0) AS "moved_late!",
                  COALESCE(m.manual, 0) AS "moved_manual!",
                  COALESCE(h.holding, 0) AS "holding!", COALESCE(h.processing, 0) AS "processing!",
                  COALESCE(h.unhandled, 0) AS "unhandled!"
           FROM assignment_teams t
           LEFT JOIN got g ON g.who = t.id
           LEFT JOIN moved m ON m.who = t.id
           LEFT JOIN held h ON h.who = t.id
           WHERE g.who IS NOT NULL OR m.who IS NOT NULL OR h.who IS NOT NULL OR t.id = ANY($5)
           ORDER BY 4 DESC, 11 DESC, t.name, t.id"#,
        from,
        to,
        all,
        &channels,
        &scope.teams,
    )
    .fetch_all(&mut *tx)
    .await?;
    let customers = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE d.first >= $1) AS "new!", count(*) FILTER (WHERE d.first < $1) AS "old!"
           FROM (SELECT DISTINCT e.conversation_id, c.first_inbound_at AS first
                 FROM assignment_events e JOIN conversations c ON c.id = e.conversation_id
                 WHERE (e.to_staff IS NOT NULL OR e.to_team IS NOT NULL) AND e.at >= $1 AND e.at < $2
                   AND ($3 OR c.channel_id = ANY($4))) d"#,
        from,
        to,
        all,
        &channels,
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(AssignmentStatsDto {
        from,
        to,
        new_customers: customers.new,
        old_customers: customers.old,
        staff,
        teams,
    })
}

// ---------------------------------------------------------------------------------------------------------
// Presence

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

// ---------------------------------------------------------------------------------------------------------
// The automatic split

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
    let mut tx = pool.begin().await?;
    let locked = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock($1, $2::int8::int4) AS "ok!""#,
        LOCK_SPACE,
        config_id
    )
    .fetch_one(&mut *tx)
    .await?;
    if !locked {
        return Ok(0);
    }
    let Some(c) = sqlx::query!("SELECT mode, channels FROM assignment_configs WHERE id = $1", config_id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(0);
    };
    // Before any split: what someone holds on a page that was taken away from them goes back to the waiting list
    // (of its team, if any), whatever the mode, so that a customer does not wait on someone who cannot open it.
    let released = release_off_page(&mut tx, config_id, &c.channels).await?;
    let changed = released
        + match c.mode.as_str() {
            "staff" => staff_split(&mut tx, &Rules::staff(s), config_id, &c.channels).await?,
            "shift" => staff_split(&mut tx, &Rules::shift(s), config_id, &c.channels).await?,
            "team" => team_split(&mut tx, config_id, &c.channels).await?,
            _ => manual_return(&mut tx, s, config_id, &c.channels).await?,
        };
    tx.commit().await?;
    Ok(changed)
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
async fn pages_of(pool: &PgPool, ids: &[i64]) -> Result<Pages, sqlx::Error> {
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

fn works_on(pages: &Pages, staff_id: i64, channel: &str) -> bool {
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
    for w in late {
        if let Applied::Done(_) = apply(tx, w.id, w.version, None, None, None, "return", Some(config_id)).await? {
            changed += 1;
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: i64, ratio: i64) -> Candidate {
        Candidate {
            staff_id: id,
            ratio,
            got: 0,
            load: 0,
        }
    }

    #[test]
    fn ratios_two_one_one() {
        let mut c = vec![cand(1, 2), cand(2, 1), cand(3, 1)];
        let mut order = Vec::new();
        for _ in 0..8 {
            let i = pick(&c, None, None).unwrap();
            c[i].got += 1;
            order.push(c[i].staff_id);
        }
        assert_eq!(order, [1, 2, 3, 1, 1, 2, 3, 1]);
        assert_eq!(c.iter().map(|c| c.got).collect::<Vec<_>>(), [4, 2, 2]);
    }

    #[test]
    fn skips_excluded_full_and_zero() {
        let mut c = vec![cand(1, 1), cand(2, 0), cand(3, 1)];
        c[2].load = 5;
        assert_eq!(pick(&c, None, Some(5)), Some(0));
        assert_eq!(pick(&c, Some(1), Some(5)), None);
        assert_eq!(pick(&c, Some(1), None), Some(2));
    }

    #[test]
    fn window_wraps_midnight() {
        let at = |h: u32, m: u32| {
            vietnam()
                .with_ymd_and_hms(2026, 12, 18, h, m, 0)
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };
        assert!(in_window(at(7, 0), 7 * 60, 23 * 60 + 55));
        assert!(!in_window(at(23, 55), 7 * 60, 23 * 60 + 55));
        assert!(in_window(at(1, 0), 22 * 60, 6 * 60));
        assert!(!in_window(at(12, 0), 22 * 60, 6 * 60));
        assert_eq!(day_start(at(0, 30)), at(0, 0));
    }

    fn setup(mode: &str) -> (AssignmentSettings, Vec<AssignmentConfigDto>) {
        let s = AssignmentSettings {
            enabled: true,
            mode: mode.into(),
            ..Default::default()
        };
        let member = |id, leader| AssignmentMemberDto {
            staff_id: id,
            member: true,
            leader,
            ratio: Some(1),
            paused: false,
            since: None,
            days_off: Vec::new(),
        };
        let configs = vec![AssignmentConfigDto {
            id: Some(1),
            mode: mode.into(),
            name: "A".into(),
            channels: vec!["a".into()],
            transfer_enabled: true,
            transfer_staff: vec![10, 11],
            members: vec![member(10, false), member(11, false), member(12, true)],
            teams: vec![AssignmentTeamDto {
                id: Some(5),
                name: "T".into(),
                ratio: Some(1),
                members: vec![
                    TeamMemberDto {
                        staff_id: 10,
                        leader: false,
                    },
                    TeamMemberDto {
                        staff_id: 12,
                        leader: true,
                    },
                ],
            }],
            shifts: Vec::new(),
        }];
        (s, configs)
    }

    #[test]
    fn who_sees_what() {
        let all = ["a".to_string(), "b".to_string()];
        let (mut s, configs) = setup("staff");
        // Member: own conversations, and page b, which is in no configuration.
        let v = visibility_with(&s, &configs, 10, false, &all);
        assert_eq!(v.channels, ["b"]);
        assert!(v.sees("a", Some(10), None) && !v.sees("a", Some(11), None) && !v.sees("a", None, None));
        // Leader: the whole configuration.
        assert_eq!(visibility_with(&s, &configs, 12, false, &all).channels, ["a", "b"]);
        // Not in the list.
        assert_eq!(visibility_with(&s, &configs, 99, false, &all).channels, ["b"]);
        s.staff.outsiders_see_all = true;
        assert_eq!(visibility_with(&s, &configs, 99, false, &all).channels, ["a", "b"]);
        s.staff.unconfigured_visible = false;
        assert!(visibility_with(&s, &configs, 10, false, &all).channels.is_empty());
        assert!(visibility_with(&s, &configs, 10, true, &all).all);
        s.enabled = false;
        assert!(visibility_with(&s, &configs, 10, false, &all).all);

        let (s, configs) = setup("team");
        let v = visibility_with(&s, &configs, 10, false, &all);
        assert_eq!(
            (v.channels.as_slice(), v.teams.as_slice()),
            (&[] as &[String], &[5i64][..])
        );
        assert!(v.sees("a", None, Some(5)));
        assert_eq!(visibility_with(&s, &configs, 12, false, &all).channels, ["a"]);
    }

    #[test]
    fn who_may_assign() {
        let (s, configs) = setup("staff");
        assert_eq!(power_with(&s, &configs, 1, true, "a", None), Power::Any);
        assert_eq!(power_with(&s, &configs, 12, false, "a", None), Power::Any);
        assert_eq!(
            power_with(&s, &configs, 10, false, "a", Some(10)),
            Power::Transfer(vec![11])
        );
        assert_eq!(power_with(&s, &configs, 10, false, "a", Some(11)), Power::Nothing);
        assert_eq!(power_with(&s, &configs, 12, false, "b", None), Power::Nothing);
    }

    #[test]
    fn who_sees_the_statistics() {
        let (mut s, configs) = setup("staff");
        // The right: every page, the list of every configuration in use.
        let all = stats_scope_with(&s, &configs, 1, true).unwrap();
        assert_eq!((all.channels, all.staff, all.teams), (None, vec![10, 11, 12], vec![5]));
        // A leader: the pages of their configuration.
        let leader = stats_scope_with(&s, &configs, 12, false).unwrap();
        assert_eq!(leader.channels, Some(vec!["a".to_string()]));
        // A member is not shown them, and nobody without the right while the split is off.
        assert_eq!(stats_scope_with(&s, &configs, 10, false), None);
        s.enabled = false;
        assert_eq!(stats_scope_with(&s, &configs, 12, false), None);
        assert!(stats_scope_with(&s, &configs, 1, true).is_some());
        // Configurations of another mode are left out.
        s.enabled = true;
        s.mode = "manual".into();
        assert_eq!(stats_scope_with(&s, &configs, 12, false), None);
        assert!(stats_scope_with(&s, &configs, 1, true).unwrap().staff.is_empty());
    }
}
