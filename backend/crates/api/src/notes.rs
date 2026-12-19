//! Internal notes (ADR-025). `POST /conversations/{id}/notes`: 201 stored, 200 same `clientNoteId` already stored,
//! 400 invalid or an attachment that cannot be used, 404 unknown conversation, 409 still provisional, 503 retry.

use actix_web::{HttpResponse, delete, get, post, web};
use contracts::NoteInput;
use database::notes::{self, CreateNote};
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{db_error, forbidden, not_found},
    replies::{bad_request, not_stored_yet, unusable_attachment},
    state::AppState,
};

/// Older ones are kept but not listed.
const MAX_LISTED: i64 = 200;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list).service(create).service(remove);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[get("/conversations/{id}/notes")]
async fn list(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match common::timing::pg(notes::list(
        &state.pg,
        &scope,
        path.into_inner(),
        MAX_LISTED,
    ))
    .await
    {
        Ok(items) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Err(e) => db_error("notes.list", e),
    }
}

#[post("/conversations/{id}/notes")]
async fn create(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
    body: web::Json<NoteInput>,
    me: Me,
) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let input = match domain::clean_note(body.into_inner()) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        return not_stored_yet();
    }
    let attachments = match common::timing::pg(database::media::uploads(
        &state.pg,
        &input.attachment_ids,
    ))
    .await
    {
        Ok(Some(v)) => v,
        Ok(None) => return unusable_attachment(),
        Err(e) => return db_error("notes.create", e),
    };
    match common::timing::pg(notes::create(
        &state.pg,
        &scope,
        conversation_id,
        &input,
        &attachments,
        &me.0.display_name,
    ))
    .await
    {
        Ok(CreateNote::Created(note)) => HttpResponse::Created().json(note),
        Ok(CreateNote::Existing(note)) => HttpResponse::Ok().json(note),
        Ok(CreateNote::ConversationNotFound) => not_found(),
        Ok(CreateNote::InvalidAttachment) => unusable_attachment(),
        Err(e) => db_error("notes.create", e),
    }
}

/// Safe to repeat.
#[delete("/conversations/{id}/notes/{note}")]
async fn remove(
    state: web::Data<AppState>,
    path: web::Path<(i64, i64)>,
    q: web::Query<ScopeQuery>,
    me: Me,
) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let (conversation_id, note_id) = path.into_inner();
    match common::timing::pg(notes::delete(
        &state.pg,
        &scope,
        conversation_id,
        note_id,
        &me.0.display_name,
    ))
    .await
    {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({})),
        Ok(false) => HttpResponse::NotFound()
            .json(serde_json::json!({ "error": "note not found in your scope" })),
        Err(e) => db_error("notes.delete", e),
    }
}
