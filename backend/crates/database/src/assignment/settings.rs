//! Cài đặt > Chia hội thoại: the configurations, their members, shifts and teams, checked and saved.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use contracts::{
    AssignmentConfigDto, AssignmentMemberDto, AssignmentSettings, AssignmentSetupDto, AssignmentShiftDto,
    AssignmentTeamDto, RealtimeEvent, TeamMemberDto,
};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{errors::sqlstate, labels::insert_event};

use super::*;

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

/// The version is read before the configurations: a save in between then gives an old version with the new
/// configurations, so the next save is refused as stale rather than let through.
pub async fn setup(pool: &PgPool) -> Result<AssignmentSetupDto, sqlx::Error> {
    let row = sqlx::query!("SELECT settings, updated_at FROM assignment_settings")
        .fetch_optional(pool)
        .await?;
    let version = row.as_ref().map(|r| r.updated_at.timestamp_micros());
    let settings = row
        .and_then(|r| serde_json::from_value(r.settings).ok())
        .unwrap_or_default();
    Ok(AssignmentSetupDto {
        settings,
        configs: configs(pool).await?,
        version,
    })
}

#[derive(Debug, PartialEq)]
pub enum Save {
    Saved,
    /// Shown as is to the person saving.
    Invalid(String),
    /// Someone saved after the version sent: nothing was changed.
    Stale,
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
    let current = sqlx::query_scalar!("SELECT updated_at FROM assignment_settings FOR UPDATE")
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(sent) = setup.version
        && current.map(|at| at.timestamp_micros()) != Some(sent)
    {
        return Ok(Save::Stale);
    }
    let settings = serde_json::to_value(&setup.settings).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    sqlx::query!(
        // Always later than the last save, so each save has its own version: now() is when the transaction began,
        // which for a save that waited on the lock can be before the one it waited for.
        "UPDATE assignment_settings SET settings = $1, updated_at = greatest(clock_timestamp(), updated_at + interval '1 microsecond')",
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
