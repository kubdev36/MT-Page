//! Chia hội thoại: runs the automatic split (database::assignment::sweep) every ASSIGN_EVERY_MS (default 2 s).
//! A new message is split at the next round; so is a customer whose staff member went away. Several workers may
//! run it: each configuration is split by one of them at a time.

use std::{sync::Arc, time::Duration};

use sqlx::PgPool;
use tokio::sync::{Notify, watch};

pub fn every() -> Duration {
    let ms = std::env::var("ASSIGN_EVERY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms >= 100);
    Duration::from_millis(ms.unwrap_or(2000))
}

pub async fn run(pool: PgPool, every: Duration, outbox: Arc<Notify>, mut shutdown: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
        match database::assignment::sweep(&pool).await {
            Ok(0) => {}
            Ok(changed) => {
                tracing::info!(stage = "assignment.sweep", changed, "conversations assigned");
                // Their events are in the outbox: send them now.
                outbox.notify_one();
            }
            Err(e) => tracing::warn!(stage = "assignment.sweep", error = %e, "split skipped this round"),
        }
    }
}
