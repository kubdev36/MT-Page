//! Outbound sender (ADR-009): delivers agent replies to the platform.
//!
//! Loop: wait (Redis hint from the API | every `OUTBOUND_POLL_MS` | shutdown) -> claim the due replies
//! (oldest still-sending reply of each conversation, `database::outbound::claim_due`) -> send them
//! concurrently -> record each result with its realtime event -> claim again until nothing is due.
//!
//! Result handling:
//! - 2xx              -> sent (provider message id stored)
//! - 408, 429, 5xx, timeout, connection error -> retry after 1, 2, 4 ... 30 s, up to OUTBOUND_MAX_ATTEMPTS
//! - other 4xx        -> failed at once (the platform refused this reply; retrying cannot help)
//!
//! A crash at any point loses nothing: the claim expires and another sender resends with the same
//! `Idempotency-Key`, so the platform keeps one copy.

use std::{sync::Arc, time::Duration};

use common::AppConfig;
use contracts::{PlatformSendRequest, PlatformSendResponse};
use database::outbound::{self, OutboundJob};
use sqlx::PgPool;
use tokio::sync::{Notify, watch};

const ERROR_BACKOFF: Duration = Duration::from_secs(1);
const RETRY_BASE: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// Longest error text kept in `delivery_error` (shown to the agent).
const MAX_ERROR_CHARS: usize = 300;

pub struct Sender {
    pool: PgPool,
    http: reqwest::Client,
    send_url: String,
    claimer: String,
    max_attempts: i32,
    batch: i64,
    /// TEST ONLY (T19): sleep after the platform accepted, before recording it, so a test can kill
    /// the worker in the window "delivered but not recorded".
    fault_sleep_after_send: Option<Duration>,
    /// Wakes the outbox dispatcher after each round, so status changes reach the UI at once.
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
            // Drain: after a reply is sent, the next one of the same conversation becomes due.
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

    /// Claim and send one round. Returns how many replies were claimed.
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
        let started = std::time::Instant::now();
        let key = job.message_key();
        let result = self.send(&job, &key).await;
        let duration_ms = started.elapsed().as_millis() as u64;
        let recorded = match &result {
            Ok(provider_id) => {
                if let Some(pause) = self.fault_sleep_after_send {
                    tracing::warn!(stage = "fault.after_send", message_key = %key, pause_ms = pause.as_millis() as u64,
                        "FAULT INJECTION: pausing before recording the delivery");
                    tokio::time::sleep(pause).await;
                }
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
        };
        match recorded {
            Ok(true) => {}
            // Our claim expired and another sender took the reply: it resends with the same key.
            Ok(false) => tracing::warn!(stage = "outbound.claim_lost", message_key = %key, "claim lost, another sender owns the reply"),
            // The claim expires after 30 s and the reply is sent again (same key: the platform keeps one copy).
            Err(e) => tracing::error!(stage = "outbound.record_failed", message_key = %key, error = %e,
                "could not record the result, the reply will be retried after the claim timeout"),
        }
    }

    async fn send(&self, job: &OutboundJob, key: &str) -> Result<String, SendError> {
        let body = PlatformSendRequest {
            channel_id: job.channel_id.clone(),
            conversation_id: job.external_conversation_id.clone(),
            recipient_id: job.recipient_id.clone(),
            content: job.content.clone(),
        };
        let resp = self
            .http
            .post(&self.send_url)
            .header("Idempotency-Key", key)
            .header("X-Trace-Id", &job.trace_id)
            .json(&body)
            .send()
            .await
            .map_err(|e| SendError::Transient(short(format!("request failed: {e}"))))?;
        let status = resp.status();
        if status.is_success() {
            let ok: PlatformSendResponse = resp
                .json()
                .await
                .map_err(|e| SendError::Transient(short(format!("invalid platform answer: {e}"))))?;
            return Ok(ok.provider_message_id);
        }
        let text = resp.text().await.unwrap_or_default();
        let msg = short(format!("HTTP {}: {}", status.as_u16(), text.trim()));
        if status.is_server_error() || status.as_u16() == 408 || status.as_u16() == 429 {
            Err(SendError::Transient(msg))
        } else {
            Err(SendError::Permanent(msg))
        }
    }
}

enum SendError {
    /// Retrying may succeed (platform down, overloaded, timeout).
    Transient(String),
    /// The platform refused this reply; retrying cannot help.
    Permanent(String),
}

/// Delay before attempt `attempts + 1`: 1, 2, 4, 8, 16, 30, 30 ... s.
fn backoff(attempts: i32) -> Duration {
    let exp = attempts.clamp(1, 16) as u32 - 1;
    (RETRY_BASE * 2u32.pow(exp)).min(RETRY_MAX)
}

fn short(s: String) -> String {
    if s.chars().count() <= MAX_ERROR_CHARS { s } else { s.chars().take(MAX_ERROR_CHARS).collect::<String>() + "…" }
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
