use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use clap::Args;
use futures::StreamExt;
use tokio_tungstenite::tungstenite::Message;

use crate::percentile;

#[derive(Args)]
pub struct ListenArgs {
    #[arg(long)]
    pub run: String,
    /// Stop after this many seconds.
    #[arg(long, default_value_t = 30)]
    pub seconds: u64,
    /// Stop early once this many distinct messages of the run were received.
    #[arg(long)]
    pub expect: Option<usize>,
    /// Channel scope to subscribe to (comma separated). Empty = all.
    #[arg(long, default_value = "")]
    pub channels: String,
}

pub async fn run(api: &str, args: ListenArgs) -> anyhow::Result<()> {
    let ws_url = format!(
        "{}/ws?channels={}",
        api.replacen("http://", "ws://", 1).replacen("https://", "wss://", 1),
        args.channels
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(ws_url.as_str()).await?;
    println!("listening on {ws_url} for run={} ({}s)", args.run, args.seconds);

    let marker = format!(":{}-", args.run); // messageKey = "<channel>:<run>-<n>"
    let deadline = Instant::now() + Duration::from_secs(args.seconds);
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut latencies = Vec::new();
    let mut resyncs = 0usize;
    let mut other_scope = 0usize;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || args.expect.is_some_and(|n| seen.len() >= n) {
            break;
        }
        let Ok(next) = tokio::time::timeout(remaining, socket.next()).await else {
            break;
        };
        let Some(Ok(Message::Text(text))) = next else {
            if next.is_none() {
                println!("socket closed by server");
                break;
            }
            continue;
        };
        let now = Utc::now();
        let ev: serde_json::Value = serde_json::from_str(text.as_str()).unwrap_or_default();
        match ev["type"].as_str() {
            Some("message.persisted") => {
                let key = ev["message"]["messageKey"].as_str().unwrap_or_default().to_string();
                if !key.contains(&marker) {
                    other_scope += 1;
                    continue;
                }
                // Realtime latency = WS receive time - time the API received the webhook (same machine clock).
                if let Some(received) = ev["message"]["receivedAt"].as_str().and_then(|s| s.parse::<DateTime<Utc>>().ok()) {
                    latencies.push((now - received).num_microseconds().unwrap_or(0) as f64 / 1000.0);
                }
                *seen.entry(key).or_default() += 1;
            }
            Some("resync") => resyncs += 1,
            _ => {}
        }
    }

    latencies.sort_by(|a, b| a.total_cmp(b));
    let repeats: usize = seen.values().map(|n| n - 1).sum();
    println!("--- listen summary ({})", args.run);
    println!("distinct messages={} repeated deliveries={repeats} resync events={resyncs} other runs ignored={other_scope}", seen.len());
    println!(
        "realtime latency (webhook received -> WS) p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
        percentile(&latencies, 0.50),
        percentile(&latencies, 0.95),
        percentile(&latencies, 0.99),
        latencies.last().copied().unwrap_or(f64::NAN)
    );
    Ok(())
}
