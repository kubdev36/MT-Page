//! Write-behind pending cache (ADR-004). The `mtm:done:<key>` tombstone stops a late `add` from resurrecting
//! a committed message; leftovers are dropped by the read merge. Short timeouts: Redis trouble never blocks
//! a webhook or a commit, the outbox path still delivers.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use contracts::{DONE_KEY_PREFIX, DONE_TTL_SECS, MessageDto, PENDING_HASH, REALTIME_CHANNEL};
use redis::aio::ConnectionManager;

const OP_TIMEOUT: Duration = Duration::from_millis(300);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
/// Circuit breaker: when Redis is down, webhooks must not queue up behind reconnect attempts.
const COOLDOWN: Duration = Duration::from_secs(1);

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

pub struct PendingStore {
    client: redis::Client,
    /// std Mutex: never held across an await.
    conn: Mutex<Option<ConnectionManager>>,
    /// Only one task tries to (re)connect; the others fail fast meanwhile.
    connecting: AtomicBool,
    down_until: Mutex<Option<Instant>>,
    add_script: redis::Script,
}

impl PendingStore {
    pub fn new(client: redis::Client) -> Self {
        Self {
            client,
            conn: Mutex::new(None),
            connecting: AtomicBool::new(false),
            down_until: Mutex::new(None),
            add_script: redis::Script::new(ADD_SCRIPT),
        }
    }

    async fn conn(&self) -> Result<ConnectionManager, String> {
        if let Some(c) = self.conn.lock().expect("lock").clone() {
            return Ok(c);
        }
        if self.down_until.lock().expect("lock").is_some_and(|t| Instant::now() < t) {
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

    async fn run<T, F>(&self, f: impl FnOnce(ConnectionManager) -> F) -> Result<T, String>
    where
        F: std::future::Future<Output = redis::RedisResult<T>>,
    {
        let conn = self.conn().await?;
        match tokio::time::timeout(OP_TIMEOUT, f(conn)).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                self.mark_down();
                Err(e.to_string())
            }
            Err(_) => {
                self.mark_down();
                Err("redis timeout".to_string())
            }
        }
    }

    /// Stores and publishes atomically (Lua); no-op if the tombstone exists or the key is already pending.
    pub async fn add(&self, message: &MessageDto, event_json: &str) -> Result<PendingAdd, String> {
        let entry = serde_json::to_string(message).map_err(|e| e.to_string())?;
        let done_key = format!("{DONE_KEY_PREFIX}{}", message.message_key);
        let key = message.message_key.clone();
        let added: i64 = self
            .run(|mut c| async move {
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
        Ok(if added == 1 { PendingAdd::Added } else { PendingAdd::Skipped })
    }

    /// Tombstone before HDEL, in one MULTI, so no `add` can slip in between.
    pub async fn complete(&self, message_keys: &[String]) -> Result<(), String> {
        if message_keys.is_empty() {
            return Ok(());
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        for k in message_keys {
            pipe.cmd("SET").arg(format!("{DONE_KEY_PREFIX}{k}")).arg(1).arg("EX").arg(DONE_TTL_SECS).ignore();
        }
        pipe.cmd("HDEL").arg(PENDING_HASH).arg(message_keys).ignore();
        self.run(|mut c| async move { pipe.query_async::<()>(&mut c).await }).await
    }

    pub async fn list(&self, channels: &[String]) -> Result<Vec<MessageDto>, String> {
        let values: Vec<String> = self.run(|mut c| async move { redis::cmd("HVALS").arg(PENDING_HASH).query_async(&mut c).await }).await?;
        Ok(values
            .iter()
            .filter_map(|v| serde_json::from_str::<MessageDto>(v).ok())
            .filter(|m| channels.iter().any(|c| c == &m.channel_id))
            .collect())
    }

    /// Stale entries (already in PG) found by the read merge.
    pub async fn remove(&self, message_keys: &[String]) -> Result<(), String> {
        if message_keys.is_empty() {
            return Ok(());
        }
        self.run(|mut c| async move { redis::cmd("HDEL").arg(PENDING_HASH).arg(message_keys).query_async::<()>(&mut c).await })
            .await
    }
}
