//! Local diagnostics, suitable for a scheduled check or the compose monitor service.
use anyhow::{Result, bail};
use common::AppConfig;
use std::time::Duration;

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    let watch = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["check"] => false,
        ["watch"] => true,
        _ => bail!("Use: mtm-api ops check | watch (OPS_API_URL overrides http://127.0.0.1:3001)"),
    };
    let pool = database::connect_lazy(cfg)?;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build()?;
    let base = std::env::var("OPS_API_URL").unwrap_or_else(|_| "http://127.0.0.1:3001".into());
    let mut previous = Vec::<String>::new();
    loop {
        let mut alerts = Vec::<String>::new();
        let metrics = match tokio::time::timeout(Duration::from_secs(8), database::operations::snapshot(&pool)).await {
            Ok(Ok(s)) => {
                alerts.extend(s.alerts().into_iter().map(str::to_owned));
                Some(s)
            }
            _ => {
                alerts.push("database_unavailable".into());
                None
            }
        };
        match client
            .get(format!("{}/health/ready", base.trim_end_matches('/')))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
                Ok(v) if v["checks"]["redis"]["ok"] == true => {}
                _ => alerts.push("redis_or_health_unavailable".into()),
            },
            _ => alerts.push("api_unavailable".into()),
        }
        let recovered: Vec<_> = previous.iter().filter(|a| !alerts.contains(a)).collect();
        println!(
            "{}",
            serde_json::json!({"stage":"ops.snapshot", "at":chrono::Utc::now(),
            "ok":alerts.is_empty(), "alerts":alerts, "recovered":recovered, "metrics":metrics})
        );
        if !watch {
            if !alerts.is_empty() {
                bail!("operational alerts present");
            }
            return Ok(());
        }
        previous = alerts;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {},
            _ = tokio::signal::ctrl_c() => return Ok(()),
        }
    }
}
