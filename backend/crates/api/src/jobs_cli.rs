//! Operator-only CLI for the DLQ: jobs whose message could not be stored on any of their attempts (ops alert
//! `jobs_failed`). Read the worker log for why first; replay once the cause is fixed. Not open over HTTP.
use anyhow::{Result, bail};
use common::AppConfig;

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    let pool = database::connect(cfg).await?;
    let attempts = i32::try_from(cfg.queue_max_attempts).unwrap_or(10);
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["failed"] => {
            let jobs = queue::failed_jobs(&pool, 100).await?;
            println!("{}", serde_json::to_string_pretty(&jobs)?);
        }
        ["replay", "--all", "--yes"] => println!("replayed={}", queue::replay_failed(&pool, None, attempts).await?),
        ["replay", id] if !id.starts_with('-') => {
            println!("replayed={}", queue::replay_failed(&pool, Some(id), attempts).await?)
        }
        _ => bail!("Use: mtm-api jobs failed | replay JOB_ID | replay --all --yes"),
    }
    Ok(())
}
