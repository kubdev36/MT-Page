//! Theo dõi nhân viên, Báo cáo > Chia hội thoại.

use chrono::{DateTime, TimeZone, Utc};
use contracts::{AssignmentConfigDto, AssignmentSettings, AssignmentStatDto, AssignmentStatsDto};
use sqlx::PgPool;

use super::*;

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
