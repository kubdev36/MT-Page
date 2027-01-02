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

    // A page not in the list kept in memory may be one it has not read yet: the API just started (the list is read
    // after it starts, and not while PostgreSQL is down), or the page was connected a moment ago. Its events would
    // be answered 200 and dropped, and the platform does not send them again: read the pages once more first, and
    // when that is not possible say so (503), so that the platform tries again later.
    let unknown = events.iter().any(|e| match e {
        Event::Message { page, .. } | Event::Receipt { page, .. } => state.channels.page_of(platform, page).is_none(),
        Event::Ignored { .. } => false,
    });
    if unknown && let Err(e) = state.channels.refresh(&state.pg).await {
        tracing::error!(stage = "webhook.pages_unreadable", platform, trace_id = %trace_id, error = %e);
        return unavailable(&trace_id, "pages cannot be read now, retry".into());
    }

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
                // Before the watermark looks up what it covers: that and the time recorded agree.
                let at = on_our_clock(at, received_at, "receipt.clock_ahead", &trace_id);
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
/// that one is kept as one we do not support, the others as they are, its data in `raw_payload`. Nor must more
/// attachments than MAX_ATTACHMENTS: the first ones are kept, the rest shown as one we do not support (staff see the
/// customer sent more). Nor a text too long: the inbox shows its beginning. The whole of each stays in `raw_payload`.
fn valid(mut message: MockWebhookRequest, now: DateTime<Utc>, trace_id: &str) -> Option<MockWebhookRequest> {
    // Our clock behind the platform's: the message is kept, at our time, not dropped while the 200 says it was taken.
    message.sent_at = on_our_clock(message.sent_at, now, "webhook.clock_ahead", trace_id);
    let first = match domain::validate_message(&message, now) {
        Ok(()) => return Some(message),
        Err(e) => e,
    };
    let chars = message.content.chars().count();
    if chars > domain::MAX_CONTENT_CHARS {
        message.content = cut(&message.content);
        tracing::warn!(
            stage = "webhook.content_cut",
            trace_id,
            chars,
            "text too long, its beginning kept"
        );
        if domain::validate_message(&message, now).is_ok() {
            return Some(message);
        }
    }
    let unsupported = || contracts::InboundAttachment {
        kind: AttachmentKind::Unsupported,
        ..Default::default()
    };
    let count = message.attachments.len();
    if count > domain::MAX_ATTACHMENTS {
        message.attachments.truncate(domain::MAX_ATTACHMENTS - 1);
        message.attachments.push(unsupported());
        tracing::warn!(
            stage = "webhook.attachments_cut",
            trace_id,
            count,
            "too many attachments, the first ones kept"
        );
    }
    let mut refused = 0;
    for a in &mut message.attachments {
        if domain::validate_attachment(a).is_err() {
            *a = unsupported();
            refused += 1;
        }
    }
    if refused > 0 {
        tracing::warn!(stage = "webhook.attachment_refused", trace_id, refused, error = %first,
            "attachments kept as unsupported");
    }
    if domain::validate_message(&message, now).is_ok() {
        return Some(message);
    }
    tracing::warn!(stage = "webhook.invalid", trace_id, error = %first, "message dropped");
    None
}

/// A platform's time ahead of ours taken as ours (domain::ahead_of_us); a warning when a clock is clearly wrong.
fn on_our_clock(at: DateTime<Utc>, now: DateTime<Utc>, stage: &str, trace_id: &str) -> DateTime<Utc> {
    let Some(ours) = domain::ahead_of_us(at, now) else {
        return at;
    };
    if domain::far_ahead(at, now) {
        tracing::warn!(stage, trace_id, at = %at, received_at = %now, "the platform's time is ahead of ours: ours kept");
    }
    ours
}

/// The first characters of a text too long, with a mark that the rest was left out.
fn cut(text: &str) -> String {
    const MORE: &str = " …";
    let keep = domain::MAX_CONTENT_CHARS - MORE.chars().count();
    let mut kept: String = text.chars().take(keep).collect();
    kept.push_str(MORE);
    kept
}

fn unavailable(trace_id: &str, error: String) -> HttpResponse {
    HttpResponse::ServiceUnavailable()
        .json(json!({ "accepted": false, "retryable": true, "error": error, "traceId": trace_id }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(content: String) -> MockWebhookRequest {
        MockWebhookRequest {
            platform: "zalo_oa".into(),
            channel_id: "oa-1".into(),
            message_id: "m-1".into(),
            sender_id: "u-1".into(),
            conversation_id: "u-1".into(),
            content,
            sent_at: Utc::now(),
            attachments: vec![],
            quote_message_id: None,
        }
    }

    #[test]
    fn a_text_too_long_keeps_its_beginning_instead_of_being_dropped() {
        let long = "ắ".repeat(domain::MAX_CONTENT_CHARS + 500);
        let kept = valid(message(long), Utc::now(), "t").expect("kept");
        assert_eq!(kept.content.chars().count(), domain::MAX_CONTENT_CHARS);
        assert!(kept.content.starts_with("ắắắ") && kept.content.ends_with(" …"));

        let short = valid(message("chào shop".into()), Utc::now(), "t").unwrap();
        assert_eq!(short.content, "chào shop");
        let mut bad = message("x".repeat(domain::MAX_CONTENT_CHARS + 1));
        bad.message_id = String::new();
        assert!(valid(bad, Utc::now(), "t").is_none(), "other faults still drop it");
    }

    #[test]
    fn a_message_from_a_platform_whose_clock_is_ahead_is_kept_at_our_time() {
        let now = Utc::now();
        let mut ahead = message("chào shop".into());
        ahead.sent_at = now + chrono::Duration::minutes(domain::MAX_FUTURE_SKEW_MINUTES + 10);
        let kept = valid(ahead, now, "t").expect("kept, not dropped");
        assert_eq!(kept.sent_at, now);

        // A little ahead as well: kept as sent, it would come after a message sent later just past the line.
        let mut close = message("chào shop".into());
        close.sent_at = now + chrono::Duration::minutes(1);
        assert_eq!(valid(close, now, "t").unwrap().sent_at, now);

        let mut past = message("chào shop".into());
        past.sent_at = now - chrono::Duration::seconds(3);
        assert_eq!(
            valid(past.clone(), now, "t").unwrap().sent_at,
            past.sent_at,
            "behind ours: as sent"
        );
    }

    fn image(n: usize) -> contracts::InboundAttachment {
        contracts::InboundAttachment {
            kind: AttachmentKind::Image,
            url: Some(format!("https://cdn.example.com/{n}.jpg")),
            ..Default::default()
        }
    }

    #[test]
    fn more_attachments_than_allowed_keep_the_first_ones_instead_of_dropping_the_message() {
        let mut many = message(String::new());
        many.attachments = (0..domain::MAX_ATTACHMENTS + 5).map(image).collect();
        let kept = valid(many, Utc::now(), "t").expect("kept, not dropped");
        assert_eq!(kept.attachments.len(), domain::MAX_ATTACHMENTS);
        let (last, first) = kept.attachments.split_last().unwrap();
        assert!(
            first.iter().enumerate().all(|(n, a)| a.url == image(n).url),
            "the first ones as sent"
        );
        assert_eq!(last.kind, AttachmentKind::Unsupported, "shows that there were more");
    }

    #[test]
    fn one_bad_attachment_does_not_take_the_good_ones_with_it() {
        let mut mixed = message("ảnh đây".into());
        mixed.attachments = vec![image(0), image(1), image(2)];
        mixed.attachments[1].url = Some("not a url".into());
        let kept = valid(mixed, Utc::now(), "t").expect("kept");
        let kinds: Vec<_> = kept.attachments.iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            [
                AttachmentKind::Image,
                AttachmentKind::Unsupported,
                AttachmentKind::Image
            ]
        );
        assert_eq!(kept.attachments[2].url, image(2).url);
        assert_eq!(kept.content, "ảnh đây");
    }
}
