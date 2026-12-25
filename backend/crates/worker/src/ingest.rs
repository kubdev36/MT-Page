//! Job handler for the `ingest` queue. Returns `Ok` ONLY after the batch holding the message
//! committed; returning earlier would mark the job Done while the message may not be stored (ADR-007).

use std::time::{Duration, Instant};

use apalis::prelude::*;
use contracts::{Direction, MessageEnvelope};
use database::outbound::{ShopMessage, persist_shop_message};
use sqlx::PgPool;
use tokio::sync::{mpsc, oneshot};

use crate::batch::BatchItem;

/// Retries for transient DB errors inside one job attempt (ADR-001 rule 4: apalis has no backoff).
pub const DB_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(400),
    Duration::from_millis(1600),
];

/// How long a message of the page waits for a reply of its conversation that is on its way: the platform's echo of
/// our reply may come before the sender recorded the reply's id. Above the sender's lookups (about 14 s).
const ECHO_WAIT: Duration = Duration::from_secs(20);
const ECHO_POLL: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub struct IngestDeps {
    pub pool: PgPool,
    pub batch: mpsc::Sender<BatchItem>,
    /// TEST ONLY (T03): sleep after COMMIT, before returning Ok, so a test can kill the worker there.
    pub fault_sleep_after_commit: Option<Duration>,
}

/// Wait after a failed attempt before the job is tried again: 0.5 s, 1 s, 2 s ... at most 20 s. apalis takes a
/// failed job again at once, so without this 10 attempts last about 25 s (DB_RETRY_DELAYS each), and an outage
/// longer than that would leave the message in the DLQ, where the platform's retries are only duplicates.
fn backoff(attempt: usize) -> Duration {
    Duration::from_millis(500u64.saturating_mul(1 << attempt.min(6))).min(Duration::from_secs(20))
}

pub async fn handle_ingest(
    envelope: MessageEnvelope,
    task_id: TaskId,
    attempt: Attempt,
    deps: Data<IngestDeps>,
) -> Result<(), BoxDynError> {
    let result = ingest_once(envelope, &task_id, &deps).await;
    if result.is_err() {
        let wait = backoff(attempt.current());
        tracing::warn!(stage = "job.backoff", job_id = %task_id, attempt = attempt.current(), wait_ms = wait.as_millis() as u64);
        tokio::time::sleep(wait).await;
    }
    result
}

async fn ingest_once(envelope: MessageEnvelope, task_id: &TaskId, deps: &IngestDeps) -> Result<(), BoxDynError> {
    if envelope.direction == Direction::Outbound {
        return shop_message(&deps.pool, envelope, task_id).await;
    }
    let started = Instant::now();
    let picked_at = chrono::Utc::now();
    let message_key = envelope.message_key();
    let trace_id = envelope.trace_id.clone();

    let (reply_tx, reply_rx) = oneshot::channel();
    if deps
        .batch
        .send(BatchItem {
            envelope,
            picked_at,
            reply: reply_tx,
        })
        .await
        .is_err()
    {
        tracing::error!(stage = "batch.unavailable", job_id = %task_id, trace_id = %trace_id, message_key = %message_key);
        return Err("batch flusher is not running".into());
    }
    let committed = match reply_rx.await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            tracing::error!(stage = "db.failed", job_id = %task_id, trace_id = %trace_id, message_key = %message_key, error = %e);
            return Err(e.into());
        }
        Err(_) => return Err("batch flusher dropped the reply".into()),
    };
    let outcome = committed.outcome;

    tracing::info!(
        stage = "db.committed",
        job_id = %task_id,
        trace_id = %trace_id,
        message_key = %message_key,
        message_id = ?outcome.message_id,
        conversation_id = outcome.conversation_id,
        inserted = outcome.inserted,
        duplicate = !outcome.inserted,
        batch_id = %committed.batch_id,
        batch_size = committed.batch_size,
        duration_ms = started.elapsed().as_millis() as u64,
    );

    if let Some(pause) = deps.fault_sleep_after_commit {
        tracing::warn!(stage = "fault.after_commit", job_id = %task_id, pause_ms = pause.as_millis() as u64, "FAULT INJECTION: pausing before job completion");
        tokio::time::sleep(pause).await;
    }
    tracing::info!(stage = "job.done", job_id = %task_id, trace_id = %trace_id, message_key = %message_key);
    Ok(())
}

/// A message the page sent (ADR-030): stored on its own, not in a batch. They are few, and one may have to wait.
async fn shop_message(pool: &PgPool, envelope: MessageEnvelope, task_id: &TaskId) -> Result<(), BoxDynError> {
    let deadline = Instant::now() + ECHO_WAIT;
    let key = envelope.message_key();
    loop {
        match persist_shop_message(pool, &envelope).await {
            Ok(ShopMessage::Wait) if Instant::now() < deadline => tokio::time::sleep(ECHO_POLL).await,
            Ok(ShopMessage::Wait) => {
                database::shop_review::defer(pool, &envelope, "reply_still_in_flight", None).await?;
                tracing::warn!(stage = "shop_message.deferred", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %key, "event saved for reconciliation while a reply is still in flight");
                return Ok(());
            }
            Ok(outcome) => {
                tracing::info!(stage = "shop_message.done", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %key, ?outcome);
                return Ok(());
            }
            Err(e) => {
                tracing::error!(stage = "db.failed", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %key, error = %e);
                return Err(e.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_job_waits_longer_each_time_up_to_20_s() {
        let waits: Vec<u64> = (0..10).map(|a| backoff(a).as_millis() as u64).collect();
        assert_eq!(waits, [500, 1000, 2000, 4000, 8000, 16000, 20000, 20000, 20000, 20000]);
        assert_eq!(backoff(usize::MAX), Duration::from_secs(20));
        // With DB_RETRY_DELAYS in each attempt, 10 attempts cover an outage of more than two minutes.
        let covered: Duration = waits.iter().map(|&w| Duration::from_millis(w)).sum::<Duration>()
            + DB_RETRY_DELAYS.iter().sum::<Duration>() * 10;
        assert!(covered > Duration::from_secs(120), "{covered:?}");
    }
}
