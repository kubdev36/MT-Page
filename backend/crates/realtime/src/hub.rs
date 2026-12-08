//! In-process fan-out inside the API: one event, serialized once, shared by all WebSocket sessions.

use std::sync::Arc;

use contracts::RealtimeEvent;
use tokio::sync::broadcast;

/// Buffer per subscriber. A client slower than this gets `Lagged` and is told to resync.
const HUB_CAPACITY: usize = 1024;

#[derive(Debug, Clone)]
pub struct HubMessage {
    /// `None` = for everyone (e.g. resync).
    pub channel_id: Option<String>,
    pub json: Arc<str>,
}

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<HubMessage>,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(HUB_CAPACITY);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubMessage> {
        self.tx.subscribe()
    }

    pub fn publish(&self, event: &RealtimeEvent) {
        match serde_json::to_string(event) {
            Ok(json) => {
                // Err only means "no WebSocket connected right now": fine.
                let _ = self.tx.send(HubMessage {
                    channel_id: event.channel_id().map(str::to_string),
                    json: json.into(),
                });
            }
            Err(e) => tracing::error!(stage = "realtime.hub", error = %e, "cannot serialize event"),
        }
    }
}
