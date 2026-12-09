//! Configuration from environment variables (optionally a `.env` file).
//! Every value has a local default so `cargo run` works right after `docker compose up`.

use std::{fmt, str::FromStr, time::Duration};

use anyhow::{Context, Result, bail};
use serde::Serialize;

/// How messages reach PostgreSQL and the UI (Engineering Brief section 5).
/// Mode A (one transaction per message) was removed after the POC comparison (ADR-007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProcessingMode {
    /// B: micro-batch + bulk insert; the UI shows a message after its commit.
    Batch,
    /// C: realtime via Redis first, batch write to PG in parallel.
    WriteBehind,
}

impl FromStr for ProcessingMode {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "baseline" => bail!("PROCESSING_MODE=baseline (mode A) was removed, use write-behind or batch (ADR-007)"),
            "batch" => Ok(Self::Batch),
            "write-behind" => Ok(Self::WriteBehind),
            other => bail!("PROCESSING_MODE must be write-behind | batch, got '{other}'"),
        }
    }
}

impl fmt::Display for ProcessingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Batch => "batch",
            Self::WriteBehind => "write-behind",
        })
    }
}

/// How a worker learns that a new job was enqueued (benchmark-results section 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueueWakeup {
    /// API publishes a hint on Redis after the enqueue commit; the apalis NOTIFY trigger is disabled.
    /// Removes the global NOTIFY lock every webhook commit had to take.
    Redis,
    /// Apalis default: a per-row trigger on `apalis.jobs` calls NOTIFY (global lock at commit).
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
    pub redis_url: String,
    pub api_bind: String,
    pub processing_mode: ProcessingMode,
    /// Channels the mock webhook accepts and the UI may subscribe to (channel scope).
    pub mock_channels: Vec<String>,

    /// Max PG connections per process.
    pub pg_max_connections: u32,
    /// How long a request waits for a free PG connection before failing.
    /// Short on purpose: when PG is down the webhook must answer 503 fast (ADR-001 rule 7).
    pub pg_acquire_timeout: Duration,

    /// Apalis worker heartbeat; orphan timeout = heartbeat * missed (ADR-001 rule 6).
    pub queue_heartbeat: Duration,
    pub queue_missed_heartbeats: usize,
    /// How many jobs one fetch claims.
    pub queue_fetch_batch: usize,
    pub queue_max_attempts: usize,
    /// Wake-up path for workers; the API also sets the NOTIFY trigger to match at startup.
    pub queue_wakeup: QueueWakeup,
    /// Workers fetch at least this often even without a wake-up (lost hint, Redis down).
    pub queue_poll: Duration,
    /// Cleanup of `apalis.jobs` (apalis never deletes finished jobs; a day of load = 400k rows, slower ingest).
    /// Done jobs older than this are deleted. Must exceed how long any channel may retry a webhook.
    pub jobs_retention: Duration,
    /// How often the worker runs the cleanup. Zero = disabled.
    pub jobs_cleanup_interval: Duration,
    /// Rows per DELETE (short transactions, no long lock on the queue table).
    pub jobs_cleanup_batch: i64,
    /// Published outbox events older than this are deleted by the same cleanup round (ADR-008).
    /// Nothing reads a published event again (the UI reloads over REST), so this only bounds how
    /// far back the delivery log can be inspected. Zero = never delete.
    pub outbox_retention: Duration,
    /// Max jobs in flight in one worker process.
    pub worker_concurrency: usize,

    /// Micro-batch limits (mode B/C).
    pub batch_size: usize,
    pub flush_interval: Duration,
    pub batch_max_bytes: usize,

    /// Agent replies (ADR-009). Base URL of the platform send API (mock: `mtm-sim platform`).
    pub platform_url: String,
    /// Timeout of one send request. Must stay well below the claim timeout (30 s), otherwise a slow
    /// request could be claimed again while still in flight.
    pub platform_timeout: Duration,
    /// Send attempts before a reply is marked failed (transient errors only; a 4xx fails at once).
    pub outbound_max_attempts: i32,
    /// Replies claimed and sent concurrently per round (at most one per conversation).
    pub outbound_batch: i64,
    /// The sender looks for due replies at least this often (the API also wakes it over Redis).
    pub outbound_poll: Duration,
}

impl AppConfig {
    /// Load `.env` if present, then read the environment.
    pub fn load() -> Result<Self> {
        let _ = dotenvy::dotenv();
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Testable core: `lookup` returns the raw value of a variable.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let get = |key: &str, default: &str| lookup(key).unwrap_or_else(|| default.to_string());
        fn num<T: FromStr>(key: &str, raw: String) -> Result<T>
        where
            T::Err: std::error::Error + Send + Sync + 'static,
        {
            raw.parse::<T>().with_context(|| format!("{key}='{raw}' is not a valid number"))
        }

        let cfg = Self {
            database_url: get("DATABASE_URL", "postgres://poc:poc@127.0.0.1:55432/mtmpage"),
            redis_url: get("REDIS_URL", "redis://127.0.0.1:56379"),
            api_bind: get("API_BIND", "127.0.0.1:3001"),
            // C: B persistence + early display from the Redis pending cache (ADR-007).
            processing_mode: get("PROCESSING_MODE", "write-behind").parse()?,
            mock_channels: get("MOCK_CHANNELS", "oa-test-001,oa-test-002,oa-test-003")
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            pg_max_connections: num("PG_MAX_CONNECTIONS", get("PG_MAX_CONNECTIONS", "20"))?,
            pg_acquire_timeout: Duration::from_millis(num(
                "PG_ACQUIRE_TIMEOUT_MS",
                get("PG_ACQUIRE_TIMEOUT_MS", "1000"),
            )?),
            queue_heartbeat: Duration::from_secs(num(
                "QUEUE_HEARTBEAT_SECS",
                get("QUEUE_HEARTBEAT_SECS", "2"),
            )?),
            queue_missed_heartbeats: num(
                "QUEUE_MISSED_HEARTBEATS",
                get("QUEUE_MISSED_HEARTBEATS", "5"),
            )?,
            queue_fetch_batch: num("QUEUE_FETCH_BATCH", get("QUEUE_FETCH_BATCH", "100"))?,
            queue_max_attempts: num("QUEUE_MAX_ATTEMPTS", get("QUEUE_MAX_ATTEMPTS", "10"))?,
            queue_wakeup: get("QUEUE_WAKEUP", "redis").parse()?,
            queue_poll: Duration::from_millis(num("QUEUE_POLL_MS", get("QUEUE_POLL_MS", "200"))?),
            // 7 days.
            jobs_retention: Duration::from_secs(num("JOBS_RETENTION_SECS", get("JOBS_RETENTION_SECS", "604800"))?),
            jobs_cleanup_interval: Duration::from_secs(num(
                "JOBS_CLEANUP_INTERVAL_SECS",
                get("JOBS_CLEANUP_INTERVAL_SECS", "3600"),
            )?),
            jobs_cleanup_batch: num("JOBS_CLEANUP_BATCH", get("JOBS_CLEANUP_BATCH", "5000"))?,
            // 7 days.
            outbox_retention: Duration::from_secs(num(
                "OUTBOX_RETENTION_SECS",
                get("OUTBOX_RETENTION_SECS", "604800"),
            )?),
            worker_concurrency: num("WORKER_CONCURRENCY", get("WORKER_CONCURRENCY", "200"))?,
            batch_size: num("BATCH_SIZE", get("BATCH_SIZE", "100"))?,
            flush_interval: Duration::from_millis(num(
                "FLUSH_INTERVAL_MS",
                get("FLUSH_INTERVAL_MS", "200"),
            )?),
            batch_max_bytes: num("BATCH_MAX_BYTES", get("BATCH_MAX_BYTES", "1048576"))?,
            platform_url: get("PLATFORM_URL", "http://127.0.0.1:3002"),
            platform_timeout: Duration::from_millis(num(
                "PLATFORM_TIMEOUT_MS",
                get("PLATFORM_TIMEOUT_MS", "5000"),
            )?),
            outbound_max_attempts: num("OUTBOUND_MAX_ATTEMPTS", get("OUTBOUND_MAX_ATTEMPTS", "10"))?,
            outbound_batch: num("OUTBOUND_BATCH", get("OUTBOUND_BATCH", "64"))?,
            outbound_poll: Duration::from_millis(num("OUTBOUND_POLL_MS", get("OUTBOUND_POLL_MS", "200"))?),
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
        // The sender claims a reply again after 30 s without a result (database::outbound::CLAIM_TIMEOUT_SECS):
        // one request must always end well before that.
        if self.platform_timeout.is_zero() || self.platform_timeout > Duration::from_secs(20) {
            bail!("PLATFORM_TIMEOUT_MS must be between 1 and 20000 (the claim timeout is 30 s)");
        }
        // Keep a Done job at least as long as the orphan timeout, so retention can never be shorter
        // than the window in which apalis may still be finishing it.
        let orphan = self.queue_heartbeat * self.queue_missed_heartbeats as u32;
        if self.jobs_retention < orphan {
            bail!("JOBS_RETENTION_SECS must be >= the orphan timeout ({}s)", orphan.as_secs());
        }
        if self.queue_fetch_batch == 0 || self.batch_size == 0 || self.worker_concurrency == 0 {
            bail!("QUEUE_FETCH_BATCH, BATCH_SIZE and WORKER_CONCURRENCY must be > 0");
        }
        if self.mock_channels.is_empty() {
            bail!("MOCK_CHANNELS must list at least one channel");
        }
        if self.queue_missed_heartbeats < 2 {
            bail!("QUEUE_MISSED_HEARTBEATS must be >= 2 to tolerate one slow heartbeat");
        }
        Ok(())
    }

    /// Database URL with the password hidden, safe to log.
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
        assert_eq!(cfg.processing_mode, ProcessingMode::WriteBehind);
        assert_eq!(cfg.mock_channels.len(), 3);
        assert_eq!(cfg.pg_acquire_timeout, Duration::from_millis(1000));
        assert_eq!(cfg.api_bind, "127.0.0.1:3001");
    }

    #[test]
    fn rejects_unknown_mode() {
        let err = AppConfig::from_lookup(|k| (k == "PROCESSING_MODE").then(|| "fast".to_string()))
            .unwrap_err();
        assert!(err.to_string().contains("PROCESSING_MODE"));
    }

    #[test]
    fn removed_mode_a_is_rejected_with_a_hint() {
        let err = AppConfig::from_lookup(|k| (k == "PROCESSING_MODE").then(|| "baseline".to_string()))
            .unwrap_err();
        assert!(err.to_string().contains("ADR-007"));
    }

    #[test]
    fn rejects_bad_number() {
        let err = AppConfig::from_lookup(|k| (k == "BATCH_SIZE").then(|| "abc".to_string()))
            .unwrap_err();
        assert!(err.to_string().contains("BATCH_SIZE"));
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
