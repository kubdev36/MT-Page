use std::sync::Arc;

use common::AppConfig;
use queue::IngestStorage;
use sqlx::PgPool;

use realtime::{Hub, PendingStore, QueueWaker};

/// Shared by all request handlers (cheap to clone: everything inside is reference-counted).
pub struct AppState {
    pub pg: PgPool,
    pub redis: redis::Client,
    pub cfg: Arc<AppConfig>,
    /// Template storage; each request clones it (a clone has its own send buffer).
    pub storage: IngestStorage,
    pub hub: Hub,
    /// Mode C only: Redis pending cache (write on webhook, read merge on REST). None in modes A/B.
    pub pending: Option<Arc<PendingStore>>,
    /// `QUEUE_WAKEUP=redis` only: wake workers after each enqueue. None = apalis NOTIFY trigger does it.
    pub waker: Option<QueueWaker>,
    /// Wakes the worker's outbound sender after a reply is stored (ADR-009). Only a hint: it also polls.
    pub outbound_waker: QueueWaker,
}

impl AppState {
    /// Resolve the channel scope requested by a client (`?channels=a,b`).
    /// Empty request = every configured channel. Unknown channel = Err (caller answers 403).
    pub fn scope(&self, requested: Option<&str>) -> Result<Vec<String>, String> {
        let allowed = &self.cfg.mock_channels;
        let Some(raw) = requested.filter(|s| !s.trim().is_empty()) else {
            return Ok(allowed.clone());
        };
        let mut scope = Vec::new();
        for ch in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !allowed.iter().any(|a| a == ch) {
                return Err(format!("channel '{ch}' is not allowed"));
            }
            scope.push(ch.to_string());
        }
        Ok(scope)
    }
}
