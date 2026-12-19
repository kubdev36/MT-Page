//! In-process fan-out: one event, serialized once, shared by all WebSocket sessions.

use std::sync::Arc;

use contracts::{Audience, RealtimeEvent};
use tokio::sync::broadcast;

/// A client slower than this gets `Lagged` and is told to resync.
const HUB_CAPACITY: usize = 1024;

#[derive(Debug, Clone)]
pub struct HubMessage {
    /// `None` = for everyone (e.g. resync).
    pub channel_id: Option<String>,
    /// Who of those who have the channel gets it (Chia hội thoại).
    pub audience: Audience,
    /// Cài đặt > Chia hội thoại changed: sockets work out again what their person sees.
    pub assignment_changed: bool,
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
                // Err only means no WebSocket is connected.
                let _ = self.tx.send(HubMessage {
                    channel_id: event.channel_id().map(str::to_string),
                    audience: event.audience(),
                    assignment_changed: matches!(event, RealtimeEvent::AssignmentChanged { .. }),
                    json: json.into(),
                });
            }
            Err(e) => tracing::error!(stage = "realtime.hub", error = %e, "cannot serialize event"),
        }
    }
}
