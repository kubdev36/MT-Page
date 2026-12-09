//! REST read side: list conversations, history page, mock read.
//! Used by the UI on load, after F5 and after every WebSocket reconnect (resync).

use actix_web::{HttpResponse, get, post, web};
use database::read::{MessageCursor, list_conversations, list_messages, mark_read};
use serde::{Deserialize, Serialize};

use crate::{read_merge, state::AppState};

const DEFAULT_PAGE: i64 = 50;
const MAX_PAGE: i64 = 200;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(conversations).service(messages).service(read);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[derive(Deserialize)]
struct HistoryQuery {
    channels: Option<String>,
    before: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Page<T: Serialize> {
    items: Vec<T>,
    next_cursor: Option<String>,
}

#[get("/conversations")]
async fn conversations(state: web::Data<AppState>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let items = match list_conversations(&state.pg, &scope, 200).await {
        Ok(items) => items,
        Err(e) => return db_error("conversations.list", e),
    };
    // Mode C: merge Redis pending messages (read merge).
    let items = match &state.pending {
        Some(store) => match read_merge::merge_conversations(&state.pg, store, &scope, items).await {
            Ok(items) => items,
            Err(e) => return db_error("conversations.read_merge", e),
        },
        None => items,
    };
    HttpResponse::Ok().json(Page { items, next_cursor: None })
}

#[get("/conversations/{id}/messages")]
async fn messages(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<HistoryQuery>,
) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let before = match q.before.as_deref() {
        None | Some("") => None,
        Some(raw) => match MessageCursor::decode(raw) {
            Some(c) => Some(c),
            None => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid cursor" })),
        },
    };
    let limit = q.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let id = path.into_inner();

    // Mode C: a negative id is a provisional conversation (only pending messages, not in PG yet).
    // After it is committed this returns an empty page; the client switches to the real conversation.
    if id < 0 {
        let Some(store) = &state.pending else { return not_found() };
        return match read_merge::pending_for_conversation(&state.pg, store, &scope, id).await {
            Ok(items) => HttpResponse::Ok().json(Page { items, next_cursor: None }),
            Err(e) => db_error("messages.read_merge", e),
        };
    }

    let page = match list_messages(&state.pg, &scope, id, before, limit).await {
        Ok(Some(page)) => page,
        Ok(None) => return not_found(),
        Err(e) => return db_error("messages.list", e),
    };
    // Mode C: pending messages are the newest, so they belong to the first page only.
    let items = match (&state.pending, before) {
        (Some(store), None) => match read_merge::pending_for_conversation(&state.pg, store, &scope, id).await {
            Ok(pending) => read_merge::merge_page(page.items, pending),
            Err(e) => return db_error("messages.read_merge", e),
        },
        _ => page.items,
    };
    HttpResponse::Ok().json(Page { items, next_cursor: page.next_cursor })
}

#[post("/conversations/{id}/read")]
async fn read(state: web::Data<AppState>, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match mark_read(&state.pg, &scope, path.into_inner()).await {
        Ok(Some(conv)) => HttpResponse::Ok().json(conv),
        Ok(None) => not_found(),
        Err(e) => db_error("conversations.read", e),
    }
}

pub(crate) fn forbidden(error: String) -> HttpResponse {
    HttpResponse::Forbidden().json(serde_json::json!({ "error": error }))
}

pub(crate) fn not_found() -> HttpResponse {
    HttpResponse::NotFound().json(serde_json::json!({ "error": "conversation not found in your scope" }))
}

pub(crate) fn db_error(stage: &'static str, e: sqlx::Error) -> HttpResponse {
    let transient = database::errors::is_transient(&e);
    tracing::error!(stage, error = %e, transient, "database error");
    let body = serde_json::json!({ "error": "database unavailable", "retryable": transient });
    if transient {
        HttpResponse::ServiceUnavailable().json(body)
    } else {
        HttpResponse::InternalServerError().json(body)
    }
}
