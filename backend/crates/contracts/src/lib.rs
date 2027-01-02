//! Data shapes shared between API and worker. Kept free of IO.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Bump when [`MessageEnvelope`] changes so jobs already in the queue can still be read.
/// 2: [`MessageEnvelope::direction`] (absent in version 1: inbound).
pub const ENVELOPE_SCHEMA_VERSION: u16 = 2;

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
        } else if serde_json::from_value(kind.into()).unwrap_or(AttachmentKind::Unsupported)
            == AttachmentKind::Unsupported
        {
            return Ok(InboundAttachment {
                kind: AttachmentKind::Unsupported,
                ..Default::default()
            });
        }
        serde_json::from_value(a)
    };
    Vec::<serde_json::Value>::deserialize(d)?
        .into_iter()
        .map(read)
        .collect::<Result<_, _>>()
        .map_err(serde::de::Error::custom)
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
    /// Outbound: the page sent it from outside MTMPage (the platform's own inbox, a phone), or it is the platform's
    /// echo of a reply we sent (ADR-030). The customer is the one it was sent to.
    #[serde(default)]
    pub direction: Direction,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Inbound,
    Outbound,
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
    /// Replies: the staff member who sent it from MTMPage. `None` for customer messages and older replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_id: Option<i64>,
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
    /// Staff in charge (Chia hội thoại). `None` with `team_id` = the team has it; both `None` = waiting.
    #[serde(default)]
    pub assignee_id: Option<i64>,
    #[serde(default)]
    pub team_id: Option<i64>,
    /// +1 on every change of the two above. Clients keep the highest; a change must name the one it saw.
    #[serde(default)]
    pub assignment_version: i32,
    /// The last message was sent by the page (shown as a reply arrow).
    #[serde(default)]
    pub last_message_outbound: bool,
    /// Who sent it, when a staff member did.
    #[serde(default)]
    pub last_staff_id: Option<i64>,
    /// Typed by a staff member; `None` = show `external_customer_id`.
    #[serde(default)]
    pub customer_name: Option<String>,
    /// The main phone, `0` and the digits: typed by a staff member, else the last one the customer wrote.
    #[serde(default)]
    pub customer_phone: Option<String>,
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
    /// Changes on every save of the label: sent back with `PUT`, see `LabelInput::version`.
    pub version: i64,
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
    /// When edited: the `version` the label had when the form was opened. Someone saved it since: 409, nothing
    /// changed, instead of putting back what they changed. `None` = saved whatever came before.
    #[serde(default)]
    pub version: Option<i64>,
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

/// Báo cáo > Nhãn hội thoại: one label over the days asked, Vietnam time.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelReportRowDto {
    pub label_id: i64,
    /// Its name now; a deleted label (history only) keeps the name it had when last added or removed.
    pub name: String,
    /// `None`: the label was deleted.
    pub group_id: Option<i64>,
    /// "Nhãn hội thoại": conversations that have it. "Lịch sử gắn gỡ nhãn": times it was added plus removed.
    pub total: i64,
    /// History only (0 otherwise).
    pub added: i64,
    pub removed: i64,
    /// `total` by day: index 0 is the first day asked.
    pub by_day: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelReportDto {
    /// Days in the range, both ends included: the length of every `by_day`.
    pub days: usize,
    /// Most used first.
    pub rows: Vec<LabelReportRowDto>,
}

/// Báo cáo nhân viên > Tương tác theo nhân viên: one person, or everyone (`staff_id: None`, "Tổng"). The total
/// counts a customer or a phone once, even if several people wrote to them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StaffReportRowDto {
    pub staff_id: Option<i64>,
    pub name: String,
    /// Tương tác > Nhắn tin: the (conversation, day) pairs in which they wrote.
    pub interactions: i64,
    /// Khách hàng > Tổng: the customers they wrote to.
    pub customers: i64,
    /// Khách mới: the customer was created in the range ("Theo ngày tạo"); Khách cũ: before it.
    pub new_customers: i64,
    pub old_customers: i64,
    /// SĐT mang về: phones those customers first wrote in the range.
    pub phones: i64,
    /// Thời gian phản hồi trung bình, in seconds: from the first unanswered customer message to their answer.
    /// None: they answered no customer message in the range.
    pub avg_response_secs: Option<i64>,
    /// How many answers the average is of.
    pub replies: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StaffReportDto {
    pub total: StaffReportRowDto,
    /// Most interactions first.
    pub rows: Vec<StaffReportRowDto>,
}

/// Cài đặt > Lịch sử đăng nhập/đăng xuất: one sign-in, sign-out or refused sign-in.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoginEventDto {
    pub id: i64,
    /// ok (Đăng nhập) | logout (Đăng xuất) | wrong (wrong password or no such account) | locked | hours (outside
    /// the hours the account may sign in).
    pub result: String,
    /// As typed at the login: with `wrong` it may be no account at all.
    pub username: String,
    /// The account's name now. None: no such account, or deleted since.
    pub display_name: Option<String>,
    /// None: not known (a proxy that is not trusted).
    pub ip: Option<String>,
    /// None: recorded before the browser was kept.
    pub user_agent: Option<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoginHistoryDto {
    /// All the events of the filter ("Số lượng"), not only this page.
    pub total: i64,
    /// Newest first.
    pub items: Vec<LoginEventDto>,
}

/// How a Lịch hẹn repeats.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    None,
    Daily,
    Weekly,
    Monthly,
}

impl Repeat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    /// What the database holds; anything else is taken as no repeat.
    pub fn parse(s: &str) -> Self {
        match s {
            "daily" => Self::Daily,
            "weekly" => Self::Weekly,
            "monthly" => Self::Monthly,
            _ => Self::None,
        }
    }
}

/// Body of `POST /conversations/{id}/appointments` and `PUT /appointments/{id}` (Thêm / Sửa lịch hẹn).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppointmentInput {
    pub content: String,
    pub remind_at: DateTime<Utc>,
    /// "Người nhận thông báo": staff ids, at least one.
    pub recipient_ids: Vec<i64>,
    #[serde(default)]
    pub repeat: Repeat,
    /// "Thời gian kết thúc" of a repeat: the last day (Vietnam time) an occurrence may fall on. `None` = no end.
    #[serde(default)]
    pub repeat_until: Option<chrono::NaiveDate>,
}

/// A Lịch hẹn. `status`: pending, done or cancelled; a pending one past `remind_at` is "Quá hạn".
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppointmentDto {
    pub id: i64,
    pub conversation_id: i64,
    pub content: String,
    pub remind_at: DateTime<Utc>,
    pub recipient_ids: Vec<i64>,
    pub repeat: Repeat,
    pub repeat_until: Option<chrono::NaiveDate>,
    pub status: String,
    pub created_by: Option<i64>,
    pub created_by_name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub finished_by_name: Option<String>,
    pub finished_at: Option<DateTime<Utc>>,
    /// In the lists that are not of one conversation: to show the customer and open it. `None` = not one the
    /// person sees now (Chia hội thoại).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationDto>,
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
    /// Changes on every save: sent back with `PUT`, see `QuickMessageInput::version`.
    pub version: i64,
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
    /// When edited: the `version` it had when the form was opened; someone saved it since = 409, nothing changed.
    #[serde(default)]
    pub version: Option<i64>,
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

/// The person signed in (ADR-027).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeDto {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// "director" ("Giám đốc doanh nghiệp") or "agent" ("Nhân viên trực page").
    pub role: String,
    /// Keys of the rights of its permission group (Phân quyền).
    pub rights: Vec<String>,
}

/// A row of the staff page (Cài đặt > Nhân viên).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffDto {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// "director" (manages staff) or "agent".
    pub role: String,
    pub group_id: i64,
    pub group_name: String,
    pub locked: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub login_hours: LoginHoursDto,
    /// Phân quyền page. A director always has every page.
    pub page_access: PageAccessDto,
}

/// Phân quyền page: every connected page, those connected later too (`all`), or only `channels`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageAccessDto {
    pub all: bool,
    #[serde(default)]
    pub channels: Vec<String>,
}

/// A row of Cài đặt > Nhân viên > Nhóm quyền.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionGroupDto {
    pub id: i64,
    pub name: String,
    /// "director", "agent" (the two built-in groups, which cannot be changed) or "custom".
    pub kind: String,
    pub active: bool,
    pub staff_count: i64,
    /// What the group may do (fixed for the built-in groups).
    pub rights: Vec<String>,
}

/// One row of the Phân quyền tab.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RightDto {
    pub section: String,
    pub key: String,
    pub label: String,
}

/// "Chỉ cho phép đăng nhập theo thời gian bên dưới": minutes after midnight, Vietnam time; from > to wraps past
/// midnight. Never applies to a director.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoginHoursDto {
    pub enabled: bool,
    pub from: i16,
    pub to: i16,
}

/// Cài đặt > Chia hội thoại: the switches. Durations are minutes; times of day are minutes after midnight,
/// Vietnam time. Missing fields take their default, so a stored value from an older version still reads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AssignmentSettings {
    /// "Bật tính năng chia hội thoại".
    pub enabled: bool,
    /// "staff" (Chia theo nhân viên), "team" (Chia theo nhóm), "shift" (Chia theo ca) or "manual" (Chia thủ công).
    pub mode: String,
    /// "Chỉ chia hội thoại trong khung giờ".
    pub hours: LoginHoursDto,
    pub staff: StaffModeSettings,
    pub team: TeamModeSettings,
    pub shift: ShiftModeSettings,
    pub manual: ManualModeSettings,
}

impl Default for AssignmentSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "staff".into(),
            hours: LoginHoursDto {
                enabled: false,
                from: 7 * 60,
                to: 23 * 60 + 55,
            },
            staff: StaffModeSettings::default(),
            team: TeamModeSettings::default(),
            shift: ShiftModeSettings::default(),
            manual: ManualModeSettings::default(),
        }
    }
}

/// Chia theo nhân viên.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct StaffModeSettings {
    /// "Không chia hội thoại cho nhân viên có số hội thoại [Chưa đọc|Chưa trả lời] vượt quá N".
    pub limit_enabled: bool,
    /// "unread" or "unreplied".
    pub limit_kind: String,
    pub limit: i32,
    /// "Chỉ chia hội thoại cho nhân viên đang online", away after `away_minutes` without using the inbox.
    pub online_only: bool,
    pub away_minutes: i32,
    /// "Chuyển hội thoại cho nhân viên khác nếu hội thoại [Chưa trả lời|Chưa đọc] sau N".
    pub transfer_enabled: bool,
    pub transfer_kind: String,
    pub transfer_minutes: i32,
    /// "Chia hội thoại theo tỉ lệ cho tất cả nhân viên khi không có nhân viên nào online".
    pub fallback_all: bool,
    /// "Cho phép nhân viên không nằm trong danh sách xem được tất cả các hội thoại".
    pub outsiders_see_all: bool,
    /// "Cho phép nhân viên xem hội thoại của các page không nằm trong cấu hình nào".
    pub unconfigured_visible: bool,
    /// "Cho phép nhân viên tự chọn trạng thái Nhận hội thoại/ngừng nhận hội thoại".
    pub self_status: bool,
}

impl Default for StaffModeSettings {
    fn default() -> Self {
        Self {
            limit_enabled: false,
            limit_kind: "unread".into(),
            limit: 100,
            online_only: true,
            away_minutes: 30,
            transfer_enabled: false,
            transfer_kind: "unreplied".into(),
            transfer_minutes: 60,
            fallback_all: false,
            outsiders_see_all: false,
            unconfigured_visible: true,
            self_status: true,
        }
    }
}

/// Chia theo nhóm.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamModeSettings {
    pub outsiders_see_all: bool,
    pub unconfigured_visible: bool,
}

/// Chia theo ca: conversations go to those in a shift now (and online, when chosen). When a shift ends, what
/// someone holds stays with them unless the transfer moves it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShiftModeSettings {
    /// "Chỉ chia hội thoại cho nhân viên đang online", away after `away_minutes` without using the inbox.
    pub online_only: bool,
    pub away_minutes: i32,
    /// "Chuyển hội thoại cho nhân viên khác nếu hội thoại [Chưa trả lời|Chưa đọc] sau N": to someone in a shift now.
    pub transfer_enabled: bool,
    pub transfer_kind: String,
    pub transfer_minutes: i32,
    /// "Cho phép nhân viên ngoài danh sách xem tất cả hội thoại".
    pub outsiders_see_all: bool,
    /// "Cho phép nhân viên xem hội thoại của các page không nằm trong cấu hình nào".
    pub unconfigured_visible: bool,
    /// "Cho phép nhân viên tự chọn trạng thái Nhận hội thoại/ngừng nhận hội thoại".
    pub self_status: bool,
}

impl Default for ShiftModeSettings {
    fn default() -> Self {
        Self {
            online_only: true,
            away_minutes: 30,
            transfer_enabled: false,
            transfer_kind: "unreplied".into(),
            transfer_minutes: 60,
            outsiders_see_all: false,
            unconfigured_visible: true,
            self_status: true,
        }
    }
}

/// Chia thủ công.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ManualModeSettings {
    /// "Tự động chuyển hội thoại về danh sách chờ Chia nếu nhân viên không trả lời sau N".
    pub return_enabled: bool,
    pub return_minutes: i32,
}

impl Default for ManualModeSettings {
    fn default() -> Self {
        Self {
            return_enabled: false,
            return_minutes: 20,
        }
    }
}

/// A "Cấu hình" of one mode. `id: None` = new (when saving).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentConfigDto {
    #[serde(default)]
    pub id: Option<i64>,
    pub mode: String,
    pub name: String,
    pub channels: Vec<String>,
    #[serde(default)]
    pub transfer_enabled: bool,
    #[serde(default)]
    pub transfer_staff: Vec<i64>,
    /// In list order ('staff' and 'manual').
    #[serde(default)]
    pub members: Vec<AssignmentMemberDto>,
    /// In list order ('team').
    #[serde(default)]
    pub teams: Vec<AssignmentTeamDto>,
    /// Ca làm việc, in list order (shift).
    #[serde(default)]
    pub shifts: Vec<AssignmentShiftDto>,
}

/// A "Ca làm việc" of Chia theo ca: on these days of the week (1 = Thứ 2 ... 7 = Chủ nhật), from `from` to `to`
/// (minutes after midnight, Vietnam time; `to < from` ends the next day), for these staff of the list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentShiftDto {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    pub weekdays: Vec<i16>,
    pub from: i16,
    pub to: i16,
    #[serde(default)]
    pub staff: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentMemberDto {
    pub staff_id: i64,
    /// Ticked in the list.
    #[serde(default)]
    pub member: bool,
    #[serde(default)]
    pub leader: bool,
    #[serde(default)]
    pub ratio: Option<i32>,
    #[serde(default)]
    pub paused: bool,
    /// Ngày cài đặt. Ignored when saving.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    /// Ngày nghỉ (shift): their shifts starting on these days are skipped.
    #[serde(default)]
    pub days_off: Vec<chrono::NaiveDate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentTeamDto {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    #[serde(default)]
    pub ratio: Option<i32>,
    #[serde(default)]
    pub members: Vec<TeamMemberDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberDto {
    pub staff_id: i64,
    #[serde(default)]
    pub leader: bool,
}

/// `GET /assignment` and the body of `PUT /assignment`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentSetupDto {
    pub settings: AssignmentSettings,
    pub configs: Vec<AssignmentConfigDto>,
    /// Which save this is (changes on every save). Sent back with `PUT`: if someone saved since, the save is refused
    /// (409) instead of putting back what they changed. Left out = saved whatever the last one was (scripts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
}

/// Someone conversations can be given to, as the inbox shows them.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonDto {
    pub id: i64,
    /// Empty, and not sent, for someone who does not split or manage conversations or staff (as Vpage shows an
    /// agent other people's names only): a login name is half of what signs in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub username: String,
    pub display_name: String,
    /// Empty, and not sent, as `username`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group_name: String,
    pub locked: bool,
    /// The inbox is open and was used within the away time.
    pub online: bool,
    pub receiving: bool,
}

/// One person (or team) in Theo dõi nhân viên / Báo cáo > Lịch sử nhận / chuyển hội thoại.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentStatDto {
    pub id: i64,
    pub name: String,
    /// Staff only.
    pub username: Option<String>,
    // Đã chia, in the range: conversations given to them (each once, by the first time in the range).
    /// "Tổng", even if moved on later.
    pub assigned: i64,
    /// "Khách hàng mới": the customer first wrote in the range.
    pub new_customers: i64,
    /// "Nhận từ nhân viên khác": it came from someone else (a team: from another team).
    pub from_others: i64,
    /// They (a member, for a team) answered after it was given.
    pub handled: i64,
    // Đã chuyển, in the range: times a conversation was taken from them.
    /// "Do nhân viên offline / ngoài ca làm việc": the split, because they were no longer there.
    pub moved_offline: i64,
    /// "Do quá thời gian không xử lý": the split, not answered in time.
    pub moved_late: i64,
    /// "Quản lý chuyển thủ công": by a person (a manager, or they passed it on themselves).
    pub moved_manual: i64,
    // Trạng thái, now.
    /// "Đang phụ trách".
    pub holding: i64,
    /// "Đang xử lý": read, the customer waits for an answer.
    pub processing: i64,
    /// "Chưa xử lý": not read yet.
    pub unhandled: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentStatsDto {
    pub from: DateTime<Utc>,
    /// Exclusive.
    pub to: DateTime<Utc>,
    /// Of the conversations given in the range: the customer first wrote in the range ("Khách mới") or before it.
    pub new_customers: i64,
    pub old_customers: i64,
    /// Most given first.
    pub staff: Vec<AssignmentStatDto>,
    pub teams: Vec<AssignmentStatDto>,
}

/// One line of a conversation's assignment history.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentEventDto {
    pub id: i64,
    pub from_staff: Option<String>,
    pub to_staff: Option<String>,
    pub from_team: Option<String>,
    pub to_team: Option<String>,
    /// `None` = the automatic split.
    pub by_staff: Option<String>,
    pub reason: String,
    pub at: DateTime<Utc>,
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

/// `PUT /conversations/{id}/customer`: the details a staff member changed. An absent field is left as it is, so a
/// phone the customer writes meanwhile is not overwritten; `null` or empty clears it. Outer `None` = absent.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomerInput {
    #[serde(default, deserialize_with = "given")]
    pub name: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    pub phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    pub email: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    pub address: Option<Option<String>>,
}

/// A field that is in the body, `null` included: absent stays `None` by `#[serde(default)]`.
fn given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

/// `GET /conversations/{id}/customer`: the customer of a conversation.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomerDto {
    pub id: i64,
    pub channel_id: String,
    pub external_customer_id: String,
    pub name: Option<String>,
    pub phone: Option<String>,
    /// The phone was typed by a staff member: a number the customer writes later does not replace it.
    pub phone_by_staff: bool,
    pub email: Option<String>,
    pub email_by_staff: bool,
    pub address: Option<String>,
    /// Every phone the customer wrote, newest first.
    pub phones: Vec<CustomerPhoneDto>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomerPhoneDto {
    pub phone: String,
    /// When the customer first wrote it.
    pub first_seen_at: DateTime<Utc>,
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

// Made, sent and dropped: boxing the big variants would only add allocations.
#[allow(clippy::large_enum_variant)]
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
        /// Who had the conversation when this happened (Chia hội thoại): only they, and those who see the whole
        /// channel, get the event. Absent in events stored before 19/12/2026: then only the latter.
        #[serde(default)]
        assignee_id: Option<i64>,
        #[serde(default)]
        team_id: Option<i64>,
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
        /// Who had the conversation when this happened (Chia hội thoại): only they, and those who see the whole
        /// channel, get the event. Absent in events stored before 19/12/2026: then only the latter.
        #[serde(default)]
        assignee_id: Option<i64>,
        #[serde(default)]
        team_id: Option<i64>,
    },
    /// Someone read the conversation (unread is one count for the whole shop): set it to 0 on every screen, unless
    /// the screen has a message newer than `last_message_at`, which came after this read and is still unread.
    #[serde(rename = "conversation.read", rename_all = "camelCase")]
    ConversationRead {
        event_id: String,
        channel_id: String,
        conversation_id: i64,
        /// The last message when it was read.
        last_message_at: Option<DateTime<Utc>>,
        /// Who had the conversation (Chia hội thoại): only they, and those who see the whole channel, get the event.
        #[serde(default)]
        assignee_id: Option<i64>,
        #[serde(default)]
        team_id: Option<i64>,
    },
    /// The customer's details changed (a staff member, or a phone or email the customer wrote): `conversation`
    /// carries the new name and phone; load the customer again.
    #[serde(rename = "customer.updated", rename_all = "camelCase")]
    CustomerUpdated {
        event_id: String,
        channel_id: String,
        conversation: ConversationDto,
    },
    /// The conversation was given to someone else (Chia hội thoại). Clients keep the highest `assignmentVersion`.
    #[serde(rename = "conversation.assignment", rename_all = "camelCase")]
    ConversationAssignment {
        event_id: String,
        channel_id: String,
        conversation: ConversationDto,
        /// Who had it, so that they can take it off their list.
        previous_assignee_id: Option<i64>,
        previous_team_id: Option<i64>,
    },
    /// Cài đặt > Chia hội thoại was saved: who sees what may have changed, load it again.
    #[serde(rename = "assignment.changed", rename_all = "camelCase")]
    AssignmentChanged { event_id: String },
    /// Quick messages or their groups changed: load them again.
    #[serde(rename = "quick_messages.changed", rename_all = "camelCase")]
    QuickMessagesChanged { event_id: String },
    /// The labels themselves, or the channels they are for, changed: load them again.
    #[serde(rename = "labels.changed", rename_all = "camelCase")]
    LabelsChanged { event_id: String },
    /// A Lịch hẹn was added, changed, finished or became due: load the appointments again. Only for `staff`.
    #[serde(rename = "appointments.changed", rename_all = "camelCase")]
    AppointmentsChanged { event_id: String, staff: Vec<i64> },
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
            | Self::CustomerUpdated { channel_id, .. }
            | Self::ConversationAssignment { channel_id, .. }
            | Self::ConversationNotes { channel_id, .. }
            | Self::ConversationRead { channel_id, .. } => Some(channel_id),
            Self::AssignmentChanged { .. }
            | Self::AppointmentsChanged { .. }
            | Self::LabelsChanged { .. }
            | Self::QuickMessagesChanged { .. }
            | Self::Resync { .. } => None,
        }
    }
}

/// Who, besides those who see a whole channel, an event is for once conversations are assigned.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Audience {
    /// Everyone who has the channel (or everyone, for events without one).
    #[default]
    Channel,
    /// Only the staff and teams named here, besides those who see the whole channel.
    Owners { staff: Vec<i64>, teams: Vec<i64> },
    /// Only these staff, whatever they see.
    Staff(Vec<i64>),
}

impl RealtimeEvent {
    pub fn audience(&self) -> Audience {
        let owners = |c: &ConversationDto, staff: Option<i64>, team: Option<i64>| Audience::Owners {
            staff: c.assignee_id.into_iter().chain(staff).collect(),
            teams: c.team_id.into_iter().chain(team).collect(),
        };
        match self {
            Self::MessagePersisted { conversation, .. }
            | Self::ConversationLabels { conversation, .. }
            | Self::CustomerUpdated { conversation, .. } => owners(conversation, None, None),
            Self::ConversationAssignment {
                conversation,
                previous_assignee_id,
                previous_team_id,
                ..
            } => owners(conversation, *previous_assignee_id, *previous_team_id),
            Self::MessageUpdated {
                assignee_id, team_id, ..
            }
            | Self::ConversationNotes {
                assignee_id, team_id, ..
            }
            | Self::ConversationRead {
                assignee_id, team_id, ..
            } => Audience::Owners {
                staff: assignee_id.iter().copied().collect(),
                teams: team_id.iter().copied().collect(),
            },
            // Not stored yet, so nobody has it: its stored copy follows within moments.
            Self::MessagePending { .. } => Audience::Owners {
                staff: Vec::new(),
                teams: Vec::new(),
            },
            Self::AppointmentsChanged { staff, .. } => Audience::Staff(staff.clone()),
            _ => Audience::Channel,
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
    for b in channel_id
        .bytes()
        .chain(std::iter::once(b':'))
        .chain(external_conversation_id.bytes())
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    -1 - (h % (1u64 << 52)) as i64
}

/// A page MTMPage is connected to (a channel: a Zalo OA, later a person's Zalo or a Facebook page), as the person
/// sees it in "Chọn các pages cần quản lý".
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageDto {
    /// The channel id, as conversations and messages carry it.
    pub id: String,
    /// zalo_oa | zalo_personal | facebook.
    pub platform: String,
    pub name: String,
    /// The page's id on its platform (the OA id), shown under its name; None for a page from the server's settings.
    pub external_id: Option<String>,
    pub avatar_url: Option<String>,
    /// active | token_invalid (Cần kết nối lại: the platform refuses our token) | webhook_lost | disconnected.
    pub status: String,
    /// Among the pages this person chose to work on.
    pub selected: bool,
}

/// A page as a director manages it (Cài đặt > Danh sách pages, ADR-030). Never the token itself.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDto {
    /// The channel id.
    pub id: String,
    pub platform: String,
    pub name: String,
    pub avatar_url: Option<String>,
    /// config: of MOCK_CHANNELS (a test page); connected: connected for real.
    pub source: String,
    /// The platform's id of the page.
    pub external_id: Option<String>,
    /// active | token_invalid | webhook_lost | disconnected.
    pub status: String,
    /// What the platform said when the status last changed.
    pub status_detail: Option<String>,
    pub status_checked_at: Option<DateTime<Utc>>,
    /// When the access token stops working, if known.
    pub credentials_expires_at: Option<DateTime<Utc>>,
    /// The last webhook event of the page.
    pub last_event_at: Option<DateTime<Utc>>,
    /// The worker renews the token before it expires.
    pub renewed: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PagesDto {
    /// Every connected page, by name. None selected: the person has not chosen yet.
    pub pages: Vec<PageDto>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_customer_field_left_out_is_not_the_same_as_null() {
        let input: CustomerInput = serde_json::from_str(r#"{"address": "12 Lê Lợi", "email": null}"#).unwrap();
        assert_eq!(input.name, None);
        assert_eq!(input.phone, None);
        assert_eq!(input.email, Some(None));
        assert_eq!(input.address, Some(Some("12 Lê Lợi".into())));
        assert!(serde_json::from_str::<CustomerInput>(r#"{"phones": []}"#).is_err());
    }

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
        let unsupported = InboundAttachment {
            kind: AttachmentKind::Unsupported,
            ..Default::default()
        };
        for a in [
            r#"{"type":"business_card","payload":{"phone":"0900"}}"#,
            r#"{"type":"unsupported","url":"http://x/a"}"#,
            r#"{"type":""}"#,
        ] {
            assert_eq!(parse(a).unwrap(), unsupported, "{a}");
        }
        let image = InboundAttachment {
            url: Some("http://x/a.gif".into()),
            ..Default::default()
        };
        assert_eq!(
            parse(r#"{"type":"gif","url":"http://x/a.gif","thumbnail":"http://x/a.jpg"}"#).unwrap(),
            image
        );
        // A type we know must still be well formed.
        for a in [
            r#"{"url":"http://x/a"}"#,
            r#"{"type":1}"#,
            r#"{"type":"image","url":"http://x/a","extra":1}"#,
            "1",
        ] {
            assert!(parse(a).is_err(), "{a}");
        }
    }

    #[test]
    fn jobs_enqueued_before_images_still_parse() {
        let job = r#"{"schema_version":1,"trace_id":"t","platform":"mock","channel_id":"c","external_message_id":"m",
            "external_customer_id":"s","external_conversation_id":"v","content":"x","sent_at":"2026-12-08T06:00:00Z",
            "received_at":"2026-12-08T06:00:00Z","raw_payload":{},"source":"mock"}"#;
        assert!(
            serde_json::from_str::<MessageEnvelope>(job)
                .expect("old job")
                .attachments
                .is_empty()
        );
    }

    #[test]
    fn preview_names_the_attachment_only_without_text() {
        let image = [AttachmentDto {
            id: "1".into(),
            ..Default::default()
        }];
        let file = [AttachmentDto {
            kind: AttachmentKind::File,
            name: Some("a.pdf".into()),
            ..image[0].clone()
        }];
        let sticker = [AttachmentDto {
            kind: AttachmentKind::Sticker,
            ..image[0].clone()
        }];
        assert_eq!(message_preview("", &file), "[File] a.pdf");
        assert_eq!(message_preview("", &sticker), STICKER_PREVIEW);
        let location = [AttachmentDto {
            kind: AttachmentKind::Location,
            ..image[0].clone()
        }];
        assert_eq!(message_preview("", &location), LOCATION_PREVIEW);
        let link = |description: Option<&str>| {
            let link = Link {
                url: "https://a.vn/b".into(),
                description: description.map(Into::into),
                has_thumbnail: false,
            };
            [AttachmentDto {
                kind: AttachmentKind::Link,
                link: Some(link),
                ..image[0].clone()
            }]
        };
        assert_eq!(message_preview("", &link(Some("iPhone 17"))), "[Liên kết] iPhone 17");
        assert_eq!(message_preview("", &link(None)), "[Liên kết] https://a.vn/b");
        let video = [AttachmentDto {
            kind: AttachmentKind::Video,
            ..image[0].clone()
        }];
        assert_eq!(message_preview("", &video), VIDEO_PREVIEW);
        let voice = [AttachmentDto {
            kind: AttachmentKind::Audio,
            ..image[0].clone()
        }];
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
        assert_eq!(
            provisional_conversation_id("oa-test-001", "conv-1"),
            PINNED_PROVISIONAL_ID
        );
        // Hashed as UTF-8 bytes on both sides, so an id with Vietnamese letters gives the same value too.
        assert_eq!(
            provisional_conversation_id("oa-test-002", "Khách Việt"),
            PINNED_PROVISIONAL_ID_UTF8
        );
    }
    // Same values in apps/web/src/lib/api.test.ts.
    const PINNED_PROVISIONAL_ID: i64 = -2_165_430_096_951_829;
    const PINNED_PROVISIONAL_ID_UTF8: i64 = -814_416_500_983_544;

    #[test]
    fn realtime_event_has_type_tag() {
        let ev = RealtimeEvent::Resync {
            reason: "redis reconnected".into(),
        };
        let json = serde_json::to_value(&ev).unwrap();
        assert_eq!(json["type"], "resync");
        assert_eq!(ev.channel_id(), None);
    }

    #[test]
    fn notes_go_only_to_who_has_the_conversation() {
        let ev: RealtimeEvent = serde_json::from_value(serde_json::json!({
            "type": "conversation.notes", "eventId": "e", "channelId": "oa", "conversationId": 5,
            "assigneeId": 3, "teamId": 2,
        }))
        .unwrap();
        assert_eq!(
            ev.audience(),
            Audience::Owners {
                staff: vec![3],
                teams: vec![2]
            }
        );
        // Stored before the fields existed: only those who see the whole channel.
        let old: RealtimeEvent = serde_json::from_value(serde_json::json!({
            "type": "conversation.notes", "eventId": "e", "channelId": "oa", "conversationId": 5,
        }))
        .unwrap();
        assert_eq!(
            old.audience(),
            Audience::Owners {
                staff: vec![],
                teams: vec![]
            }
        );
    }
}
