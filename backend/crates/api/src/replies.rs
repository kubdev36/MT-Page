//! Agent replies (ADR-009).
//!
//! `POST /conversations/{id}/messages` stores the reply and schedules it for sending in one
//! transaction, then answers; the worker's sender delivers it to the platform.
//! - 201 + message: stored now, `delivery.status = "sending"`.
//! - 200 + message: the same `clientMessageId` was stored before (double submit, client retry).
//! - 400 invalid body, 403 channel out of scope, 404 unknown conversation.
//! - 409 the conversation is still provisional (mode C, not committed yet): retry in a moment.
//! - 503 database unavailable: retry with the SAME `clientMessageId` (safe, idempotent).
//!
//! `POST /messages/{id}/retry` puts a failed reply back to sending (button "Thử lại").

use actix_web::{HttpRequest, HttpResponse, post, web};
use contracts::SendReplyRequest;
use database::outbound::{self, CreateReply, RetryReply};
use serde::Deserialize;

use crate::{conversations::{db_error, forbidden, not_found}, state::AppState, webhook::trace_id_from};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(send_reply).service(retry_reply);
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
    body: web::Bytes,
) -> HttpResponse {
    let trace_id = trace_id_from(&req);
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let input: SendReplyRequest = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return bad_request(format!("invalid body: {e}")),
    };
    if let Err(e) = domain::validate_reply(&input.client_message_id, &input.content) {
        return bad_request(e);
    }
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        // Mode C provisional conversation: its first message is not committed yet (a few hundred ms).
        return HttpResponse::Conflict().json(serde_json::json!({
            "error": "conversation is not stored yet, retry shortly",
            "retryable": true
        }));
    }

    match outbound::create_reply(
        &state.pg,
        &scope,
        conversation_id,
        &input.client_message_id,
        &input.content,
        &trace_id,
    )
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
        Ok(CreateReply::NotFound) => not_found(),
        Err(e) => db_error("reply.store", e),
    }
}

#[post("/messages/{id}/retry")]
async fn retry_reply(state: web::Data<AppState>, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match outbound::retry_failed(&state.pg, &scope, path.into_inner()).await {
        Ok(RetryReply::Rescheduled(message)) => {
            tracing::info!(stage = "reply.retry", message_key = %message.message_key, "failed reply scheduled again");
            state.outbound_waker.wake();
            HttpResponse::Ok().json(message)
        }
        Ok(RetryReply::Unchanged(message)) => HttpResponse::Ok().json(message),
        Ok(RetryReply::NotFound) => HttpResponse::NotFound().json(serde_json::json!({ "error": "reply not found in your scope" })),
        Err(e) => db_error("reply.retry", e),
    }
}

fn bad_request(error: String) -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({ "error": error }))
}
