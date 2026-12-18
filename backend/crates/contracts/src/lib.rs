//! Data shapes shared between API and worker. Kept free of IO.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Bump when [`MessageEnvelope`] changes so jobs already in the queue can still be read.
pub const ENVELOPE_SCHEMA_VERSION: u16 = 1;

/// Body of `POST /webhooks/mock`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MockWebhookRequest {
    pub platform: String,
    pub channel_id: String,
    pub message_id: String,
    pub sender_id: String,
    pub conversation_id: String,
    /// May be empty when there is an attachment.
    pub content: String,
    pub sent_at: DateTime<Utc>,
    #[serde(default, deserialize_with = "known_or_unsupported")]
    pub attachments: Vec<InboundAttachment>,
    /// The platform's id of the message this one answers.
    #[serde(default)]
    pub quote_message_id: Option<String>,
}

/// A type we do not know must not lose the customer's message: it becomes [`AttachmentKind::Unsupported`], whatever
/// its other fields are. A GIF is an image to us.
fn known_or_unsupported<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<InboundAttachment>, D::Error> {
    let read = |mut a: serde_json::Value| {
        let Some(kind) = a.get("type").and_then(|t| t.as_str()).map(str::to_string) else {
            return serde_json::from_value(a);
        };
        if kind == "gif" {
            a = serde_json::json!({ "type": AttachmentKind::Image, "url": a.get("url") });
        } else if serde_json::from_value(kind.into()).unwrap_or(AttachmentKind::Unsupported) == AttachmentKind::Unsupported {
            return Ok(InboundAttachment { kind: AttachmentKind::Unsupported, ..Default::default() });
        }
        serde_json::from_value(a)
    };
    Vec::<serde_json::Value>::deserialize(d)?.into_iter().map(read).collect::<Result<_, _>>().map_err(serde::de::Error::custom)
}

/// Body of `POST /webhooks/mock/receipts`: what became of our messages on the customer's phone.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MockReceiptRequest {
    pub platform: String,
    pub channel_id: String,
    pub conversation_id: String,
    pub event: ReceiptKind,
    /// The platform's ids, as it gave them when we sent the messages.
    pub message_ids: Vec<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReceiptKind {
    Received,
    Seen,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AttachmentKind {
    #[default]
    Image,
    /// Anything else: only offered for download, never shown.
    File,
    /// An image, shown without a bubble. In a reply its id is Zalo's id of the sticker, and there is no `media` row.
    Sticker,
    /// From customers only. Coordinates, no file.
    Location,
    /// From customers only. Its `media` row is the picture of the page, if it has one.
    Link,
    /// From customers only.
    Video,
    /// Voice message, from customers only.
    Audio,
    /// From customers only: something we cannot show. What it was is in the message's `raw_payload`.
    Unsupported,
}

impl AttachmentKind {
    /// As in JSON and in `media.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::File => "file",
            Self::Sticker => "sticker",
            Self::Location => "location",
            Self::Link => "link",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Unsupported => "unsupported",
        }
    }
}

/// WGS 84 degrees.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
}

/// A web page a customer shared. Only a click opens it: it is a stranger's.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    /// http(s), checked at the webhook.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The picture is at `GET /media/{id}`, like an image.
    pub has_thumbnail: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Video {
    /// A picture of it, at `GET /media/{poster_id}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Attachment as the platform sends it. Platform URLs usually expire, so the worker copies the file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InboundAttachment {
    #[serde(rename = "type")]
    pub kind: AttachmentKind,
    /// Everything but a location and an unsupported one. For a link, the page itself.
    pub url: Option<String>,
    /// Files only.
    pub name: Option<String>,
    /// Files only, as the platform says.
    pub size: Option<u64>,
    /// Locations only.
    pub coordinates: Option<Coordinates>,
    /// Links and videos only.
    pub description: Option<String>,
    /// Links and videos only: address of a picture.
    pub thumbnail: Option<String>,
}

/// The id is chosen at the webhook, before the file is downloaded, so it is the same in the pending and
/// the persisted message.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeAttachment {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: AttachmentKind,
    /// What to download. `None` for a location, for a link without a picture and when unsupported.
    pub source_url: Option<String>,
    /// Always set for a file.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub coordinates: Option<Coordinates>,
    #[serde(default)]
    pub link: Option<Link>,
    #[serde(default)]
    pub video: Option<Video>,
    /// Set together with `Video::poster_id`.
    #[serde(default)]
    pub poster_url: Option<String>,
}

/// What clients see; the bytes are at `GET /media/{id}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDto {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: AttachmentKind,
    /// Always set for a file, never for an image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Bytes. Files only, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Always set for a location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinates: Option<Coordinates>,
    /// Always set for a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    /// Always set for a video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<Video>,
}

pub const IMAGE_PREVIEW: &str = "[Hình ảnh]";
pub const STICKER_PREVIEW: &str = "[Sticker]";
pub const LOCATION_PREVIEW: &str = "[Vị trí]";
pub const VIDEO_PREVIEW: &str = "[Video]";
pub const VOICE_PREVIEW: &str = "[Tin thoại]";
pub const UNSUPPORTED_PREVIEW: &str = "[Tin chưa hỗ trợ]";

/// Conversation list preview. Same rule as the SQL function `message_preview` and the web UI.
pub fn message_preview(content: &str, attachments: &[AttachmentDto]) -> String {
    match attachments.first() {
        Some(a) if content.is_empty() => match a.kind {
            AttachmentKind::Image => IMAGE_PREVIEW.to_string(),
            AttachmentKind::File => format!("[File] {}", a.name.as_deref().unwrap_or_default()),
            AttachmentKind::Sticker => STICKER_PREVIEW.to_string(),
            AttachmentKind::Location => LOCATION_PREVIEW.to_string(),
            AttachmentKind::Video => VIDEO_PREVIEW.to_string(),
            AttachmentKind::Audio => VOICE_PREVIEW.to_string(),
            AttachmentKind::Unsupported => UNSUPPORTED_PREVIEW.to_string(),
            AttachmentKind::Link => {
                let shown = a.link.as_ref().map(|l| l.description.as_ref().unwrap_or(&l.url));
                format!("[Liên kết] {}", shown.map_or("", String::as_str))
            }
        },
        _ => content.to_string(),
    }
}

/// Queue job payload. Stable identity = (channel_id, external_message_id).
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
    /// Absent in jobs enqueued before images existed.
    #[serde(default)]
    pub attachments: Vec<EnvelopeAttachment>,
    #[serde(default)]
    pub quoted_id: Option<String>,
}

impl MessageEnvelope {
    /// Not looked up yet.
    pub fn quote(&self) -> Option<Quote> {
        self.quoted_id.clone().map(|id| Quote { id, message: None })
    }

    /// Queue idempotency key and realtime/UI key: a redelivered message gets the same key.
    pub fn message_key(&self) -> String {
        message_key(&self.channel_id, &self.external_message_id)
    }

    pub fn attachment_dtos(&self) -> Vec<AttachmentDto> {
        self.attachments
            .iter()
            .map(|a| AttachmentDto {
                id: a.id.clone(),
                kind: a.kind,
                name: a.name.clone(),
                size: a.size,
                coordinates: a.coordinates,
                link: a.link.clone(),
                video: a.video.clone(),
            })
            .collect()
    }
}

pub fn message_key(channel_id: &str, external_message_id: &str) -> String {
    format!("{channel_id}:{external_message_id}")
}

/// Worker (outbox dispatcher) -> API (WebSocket). Not durable: clients resync over REST after reconnect.
pub const REALTIME_CHANNEL: &str = "mtm:events";

/// Wake-up hint only: the job is already committed in PG and workers also poll.
pub const QUEUE_WAKE_CHANNEL: &str = "mtm:queue:ingest";

/// Wake-up hint only: the sender also polls (`OUTBOUND_POLL_MS`).
pub const OUTBOUND_WAKE_CHANNEL: &str = "mtm:outbound";

pub const AGENT_SENDER: &str = "agent";

/// Body of `POST /conversations/{id}/messages` (agent reply).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendReplyRequest {
    /// Generated once per message and reused on every retry, so the reply is stored and sent once.
    pub client_message_id: String,
    /// May be empty when there is an attachment.
    pub content: String,
    /// Ids returned by `POST /conversations/{id}/media`.
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    /// Zalo's id of a sticker. Sent alone: no text, no attachments.
    #[serde(default)]
    pub sticker_id: Option<String>,
    /// Our id of the message to quote. With a text only: Zalo has no other quotes.
    #[serde(default)]
    pub quote_message_id: Option<i64>,
}

/// Derived from the client id, so the unique `(channel_id, external_message_id)` is the idempotency check.
pub fn outbound_external_id(client_message_id: &str) -> String {
    format!("out-{client_message_id}")
}

/// Sent with an `Idempotency-Key` header (the message key), so a resend after a crash is recognized.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSendRequest {
    pub channel_id: String,
    pub conversation_id: String,
    pub recipient_id: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PlatformAttachment>,
    /// The platform's own id of the quoted message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformAttachment {
    #[serde(rename = "type")]
    pub kind: AttachmentKind,
    /// From [`PlatformUploadResponse`]; for a sticker, its id at the platform.
    pub media_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Answer of the platform's `POST /media` (the bytes as the body).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformUploadResponse {
    pub media_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSendResponse {
    pub provider_message_id: String,
}

/// Only moves sending -> sent | failed | unknown; failed and unknown are left only by an agent's choice.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeliveryStatus {
    Sending,
    Sent,
    Failed,
    /// The platform's answer was lost and its history does not show the reply (ADR-012).
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryDto {
    pub status: DeliveryStatus,
    pub attempts: i32,
    /// +1 on every change; clients keep the highest version (events may arrive out of order).
    pub version: i32,
    pub error: Option<String>,
    /// `failed` or `unknown`, and an agent has dealt with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismissed: bool,
    pub delivered_at: Option<DateTime<Utc>>,
    pub provider_message_id: Option<String>,
    #[serde(flatten)]
    pub receipts: Receipts,
}

/// When the customer had the whole reply, and had seen it. Same shape as the SQL function `message_receipts_of`.
/// Zalo only tells for its phone app, so `None` does not mean "not seen".
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Receipts {
    #[serde(default)]
    pub received_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub seen_at: Option<DateTime<Utc>>,
}

/// Only moves forward: pending -> persisted | failed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageState {
    Pending,
    Persisted,
    Failed,
}

/// The message that a message answers. Same shape as the SQL function `message_quote`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    /// The platform's id of it.
    pub id: String,
    /// `None`: we do not have it (yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<QuotedMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuotedMessage {
    pub id: i64,
    pub message_key: String,
    pub direction: String,
    /// Only its beginning.
    pub content: String,
    pub attachments: Vec<AttachmentDto>,
}

/// Same shape over REST and WebSocket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MessageDto {
    /// The UI upserts by this key, never appends blindly.
    pub message_key: String,
    pub id: Option<i64>,
    pub channel_id: String,
    pub conversation_id: Option<i64>,
    pub external_conversation_id: String,
    pub external_message_id: String,
    pub sender_id: String,
    pub direction: String,
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
    pub sent_at: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub persisted_at: Option<DateTime<Utc>>,
    pub state: MessageState,
    pub trace_id: String,
    /// Outbound only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<DeliveryDto>,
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
    /// May hold ids of deleted labels: ignore those.
    #[serde(default)]
    pub label_ids: Vec<i64>,
    /// +1 on every change of `label_ids`. Clients keep the highest.
    #[serde(default)]
    pub labels_version: i32,
}

/// Labels for the channels attached to the group (ADR-023).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelGroupDto {
    pub id: i64,
    pub name: String,
    pub channels: Vec<String>,
    pub labels: Vec<LabelDto>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelDto {
    pub id: i64,
    pub name: String,
    pub shortcut: Option<String>,
    pub background: String,
    pub color: String,
    pub position: i32,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LabelInput {
    pub name: String,
    /// The key pressed with Alt: 1-9 or A-Z.
    #[serde(default)]
    pub shortcut: Option<String>,
    /// `#rrggbb`.
    pub background: String,
    pub color: String,
    /// `None` = after the others when created, not changed when edited.
    #[serde(default)]
    pub position: Option<i32>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelEventDto {
    pub id: i64,
    pub label_id: i64,
    pub label_name: String,
    /// `added` or `removed`.
    pub action: String,
    pub actor: String,
    pub created_at: DateTime<Utc>,
}

/// Quick messages for the channels attached to the group (ADR-026).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickMessageGroupDto {
    pub id: i64,
    pub name: String,
    pub channels: Vec<String>,
    pub messages: Vec<QuickMessageDto>,
    /// Vpage "/STT": those without a shortcut are found as "/" and their number in the list of enabled ones.
    pub auto_numbers: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickMessageDto {
    pub id: i64,
    /// Typed after "/", without it.
    pub shortcut: Option<String>,
    pub title: String,
    pub background: String,
    pub color: String,
    pub category: Option<String>,
    pub position: i32,
    pub content: String,
    pub attachments: Vec<AttachmentDto>,
    /// Sent after it, in order.
    pub children: Vec<QuickChildDto>,
    pub enabled: bool,
    /// "Ưu tiên gửi": the text alone first, then the pictures and files. Otherwise pictures first, the text with them.
    pub text_first: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChildDto {
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuickMessageInput {
    #[serde(default)]
    pub shortcut: Option<String>,
    pub title: String,
    /// `#rrggbb`, of the title.
    pub background: String,
    pub color: String,
    #[serde(default)]
    pub category: Option<String>,
    /// `None` = after the others when created, not changed when edited.
    #[serde(default)]
    pub position: Option<i32>,
    #[serde(default)]
    pub content: String,
    /// From `POST /quick-messages/media`.
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    #[serde(default)]
    pub children: Vec<QuickChildInput>,
    pub enabled: bool,
    #[serde(default)]
    pub text_first: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuickChildInput {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachment_ids: Vec<String>,
}

/// `POST /conversations/{id}/notes`. An internal note (ADR-025).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoteInput {
    /// Made once per note; a retry uses the same.
    pub client_note_id: String,
    #[serde(default)]
    pub content: String,
    /// Background, `#rrggbb`.
    #[serde(default)]
    pub color: Option<String>,
    /// From `POST /conversations/{id}/media`.
    #[serde(default)]
    pub attachment_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteDto {
    pub id: i64,
    pub content: String,
    pub color: Option<String>,
    pub attachments: Vec<AttachmentDto>,
    pub actor: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub conversation: ConversationDto,
    /// The newest message that matches. `None` = only the customer matches.
    pub message: Option<MatchedMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedMessage {
    pub message_key: String,
    pub content: String,
    pub sent_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RealtimeEvent {
    /// Committed to PostgreSQL (from the transactional outbox).
    #[serde(rename = "message.persisted", rename_all = "camelCase")]
    MessagePersisted {
        event_id: String,
        channel_id: String,
        message: MessageDto,
        conversation: ConversationDto,
    },
    /// Write-behind: job durable, business rows not yet; replaced later by `message.persisted`.
    #[serde(rename = "message.pending", rename_all = "camelCase")]
    MessagePending {
        event_id: String,
        channel_id: String,
        message: MessageDto,
    },
    /// Delivery change of an agent reply. Clients keep the highest `delivery.version`.
    #[serde(rename = "message.updated", rename_all = "camelCase")]
    MessageUpdated {
        event_id: String,
        channel_id: String,
        message: MessageDto,
    },
    /// The labels of a conversation changed. Clients keep the highest `labelsVersion`.
    #[serde(rename = "conversation.labels", rename_all = "camelCase")]
    ConversationLabels {
        event_id: String,
        channel_id: String,
        conversation: ConversationDto,
    },
    /// A note was added or deleted: load the notes of this conversation again.
    #[serde(rename = "conversation.notes", rename_all = "camelCase")]
    ConversationNotes {
        event_id: String,
        channel_id: String,
        conversation_id: i64,
    },
    /// Quick messages or their groups changed: load them again.
    #[serde(rename = "quick_messages.changed", rename_all = "camelCase")]
    QuickMessagesChanged { event_id: String },
    /// The labels themselves, or the channels they are for, changed: load them again.
    #[serde(rename = "labels.changed", rename_all = "camelCase")]
    LabelsChanged { event_id: String },
    /// Events may have been missed: reload over REST.
    #[serde(rename = "resync", rename_all = "camelCase")]
    Resync { reason: String },
}

impl RealtimeEvent {
    /// `None` = delivered to every client.
    pub fn channel_id(&self) -> Option<&str> {
        match self {
            Self::MessagePersisted { channel_id, .. }
            | Self::MessagePending { channel_id, .. }
            | Self::MessageUpdated { channel_id, .. }
            | Self::ConversationLabels { channel_id, .. }
            | Self::ConversationNotes { channel_id, .. } => Some(channel_id),
            Self::LabelsChanged { .. } | Self::QuickMessagesChanged { .. } | Self::Resync { .. } => None,
        }
    }
}

/// Redis hash `messageKey -> MessageDto JSON` of messages accepted but not yet committed.
pub const PENDING_HASH: &str = "mtm:pending";
/// Set by the worker after COMMIT so a late pending write can never resurrect a message as pending.
pub const DONE_KEY_PREFIX: &str = "mtm:done:";
pub const DONE_TTL_SECS: u64 = 600;

/// Negative id of a conversation that exists only as pending messages. Must match the web UI
/// (`provisionalId`): FNV-1a 64, kept below 2^52 so it is exact in JavaScript.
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
    fn unknown_attachments_are_kept_as_unsupported_and_a_gif_is_an_image() {
        let parse = |attachment: &str| {
            let body = format!(
                r#"{{"platform":"mock","channelId":"c","messageId":"m","senderId":"s","conversationId":"v","content":"",
                "sentAt":"2026-12-08T06:00:00Z","attachments":[{attachment}]}}"#
            );
            serde_json::from_str::<MockWebhookRequest>(&body).map(|mut r| r.attachments.remove(0))
        };
        let unsupported = InboundAttachment { kind: AttachmentKind::Unsupported, ..Default::default() };
        for a in [
            r#"{"type":"business_card","payload":{"phone":"0900"}}"#,
            r#"{"type":"unsupported","url":"http://x/a"}"#,
            r#"{"type":""}"#,
        ] {
            assert_eq!(parse(a).unwrap(), unsupported, "{a}");
        }
        let image = InboundAttachment { url: Some("http://x/a.gif".into()), ..Default::default() };
        assert_eq!(parse(r#"{"type":"gif","url":"http://x/a.gif","thumbnail":"http://x/a.jpg"}"#).unwrap(), image);
        // A type we know must still be well formed.
        for a in [r#"{"url":"http://x/a"}"#, r#"{"type":1}"#, r#"{"type":"image","url":"http://x/a","extra":1}"#, "1"] {
            assert!(parse(a).is_err(), "{a}");
        }
    }

    #[test]
    fn jobs_enqueued_before_images_still_parse() {
        let job = r#"{"schema_version":1,"trace_id":"t","platform":"mock","channel_id":"c","external_message_id":"m",
            "external_customer_id":"s","external_conversation_id":"v","content":"x","sent_at":"2026-12-08T06:00:00Z",
            "received_at":"2026-12-08T06:00:00Z","raw_payload":{},"source":"mock"}"#;
        assert!(serde_json::from_str::<MessageEnvelope>(job).expect("old job").attachments.is_empty());
    }

    #[test]
    fn preview_names_the_attachment_only_without_text() {
        let image = [AttachmentDto { id: "1".into(), ..Default::default() }];
        let file = [AttachmentDto { kind: AttachmentKind::File, name: Some("a.pdf".into()), ..image[0].clone() }];
        let sticker = [AttachmentDto { kind: AttachmentKind::Sticker, ..image[0].clone() }];
        assert_eq!(message_preview("", &file), "[File] a.pdf");
        assert_eq!(message_preview("", &sticker), STICKER_PREVIEW);
        let location = [AttachmentDto { kind: AttachmentKind::Location, ..image[0].clone() }];
        assert_eq!(message_preview("", &location), LOCATION_PREVIEW);
        let link = |description: Option<&str>| {
            let link = Link { url: "https://a.vn/b".into(), description: description.map(Into::into), has_thumbnail: false };
            [AttachmentDto { kind: AttachmentKind::Link, link: Some(link), ..image[0].clone() }]
        };
        assert_eq!(message_preview("", &link(Some("iPhone 17"))), "[Liên kết] iPhone 17");
        assert_eq!(message_preview("", &link(None)), "[Liên kết] https://a.vn/b");
        let video = [AttachmentDto { kind: AttachmentKind::Video, ..image[0].clone() }];
        assert_eq!(message_preview("", &video), VIDEO_PREVIEW);
        let voice = [AttachmentDto { kind: AttachmentKind::Audio, ..image[0].clone() }];
        assert_eq!(message_preview("", &voice), VOICE_PREVIEW);
        assert_eq!(message_preview("", &image), IMAGE_PREVIEW);
        assert_eq!(message_preview("xem giúp mình", &image), "xem giúp mình");
        assert_eq!(message_preview("hi", &[]), "hi");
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
