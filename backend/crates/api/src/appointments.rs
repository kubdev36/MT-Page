//! Lịch hẹn (nhắc khách), as in Vpage.
//! `GET|POST /conversations/{id}/appointments`: those of a conversation; add one (201).
//! `GET /appointments?tab=all|upcoming|done|overdue|cancelled`: the person's own (made by them or told), with how many
//! each tab has. `GET /appointments/waiting`: how many not finished the person is told of ("Lịch nhắc hẹn").
//! `GET /appointments/open`: the ⏰ marks of the conversation list.
//! `PUT /appointments/{id}`: change one not finished. `POST /appointments/{id}/done|cancel`: finish it.
//! 400 invalid (with a message to show), 404 not in scope, 409 finished already (with its status).
//! The worker tells the recipients when one is due (database::appointments::sweep).

use actix_web::{HttpResponse, get, post, put, web};
use chrono::{DateTime, Duration, Utc};
use contracts::{AppointmentInput, Repeat};
use database::appointments::{self, Finish, Save, Tab};
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{db_error, forbidden, not_found},
    replies::not_stored_yet,
    state::AppState,
};

const MAX_CONTENT: usize = 1000;
const MAX_RECIPIENTS: usize = 50;
const MAX_LISTED: i64 = 200;
/// Conversations with an appointment not finished, marked in the list.
const MAX_MARKS: i64 = 5000;
/// A time this far in the past still counts as now (the clock of the browser, the time to fill the form in).
const GRACE: Duration = Duration::minutes(1);

pub fn routes(cfg: &mut web::ServiceConfig) {
    // `/appointments/waiting` and `/open` before `/appointments/{id}`-like routes: actix matches in order.
    cfg.service(waiting)
        .service(open)
        .service(mine)
        .service(of_conversation)
        .service(create)
        .service(update)
        .service(done)
        .service(cancel);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[derive(Deserialize)]
struct MineQuery {
    channels: Option<String>,
    tab: Option<String>,
}

fn invalid(message: &str) -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }))
}

fn gone() -> HttpResponse {
    HttpResponse::NotFound().json(serde_json::json!({ "error": "appointment not found in your scope" }))
}

fn finished(status: &str) -> HttpResponse {
    let message = if status == "done" {
        "Lịch hẹn đã hoàn thành."
    } else {
        "Lịch hẹn đã bị hủy."
    };
    HttpResponse::Conflict().json(serde_json::json!({ "error": "finished", "status": status, "message": message }))
}

/// Trims the content and checks what does not need the database. `new_time`: the time is set now (always on create),
/// so it must not be in the past.
fn clean(mut input: AppointmentInput, now: DateTime<Utc>, new_time: bool) -> Result<AppointmentInput, &'static str> {
    input.content = input.content.trim().to_string();
    if input.content.is_empty() {
        return Err("Nhập nội dung lịch hẹn.");
    }
    if input.content.chars().count() > MAX_CONTENT {
        return Err("Nội dung lịch hẹn tối đa 1000 ký tự.");
    }
    if input.recipient_ids.is_empty() {
        return Err("Chọn ít nhất một người nhận thông báo.");
    }
    if input.recipient_ids.len() > MAX_RECIPIENTS {
        return Err("Chọn tối đa 50 người nhận thông báo.");
    }
    if new_time && input.remind_at < now - GRACE {
        return Err("Không được đặt thời gian hẹn trong quá khứ.");
    }
    if input.repeat == Repeat::None {
        input.repeat_until = None;
    } else if input
        .repeat_until
        .is_some_and(|until| until < appointments::vietnam_date(input.remind_at))
    {
        return Err("Thời gian kết thúc lặp lại phải từ ngày hẹn trở đi.");
    }
    Ok(input)
}

#[get("/appointments/waiting")]
async fn waiting(state: web::Data<AppState>, q: web::Query<ScopeQuery>, me: Me) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match common::timing::pg(appointments::waiting(&state.pg, &scope, me.0.id)).await {
        Ok(count) => HttpResponse::Ok().json(serde_json::json!({ "count": count })),
        Err(e) => db_error("appointments.waiting", e),
    }
}

/// The conversations with an appointment not finished: the soonest, for the ⏰ in the conversation list.
#[get("/appointments/open")]
async fn open(state: web::Data<AppState>, q: web::Query<ScopeQuery>, me: Me) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("appointments.visibility", e),
    };
    match common::timing::pg(appointments::open_marks(&state.pg, &scope, &vis, MAX_MARKS)).await {
        Ok(items) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Err(e) => db_error("appointments.open", e),
    }
}

#[get("/appointments")]
async fn mine(state: web::Data<AppState>, q: web::Query<MineQuery>, me: Me) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let Some(tab) = Tab::parse(q.tab.as_deref().unwrap_or("all")) else {
        return invalid("Không có tab lịch hẹn này.");
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("appointments.visibility", e),
    };
    match common::timing::pg(appointments::mine(&state.pg, &scope, &vis, tab, MAX_LISTED)).await {
        Ok((items, counts)) => HttpResponse::Ok().json(serde_json::json!({ "items": items, "counts": counts })),
        Err(e) => db_error("appointments.mine", e),
    }
}

#[get("/conversations/{id}/appointments")]
async fn of_conversation(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match common::timing::pg(appointments::of_conversation(
        &state.pg,
        &scope,
        path.into_inner(),
        MAX_LISTED,
    ))
    .await
    {
        Ok(items) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Err(e) => db_error("appointments.conversation", e),
    }
}

#[post("/conversations/{id}/appointments")]
async fn create(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
    body: web::Json<AppointmentInput>,
    me: Me,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let input = match clean(body.into_inner(), Utc::now(), true) {
        Ok(v) => v,
        Err(message) => return invalid(message),
    };
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        return not_stored_yet();
    }
    match common::timing::pg(appointments::create(
        &state.pg,
        &scope,
        conversation_id,
        &input,
        me.0.id,
    ))
    .await
    {
        Ok(Save::Saved(a)) => HttpResponse::Created().json(a),
        Ok(Save::NotFound) => not_found(),
        Ok(Save::InvalidRecipient) => invalid("Có người nhận thông báo không còn dùng được, hãy chọn lại."),
        Ok(Save::Finished(status)) => finished(&status),
        Ok(Save::PastTime) => invalid("Không được đặt thời gian hẹn trong quá khứ."),
        Err(e) => db_error("appointments.create", e),
    }
}

#[put("/appointments/{id}")]
async fn update(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
    body: web::Json<AppointmentInput>,
    me: Me,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("appointments.visibility", e),
    };
    let now = Utc::now();
    // Whether the time is new is known only from the stored one: the database checks it.
    let input = match clean(body.into_inner(), now, false) {
        Ok(v) => v,
        Err(message) => return invalid(message),
    };
    match common::timing::pg(appointments::update(
        &state.pg,
        &scope,
        &vis,
        path.into_inner(),
        &input,
        now - GRACE,
    ))
    .await
    {
        Ok(Save::Saved(a)) => HttpResponse::Ok().json(a),
        Ok(Save::NotFound) => gone(),
        Ok(Save::InvalidRecipient) => invalid("Có người nhận thông báo không còn dùng được, hãy chọn lại."),
        Ok(Save::Finished(status)) => finished(&status),
        Ok(Save::PastTime) => invalid("Không được sửa thời gian hẹn về quá khứ."),
        Err(e) => db_error("appointments.update", e),
    }
}

#[post("/appointments/{id}/done")]
async fn done(state: web::Data<AppState>, path: web::Path<i64>, q: web::Query<ScopeQuery>, me: Me) -> HttpResponse {
    finish(&state, path.into_inner(), &q, true, &me).await
}

#[post("/appointments/{id}/cancel")]
async fn cancel(state: web::Data<AppState>, path: web::Path<i64>, q: web::Query<ScopeQuery>, me: Me) -> HttpResponse {
    finish(&state, path.into_inner(), &q, false, &me).await
}

async fn finish(state: &AppState, id: i64, q: &ScopeQuery, as_done: bool, me: &Me) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("appointments.visibility", e),
    };
    match common::timing::pg(appointments::finish(&state.pg, &scope, &vis, id, as_done)).await {
        Ok(Finish::Finished(a)) => HttpResponse::Ok().json(a),
        Ok(Finish::NotFound) => gone(),
        Ok(Finish::Already(status)) => finished(&status),
        Err(e) => db_error("appointments.finish", e),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, TimeZone};

    use super::*;

    fn input(content: &str, at: DateTime<Utc>) -> AppointmentInput {
        AppointmentInput {
            content: content.into(),
            remind_at: at,
            recipient_ids: vec![1],
            repeat: Repeat::None,
            repeat_until: None,
        }
    }

    #[test]
    fn content_is_trimmed_and_needed() {
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 2, 0, 0).unwrap();
        let later = now + Duration::hours(1);
        assert_eq!(
            clean(input("  Gọi lại  ", later), now, true).unwrap().content,
            "Gọi lại"
        );
        assert_eq!(
            clean(input("   ", later), now, true).unwrap_err(),
            "Nhập nội dung lịch hẹn."
        );
        let long = "a".repeat(MAX_CONTENT + 1);
        assert!(clean(input(&long, later), now, true).is_err());
    }

    #[test]
    fn a_time_in_the_past_only_when_it_is_set_now() {
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 2, 0, 0).unwrap();
        let past = now - Duration::minutes(5);
        assert!(clean(input("x", past), now, true).is_err());
        assert!(clean(input("x", now - Duration::seconds(30)), now, true).is_ok());
        // Editing the content of one overdue keeps its time.
        assert!(clean(input("x", past), now, false).is_ok());
    }

    #[test]
    fn someone_must_be_told() {
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 2, 0, 0).unwrap();
        let mut i = input("x", now + Duration::hours(1));
        i.recipient_ids.clear();
        assert!(clean(i, now, true).is_err());
    }

    #[test]
    fn the_repeat_end_is_on_or_after_the_vietnam_day_of_the_time() {
        // 23:30 on the 22nd in Vietnam is 16:30 UTC.
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 2, 0, 0).unwrap();
        let mut i = input("x", Utc.with_ymd_and_hms(2026, 12, 22, 16, 30, 0).unwrap());
        i.repeat = Repeat::Daily;
        i.repeat_until = NaiveDate::from_ymd_opt(2026, 12, 22);
        assert!(clean(i.clone(), now, true).is_ok());
        i.repeat_until = NaiveDate::from_ymd_opt(2026, 12, 21);
        assert!(clean(i.clone(), now, true).is_err());
        // Without a repeat the end is dropped.
        i.repeat = Repeat::None;
        assert_eq!(clean(i, now, true).unwrap().repeat_until, None);
    }
}
