//! Labels and their groups (settings), and the labels of a conversation (ADR-023).
//! 400 invalid, 404 unknown, 409 a name, a shortcut or a channel that is already in use.

use actix_web::{HttpResponse, delete, get, post, put, web};
use contracts::LabelInput;
use database::labels::{self, LabelChange};
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{db_error, forbidden, not_found},
    replies::{bad_request, not_stored_yet},
    state::AppState,
};

const MAX_HISTORY: i64 = 50;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list)
        .service(create_group)
        .service(update_group)
        .service(delete_group)
        .service(create_label)
        .service(copy_labels)
        .service(update_label)
        .service(delete_labels)
        .service(add)
        .service(remove)
        .service(history);
}

#[get("/label-groups")]
async fn list(state: web::Data<AppState>) -> HttpResponse {
    match common::timing::pg(labels::groups(&state.pg)).await {
        Ok(items) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Err(e) => db_error("labels.list", e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewGroup {
    name: String,
}

#[post("/label-groups")]
async fn create_group(state: web::Data<AppState>, body: web::Json<NewGroup>) -> HttpResponse {
    let name = match domain::label_name(&body.name) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    created(
        common::timing::pg(labels::create_group(&state.pg, name))
            .await
            .map(Some),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupInput {
    name: String,
    channels: Vec<String>,
}

#[put("/label-groups/{id}")]
async fn update_group(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<GroupInput>) -> HttpResponse {
    let name = match domain::label_name(&body.name) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    let connected = state.channels.ids();
    if let Some(unknown) = body.channels.iter().find(|c| !connected.contains(c)) {
        return forbidden(format!("channel '{unknown}' is not allowed"));
    }
    done(common::timing::pg(labels::update_group(&state.pg, path.into_inner(), name, &body.channels)).await)
}

#[delete("/label-groups/{id}")]
async fn delete_group(state: web::Data<AppState>, path: web::Path<i64>) -> HttpResponse {
    done(common::timing::pg(labels::delete_group(&state.pg, path.into_inner())).await)
}

#[post("/label-groups/{id}/labels")]
async fn create_label(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<LabelInput>) -> HttpResponse {
    match domain::clean_label(body.into_inner()) {
        Ok(label) => created(common::timing::pg(labels::create_label(&state.pg, path.into_inner(), &label)).await),
        Err(e) => bad_request(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ids {
    ids: Vec<i64>,
}

/// Into this group.
#[post("/label-groups/{id}/copy")]
async fn copy_labels(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<Ids>) -> HttpResponse {
    match common::timing::pg(labels::copy_labels(&state.pg, &body.ids, path.into_inner())).await {
        Ok(Some(copied)) => HttpResponse::Ok().json(serde_json::json!({ "copied": copied })),
        Ok(None) => unknown(),
        Err(e) => write_error(e),
    }
}

#[put("/labels/{id}")]
async fn update_label(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<LabelInput>) -> HttpResponse {
    match domain::clean_label(body.into_inner()) {
        Ok(label) => edited(common::timing::pg(labels::update_label(&state.pg, path.into_inner(), &label)).await),
        Err(e) => bad_request(e),
    }
}

#[post("/labels/delete")]
async fn delete_labels(state: web::Data<AppState>, body: web::Json<Ids>) -> HttpResponse {
    match common::timing::pg(labels::delete_labels(&state.pg, &body.ids)).await {
        Ok(deleted) => HttpResponse::Ok().json(serde_json::json!({ "deleted": deleted })),
        Err(e) => write_error(e),
    }
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

/// Adding a label that is there already changes nothing, so a repeated request is harmless.
#[put("/conversations/{id}/labels/{label}")]
async fn add(
    state: web::Data<AppState>,
    path: web::Path<(i64, i64)>,
    q: web::Query<ScopeQuery>,
    me: Me,
) -> HttpResponse {
    change(state, path.into_inner(), q, true, me).await
}

#[delete("/conversations/{id}/labels/{label}")]
async fn remove(
    state: web::Data<AppState>,
    path: web::Path<(i64, i64)>,
    q: web::Query<ScopeQuery>,
    me: Me,
) -> HttpResponse {
    change(state, path.into_inner(), q, false, me).await
}

async fn change(
    state: web::Data<AppState>,
    (id, label): (i64, i64),
    q: web::Query<ScopeQuery>,
    on: bool,
    me: Me,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    if id < 0 {
        return not_stored_yet();
    }
    let result = if on {
        common::timing::pg(labels::add_label(&state.pg, &scope, id, label, &me.0.display_name)).await
    } else {
        common::timing::pg(labels::remove_label(&state.pg, &scope, id, label, &me.0.display_name)).await
    };
    match result {
        Ok(LabelChange::Changed(c) | LabelChange::Unchanged(c)) => HttpResponse::Ok().json(c),
        Ok(LabelChange::ConversationNotFound) => not_found(),
        Ok(LabelChange::LabelNotUsable) => bad_request("the label cannot be used for this channel".to_string()),
        Err(e) => db_error("labels.change", e),
    }
}

#[get("/conversations/{id}/label-events")]
async fn history(state: web::Data<AppState>, me: Me, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match common::timing::pg(labels::history(&state.pg, &scope, path.into_inner(), MAX_HISTORY)).await {
        Ok(items) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Err(e) => db_error("labels.history", e),
    }
}

fn created(result: Result<Option<i64>, sqlx::Error>) -> HttpResponse {
    match result {
        Ok(Some(id)) => HttpResponse::Created().json(serde_json::json!({ "id": id })),
        Ok(None) => unknown(),
        Err(e) => write_error(e),
    }
}

fn done(result: Result<bool, sqlx::Error>) -> HttpResponse {
    match result {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({})),
        Ok(false) => unknown(),
        Err(e) => write_error(e),
    }
}

fn unknown() -> HttpResponse {
    HttpResponse::NotFound().json(serde_json::json!({ "error": "no such label or group" }))
}

fn edited(result: Result<labels::Edit, sqlx::Error>) -> HttpResponse {
    match result {
        Ok(labels::Edit::Saved) => HttpResponse::Ok().json(serde_json::json!({})),
        Ok(labels::Edit::Missing) => unknown(),
        Ok(labels::Edit::Stale) => HttpResponse::Conflict().json(serde_json::json!({
            "error": "stale",
            "message": "Người khác vừa sửa nhãn này. Danh sách đã được tải lại, hãy mở lại để sửa.",
        })),
        Err(e) => write_error(e),
    }
}

/// `conflict` tells the UI what is in use already.
fn write_error(e: sqlx::Error) -> HttpResponse {
    let conflict = match e.as_database_error().and_then(|d| d.constraint()) {
        Some("uq_label_groups_name" | "uq_labels_name") => "name",
        Some("uq_labels_shortcut") => "shortcut",
        Some("uq_label_group_channels") => "channel",
        _ => return db_error("labels.write", e),
    };
    HttpResponse::Conflict()
        .json(serde_json::json!({ "error": format!("this {conflict} is already in use"), "conflict": conflict }))
}
