//! `POST /webhooks/mock` (local/test only, no signature).
//!
//! Contract (Engineering Brief 6.1):
//! - 200 only after the job is committed to the queue (durable enqueue).
//! - 200 + `duplicate: true` when the same message was already accepted (idempotency key).
//! - 400 invalid body, 403 channel not allowed, 413 body too large (actix PayloadConfig).
//! - 503 when enqueue failed or its outcome is unknown: the sender should retry; a retry is
//!   safe because the idempotency key makes it a duplicate if the first attempt did commit.
//!
//! No business write happens here: the worker does that.

use std::time::{Duration, Instant};

use actix_web::{HttpRequest, HttpResponse, post, web};
use chrono::Utc;
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageDto, MessageEnvelope, MessageState, MockWebhookRequest, RealtimeEvent};
use queue::EnqueueOutcome;
use realtime::PendingAdd;
use serde::Serialize;

use crate::state::AppState;

/// Max body accepted (enforced by `web::PayloadConfig` in main.rs).
pub const MAX_BODY_BYTES: usize = 16 * 1024;
/// Upper bound for the whole enqueue (pool acquire + INSERT + COMMIT).
/// Zalo expects an answer within 2 s, so stay well below.
const ENQUEUE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebhookResponse<'a> {
    accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    duplicate: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message_id: Option<&'a str>,
    trace_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    retryable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(mock_webhook);
}

#[post("/webhooks/mock")]
async fn mock_webhook(req: HttpRequest, body: web::Bytes, state: web::Data<AppState>) -> HttpResponse {
    let started = Instant::now();
    let received_at = Utc::now();
    let trace_id = trace_id_from(&req);

    let reject = |status: actix_web::http::StatusCode, error: String| {
        tracing::warn!(stage = "webhook.rejected", trace_id = %trace_id, status = status.as_u16(), error = %error);
        HttpResponse::build(status).json(WebhookResponse {
            accepted: false,
            duplicate: None,
            message_id: None,
            trace_id: &trace_id,
            retryable: Some(false),
            error: Some(error),
        })
    };

    // Keep the original JSON as raw_payload; parse the typed view from it.
    let raw: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return reject(actix_web::http::StatusCode::BAD_REQUEST, format!("invalid JSON: {e}")),
    };
    let input: MockWebhookRequest = match serde_json::from_value(raw.clone()) {
        Ok(v) => v,
        Err(e) => return reject(actix_web::http::StatusCode::BAD_REQUEST, format!("invalid body: {e}")),
    };
    if let Err(e) = domain::validate_inbound(&input, received_at) {
        return reject(actix_web::http::StatusCode::BAD_REQUEST, e);
    }
    if !state.cfg.mock_channels.iter().any(|c| c == &input.channel_id) {
        return reject(
            actix_web::http::StatusCode::FORBIDDEN,
            format!("channel '{}' is not allowed", input.channel_id),
        );
    }

    let envelope = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: trace_id.clone(),
        platform: input.platform,
        channel_id: input.channel_id,
        external_message_id: input.message_id,
        external_customer_id: input.sender_id,
        external_conversation_id: input.conversation_id,
        content: input.content,
        sent_at: input.sent_at,
        received_at,
        raw_payload: raw,
        source: "mock".to_string(),
    };
    let message_id = envelope.external_message_id.clone();
    let channel_id = envelope.channel_id.clone();
    // Mode C: what the UI shows before the worker commits (built now, the envelope moves into the queue).
    let pending_message = state.pending.as_ref().map(|_| pending_dto(&envelope));

    let mut storage = state.storage.clone();
    let result = tokio::time::timeout(
        ENQUEUE_TIMEOUT,
        queue::enqueue(&mut storage, envelope, state.cfg.queue_max_attempts),
    )
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;

    match result {
        Ok(Ok(outcome)) => {
            let duplicate = outcome == EnqueueOutcome::Duplicate;
            tracing::info!(
                stage = if duplicate { "queue.enqueue.duplicate" } else { "queue.enqueue.ok" },
                trace_id = %trace_id, message_id = %message_id, channel_id = %channel_id, duration_ms,
            );
            // The job is committed: wake a worker (replaces the apalis NOTIFY trigger). Non-blocking.
            if let (Some(waker), false) = (&state.waker, duplicate) {
                waker.wake();
            }
            // Mode C: the job is durable now, so the message may be shown. Never fails the webhook:
            // if Redis is down the UI simply gets the message after the DB commit (outbox).
            if let (Some(store), Some(message), false) = (&state.pending, pending_message, duplicate) {
                add_pending(store, message, &trace_id).await;
            }
            HttpResponse::Ok().json(WebhookResponse {
                accepted: true,
                duplicate: Some(duplicate),
                message_id: Some(&message_id),
                trace_id: &trace_id,
                retryable: None,
                error: None,
            })
        }
        Ok(Err(e)) => {
            tracing::error!(
                stage = "queue.enqueue.failed", trace_id = %trace_id, message_id = %message_id, duration_ms,
                error = %e,
            );
            unavailable(&trace_id, &message_id, format!("enqueue failed: {e}"))
        }
        Err(_) => {
            // Outcome unknown: the INSERT may or may not have committed. Retrying is safe (idempotency key).
            tracing::error!(
                stage = "queue.enqueue.timeout", trace_id = %trace_id, message_id = %message_id, duration_ms,
            );
            unavailable(&trace_id, &message_id, "enqueue timed out, outcome unknown; retry".to_string())
        }
    }
}

fn pending_dto(e: &MessageEnvelope) -> MessageDto {
    MessageDto {
        message_key: e.message_key(),
        id: None,
        channel_id: e.channel_id.clone(),
        conversation_id: None,
        external_conversation_id: e.external_conversation_id.clone(),
        external_message_id: e.external_message_id.clone(),
        sender_id: e.external_customer_id.clone(),
        direction: "inbound".to_string(),
        content: e.content.clone(),
        sent_at: e.sent_at,
        received_at: e.received_at,
        persisted_at: None,
        state: MessageState::Pending,
        trace_id: e.trace_id.clone(),
        delivery: None,
    }
}

async fn add_pending(store: &realtime::PendingStore, message: MessageDto, trace_id: &str) {
    let event = RealtimeEvent::MessagePending {
        event_id: format!("message.pending:{}", message.message_key),
        channel_id: message.channel_id.clone(),
        message: message.clone(),
    };
    let json = match serde_json::to_string(&event) {
        Ok(j) => j,
        Err(e) => {
            tracing::error!(stage = "pending.failed", trace_id = %trace_id, error = %e);
            return;
        }
    };
    match store.add(&message, &json).await {
        Ok(PendingAdd::Added) => {
            tracing::info!(stage = "pending.added", trace_id = %trace_id, message_key = %message.message_key)
        }
        Ok(PendingAdd::Skipped) => {
            tracing::info!(stage = "pending.skipped", trace_id = %trace_id, message_key = %message.message_key)
        }
        Err(e) => tracing::warn!(
            stage = "pending.failed", trace_id = %trace_id, message_key = %message.message_key, error = %e,
            "redis unavailable: message will appear after DB commit (fallback)"
        ),
    }
}

fn unavailable(trace_id: &str, message_id: &str, error: String) -> HttpResponse {
    HttpResponse::ServiceUnavailable().json(WebhookResponse {
        accepted: false,
        duplicate: None,
        message_id: Some(message_id),
        trace_id,
        retryable: Some(true),
        error: Some(error),
    })
}

/// Use the caller's `X-Trace-Id` when it looks sane, otherwise generate one.
pub(crate) fn trace_id_from(req: &HttpRequest) -> String {
    req.headers()
        .get("x-trace-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .map(str::to_string)
        .unwrap_or_else(|| ulid::Ulid::generate().to_string())
}
