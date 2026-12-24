//! The mock platform of `mtm-sim` (ADR-009): a whole reply in one request, with an `Idempotency-Key`, so a crash or a
//! lost answer is fixed by sending again. The pages of MOCK_CHANNELS without a Zalo token go here.

use common::AppConfig;
use contracts::{
    AttachmentDto, AttachmentKind, PlatformAttachment, PlatformSendRequest, PlatformSendResponse,
    PlatformUploadResponse,
};
use database::outbound::OutboundJob;
use media::MediaStore;
use serde::de::DeserializeOwned;

use super::{Channel, Delivery, SendError};
use crate::sender::short;

pub struct MockChannel {
    http: reqwest::Client,
    media: MediaStore,
    upload_url: String,
    send_url: String,
}

impl MockChannel {
    pub fn new(cfg: &AppConfig, media: MediaStore) -> anyhow::Result<Self> {
        let base = cfg.platform_url.trim_end_matches('/');
        Ok(Self {
            http: reqwest::Client::builder().timeout(cfg.platform_timeout).build()?,
            media,
            upload_url: format!("{base}/media"),
            send_url: format!("{base}/send"),
        })
    }

    pub fn send_url(&self) -> &str {
        &self.send_url
    }

    async fn upload(&self, media_id: &str) -> Result<String, SendError> {
        let bytes = self.media.read(media_id).await.map_err(|e| {
            let msg = short(format!("cannot read attachment {media_id}: {e}"));
            if e.kind() == std::io::ErrorKind::NotFound {
                SendError::Refused(msg)
            } else {
                SendError::NotSent(msg)
            }
        })?;
        let content_type = media::image_content_type(&bytes).unwrap_or("application/octet-stream");
        let request = self
            .http
            .post(&self.upload_url)
            .header("Content-Type", content_type)
            .body(bytes);
        Ok(call::<PlatformUploadResponse>(request).await?.media_id)
    }
}

impl Channel for MockChannel {
    type Ready = Vec<PlatformAttachment>;

    fn name(&self) -> &'static str {
        "nền tảng thử"
    }

    fn delivery(&self) -> Delivery {
        Delivery::Keyed
    }

    fn parts(&self, _content: &str, _attachments: &[AttachmentDto]) -> usize {
        1
    }

    /// Uploaded again on every attempt: only the message itself is deduplicated by the platform.
    async fn prepare(&self, job: &OutboundJob, _part: usize) -> Result<Self::Ready, SendError> {
        let mut attachments = Vec::with_capacity(job.attachments.len());
        for a in job.attachments.iter() {
            let media_id = if a.kind == AttachmentKind::Sticker {
                a.id.clone()
            } else {
                self.upload(&a.id).await?
            };
            attachments.push(PlatformAttachment {
                kind: a.kind,
                media_id,
                name: a.name.clone(),
            });
        }
        Ok(attachments)
    }

    async fn send(
        &self,
        job: &OutboundJob,
        _part: usize,
        attachments: Self::Ready,
        key: &str,
    ) -> Result<String, SendError> {
        let body = PlatformSendRequest {
            channel_id: job.channel_id.clone(),
            conversation_id: job.external_conversation_id.clone(),
            recipient_id: job.recipient_id.clone(),
            content: job.content.clone(),
            attachments,
            quote_message_id: job.quoted_id.clone(),
        };
        let request = self
            .http
            .post(&self.send_url)
            .header("Idempotency-Key", key)
            .header("X-Trace-Id", &job.trace_id)
            .json(&body);
        Ok(call::<PlatformSendResponse>(request).await?.provider_message_id)
    }

    fn gave_up(&self, attempts: i32, reason: &str) -> String {
        format!("gave up after {attempts} attempts: {reason}")
    }
}

/// 408, 429, 5xx, a timeout or a connection error: not sent, retried. Other 4xx: refused.
async fn call<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, SendError> {
    let resp = request
        .send()
        .await
        .map_err(|e| SendError::NotSent(short(format!("request failed: {e}"))))?;
    let status = resp.status();
    if status.is_success() {
        return resp
            .json()
            .await
            .map_err(|e| SendError::NotSent(short(format!("invalid platform answer: {e}"))));
    }
    let text = resp.text().await.unwrap_or_default();
    let msg = short(format!("HTTP {}: {}", status.as_u16(), text.trim()));
    if status.is_server_error() || status.as_u16() == 408 || status.as_u16() == 429 {
        Err(SendError::NotSent(msg))
    } else {
        Err(SendError::Refused(msg))
    }
}
