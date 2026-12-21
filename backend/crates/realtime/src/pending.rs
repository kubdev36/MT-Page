//! Write-behind pending cache (ADR-004). The `mtm:done:<key>` tombstone stops a late `add` from resurrecting
//! a committed message; leftovers are dropped by the read merge. Short timeouts: Redis trouble never blocks
//! a webhook or a commit, the outbox path still delivers.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use contracts::{DONE_KEY_PREFIX, DONE_TTL_SECS, MessageDto, PENDING_HASH, REALTIME_CHANNEL};
use redis::aio::ConnectionManager;

/// Writes sit on the webhook path, so they give up fast. Reads (HVALS of the whole hash) get longer.
const OP_TIMEOUT: Duration = Duration::from_millis(300);
const READ_TIMEOUT: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
/// Circuit breaker: when Redis is down, webhooks must not queue up behind reconnect attempts.
const COOLDOWN: Duration = Duration::from_secs(1);
/// One slow reply under load is not an outage: trip only after this many failures in a row.
const TRIP_AFTER: u32 = 3;
/// Reads share one HVALS result, and one check of it against PG, for this long. What this process adds or
/// removes is applied to it as it happens; another process's adds show up within this delay, and a message the
/// worker commits meanwhile may still be served as pending for at most this long (merges dedupe by key).
const SNAPSHOT_TTL: Duration = Duration::from_millis(200);

const ADD_SCRIPT: &str = r"
if redis.call('EXISTS', KEYS[2]) == 1 then return 0 end
if redis.call('HSETNX', KEYS[1], ARGV[1], ARGV[2]) == 0 then return 0 end
redis.call('PUBLISH', ARGV[3], ARGV[4])
return 1
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingAdd {
    Added,
    /// Duplicate, or already committed (tombstone): nothing done.
    Skipped,
}

struct Snapshot {
    taken: Instant,
    generation: u64,
    /// Checked against PG and the stored entries dropped. Entries added later keep it true: the tombstone
    /// stops a committed message from being added again, so a new entry is never already stored.
    verified: bool,
    all: Vec<MessageDto>,
}

/// Every pending message, all channels, from a snapshot at most `SNAPSHOT_TTL` old.
pub struct PendingView {
    pub messages: Vec<MessageDto>,
    /// Pass back to `verified` after checking the messages against PG.
    pub generation: u64,
    /// Already checked against PG by an earlier reader: no need to check again.
    pub verified: bool,
}

pub struct PendingStore {
    client: redis::Client,
    /// std Mutex: never held across an await.
    conn: Mutex<Option<ConnectionManager>>,
    /// Only one task tries to (re)connect; the others fail fast meanwhile.
    connecting: AtomicBool,
    down_until: Mutex<Option<Instant>>,
    failures: AtomicU32,
    snapshot: Mutex<Option<Snapshot>>,
    generation: AtomicU64,
    /// Single flight: one HVALS at a time; the other readers wait and reuse its result.
    refreshing: tokio::sync::Mutex<()>,
    add_script: redis::Script,
}

impl PendingStore {
    pub fn new(client: redis::Client) -> Self {
        Self {
            client,
            conn: Mutex::new(None),
            connecting: AtomicBool::new(false),
            down_until: Mutex::new(None),
            failures: AtomicU32::new(0),
            snapshot: Mutex::new(None),
            generation: AtomicU64::new(0),
            refreshing: tokio::sync::Mutex::new(()),
            add_script: redis::Script::new(ADD_SCRIPT),
        }
    }

    async fn conn(&self) -> Result<ConnectionManager, String> {
        if let Some(c) = self.conn.lock().expect("lock").clone() {
            return Ok(c);
        }
        if self
            .down_until
            .lock()
            .expect("lock")
            .is_some_and(|t| Instant::now() < t)
        {
            return Err("redis unavailable (cooling down)".to_string());
        }
        if self.connecting.swap(true, Ordering::AcqRel) {
            return Err("redis reconnecting".to_string());
        }
        let result = tokio::time::timeout(CONNECT_TIMEOUT, ConnectionManager::new(self.client.clone())).await;
        self.connecting.store(false, Ordering::Release);
        match result {
            Ok(Ok(c)) => {
                *self.conn.lock().expect("lock") = Some(c.clone());
                Ok(c)
            }
            Ok(Err(e)) => {
                self.mark_down();
                Err(format!("redis connect: {e}"))
            }
            Err(_) => {
                self.mark_down();
                Err("redis connect timeout".to_string())
            }
        }
    }

    fn mark_down(&self) {
        *self.conn.lock().expect("lock") = None;
        *self.down_until.lock().expect("lock") = Some(Instant::now() + COOLDOWN);
    }

    fn failed(&self, error: String) -> String {
        if self.failures.fetch_add(1, Ordering::AcqRel) + 1 >= TRIP_AFTER {
            self.failures.store(0, Ordering::Release);
            self.mark_down();
        }
        error
    }

    async fn run<T, F>(&self, limit: Duration, f: impl FnOnce(ConnectionManager) -> F) -> Result<T, String>
    where
        F: std::future::Future<Output = redis::RedisResult<T>>,
    {
        let conn = self.conn().await?;
        match common::timing::redis(tokio::time::timeout(limit, f(conn))).await {
            Ok(Ok(v)) => {
                self.failures.store(0, Ordering::Release);
                Ok(v)
            }
            Ok(Err(e)) => Err(self.failed(e.to_string())),
            Err(_) => Err(self.failed("redis timeout".to_string())),
        }
    }

    /// Stores and publishes atomically (Lua); no-op if the tombstone exists or the key is already pending.
    pub async fn add(&self, message: &MessageDto, event_json: &str) -> Result<PendingAdd, String> {
        let entry = serde_json::to_string(message).map_err(|e| e.to_string())?;
        let done_key = format!("{DONE_KEY_PREFIX}{}", message.message_key);
        let key = message.message_key.clone();
        let added: i64 = self
            .run(OP_TIMEOUT, |mut c| async move {
                self.add_script
                    .key(PENDING_HASH)
                    .key(done_key)
                    .arg(key)
                    .arg(entry)
                    .arg(REALTIME_CHANNEL)
                    .arg(event_json)
                    .invoke_async(&mut c)
                    .await
            })
            .await?;
        if added != 1 {
            return Ok(PendingAdd::Skipped);
        }
        if let Some(s) = self.snapshot.lock().expect("lock").as_mut() {
            s.all.push(message.clone());
        }
        Ok(PendingAdd::Added)
    }

    /// Tombstone before HDEL, in one MULTI, so no `add` can slip in between.
    pub async fn complete(&self, message_keys: &[String]) -> Result<(), String> {
        if message_keys.is_empty() {
            return Ok(());
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        for k in message_keys {
            pipe.cmd("SET")
                .arg(format!("{DONE_KEY_PREFIX}{k}"))
                .arg(1)
                .arg("EX")
                .arg(DONE_TTL_SECS)
                .ignore();
        }
        pipe.cmd("HDEL").arg(PENDING_HASH).arg(message_keys).ignore();
        self.run(OP_TIMEOUT, |mut c| async move { pipe.query_async::<()>(&mut c).await })
            .await?;
        self.forget(message_keys);
        Ok(())
    }

    pub async fn list(&self) -> Result<PendingView, String> {
        if let Some(view) = self.cached() {
            return Ok(view);
        }
        let _flight = self.refreshing.lock().await;
        // Another reader may have refreshed it while this one waited.
        if let Some(view) = self.cached() {
            return Ok(view);
        }
        let values: Vec<String> = self
            .run(READ_TIMEOUT, |mut c| async move {
                redis::cmd("HVALS").arg(PENDING_HASH).query_async(&mut c).await
            })
            .await?;
        let all: Vec<MessageDto> = values.iter().filter_map(|v| serde_json::from_str(v).ok()).collect();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let view = PendingView {
            messages: all.clone(),
            generation,
            verified: false,
        };
        *self.snapshot.lock().expect("lock") = Some(Snapshot {
            taken: Instant::now(),
            generation,
            verified: false,
            all,
        });
        Ok(view)
    }

    /// The reader checked snapshot `generation` against PG and found `stored` already persisted:
    /// they leave the snapshot, and readers until it expires skip the check.
    pub fn verified(&self, generation: u64, stored: &[String]) {
        if let Some(s) = self
            .snapshot
            .lock()
            .expect("lock")
            .as_mut()
            .filter(|s| s.generation == generation)
        {
            s.all.retain(|m| !stored.contains(&m.message_key));
            s.verified = true;
        }
    }

    /// Stale entries (already in PG) found by the read merge.
    pub async fn remove(&self, message_keys: &[String]) -> Result<(), String> {
        if message_keys.is_empty() {
            return Ok(());
        }
        self.forget(message_keys);
        self.run(OP_TIMEOUT, |mut c| async move {
            redis::cmd("HDEL")
                .arg(PENDING_HASH)
                .arg(message_keys)
                .query_async::<()>(&mut c)
                .await
        })
        .await
    }

    fn cached(&self) -> Option<PendingView> {
        match self.snapshot.lock().expect("lock").as_ref() {
            Some(s) if s.taken.elapsed() < SNAPSHOT_TTL => Some(PendingView {
                messages: s.all.clone(),
                generation: s.generation,
                verified: s.verified,
            }),
            _ => None,
        }
    }

    fn forget(&self, message_keys: &[String]) {
        if let Some(s) = self.snapshot.lock().expect("lock").as_mut() {
            s.all.retain(|m| !message_keys.contains(&m.message_key));
        }
    }
}
