//! Chia hội thoại (conversation assignment), like Vpage.
//! `GET|PUT /assignment`: Cài đặt > Chia hội thoại (right settings.assignment; 400 with a message when it cannot be saved).
//! `GET /assignment/me`: what the inbox needs to know about the person signed in; `PUT /assignment/me/receiving`:
//! "Bắt đầu / Ngừng nhận hội thoại"; `POST /assignment/presence`: the open inbox says it is there.
//! `GET /assignment/people`: everyone conversations can go to, with who is online.
//! `GET|POST /conversations/{id}/assignment`: who has it and its history; give it to someone (409 when someone else
//! changed it first, with how it is now). `POST /assignment/split`: several at once.
//! `GET /assignment/stats?from=&to=&channels=`: Theo dõi nhân viên / Báo cáo > Lịch sử nhận / chuyển hội thoại.
//! The split itself runs in the worker (database::assignment::sweep).

use actix_web::{HttpResponse, get, post, put, web};
use contracts::{AssignmentSetupDto, ConversationDto};
use database::assignment::{self, Assign, Power, Save};
use serde::Deserialize;

use crate::{auth::Me, conversations::db_error, state::AppState};

const HISTORY: i64 = 50;
const MAX_SPLIT: usize = 500;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(get_setup)
        .service(put_setup)
        .service(mine)
        .service(set_receiving)
        .service(presence)
        .service(people)
        .service(split)
        .service(stats)
        .service(conversation)
        .service(assign);
}

fn no_right(message: &str) -> HttpResponse {
    HttpResponse::Forbidden().json(serde_json::json!({ "error": "no right", "message": message }))
}

/// Phân quyền page: these routes load a conversation by id alone, so the page is checked here. A conversation of a
/// page someone is not given is, for them, not there (404), as everywhere else.
fn on_my_pages(state: &AppState, me: &Me, channel: &str) -> bool {
    state.allowed_pages(&me.0).iter().any(|c| c == channel)
}

fn invalid(message: &str) -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }))
}

#[get("/assignment")]
async fn get_setup(state: web::Data<AppState>, me: Me) -> HttpResponse {
    if !me.0.can(assignment::SETTINGS) {
        return no_right("Nhóm quyền của bạn không được cài đặt chia hội thoại.");
    }
    setup_answer(&state).await
}

async fn setup_answer(state: &AppState) -> HttpResponse {
    match assignment::setup(&state.pg).await {
        Ok(setup) => HttpResponse::Ok().json(serde_json::json!({
            "settings": setup.settings,
            "configs": setup.configs,
            "channels": state.channels.ids().as_slice(),
        })),
        Err(e) => db_error("assignment.setup", e),
    }
}

#[put("/assignment")]
async fn put_setup(state: web::Data<AppState>, me: Me, body: web::Json<AssignmentSetupDto>) -> HttpResponse {
    if !me.0.can(assignment::SETTINGS) {
        return no_right("Nhóm quyền của bạn không được cài đặt chia hội thoại.");
    }
    match assignment::save(&state.pg, &body, &state.channels.ids()).await {
        Ok(Save::Saved) => {
            state.assignment_saved();
            setup_answer(&state).await
        }
        Ok(Save::Invalid(why)) => invalid(&why),
        Ok(Save::Stale) => HttpResponse::Conflict().json(serde_json::json!({
            "error": "stale",
            "message": "Người khác vừa lưu cài đặt chia hội thoại. Hãy tải lại để xem thay đổi của họ rồi làm lại.",
        })),
        Err(e) => db_error("assignment.save", e),
    }
}

#[get("/assignment/me")]
async fn mine(state: web::Data<AppState>, me: Me) -> HttpResponse {
    let work = async {
        let s = assignment::settings(&state.pg).await?;
        let configs = assignment::configs(&state.pg).await?;
        let vis = state.visibility(&me.0).await?;
        let receiving = assignment::receiving(&state.pg, me.0.id).await?;
        Ok::<_, sqlx::Error>((s, configs, vis, receiving))
    };
    let (s, configs, vis, receiving) = match work.await {
        Ok(v) => v,
        Err(e) => return db_error("assignment.me", e),
    };
    let id = me.0.id;
    let in_use: Vec<_> = configs.iter().filter(|c| c.mode == s.mode).collect();
    let member = in_use
        .iter()
        .any(|c| c.members.iter().any(|m| m.staff_id == id && m.member));
    let leader = in_use.iter().any(|c| {
        c.members.iter().any(|m| m.staff_id == id && m.leader)
            || c.teams
                .iter()
                .any(|t| t.members.iter().any(|m| m.staff_id == id && m.leader))
    });
    let teams: Vec<_> = in_use
        .iter()
        .flat_map(|c| c.teams.iter())
        .filter_map(|t| Some(serde_json::json!({ "id": t.id?, "name": t.name })))
        .collect();
    HttpResponse::Ok().json(serde_json::json!({
        "staffId": id,
        "enabled": s.enabled,
        "mode": s.mode,
        // The button "Bắt đầu / Ngừng nhận hội thoại" is shown.
        "selfStatus": s.enabled
            && ((s.mode == "staff" && s.staff.self_status) || (s.mode == "shift" && s.shift.self_status))
            && member,
        "receiving": receiving,
        "canAssign": me.0.can(assignment::ASSIGN) || (s.enabled && leader),
        // Theo dõi nhân viên (GET /assignment/stats answers).
        "seesStats": assignment::stats_scope_with(&s, &configs, id, me.0.can(assignment::ASSIGN)).is_some(),
        "visibility": { "all": vis.all, "channels": vis.channels, "teams": vis.teams },
        "teams": teams,
    }))
}

#[derive(Deserialize)]
struct ReceivingInput {
    receiving: bool,
}

#[put("/assignment/me/receiving")]
async fn set_receiving(state: web::Data<AppState>, me: Me, body: web::Json<ReceivingInput>) -> HttpResponse {
    match assignment::set_receiving(&state.pg, me.0.id, body.receiving).await {
        Ok(()) => HttpResponse::NoContent().finish(),
        Err(e) => db_error("assignment.receiving", e),
    }
}

#[derive(Deserialize)]
struct PresenceInput {
    active: bool,
}

#[post("/assignment/presence")]
async fn presence(state: web::Data<AppState>, me: Me, body: web::Json<PresenceInput>) -> HttpResponse {
    match assignment::report_presence(&state.pg, me.0.id, body.active).await {
        Ok(()) => HttpResponse::NoContent().finish(),
        Err(e) => db_error("assignment.presence", e),
    }
}

/// Everyone, for any signed-in person: the inbox names who replied and who holds a conversation. Login names and
/// permission groups only for those who split or manage (as in Vpage, where an agent sees other people's names
/// only); who is online stays, for an agent allowed to hand a conversation on.
#[get("/assignment/people")]
async fn people(state: web::Data<AppState>, me: Me) -> HttpResponse {
    let work = async {
        let s = assignment::settings(&state.pg).await?;
        let configs = assignment::configs(&state.pg).await?;
        let items = assignment::people(&state.pg, s.staff.away_minutes).await?;
        Ok::<_, sqlx::Error>((configs, items))
    };
    match work.await {
        Ok((configs, mut items)) => {
            if !sees_staff_details(&me, &configs) {
                for p in &mut items {
                    p.username.clear();
                    p.group_name.clear();
                }
            }
            HttpResponse::Ok().json(serde_json::json!({ "items": items }))
        }
        Err(e) => db_error("assignment.people", e),
    }
}

/// A director, whoever may split conversations, set the split up or manage staff, and a team leader of any setup.
fn sees_staff_details(me: &Me, configs: &[contracts::AssignmentConfigDto]) -> bool {
    let id = me.0.id;
    me.0.role == database::staff::Role::Director
        || [
            assignment::ASSIGN,
            assignment::SETTINGS,
            database::permission_groups::STAFF_MANAGE,
        ]
        .iter()
        .any(|r| me.0.can(r))
        || configs.iter().any(|c| {
            c.members.iter().any(|m| m.staff_id == id && m.leader)
                || c.teams
                    .iter()
                    .any(|t| t.members.iter().any(|m| m.staff_id == id && m.leader))
        })
}

/// What `me` may do with this conversation's owner.
async fn power(state: &AppState, me: &Me, c: &ConversationDto) -> Result<Power, sqlx::Error> {
    let s = assignment::settings(&state.pg).await?;
    let configs = assignment::configs(&state.pg).await?;
    Ok(assignment::power_with(
        &s,
        &configs,
        me.0.id,
        me.0.can(assignment::ASSIGN),
        &c.channel_id,
        c.assignee_id,
    ))
}

#[get("/conversations/{id}/assignment")]
async fn conversation(state: web::Data<AppState>, me: Me, path: web::Path<i64>) -> HttpResponse {
    let id = path.into_inner();
    let work = async {
        let Some(c) = assignment::conversation(&state.pg, id)
            .await?
            .filter(|c| on_my_pages(&state, &me, &c.channel_id))
        else {
            return Ok(None);
        };
        let power = match power(&state, &me, &c).await? {
            // Only those who may work on its page (Phân quyền page).
            Power::Transfer(to) => Power::Transfer(assignment::on_page(&state.pg, &to, &c.channel_id).await?),
            p => p,
        };
        let history = assignment::history(&state.pg, id, HISTORY).await?;
        Ok::<_, sqlx::Error>(Some((c, power, history)))
    };
    match work.await {
        Ok(Some((c, power, history))) => {
            let (can, to) = match power {
                Power::Any => ("any", Vec::new()),
                Power::Transfer(to) => ("transfer", to),
                Power::Nothing => ("none", Vec::new()),
            };
            HttpResponse::Ok().json(serde_json::json!({
                "conversation": c,
                "can": can,
                // With "transfer": the only ones it may go to.
                "to": to,
                "history": history,
            }))
        }
        Ok(None) => crate::conversations::not_found(),
        Err(e) => db_error("assignment.conversation", e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignInput {
    staff_id: Option<i64>,
    team_id: Option<i64>,
    /// `assignmentVersion` as the person saw it.
    version: i32,
}

#[post("/conversations/{id}/assignment")]
async fn assign(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    body: web::Json<AssignInput>,
) -> HttpResponse {
    let id = path.into_inner();
    if body.staff_id.is_some() && body.team_id.is_some() {
        return invalid("Chỉ chia cho một nhân viên hoặc một nhóm.");
    }
    let c = match assignment::conversation(&state.pg, id).await {
        Ok(Some(c)) if on_my_pages(&state, &me, &c.channel_id) => c,
        Ok(_) => return crate::conversations::not_found(),
        Err(e) => return db_error("assignment.assign", e),
    };
    let reason = match power(&state, &me, &c).await {
        Ok(Power::Any) => "manual",
        Ok(Power::Transfer(to)) if body.team_id.is_none() && body.staff_id.is_some_and(|s| to.contains(&s)) => {
            "transfer"
        }
        Ok(Power::Transfer(_)) => {
            return no_right("Bạn chỉ được chuyển hội thoại của mình cho nhân viên trong danh sách chuyển/nhận.");
        }
        Ok(Power::Nothing) => return no_right("Bạn không được chia hội thoại này."),
        Err(e) => return db_error("assignment.assign", e),
    };
    match assignment::assign(
        &state.pg,
        id,
        body.version,
        body.staff_id,
        body.team_id,
        me.0.id,
        reason,
    )
    .await
    {
        Ok(Assign::Done(c)) => HttpResponse::Ok().json(c),
        Ok(Assign::Stale(c)) => HttpResponse::Conflict().json(serde_json::json!({
            "error": "stale",
            "message": "Hội thoại vừa được người khác chia. Hãy xem lại.",
            "conversation": c,
        })),
        Ok(Assign::NotFound) => crate::conversations::not_found(),
        Ok(Assign::NoTarget) => invalid("Nhân viên hoặc nhóm này không còn, hoặc tài khoản đã bị khóa."),
        Ok(Assign::NoPage) => {
            invalid("Nhân viên này chưa được giao page của hội thoại (Cài đặt › Nhân viên › Pages quản lý).")
        }
        Err(e) => db_error("assignment.assign", e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SplitInput {
    conversation_ids: Vec<i64>,
    /// Empty = "Chia theo tỉ lệ đã cài đặt".
    #[serde(default)]
    staff_ids: Vec<i64>,
}

/// Right conversation.assign only: leaders assign one conversation at a time.
#[post("/assignment/split")]
async fn split(state: web::Data<AppState>, me: Me, body: web::Json<SplitInput>) -> HttpResponse {
    if !me.0.can(assignment::ASSIGN) {
        return no_right("Nhóm quyền của bạn không được chia hội thoại hàng loạt.");
    }
    if body.conversation_ids.is_empty() || body.conversation_ids.len() > MAX_SPLIT {
        return invalid(&format!("Hãy chọn từ 1 đến {MAX_SPLIT} hội thoại."));
    }
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("assignment.split", e),
    };
    // Only those this person sees: the others are answered as not found.
    let mut ids = Vec::new();
    let mut hidden = Vec::new();
    for &id in &body.conversation_ids {
        match assignment::owner(&state.pg, id).await {
            Ok(Some((ch, a, t))) if vis.sees(&ch, a, t) && on_my_pages(&state, &me, &ch) => ids.push(id),
            Ok(_) => hidden.push(id),
            Err(e) => return db_error("assignment.split", e),
        }
    }
    match assignment::split(&state.pg, &ids, &body.staff_ids, me.0.id).await {
        Ok(results) => {
            let items: Vec<_> = results
                .into_iter()
                .map(|(id, r)| match r {
                    Ok(c) => serde_json::json!({ "id": id, "conversation": c }),
                    Err(why) => serde_json::json!({ "id": id, "error": why }),
                })
                .chain(
                    hidden
                        .into_iter()
                        .map(|id| serde_json::json!({ "id": id, "error": "Không có hội thoại này." })),
                )
                .collect();
            HttpResponse::Ok().json(serde_json::json!({ "items": items }))
        }
        Err(e) => db_error("assignment.split", e),
    }
}

#[derive(Deserialize)]
struct StatsQuery {
    /// Days, Vietnam time, both included. Default: today.
    from: Option<chrono::NaiveDate>,
    to: Option<chrono::NaiveDate>,
    /// "Chọn page": comma separated. Absent: every page the person may see.
    channels: Option<String>,
}

/// The longest range of one request: a year back from today ("12 tháng"), both days included.
const STATS_DAYS: i64 = 367;

/// Theo dõi nhân viên and Báo cáo > Lịch sử nhận / chuyển hội thoại: those with the right conversation.assign see
/// every page, leaders the pages of their configurations, nobody else (403).
#[get("/assignment/stats")]
async fn stats(state: web::Data<AppState>, me: Me, q: web::Query<StatsQuery>) -> HttpResponse {
    let today = (chrono::Utc::now() + chrono::Duration::hours(7)).date_naive();
    let (from, to) = (q.from.unwrap_or(today), q.to.unwrap_or(today));
    if to < from {
        return invalid("Ngày bắt đầu phải trước ngày kết thúc.");
    }
    if (to - from).num_days() >= STATS_DAYS {
        return invalid("Chỉ xem được tối đa 1 năm một lần.");
    }
    let mut scope = match assignment::stats_scope(&state.pg, me.0.id, me.0.can(assignment::ASSIGN)).await {
        Ok(Some(s)) => s,
        Ok(None) => return no_right("Chỉ Trưởng nhóm và người được chia hội thoại mới xem được số liệu này."),
        Err(e) => return db_error("assignment.stats", e),
    };
    // Phân quyền page: never a page the person may not work on.
    let allowed = state.allowed_pages(&me.0);
    scope.channels = Some(match scope.channels {
        None => allowed,
        Some(seen) => seen.into_iter().filter(|c| allowed.contains(c)).collect(),
    });
    if let Some(picked) = q.channels.as_deref() {
        // Only pages the person may see stay.
        let picked: Vec<String> = picked
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(String::from)
            .collect();
        scope.channels = Some(match scope.channels {
            None => picked,
            Some(allowed) => picked.into_iter().filter(|c| allowed.contains(c)).collect(),
        });
    }
    let (start, end) = (
        assignment::vietnam_day(from),
        assignment::vietnam_day(to + chrono::Duration::days(1)),
    );
    match assignment::stats(&state.pg, &scope, start, end).await {
        Ok(stats) => HttpResponse::Ok().json(stats),
        Err(e) => crate::conversations::report_error("assignment.stats", e),
    }
}
