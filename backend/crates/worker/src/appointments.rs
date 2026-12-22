//! Lịch hẹn: tells the recipients of those now due, and makes the next occurrence of a repeating one
//! (database::appointments::sweep), every APPOINTMENTS_EVERY_MS (default 5 s). Several workers may run it.

use std::{sync::Arc, time::Duration};

use sqlx::PgPool;
use tokio::sync::{Notify, watch};

/// Taken in one transaction; the rest go at the next round.
const BATCH: i64 = 200;

pub fn every() -> Duration {
    let ms = std::env::var("APPOINTMENTS_EVERY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms >= 100);
    Duration::from_millis(ms.unwrap_or(5000))
}

pub async fn run(pool: PgPool, every: Duration, outbox: Arc<Notify>, mut shutdown: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
        match database::appointments::sweep(&pool, BATCH).await {
            Ok(0) => {}
            Ok(due) => {
                tracing::info!(stage = "appointments.sweep", due, "appointments due");
                // Their events are in the outbox: send them now.
                outbox.notify_one();
                if due as i64 == BATCH {
                    tick.reset_immediately();
                }
            }
            Err(e) => tracing::warn!(stage = "appointments.sweep", error = %e, "reminders skipped this round"),
        }
    }
}
