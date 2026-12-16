use std::sync::Arc;

use common::AppConfig;
use media::MediaStore;
use queue::IngestStorage;
use sqlx::PgPool;

use realtime::{Hub, PendingStore, QueueWaker};

pub struct AppState {
    pub pg: PgPool,
    pub redis: redis::Client,
    pub cfg: Arc<AppConfig>,
    /// Template; each request clones it (a clone has its own send buffer).
    pub storage: IngestStorage,
    pub hub: Hub,
    /// ADR-004. Best effort: with Redis down the webhook still succeeds.
    pub pending: Arc<PendingStore>,
    /// None = the apalis NOTIFY trigger wakes workers.
    pub waker: Option<QueueWaker>,
    pub outbound_waker: QueueWaker,
    pub media: MediaStore,
}

impl AppState {
    /// Empty = every configured channel. Unknown channel = Err (caller answers 403).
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
