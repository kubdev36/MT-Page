//! Agent replies (ADR-009). `POST /conversations/{id}/messages`:
//! - 201 stored, `sending`; 200 same `clientMessageId` already stored.
//! - 400 invalid, or an attachment or a quote that cannot be used, 403 out of scope, 404 unknown conversation,
//!   422 `clientMessageId` already used by a reply in another conversation (not retryable).
//! - 409 conversation still provisional: retry shortly.
//! - 503 DB unavailable: retry with the SAME `clientMessageId`.

use actix_web::{HttpRequest, HttpResponse, post, web};
use contracts::{AttachmentDto, AttachmentKind, SendReplyRequest};
use database::outbound::{self, CreateReply, NewReply, ReplyChange};
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{db_error, forbidden, not_found},
    state::AppState,
    webhook::trace_id_from,
};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(send_reply)
        .service(retry_reply)
        .service(confirm_reply)
        .service(dismiss_reply);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[post("/conversations/{id}/messages")]
async fn send_reply(
    req: HttpRequest,
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
    me: Me,
    body: web::Bytes,
) -> HttpResponse {
    let trace_id = trace_id_from(&req);
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let input: SendReplyRequest = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return bad_request(format!("invalid body: {e}")),
    };
    if let Err(e) = domain::validate_reply(&input) {
        return bad_request(e);
    }
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        return not_stored_yet();
    }
    let attachments = match input.sticker_id {
        Some(id) => vec![AttachmentDto {
            id,
            kind: AttachmentKind::Sticker,
            ..Default::default()
        }],
        None => match common::timing::pg(database::media::uploads(&state.pg, &input.attachment_ids)).await {
            Ok(Some(v)) => v,
            Ok(None) => return unusable_attachment(),
            Err(e) => return db_error("reply.store", e),
        },
    };

    match common::timing::pg(outbound::create_reply(
        &state.pg,
        &scope,
        conversation_id,
        &NewReply {
            client_message_id: &input.client_message_id,
            content: &input.content,
            attachments: &attachments,
            quote: input.quote_message_id,
            trace_id: &trace_id,
            staff_id: Some(me.0.id),
        },
    ))
    .await
    {
        Ok(CreateReply::Created(message)) => {
            tracing::info!(stage = "reply.stored", trace_id = %trace_id, message_key = %message.message_key,
                conversation_id, "reply stored, scheduled for sending");
            state.outbound_waker.wake();
            HttpResponse::Created().json(message)
        }
        Ok(CreateReply::Existing(message)) => {
            tracing::info!(stage = "reply.duplicate", trace_id = %trace_id, message_key = %message.message_key,
                conversation_id, "same clientMessageId already stored");
            HttpResponse::Ok().json(message)
        }
        Ok(CreateReply::IdTaken) => HttpResponse::UnprocessableEntity().json(serde_json::json!({
            "error": "clientMessageId is already used by a reply in another conversation"
        })),
        Ok(CreateReply::NotFound) => not_found(),
        Ok(CreateReply::InvalidAttachment) => unusable_attachment(),
        Ok(CreateReply::InvalidQuote) => {
            bad_request("the quoted message is not in this conversation or was not sent".to_string())
        }
        Err(e) => db_error("reply.store", e),
    }
}

#[post("/messages/{id}/retry")]
async fn retry_reply(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let result = common::timing::pg(outbound::retry_failed(&state.pg, &scope, path.into_inner())).await;
    change_answer(&state, "reply.retry", result)
}

/// For an `unknown` reply the agent has seen in the platform's own app.
#[post("/messages/{id}/confirm-sent")]
async fn confirm_reply(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let result = common::timing::pg(outbound::confirm_sent(&state.pg, &scope, path.into_inner())).await;
    change_answer(&state, "reply.confirm_sent", result)
}

/// For a `failed` or `unknown` reply the agent has dealt with, e.g. by calling the customer.
#[post("/messages/{id}/dismiss")]
async fn dismiss_reply(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let result = common::timing::pg(outbound::dismiss(&state.pg, &scope, path.into_inner())).await;
    change_answer(&state, "reply.dismiss", result)
}

fn change_answer(state: &AppState, stage: &'static str, result: Result<ReplyChange, sqlx::Error>) -> HttpResponse {
    match result {
        Ok(ReplyChange::Changed(message)) => {
            tracing::info!(stage, message_key = %message.message_key, "reply changed by an agent");
            state.outbound_waker.wake();
            HttpResponse::Ok().json(message)
        }
        Ok(ReplyChange::Unchanged(message)) => HttpResponse::Ok().json(message),
        Ok(ReplyChange::NotFound) => {
            HttpResponse::NotFound().json(serde_json::json!({ "error": "reply not found in your scope" }))
        }
        Err(e) => db_error(stage, e),
    }
}

pub(crate) fn not_stored_yet() -> HttpResponse {
    HttpResponse::Conflict().json(serde_json::json!({
        "error": "conversation is not stored yet, retry shortly",
        "retryable": true
    }))
}

pub(crate) fn unusable_attachment() -> HttpResponse {
    bad_request("an attachment is unknown or already used".to_string())
}

pub(crate) fn bad_request(error: String) -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({ "error": error }))
}
