//! Ghim hội thoại and Tắt thông báo, each person's own. `GET /conversations/marks`: the person's pinned
//! conversations (newest pin first) and the ids of those they muted. `PUT`/`DELETE /conversations/{id}/pin` and
//! `/mute`: safe to repeat; 404 unknown or out of scope, 409 too many pins or not stored yet. Who may see the
//! conversation is checked before (auth::guard).

use actix_web::{HttpResponse, delete, get, put, web};
use contracts::ConversationDto;
use database::marks::{self, MAX_PINS, Muted, Pin};
use serde::{Deserialize, Serialize};

use crate::{
    auth::Me,
    conversations::{db_error, forbidden, not_found},
    replies::not_stored_yet,
    state::AppState,
};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list)
        .service(pin)
        .service(unpin)
        .service(mute)
        .service(unmute);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MarksDto {
    pinned: Vec<ConversationDto>,
    muted: Vec<Muted>,
}

#[get("/conversations/marks")]
async fn list(state: web::Data<AppState>, me: Me, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("conversations.visibility", e),
    };
    match common::timing::pg(marks::marks(&state.pg, me.0.id, &scope, &vis)).await {
        Ok(m) => HttpResponse::Ok().json(MarksDto {
            pinned: m.pinned,
            muted: m.muted,
        }),
        Err(e) => db_error("marks.list", e),
    }
}

#[put("/conversations/{id}/pin")]
async fn pin(state: web::Data<AppState>, me: Me, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let id = path.into_inner();
    if id < 0 {
        return not_stored_yet();
    }
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("marks.visibility", e),
    };
    match common::timing::pg(marks::pin(&state.pg, &vis, &scope, id)).await {
        Ok(Pin::Pinned) => HttpResponse::NoContent().finish(),
        Ok(Pin::TooMany) => HttpResponse::Conflict().json(serde_json::json!({
            "error": format!("Chỉ ghim được tối đa {MAX_PINS} hội thoại. Hãy bỏ ghim bớt."),
        })),
        Ok(Pin::ConversationNotFound) => not_found(),
        Err(e) => db_error("marks.pin", e),
    }
}

#[delete("/conversations/{id}/pin")]
async fn unpin(state: web::Data<AppState>, me: Me, path: web::Path<i64>) -> HttpResponse {
    match common::timing::pg(marks::unpin(&state.pg, me.0.id, path.into_inner())).await {
        Ok(()) => HttpResponse::NoContent().finish(),
        Err(e) => db_error("marks.unpin", e),
    }
}

#[put("/conversations/{id}/mute")]
async fn mute(state: web::Data<AppState>, me: Me, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let id = path.into_inner();
    if id < 0 {
        return not_stored_yet();
    }
    match common::timing::pg(marks::mute(&state.pg, me.0.id, &scope, id)).await {
        Ok(true) => HttpResponse::NoContent().finish(),
        Ok(false) => not_found(),
        Err(e) => db_error("marks.mute", e),
    }
}

#[delete("/conversations/{id}/mute")]
async fn unmute(state: web::Data<AppState>, me: Me, path: web::Path<i64>) -> HttpResponse {
    match common::timing::pg(marks::unmute(&state.pg, me.0.id, path.into_inner())).await {
        Ok(()) => HttpResponse::NoContent().finish(),
        Err(e) => db_error("marks.unmute", e),
    }
}
