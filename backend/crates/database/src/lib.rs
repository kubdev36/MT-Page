//! Runtime `sqlx::query(...)` with bound parameters: no database needed at compile time.

/// Columns of [`rows::MessageRow`] over `messages m`; a macro so `concat!` keeps queries `&'static str` (sqlx 0.9).
macro_rules! message_columns {
    () => {
        "m.id, m.channel_id, m.conversation_id,
         (SELECT c.external_conversation_id FROM conversations c WHERE c.id = m.conversation_id) AS external_conversation_id,
         m.external_message_id, m.sender_id, m.direction, m.content, m.sent_at, m.received_at,
         m.persisted_at, m.trace_id, m.delivery_status, m.delivery_attempts, m.delivery_version,
         m.delivery_error, m.delivered_at, m.provider_message_id"
    };
}

pub mod errors;
pub mod ingest;
pub mod ingest_batch;
pub mod outbound;
pub mod outbox;
pub mod read;
mod rows;

use std::time::Duration;

use anyhow::{Context, Result};
use common::AppConfig;
use sqlx::{PgPool, postgres::PgPoolOptions};

/// History in `public._sqlx_migrations`; Apalis keeps its own in `apalis._sqlx_migrations`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Lazy so a process can start (and report "not ready") while PG is down.
pub fn connect_lazy(cfg: &AppConfig) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(cfg.pg_max_connections)
        .acquire_timeout(cfg.pg_acquire_timeout)
        .connect_lazy(&cfg.database_url)
        .with_context(|| format!("invalid DATABASE_URL {}", cfg.database_url_redacted()))
}

/// Fails fast if PG is unreachable (used by `migrate`).
pub async fn connect(cfg: &AppConfig) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(cfg.pg_max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&cfg.database_url)
        .await
        .with_context(|| format!("cannot connect to {}", cfg.database_url_redacted()))
}

/// Two concurrent runs deadlock on a `CREATE INDEX CONCURRENTLY` migration: it waits for every open
/// transaction, including the other runner waiting on sqlx's migration lock. Runs are serialized within
/// a process (parallel tests); never start two `mtm-api migrate` at once either.
static MIGRATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn run_migrations(pool: &PgPool) -> Result<()> {
    let _guard = MIGRATE_LOCK.lock().await;
    MIGRATOR.run(pool).await.context("business migrations failed")?;
    tracing::info!(stage = "migrate", "business migrations applied");
    Ok(())
}

pub async fn ping(pool: &PgPool, timeout: Duration) -> Result<()> {
    tokio::time::timeout(timeout, sqlx::query("SELECT 1").execute(pool))
        .await
        .context("postgres ping timed out")?
        .context("postgres ping failed")?;
    Ok(())
}

pub async fn table_exists(pool: &PgPool, qualified_name: &str) -> Result<bool> {
    let found: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
        .bind(qualified_name)
        .fetch_one(pool)
        .await?;
    Ok(found.is_some())
}
