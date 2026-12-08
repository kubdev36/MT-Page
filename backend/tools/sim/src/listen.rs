//! `mtm-sim listen`: a headless client that follows the same rules as the web UI:
//! keep messages keyed by `messageKey` (upsert, never append), and after every reconnect or
//! `resync` event reload the conversations of the run over REST (Redis Pub/Sub does not replay).
//!
//! T11: `--disconnect-after N --offline-secs S` drops the socket after N messages, stays offline
//! (messages sent meanwhile are missed by realtime), reconnects, resyncs over REST, and at the end
//! compares the client's messages with the ids that got HTTP 200 (`runs/<run>/accepted.txt`).

use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};

use anyhow::Context;
use chrono::{DateTime, Utc};
use clap::Args;
use futures::StreamExt;
use tokio_tungstenite::tungstenite::Message;

use crate::{percentile, run_dir};

#[derive(Args)]
pub struct ListenArgs {
    #[arg(long)]
    pub run: String,
    /// Stop after this many seconds.
    #[arg(long, default_value_t = 30)]
    pub seconds: u64,
    /// Stop early once the client holds this many distinct messages of the run.
    #[arg(long)]
    pub expect: Option<usize>,
    /// Channel scope (comma separated). Empty = all channels allowed by the API.
    #[arg(long, default_value = "")]
    pub channels: String,
    /// T11: close the WebSocket after receiving this many messages.
    #[arg(long)]
    pub disconnect_after: Option<usize>,
    /// T11: how long to stay offline before reconnecting.
    #[arg(long, default_value_t = 3)]
    pub offline_secs: u64,
}

/// What the client shows, like the UI cache.
#[derive(Default)]
struct ClientState {
    /// messageKey -> number of times the key arrived (WS deliveries + REST rows), for diagnostics.
    seen: HashMap<String, usize>,
    ws_deliveries: usize,
    rest_rows: usize,
    resyncs: usize,
    /// Same key twice inside ONE REST listing = cursor/pagination bug (must be 0).
    rest_duplicates: usize,
}

pub async fn run(api: &str, args: ListenArgs) -> anyhow::Result<()> {
    let ws_url = format!(
        "{}/ws?channels={}",
        api.replacen("http://", "ws://", 1).replacen("https://", "wss://", 1),
        args.channels
    );
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;
    let marker = format!(":{}-", args.run); // messageKey = "<channel>:<run>-<n>"
    let deadline = Instant::now() + Duration::from_secs(args.seconds);
    let mut state = ClientState::default();
    let mut latencies = Vec::new();
    let mut disconnected_once = false;

    let (mut socket, _) = tokio_tungstenite::connect_async(ws_url.as_str()).await?;
    println!("listening on {ws_url} for run={} ({}s)", args.run, args.seconds);

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || args.expect.is_some_and(|n| state.seen.len() >= n) {
            break;
        }

        // T11: drop the connection once, stay offline, reconnect, resync over REST.
        if !disconnected_once && args.disconnect_after.is_some_and(|n| state.ws_deliveries >= n) {
            disconnected_once = true;
            let _ = socket.close(None).await;
            println!("T11: disconnected after {} messages, offline {}s", state.ws_deliveries, args.offline_secs);
            tokio::time::sleep(Duration::from_secs(args.offline_secs)).await;
            socket = tokio_tungstenite::connect_async(ws_url.as_str()).await?.0;
            let before = state.seen.len();
            resync(&http, api, &args, &mut state).await?;
            println!("T11: reconnected + REST resync: client {} -> {} messages", before, state.seen.len());
            continue;
        }

        let Ok(next) = tokio::time::timeout(remaining, socket.next()).await else {
            break;
        };
        let text = match next {
            Some(Ok(Message::Text(t))) => t,
            Some(Ok(_)) => continue,
            Some(Err(e)) => anyhow::bail!("websocket error: {e}"),
            None => {
                println!("socket closed by server");
                break;
            }
        };
        let now = Utc::now();
        let ev: serde_json::Value = serde_json::from_str(text.as_str()).unwrap_or_default();
        match ev["type"].as_str() {
            Some("message.persisted") => {
                let key = ev["message"]["messageKey"].as_str().unwrap_or_default().to_string();
                if !key.contains(&marker) {
                    continue;
                }
                // Realtime latency = WS receive time - time the API received the webhook (same machine clock).
                if let Some(received) =
                    ev["message"]["receivedAt"].as_str().and_then(|s| s.parse::<DateTime<Utc>>().ok())
                {
                    latencies.push((now - received).num_microseconds().unwrap_or(0) as f64 / 1000.0);
                }
                state.ws_deliveries += 1;
                *state.seen.entry(key).or_default() += 1;
            }
            Some("resync") => resync(&http, api, &args, &mut state).await?,
            _ => {}
        }
    }

    latencies.sort_by(|a, b| a.total_cmp(b));
    println!("--- listen summary ({})", args.run);
    println!(
        "client messages={} ws deliveries={} rest rows={} resyncs={} rest duplicates={}",
        state.seen.len(),
        state.ws_deliveries,
        state.rest_rows,
        state.resyncs,
        state.rest_duplicates
    );
    println!(
        "realtime latency (webhook received -> WS) p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
        percentile(&latencies, 0.50),
        percentile(&latencies, 0.95),
        percentile(&latencies, 0.99),
        latencies.last().copied().unwrap_or(f64::NAN)
    );

    // Compare with what the API accepted (written by `send` when it finishes).
    let accepted_path = run_dir(&args.run).join("accepted.txt");
    // `send` writes the file when its last response arrives, which can be just after our last event.
    for _ in 0..30 {
        if accepted_path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    if let Ok(text) = std::fs::read_to_string(&accepted_path) {
        let channel_of = |key: &str| key.split_once(':').map(|(_, id)| id.to_string()).unwrap_or_default();
        let client: BTreeSet<String> = state.seen.keys().map(|k| channel_of(k)).collect();
        let accepted: BTreeSet<String> = text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
        let missing: Vec<&String> = accepted.difference(&client).collect();
        println!("client vs accepted: accepted={} client={} missing={}", accepted.len(), client.len(), missing.len());
        if !missing.is_empty() {
            println!("missing (first 10): {:?}", missing.iter().take(10).collect::<Vec<_>>());
        }
        let ok = missing.is_empty() && state.rest_duplicates == 0;
        println!("RESULT {}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            std::process::exit(1);
        }
    }
    Ok(())
}

/// Reload every conversation of the run over REST (all history pages), like the UI after reconnect.
async fn resync(http: &reqwest::Client, api: &str, args: &ListenArgs, state: &mut ClientState) -> anyhow::Result<()> {
    state.resyncs += 1;
    let scope = format!("channels={}", args.channels);
    let convs: serde_json::Value =
        http.get(format!("{api}/conversations?{scope}")).send().await?.error_for_status()?.json().await?;
    let prefix = format!("{}-", args.run);
    for conv in convs["items"].as_array().context("conversations.items")? {
        if !conv["externalConversationId"].as_str().unwrap_or_default().starts_with(&prefix) {
            continue;
        }
        let id = conv["id"].as_i64().context("conversation id")?;
        let mut listed = BTreeSet::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut url = format!("{api}/conversations/{id}/messages?{scope}&limit=200");
            if let Some(c) = &cursor {
                url.push_str("&before=");
                url.push_str(&urlencode(c));
            }
            let page: serde_json::Value = http.get(url).send().await?.error_for_status()?.json().await?;
            for m in page["items"].as_array().context("messages.items")? {
                let key = m["messageKey"].as_str().unwrap_or_default().to_string();
                if !listed.insert(key.clone()) {
                    state.rest_duplicates += 1;
                }
                state.rest_rows += 1;
                *state.seen.entry(key).or_default() += 1;
            }
            match page["nextCursor"].as_str() {
                Some(c) => cursor = Some(c.to_string()),
                None => break,
            }
        }
    }
    Ok(())
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
