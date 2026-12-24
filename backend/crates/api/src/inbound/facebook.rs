//! `/webhooks/facebook`: the Messenger events of Facebook pages (ADR-030), written from Meta's docs (Graph v27.0,
//! read 2026-12-24) and the Messenger simulator of `mtm-sim`; not yet tried on a real page. What the docs do not
//! say is marked ASSUMPTION. Off (404) without FB_APP_ID, FB_APP_SECRET and FB_VERIFY_TOKEN.
//!
//! - `GET`: Meta checks the webhook once, when it is set up: `hub.verify_token` must be FB_VERIFY_TOKEN, and the
//!   answer is `hub.challenge`.
//! - Signature: header `X-Hub-Signature-256` = `sha256=` + hex(HMAC-SHA256(app secret, body)). The docs say the
//!   body is signed with its non-ASCII characters escaped (`\u00e4`, lowercase), their sample code signs the body
//!   as it came: both are taken.
//! - One call has entries (one per page), each with `messaging` items, possibly of several customers. Items are
//!   read oldest first. Meta may send an item again: the message key keeps it stored once.
//! - `message`: the customer wrote (recipient = the page). With `is_echo`: the page sent it, from MTMPage (our
//!   reply, recognised by the id the worker recorded) or from another app (Meta's Page inbox, a phone).
//! - `read` / `delivery`: receipts, up to a watermark time, or for the listed `mids`.
//! - Reactions, edits, postbacks, handover of the conversation to another app...: answered 200 and dropped, logged.
//! - A customer (PSID) has one conversation per page: its id is the PSID.
//! - Meta sends again for a while after an error, then stops sending to the whole app: an item we cannot read is
//!   logged and dropped, never refused.

use actix_web::{HttpRequest, HttpResponse, http::header::HeaderMap, web};
use chrono::{DateTime, Utc};
use common::FacebookApp;
use contracts::{AttachmentKind, Coordinates, Direction, InboundAttachment, MockWebhookRequest, ReceiptKind};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::Value;
use sha2::Sha256;

use super::{Event, InboundChannel, receive};
use crate::state::AppState;

pub const PLATFORM: &str = "facebook";
const SIGNATURE_HEADER: &str = "x-hub-signature-256";
/// Meta puts many events in one call when a page is busy. ASSUMPTION: the docs give no size.
const MAX_BODY_BYTES: usize = 512 * 1024;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::resource("/webhooks/facebook")
            .app_data(web::PayloadConfig::new(MAX_BODY_BYTES))
            .route(web::get().to(subscription))
            .route(web::post().to(webhook)),
    );
}

#[derive(Deserialize)]
struct Subscription {
    #[serde(rename = "hub.mode", default)]
    mode: String,
    #[serde(rename = "hub.verify_token", default)]
    verify_token: String,
    #[serde(rename = "hub.challenge", default)]
    challenge: String,
}

async fn subscription(query: web::Query<Subscription>, state: web::Data<AppState>) -> HttpResponse {
    let Some(app) = &state.cfg.facebook else {
        return HttpResponse::NotFound().finish();
    };
    let challenge = &query.challenge;
    // Meta's challenge is a number; anything else is not echoed back.
    let plain = !challenge.is_empty() && challenge.len() <= 64 && challenge.bytes().all(|b| b.is_ascii_alphanumeric());
    if query.mode != "subscribe" || !same(query.verify_token.as_bytes(), app.verify_token.as_bytes()) || !plain {
        tracing::warn!(stage = "webhook.subscription_refused", platform = PLATFORM, mode = %query.mode);
        return HttpResponse::Forbidden().finish();
    }
    tracing::info!(stage = "webhook.subscribed", platform = PLATFORM);
    HttpResponse::Ok().content_type("text/plain").body(challenge.clone())
}

async fn webhook(req: HttpRequest, body: web::Bytes, state: web::Data<AppState>) -> HttpResponse {
    let Some(app) = state.cfg.facebook.clone() else {
        return HttpResponse::NotFound().finish();
    };
    receive(&state, &req, &body, &Messenger { app }).await
}

pub struct Messenger {
    pub app: FacebookApp,
}

impl InboundChannel for Messenger {
    fn platform(&self) -> &'static str {
        PLATFORM
    }

    fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), String> {
        let given = headers
            .get(SIGNATURE_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or("no X-Hub-Signature-256")?;
        let given = given.trim().strip_prefix("sha256=").ok_or("not sha256=")?;
        let given = hex(given).ok_or("signature is not hex")?;
        if signed_by(&self.app.app_secret, body, &given) {
            return Ok(());
        }
        let text = std::str::from_utf8(body).map_err(|_| "body is not UTF-8")?;
        if !text.is_ascii() && signed_by(&self.app.app_secret, escape_unicode(text).as_bytes(), &given) {
            return Ok(());
        }
        Err("signature does not match".into())
    }

    fn parse(&self, body: &[u8]) -> Result<Vec<Event>, String> {
        let call: Value = serde_json::from_slice(body).map_err(|e| format!("invalid JSON: {e}"))?;
        let object = call["object"].as_str().ok_or("no object")?;
        let entries = call["entry"].as_array().ok_or("no entry")?;
        if object != "page" {
            return Ok(vec![Event::Ignored {
                page: None,
                kind: format!("object {object}"),
            }]);
        }
        let mut items: Vec<(i64, Event)> = Vec::new();
        for entry in entries {
            let page = string(&entry["id"]);
            let messaging = entry["messaging"].as_array();
            if messaging.is_none() {
                // `standby`: another app holds the conversation (handover); `changes`: the page's feed.
                let kind = ["standby", "changes"]
                    .into_iter()
                    .find(|k| !entry[*k].is_null())
                    .unwrap_or("entry without messaging");
                items.push((
                    0,
                    Event::Ignored {
                        page,
                        kind: kind.into(),
                    },
                ));
                continue;
            }
            for item in messaging.into_iter().flatten() {
                let millis = item["timestamp"].as_i64().unwrap_or_default();
                let event = read_item(item).unwrap_or_else(|e| Event::Ignored {
                    page: page.clone(),
                    kind: format!("unreadable item: {e}"),
                });
                items.push((millis, event));
            }
        }
        // Stable: items of the same millisecond keep Meta's order.
        items.sort_by_key(|(millis, _)| *millis);
        Ok(items.into_iter().map(|(_, e)| e).collect())
    }
}

/// What a messaging item is about, besides who and when.
const KINDS: [&str; 14] = [
    "message",
    "read",
    "delivery",
    "reaction",
    "message_edit",
    "postback",
    "referral",
    "optin",
    "account_linking",
    "pass_thread_control",
    "take_thread_control",
    "request_thread_control",
    "app_roles",
    "policy_enforcement",
];

fn read_item(item: &Value) -> Result<Event, String> {
    let sender = string(&item["sender"]["id"]);
    let recipient = string(&item["recipient"]["id"]);
    let kind = KINDS.into_iter().find(|k| !item[*k].is_null()).unwrap_or("unknown");
    let millis = item["timestamp"].as_i64().ok_or("no timestamp")?;
    let at = DateTime::<Utc>::from_timestamp_millis(millis).ok_or("timestamp out of range")?;
    match kind {
        "message" => {
            let message = &item["message"];
            let echo = message["is_echo"].as_bool().unwrap_or(false);
            let (direction, page, customer) = if echo {
                (Direction::Outbound, sender, recipient)
            } else {
                (Direction::Inbound, recipient, sender)
            };
            let (Some(page), Some(customer)) = (page, customer) else {
                return Err("message without its sender and recipient".into());
            };
            if message["is_deleted"].as_bool() == Some(true) {
                return Ok(Event::Ignored {
                    page: Some(page),
                    kind: "message deleted".into(),
                });
            }
            let message_id = string(&message["mid"]).ok_or("message without mid")?;
            let content = message["text"].as_str().unwrap_or_default().to_string();
            let mut attachments: Vec<InboundAttachment> = message["attachments"]
                .as_array()
                .map(|list| list.iter().map(attachment).collect())
                .unwrap_or_default();
            // A template, a booking...: kept, shown as not supported.
            if content.is_empty() && attachments.is_empty() {
                attachments.push(unsupported());
            }
            Ok(Event::Message {
                page,
                direction,
                message: MockWebhookRequest {
                    platform: PLATFORM.to_string(),
                    channel_id: String::new(),
                    message_id,
                    sender_id: customer.clone(),
                    conversation_id: customer,
                    content,
                    sent_at: at,
                    attachments,
                    quote_message_id: string(&message["reply_to"]["mid"]),
                },
                raw: item.clone(),
            })
        }
        "read" | "delivery" => {
            let (Some(customer), Some(page)) = (sender, recipient) else {
                return Err(format!("{kind} without its sender and recipient"));
            };
            let receipt = &item[kind];
            let message_ids: Vec<String> = receipt["mids"]
                .as_array()
                .map(|ids| ids.iter().filter_map(string).collect())
                .unwrap_or_default();
            let watermark = message_ids.is_empty();
            let at = if watermark {
                let millis = receipt["watermark"].as_i64().ok_or("no watermark")?;
                DateTime::<Utc>::from_timestamp_millis(millis).ok_or("watermark out of range")?
            } else {
                at
            };
            Ok(Event::Receipt {
                page,
                conversation: customer,
                kind: if kind == "read" {
                    ReceiptKind::Seen
                } else {
                    ReceiptKind::Received
                },
                message_ids,
                at,
                watermark,
            })
        }
        _ => Ok(Event::Ignored {
            // A customer's item goes to the page, one of the page to the customer: the page is either.
            page: recipient.or(sender),
            kind: kind.into(),
        }),
    }
}

fn attachment(a: &Value) -> InboundAttachment {
    let payload = &a["payload"];
    let url = payload["url"].as_str().map(str::to_string);
    let with_url = |kind| match &url {
        Some(_) => InboundAttachment {
            kind,
            url: url.clone(),
            ..Default::default()
        },
        None => unsupported(),
    };
    match a["type"].as_str().unwrap_or_default() {
        // A sticker (the like button too) comes as an image with its `sticker_id`.
        "image" if !payload["sticker_id"].is_null() => with_url(AttachmentKind::Sticker),
        "image" => with_url(AttachmentKind::Image),
        "sticker" => with_url(AttachmentKind::Sticker),
        "video" => with_url(AttachmentKind::Video),
        "audio" => with_url(AttachmentKind::Audio),
        "file" => InboundAttachment {
            // ASSUMPTION: Meta gives no name; its file addresses end with it.
            name: url.as_deref().and_then(file_name),
            ..with_url(AttachmentKind::File)
        },
        // A shared link, post or reel: the page, with its title.
        "fallback" | "reel" | "ig_reel" | "post" | "ig_post" | "share" => InboundAttachment {
            description: payload["title"].as_str().map(str::to_string),
            ..with_url(AttachmentKind::Link)
        },
        // Not in the docs any more; older pages may still send it.
        "location" => {
            let at = &payload["coordinates"];
            match (at["lat"].as_f64(), at["long"].as_f64()) {
                (Some(latitude), Some(longitude)) => InboundAttachment {
                    kind: AttachmentKind::Location,
                    coordinates: Some(Coordinates { latitude, longitude }),
                    ..Default::default()
                },
                _ => unsupported(),
            }
        }
        _ => unsupported(),
    }
}

/// The last part of the address's path, if it looks like a file name.
fn file_name(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let last = path.rsplit('/').next()?;
    (last.contains('.') && last.len() <= 200).then(|| last.to_string())
}

fn unsupported() -> InboundAttachment {
    InboundAttachment {
        kind: AttachmentKind::Unsupported,
        ..Default::default()
    }
}

/// Ids are strings in Meta's docs; taken as numbers too.
fn string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The body as Meta's docs say it is signed: every character past ASCII as `\uXXXX`, lowercase hex, two of them
/// past the basic plane.
fn escape_unicode(body: &str) -> String {
    let mut out = String::with_capacity(body.len() * 2);
    for c in body.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// In a time that does not tell how much of it matched.
fn signed_by(secret: &str, signed: &[u8], given: &[u8]) -> bool {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(signed);
    mac.verify_slice(given).is_ok()
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use actix_web::http::header::{HeaderName, HeaderValue};
    use serde_json::json;

    use super::*;

    fn messenger() -> Messenger {
        Messenger {
            app: FacebookApp {
                app_id: "app-1".into(),
                app_secret: "secret-1".into(),
                verify_token: "verify-1".into(),
            },
        }
    }

    fn headers(signature: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            HeaderName::from_static(SIGNATURE_HEADER),
            HeaderValue::from_str(signature).unwrap(),
        );
        h
    }

    fn sign(signed: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(b"secret-1").unwrap();
        mac.update(signed.as_bytes());
        let hex: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
        format!("sha256={hex}")
    }

    fn call(items: Vec<Value>) -> String {
        json!({ "object": "page", "entry": [{ "id": "page-1", "time": 1766534400000_i64, "messaging": items }] })
            .to_string()
    }

    fn from_customer(message: Value, millis: i64) -> Value {
        json!({ "sender": { "id": "psid-1" }, "recipient": { "id": "page-1" }, "timestamp": millis, "message": message })
    }

    #[test]
    fn the_signature_is_taken_on_the_body_as_it_came_or_escaped() {
        let m = messenger();
        let body = call(vec![from_customer(
            json!({ "mid": "m1", "text": "Dạ còn hàng không ạ? 😀" }),
            1,
        )]);
        assert_eq!(m.verify(&headers(&sign(&body)), body.as_bytes()), Ok(()));
        let escaped = escape_unicode(&body);
        assert!(
            escaped.contains("D\\u1ea1 c\\u00f2n") && escaped.contains("\\ud83d\\ude00"),
            "{escaped}"
        );
        assert_eq!(m.verify(&headers(&sign(&escaped)), body.as_bytes()), Ok(()));
        // An escaped body, signed as it is.
        assert_eq!(m.verify(&headers(&sign(&escaped)), escaped.as_bytes()), Ok(()));

        let changed = body.replace("còn", "hết");
        assert!(m.verify(&headers(&sign(&body)), changed.as_bytes()).is_err());
        assert!(m.verify(&HeaderMap::new(), body.as_bytes()).is_err());
        assert!(
            m.verify(&headers(sign(&body).trim_start_matches("sha256=")), body.as_bytes())
                .is_err()
        );
        assert!(m.verify(&headers("sha256=zz"), body.as_bytes()).is_err());
        let other = Messenger {
            app: FacebookApp {
                app_secret: "secret-2".into(),
                ..messenger().app
            },
        };
        assert!(other.verify(&headers(&sign(&body)), body.as_bytes()).is_err());
    }

    #[test]
    fn a_customer_message_is_read_with_its_attachments_and_quote() {
        let body = call(vec![from_customer(
            json!({ "mid": "m_1", "text": "máy này", "reply_to": { "mid": "m_0" },
                    "attachments": [{ "type": "image", "payload": { "url": "https://cdn.fb/a.jpg" } }] }),
            1766534400123,
        )]);
        let events = messenger().parse(body.as_bytes()).unwrap();
        let [
            Event::Message {
                page,
                direction,
                message,
                raw,
            },
        ] = &events[..]
        else {
            panic!("{events:?}")
        };
        assert_eq!((page.as_str(), *direction), ("page-1", Direction::Inbound));
        assert_eq!(
            (
                message.message_id.as_str(),
                message.sender_id.as_str(),
                message.conversation_id.as_str()
            ),
            ("m_1", "psid-1", "psid-1")
        );
        assert_eq!(message.content, "máy này");
        assert_eq!(message.quote_message_id.as_deref(), Some("m_0"));
        assert_eq!(message.attachments[0].kind, AttachmentKind::Image);
        assert_eq!(message.sent_at.timestamp_millis(), 1766534400123);
        assert_eq!(raw["message"]["mid"], "m_1");
        let message = MockWebhookRequest {
            channel_id: "fb-page-1".into(),
            ..message.clone()
        };
        assert_eq!(domain::validate_message(&message, message.sent_at), Ok(()));
    }

    #[test]
    fn every_kind_of_attachment_or_none_keeps_the_message() {
        let kinds = |message: Value| match &messenger()
            .parse(call(vec![from_customer(message, 1)]).as_bytes())
            .unwrap()[..]
        {
            [Event::Message { message, .. }] => message.attachments.clone(),
            other => panic!("{other:?}"),
        };
        let a = |kind: &str, payload: Value| json!({ "type": kind, "payload": payload });
        let got = kinds(json!({ "mid": "m", "attachments": [
            a("image", json!({ "url": "https://cdn.fb/s.png", "sticker_id": 369239263222822_i64 })),
            a("sticker", json!({ "url": "https://cdn.fb/s2.png", "sticker_id": 1 })),
            a("file", json!({ "url": "https://cdn.fb/file/bao-gia.pdf?token=x" })),
            a("audio", json!({ "url": "https://cdn.fb/v.mp4" })),
            a("video", json!({ "url": "https://cdn.fb/v.mp4" })),
            a("fallback", json!({ "url": "https://shop.vn/p/1", "title": "iPhone 17" })),
            a("ig_reel", json!({ "url": "https://ig/r/1", "title": "Reel" })),
            a("template", json!({ "template_type": "generic" })),
            a("image", json!({})),
        ] }));
        let kinds_of: Vec<AttachmentKind> = got.iter().map(|a| a.kind).collect();
        use AttachmentKind::*;
        assert_eq!(
            kinds_of,
            [
                Sticker,
                Sticker,
                File,
                Audio,
                Video,
                Link,
                Link,
                Unsupported,
                Unsupported
            ]
        );
        assert_eq!(got[2].name.as_deref(), Some("bao-gia.pdf"));
        assert_eq!(got[5].description.as_deref(), Some("iPhone 17"));
        assert_eq!(
            kinds(json!({ "mid": "m" })).iter().map(|a| a.kind).collect::<Vec<_>>(),
            [Unsupported]
        );
    }

    #[test]
    fn an_echo_is_what_the_page_sent_whichever_app_sent_it() {
        let echo = |app_id: &str| {
            json!({ "sender": { "id": "page-1" }, "recipient": { "id": "psid-1" }, "timestamp": 5,
                    "message": { "is_echo": true, "app_id": app_id, "metadata": "key-1", "mid": "m_9", "text": "Dạ" } })
        };
        let events = messenger()
            .parse(call(vec![echo("app-1"), echo("263902037430900")]).as_bytes())
            .unwrap();
        for event in &events {
            let Event::Message {
                page,
                direction,
                message,
                ..
            } = event
            else {
                panic!("{event:?}")
            };
            assert_eq!((page.as_str(), *direction), ("page-1", Direction::Outbound));
            assert_eq!(
                (message.sender_id.as_str(), message.conversation_id.as_str()),
                ("psid-1", "psid-1")
            );
        }
    }

    #[test]
    fn receipts_are_by_watermark_or_by_mids() {
        let item = |kind: &str, receipt: Value| json!({ "sender": { "id": "psid-1" }, "recipient": { "id": "page-1" }, "timestamp": 1766534400999_i64, kind: receipt });
        let events = messenger()
            .parse(
                call(vec![
                    item("read", json!({ "watermark": 1766534400500_i64 })),
                    item(
                        "delivery",
                        json!({ "mids": ["m_1", "m_2"], "watermark": 1766534400400_i64 }),
                    ),
                    item("delivery", json!({ "watermark": 1766534400300_i64 })),
                ])
                .as_bytes(),
            )
            .unwrap();
        let got: Vec<_> = events
            .iter()
            .map(|e| match e {
                Event::Receipt {
                    page,
                    conversation,
                    kind,
                    message_ids,
                    at,
                    watermark,
                } => (
                    page.as_str(),
                    conversation.as_str(),
                    *kind,
                    message_ids.clone(),
                    at.timestamp_millis(),
                    *watermark,
                ),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            got,
            [
                ("page-1", "psid-1", ReceiptKind::Seen, vec![], 1766534400500, true),
                (
                    "page-1",
                    "psid-1",
                    ReceiptKind::Received,
                    vec!["m_1".to_string(), "m_2".to_string()],
                    1766534400999,
                    false
                ),
                ("page-1", "psid-1", ReceiptKind::Received, vec![], 1766534400300, true),
            ]
        );
    }

    #[test]
    fn items_are_read_oldest_first_and_the_rest_is_dropped_not_refused() {
        let body = json!({ "object": "page", "entry": [
            { "id": "page-1", "time": 1, "messaging": [
                from_customer(json!({ "mid": "late", "text": "2" }), 20),
                { "sender": { "id": "psid-1" }, "recipient": { "id": "page-1" }, "timestamp": 15,
                  "reaction": { "mid": "m_1", "action": "react", "reaction": "love", "emoji": "❤" } },
                from_customer(json!({ "text": "no mid" }), 16),
            ] },
            { "id": "page-2", "time": 1, "messaging": [
                { "sender": { "id": "psid-2" }, "recipient": { "id": "page-2" }, "timestamp": 10,
                  "message": { "mid": "early", "text": "1" } },
            ] },
            { "id": "page-3", "time": 1, "standby": [] },
        ] })
        .to_string();
        let events = messenger().parse(body.as_bytes()).unwrap();
        let what: Vec<String> = events
            .iter()
            .map(|e| match e {
                Event::Message { message, .. } => message.message_id.clone(),
                Event::Ignored { page, kind } => format!("{}:{kind}", page.as_deref().unwrap_or("-")),
                Event::Receipt { .. } => "receipt".into(),
            })
            .collect();
        assert_eq!(
            what,
            [
                "page-3:standby",
                "early",
                "page-1:reaction",
                "page-1:unreadable item: message without mid",
                "late"
            ]
        );
        let other = json!({ "object": "instagram", "entry": [] }).to_string();
        assert!(matches!(
            &messenger().parse(other.as_bytes()).unwrap()[..],
            [Event::Ignored { page: None, kind }] if kind == "object instagram"
        ));
        assert!(messenger().parse(b"not json").is_err());
        assert!(messenger().parse(b"{\"object\":\"page\"}").is_err());
    }
}
