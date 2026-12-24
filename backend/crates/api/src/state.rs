use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::AppConfig;
use database::{
    assignment::{self, Visibility},
    staff::Staff,
};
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
    pub sessions: crate::auth::SessionCache,
    pub visibility: VisibilityCache,
    /// The connected pages (ADR-030).
    pub channels: Arc<crate::channels::Channels>,
}

/// What each person sees (Chia hội thoại), found again at most every VISIBILITY_FOR: one or two queries less per request.
/// So a change of the settings reaches another API instance up to this late; this one forgets at once.
#[derive(Default)]
pub struct VisibilityCache(Mutex<HashMap<i64, (Instant, Arc<Visibility>)>>);

const VISIBILITY_FOR: Duration = Duration::from_secs(3);

impl AppState {
    /// The pages `staff` may work on (Phân quyền page), of the connected ones.
    pub fn allowed_pages(&self, staff: &Staff) -> Vec<String> {
        staff.allowed_pages(&self.channels.ids())
    }

    /// Empty = every page `staff` may work on. A page not connected, or one they may not work on = Err (caller
    /// answers 403).
    pub fn scope(&self, staff: &Staff, requested: Option<&str>) -> Result<Vec<String>, String> {
        let allowed = &self.allowed_pages(staff);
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

    /// See [`VisibilityCache`].
    pub async fn visibility(&self, staff: &Staff) -> Result<Arc<Visibility>, sqlx::Error> {
        if let Some((at, v)) = self
            .visibility
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&staff.id)
            && at.elapsed() < VISIBILITY_FOR
        {
            return Ok(v.clone());
        }
        let v = Arc::new(
            assignment::visibility(
                &self.pg,
                staff.id,
                staff.can(assignment::VIEW_ALL),
                &self.channels.ids(),
            )
            .await?,
        );
        let mut map = self.visibility.0.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 10_000 {
            map.clear();
        }
        map.insert(staff.id, (Instant::now(), v.clone()));
        Ok(v)
    }

    pub fn forget_visibility(&self) {
        self.visibility.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}
