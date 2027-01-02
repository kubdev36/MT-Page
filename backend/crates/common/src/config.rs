use std::{collections::BTreeMap, fmt, str::FromStr, time::Duration};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::secrets::SecretKey;

/// How a worker learns that a new job was enqueued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueueWakeup {
    /// Redis hint after the enqueue commit; the apalis NOTIFY trigger is disabled to avoid
    /// the global NOTIFY lock on every webhook commit.
    Redis,
    /// Apalis default: per-row NOTIFY trigger on `apalis.jobs` (global lock at commit).
    Notify,
}

impl FromStr for QueueWakeup {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "redis" => Ok(Self::Redis),
            "notify" => Ok(Self::Notify),
            other => bail!("QUEUE_WAKEUP must be redis | notify, got '{other}'"),
        }
    }
}

impl fmt::Display for QueueWakeup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Redis => "redis",
            Self::Notify => "notify",
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AppConfig {
    pub database_url: String,
    /// `DATABASE_PASSWORD`: the password apart from `DATABASE_URL`, which it replaces. Any character works, where in
    /// the URL a `/`, `@` or `:` of a random password would break it (the production compose passes it here).
    #[serde(skip)]
    pub database_password: Option<Password>,
    pub redis_url: String,
    /// `REDIS_PASSWORD`: as `DATABASE_PASSWORD`, for `REDIS_URL`.
    #[serde(skip)]
    pub redis_password: Option<Password>,
    pub api_bind: String,
    /// `APP_ENV=production`: the settings that keep logins and webhooks safe must be set, or nothing starts.
    pub production: bool,
    /// `POST /webhooks/mock*` have no signature: anyone who reaches the API could post as a customer.
    /// On by default in development, off by default in production, where turning it on is refused.
    pub mock_webhooks: bool,
    pub mock_channels: Vec<String>,
    /// `Secure` on the login cookie: set it when the web app is served over https.
    pub cookie_secure: bool,
    /// Proxies whose X-Forwarded-For is believed (ADR-027). Empty = none: the address of the connection counts.
    pub trusted_proxies: Vec<std::net::IpAddr>,
    /// Origins the web app is served from, like `https://chat.example.vn`, lowercase without a trailing `/`:
    /// only their pages may open a socket (ADR-027). Empty = port 3000 of the host the socket was opened on.
    pub web_origins: Vec<String>,

    pub pg_max_connections: u32,
    /// API only: a pool of its own for webhook enqueue, so slow reads cannot leave the webhook without a connection.
    pub pg_ingest_connections: u32,
    /// Short on purpose: when PG is down the webhook must answer 503 fast (ADR-001).
    pub pg_acquire_timeout: Duration,

    /// Orphan timeout = heartbeat * missed (ADR-001).
    pub queue_heartbeat: Duration,
    pub queue_missed_heartbeats: usize,
    pub queue_fetch_batch: usize,
    pub queue_max_attempts: usize,
    /// The API also sets the NOTIFY trigger to match at startup.
    pub queue_wakeup: QueueWakeup,
    /// Fallback poll when a wake-up hint is lost or Redis is down.
    pub queue_poll: Duration,
    /// Done jobs older than this are deleted. Must exceed how long any channel may retry a webhook.
    pub jobs_retention: Duration,
    /// Zero = disabled.
    pub jobs_cleanup_interval: Duration,
    pub jobs_cleanup_batch: i64,
    /// Published outbox events older than this are deleted (ADR-008). Zero = never delete.
    pub outbox_retention: Duration,
    pub worker_concurrency: usize,

    /// Micro-batch limits: a batch is written when the first one is reached.
    pub batch_size: usize,
    pub flush_interval: Duration,
    pub batch_max_bytes: usize,

    /// Agent replies (ADR-009).
    pub platform_url: String,
    /// Must stay well below the claim timeout (30 s), or an in-flight request could be claimed again.
    pub platform_timeout: Duration,
    /// Transient errors only; a 4xx fails at once.
    pub outbound_max_attempts: i32,
    pub outbound_batch: i64,
    pub outbound_poll: Duration,

    /// Zalo OAs (ADR-012). A channel with a token is sent through Zalo, the others through `platform_url`.
    pub zalo_api_url: String,
    #[serde(skip)]
    pub zalo_tokens: ChannelTokens,
    /// Requests per OA and minute: 100 ("Tăng trưởng" plan) or 2000 ("Toàn diện").
    pub zalo_rate_per_minute: usize,
    /// `CHANNEL_SECRET_KEY`: seals the credentials of connected pages (ADR-030). Needed once a page is connected
    /// from the app; the same key on the API and the worker.
    #[serde(skip)]
    pub channel_secret_key: Option<SecretKey>,
    /// `ZALO_APP_ID` and `ZALO_OA_SECRET_KEY`: checks the signature of Zalo's webhooks (ADR-030). Not set: the
    /// webhook of Zalo OAs is off (404).
    #[serde(skip)]
    pub zalo_webhook: Option<ZaloWebhook>,
    /// Where Zalo renews access tokens (`POST /v4/oa/access_token`): another host than `zalo_api_url` on Zalo.
    pub zalo_oauth_url: String,
    /// `ZALO_APP_ID` and `ZALO_APP_SECRET`: the worker renews the access tokens of connected Zalo pages (ADR-030).
    /// Not set: they are not renewed, and stop working within about a day.
    #[serde(skip)]
    pub zalo_app: Option<ZaloApp>,
    /// `FB_APP_ID`, `FB_APP_SECRET` and `FB_VERIFY_TOKEN`: the Meta app of Messenger pages (ADR-030). Not set:
    /// the webhook of Facebook pages is off (404).
    #[serde(skip)]
    pub facebook: Option<FacebookApp>,
    /// The Graph API: `https://graph.facebook.com` on Meta, the simulator of `mtm-sim` by default.
    pub facebook_graph_url: String,
    /// Like `v27.0`: Meta keeps a version about two years.
    pub facebook_graph_version: String,

    /// Images (ADR-011) on disk: the API and the worker must use the same directory. Not used with [`S3Settings`].
    pub media_dir: String,
    /// `MEDIA_STORE=s3`: images and files in an S3-compatible bucket (ADR-029) instead of `media_dir`.
    #[serde(skip)]
    pub s3: Option<S3Settings>,
    /// `host` or `host:port` the worker may download inbound images from.
    pub media_allowed_hosts: Vec<String>,
    /// Program that turns voice messages into MP3 (ADR-018).
    pub ffmpeg: String,
}

/// Access token per channel, from `channel=token,channel=token`. Never printed.
#[derive(Clone, Default)]
pub struct ChannelTokens(BTreeMap<String, String>);

impl ChannelTokens {
    fn parse(raw: &str) -> Result<Self> {
        let pairs = raw.split(',').map(str::trim).filter(|s| !s.is_empty());
        let tokens = pairs.map(|pair| match pair.split_once('=') {
            Some((channel, token)) if !channel.trim().is_empty() && !token.trim().is_empty() => {
                Ok((channel.trim().to_string(), token.trim().to_string()))
            }
            _ => bail!("ZALO_ACCESS_TOKENS must be channel=token,channel=token"),
        });
        Ok(Self(tokens.collect::<Result<_>>()?))
    }

    pub fn get(&self, channel: &str) -> Option<&str> {
        self.0.get(channel).map(String::as_str)
    }

    pub fn channels(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }
}

impl fmt::Debug for ChannelTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ChannelTokens").field(&self.channels()).finish()
    }
}

/// A password given apart from its URL (`DATABASE_PASSWORD`, `REDIS_PASSWORD`). Never printed.
#[derive(Clone)]
pub struct Password(String);

impl Password {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(***)")
    }
}

/// What Zalo signs its webhooks with: the app's id and the OA secret key of the app. Never printed.
#[derive(Clone)]
pub struct ZaloWebhook {
    pub app_id: String,
    pub oa_secret_key: String,
}

impl fmt::Debug for ZaloWebhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZaloWebhook")
            .field("app_id", &self.app_id)
            .finish_non_exhaustive()
    }
}

/// What the worker renews Zalo access tokens with: the app's id and its secret key. Never printed.
#[derive(Clone)]
pub struct ZaloApp {
    pub app_id: String,
    pub app_secret: String,
}

impl fmt::Debug for ZaloApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZaloApp")
            .field("app_id", &self.app_id)
            .finish_non_exhaustive()
    }
}

/// The Meta app: Meta signs webhooks with the app secret, and asks for the verify token once, when the webhook is
/// set up. Never printed but the app id.
#[derive(Clone)]
pub struct FacebookApp {
    pub app_id: String,
    pub app_secret: String,
    pub verify_token: String,
}

impl fmt::Debug for FacebookApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FacebookApp")
            .field("app_id", &self.app_id)
            .finish_non_exhaustive()
    }
}

impl FacebookApp {
    fn from_lookup(get: &impl Fn(&str, &str) -> String) -> Result<Option<Self>> {
        let keys = ["FB_APP_ID", "FB_APP_SECRET", "FB_VERIFY_TOKEN"];
        let values: Vec<String> = keys.iter().map(|k| get(k, "").trim().to_string()).collect();
        if values.iter().all(String::is_empty) {
            return Ok(None);
        }
        if let Some(missing) = keys.iter().zip(&values).find(|(_, v)| v.is_empty()) {
            bail!(
                "{} is not set: the Meta app needs FB_APP_ID, FB_APP_SECRET and FB_VERIFY_TOKEN",
                missing.0
            );
        }
        let [app_id, app_secret, verify_token] = values.try_into().expect("three values");
        Ok(Some(Self {
            app_id,
            app_secret,
            verify_token,
        }))
    }
}

/// An S3-compatible bucket: AWS S3, MinIO, Cloudflare R2, or a Vietnamese cloud with an S3 API.
#[derive(Clone)]
pub struct S3Settings {
    /// Empty = AWS. Else like `https://s3.example.vn` or `http://127.0.0.1:59000` (MinIO).
    pub endpoint: Option<String>,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// Put before every object name, like `media/`. Empty = none.
    pub prefix: String,
    /// `bucket.host/key` (AWS) or `host/bucket/key` (MinIO and most others). Default: path style with an endpoint.
    pub virtual_hosted: bool,
}

impl S3Settings {
    fn from_lookup(get: &impl Fn(&str, &str) -> String) -> Result<Option<Self>> {
        match get("MEDIA_STORE", "local").as_str() {
            "local" => return Ok(None),
            "s3" => {}
            other => bail!("MEDIA_STORE='{other}': must be local or s3"),
        }
        let required = |key: &str| {
            let value = get(key, "");
            if value.trim().is_empty() {
                bail!("MEDIA_STORE=s3 needs {key}");
            }
            Ok(value.trim().to_string())
        };
        let endpoint = Some(get("S3_ENDPOINT", "").trim().trim_end_matches('/').to_string()).filter(|e| !e.is_empty());
        if let Some(e) = &endpoint
            && !(e.starts_with("https://") || e.starts_with("http://"))
        {
            bail!("S3_ENDPOINT='{e}' must start with https:// or http://");
        }
        let prefix = get("S3_PREFIX", "").trim().trim_matches('/').to_string();
        let virtual_hosted = match get("S3_VIRTUAL_HOSTED", "").trim() {
            // Empty like unset, as in .env.example.
            "" => endpoint.is_none(),
            "true" | "1" => true,
            "false" | "0" => false,
            other => bail!("S3_VIRTUAL_HOSTED='{other}': must be true or false"),
        };
        Ok(Some(Self {
            region: get("S3_REGION", "us-east-1").trim().to_string(),
            bucket: required("S3_BUCKET")?,
            access_key_id: required("S3_ACCESS_KEY_ID")?,
            secret_access_key: required("S3_SECRET_ACCESS_KEY")?,
            prefix: if prefix.is_empty() {
                prefix
            } else {
                format!("{prefix}/")
            },
            endpoint,
            virtual_hosted,
        }))
    }
}

/// The secret is never printed.
impl fmt::Debug for S3Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Settings")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("virtual_hosted", &self.virtual_hosted)
            .finish_non_exhaustive()
    }
}

fn list(raw: String) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

impl AppConfig {
    pub fn load() -> Result<Self> {
        let _ = dotenvy::dotenv();
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |key: &str, default: &str| lookup(key).unwrap_or_else(|| default.to_string());
        // Taken as it is, spaces included: only an empty one counts as not set.
        let password = |key: &str| lookup(key).filter(|p| !p.is_empty()).map(Password);
        fn num<T: FromStr>(key: &str, raw: String) -> Result<T>
        where
            T::Err: std::error::Error + Send + Sync + 'static,
        {
            raw.parse::<T>()
                .with_context(|| format!("{key}='{raw}' is not a valid number"))
        }

        // Only write-behind remains (ADR-010): fail loudly rather than silently ignore an old setting.
        if let Some(mode) = lookup("PROCESSING_MODE").filter(|m| m != "write-behind") {
            bail!("PROCESSING_MODE='{mode}' is no longer supported: the only mode is write-behind (ADR-010); unset it");
        }

        let production = match get("APP_ENV", "development").as_str() {
            "development" => false,
            "production" => true,
            other => bail!("APP_ENV must be development | production, got '{other}'"),
        };
        let mock_webhooks = match lookup("MOCK_WEBHOOKS").as_deref() {
            None => !production,
            Some("true" | "1") => true,
            Some("false" | "0") => false,
            Some(other) => bail!("MOCK_WEBHOOKS must be true | false, got '{other}'"),
        };

        let app_id = get("ZALO_APP_ID", "").trim().to_string();
        if !app_id.is_empty()
            && get("ZALO_OA_SECRET_KEY", "").trim().is_empty()
            && get("ZALO_APP_SECRET", "").trim().is_empty()
        {
            bail!("ZALO_APP_ID is set without ZALO_OA_SECRET_KEY (webhook) or ZALO_APP_SECRET (token renewal)");
        }
        let cfg = Self {
            production,
            mock_webhooks,
            database_url: get("DATABASE_URL", "postgres://poc:poc@127.0.0.1:55432/mtmpage"),
            database_password: password("DATABASE_PASSWORD"),
            redis_url: get("REDIS_URL", "redis://127.0.0.1:56379"),
            redis_password: password("REDIS_PASSWORD"),
            api_bind: get("API_BIND", "127.0.0.1:3001"),
            mock_channels: list(get("MOCK_CHANNELS", "oa-test-001,oa-test-002,oa-test-003")),
            cookie_secure: matches!(get("COOKIE_SECURE", "false").as_str(), "true" | "1"),
            trusted_proxies: list(get("TRUSTED_PROXIES", ""))
                .iter()
                .map(|s| {
                    s.parse()
                        .with_context(|| format!("TRUSTED_PROXIES: '{s}' is not an IP address"))
                })
                .collect::<Result<_>>()?,
            web_origins: list(get("WEB_ORIGINS", ""))
                .into_iter()
                .map(|s| {
                    let o = s.trim_end_matches('/').to_ascii_lowercase();
                    let ok = o.split_once("://").is_some_and(|(scheme, rest)| {
                        matches!(scheme, "http" | "https") && !rest.is_empty() && !rest.contains('/')
                    });
                    if ok {
                        Ok(o)
                    } else {
                        bail!("WEB_ORIGINS: '{s}' is not like https://chat.example.vn")
                    }
                })
                .collect::<Result<_>>()?,
            pg_max_connections: num("PG_MAX_CONNECTIONS", get("PG_MAX_CONNECTIONS", "20"))?,
            pg_ingest_connections: num("PG_INGEST_CONNECTIONS", get("PG_INGEST_CONNECTIONS", "10"))?,
            pg_acquire_timeout: Duration::from_millis(num(
                "PG_ACQUIRE_TIMEOUT_MS",
                get("PG_ACQUIRE_TIMEOUT_MS", "1000"),
            )?),
            queue_heartbeat: Duration::from_secs(num("QUEUE_HEARTBEAT_SECS", get("QUEUE_HEARTBEAT_SECS", "2"))?),
            queue_missed_heartbeats: num("QUEUE_MISSED_HEARTBEATS", get("QUEUE_MISSED_HEARTBEATS", "5"))?,
            queue_fetch_batch: num("QUEUE_FETCH_BATCH", get("QUEUE_FETCH_BATCH", "100"))?,
            queue_max_attempts: num("QUEUE_MAX_ATTEMPTS", get("QUEUE_MAX_ATTEMPTS", "10"))?,
            queue_wakeup: get("QUEUE_WAKEUP", "redis").parse()?,
            queue_poll: Duration::from_millis(num("QUEUE_POLL_MS", get("QUEUE_POLL_MS", "200"))?),
            jobs_retention: Duration::from_secs(num("JOBS_RETENTION_SECS", get("JOBS_RETENTION_SECS", "172800"))?),
            jobs_cleanup_interval: Duration::from_secs(num(
                "JOBS_CLEANUP_INTERVAL_SECS",
                get("JOBS_CLEANUP_INTERVAL_SECS", "3600"),
            )?),
            jobs_cleanup_batch: num("JOBS_CLEANUP_BATCH", get("JOBS_CLEANUP_BATCH", "5000"))?,
            outbox_retention: Duration::from_secs(num("OUTBOX_RETENTION_SECS", get("OUTBOX_RETENTION_SECS", "86400"))?),
            worker_concurrency: num("WORKER_CONCURRENCY", get("WORKER_CONCURRENCY", "100"))?,
            batch_size: num("BATCH_SIZE", get("BATCH_SIZE", "100"))?,
            flush_interval: Duration::from_millis(num("FLUSH_INTERVAL_MS", get("FLUSH_INTERVAL_MS", "200"))?),
            batch_max_bytes: num("BATCH_MAX_BYTES", get("BATCH_MAX_BYTES", "1048576"))?,
            platform_url: get("PLATFORM_URL", "http://127.0.0.1:3002"),
            platform_timeout: Duration::from_millis(num("PLATFORM_TIMEOUT_MS", get("PLATFORM_TIMEOUT_MS", "5000"))?),
            outbound_max_attempts: num("OUTBOUND_MAX_ATTEMPTS", get("OUTBOUND_MAX_ATTEMPTS", "10"))?,
            outbound_batch: num("OUTBOUND_BATCH", get("OUTBOUND_BATCH", "64"))?,
            outbound_poll: Duration::from_millis(num("OUTBOUND_POLL_MS", get("OUTBOUND_POLL_MS", "200"))?),
            zalo_api_url: get("ZALO_API_URL", "http://127.0.0.1:3002"),
            zalo_tokens: ChannelTokens::parse(&get("ZALO_ACCESS_TOKENS", ""))?,
            zalo_rate_per_minute: num("ZALO_RATE_PER_MINUTE", get("ZALO_RATE_PER_MINUTE", "100"))?,
            channel_secret_key: match get("CHANNEL_SECRET_KEY", "").trim() {
                "" => None,
                raw => Some(SecretKey::from_base64(raw)?),
            },
            zalo_webhook: match (app_id.as_str(), get("ZALO_OA_SECRET_KEY", "").trim()) {
                (_, "") => None,
                ("", _) => bail!("ZALO_OA_SECRET_KEY needs ZALO_APP_ID"),
                (app_id, secret) => Some(ZaloWebhook {
                    app_id: app_id.to_string(),
                    oa_secret_key: secret.to_string(),
                }),
            },
            zalo_oauth_url: get("ZALO_OAUTH_URL", "http://127.0.0.1:3002"),
            zalo_app: match (app_id.as_str(), get("ZALO_APP_SECRET", "").trim()) {
                (_, "") => None,
                ("", _) => bail!("ZALO_APP_SECRET needs ZALO_APP_ID"),
                (app_id, secret) => Some(ZaloApp {
                    app_id: app_id.to_string(),
                    app_secret: secret.to_string(),
                }),
            },
            facebook: FacebookApp::from_lookup(&get)?,
            facebook_graph_url: get("FB_GRAPH_URL", "http://127.0.0.1:3002"),
            facebook_graph_version: match get("FB_GRAPH_VERSION", "v27.0").trim() {
                v if v.strip_prefix('v').is_some_and(|n| {
                    n.split_once('.')
                        .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok())
                }) =>
                {
                    v.to_string()
                }
                other => bail!("FB_GRAPH_VERSION must be like v27.0, got '{other}'"),
            },
            media_dir: get("MEDIA_DIR", "media"),
            s3: S3Settings::from_lookup(&get)?,
            media_allowed_hosts: list(get("MEDIA_ALLOWED_HOSTS", "127.0.0.1:3002")),
            ffmpeg: get("FFMPEG", "ffmpeg"),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<()> {
        if self.queue_poll.is_zero() {
            bail!("QUEUE_POLL_MS must be > 0");
        }
        if self.jobs_cleanup_batch <= 0 {
            bail!("JOBS_CLEANUP_BATCH must be > 0");
        }
        if self.outbound_max_attempts < 1 || self.outbound_batch < 1 || self.outbound_poll.is_zero() {
            bail!("OUTBOUND_MAX_ATTEMPTS, OUTBOUND_BATCH and OUTBOUND_POLL_MS must be > 0");
        }
        if self.zalo_rate_per_minute == 0 {
            bail!("ZALO_RATE_PER_MINUTE must be > 0");
        }
        // A reply is re-claimed after 30 s (database::outbound::CLAIM_TIMEOUT_SECS); a request must end well before.
        if self.platform_timeout.is_zero() || self.platform_timeout > Duration::from_secs(20) {
            bail!("PLATFORM_TIMEOUT_MS must be between 1 and 20000 (the claim timeout is 30 s)");
        }
        // Retention must cover the orphan window in which apalis may still be finishing a job.
        let orphan = self.queue_heartbeat * self.queue_missed_heartbeats as u32;
        if self.jobs_retention < orphan {
            bail!(
                "JOBS_RETENTION_SECS must be >= the orphan timeout ({}s)",
                orphan.as_secs()
            );
        }
        if self.queue_fetch_batch == 0 || self.batch_size == 0 || self.worker_concurrency == 0 {
            bail!("QUEUE_FETCH_BATCH, BATCH_SIZE and WORKER_CONCURRENCY must be > 0");
        }
        // apalis 1.3 queues each job's Lock and Complete events in a channel of QUEUE_FETCH_BATCH * 4 that it
        // drains only between fetches. With more jobs in flight than one fetch it can fill while a fetched batch
        // is still being handed out; then no job starts, the channel is never drained, and the worker hangs
        // (no heartbeat, no ack). Up to QUEUE_FETCH_BATCH in flight it holds at most 3x that.
        if self.worker_concurrency > self.queue_fetch_batch {
            bail!("WORKER_CONCURRENCY must be <= QUEUE_FETCH_BATCH (apalis event channel, see config.rs)");
        }
        if self.mock_webhooks && self.mock_channels.is_empty() {
            bail!("MOCK_CHANNELS must list at least one channel");
        }
        if self.production {
            self.validate_production()?;
        }
        if self.queue_missed_heartbeats < 2 {
            bail!("QUEUE_MISSED_HEARTBEATS must be >= 2 to tolerate one slow heartbeat");
        }
        Ok(())
    }

    /// Each of these is only a warning in development; in production it is a hole, so nothing starts.
    fn validate_production(&self) -> Result<()> {
        let mut wrong = Vec::new();
        if self.mock_webhooks {
            wrong.push("MOCK_WEBHOOKS must be false (the mock webhooks have no signature)");
        }
        if !self.cookie_secure {
            wrong.push("COOKIE_SECURE must be true (serve the web app over https)");
        }
        if self.web_origins.is_empty() {
            wrong.push("WEB_ORIGINS must list where the web app is served from, like https://chat.example.vn");
        }
        if self.web_origins.iter().any(|o| !o.starts_with("https://")) {
            wrong.push("WEB_ORIGINS must all be https://");
        }
        if self.trusted_proxies.is_empty() {
            // Behind nginx and Next every login would come from one unknown address: wrong passwords could only
            // be counted by username, and anyone who knows a username could keep its owner out.
            wrong.push("TRUSTED_PROXIES must list the addresses of nginx and Next (see deploy/README.md)");
        }
        if self.database_url.contains("poc:poc@") {
            wrong.push("DATABASE_URL still has the local test password (poc:poc)");
        }
        if self
            .s3
            .as_ref()
            .is_some_and(|s| s.secret_access_key == "mtm-local-secret")
        {
            wrong.push("S3_SECRET_ACCESS_KEY is still the key of the local MinIO");
        }
        if wrong.is_empty() {
            return Ok(());
        }
        bail!("APP_ENV=production, but:\n- {}", wrong.join("\n- "))
    }

    pub fn database_url_redacted(&self) -> String {
        redact_url(&self.database_url)
    }
}

/// Replace the password part of `scheme://user:password@host` with `***`.
pub fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let Some((creds, host)) = rest.split_once('@') else {
        return url.to_string();
    };
    match creds.split_once(':') {
        Some((user, _)) => format!("{scheme}://{user}:***@{host}"),
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load_without_env() {
        let cfg = AppConfig::from_lookup(|_| None).expect("defaults must be valid");
        assert_eq!(cfg.mock_channels.len(), 3);
        assert_eq!(cfg.pg_acquire_timeout, Duration::from_millis(1000));
        assert_eq!(cfg.api_bind, "127.0.0.1:3001");
    }

    #[test]
    fn removed_modes_are_rejected_with_a_hint() {
        for mode in ["batch", "baseline", "fast"] {
            let err = AppConfig::from_lookup(|k| (k == "PROCESSING_MODE").then(|| mode.to_string())).unwrap_err();
            assert!(err.to_string().contains("ADR-010"), "{mode}: {err}");
        }
    }

    #[test]
    fn write_behind_is_still_accepted() {
        AppConfig::from_lookup(|k| (k == "PROCESSING_MODE").then(|| "write-behind".to_string()))
            .expect("the remaining mode must still load");
    }

    #[test]
    fn rejects_bad_number() {
        let err = AppConfig::from_lookup(|k| (k == "BATCH_SIZE").then(|| "abc".to_string())).unwrap_err();
        assert!(err.to_string().contains("BATCH_SIZE"));
    }

    #[test]
    fn concurrency_above_fetch_batch_is_rejected() {
        let err = AppConfig::from_lookup(|k| (k == "WORKER_CONCURRENCY").then(|| "101".to_string())).unwrap_err();
        assert!(err.to_string().contains("QUEUE_FETCH_BATCH"), "{err}");
    }

    #[test]
    fn zalo_tokens_are_parsed_and_never_printed() {
        let load = |v: &str| AppConfig::from_lookup(|k| (k == "ZALO_ACCESS_TOKENS").then(|| v.to_string()));
        let cfg = load("oa1=abc=, oa2=def").expect("valid");
        assert_eq!(cfg.zalo_tokens.get("oa1"), Some("abc="));
        assert_eq!(cfg.zalo_tokens.get("oa3"), None);
        assert!(!format!("{cfg:?}").contains("def"));
        let err = load("oa1").unwrap_err();
        assert!(err.to_string().contains("ZALO_ACCESS_TOKENS"));
    }

    #[test]
    fn s3_settings_are_checked_and_the_secret_never_printed() {
        let load = |pairs: &[(&str, &str)]| {
            let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            AppConfig::from_lookup(move |k| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()))
        };
        assert!(load(&[]).unwrap().s3.is_none(), "on disk by default");
        let minio = [
            ("MEDIA_STORE", "s3"),
            ("S3_ENDPOINT", "http://127.0.0.1:59000/"),
            ("S3_BUCKET", "mtm-media"),
            ("S3_ACCESS_KEY_ID", "mtm"),
            ("S3_SECRET_ACCESS_KEY", "very-secret-key"),
            ("S3_PREFIX", "/media/"),
        ];
        let cfg = load(&minio).unwrap();
        let s3 = cfg.s3.as_ref().unwrap();
        assert_eq!(s3.endpoint.as_deref(), Some("http://127.0.0.1:59000"));
        assert_eq!(
            (s3.prefix.as_str(), s3.virtual_hosted, s3.region.as_str()),
            ("media/", false, "us-east-1")
        );
        assert!(!format!("{cfg:?}").contains("very-secret-key"));

        let aws = load(&[
            ("MEDIA_STORE", "s3"),
            ("S3_BUCKET", "b"),
            ("S3_ACCESS_KEY_ID", "k"),
            ("S3_SECRET_ACCESS_KEY", "s"),
        ])
        .unwrap();
        assert!(aws.s3.unwrap().virtual_hosted, "AWS: bucket in the host name");

        let without = |key: &str| load(&minio.iter().copied().filter(|(k, _)| *k != key).collect::<Vec<_>>());
        for key in ["S3_BUCKET", "S3_ACCESS_KEY_ID", "S3_SECRET_ACCESS_KEY"] {
            assert!(without(key).unwrap_err().to_string().contains(key), "{key}");
        }
        assert!(load(&[("MEDIA_STORE", "nfs")]).is_err());
        assert!(load(&[minio[0], ("S3_ENDPOINT", "ftp://x"), minio[2], minio[3], minio[4]]).is_err());
    }

    fn load_pairs(pairs: &[(&str, &str)]) -> Result<AppConfig> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        AppConfig::from_lookup(move |k| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()))
    }

    const SAFE_PRODUCTION: [(&str, &str); 5] = [
        ("APP_ENV", "production"),
        ("COOKIE_SECURE", "true"),
        ("WEB_ORIGINS", "https://chat.example.vn"),
        ("DATABASE_URL", "postgres://mtm:a-real-password@db/mtmpage"),
        ("TRUSTED_PROXIES", "172.30.0.10,172.30.0.11"),
    ];

    #[test]
    fn passwords_apart_from_the_urls_take_any_character_and_are_never_printed() {
        let cfg = load_pairs(&[("DATABASE_PASSWORD", "a/b@c:d+e="), ("REDIS_PASSWORD", "x/y@z")]).unwrap();
        assert_eq!(cfg.database_password.as_ref().map(Password::expose), Some("a/b@c:d+e="));
        assert_eq!(cfg.redis_password.as_ref().map(Password::expose), Some("x/y@z"));
        let printed = format!("{cfg:?}");
        assert!(!printed.contains("a/b@c") && !printed.contains("x/y@z"), "{printed}");
        let none = load_pairs(&[("DATABASE_PASSWORD", ""), ("REDIS_PASSWORD", "")]).unwrap();
        assert!(
            none.database_password.is_none() && none.redis_password.is_none(),
            "empty = not set"
        );
    }

    #[test]
    fn the_zalo_app_secret_renews_tokens_and_is_never_printed() {
        assert!(load_pairs(&[]).unwrap().zalo_app.is_none());
        assert!(load_pairs(&[("ZALO_APP_SECRET", "s3cret")]).is_err(), "no app id");
        let cfg = load_pairs(&[("ZALO_APP_ID", "app"), ("ZALO_APP_SECRET", "s3cret")]).unwrap();
        assert!(cfg.zalo_webhook.is_none(), "the webhook has its own key");
        let printed = format!("{:?}", cfg.zalo_app);
        assert!(printed.contains("app") && !printed.contains("s3cret"), "{printed}");
    }

    #[test]
    fn the_meta_app_needs_all_three_values_and_never_prints_its_secrets() {
        let cfg = load_pairs(&[]).unwrap();
        assert!(cfg.facebook.is_none());
        assert_eq!(cfg.facebook_graph_version, "v27.0");
        assert!(load_pairs(&[("FB_APP_ID", "app")]).is_err());
        assert!(load_pairs(&[("FB_APP_ID", "app"), ("FB_APP_SECRET", "s3cret")]).is_err());
        let all = [
            ("FB_APP_ID", "app"),
            ("FB_APP_SECRET", "s3cret"),
            ("FB_VERIFY_TOKEN", "v3rify"),
        ];
        let printed = format!("{:?}", load_pairs(&all).unwrap().facebook);
        assert!(
            printed.contains("app") && !printed.contains("s3cret") && !printed.contains("v3rify"),
            "{printed}"
        );
        assert!(load_pairs(&[("FB_GRAPH_VERSION", "27")]).is_err());
        assert!(load_pairs(&[("FB_GRAPH_VERSION", "v28.0")]).is_ok());
    }

    #[test]
    fn the_zalo_webhook_needs_both_values_and_never_prints_the_secret() {
        assert!(load_pairs(&[]).unwrap().zalo_webhook.is_none());
        assert!(load_pairs(&[("ZALO_APP_ID", "app")]).is_err());
        let cfg = load_pairs(&[("ZALO_APP_ID", "app"), ("ZALO_OA_SECRET_KEY", "s3cret")]).unwrap();
        let printed = format!("{:?}", cfg.zalo_webhook);
        assert!(printed.contains("app") && !printed.contains("s3cret"), "{printed}");
    }

    #[test]
    fn the_mock_webhooks_are_on_in_development_and_off_in_production() {
        let dev = load_pairs(&[]).unwrap();
        assert!(!dev.production && dev.mock_webhooks);
        assert!(!load_pairs(&[("MOCK_WEBHOOKS", "false")]).unwrap().mock_webhooks);

        let prod = load_pairs(&SAFE_PRODUCTION).unwrap();
        assert!(prod.production && !prod.mock_webhooks);

        assert!(
            load_pairs(&[("APP_ENV", "prod")])
                .unwrap_err()
                .to_string()
                .contains("APP_ENV")
        );
        assert!(
            load_pairs(&[("MOCK_WEBHOOKS", "yes")])
                .unwrap_err()
                .to_string()
                .contains("MOCK_WEBHOOKS")
        );
    }

    #[test]
    fn production_does_not_start_with_an_unsafe_setting() {
        let with = |key: &str, value: &str| {
            let mut pairs: Vec<(&str, &str)> = SAFE_PRODUCTION.iter().copied().filter(|(k, _)| *k != key).collect();
            pairs.push((key, value));
            load_pairs(&pairs)
        };
        for (key, value) in [
            ("MOCK_WEBHOOKS", "true"),
            ("COOKIE_SECURE", "false"),
            ("WEB_ORIGINS", ""),
            ("WEB_ORIGINS", "http://chat.example.vn"),
            ("DATABASE_URL", "postgres://poc:poc@127.0.0.1:55432/mtmpage"),
            ("TRUSTED_PROXIES", ""),
        ] {
            let err = with(key, value).unwrap_err().to_string();
            assert!(
                err.contains("APP_ENV=production") && err.contains(key),
                "{key}={value}: {err}"
            );
        }

        let mut local_minio = SAFE_PRODUCTION.to_vec();
        local_minio.extend([
            ("MEDIA_STORE", "s3"),
            ("S3_BUCKET", "b"),
            ("S3_ACCESS_KEY_ID", "mtm-local"),
            ("S3_SECRET_ACCESS_KEY", "mtm-local-secret"),
        ]);
        assert!(
            load_pairs(&local_minio)
                .unwrap_err()
                .to_string()
                .contains("S3_SECRET_ACCESS_KEY")
        );

        // Every problem at once, not one per restart. The mock webhooks are off unless asked for.
        let err = load_pairs(&[("APP_ENV", "production")]).unwrap_err().to_string();
        for key in ["COOKIE_SECURE", "WEB_ORIGINS", "DATABASE_URL", "TRUSTED_PROXIES"] {
            assert!(err.contains(key), "{key}: {err}");
        }
        assert!(!err.contains("MOCK_WEBHOOKS"), "{err}");
    }

    #[test]
    fn redacts_password() {
        assert_eq!(
            redact_url("postgres://poc:secret@127.0.0.1:55432/db"),
            "postgres://poc:***@127.0.0.1:55432/db"
        );
        assert_eq!(redact_url("redis://127.0.0.1:6379"), "redis://127.0.0.1:6379");
    }
}
