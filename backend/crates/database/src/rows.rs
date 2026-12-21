use chrono::{DateTime, Utc};
use contracts::{
    AttachmentDto, ConversationDto, DeliveryDto, DeliveryStatus, MessageDto, MessageState, Quote, Receipts, message_key,
};
use sqlx::types::Json;

#[derive(Debug)]
pub struct ConversationRow {
    pub id: i64,
    pub channel_id: String,
    pub external_conversation_id: String,
    pub external_customer_id: String,
    pub last_message_at: Option<DateTime<Utc>>,
    pub last_message_external_id: Option<String>,
    pub last_message_preview: Option<String>,
    pub unread_count: i32,
    pub updated_at: DateTime<Utc>,
    pub label_ids: Vec<i64>,
    pub labels_version: i32,
    pub assignee_id: Option<i64>,
    pub team_id: Option<i64>,
    pub assignment_version: i32,
    pub last_message_outbound: bool,
    pub last_staff_id: Option<i64>,
    pub customer_name: Option<String>,
    pub customer_phone: Option<String>,
}

impl From<ConversationRow> for ConversationDto {
    fn from(r: ConversationRow) -> Self {
        Self {
            id: r.id,
            channel_id: r.channel_id,
            external_conversation_id: r.external_conversation_id,
            external_customer_id: r.external_customer_id,
            last_message_at: r.last_message_at,
            last_message_external_id: r.last_message_external_id,
            last_message_preview: r.last_message_preview,
            unread_count: r.unread_count,
            updated_at: r.updated_at,
            label_ids: r.label_ids,
            labels_version: r.labels_version,
            assignee_id: r.assignee_id,
            team_id: r.team_id,
            assignment_version: r.assignment_version,
            last_message_outbound: r.last_message_outbound,
            last_staff_id: r.last_staff_id,
            customer_name: r.customer_name,
            customer_phone: r.customer_phone,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MessageRow {
    pub id: i64,
    pub channel_id: String,
    pub conversation_id: i64,
    pub external_conversation_id: String,
    pub external_message_id: String,
    pub sender_id: String,
    pub staff_id: Option<i64>,
    pub direction: String,
    pub content: String,
    pub attachments: Json<Vec<AttachmentDto>>,
    pub quote: Option<Json<Quote>>,
    pub sent_at: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub persisted_at: DateTime<Utc>,
    pub trace_id: String,
    // NULL / 0 for inbound messages.
    pub delivery_status: Option<String>,
    pub delivery_attempts: i32,
    pub delivery_version: i32,
    pub delivery_error: Option<String>,
    pub delivery_dismissed: bool,
    pub delivered_at: Option<DateTime<Utc>>,
    pub provider_message_id: Option<String>,
    pub receipts: Option<Json<Receipts>>,
}

impl From<MessageRow> for MessageDto {
    fn from(r: MessageRow) -> Self {
        let delivery = r.delivery_status.as_deref().map(|s| DeliveryDto {
            status: match s {
                "sent" => DeliveryStatus::Sent,
                "failed" => DeliveryStatus::Failed,
                "unknown" => DeliveryStatus::Unknown,
                _ => DeliveryStatus::Sending,
            },
            attempts: r.delivery_attempts,
            version: r.delivery_version,
            error: r.delivery_error.clone(),
            dismissed: r.delivery_dismissed,
            delivered_at: r.delivered_at,
            provider_message_id: r.provider_message_id.clone(),
            receipts: r.receipts.map(|x| x.0).unwrap_or_default(),
        });
        Self {
            message_key: message_key(&r.channel_id, &r.external_message_id),
            id: Some(r.id),
            channel_id: r.channel_id,
            conversation_id: Some(r.conversation_id),
            external_conversation_id: r.external_conversation_id,
            external_message_id: r.external_message_id,
            sender_id: r.sender_id,
            staff_id: r.staff_id,
            direction: r.direction,
            content: r.content,
            attachments: r.attachments.0,
            quote: r.quote.map(|q| q.0),
            sent_at: r.sent_at,
            received_at: r.received_at,
            persisted_at: Some(r.persisted_at),
            state: MessageState::Persisted,
            trace_id: r.trace_id,
            delivery,
        }
    }
}
