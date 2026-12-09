//! Data shapes shared between API and worker (Engineering Brief section 6.1).
//! Kept free of IO so every crate can depend on it.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Current version of [`MessageEnvelope`]. Bump when the shape changes so old jobs can still be read.
pub const ENVELOPE_SCHEMA_VERSION: u16 = 1;

/// Body of `POST /webhooks/mock` (camelCase, like a provider payload).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MockWebhookRequest {
    pub platform: String,
    pub channel_id: String,
    pub message_id: String,
    pub sender_id: String,
    pub conversation_id: String,
    pub content: String,
    pub sent_at: DateTime<Utc>,
}

/// Internal message envelope: what goes into the queue job.
/// Provider IDs are always strings; stable identity = (channel_id, external_message_id).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MessageEnvelope {
    pub schema_version: u16,
    pub trace_id: String,
    pub platform: String,
    pub channel_id: String,
    pub external_message_id: String,
    pub external_customer_id: String,
    pub external_conversation_id: String,
    pub content: String,
    pub sent_at: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub raw_payload: serde_json::Value,
    pub source: String,
}

impl MessageEnvelope {
    /// Stable key of a provider message. Used as the queue idempotency key and as the realtime/UI key.
    /// Same message received twice => same key (never a random ID per retry).
    pub fn message_key(&self) -> String {
        message_key(&self.channel_id, &self.external_message_id)
    }
}

pub fn message_key(channel_id: &str, external_message_id: &str) -> String {
    format!("{channel_id}:{external_message_id}")
}

/// Redis Pub/Sub channel carrying [`RealtimeEvent`] JSON from worker (outbox dispatcher) to API (WebSocket).
/// Pub/Sub is transport only, not durable: clients always resync over REST after reconnect.
pub const REALTIME_CHANNEL: &str = "mtm:events";

/// Redis Pub/Sub channel the API publishes to after enqueueing (`QUEUE_WAKEUP=redis`), so workers
/// fetch right away. Only a wake-up hint: the job is already committed in PG and workers also poll.
pub const QUEUE_WAKE_CHANNEL: &str = "mtm:queue:ingest";

/// Persistence state shown in the UI. Only moves forward: pending -> persisted | failed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageState {
    Pending,
    Persisted,
    Failed,
}

/// A message as the UI sees it (REST and WebSocket use the same shape).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MessageDto {
    /// Stable key `channel_id:external_message_id`; the UI upserts by this, never appends blindly.
    pub message_key: String,
    pub id: Option<i64>,
    pub channel_id: String,
    pub conversation_id: Option<i64>,
    pub external_conversation_id: String,
    pub external_message_id: String,
    pub sender_id: String,
    pub direction: String,
    pub content: String,
    pub sent_at: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub persisted_at: Option<DateTime<Utc>>,
    pub state: MessageState,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDto {
    pub id: i64,
    pub channel_id: String,
    pub external_conversation_id: String,
    pub external_customer_id: String,
    pub last_message_at: Option<DateTime<Utc>>,
    pub last_message_external_id: Option<String>,
    pub last_message_preview: Option<String>,
    pub unread_count: i32,
    pub updated_at: DateTime<Utc>,
}

/// Event pushed to browsers. `type` tells the client what to do.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RealtimeEvent {
    /// A message was committed to PostgreSQL (from the transactional outbox).
    #[serde(rename = "message.persisted", rename_all = "camelCase")]
    MessagePersisted {
        event_id: String,
        channel_id: String,
        message: MessageDto,
        conversation: ConversationDto,
    },
    /// Mode C (write-behind): the job is durable in the queue but the message is not in the business
    /// tables yet. Shown right away; `message.persisted` for the same `messageKey` replaces it later.
    #[serde(rename = "message.pending", rename_all = "camelCase")]
    MessagePending {
        event_id: String,
        channel_id: String,
        message: MessageDto,
    },
    /// The server may have missed events (Redis reconnect, slow client): reload over REST.
    #[serde(rename = "resync", rename_all = "camelCase")]
    Resync { reason: String },
}

impl RealtimeEvent {
    /// Channel scope used to filter what a WebSocket client may receive. `None` = everyone.
    pub fn channel_id(&self) -> Option<&str> {
        match self {
            Self::MessagePersisted { channel_id, .. } | Self::MessagePending { channel_id, .. } => Some(channel_id),
            Self::Resync { .. } => None,
        }
    }
}

/// Mode C: Redis hash `messageKey -> MessageDto JSON` of messages accepted but not yet committed.
pub const PENDING_HASH: &str = "mtm:pending";
/// Mode C: tombstone `mtm:done:<messageKey>` set by the worker after COMMIT, so a late pending write
/// (API slower than the worker) can never resurrect a message as pending.
pub const DONE_KEY_PREFIX: &str = "mtm:done:";
pub const DONE_TTL_SECS: u64 = 600;

/// Stable negative id of a conversation that exists only as pending messages (not yet in PG).
/// Same formula in the API (read merge) and the web UI (`provisionalId`): FNV-1a 64 of
/// `channel:externalConversationId`, kept below 2^52 so it is exact in JavaScript.
pub fn provisional_conversation_id(channel_id: &str, external_conversation_id: &str) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in channel_id.bytes().chain(std::iter::once(b':')).chain(external_conversation_id.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    -1 - (h % (1u64 << 52)) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_body_parses_brief_example() {
        let body = r#"{
            "platform": "mock",
            "channelId": "oa-test-001",
            "messageId": "msg-000001",
            "senderId": "customer-001",
            "conversationId": "conv-001",
            "content": "Shop ơi, còn hàng không?",
            "sentAt": "2026-12-08T06:00:00Z"
        }"#;
        let req: MockWebhookRequest = serde_json::from_str(body).expect("parse");
        assert_eq!(req.channel_id, "oa-test-001");
        assert_eq!(req.content, "Shop ơi, còn hàng không?");
    }

    #[test]
    fn webhook_body_rejects_unknown_field() {
        let body = r#"{"platform":"mock","channelId":"c","messageId":"m","senderId":"s",
            "conversationId":"v","content":"x","sentAt":"2026-12-08T06:00:00Z","extra":1}"#;
        assert!(serde_json::from_str::<MockWebhookRequest>(body).is_err());
    }

    #[test]
    fn message_key_is_stable() {
        assert_eq!(message_key("oa-1", "msg-9"), "oa-1:msg-9");
    }

    #[test]
    fn provisional_id_is_negative_stable_and_js_safe() {
        let a = provisional_conversation_id("oa-test-001", "conv-1");
        assert!(a < 0 && a > -(1i64 << 53));
        assert_eq!(a, provisional_conversation_id("oa-test-001", "conv-1"));
        assert_ne!(a, provisional_conversation_id("oa-test-001", "conv-2"));
        // Pinned value: the web UI implements the same hash (apps/web/src/lib/api.ts).
        assert_eq!(provisional_conversation_id("oa-test-001", "conv-1"), PINNED_PROVISIONAL_ID);
    }
    const PINNED_PROVISIONAL_ID: i64 = -2_165_430_096_951_829;

    #[test]
    fn realtime_event_has_type_tag() {
        let ev = RealtimeEvent::Resync { reason: "redis reconnected".into() };
        let json = serde_json::to_value(&ev).unwrap();
        assert_eq!(json["type"], "resync");
        assert_eq!(ev.channel_id(), None);
    }
}
