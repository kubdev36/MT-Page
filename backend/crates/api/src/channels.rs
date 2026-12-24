//! The connected pages (ADR-030), as every request needs them: what a person may work on (Phân quyền page), which
//! channels a label group or a quick message group may use, which pages the split covers.
//!
//! Read from the database (`database::pages::connected`) and kept in memory: a request never waits for it. It starts
//! as the pages of MOCK_CHANNELS, as before, so the API works the same while PostgreSQL is not up yet, and is read
//! again every REFRESH_EVERY: a page connected or disconnected elsewhere (another API instance, `mtm-api page`) shows
//! here that late at most. Code of this API that connects or disconnects a page calls [`Channels::refresh`] after it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use sqlx::PgPool;

/// How late a page connected elsewhere may show.
pub const REFRESH_EVERY: Duration = Duration::from_secs(5);
/// `pages.last_event_at` is written at most this often per page: not on every webhook.
const EVENT_NOTE_EVERY: Duration = Duration::from_secs(60);

/// (platform, the platform's id of the page) to our channel id.
type ByExternal = HashMap<(String, String), String>;

pub struct Channels {
    /// MOCK_CHANNELS: still listed while the configuration names them.
    configured: Vec<String>,
    ids: RwLock<Arc<Vec<String>>>,
    /// The connected pages that take webhooks (ADR-030).
    inbound: RwLock<Arc<ByExternal>>,
    events_noted: Mutex<HashMap<String, Instant>>,
}

impl Channels {
    pub fn new(configured: Vec<String>) -> Self {
        Self {
            ids: RwLock::new(Arc::new(configured.clone())),
            configured,
            inbound: RwLock::default(),
            events_noted: Mutex::default(),
        }
    }

    /// The connected pages, by name.
    pub fn ids(&self) -> Arc<Vec<String>> {
        self.ids.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Our channel id of a connected page, from a webhook's id of it. `None`: not connected, or disconnected.
    pub fn page_of(&self, platform: &str, external_id: &str) -> Option<String> {
        let inbound = self.inbound.read().unwrap_or_else(|e| e.into_inner()).clone();
        inbound.get(&(platform.to_string(), external_id.to_string())).cloned()
    }

    /// Whether to write `pages.last_event_at` for this event of the page now.
    pub fn note_event(&self, channel_id: &str) -> bool {
        let mut noted = self.events_noted.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        match noted.get(channel_id) {
            Some(at) if now.duration_since(*at) < EVENT_NOTE_EVERY => false,
            _ => {
                noted.insert(channel_id.to_string(), now);
                true
            }
        }
    }

    /// Reads the pages again. On an error the last list stays, and the error is the caller's to log.
    pub async fn refresh(&self, pg: &PgPool) -> Result<(), sqlx::Error> {
        let ids = database::pages::connected(pg, &self.configured).await?;
        let inbound: ByExternal = database::pages::inbound(pg)
            .await?
            .into_iter()
            .map(|p| ((p.platform, p.external_id), p.channel_id))
            .collect();
        *self.ids.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(ids);
        *self.inbound.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(inbound);
        Ok(())
    }

    /// Reads the pages every REFRESH_EVERY, for as long as the API runs. Logs a change of the list, and a failure
    /// only when it starts or ends, so a PostgreSQL that is down does not fill the log.
    pub async fn keep_fresh(self: Arc<Self>, pg: PgPool) {
        let mut failing = false;
        loop {
            let before = self.ids();
            match self.refresh(&pg).await {
                Ok(()) => {
                    if failing {
                        tracing::info!(stage = "channels.refresh.ok", "connected pages read again");
                    }
                    failing = false;
                    let now = self.ids();
                    if now != before {
                        tracing::info!(stage = "channels.changed", channels = ?now, "connected pages changed");
                    }
                }
                Err(e) => {
                    if !failing {
                        tracing::warn!(stage = "channels.refresh.failed", error = %e,
                            "cannot read the connected pages, keeping the last list");
                    }
                    failing = true;
                }
            }
            tokio::time::sleep(REFRESH_EVERY).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_as_the_configured_pages() {
        let c = Channels::new(vec!["oa-1".into(), "oa-2".into()]);
        assert_eq!(*c.ids(), vec!["oa-1".to_string(), "oa-2".to_string()]);
        assert_eq!(
            c.page_of("zalo_oa", "oa-1"),
            None,
            "a configured page takes no real webhook"
        );
    }

    #[test]
    fn an_event_is_noted_once_a_minute_per_page() {
        let c = Channels::new(vec![]);
        assert!(c.note_event("a"));
        assert!(!c.note_event("a"));
        assert!(c.note_event("b"));
    }
}
