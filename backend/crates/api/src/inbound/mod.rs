//! Webhooks of the platforms (ADR-030). Each platform's adapter checks the signature on the body as it came, then
//! reads it into common events; the rest is the same for every platform:
//! - a message (the customer's, or one the page sent) goes to the queue, and the answer is 200 only once it is
//!   committed (write-behind, ADR-004); the message key is the job's idempotency key, so a platform sending it again
//!   is harmless;
//! - a receipt is stored at once, as the mock's are;
//! - an event of a page that is not connected, or of a kind we do not use, is answered 200 and dropped: a platform
//!   that keeps getting errors sends again for hours, and Meta then stops sending to the whole app.
//!
//! `/webhooks/mock` (`webhook.rs`) stays as it was, for the pages of MOCK_CHANNELS.

pub mod facebook;
pub mod zalo_oa;

use std::time::Instant;

use actix_web::{HttpRequest, HttpResponse, http::header::HeaderMap};
use chrono::{DateTime, Utc};
use contracts::{AttachmentKind, Direction, MockReceiptRequest, MockWebhookRequest, ReceiptKind};
use serde_json::{Value, json};

use crate::{
    state::AppState,
    webhook::{self, enqueue_message},
};

/// What a webhook said, in the platform's ids: `page` is the platform's id of the page.
#[derive(Debug, Clone)]
pub enum Event {
    /// `message.channel_id` is filled in once the page is found.
    Message {
        page: String,
        direction: Direction,
        message: MockWebhookRequest,
        raw: Value,
    },
    Receipt {
        page: String,
        /// The customer's conversation, as the platform names it.
        conversation: String,
        kind: ReceiptKind,
        /// Empty with `watermark`.
        message_ids: Vec<String>,
        at: DateTime<Utc>,
        /// Every reply sent up to `at`, not `message_ids` (Messenger).
        watermark: bool,
    },
    /// An event we do not use (a follow, a form, a reaction for now).
    Ignored { page: Option<String>, kind: String },
}

/// The receiving half of a platform's adapter.
pub trait InboundChannel {
    /// As in `pages.platform`.
    fn platform(&self) -> &'static str;

    /// Checks the signature on the body exactly as it came. `Err`: why, for the log only.
    fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), String>;

    /// The events of one call. `Err`: the body is not what the platform sends.
    fn parse(&self, body: &[u8]) -> Result<Vec<Event>, String>;
}

/// One webhook call of a platform.
pub async fn receive(state: &AppState, req: &HttpRequest, body: &[u8], channel: &impl InboundChannel) -> HttpResponse {
    let started = Instant::now();
    let received_at = Utc::now();
    let trace_id = webhook::trace_id_from(req);
    let platform = channel.platform();
    let refuse = |status: actix_web::http::StatusCode, error: String| {
        tracing::warn!(stage = "webhook.rejected", platform, trace_id = %trace_id, status = status.as_u16(), error = %error);
        HttpResponse::build(status).json(json!({ "accepted": false, "error": error, "traceId": trace_id }))
    };
    if let Err(e) = channel.verify(req.headers(), body) {
        // Never says what was expected.
        tracing::warn!(stage = "webhook.signature", platform, trace_id = %trace_id, reason = %e);
        return refuse(actix_web::http::StatusCode::UNAUTHORIZED, "invalid signature".into());
    }
    let events = match channel.parse(body) {
        Ok(events) => events,
        Err(e) => return refuse(actix_web::http::StatusCode::BAD_REQUEST, e),
    };

    let (mut accepted, mut ignored) = (0, 0);
    let mut seen: Vec<String> = Vec::new();
    for event in events {
        let page = match &event {
            Event::Message { page, .. } | Event::Receipt { page, .. } => Some(page.as_str()),
            Event::Ignored { page, .. } => page.as_deref(),
        };
        let channel_id = page.and_then(|p| state.channels.page_of(platform, p));
        if let Some(c) = &channel_id
            && !seen.contains(c)
        {
            seen.push(c.clone());
        }
        match (event, channel_id) {
            (Event::Ignored { kind, .. }, _) => {
                tracing::info!(stage = "webhook.ignored", platform, trace_id = %trace_id, kind = %kind);
                ignored += 1;
            }
            (Event::Message { page, .. } | Event::Receipt { page, .. }, None) => {
                tracing::warn!(stage = "webhook.unknown_page", platform, trace_id = %trace_id, page = %page,
                    "event of a page that is not connected, dropped");
                ignored += 1;
            }
            (
                Event::Message {
                    direction,
                    mut message,
                    raw,
                    ..
                },
                Some(channel_id),
            ) => {
                message.channel_id = channel_id;
                let Some(message) = valid(message, received_at, &trace_id) else {
                    ignored += 1;
                    continue;
                };
                let envelope = webhook::envelope(message, raw, &trace_id, received_at, platform, direction);
                match enqueue_message(state, envelope, &trace_id, started).await {
                    Ok(_) => accepted += 1,
                    Err(e) => return unavailable(&trace_id, e),
                }
            }
            (
                Event::Receipt {
                    conversation,
                    kind,
                    mut message_ids,
                    at,
                    watermark,
                    ..
                },
                Some(channel_id),
            ) => {
                if watermark {
                    let found = common::timing::pg(database::receipts::ids_up_to(
                        &state.pg,
                        &channel_id,
                        &conversation,
                        kind,
                        at,
                        domain::MAX_RECEIPT_IDS,
                    ))
                    .await;
                    message_ids = match found {
                        Ok(ids) => ids,
                        Err(e) => {
                            tracing::error!(stage = "receipt.watermark", platform, trace_id = %trace_id, error = %e);
                            return unavailable(&trace_id, "database unavailable, retry".into());
                        }
                    };
                    if message_ids.is_empty() {
                        // Nothing sent since the last one, or only replies we did not send.
                        accepted += 1;
                        continue;
                    }
                }
                let receipt = MockReceiptRequest {
                    platform: platform.to_string(),
                    channel_id,
                    conversation_id: conversation,
                    event: kind,
                    message_ids,
                    at,
                };
                if let Err(e) = domain::validate_receipt_ids(&receipt, received_at) {
                    tracing::warn!(stage = "receipt.rejected", platform, trace_id = %trace_id, error = %e);
                    ignored += 1;
                    continue;
                }
                let stored = common::timing::pg(database::receipts::record(
                    &state.pg,
                    &receipt.channel_id,
                    &receipt.conversation_id,
                    receipt.event,
                    &receipt.message_ids,
                    receipt.at,
                ))
                .await;
                match stored {
                    Ok(changed) => {
                        tracing::info!(stage = "receipt.stored", platform, channel_id = %receipt.channel_id,
                            event = ?receipt.event, ids = receipt.message_ids.len(), changed);
                        accepted += 1;
                    }
                    Err(e) => {
                        tracing::error!(stage = "receipt.store", platform, trace_id = %trace_id, error = %e);
                        return unavailable(&trace_id, "database unavailable, retry".into());
                    }
                }
            }
        }
    }

    let noted: Vec<String> = seen.into_iter().filter(|c| state.channels.note_event(c)).collect();
    if !noted.is_empty() {
        let pg = state.pg.clone();
        // Not on the way of the answer: the platform waits for it.
        tokio::spawn(async move {
            if let Err(e) = database::pages::events_seen(&pg, &noted).await {
                tracing::warn!(stage = "pages.event_note", error = %e);
            }
        });
    }
    HttpResponse::Ok().json(json!({ "accepted": accepted, "ignored": ignored, "traceId": trace_id }))
}

/// Checked with the rules of the mock's messages. An attachment we cannot take must not lose the customer's message:
/// it is kept as one we do not support, its data in `raw_payload`.
fn valid(mut message: MockWebhookRequest, now: DateTime<Utc>, trace_id: &str) -> Option<MockWebhookRequest> {
    let first = match domain::validate_message(&message, now) {
        Ok(()) => return Some(message),
        Err(e) => e,
    };
    if !message.attachments.is_empty() {
        for a in &mut message.attachments {
            *a = contracts::InboundAttachment {
                kind: AttachmentKind::Unsupported,
                ..Default::default()
            };
        }
        if domain::validate_message(&message, now).is_ok() {
            tracing::warn!(stage = "webhook.attachment_refused", trace_id, error = %first,
                "attachments kept as unsupported");
            return Some(message);
        }
    }
    tracing::warn!(stage = "webhook.invalid", trace_id, error = %first, "message dropped");
    None
}

fn unavailable(trace_id: &str, error: String) -> HttpResponse {
    HttpResponse::ServiceUnavailable()
        .json(json!({ "accepted": false, "retryable": true, "error": error, "traceId": trace_id }))
}
