//! SQL is checked at compile time by the `sqlx::query*!` macros, against the schema cached in `backend/.sqlx`
//! (`SQLX_OFFLINE=true` in `backend/.cargo/config.toml`). After changing a query or a migration, rerun
//! `cargo sqlx prepare` (README, "Kiểm tra SQL lúc build").

/// `query_as!` into [`rows::MessageRow`]: `$head` + the message columns over `messages m` + `$tail`.
/// A macro because query macros accept only string literals joined by `+`, not `concat!`.
macro_rules! query_messages {
    ($head:literal, $tail:literal $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            $crate::rows::MessageRow,
            $head
                + r#"m.id, m.channel_id, m.conversation_id,
                   (SELECT c.external_conversation_id FROM conversations c WHERE c.id = m.conversation_id)
                       AS "external_conversation_id!",
                   m.external_message_id, m.sender_id, m.staff_id, m.direction, m.content,
                   m.attachments AS "attachments: sqlx::types::Json<Vec<contracts::AttachmentDto>>",
                   message_quote(m.conversation_id, m.quoted_id) AS "quote?: sqlx::types::Json<contracts::Quote>",
                   m.sent_at, m.received_at,
                   m.persisted_at, m.trace_id, m.delivery_status, m.delivery_attempts, m.delivery_version,
                   m.delivery_error, m.delivery_dismissed, m.delivered_at, m.provider_message_id,
                   CASE WHEN m.delivery_status = 'sent'
                        THEN message_receipts_of(m.channel_id, m.provider_message_id, m.provider_part_ids)
                   END AS "receipts?: sqlx::types::Json<contracts::Receipts>""#
                + $tail
            $(, $arg)*
        )
    };
}

/// `query_as!` into [`rows::ConversationRow`]: the conversation SELECT + `$tail`.
/// sqlx infers nullability from the query plan, which changes with the data, so every column is forced:
/// `!` never NULL, `?` may be NULL.
macro_rules! select_conversations {
    ($tail:literal $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            $crate::rows::ConversationRow,
            r#"SELECT c.id AS "id!", c.channel_id AS "channel_id!",
                    c.external_conversation_id AS "external_conversation_id!",
                    cu.external_customer_id AS "external_customer_id!",
                    c.last_message_at AS "last_message_at?", c.last_message_external_id AS "last_message_external_id?",
                    message_preview(m.content, m.attachments) AS "last_message_preview?",
                    c.unread_count AS "unread_count!", c.updated_at AS "updated_at!",
                    c.label_ids AS "label_ids!", c.labels_version AS "labels_version!",
                    c.assignee_id AS "assignee_id?", c.team_id AS "team_id?", c.assignment_version AS "assignment_version!",
                    COALESCE(m.direction = 'outbound', false) AS "last_message_outbound!", c.last_staff_id AS "last_staff_id?",
                    cu.name AS "customer_name?", cu.phone AS "customer_phone?"
             FROM conversations c
             JOIN customers cu ON cu.id = c.customer_id
             LEFT JOIN messages m ON m.id = c.last_message_id"#
                + $tail
            $(, $arg)*
        )
    };
}

/// `query_as!` into [`rows::ConversationRow`]: `$head` (an `UPDATE conversations c ...`) + `RETURNING` the row.
macro_rules! update_conversations {
    ($head:literal $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            $crate::rows::ConversationRow,
            $head
                + r#" RETURNING c.id, c.channel_id, c.external_conversation_id,
                     (SELECT external_customer_id FROM customers WHERE id = c.customer_id) AS "external_customer_id!",
                     c.last_message_at, c.last_message_external_id,
                     (SELECT message_preview(content, attachments) FROM messages WHERE id = c.last_message_id) AS last_message_preview,
                     c.unread_count, c.updated_at, c.label_ids, c.labels_version,
                     c.assignee_id, c.team_id, c.assignment_version,
                     COALESCE((SELECT direction = 'outbound' FROM messages WHERE id = c.last_message_id), false) AS "last_message_outbound!",
                     c.last_staff_id,
                     (SELECT name FROM customers WHERE id = c.customer_id) AS "customer_name?",
                     (SELECT phone FROM customers WHERE id = c.customer_id) AS "customer_phone?""#
            $(, $arg)*
        )
    };
}

pub mod appointments;
pub mod assignment;
pub mod contacts;
pub mod errors;
pub mod ingest;
pub mod ingest_batch;
pub mod label_report;
pub mod labels;
pub mod login_history;
pub mod marks;
pub mod media;
pub mod notes;
pub mod operations;
pub mod outbound;
pub mod outbox;
pub mod pages;
pub mod permission_groups;
pub mod quick_messages;
pub mod read;
pub mod receipts;
mod rows;
pub mod search;
pub mod shifts;
pub mod shop_review;
pub mod staff;
pub mod staff_report;
pub mod testing;

use std::{str::FromStr, time::Duration};

use anyhow::{Context, Result};
use common::AppConfig;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

/// History in `public._sqlx_migrations`; Apalis keeps its own in `apalis._sqlx_migrations`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Lazy so a process can start (and report "not ready") while PG is down.
pub fn connect_lazy(cfg: &AppConfig) -> Result<PgPool> {
    connect_lazy_sized(cfg, cfg.pg_max_connections)
}

pub fn connect_lazy_sized(cfg: &AppConfig, size: u32) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(size)
        .acquire_timeout(cfg.pg_acquire_timeout)
        .connect_lazy_with(connect_options(cfg)?))
}

/// Fails fast if PG is unreachable (used by `migrate`).
pub async fn connect(cfg: &AppConfig) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(cfg.pg_max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(connect_options(cfg)?)
        .await
        .with_context(|| format!("cannot connect to {}", cfg.database_url_redacted()))
}

/// JIT off: our queries are short or index driven, and on the big reports compiling cost seconds and saved
/// nothing (measured on a year of messages).
fn connect_options(cfg: &AppConfig) -> Result<PgConnectOptions> {
    let options = PgConnectOptions::from_str(&cfg.database_url)
        .with_context(|| format!("invalid DATABASE_URL {}", cfg.database_url_redacted()))?
        .options([("jit", "off")]);
    // Set apart from the URL (`DATABASE_PASSWORD`): any character works there.
    Ok(match &cfg.database_password {
        Some(password) => options.password(password.expose()),
        None => options,
    })
}

/// The longest a report query may run. Past it PG cancels the query ([`errors::is_timeout`]) and the pool
/// connection is free again, so one wide report cannot starve the inbox.
pub const REPORT_TIMEOUT_SECS: u64 = 30;

/// A read-only transaction for a report, with [`REPORT_TIMEOUT_SECS`] and 64 MB to count in memory: a year of
/// Báo cáo nhân viên counts distinct pairs of a few million rows, which spilled to disk with the default 4 MB.
pub async fn report_tx(pool: &PgPool) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY").execute(&mut *tx).await?;
    sqlx::query("SELECT set_config('statement_timeout', $1, true), set_config('work_mem', '64MB', true)")
        .bind(format!("{}s", REPORT_TIMEOUT_SECS))
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Two concurrent runs deadlock on a `CREATE INDEX CONCURRENTLY` migration: it waits for every open
/// transaction, including the other runner waiting on sqlx's migration lock. Runs are serialized within
/// a process (parallel tests); never start two `mtm-api migrate` at once either.
static MIGRATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Going back to an older release (its `TAG`) runs its `migrate` against a database the newer one already migrated:
/// the migrations it does not know are left in place, said loudly, instead of failing and keeping the API and the
/// worker from starting. Safe only while those migrations add (columns, tables, indexes), which is the rule here.
pub async fn run_migrations(pool: &PgPool) -> Result<()> {
    let _guard = MIGRATE_LOCK.lock().await;
    let known: Vec<i64> = MIGRATOR.iter().map(|m| m.version).collect();
    // No table yet on a new database: nothing newer than this release.
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    let newer: Vec<i64> = applied.into_iter().filter(|v| !known.contains(v)).collect();
    if !newer.is_empty() {
        tracing::warn!(stage = "migrate.newer", versions = ?newer,
            "the database has migrations of a newer release: kept, this release runs on them");
    }
    let mut migrator = sqlx::migrate!("../../migrations");
    migrator.set_ignore_missing(true);
    migrator.run(pool).await.context("business migrations failed")?;
    tracing::info!(stage = "migrate", "business migrations applied");
    Ok(())
}

pub async fn ping(pool: &PgPool, timeout: Duration) -> Result<()> {
    tokio::time::timeout(timeout, sqlx::query!("SELECT 1 AS one").fetch_one(pool))
        .await
        .context("postgres ping timed out")?
        .context("postgres ping failed")?;
    Ok(())
}

pub async fn table_exists(pool: &PgPool, qualified_name: &str) -> Result<bool> {
    let found: Option<String> = sqlx::query_scalar!("SELECT to_regclass($1)::text", qualified_name)
        .fetch_one(pool)
        .await?;
    Ok(found.is_some())
}
