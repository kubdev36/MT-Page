//! Micro-batch flusher. A handler returns Ok only after its batch COMMITs => job Done only after COMMIT.
//! Nothing is acknowledged while only in this channel: a crash loses it, the jobs are re-run
//! (orphan recovery), and the batch insert is idempotent.

use std::time::{Duration, Instant};

use apalis_postgres::PgPool;
use chrono::{DateTime, Utc};
use common::AppConfig;
use contracts::MessageEnvelope;
use database::ingest::PersistOutcome;
use std::sync::Arc;
use tokio::sync::{Notify, mpsc, oneshot};

use realtime::PendingStore;

use crate::ingest::DB_RETRY_DELAYS;

pub type Reply = Result<Committed, String>;

#[derive(Debug, Clone)]
pub struct Committed {
    pub outcome: PersistOutcome,
    pub batch_id: String,
    pub batch_size: usize,
}

pub struct BatchItem {
    pub envelope: MessageEnvelope,
    pub picked_at: DateTime<Utc>,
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
        Self {
            size: cfg.batch_size,
            interval: cfg.flush_interval,
            max_bytes: cfg.batch_max_bytes,
        }
    }
}

pub fn spawn(
    pool: PgPool,
    limits: BatchLimits,
    outbox_notify: Arc<Notify>,
    pending: Arc<PendingStore>,
) -> mpsc::Sender<BatchItem> {
    // Bounded = backpressure: when full, handlers wait and apalis stops pulling jobs into RAM.
    let (tx, rx) = mpsc::channel(limits.size * 4);
    tokio::spawn(run(rx, pool, limits, outbox_notify, pending));
    tx
}

async fn run(
    mut rx: mpsc::Receiver<BatchItem>,
    pool: PgPool,
    limits: BatchLimits,
    outbox_notify: Arc<Notify>,
    pending: Arc<PendingStore>,
) {
    tracing::info!(
        stage = "batch.start",
        batch_size = limits.size,
        flush_interval_ms = limits.interval.as_millis() as u64,
        batch_max_bytes = limits.max_bytes,
    );
    loop {
        let Some(first) = rx.recv().await else {
            tracing::info!(stage = "batch.stop");
            return;
        };
        let opened = Instant::now();
        let deadline = tokio::time::Instant::from_std(opened + limits.interval);
        let mut bytes = approx_size(&first.envelope);
        let mut items = vec![first];
        let mut reason = "interval";
        // FLUSH_INTERVAL_MS=0: never wait, take what is queued; batches still grow under load.
        let adaptive = limits.interval.is_zero();
        if adaptive {
            reason = "drained";
            while items.len() < limits.size && bytes < limits.max_bytes {
                match rx.try_recv() {
                    Ok(item) => {
                        bytes += approx_size(&item.envelope);
                        items.push(item);
                    }
                    Err(_) => break,
                }
            }
        }
        while !adaptive && items.len() < limits.size {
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
        // A panic in one flush must not end this task: every later job would fail at once ("batch flusher is not
        // running") and use up its attempts in milliseconds. The jobs of that batch lose their answer and are
        // tried again.
        let flushed = std::panic::AssertUnwindSafe(flush(&pool, items, opened.elapsed(), reason, bytes, &pending));
        if futures::FutureExt::catch_unwind(flushed).await.is_err() {
            tracing::error!(
                stage = "batch.panicked",
                "a batch panicked; its jobs are retried, the flusher goes on"
            );
        }
        outbox_notify.notify_one();
    }
}

async fn flush(
    pool: &PgPool,
    items: Vec<BatchItem>,
    wait: Duration,
    reason: &str,
    bytes: usize,
    pending: &PendingStore,
) {
    let batch_id = ulid::Ulid::generate().to_string();
    let size = items.len();
    let started = Instant::now();
    let mut envelopes = Vec::with_capacity(size);
    let mut picked = Vec::with_capacity(size);
    let mut replies = Vec::with_capacity(size);
    for i in items {
        envelopes.push(i.envelope);
        picked.push(i.picked_at);
        replies.push(i.reply);
    }

    let mut attempt = 0usize;
    let result = loop {
        match database::ingest_batch::persist_batch_at(pool, &envelopes, &picked).await {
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
            let keys: Vec<String> = envelopes.iter().map(MessageEnvelope::message_key).collect();
            complete_pending(pending, &keys, &batch_id).await;
            for (reply, outcome) in replies.into_iter().zip(r.outcomes) {
                // Err = handler gone (instance died): its job is re-run, harmless.
                let _ = reply.send(Ok(Committed {
                    outcome,
                    batch_id: batch_id.clone(),
                    batch_size: size,
                }));
            }
        }
        Err(e) if database::errors::is_transient(&e) => {
            tracing::error!(
                stage = "batch.failed", batch_id = %batch_id, batch_size = size,
                sqlstate = ?database::errors::sqlstate(&e), error = %e,
            );
            for reply in replies {
                let _ = reply.send(Err(format!("batch {batch_id} failed: {e}")));
            }
        }
        Err(e) => {
            // Non-transient (poison row): write one by one so only the bad message fails its job.
            tracing::warn!(
                stage = "batch.split", batch_id = %batch_id, batch_size = size,
                sqlstate = ?database::errors::sqlstate(&e), error = %e, "batch failed, retrying messages one by one",
            );
            for ((env, reply), at) in envelopes.iter().zip(replies).zip(picked) {
                let answer = match database::ingest::persist_one_at(pool, env, Some(at)).await {
                    Ok(outcome) => {
                        complete_pending(pending, &[env.message_key()], &batch_id).await;
                        Ok(Committed {
                            outcome,
                            batch_id: batch_id.clone(),
                            batch_size: 1,
                        })
                    }
                    Err(e) => Err(format!("message failed after batch split: {e}")),
                };
                let _ = reply.send(answer);
            }
        }
    }
}

/// Best effort: stale pending entries are dropped by the API read merge (they are in PG).
async fn complete_pending(store: &PendingStore, keys: &[String], batch_id: &str) {
    match store.complete(keys).await {
        Ok(()) => tracing::info!(stage = "pending.completed", batch_id = %batch_id, count = keys.len()),
        Err(e) => {
            tracing::warn!(stage = "pending.complete_failed", batch_id = %batch_id, count = keys.len(), error = %e)
        }
    }
}

fn approx_size(e: &MessageEnvelope) -> usize {
    e.content.len() + e.raw_payload.to_string().len() + 256
}
