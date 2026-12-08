//! PostgreSQL access: pool, business migrations, health check.
//! Queries use runtime `sqlx::query(...)` with bound parameters (no compile-time DB needed).

pub mod errors;
pub mod ingest;
pub mod ingest_batch;
pub mod outbox;
pub mod read;
mod rows;

use std::time::Duration;

use anyhow::{Context, Result};
use common::AppConfig;
use sqlx::{PgPool, postgres::PgPoolOptions};

/// Business schema migrations, embedded at compile time from `backend/migrations`.
/// History table: `public._sqlx_migrations` (Apalis keeps its own in `apalis._sqlx_migrations`).
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Create the pool. `connect_lazy` so a process can start (and report "not ready") while PG is down.
pub fn connect_lazy(cfg: &AppConfig) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(cfg.pg_max_connections)
        .acquire_timeout(cfg.pg_acquire_timeout)
        .connect_lazy(&cfg.database_url)
        .with_context(|| format!("invalid DATABASE_URL {}", cfg.database_url_redacted()))
}

/// Create the pool and fail fast if PG is unreachable (used by `migrate`).
pub async fn connect(cfg: &AppConfig) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(cfg.pg_max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&cfg.database_url)
        .await
        .with_context(|| format!("cannot connect to {}", cfg.database_url_redacted()))
}

pub async fn run_migrations(pool: &PgPool) -> Result<()> {
    MIGRATOR.run(pool).await.context("business migrations failed")?;
    tracing::info!(stage = "migrate", "business migrations applied");
    Ok(())
}

/// `SELECT 1` with a timeout. Err = PG not usable right now.
pub async fn ping(pool: &PgPool, timeout: Duration) -> Result<()> {
    tokio::time::timeout(timeout, sqlx::query("SELECT 1").execute(pool))
        .await
        .context("postgres ping timed out")?
        .context("postgres ping failed")?;
    Ok(())
}

/// True if a table exists (e.g. `apalis.jobs` to know queue migrations ran).
pub async fn table_exists(pool: &PgPool, qualified_name: &str) -> Result<bool> {
    let found: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
        .bind(qualified_name)
        .fetch_one(pool)
        .await?;
    Ok(found.is_some())
}
