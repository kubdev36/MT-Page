//! In-process fan-out: one event, serialized once, shared by all WebSocket sessions.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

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
    /// Counts the events after which what people see may be different: the split's settings changed, or events
    /// were missed (resync). Moved before the sockets get the event, so whoever reads it then reads the new setup.
    assignment_changes: Arc<AtomicU64>,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(HUB_CAPACITY);
        Self {
            tx,
            assignment_changes: Arc::default(),
        }
    }

    /// See `assignment_changes`: a setup read at another count is not the current one.
    pub fn assignment_changes(&self) -> u64 {
        self.assignment_changes.load(Ordering::Acquire)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubMessage> {
        self.tx.subscribe()
    }

    pub fn publish(&self, event: &RealtimeEvent) {
        if matches!(
            event,
            RealtimeEvent::AssignmentChanged { .. } | RealtimeEvent::Resync { .. }
        ) {
            self.assignment_changes.fetch_add(1, Ordering::AcqRel);
        }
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

#[cfg(test)]
mod tests {
    use contracts::{Audience, RealtimeEvent};
    use tokio::sync::broadcast::error::{RecvError, TryRecvError};

    use super::{HUB_CAPACITY, Hub};

    fn resync(reason: &str) -> RealtimeEvent {
        RealtimeEvent::Resync { reason: reason.into() }
    }

    #[tokio::test]
    async fn every_socket_gets_the_same_serialized_event() {
        let hub = Hub::new();
        let (mut a, mut b) = (hub.subscribe(), hub.subscribe());
        hub.publish(&resync("test"));
        let (from_a, from_b) = (a.recv().await.unwrap(), b.recv().await.unwrap());
        // Serialized once and shared, not once per socket.
        assert!(std::sync::Arc::ptr_eq(&from_a.json, &from_b.json));
        let parsed: RealtimeEvent = serde_json::from_str(&from_a.json).unwrap();
        assert!(matches!(parsed, RealtimeEvent::Resync { reason } if reason == "test"));
    }

    #[tokio::test]
    async fn the_message_says_which_channel_and_who_it_is_for() {
        let hub = Hub::new();
        let mut rx = hub.subscribe();

        hub.publish(&resync("all"));
        let m = rx.recv().await.unwrap();
        assert_eq!(m.channel_id, None, "a resync is for every client");
        assert_eq!(m.audience, Audience::Channel);
        assert!(!m.assignment_changed);

        let before = hub.assignment_changes();
        hub.publish(&RealtimeEvent::AssignmentChanged { event_id: "e1".into() });
        assert_eq!(hub.assignment_changes(), before + 1);
        let m = rx.recv().await.unwrap();
        assert!(
            m.assignment_changed,
            "sockets must work out again what their person sees"
        );
        assert_eq!(m.channel_id, None);
    }

    #[tokio::test]
    async fn publishing_with_no_socket_connected_is_fine() {
        let hub = Hub::new();
        hub.publish(&resync("nobody listens"));
        // A socket that connects later does not get what was sent before it.
        let mut late = hub.subscribe();
        assert!(matches!(late.try_recv(), Err(TryRecvError::Empty)));
    }

    #[tokio::test]
    async fn a_socket_too_slow_is_told_it_lagged() {
        let hub = Hub::new();
        let mut slow = hub.subscribe();
        for i in 0..HUB_CAPACITY + 10 {
            hub.publish(&resync(&i.to_string()));
        }
        // The socket then sends `resync` to its browser (crates/api/src/ws.rs), which reloads over REST.
        assert!(matches!(slow.recv().await, Err(RecvError::Lagged(10))));
    }
}
