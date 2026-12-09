//! Outbox dispatcher: `outbox_events` (PG, durable) -> Redis Pub/Sub `mtm:events` (realtime transport).
//!
//! Loop: wait for a commit notification (or 500 ms) -> claim a batch -> PUBLISH each -> mark published.
//! If Redis is down, claimed rows are released and retried later; nothing is lost because the rows
//! stay in PG, and the UI can always reload over REST.

use std::{sync::Arc, time::Duration};

use apalis_postgres::PgPool;
use database::outbox;
use realtime::Publisher;
use tokio::sync::{Notify, watch};

const POLL_EVERY: Duration = Duration::from_millis(500);
const CLAIM_BATCH: i64 = 200;
const ERROR_BACKOFF: Duration = Duration::from_secs(1);

pub async fn run(pool: PgPool, redis: redis::Client, notify: Arc<Notify>, mut shutdown: watch::Receiver<bool>) {
    let claimer = queue::unique_worker_name("outbox");
    tracing::info!(stage = "outbox.start", claimer = %claimer);
    let mut publisher = Publisher::new(redis);

    loop {
        tokio::select! {
            _ = notify.notified() => {}
            _ = tokio::time::sleep(POLL_EVERY) => {}
            _ = shutdown.wait_for(|stop| *stop) => {
                tracing::info!(stage = "outbox.stop");
                return;
            }
        }
        // Drain everything available before waiting again.
        loop {
            match dispatch_batch(&pool, &mut publisher, &claimer).await {
                Ok(0) => break,
                Ok(_) => continue,
                Err(e) => {
                    tracing::warn!(stage = "outbox.error", error = %e, "dispatch failed, backing off");
                    tokio::time::sleep(ERROR_BACKOFF).await;
                    break;
                }
            }
        }
    }
}

/// Returns how many events were claimed (0 = nothing to do).
async fn dispatch_batch(pool: &PgPool, publisher: &mut Publisher, claimer: &str) -> anyhow::Result<usize> {
    let rows = outbox::claim(pool, claimer, CLAIM_BATCH).await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let claimed = rows.len();
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();

    if let Err(e) = publisher.connect().await {
        outbox::release(pool, &ids, &e).await?;
        anyhow::bail!("{e}");
    }

    let mut published = Vec::with_capacity(claimed);
    let mut published_at = Vec::with_capacity(claimed);
    let mut failed = Vec::new();
    let mut last_error = String::new();
    for row in rows {
        let at = chrono::Utc::now();
        match publisher.publish(&row.payload.to_string()).await {
            Ok(receivers) => {
                tracing::info!(
                    stage = "outbox.published",
                    outbox_id = row.id,
                    event_id = row.payload["eventId"].as_str().unwrap_or_default(),
                    trace_id = row.payload["message"]["traceId"].as_str().unwrap_or_default(),
                    message_key = row.payload["message"]["messageKey"].as_str().unwrap_or_default(),
                    receivers,
                );
                published.push(row.id);
                published_at.push(at);
            }
            Err(e) => {
                last_error = e;
                failed.push(row.id);
            }
        }
    }

    outbox::mark_published(pool, &published, &published_at).await?;
    if !failed.is_empty() {
        outbox::release(pool, &failed, &last_error).await?;
        publisher.reset(); // force a fresh connection next round
        anyhow::bail!("{} events not published: {last_error}", failed.len());
    }
    Ok(claimed)
}
