//! Job handler for the `ingest` queue.
//!
//! Contract with apalis: return `Ok` ONLY after the PostgreSQL transaction committed.
//! Returning `Ok` earlier would mark the job Done while the message may not be stored.
//!
//! Mode A (baseline): one message, one transaction (`database::ingest::persist_one`).

use std::{sync::Arc, time::{Duration, Instant}};

use apalis::prelude::*;
use apalis_postgres::PgPool;
use contracts::MessageEnvelope;
use tokio::sync::Notify;

/// Retries for transient DB errors inside one job attempt (ADR-001 rule 4: apalis has no backoff).
const DB_RETRY_DELAYS: [Duration; 3] =
    [Duration::from_millis(100), Duration::from_millis(400), Duration::from_millis(1600)];

/// Dependencies handed to every job through `WorkerBuilder::data`.
#[derive(Clone)]
pub struct IngestDeps {
    pub pool: PgPool,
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
    let message_key = envelope.message_key();

    let mut attempt = 0usize;
    let outcome = loop {
        match database::ingest::persist_one(&deps.pool, &envelope).await {
            Ok(outcome) => break outcome,
            Err(e) if database::errors::is_transient(&e) && attempt < DB_RETRY_DELAYS.len() => {
                let delay = DB_RETRY_DELAYS[attempt];
                attempt += 1;
                tracing::warn!(
                    stage = "db.retry", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %message_key, attempt, delay_ms = delay.as_millis() as u64,
                    sqlstate = ?database::errors::sqlstate(&e), error = %e,
                );
                tokio::time::sleep(delay).await;
            }
            Err(e) => {
                // Job goes back to apalis as failed; it will be retried until max_attempts, then kept as Failed (DLQ).
                tracing::error!(
                    stage = "db.failed", job_id = %task_id, trace_id = %envelope.trace_id,
                    message_key = %message_key, sqlstate = ?database::errors::sqlstate(&e), error = %e,
                );
                return Err(Box::new(e));
            }
        }
    };

    tracing::info!(
        stage = "db.committed",
        job_id = %task_id,
        trace_id = %envelope.trace_id,
        message_key = %message_key,
        message_id = ?outcome.message_id,
        conversation_id = outcome.conversation_id,
        inserted = outcome.inserted,
        duplicate = !outcome.inserted,
        duration_ms = started.elapsed().as_millis() as u64,
    );
    if outcome.inserted {
        deps.outbox_notify.notify_one();
    }

    if let Some(pause) = deps.fault_sleep_after_commit {
        tracing::warn!(stage = "fault.after_commit", job_id = %task_id, pause_ms = pause.as_millis() as u64, "FAULT INJECTION: pausing before job completion");
        tokio::time::sleep(pause).await;
    }
    Ok(())
}
