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
/// While it waits, it looks again after half the time waited so far, within these bounds. It does not hold a worker
/// slot meanwhile (`queue::wait_again`).
const ECHO_POLL_MIN: Duration = Duration::from_millis(500);
const ECHO_POLL_MAX: Duration = Duration::from_secs(4);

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
        // The wait is the job's `run_at`, not a sleep holding a worker slot: after a PostgreSQL blip, the failed
        // jobs must not keep the next customers' messages waiting.
        let moved = queue::retry_after(&deps.pool, &task_id.to_string(), wait).await;
        tracing::warn!(stage = "job.backoff", job_id = %task_id, attempt = attempt.current(), wait_ms = wait.as_millis() as u64,
            in_slot = !matches!(moved, Ok(true)));
        if !matches!(moved, Ok(true)) {
            // PostgreSQL still unreachable: nothing can be stored anyway, so waiting here costs nothing.
            tokio::time::sleep(wait).await;
        }
    }
    result
}

/// Half the time waited so far, within the bounds.
fn echo_poll(waited: Duration) -> Duration {
    (waited / 2).clamp(ECHO_POLL_MIN, ECHO_POLL_MAX)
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

/// A message the page sent (ADR-030): stored on its own, not in a batch. They are few, and one may have to wait: the
/// job is then put back to look again later ([`queue::wait_again`]), up to `ECHO_WAIT` from its first wait.
async fn shop_message(pool: &PgPool, envelope: MessageEnvelope, task_id: &TaskId) -> Result<(), BoxDynError> {
    let key = envelope.message_key();
    let job_id = task_id.to_string();
    let db_failed = |e: sqlx::Error| -> BoxDynError {
        tracing::error!(stage = "db.failed", job_id = %task_id, trace_id = %envelope.trace_id,
            message_key = %key, error = %e);
        e.into()
    };
    let outcome = persist_shop_message(pool, &envelope).await.map_err(db_failed)?;
    if outcome != ShopMessage::Wait {
        tracing::info!(stage = "shop_message.done", job_id = %task_id, trace_id = %envelope.trace_id,
            message_key = %key, ?outcome);
        return Ok(());
    }
    let since = queue::waiting_since(pool, &job_id).await.map_err(db_failed)?;
    let waited = since.map_or(Duration::ZERO, |s| {
        (chrono::Utc::now() - s).to_std().unwrap_or_default()
    });
    if waited >= ECHO_WAIT {
        database::shop_review::defer(pool, &envelope, "reply_still_in_flight", None).await?;
        tracing::warn!(stage = "shop_message.deferred", job_id = %task_id, trace_id = %envelope.trace_id,
            message_key = %key, "event saved for reconciliation while a reply is still in flight");
        return Ok(());
    }
    let poll = echo_poll(waited);
    if !queue::wait_again(pool, &job_id, poll).await.map_err(db_failed)? {
        return Err(format!("job {job_id} not found running, cannot put it back to wait").into());
    }
    tracing::info!(stage = "shop_message.wait", job_id = %task_id, trace_id = %envelope.trace_id,
        message_key = %key, waited_ms = waited.as_millis() as u64, again_in_ms = poll.as_millis() as u64);
    Ok(())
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

    #[test]
    fn an_echo_looks_again_often_at_first_then_less() {
        let ms = |s: f64| echo_poll(Duration::from_secs_f64(s)).as_millis() as u64;
        assert_eq!(
            [ms(0.0), ms(0.6), ms(2.0), ms(5.0), ms(19.0)],
            [500, 500, 1000, 2500, 4000]
        );
        // About 10 looks over ECHO_WAIT, none holding a slot.
        let (mut waited, mut looks) = (Duration::ZERO, 0);
        while waited < ECHO_WAIT {
            waited += echo_poll(waited);
            looks += 1;
        }
        assert!((8..=14).contains(&looks), "{looks}");
    }
}
