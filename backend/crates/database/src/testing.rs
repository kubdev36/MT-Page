//! The database of the integration tests (`crates/database/tests`). Never the one the app uses: the tests
//! write customers, staff and settings, and the app's worker would split their conversations while they run.

use std::str::FromStr;

use anyhow::{Context, Result, bail};
use sqlx::{
    ConnectOptions, Connection, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

/// Used when `TEST_DATABASE_URL` is not set: the docker compose PostgreSQL, database `mtmpage_test`.
pub const DEFAULT_URL: &str = "postgres://poc:poc@127.0.0.1:55432/mtmpage_test";

/// A pool on the test database, created if missing and migrated.
pub async fn pool() -> Result<PgPool> {
    let url = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_string());
    let options = PgConnectOptions::from_str(&url).context("TEST_DATABASE_URL")?;
    let name = options.get_database().unwrap_or_default().to_string();
    check_name(&name)?;
    create_if_missing(&options, &name).await?;
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect_with(options)
        .await
        .with_context(|| format!("cannot connect to test database {name}"))?;
    crate::run_migrations(&pool).await?;
    Ok(pool)
}

/// Only a database named `..._test`: a wrong setting must not send the tests to real data.
fn check_name(name: &str) -> Result<()> {
    if !name.ends_with("_test") {
        bail!("the test database must be named ..._test, not {name:?} (TEST_DATABASE_URL)");
    }
    Ok(())
}

async fn create_if_missing(options: &PgConnectOptions, name: &str) -> Result<()> {
    let mut admin = options
        .clone()
        .database("postgres")
        .connect()
        .await
        .context("cannot connect to database postgres to create the test database")?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
        .bind(name)
        .fetch_one(&mut admin)
        .await?;
    if !exists {
        // The name passed check_name, but it is still quoted: it cannot be a parameter here.
        let quoted = format!("\"{}\"", name.replace('"', "\"\""));
        match sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {quoted}")))
            .execute(&mut admin)
            .await
        {
            Ok(_) => {}
            // Another test binary made it first.
            Err(sqlx::Error::Database(e)) if matches!(e.code().as_deref(), Some("42P04" | "23505")) => {}
            Err(e) => return Err(e).context("cannot create the test database"),
        }
    }
    admin.close().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_test_database_is_used() {
        assert!(super::check_name("mtmpage_test").is_ok());
        assert!(super::check_name("mtmpage").is_err());
        assert!(super::check_name("mtmpage_sqlx").is_err());
        assert!(super::check_name("").is_err());
    }
}
