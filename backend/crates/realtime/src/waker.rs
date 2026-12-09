//! API side of `QUEUE_WAKEUP=redis`: tell workers "a job was enqueued" over Redis Pub/Sub.
//!
//! Replaces the apalis NOTIFY trigger (global lock at every webhook commit). Only a hint:
//! - sent AFTER the enqueue commit, so a worker woken by it always finds the job;
//! - lost hints (Redis down, worker resubscribing) only cost latency: workers also poll every
//!   `QUEUE_POLL_MS`.
//!
//! Coalescing: `wake()` puts at most one hint in a 1-slot channel; one background task publishes.
//! A burst of 500 webhooks while a PUBLISH is in flight gives one more PUBLISH, not 500.
//! A hint queued after the task took the previous one is never dropped, so no job waits for the poll
//! unless Redis itself fails.

use std::time::Duration;

use contracts::QUEUE_WAKE_CHANNEL;
use redis::aio::ConnectionManager;
use tokio::sync::mpsc;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const PUBLISH_TIMEOUT: Duration = Duration::from_millis(300);
/// After a failure, skip Redis for this long (the worker poll covers the gap).
const COOLDOWN: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct QueueWaker {
    tx: mpsc::Sender<()>,
}

impl QueueWaker {
    /// Start the publisher task for the ingest queue. Never blocks; connects lazily.
    pub fn spawn(client: redis::Client) -> Self {
        Self::spawn_on(client, QUEUE_WAKE_CHANNEL)
    }

    /// Same, on another channel (agent replies use `OUTBOUND_WAKE_CHANNEL`).
    pub fn spawn_on(client: redis::Client, channel: &'static str) -> Self {
        let (tx, rx) = mpsc::channel(1);
        tokio::spawn(run(client, channel, rx));
        Self { tx }
    }

    /// Non-blocking. Call only after the job is committed.
    pub fn wake(&self) {
        // Full = a hint is already waiting, which covers this job too.
        let _ = self.tx.try_send(());
    }
}

async fn run(client: redis::Client, channel: &'static str, mut rx: mpsc::Receiver<()>) {
    let mut conn: Option<ConnectionManager> = None;
    let mut healthy = true;
    while rx.recv().await.is_some() {
        match publish(&client, channel, &mut conn).await {
            Ok(()) => {
                if !healthy {
                    tracing::info!(stage = "queue.wake", channel, "redis wake-up restored");
                    healthy = true;
                }
            }
            Err(e) => {
                conn = None;
                if healthy {
                    // Log on transition only: at 500 webhooks/s a per-failure log would flood.
                    tracing::warn!(stage = "queue.wake", channel, error = %e, "redis wake-up failed, workers fall back to polling");
                    healthy = false;
                }
                tokio::time::sleep(COOLDOWN).await;
                // Hints that arrived during the cooldown are covered by the poll; drop them.
                while rx.try_recv().is_ok() {}
            }
        }
    }
}

async fn publish(client: &redis::Client, channel: &str, conn: &mut Option<ConnectionManager>) -> Result<(), String> {
    if conn.is_none() {
        let c = tokio::time::timeout(CONNECT_TIMEOUT, ConnectionManager::new(client.clone()))
            .await
            .map_err(|_| "connect timeout".to_string())?
            .map_err(|e| format!("connect: {e}"))?;
        *conn = Some(c);
    }
    let c = conn.as_mut().expect("connected above");
    let cmd = redis::cmd("PUBLISH").arg(channel).arg("1").to_owned();
    tokio::time::timeout(PUBLISH_TIMEOUT, cmd.query_async::<i64>(c))
        .await
        .map_err(|_| "publish timeout".to_string())?
        .map_err(|e| format!("publish: {e}"))?;
    Ok(())
}
