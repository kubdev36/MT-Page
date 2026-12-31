//! Which adapter sends each page's replies (ADR-030), from the `pages` rows, read again every few seconds:
//! - a page connected from the app (`mtm-api page connect`): its platform, with its token opened with
//!   CHANNEL_SECRET_KEY; a disconnected one, or one of a platform without an adapter, sends nothing;
//! - a page of the configuration with a token in ZALO_ACCESS_TOKENS: Zalo, with that token;
//! - any other page: the mock platform, only while the mock webhooks are on (development). Otherwise a page
//!   with no row yet is not known: the sender reads the pages again and retries later, never a fake send.
//!
//! The tokens are opened here once per read and kept in memory only; they are never logged.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use common::{AppConfig, ChannelTokens, PageCredentials, SecretKey};
use database::pages::{self, SendingPage};
use media::MediaStore;
use sqlx::PgPool;
use tokio::sync::watch;

use super::{
    Adapter, Token,
    facebook::{FacebookChannel, FacebookShared, GraphApi},
    mock::MockChannel,
    zalo_oa::{ZaloApi, ZaloChannel, ZaloShared},
};

/// Same pace as the API's list of pages.
pub const REFRESH_EVERY: Duration = Duration::from_secs(5);

/// Shown to the agent if the page is still not known once the retries run out.
const UNKNOWN_PAGE: &str = "page chưa có trong danh sách page của MTMPage: kiểm tra page đã được kết nối chưa";

pub struct Registry {
    pool: PgPool,
    key: Option<SecretKey>,
    env_tokens: ChannelTokens,
    mock: Arc<MockChannel>,
    zalo: Arc<ZaloShared>,
    facebook: Arc<FacebookShared>,
    pages: RwLock<Arc<HashMap<String, Page>>>,
    /// The mock webhooks are on (development): a page without a token of its own replies through the mock platform.
    mock_allowed: bool,
}

/// A page row with its credentials opened.
#[derive(Debug, PartialEq)]
struct Page {
    platform: String,
    connected: bool,
    status: String,
    /// `Err`: why they cannot be used, for the agent.
    token: Result<Option<Token>, String>,
}

impl Registry {
    pub fn new(pool: PgPool, cfg: &AppConfig, media: MediaStore) -> anyhow::Result<Self> {
        Ok(Self {
            key: cfg.channel_secret_key.clone(),
            env_tokens: cfg.zalo_tokens.clone(),
            mock: Arc::new(MockChannel::new(cfg, media.clone())?),
            zalo: Arc::new(ZaloShared {
                api: ZaloApi::new(cfg)?,
                pool: pool.clone(),
                media: media.clone(),
            }),
            facebook: Arc::new(FacebookShared {
                api: GraphApi::new(cfg)?,
                pool: pool.clone(),
                media,
            }),
            pool,
            pages: RwLock::default(),
            mock_allowed: cfg.mock_webhooks,
        })
    }

    /// For what is not a page's reply: renewing tokens.
    pub fn zalo_api(&self) -> &ZaloApi {
        &self.zalo.api
    }

    pub fn mock_url(&self) -> &str {
        self.mock.send_url()
    }

    /// No row and no token for the page yet, the mock platform off: maybe connected a moment ago, so it is
    /// worth reading the pages again and retrying, unlike the other reasons.
    pub fn unknown(&self, channel_id: &str) -> bool {
        !self.mock_allowed
            && self.env_tokens.get(channel_id).is_none()
            && !self.pages.read().unwrap().contains_key(channel_id)
    }

    /// The adapter of the page, or why its replies cannot be sent (for the agent: it is stored as the error).
    pub fn adapter(&self, channel_id: &str) -> Result<Adapter, String> {
        let pages = self.pages.read().unwrap().clone();
        match pages.get(channel_id) {
            Some(page) if page.connected => {
                if page.status == "disconnected" {
                    return Err("page đã bị ngắt kết nối khỏi MTMPage".into());
                }
                match (page.platform.as_str(), &page.token) {
                    ("zalo_oa", Ok(Some(token))) => Ok(self.zalo(channel_id, token.clone())),
                    ("zalo_oa", Ok(None)) => Err("page chưa có mã truy cập: cần kết nối lại page".into()),
                    ("zalo_oa", Err(e)) => Err(e.clone()),
                    ("facebook", Ok(Some(token))) => Ok(Adapter::Facebook(FacebookChannel::new(
                        self.facebook.clone(),
                        token.clone(),
                    ))),
                    ("facebook", Ok(None)) => Err("page chưa có mã truy cập: cần kết nối lại page".into()),
                    ("facebook", Err(e)) => Err(e.clone()),
                    (other, _) => Err(format!("MTMPage chưa gửi được tin qua nền tảng {other}")),
                }
            }
            known => match self.env_tokens.get(channel_id) {
                Some(token) => Ok(self.zalo(channel_id, Token::new(token))),
                None if self.mock_allowed => Ok(Adapter::Mock(self.mock.clone())),
                None if known.is_some() => Err("page chưa có mã truy cập: cần kết nối lại page".into()),
                None => Err(UNKNOWN_PAGE.into()),
            },
        }
    }

    fn zalo(&self, oa: &str, token: Token) -> Adapter {
        Adapter::ZaloOa(ZaloChannel::new(self.zalo.clone(), oa, token))
    }

    /// The platform no longer takes the page's token: the page shows it until it is connected again.
    pub async fn token_invalid(&self, channel_id: &str, reason: &str) {
        match pages::set_status(&self.pool, channel_id, "token_invalid", Some(reason)).await {
            Ok(true) => {
                tracing::warn!(
                    stage = "page.token_invalid",
                    channel_id,
                    reason,
                    "page needs to be connected again"
                )
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(stage = "page.status_failed", channel_id, error = %e, "page status not saved"),
        }
    }

    /// A reply went out: a page marked as having a bad token works again (a new token in the environment). Not a page
    /// whose refresh token was refused ([`pages::set_status`] keeps it): its token ends soon.
    pub async fn working(&self, channel_id: &str) {
        let marked = self
            .pages
            .read()
            .unwrap()
            .get(channel_id)
            .is_some_and(|p| p.status == "token_invalid");
        if !marked {
            return;
        }
        match pages::set_status(&self.pool, channel_id, "active", None).await {
            Ok(true) => tracing::info!(stage = "page.active", channel_id, "page sends again"),
            Ok(false) => {}
            Err(e) => tracing::warn!(stage = "page.status_failed", channel_id, error = %e, "page status not saved"),
        }
    }

    /// Reads the pages again. Returns what changed, for the log.
    pub async fn refresh(&self) -> Result<Option<Vec<String>>, sqlx::Error> {
        let rows = pages::for_sending(&self.pool).await?;
        let fresh: HashMap<String, Page> = rows
            .into_iter()
            .map(|row| (row.channel_id.clone(), self.open(row)))
            .collect();
        let mut current = self.pages.write().unwrap();
        if **current == fresh {
            return Ok(None);
        }
        *current = Arc::new(fresh);
        drop(current);
        Ok(Some(self.describe()))
    }

    fn open(&self, row: SendingPage) -> Page {
        let token = match (&row.credentials, &self.key) {
            (None, _) => Ok(None),
            (Some(_), None) => Err("CHANNEL_SECRET_KEY chưa được đặt nên không mở được mã truy cập của page".into()),
            (Some(sealed), Some(key)) => match PageCredentials::open(key, &row.channel_id, sealed) {
                Ok(c) => Ok(Some(Token::new(c.access_token))),
                Err(e) => {
                    tracing::error!(stage = "page.credentials", channel_id = %row.channel_id, error = %e);
                    Err("không mở được mã truy cập của page: CHANNEL_SECRET_KEY đã đổi? Cần kết nối lại page".into())
                }
            },
        };
        Page {
            platform: row.platform,
            connected: row.source == "connected",
            status: row.status,
            token,
        }
    }

    /// `channel: adapter` for every page that has a row and does not go to the mock platform, and for every
    /// token of the environment. Never a token.
    pub fn describe(&self) -> Vec<String> {
        let pages = self.pages.read().unwrap().clone();
        let mut ids: Vec<&str> = pages.keys().map(String::as_str).collect();
        ids.extend(self.env_tokens.channels());
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter()
            .filter_map(|id| {
                let source = match pages.get(id) {
                    Some(p) if p.connected => "connected",
                    _ => "config",
                };
                let status = pages.get(id).map_or("active", |p| p.status.as_str());
                match self.adapter(id) {
                    Ok(Adapter::Mock(_)) => None,
                    Ok(a) => Some(format!("{id}: {} ({source}, {status})", a.platform())),
                    Err(e) => Some(format!("{id}: cannot send ({source}, {status}): {e}")),
                }
            })
            .collect()
    }

    /// The pages whose customers' names can be asked: Zalo and Facebook pages with a token.
    pub fn named_pages(&self) -> Vec<String> {
        let pages = self.pages.read().unwrap().clone();
        let mut ids: Vec<&str> = pages.keys().map(String::as_str).collect();
        ids.extend(self.env_tokens.channels());
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter()
            .filter(|id| matches!(self.adapter(id), Ok(Adapter::ZaloOa(_) | Adapter::Facebook(_))))
            .map(str::to_string)
            .collect()
    }

    /// Reads the pages until it works: until then the sender cannot tell which platform a page is on.
    pub async fn load(&self, shutdown: &mut watch::Receiver<bool>) -> bool {
        loop {
            match self.refresh().await {
                Ok(_) => return true,
                Err(e) => {
                    tracing::warn!(stage = "pages.unreadable", error = %e, "pages not read yet, sending waits")
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = shutdown.wait_for(|stop| *stop) => return false,
            }
        }
    }

    /// Reads the pages every [`REFRESH_EVERY`]. Keeps the last list while the database cannot be read.
    pub async fn keep_fresh(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let mut failing = false;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(REFRESH_EVERY) => {}
                _ = shutdown.wait_for(|stop| *stop) => return,
            }
            match self.refresh().await {
                Ok(changed) => {
                    if failing {
                        tracing::info!(stage = "pages.readable", "pages read again");
                        failing = false;
                    }
                    if let Some(pages) = changed {
                        tracing::info!(stage = "pages.changed", ?pages, "how replies are sent changed");
                    }
                }
                Err(e) if !failing => {
                    tracing::warn!(stage = "pages.unreadable", error = %e, "pages not read, the last list stays");
                    failing = true;
                }
                Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 32 bytes of 4.
    const KEY: &str = "BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ=";

    fn registry(key: bool, env: &str) -> Registry {
        let cfg = AppConfig::from_lookup(|name| match name {
            "ZALO_ACCESS_TOKENS" => Some(env.to_string()),
            "CHANNEL_SECRET_KEY" if key => Some(KEY.to_string()),
            _ => None,
        })
        .unwrap();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://x@127.0.0.1:1/x")
            .unwrap();
        Registry::new(pool, &cfg, MediaStore::configured(&cfg).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn without_the_mock_platform_a_page_with_no_row_is_unknown_not_faked() {
        let cfg = AppConfig::from_lookup(|name| match name {
            "ZALO_ACCESS_TOKENS" => Some("oa-env=at-env".to_string()),
            "MOCK_WEBHOOKS" => Some("false".to_string()),
            _ => None,
        })
        .unwrap();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://x@127.0.0.1:1/x")
            .unwrap();
        let r = Registry::new(pool, &cfg, MediaStore::configured(&cfg).unwrap()).unwrap();
        set(&r, vec![row("oa-config", "zalo_oa", "config", "active", None)]);
        assert!(r.unknown("no-row-yet"));
        assert!(chosen(&r, "no-row-yet").contains("chưa có trong danh sách"));
        assert!(!r.unknown("oa-config"), "a row without a token is not retried");
        assert!(chosen(&r, "oa-config").contains("chưa có mã truy cập"));
        assert!(!r.unknown("oa-env"));
        assert_eq!(chosen(&r, "oa-env"), "zalo_oa");
    }

    fn row(channel: &str, platform: &str, source: &str, status: &str, credentials: Option<Vec<u8>>) -> SendingPage {
        SendingPage {
            channel_id: channel.into(),
            platform: platform.into(),
            source: source.into(),
            status: status.into(),
            credentials,
        }
    }

    fn set(r: &Registry, rows: Vec<SendingPage>) {
        let pages = rows
            .into_iter()
            .map(|row| (row.channel_id.clone(), r.open(row)))
            .collect();
        *r.pages.write().unwrap() = Arc::new(pages);
    }

    fn chosen(r: &Registry, channel: &str) -> String {
        match r.adapter(channel) {
            Ok(a) => a.platform().to_string(),
            Err(e) => format!("error: {e}"),
        }
    }

    #[tokio::test]
    async fn each_page_gets_the_adapter_of_where_it_comes_from() {
        let key = SecretKey::from_base64(KEY).unwrap();
        let sealed = |channel: &str| {
            let c = PageCredentials {
                access_token: format!("at-{channel}"),
                refresh_token: None,
            };
            Some(c.seal(&key, channel).unwrap())
        };
        let r = registry(true, "oa-env=at-env");
        set(
            &r,
            vec![
                row("oa-env", "zalo_oa", "config", "active", None),
                row("oa-mock", "zalo_oa", "config", "active", None),
                row("oa-db", "zalo_oa", "connected", "active", sealed("oa-db")),
                row("oa-bad", "zalo_oa", "connected", "token_invalid", sealed("oa-db")),
                row("oa-off", "zalo_oa", "connected", "disconnected", None),
                row("fb-1", "facebook", "connected", "active", sealed("fb-1")),
                row("zp-1", "zalo_personal", "connected", "active", sealed("zp-1")),
            ],
        );
        assert_eq!(chosen(&r, "oa-env"), "zalo_oa");
        assert_eq!(chosen(&r, "oa-mock"), "mock");
        assert_eq!(chosen(&r, "no-row-yet"), "mock");
        assert!(!r.unknown("no-row-yet"), "the mock platform is on in development");
        assert_eq!(chosen(&r, "oa-db"), "zalo_oa");
        assert!(
            chosen(&r, "oa-bad").contains("CHANNEL_SECRET_KEY"),
            "sealed for another page"
        );
        assert!(chosen(&r, "oa-off").contains("ngắt kết nối"));
        assert_eq!(chosen(&r, "fb-1"), "facebook");
        assert!(
            chosen(&r, "zp-1").contains("chưa gửi được tin qua nền tảng zalo_personal"),
            "a platform without an adapter"
        );
        match r.adapter("fb-1") {
            Ok(Adapter::Facebook(f)) => assert_eq!(f.token(), "at-fb-1"),
            _ => panic!("fb-1"),
        }
        assert_eq!(r.named_pages(), ["fb-1", "oa-db", "oa-env"]);
        match r.adapter("oa-db") {
            Ok(Adapter::ZaloOa(z)) => assert_eq!(z.token(), "at-oa-db"),
            _ => panic!("oa-db"),
        }

        let described = r.describe().join("\n");
        assert!(described.contains("oa-db: zalo_oa (connected, active)"), "{described}");
        assert!(
            !described.contains("oa-mock") && !described.contains("at-"),
            "{described}"
        );
    }

    #[tokio::test]
    async fn without_the_key_a_connected_page_cannot_send() {
        let key = SecretKey::from_base64(KEY).unwrap();
        let c = PageCredentials {
            access_token: "at-x".into(),
            refresh_token: None,
        };
        let r = registry(false, "");
        set(
            &r,
            vec![row(
                "oa-db",
                "zalo_oa",
                "connected",
                "active",
                Some(c.seal(&key, "oa-db").unwrap()),
            )],
        );
        assert!(chosen(&r, "oa-db").contains("CHANNEL_SECRET_KEY chưa được đặt"));
    }
}
