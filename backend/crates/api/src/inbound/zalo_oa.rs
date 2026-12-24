//! `POST /webhooks/zalo_oa`: the events of Zalo OAs (ADR-030), written from Zalo's docs (read 2026-12-16) and the
//! Zalo simulator of `mtm-sim`; not yet tried on a real OA. What the docs do not say is marked ASSUMPTION.
//!
//! - Signature: header `X-ZEvent-Signature` = `mac=` + hex(sha256(app id + body + timestamp + OA secret key)), the
//!   body being exactly what came and the timestamp its `timestamp` field. Off (404) without ZALO_APP_ID and
//!   ZALO_OA_SECRET_KEY.
//! - One event per call. `user_send_*`: the customer wrote (recipient = the OA). `oa_send_*`: the OA sent, from
//!   MTMPage (an echo of our reply) or from Zalo's own OA page (sender = the OA). `user_received_message`,
//!   `user_seen_message`: receipts of our messages. Anything else is answered 200 and dropped.
//! - A customer has one conversation per OA: its id is the customer's id.
//! - Zalo does not send again after an HTTP error, only when it cannot connect: a 503 here loses the event. It is
//!   returned only when the queue cannot take it, and logged as an error.

use actix_web::{HttpRequest, HttpResponse, http::header::HeaderMap, post, web};
use chrono::{DateTime, Utc};
use common::ZaloWebhook;
use contracts::{AttachmentKind, Coordinates, Direction, InboundAttachment, MockWebhookRequest, ReceiptKind};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{Event, InboundChannel, receive};
use crate::state::AppState;

pub const PLATFORM: &str = "zalo_oa";
const SIGNATURE_HEADER: &str = "x-zevent-signature";

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(webhook);
}

#[post("/webhooks/zalo_oa")]
async fn webhook(req: HttpRequest, body: web::Bytes, state: web::Data<AppState>) -> HttpResponse {
    let Some(keys) = state.cfg.zalo_webhook.clone() else {
        return HttpResponse::NotFound().finish();
    };
    receive(&state, &req, &body, &ZaloOa { keys }).await
}

pub struct ZaloOa {
    pub keys: ZaloWebhook,
}

impl InboundChannel for ZaloOa {
    fn platform(&self) -> &'static str {
        PLATFORM
    }

    fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), String> {
        let given = headers
            .get(SIGNATURE_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or("no X-ZEvent-Signature")?;
        // ASSUMPTION: the docs write the value with `mac=`; taken without it too.
        let given = given.trim().strip_prefix("mac=").unwrap_or(given.trim());
        let text = std::str::from_utf8(body).map_err(|_| "body is not UTF-8")?;
        let event: Value = serde_json::from_str(text).map_err(|_| "body is not JSON")?;
        let timestamp = string(&event["timestamp"]).ok_or("no timestamp")?;
        if string(&event["app_id"]).as_deref() != Some(self.keys.app_id.as_str()) {
            return Err("event of another app".into());
        }
        if !same(given, &signature(&self.keys, text, &timestamp)) {
            return Err("signature does not match".into());
        }
        Ok(())
    }

    fn parse(&self, body: &[u8]) -> Result<Vec<Event>, String> {
        let event: Value = serde_json::from_slice(body).map_err(|e| format!("invalid JSON: {e}"))?;
        Ok(vec![read_event(event)?])
    }
}

/// Lowercase hex, without `mac=`.
fn signature(keys: &ZaloWebhook, body: &str, timestamp: &str) -> String {
    let digest = Sha256::digest(format!("{}{body}{timestamp}{}", keys.app_id, keys.oa_secret_key).as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// In a time that does not tell how much of it matched.
fn same(given: &str, expected: &str) -> bool {
    let given = given.to_ascii_lowercase();
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn read_event(event: Value) -> Result<Event, String> {
    let name = event["event_name"].as_str().ok_or("no event_name")?.to_string();
    let millis: i64 = string(&event["timestamp"])
        .and_then(|t| t.parse().ok())
        .ok_or("no timestamp")?;
    let at = DateTime::<Utc>::from_timestamp_millis(millis).ok_or("timestamp out of range")?;
    let sender = string(&event["sender"]["id"]);
    let recipient = string(&event["recipient"]["id"]);
    let message = &event["message"];

    if name == "user_received_message" || name == "user_seen_message" {
        let (Some(user), Some(oa)) = (sender, recipient) else {
            return Err(format!("{name} without its sender and recipient"));
        };
        // ASSUMPTION: the ids are in `message.msg_ids`.
        let message_ids: Vec<String> = message["msg_ids"]
            .as_array()
            .map(|ids| ids.iter().filter_map(string).collect())
            .unwrap_or_default();
        return Ok(Event::Receipt {
            page: oa,
            conversation: user,
            kind: if name == "user_seen_message" {
                ReceiptKind::Seen
            } else {
                ReceiptKind::Received
            },
            message_ids,
            at,
            watermark: false,
        });
    }
    let (direction, page, customer) = if name.starts_with("user_send_") {
        (Direction::Inbound, recipient, sender)
    } else if name.starts_with("oa_send_") {
        (Direction::Outbound, sender, recipient)
    } else {
        return Ok(Event::Ignored {
            page: recipient.or(sender),
            kind: name,
        });
    };
    let (Some(page), Some(customer)) = (page, customer) else {
        return Err(format!("{name} without its sender and recipient"));
    };
    let message_id = string(&message["msg_id"]).ok_or_else(|| format!("{name} without msg_id"))?;
    let content = message["text"].as_str().unwrap_or_default().to_string();
    let mut attachments: Vec<InboundAttachment> = message["attachments"]
        .as_array()
        .map(|list| list.iter().map(attachment).collect())
        .unwrap_or_default();
    // A business card, a form, a template...: kept, shown as not supported.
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
            // ASSUMPTION: the field of the quoted message is `quote_msg_id`.
            quote_message_id: string(&message["quote_msg_id"]),
        },
        raw: event,
    })
}

fn attachment(a: &Value) -> InboundAttachment {
    let payload = &a["payload"];
    let url = payload["url"].as_str().map(str::to_string);
    let with_url = |kind| InboundAttachment {
        kind,
        url: url.clone(),
        ..Default::default()
    };
    match a["type"].as_str().unwrap_or_default() {
        // A GIF is an image to us, as for the mock.
        "image" | "gif" => with_url(AttachmentKind::Image),
        // ASSUMPTION: a sticker event has the picture's `url`, like the one Zalo shows. Without it, not supported.
        "sticker" if url.is_some() => with_url(AttachmentKind::Sticker),
        "file" => InboundAttachment {
            name: payload["name"].as_str().map(str::to_string),
            size: string(&payload["size"]).and_then(|s| s.parse().ok()),
            ..with_url(AttachmentKind::File)
        },
        "audio" | "voice" => with_url(AttachmentKind::Audio),
        "video" => InboundAttachment {
            description: payload["description"].as_str().map(str::to_string),
            thumbnail: payload["thumbnail"].as_str().map(str::to_string),
            ..with_url(AttachmentKind::Video)
        },
        "link" => InboundAttachment {
            description: payload["description"].as_str().map(str::to_string),
            thumbnail: payload["thumbnail"].as_str().map(str::to_string),
            ..with_url(AttachmentKind::Link)
        },
        "location" => {
            let number = |v: &Value| string(v).and_then(|s| s.parse::<f64>().ok());
            let at = &payload["coordinates"];
            match (number(&at["latitude"]), number(&at["longitude"])) {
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

fn unsupported() -> InboundAttachment {
    InboundAttachment {
        kind: AttachmentKind::Unsupported,
        ..Default::default()
    }
}

/// Zalo writes the same field as a string or a number.
fn string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use actix_web::http::header::{HeaderName, HeaderValue};
    use serde_json::json;

    use super::*;

    fn zalo() -> ZaloOa {
        ZaloOa {
            keys: ZaloWebhook {
                app_id: "app-1".into(),
                oa_secret_key: "secret-1".into(),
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

    fn event(name: &str, from: &str, to: &str, message: Value) -> String {
        json!({ "app_id": "app-1", "event_name": name, "sender": { "id": from }, "recipient": { "id": to },
                "message": message, "timestamp": "1766534400000" })
        .to_string()
    }

    #[test]
    fn the_signature_is_checked_on_the_body_as_it_came() {
        let z = zalo();
        // Vietnamese text, as Zalo sends it: the bytes, not a re-encoded copy.
        let body = event(
            "user_send_text",
            "u1",
            "oa1",
            json!({ "msg_id": "m1", "text": "Dạ còn hàng không ạ?" }),
        );
        let good = format!("mac={}", signature(&z.keys, &body, "1766534400000"));
        assert_eq!(z.verify(&headers(&good), body.as_bytes()), Ok(()));
        assert_eq!(
            z.verify(&headers(&good.to_uppercase().replace("MAC=", "mac=")), body.as_bytes()),
            Ok(())
        );
        assert!(
            z.verify(&headers(good.trim_start_matches("mac=")), body.as_bytes())
                .is_ok()
        );
        let changed = body.replace("còn", "hết");
        assert!(z.verify(&headers(&good), changed.as_bytes()).is_err());
        assert!(z.verify(&HeaderMap::new(), body.as_bytes()).is_err());
        let other_app = ZaloOa {
            keys: ZaloWebhook {
                app_id: "app-2".into(),
                oa_secret_key: "secret-1".into(),
            },
        };
        assert!(other_app.verify(&headers(&good), body.as_bytes()).is_err());
    }

    fn one(body: &str) -> Event {
        let mut events = zalo().parse(body.as_bytes()).unwrap();
        assert_eq!(events.len(), 1);
        events.remove(0)
    }

    #[test]
    fn a_customer_message_is_read_with_its_attachments_and_quote() {
        let body = event(
            "user_send_image",
            "u1",
            "oa1",
            json!({ "msg_id": 123, "text": "máy này", "quote_msg_id": "m0",
                    "attachments": [{ "type": "image", "payload": { "url": "https://z.vn/a.jpg", "thumbnail": "https://z.vn/t.jpg" } }] }),
        );
        let Event::Message {
            page,
            direction,
            message,
            raw,
        } = one(&body)
        else {
            panic!("not a message")
        };
        assert_eq!((page.as_str(), direction), ("oa1", Direction::Inbound));
        assert_eq!(
            (
                message.message_id.as_str(),
                message.sender_id.as_str(),
                message.conversation_id.as_str()
            ),
            ("123", "u1", "u1")
        );
        assert_eq!(message.content, "máy này");
        assert_eq!(message.quote_message_id.as_deref(), Some("m0"));
        assert_eq!(message.attachments[0].kind, AttachmentKind::Image);
        assert_eq!(
            message.attachments[0].thumbnail, None,
            "an image has no thumbnail of its own"
        );
        assert_eq!(message.sent_at.timestamp_millis(), 1766534400000);
        assert_eq!(raw["event_name"], "user_send_image");
        // Once `receive` has found the page.
        let message = MockWebhookRequest {
            channel_id: "zalo-oa1".into(),
            ..message
        };
        assert_eq!(domain::validate_message(&message, message.sent_at), Ok(()));
    }

    #[test]
    fn every_kind_of_attachment_or_none_keeps_the_message() {
        let kinds = |message: Value| match one(&event("user_send_x", "u1", "oa1", message)) {
            Event::Message { message, .. } => message.attachments.iter().map(|a| a.kind).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        let file =
            json!({ "type": "file", "payload": { "url": "https://z.vn/f", "name": "bao-gia.pdf", "size": "2048" } });
        let sticker = json!({ "type": "sticker", "payload": { "id": "s1", "url": "https://z.vn/s.png" } });
        let bare_sticker = json!({ "type": "sticker", "payload": { "id": "s1" } });
        let place =
            json!({ "type": "location", "payload": { "coordinates": { "latitude": "10.77", "longitude": 106.7 } } });
        let card = json!({ "type": "business_card", "payload": {} });
        assert_eq!(
            kinds(json!({ "msg_id": "m", "attachments": [file, sticker, bare_sticker, place, card] })),
            [
                AttachmentKind::File,
                AttachmentKind::Sticker,
                AttachmentKind::Unsupported,
                AttachmentKind::Location,
                AttachmentKind::Unsupported
            ]
        );
        assert_eq!(kinds(json!({ "msg_id": "m" })), [AttachmentKind::Unsupported]);
    }

    #[test]
    fn what_the_oa_sent_is_outbound_to_the_customer() {
        let Event::Message {
            page,
            direction,
            message,
            ..
        } = one(&event(
            "oa_send_text",
            "oa1",
            "u1",
            json!({ "msg_id": "m9", "text": "Dạ" }),
        ))
        else {
            panic!("not a message")
        };
        assert_eq!((page.as_str(), direction), ("oa1", Direction::Outbound));
        assert_eq!(
            (message.sender_id.as_str(), message.conversation_id.as_str()),
            ("u1", "u1")
        );
    }

    #[test]
    fn receipts_and_other_events() {
        let seen = one(&event("user_seen_message", "u1", "oa1", json!({ "msg_ids": ["a", 7] })));
        assert!(
            matches!(seen, Event::Receipt { kind: ReceiptKind::Seen, ref message_ids, ref conversation, .. }
            if message_ids == &["a", "7"] && conversation == "u1")
        );
        let follow = one(&event("follow", "u1", "oa1", json!({})));
        assert!(matches!(follow, Event::Ignored { page: Some(ref p), ref kind } if p == "oa1" && kind == "follow"));
        assert!(
            zalo().parse(b"{\"event_name\":\"user_send_text\"}").is_err(),
            "no timestamp"
        );
        assert!(zalo().parse(b"not json").is_err());
    }
}
