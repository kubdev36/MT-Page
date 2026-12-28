use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use common::AppConfig;
use contracts::{AssignmentConfigDto, AssignmentSettings};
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
    pub assignment: AssignmentCache,
    /// The connected pages (ADR-030).
    pub channels: Arc<crate::channels::Channels>,
}

/// The split's settings and configurations (Chia hội thoại): the same for everyone, so read once (7 queries) and what
/// each person sees is worked out from them in memory. Read again after it changes: saved here, or an
/// `assignment.changed` event from another API instance (the hub counts them, see [`Hub::assignment_changes`]),
/// or events missed. At the latest after SETUP_FOR, in case an event is lost.
#[derive(Default)]
pub struct AssignmentCache {
    /// Held while the setup is read: when it changes, one request reads it again and the others wait for that,
    /// not one read per WebSocket.
    loaded: tokio::sync::Mutex<Option<Loaded>>,
    /// Saved on this instance.
    saved: AtomicU64,
}

struct Loaded {
    at: Instant,
    /// The (hub, saved) counts when it was read.
    changes: (u64, u64),
    setup: Arc<Setup>,
}

struct Setup {
    settings: AssignmentSettings,
    configs: Vec<AssignmentConfigDto>,
}

const SETUP_FOR: Duration = Duration::from_secs(10);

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

    /// What `staff` sees, with the rights they have now: from the setup of [`AssignmentCache`], no query while it is
    /// current.
    pub async fn visibility(&self, staff: &Staff) -> Result<Arc<Visibility>, sqlx::Error> {
        if staff.can(assignment::VIEW_ALL) {
            return Ok(Arc::new(Visibility::everything(staff.id)));
        }
        let setup = self.assignment_setup().await?;
        Ok(Arc::new(assignment::visibility_with(
            &setup.settings,
            &setup.configs,
            staff.id,
            false,
            &self.channels.ids(),
        )))
    }

    async fn assignment_setup(&self) -> Result<Arc<Setup>, sqlx::Error> {
        let mut loaded = self.assignment.loaded.lock().await;
        // Counted before reading: a change while it is read leaves it at the old count, so it is read again.
        let changes = (
            self.hub.assignment_changes(),
            self.assignment.saved.load(Ordering::Acquire),
        );
        if let Some(l) = loaded.as_ref()
            && l.changes == changes
            && l.at.elapsed() < SETUP_FOR
        {
            return Ok(l.setup.clone());
        }
        let settings = assignment::settings(&self.pg).await?;
        // With the split off everyone sees everything: the configurations are not needed.
        let configs = if settings.enabled {
            assignment::configs(&self.pg).await?
        } else {
            Vec::new()
        };
        let setup = Arc::new(Setup { settings, configs });
        *loaded = Some(Loaded {
            at: Instant::now(),
            changes,
            setup: setup.clone(),
        });
        Ok(setup)
    }

    /// The split's settings were saved here: read at once, not when the event comes back.
    pub fn assignment_saved(&self) {
        self.assignment.saved.fetch_add(1, Ordering::AcqRel);
    }
}
