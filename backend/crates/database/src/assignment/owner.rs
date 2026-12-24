//! Changing a conversation's owner by hand: one at a time ([`assign`]) or many ([`split`]), and the history.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use contracts::{AssignmentEventDto, ConversationDto, RealtimeEvent};
use sqlx::{PgPool, Postgres, Transaction};

use crate::labels::insert_event;

use super::*;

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

pub(super) enum Applied {
    Done(Box<ConversationDto>),
    Stale,
    NotFound,
}

/// The one place an owner changes: version check, history, realtime event.
#[allow(clippy::too_many_arguments)]
pub(super) async fn apply(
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
