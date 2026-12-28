//! Who sees which conversations while the split is on, and who may give them to whom.

use std::collections::HashSet;

use contracts::{AssignmentConfigDto, AssignmentSettings, AssignmentTeamDto, ConversationDto};
use sqlx::PgPool;

use super::*;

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

/// [`owner`] of the conversation of an appointment (Lịch hẹn).
pub async fn appointment_owner(
    pool: &PgPool,
    appointment_id: i64,
) -> Result<Option<(String, Option<i64>, Option<i64>)>, sqlx::Error> {
    Ok(sqlx::query!(
        "SELECT c.channel_id, c.assignee_id, c.team_id FROM appointments a JOIN conversations c ON c.id = a.conversation_id WHERE a.id = $1",
        appointment_id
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
