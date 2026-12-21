//! Outbound sender (ADR-009). Only the oldest unsent reply of each conversation is claimed (order).
//! A crash loses nothing: the claim expires and another sender resends with the same
//! `Idempotency-Key`, so the platform keeps one copy. Zalo has no such key: its channels go through `zalo.rs`.

mod zalo;

use std::{sync::Arc, time::Duration};

use common::AppConfig;
use contracts::{
    AttachmentKind, PlatformAttachment, PlatformSendRequest, PlatformSendResponse, PlatformUploadResponse,
};
use database::outbound::{self, OutboundJob};
use media::MediaStore;
use serde::de::DeserializeOwned;
use sqlx::PgPool;
use tokio::sync::{Notify, watch};

use crate::zalo::ZaloApi;

const ERROR_BACKOFF: Duration = Duration::from_secs(1);
const RETRY_BASE: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
const MAX_ERROR_CHARS: usize = 300;

pub struct Sender {
    pool: PgPool,
    http: reqwest::Client,
    zalo: ZaloApi,
    media: MediaStore,
    /// Uploads plus send. Keeps the whole attempt below the claim timeout.
    timeout: Duration,
    upload_url: String,
    send_url: String,
    claimer: String,
    max_attempts: i32,
    batch: i64,
    /// TEST ONLY (T19): sleep after the platform accepted, before recording it.
    fault_sleep_after_send: Option<Duration>,
    outbox_notify: Arc<Notify>,
}

impl Sender {
    pub fn new(
        pool: PgPool,
        cfg: &AppConfig,
        outbox_notify: Arc<Notify>,
        fault_sleep_after_send: Option<Duration>,
    ) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder().timeout(cfg.platform_timeout).build()?;
        Ok(Self {
            pool,
            http,
            zalo: ZaloApi::new(cfg)?,
            media: MediaStore::configured(cfg)?,
            timeout: cfg.platform_timeout,
            upload_url: format!("{}/media", cfg.platform_url.trim_end_matches('/')),
            send_url: format!("{}/send", cfg.platform_url.trim_end_matches('/')),
            claimer: queue::unique_worker_name("sender"),
            max_attempts: cfg.outbound_max_attempts,
            batch: cfg.outbound_batch,
            fault_sleep_after_send,
            outbox_notify,
        })
    }

    pub async fn run(self, wake: Arc<Notify>, poll: Duration, mut shutdown: watch::Receiver<bool>) {
        tracing::info!(
            stage = "outbound.start",
            claimer = %self.claimer,
            url = %self.send_url,
            zalo_oas = ?self.zalo.oa_ids(),
            max_attempts = self.max_attempts,
            batch = self.batch,
            "sender started"
        );
        loop {
            tokio::select! {
                _ = wake.notified() => {}
                _ = tokio::time::sleep(poll) => {}
                _ = shutdown.wait_for(|stop| *stop) => {
                    tracing::info!(stage = "outbound.stop");
                    return;
                }
            }
            // After a reply is sent, the next one of the same conversation becomes due.
            loop {
                if *shutdown.borrow() {
                    break;
                }
                match self.round().await {
                    Ok(0) => break,
                    Ok(_) => continue,
                    Err(e) => {
                        tracing::warn!(stage = "outbound.error", error = %e, "claim failed, backing off");
                        tokio::time::sleep(ERROR_BACKOFF).await;
                        break;
                    }
                }
            }
        }
    }

    async fn round(&self) -> Result<usize, sqlx::Error> {
        let jobs = outbound::claim_due(&self.pool, &self.claimer, self.batch).await?;
        let claimed = jobs.len();
        if claimed > 0 {
            futures::future::join_all(jobs.into_iter().map(|job| self.deliver(job))).await;
            self.outbox_notify.notify_one();
        }
        Ok(claimed)
    }

    async fn deliver(&self, job: OutboundJob) {
        let key = job.message_key();
        let recorded = if self.zalo.serves(&job.channel_id) {
            self.deliver_zalo(&job).await
        } else {
            self.deliver_mock(&job, &key).await
        };
        match recorded {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(stage = "outbound.claim_lost", message_key = %key, "claim lost, another sender owns the reply")
            }
            Err(e) => tracing::error!(stage = "outbound.record_failed", message_key = %key, error = %e,
                "could not record the result, the reply is claimed again after the claim timeout"),
        }
    }

    async fn fault_after_send(&self, key: &str) {
        if let Some(pause) = self.fault_sleep_after_send {
            tracing::warn!(stage = "fault.after_send", message_key = %key, pause_ms = pause.as_millis() as u64,
                "FAULT INJECTION: pausing before recording the delivery");
            tokio::time::sleep(pause).await;
        }
    }

    async fn deliver_mock(&self, job: &OutboundJob, key: &str) -> Result<bool, sqlx::Error> {
        let started = std::time::Instant::now();
        let result = tokio::time::timeout(self.timeout, self.send(job, key))
            .await
            .unwrap_or_else(|_| Err(SendError::Transient("timed out".to_string())));
        let duration_ms = started.elapsed().as_millis() as u64;
        match &result {
            Ok(provider_id) => {
                self.fault_after_send(key).await;
                tracing::info!(stage = "outbound.sent", message_key = %key, trace_id = %job.trace_id,
                    attempt = job.delivery_attempts, provider_message_id = %provider_id, duration_ms);
                outbound::mark_sent(&self.pool, job.id, &self.claimer, provider_id).await
            }
            Err(SendError::Permanent(e)) => {
                tracing::warn!(stage = "outbound.failed", message_key = %key, trace_id = %job.trace_id,
                    attempt = job.delivery_attempts, error = %e, duration_ms, "platform refused the reply");
                outbound::mark_failed(&self.pool, job.id, &self.claimer, e).await
            }
            Err(SendError::Transient(e)) if job.delivery_attempts >= self.max_attempts => {
                tracing::warn!(stage = "outbound.failed", message_key = %key, trace_id = %job.trace_id,
                    attempt = job.delivery_attempts, error = %e, duration_ms, "attempts exhausted");
                let msg = format!("gave up after {} attempts: {e}", job.delivery_attempts);
                outbound::mark_failed(&self.pool, job.id, &self.claimer, &msg).await
            }
            Err(SendError::Transient(e)) => {
                let delay = backoff(job.delivery_attempts);
                tracing::info!(stage = "outbound.retry", message_key = %key, trace_id = %job.trace_id,
                    attempt = job.delivery_attempts, retry_in_ms = delay.as_millis() as u64, error = %e, duration_ms);
                outbound::mark_retry(&self.pool, job.id, &self.claimer, e, delay).await
            }
        }
    }

    async fn send(&self, job: &OutboundJob, key: &str) -> Result<String, SendError> {
        // Uploaded again on every attempt: only the message itself is deduplicated by the platform.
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

    async fn upload(&self, media_id: &str) -> Result<String, SendError> {
        let bytes = self.media.read(media_id).await.map_err(|e| {
            let msg = short(format!("cannot read attachment {media_id}: {e}"));
            if e.kind() == std::io::ErrorKind::NotFound {
                SendError::Permanent(msg)
            } else {
                SendError::Transient(msg)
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

async fn call<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, SendError> {
    let resp = request
        .send()
        .await
        .map_err(|e| SendError::Transient(short(format!("request failed: {e}"))))?;
    let status = resp.status();
    if status.is_success() {
        return resp
            .json()
            .await
            .map_err(|e| SendError::Transient(short(format!("invalid platform answer: {e}"))));
    }
    let text = resp.text().await.unwrap_or_default();
    let msg = short(format!("HTTP {}: {}", status.as_u16(), text.trim()));
    if status.is_server_error() || status.as_u16() == 408 || status.as_u16() == 429 {
        Err(SendError::Transient(msg))
    } else {
        Err(SendError::Permanent(msg))
    }
}

enum SendError {
    /// 408, 429, 5xx, timeout, connection error: retry with backoff.
    Transient(String),
    /// Other 4xx: the platform refused this reply; retrying cannot help.
    Permanent(String),
}

fn backoff(attempts: i32) -> Duration {
    let exp = attempts.clamp(1, 16) as u32 - 1;
    (RETRY_BASE * 2u32.pow(exp)).min(RETRY_MAX)
}

fn short(s: String) -> String {
    if s.chars().count() <= MAX_ERROR_CHARS {
        s
    } else {
        s.chars().take(MAX_ERROR_CHARS).collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_then_caps() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(2), Duration::from_secs(2));
        assert_eq!(backoff(5), Duration::from_secs(16));
        assert_eq!(backoff(6), Duration::from_secs(30));
        assert_eq!(backoff(50), Duration::from_secs(30));
    }
}
