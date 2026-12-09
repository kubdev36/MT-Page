//! Job handler for the `ingest` queue.
//!
//! Contract with apalis: return `Ok` ONLY after the PostgreSQL transaction committed.
//! Returning `Ok` earlier would mark the job Done while the message may not be stored.
//!
//! - Mode A (baseline): one message, one transaction (`database::ingest::persist_one`).
//! - Mode B (batch): hand the message to the flusher and wait for its batch to commit (`batch.rs`).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use apalis::prelude::*;
use apalis_postgres::PgPool;
use contracts::MessageEnvelope;
use database::ingest::PersistOutcome;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::batch::BatchItem;

/// Retries for transient DB errors inside one job attempt (ADR-001 rule 4: apalis has no backoff).
pub const DB_RETRY_DELAYS: [Duration; 3] =
    [Duration::from_millis(100), Duration::from_millis(400), Duration::from_millis(1600)];

/// How a job persists its message.
#[derive(Clone)]
pub enum Persist {
    /// Mode A.
    OneByOne,
    /// Mode B: sender to the flusher task.
    Batch(mpsc::Sender<BatchItem>),
}

/// Dependencies handed to every job through `WorkerBuilder::data`.
#[derive(Clone)]
pub struct IngestDeps {
    pub pool: PgPool,
    pub persist: Persist,
    /// Wakes the outbox dispatcher right after a commit (lower latency than its poll interval).
    pub outbox_notify: Arc<Notify>,
    /// TEST ONLY (fault injection for T03): sleep after COMMIT, before returning Ok.
    /// Lets a test kill the worker in the window "committed but job not completed".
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

    let (outcome, batch_id, batch_size) = match &deps.persist {
        Persist::OneByOne => (persist_one_with_retry(&deps.pool, &envelope, picked_at, &task_id).await?, None, 1),
        Persist::Batch(tx) => {
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx.send(BatchItem { envelope, picked_at, reply: reply_tx }).await.is_err() {
                tracing::error!(stage = "batch.unavailable", job_id = %task_id, trace_id = %trace_id, message_key = %message_key);
                return Err("batch flusher is not running".into());
            }
            match reply_rx.await {
                Ok(Ok(c)) => (c.outcome, Some(c.batch_id), c.batch_size),
                Ok(Err(e)) => {
                    tracing::error!(stage = "db.failed", job_id = %task_id, trace_id = %trace_id, message_key = %message_key, error = %e);
                    return Err(e.into());
                }
                Err(_) => return Err("batch flusher dropped the reply".into()),
            }
        }
    };

    tracing::info!(
        stage = "db.committed",
        job_id = %task_id,
        trace_id = %trace_id,
        message_key = %message_key,
        message_id = ?outcome.message_id,
        conversation_id = outcome.conversation_id,
        inserted = outcome.inserted,
        duplicate = !outcome.inserted,
        batch_id = batch_id.as_deref().unwrap_or("-"),
        batch_size,
        duration_ms = started.elapsed().as_millis() as u64,
    );
    if outcome.inserted && matches!(deps.persist, Persist::OneByOne) {
        deps.outbox_notify.notify_one(); // mode B: the flusher notifies once per batch
    }

    if let Some(pause) = deps.fault_sleep_after_commit {
        tracing::warn!(stage = "fault.after_commit", job_id = %task_id, pause_ms = pause.as_millis() as u64, "FAULT INJECTION: pausing before job completion");
        tokio::time::sleep(pause).await;
    }
    // Handler is done; apalis acks asynchronously right after (job -> Done in apalis.jobs).
    tracing::info!(stage = "job.done", job_id = %task_id, trace_id = %trace_id, message_key = %message_key);
    Ok(())
}

async fn persist_one_with_retry(
    pool: &PgPool,
    envelope: &MessageEnvelope,
    picked_at: chrono::DateTime<chrono::Utc>,
    task_id: &TaskId,
) -> Result<PersistOutcome, BoxDynError> {
    let mut attempt = 0usize;
    loop {
        match database::ingest::persist_one_at(pool, envelope, Some(picked_at)).await {
            Ok(outcome) => return Ok(outcome),
            Err(e) if database::errors::is_transient(&e) && attempt < DB_RETRY_DELAYS.len() => {
                let delay = DB_RETRY_DELAYS[attempt];
                attempt += 1;
                tracing::warn!(
                    stage = "db.retry", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %envelope.message_key(), attempt, delay_ms = delay.as_millis() as u64,
                    sqlstate = ?database::errors::sqlstate(&e), error = %e,
                );
                tokio::time::sleep(delay).await;
            }
            Err(e) => {
                // Job goes back to apalis as failed; retried until max_attempts, then kept as Failed (DLQ).
                tracing::error!(
                    stage = "db.failed", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %envelope.message_key(), sqlstate = ?database::errors::sqlstate(&e), error = %e,
                );
                return Err(Box::new(e));
            }
        }
    }
}
