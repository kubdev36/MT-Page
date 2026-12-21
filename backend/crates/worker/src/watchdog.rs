//! Restarts a worker instance that stopped heart-beating. apalis can hang without any error (see the event
//! channel note in config.rs): the process lives, but no job is fetched or acked until it is restarted.
//! A heartbeat is apalis writing `last_seen` to PG, every QUEUE_HEARTBEAT_SECS, busy or idle. The limit is the
//! orphan timeout: by then other instances treat this one as dead anyway. Its claimed jobs are recovered and
//! run again, which the idempotent batch insert makes harmless.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use tokio::time::Instant;

pub struct Heartbeat {
    start: Instant,
    /// Milliseconds after `start` of the last heartbeat.
    last_ms: AtomicU64,
}

impl Heartbeat {
    /// Counts as a heartbeat: registering the instance takes a moment.
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            last_ms: AtomicU64::new(0),
        }
    }

    pub fn beat(&self) {
        self.last_ms
            .store(self.start.elapsed().as_millis() as u64, Ordering::Release);
    }

    fn silent(&self) -> Duration {
        self.start
            .elapsed()
            .saturating_sub(Duration::from_millis(self.last_ms.load(Ordering::Acquire)))
    }
}

/// Returns, with how long it was silent, once no heartbeat came for `limit`. Never returns otherwise.
pub async fn wait_for_silence(beat: &Heartbeat, limit: Duration) -> Duration {
    let mut tick = tokio::time::interval((limit / 4).min(Duration::from_secs(1)));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let silent = beat.silent();
        if silent >= limit {
            return silent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_millis(200);

    #[tokio::test]
    async fn fires_when_heartbeats_stop() {
        let beat = Heartbeat::new();
        let silent = tokio::time::timeout(LIMIT * 3, wait_for_silence(&beat, LIMIT))
            .await
            .expect("must fire");
        assert!(silent >= LIMIT, "{silent:?}");
    }

    #[tokio::test]
    async fn stays_quiet_while_heartbeats_come() {
        let beat = std::sync::Arc::new(Heartbeat::new());
        let b = beat.clone();
        let beater = tokio::spawn(async move {
            loop {
                b.beat();
                tokio::time::sleep(LIMIT / 4).await;
            }
        });
        let fired = tokio::time::timeout(LIMIT * 4, wait_for_silence(&beat, LIMIT)).await;
        beater.abort();
        assert!(fired.is_err(), "fired although heartbeats kept coming: {fired:?}");
    }
}
