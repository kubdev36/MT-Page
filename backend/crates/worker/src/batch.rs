//! Mode B flusher: collects envelopes from job handlers and writes them in micro-batches.
//!
//!   job handler --(bounded mpsc: envelope + oneshot reply)--> flusher
//!   flusher: wait for the 1st item, then collect until BATCH_SIZE items, BATCH_MAX_BYTES,
//!            or FLUSH_INTERVAL after the 1st item -> one transaction -> reply to every handler
//!   job handler returns Ok ONLY after its reply says "committed"  => job Done only after COMMIT
//!
//! The channel is bounded (backpressure): when the flusher is behind, handlers wait on `send`,
//! so apalis stops pulling new jobs instead of piling them up in RAM.
//! Nothing is acknowledged while it only lives in this channel: a crash loses the channel, the jobs
//! are not Done, apalis re-runs them (orphan recovery), and the batch insert is idempotent.

use std::time::{Duration, Instant};

use apalis_postgres::PgPool;
use common::AppConfig;
use contracts::MessageEnvelope;
use database::ingest::PersistOutcome;
use std::sync::Arc;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::ingest::DB_RETRY_DELAYS;

pub type Reply = Result<Committed, String>;

/// What a handler learns about its message once the batch is done.
#[derive(Debug, Clone)]
pub struct Committed {
    pub outcome: PersistOutcome,
    pub batch_id: String,
    pub batch_size: usize,
}

pub struct BatchItem {
    pub envelope: MessageEnvelope,
    pub reply: oneshot::Sender<Reply>,
}

#[derive(Clone, Copy)]
pub struct BatchLimits {
    pub size: usize,
    pub interval: Duration,
    pub max_bytes: usize,
}

impl BatchLimits {
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self { size: cfg.batch_size, interval: cfg.flush_interval, max_bytes: cfg.batch_max_bytes }
    }
}

/// Start the flusher; returns the sender handlers use. Lives for the whole process.
pub fn spawn(pool: PgPool, limits: BatchLimits, outbox_notify: Arc<Notify>) -> mpsc::Sender<BatchItem> {
    // Room for a few batches; beyond that handlers wait (backpressure).
    let (tx, rx) = mpsc::channel(limits.size * 4);
    tokio::spawn(run(rx, pool, limits, outbox_notify));
    tx
}

async fn run(mut rx: mpsc::Receiver<BatchItem>, pool: PgPool, limits: BatchLimits, outbox_notify: Arc<Notify>) {
    tracing::info!(
        stage = "batch.start",
        batch_size = limits.size,
        flush_interval_ms = limits.interval.as_millis() as u64,
        batch_max_bytes = limits.max_bytes,
    );
    loop {
        // Block until there is something to do; None = every sender dropped (shutdown).
        let Some(first) = rx.recv().await else {
            tracing::info!(stage = "batch.stop");
            return;
        };
        let opened = Instant::now();
        let deadline = tokio::time::Instant::from_std(opened + limits.interval);
        let mut bytes = approx_size(&first.envelope);
        let mut items = vec![first];
        let mut reason = "interval";
        while items.len() < limits.size {
            if bytes >= limits.max_bytes {
                reason = "bytes";
                break;
            }
            tokio::select! {
                next = rx.recv() => match next {
                    Some(item) => {
                        bytes += approx_size(&item.envelope);
                        items.push(item);
                    }
                    None => { reason = "shutdown"; break; }
                },
                _ = tokio::time::sleep_until(deadline) => break,
            }
        }
        if items.len() >= limits.size {
            reason = "size";
        }
        flush(&pool, items, opened.elapsed(), reason, bytes).await;
        outbox_notify.notify_one();
    }
}

async fn flush(pool: &PgPool, items: Vec<BatchItem>, wait: Duration, reason: &str, bytes: usize) {
    let batch_id = ulid::Ulid::generate().to_string();
    let size = items.len();
    let started = Instant::now();
    let (envelopes, replies): (Vec<MessageEnvelope>, Vec<oneshot::Sender<Reply>>) =
        items.into_iter().map(|i| (i.envelope, i.reply)).unzip();

    let mut attempt = 0usize;
    let result = loop {
        match database::ingest_batch::persist_batch(pool, &envelopes).await {
            Ok(r) => break Ok(r),
            Err(e) if database::errors::is_transient(&e) && attempt < DB_RETRY_DELAYS.len() => {
                let delay = DB_RETRY_DELAYS[attempt];
                attempt += 1;
                tracing::warn!(
                    stage = "batch.retry", batch_id = %batch_id, batch_size = size, attempt,
                    delay_ms = delay.as_millis() as u64, sqlstate = ?database::errors::sqlstate(&e), error = %e,
                );
                tokio::time::sleep(delay).await;
            }
            Err(e) => break Err(e),
        }
    };

    match result {
        Ok(r) => {
            tracing::info!(
                stage = "batch.committed", batch_id = %batch_id, batch_size = size, inserted = r.inserted,
                duplicates = size - r.inserted, flush_reason = reason, bytes,
                wait_ms = wait.as_millis() as u64, duration_ms = started.elapsed().as_millis() as u64,
            );
            for (reply, outcome) in replies.into_iter().zip(r.outcomes) {
                // Err = the handler is gone (worker instance died): its job will be re-run, harmless.
                let _ = reply.send(Ok(Committed { outcome, batch_id: batch_id.clone(), batch_size: size }));
            }
        }
        Err(e) if database::errors::is_transient(&e) => {
            // DB unavailable: fail every job; apalis retries them later.
            tracing::error!(
                stage = "batch.failed", batch_id = %batch_id, batch_size = size,
                sqlstate = ?database::errors::sqlstate(&e), error = %e,
            );
            for reply in replies {
                let _ = reply.send(Err(format!("batch {batch_id} failed: {e}")));
            }
        }
        Err(e) => {
            // Non-transient (e.g. one bad row): isolate it. Write one by one so only the bad
            // message fails its job and the rest of the batch still commits.
            tracing::warn!(
                stage = "batch.split", batch_id = %batch_id, batch_size = size,
                sqlstate = ?database::errors::sqlstate(&e), error = %e, "batch failed, retrying messages one by one",
            );
            for (env, reply) in envelopes.iter().zip(replies) {
                let answer = match database::ingest::persist_one(pool, env).await {
                    Ok(outcome) => Ok(Committed { outcome, batch_id: batch_id.clone(), batch_size: 1 }),
                    Err(e) => Err(format!("message failed after batch split: {e}")),
                };
                let _ = reply.send(answer);
            }
        }
    }
}

/// Rough payload size used for the byte limit (content + raw JSON).
fn approx_size(e: &MessageEnvelope) -> usize {
    e.content.len() + e.raw_payload.to_string().len() + 256
}
