//! `mtm-api page list`: every page that has a row (ADR-030), where it comes from and whether it works. Never the
//! credentials themselves: only whether a page has some, and until when.

use anyhow::{Result, bail};
use common::AppConfig;

const USAGE: &str = "Use: mtm-api page list";

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("list") => list(cfg).await,
        _ => bail!("{USAGE}"),
    }
}

async fn list(cfg: &AppConfig) -> Result<()> {
    let pool = database::connect(cfg).await?;
    let pages = database::pages::all(&pool).await?;
    if pages.is_empty() {
        println!("no page yet: the pages of MOCK_CHANNELS get their row when the API starts");
        return Ok(());
    }
    for p in pages {
        let listed = match p.source.as_str() {
            "config" if cfg.mock_channels.contains(&p.channel_id) => "config (MOCK_CHANNELS)",
            "config" => "config, no longer in MOCK_CHANNELS: not listed",
            _ => "connected",
        };
        let credentials = match (p.has_credentials, p.credentials_expires_at) {
            (false, _) => "none".to_string(),
            (true, None) => "set".to_string(),
            (true, Some(at)) => format!("set, until {}", at.format("%Y-%m-%d %H:%M UTC")),
        };
        println!("{}  {}  \"{}\"", p.channel_id, p.platform, p.name);
        println!("    source: {listed}");
        if let Some(id) = &p.external_id {
            println!("    id on the platform: {id}");
        }
        println!(
            "    status: {}{}",
            p.status,
            p.status_detail.map(|d| format!(" ({d})")).unwrap_or_default()
        );
        if let Some(at) = p.status_checked_at {
            println!("    checked: {}", at.format("%Y-%m-%d %H:%M UTC"));
        }
        println!("    credentials: {credentials}");
    }
    Ok(())
}
