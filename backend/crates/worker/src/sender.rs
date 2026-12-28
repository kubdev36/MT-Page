//! Outbound sender (ADR-009, ADR-030). Only the oldest unsent reply of each conversation is claimed (order). The
//! page's adapter (`channels`) splits the reply into platform messages and sends them; this file does the rest the
//! same way for every platform:
//! - [`Delivery::Keyed`]: a crash or a lost answer loses nothing, the claim expires and the part is sent again with
//!   the same idempotency key, so the platform keeps one copy;
//! - [`Delivery::LookedUp`] (no such key, ADR-012): `send_started_at` is committed before each part; a part whose
//!   answer was lost is looked up on the platform, never sent blindly again, and left to the agent when not found.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use common::AppConfig;
use database::outbound::{self, OutboundJob};
use sqlx::PgPool;
use tokio::sync::{Notify, watch};

use crate::channels::{Adapter, Channel, Delivery, Found, Registry, SendError};

const ERROR_BACKOFF: Duration = Duration::from_secs(1);
const RETRY_BASE: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
const MAX_ERROR_CHARS: usize = 300;
/// When to look: after the answer was lost, then after each lookup that did not find it. About 14 s in all.
const CHECK_DELAYS: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(4),
    Duration::from_secs(5),
];
/// The platform cannot be asked: try again after this, but do not hold the conversation back forever.
const CHECK_RETRY: Duration = Duration::from_secs(5);
const CHECK_GIVE_UP: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
/// Our clock may be ahead of the platform's.
const CLOCK_SKEW: chrono::TimeDelta = chrono::TimeDelta::seconds(5);

type Recorded = Result<bool, sqlx::Error>;

pub struct Sender {
    pool: PgPool,
    registry: Arc<Registry>,
    /// A keyed part: uploads plus send. Keeps the whole attempt below the claim timeout.
    timeout: Duration,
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
        registry: Arc<Registry>,
        outbox_notify: Arc<Notify>,
        fault_sleep_after_send: Option<Duration>,
    ) -> Self {
        Self {
            pool,
            registry,
            timeout: cfg.platform_timeout,
            claimer: queue::unique_worker_name("sender"),
            max_attempts: cfg.outbound_max_attempts,
            batch: cfg.outbound_batch,
            fault_sleep_after_send,
            outbox_notify,
        }
    }

    pub async fn run(self, wake: Arc<Notify>, poll: Duration, mut shutdown: watch::Receiver<bool>) {
        if !self.registry.load(&mut shutdown).await {
            return;
        }
        tracing::info!(
            stage = "outbound.start",
            claimer = %self.claimer,
            url = %self.registry.mock_url(),
            pages = ?self.registry.describe(),
            max_attempts = self.max_attempts,
            batch = self.batch,
            "sender started"
        );
        tokio::spawn(self.registry.clone().keep_fresh(shutdown.clone()));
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
        let mut adapter = self.registry.adapter(&job.channel_id);
        if adapter.is_err() && self.registry.unknown(&job.channel_id) {
            // Maybe connected after the last read: read the pages now rather than wait for the next round.
            if let Err(e) = self.registry.refresh().await {
                tracing::warn!(stage = "pages.unreadable", error = %e, "pages not read again");
            }
            adapter = self.registry.adapter(&job.channel_id);
        }
        let recorded = match adapter {
            Ok(Adapter::Mock(channel)) => self.deliver_with(&*channel, &job).await,
            Ok(Adapter::ZaloOa(channel)) => self.deliver_with(&channel, &job).await,
            Ok(Adapter::Facebook(channel)) => self.deliver_with(&channel, &job).await,
            Err(reason) if self.registry.unknown(&job.channel_id) && job.delivery_attempts < self.max_attempts => {
                let delay = backoff(job.delivery_attempts);
                tracing::warn!(stage = "outbound.page_unknown", message_key = %key, trace_id = %job.trace_id,
                    channel_id = %job.channel_id, attempt = job.delivery_attempts,
                    retry_in_ms = delay.as_millis() as u64, "page not in the list, retried later");
                outbound::mark_retry(&self.pool, job.id, &self.claimer, &reason, delay).await
            }
            Err(reason) => {
                tracing::warn!(stage = "outbound.failed", message_key = %key, trace_id = %job.trace_id,
                    channel_id = %job.channel_id, error = %reason, "the page cannot send");
                outbound::mark_failed(&self.pool, job.id, &self.claimer, &reason).await
            }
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

    /// One claim does one step: send the next part, or, when its answer was lost, look it up.
    async fn deliver_with<C: Channel>(&self, channel: &C, job: &OutboundJob) -> Recorded {
        // Kept from the first part on, so a reply is not split again another way halfway.
        let parts = match job.delivery_parts {
            Some(n) => n.max(1) as usize,
            None => channel.parts(&job.content, &job.attachments),
        };
        let part = job.provider_part_ids.len();
        match (channel.delivery(), job.send_started_at) {
            (Delivery::Keyed, _) => self.send_keyed(channel, job, part, parts).await,
            (Delivery::LookedUp, None) => self.send_part(channel, job, part, parts).await,
            (Delivery::LookedUp, Some(started)) => self.check_part(channel, job, part, parts, started).await,
        }
    }

    async fn send_keyed<C: Channel>(&self, channel: &C, job: &OutboundJob, part: usize, parts: usize) -> Recorded {
        let key = match parts {
            1 => job.message_key(),
            _ => format!("{}:{part}", job.message_key()),
        };
        let started = Instant::now();
        let attempt = async {
            let ready = channel.prepare(job, part).await?;
            channel.send(job, part, ready, &key).await
        };
        let result = tokio::time::timeout(self.timeout, attempt)
            .await
            .unwrap_or_else(|_| Err(SendError::NotSent("timed out".to_string())));
        let duration_ms = started.elapsed().as_millis() as u64;
        match result {
            Ok(id) if parts == 1 => {
                self.sent(job, part, &id, duration_ms).await;
                outbound::mark_sent(&self.pool, job.id, &self.claimer, &id).await
            }
            Ok(id) => {
                self.sent(job, part, &id, duration_ms).await;
                outbound::mark_part_sent(&self.pool, job.id, &self.claimer, &id, parts as i32).await
            }
            // The same key again cannot make a second copy.
            Err(SendError::Unknown(e)) => self.not_sent(channel, job, SendError::NotSent(e)).await,
            Err(e) => self.not_sent(channel, job, e).await,
        }
    }

    async fn send_part<C: Channel>(&self, channel: &C, job: &OutboundJob, part: usize, parts: usize) -> Recorded {
        let ready = match channel.prepare(job, part).await {
            Ok(ready) => ready,
            Err(e) => return self.not_sent(channel, job, e).await,
        };
        if !outbound::begin_send(&self.pool, job.id, &self.claimer, parts as i32).await? {
            return Ok(false);
        }
        let started = Instant::now();
        let result = channel.send(job, part, ready, &job.message_key()).await;
        let duration_ms = started.elapsed().as_millis() as u64;
        match result {
            Ok(id) => {
                self.sent(job, part, &id, duration_ms).await;
                outbound::mark_part_sent(&self.pool, job.id, &self.claimer, &id, parts as i32).await
            }
            Err(SendError::Unknown(e)) => {
                tracing::warn!(stage = "outbound.unknown", message_key = %job.message_key(), trace_id = %job.trace_id,
                    error = %e, "outcome unknown, looking for it on the platform before anything else");
                let error = format!("{e}; đang kiểm tra trong lịch sử {}", channel.name());
                outbound::schedule_check(&self.pool, job.id, &self.claimer, 0, &error, CHECK_DELAYS[0]).await
            }
            Err(e) => self.not_sent(channel, job, e).await,
        }
    }

    /// The platform accepted the part.
    async fn sent(&self, job: &OutboundJob, part: usize, provider_id: &str, duration_ms: u64) {
        self.fault_after_send(&job.message_key()).await;
        tracing::info!(stage = "outbound.sent", message_key = %job.message_key(), trace_id = %job.trace_id,
            attempt = job.delivery_attempts, part = part + 1, provider_message_id = %provider_id, duration_ms);
        self.registry.working(&job.channel_id).await;
    }

    async fn fault_after_send(&self, key: &str) {
        if let Some(pause) = self.fault_sleep_after_send {
            tracing::warn!(stage = "fault.after_send", message_key = %key, pause_ms = pause.as_millis() as u64,
                "FAULT INJECTION: pausing before recording the delivery");
            tokio::time::sleep(pause).await;
        }
    }

    /// The customer surely did not get the part.
    async fn not_sent<C: Channel>(&self, channel: &C, job: &OutboundJob, error: SendError) -> Recorded {
        let key = job.message_key();
        let (retry, reason) = match error {
            SendError::Limited(wait) => {
                tracing::info!(stage = "outbound.rate_limited", message_key = %key, channel_id = %job.channel_id,
                    wait_ms = wait.as_millis() as u64);
                return outbound::postpone(&self.pool, job.id, &self.claimer, false, wait).await;
            }
            SendError::TokenInvalid(reason) => {
                // Choice (a) of ADR-030: the agent sees it at once and retries once the page is connected again.
                self.registry.token_invalid(&job.channel_id, &reason).await;
                (false, format!("page mất kết nối: {reason}"))
            }
            SendError::NotSent(e) | SendError::Unknown(e) => (true, e),
            SendError::Refused(e) => (false, e),
        };
        if retry && job.delivery_attempts < self.max_attempts {
            let delay = backoff(job.delivery_attempts);
            tracing::info!(stage = "outbound.retry", message_key = %key, trace_id = %job.trace_id,
                attempt = job.delivery_attempts, retry_in_ms = delay.as_millis() as u64, error = %reason);
            return outbound::mark_retry(&self.pool, job.id, &self.claimer, &reason, delay).await;
        }
        tracing::warn!(stage = "outbound.failed", message_key = %key, trace_id = %job.trace_id,
            attempt = job.delivery_attempts, error = %reason);
        let reason = if retry {
            channel.gave_up(job.delivery_attempts, &reason)
        } else {
            reason
        };
        outbound::mark_failed(&self.pool, job.id, &self.claimer, &reason).await
    }

    async fn check_part<C: Channel>(
        &self,
        channel: &C,
        job: &OutboundJob,
        part: usize,
        parts: usize,
        started: DateTime<Utc>,
    ) -> Recorded {
        let name = channel.name();
        // The whole lookup stays below the claim timeout.
        let found = tokio::time::timeout(self.timeout, channel.find_sent(job, part, started - CLOCK_SKEW)).await;
        let found = match found {
            Ok(Ok(found)) => found,
            failed => {
                if Utc::now() - started > CHECK_GIVE_UP {
                    return self
                        .unknown(job, &format!("không xem được lịch sử {name} để kiểm tra"))
                        .await;
                }
                let wait = match failed {
                    Ok(Err(SendError::Limited(wait))) => wait,
                    _ => CHECK_RETRY,
                };
                tracing::info!(stage = "outbound.check_retry", message_key = %job.message_key(), "history not available");
                return outbound::postpone(&self.pool, job.id, &self.claimer, true, wait).await;
            }
        };
        match found {
            Found::Yes(id) => {
                tracing::info!(stage = "outbound.found", message_key = %job.message_key(), trace_id = %job.trace_id,
                    provider_message_id = %id, "found on the platform, not sent again");
                self.registry.working(&job.channel_id).await;
                outbound::mark_part_sent(&self.pool, job.id, &self.claimer, &id, parts as i32).await
            }
            Found::Ambiguous => {
                self.unknown(job, &format!("có nhiều tin giống nhau trong lịch sử {name}"))
                    .await
            }
            Found::Unsure => {
                let reason = format!(
                    "lịch sử {name} có ảnh, file hoặc sticker mới của page, nhưng không biết là tin này hay tin gửi từ app {name}"
                );
                self.unknown(job, &reason).await
            }
            Found::No => {
                let checks = job.delivery_checks + 1;
                match CHECK_DELAYS.get(checks as usize) {
                    Some(delay) => {
                        let error = format!("chưa rõ kết quả gửi; đang kiểm tra trong lịch sử {name}");
                        outbound::schedule_check(&self.pool, job.id, &self.claimer, checks, &error, *delay).await
                    }
                    None => {
                        let reason = format!("chưa rõ kết quả gửi và chưa thấy tin trong lịch sử {name}");
                        self.unknown(job, &reason).await
                    }
                }
            }
        }
    }

    async fn unknown(&self, job: &OutboundJob, reason: &str) -> Recorded {
        tracing::warn!(stage = "outbound.undecided", message_key = %job.message_key(), trace_id = %job.trace_id,
            reason, "left to the agent");
        outbound::mark_unknown(&self.pool, job.id, &self.claimer, reason).await
    }
}

fn backoff(attempts: i32) -> Duration {
    let exp = attempts.clamp(1, 16) as u32 - 1;
    (RETRY_BASE * 2u32.pow(exp)).min(RETRY_MAX)
}

pub(crate) fn short(s: String) -> String {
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
