//! Job handler for the `ingest` queue. Returns `Ok` ONLY after the batch holding the message
//! committed; returning earlier would mark the job Done while the message may not be stored (ADR-007).

use std::time::{Duration, Instant};

use apalis::prelude::*;
use contracts::MessageEnvelope;
use tokio::sync::{mpsc, oneshot};

use crate::batch::BatchItem;

/// Retries for transient DB errors inside one job attempt (ADR-001 rule 4: apalis has no backoff).
pub const DB_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(400),
    Duration::from_millis(1600),
];

#[derive(Clone)]
pub struct IngestDeps {
    pub batch: mpsc::Sender<BatchItem>,
    /// TEST ONLY (T03): sleep after COMMIT, before returning Ok, so a test can kill the worker there.
    pub fault_sleep_after_commit: Option<Duration>,
}

pub async fn handle_ingest(
    envelope: MessageEnvelope,
    task_id: TaskId,
    deps: Data<IngestDeps>,
) -> Result<(), BoxDynError> {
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
