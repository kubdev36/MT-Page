//! `POST /webhooks/mock` (local/test only, no signature). No business write here.
//! - 200 only after the job is committed to the queue; `duplicate: true` if already accepted.
//! - 400 invalid, 403 channel not allowed, 413 body too large.
//! - 503 enqueue failed or outcome unknown: retry is safe (idempotency key).
//!
//! `POST /webhooks/mock/receipts`: the customer received or saw our messages (ADR-020). Stored at once, not queued:
//! nothing is lost for the customer if one goes missing. 200 stored or known, 400, 403, 503 retry.

use std::time::{Duration, Instant};

use actix_web::{HttpRequest, HttpResponse, post, web};
use chrono::{DateTime, Utc};
use contracts::{
    AttachmentKind, Direction, ENVELOPE_SCHEMA_VERSION, EnvelopeAttachment, InboundAttachment, Link, MessageDto,
    MessageEnvelope, MessageState, MockReceiptRequest, MockWebhookRequest, RealtimeEvent, Video,
};
use queue::EnqueueOutcome;
use realtime::PendingAdd;
use serde::Serialize;

use crate::state::AppState;

/// Room for the longest text plus 10 attachment URLs (the files themselves are not in the body).
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// Whole enqueue (acquire + INSERT + COMMIT). Zalo expects an answer within 2 s.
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
    cfg.service(mock_webhook).service(mock_receipts);
}

#[post("/webhooks/mock/receipts")]
async fn mock_receipts(body: web::Bytes, state: web::Data<AppState>) -> HttpResponse {
    let reject = |status: actix_web::http::StatusCode, error: String| {
        tracing::warn!(stage = "receipt.rejected", status = status.as_u16(), error = %error);
        HttpResponse::build(status).json(serde_json::json!({ "error": error, "retryable": false }))
    };
    let input: MockReceiptRequest = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return reject(actix_web::http::StatusCode::BAD_REQUEST, format!("invalid body: {e}")),
    };
    if let Err(e) = domain::validate_receipt(&input, Utc::now()) {
        return reject(actix_web::http::StatusCode::BAD_REQUEST, e);
    }
    // Pages of the configuration only: a page connected for real takes events from its platform alone.
    if !state.cfg.mock_channels.contains(&input.channel_id) {
        return reject(
            actix_web::http::StatusCode::FORBIDDEN,
            format!("channel '{}' is not allowed", input.channel_id),
        );
    }
    let MockReceiptRequest {
        channel_id,
        conversation_id,
        event,
        message_ids,
        at,
        ..
    } = input;
    match common::timing::pg(database::receipts::record(
        &state.pg,
        &channel_id,
        &conversation_id,
        event,
        &message_ids,
        at,
    ))
    .await
    {
        Ok(changed) => {
            tracing::info!(stage = "receipt.stored", channel_id = %channel_id, ?event, ids = message_ids.len(), changed);
            HttpResponse::Ok().json(serde_json::json!({ "accepted": true, "changed": changed }))
        }
        Err(e) => crate::conversations::db_error("receipt.store", e),
    }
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
    // Pages of the configuration only: a page connected for real takes messages from its platform alone.
    if !state.cfg.mock_channels.iter().any(|c| c == &input.channel_id) {
        return reject(
            actix_web::http::StatusCode::FORBIDDEN,
            format!("channel '{}' is not allowed", input.channel_id),
        );
    }

    let envelope = envelope(input, raw, &trace_id, received_at, "mock", Direction::Inbound);
    let message_id = envelope.external_message_id.clone();
    match enqueue_message(&state, envelope, &trace_id, started).await {
        Ok(enqueued) => HttpResponse::Ok().json(WebhookResponse {
            accepted: true,
            duplicate: Some(enqueued == Enqueued::Duplicate),
            message_id: Some(&message_id),
            trace_id: &trace_id,
            retryable: None,
            error: None,
        }),
        Err(error) => unavailable(&trace_id, &message_id, error),
    }
}

/// A message read from a webhook (`input` already validated) as the queue takes it. `raw`: the event as the
/// platform sent it, kept in `messages.raw_payload`.
pub(crate) fn envelope(
    input: MockWebhookRequest,
    raw: serde_json::Value,
    trace_id: &str,
    received_at: DateTime<Utc>,
    source: &str,
    direction: Direction,
) -> MessageEnvelope {
    for (i, _) in input
        .attachments
        .iter()
        .enumerate()
        .filter(|(_, a)| a.kind == AttachmentKind::Unsupported)
    {
        // The payload itself is stored in `messages.raw_payload`.
        tracing::warn!(stage = "webhook.unsupported", trace_id = %trace_id, kind = %raw["attachments"][i]["type"]);
    }
    let attachments = input.attachments.into_iter().map(envelope_attachment).collect();
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: trace_id.to_string(),
        platform: input.platform,
        channel_id: input.channel_id,
        external_message_id: input.message_id,
        external_customer_id: input.sender_id,
        external_conversation_id: input.conversation_id,
        content: input.content,
        sent_at: input.sent_at,
        received_at,
        raw_payload: raw,
        source: source.to_string(),
        attachments,
        quoted_id: input.quote_message_id,
        direction,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Enqueued {
    Accepted,
    /// Queued before: the platform sent it again.
    Duplicate,
}

/// Returns only once the job is committed (write-behind, ADR-004). `Err`: not queued, or not known; the platform
/// may send it again safely (the message key is the job's idempotency key).
pub(crate) async fn enqueue_message(
    state: &AppState,
    envelope: MessageEnvelope,
    trace_id: &str,
    started: Instant,
) -> Result<Enqueued, String> {
    let message_id = envelope.external_message_id.clone();
    let channel_id = envelope.channel_id.clone();
    // Built now: the envelope moves into the queue. A message of the page may be the echo of our own reply: it is
    // not shown before the worker decided.
    let pending_message = (envelope.direction == Direction::Inbound).then(|| pending_dto(&envelope));

    let mut storage = state.storage.clone();
    let result = common::timing::pg(tokio::time::timeout(
        ENQUEUE_TIMEOUT,
        queue::enqueue(&mut storage, envelope, state.cfg.queue_max_attempts),
    ))
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;

    match result {
        Ok(Ok(outcome)) => {
            let duplicate = outcome == EnqueueOutcome::Duplicate;
            tracing::info!(
                stage = if duplicate { "queue.enqueue.duplicate" } else { "queue.enqueue.ok" },
                trace_id = %trace_id, message_id = %message_id, channel_id = %channel_id, duration_ms,
            );
            if let (Some(waker), false) = (&state.waker, duplicate) {
                waker.wake();
            }
            // Only after the job is durable. Never fails the webhook (Redis down: shown after DB commit).
            if let (Some(pending), false) = (pending_message, duplicate) {
                add_pending(&state.pending, pending, trace_id).await;
            }
            Ok(if duplicate {
                Enqueued::Duplicate
            } else {
                Enqueued::Accepted
            })
        }
        Ok(Err(e)) => {
            tracing::error!(
                stage = "queue.enqueue.failed", trace_id = %trace_id, message_id = %message_id, duration_ms,
                error = %e,
            );
            Err(format!("enqueue failed: {e}"))
        }
        Err(_) => {
            // The INSERT may or may not have committed; a retry is safe (idempotency key).
            tracing::error!(
                stage = "queue.enqueue.timeout", trace_id = %trace_id, message_id = %message_id, duration_ms,
            );
            Err("enqueue timed out, outcome unknown; retry".to_string())
        }
    }
}

fn envelope_attachment(a: InboundAttachment) -> EnvelopeAttachment {
    let file = a.kind == AttachmentKind::File;
    let (description, thumbnail) = domain::clean_extras(a.description.as_deref(), a.thumbnail);
    let new_id = || ulid::Ulid::generate().to_string();
    let (mut source_url, mut poster_url, mut link, mut video) = (a.url, None, None, None);
    match a.kind {
        AttachmentKind::Link => {
            let has_thumbnail = thumbnail.is_some();
            let page = std::mem::replace(&mut source_url, thumbnail);
            link = page.map(|url| Link {
                url,
                description,
                has_thumbnail,
            });
        }
        AttachmentKind::Video => {
            video = Some(Video {
                poster_id: thumbnail.is_some().then(new_id),
                description,
            });
            poster_url = thumbnail;
        }
        _ => {}
    }
    EnvelopeAttachment {
        id: new_id(),
        kind: a.kind,
        source_url,
        name: file.then(|| domain::clean_file_name(a.name.as_deref().unwrap_or_default())),
        size: a.size.filter(|_| file),
        coordinates: a.coordinates,
        link,
        video,
        poster_url,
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
        staff_id: None,
        direction: "inbound".to_string(),
        content: e.content.clone(),
        attachments: e.attachment_dtos(),
        quote: e.quote(),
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

pub(crate) fn trace_id_from(req: &HttpRequest) -> String {
    req.headers()
        .get("x-trace-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| {
            !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .map(str::to_string)
        .unwrap_or_else(|| ulid::Ulid::generate().to_string())
}
