//! Headless client with the web UI's rules: upsert by `messageKey`, never move `persisted` back to
//! `pending`, reload over REST after every reconnect or `resync` (Redis Pub/Sub does not replay).
//! PASS = every accepted id is persisted on the client and no REST listing repeats a key.
//! Writes `runs/<run>/ws.csv` (messageKey,state,host time in µs of the first WS delivery) for `stages`.

use std::{
    collections::{BTreeSet, HashMap},
    io::Write,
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
    /// Stop early once the client holds this many PERSISTED messages of the run.
    #[arg(long)]
    pub expect: Option<usize>,
    /// Channel scope (comma separated). Empty = all channels allowed by the API.
    #[arg(long, default_value = "")]
    pub channels: String,
    /// T11: close the WebSocket after receiving this many events.
    #[arg(long)]
    pub disconnect_after: Option<usize>,
    /// T11: how long to stay offline before reconnecting.
    #[arg(long, default_value_t = 3)]
    pub offline_secs: u64,
}

fn rank(state: &str) -> u8 {
    match state {
        "pending" => 1,
        "persisted" | "failed" => 2,
        _ => 0,
    }
}

#[derive(Default)]
struct ClientState {
    /// messageKey -> state, only moves forward.
    state: HashMap<String, String>,
    ws_deliveries: usize,
    ws_pending: usize,
    /// Pending event after the message was already persisted (ignored, by design).
    late_pending: usize,
    rest_rows: usize,
    rest_pending_rows: usize,
    resyncs: usize,
    /// Same key twice inside ONE REST listing = cursor/pagination or read-merge bug (must be 0).
    rest_duplicates: usize,
}

impl ClientState {
    fn upsert(&mut self, key: String, state: &str) {
        let cur = self.state.get(&key).map(|s| rank(s)).unwrap_or(0);
        if rank(state) >= cur {
            self.state.insert(key, state.to_string());
        } else if state == "pending" {
            self.late_pending += 1;
        }
    }
    fn persisted(&self) -> usize {
        self.state.values().filter(|s| *s == "persisted").count()
    }
}

pub async fn run(api: &str, args: ListenArgs) -> anyhow::Result<()> {
    let ws_url = format!(
        "{}/ws?channels={}",
        api.replacen("http://", "ws://", 1)
            .replacen("https://", "wss://", 1),
        args.channels
    );
    let cookie = crate::session::login(api).await?;
    let http = crate::session::client(&cookie, Duration::from_secs(10))?;
    let marker = format!(":{}-", args.run); // messageKey = "<channel>:<run>-<n>"
    let deadline = Instant::now() + Duration::from_secs(args.seconds);
    let mut state = ClientState::default();
    let mut lat_persisted = Vec::new();
    let mut lat_pending = Vec::new();
    let mut first_ws: HashMap<(String, String), DateTime<Utc>> = HashMap::new();
    let mut disconnected_once = false;

    let (mut socket, _) =
        tokio_tungstenite::connect_async(crate::session::ws_request(&ws_url, &cookie)?).await?;
    println!(
        "listening on {ws_url} for run={} ({}s)",
        args.run, args.seconds
    );

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || args.expect.is_some_and(|n| state.persisted() >= n) {
            break;
        }

        if !disconnected_once
            && args
                .disconnect_after
                .is_some_and(|n| state.ws_deliveries >= n)
        {
            disconnected_once = true;
            let _ = socket.close(None).await;
            println!(
                "T11: disconnected after {} events, offline {}s",
                state.ws_deliveries, args.offline_secs
            );
            tokio::time::sleep(Duration::from_secs(args.offline_secs)).await;
            socket =
                tokio_tungstenite::connect_async(crate::session::ws_request(&ws_url, &cookie)?)
                    .await?
                    .0;
            let before = state.state.len();
            resync(&http, api, &args, &mut state).await?;
            println!(
                "T11: reconnected + REST resync: client {} -> {} messages",
                before,
                state.state.len()
            );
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
        let kind = match ev["type"].as_str() {
            Some("message.persisted") => "persisted",
            Some("message.pending") => "pending",
            Some("resync") => {
                resync(&http, api, &args, &mut state).await?;
                continue;
            }
            _ => continue,
        };
        let key = ev["message"]["messageKey"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !key.contains(&marker) {
            continue;
        }
        // Latency = WS receive time - time the API received the webhook (same machine clock).
        if let Some(received) = ev["message"]["receivedAt"]
            .as_str()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok())
        {
            let ms = (now - received).num_microseconds().unwrap_or(0) as f64 / 1000.0;
            if kind == "persisted" {
                lat_persisted.push(ms)
            } else {
                lat_pending.push(ms)
            }
        }
        first_ws
            .entry((key.clone(), kind.to_string()))
            .or_insert(now);
        state.ws_deliveries += 1;
        if kind == "pending" {
            state.ws_pending += 1;
        }
        state.upsert(key, kind);
    }

    // Before judging, one last REST read (like F5): a missed final persisted event must still converge.
    if state.state.values().any(|s| s == "pending") {
        resync(&http, api, &args, &mut state).await?;
    }

    write_ws_csv(&args.run, &first_ws)?;
    lat_persisted.sort_by(|a, b| a.total_cmp(b));
    lat_pending.sort_by(|a, b| a.total_cmp(b));
    let still_pending = state.state.values().filter(|s| *s == "pending").count();
    println!("--- listen summary ({})", args.run);
    println!(
        "client messages={} persisted={} still_pending={still_pending} ws deliveries={} (pending events {}, late pending ignored {}) rest rows={} (pending {}) resyncs={} rest duplicates={}",
        state.state.len(),
        state.persisted(),
        state.ws_deliveries,
        state.ws_pending,
        state.late_pending,
        state.rest_rows,
        state.rest_pending_rows,
        state.resyncs,
        state.rest_duplicates
    );
    let line = |name: &str, v: &[f64]| {
        println!(
            "{name} p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
            percentile(v, 0.50),
            percentile(v, 0.95),
            percentile(v, 0.99),
            v.last().copied().unwrap_or(f64::NAN)
        )
    };
    line(
        "realtime latency (webhook received -> WS persisted)",
        &lat_persisted,
    );
    if !lat_pending.is_empty() {
        line(
            "pending latency (webhook received -> WS pending)",
            &lat_pending,
        );
    }

    let accepted_path = run_dir(&args.run).join("accepted.txt");
    // `send` writes the file after its last response, which can be just after our last event.
    for _ in 0..30 {
        if accepted_path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    if let Ok(text) = std::fs::read_to_string(&accepted_path) {
        let id_of = |key: &str| {
            key.split_once(':')
                .map(|(_, id)| id.to_string())
                .unwrap_or_default()
        };
        let client: BTreeSet<String> = state
            .state
            .iter()
            .filter(|(_, s)| *s == "persisted")
            .map(|(k, _)| id_of(k))
            .collect();
        let accepted: BTreeSet<String> = text
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        let missing: Vec<&String> = accepted.difference(&client).collect();
        println!(
            "client vs accepted: accepted={} client_persisted={} missing={}",
            accepted.len(),
            client.len(),
            missing.len()
        );
        if !missing.is_empty() {
            println!(
                "missing (first 10): {:?}",
                missing.iter().take(10).collect::<Vec<_>>()
            );
        }
        let ok = missing.is_empty() && state.rest_duplicates == 0;
        println!("RESULT {}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            std::process::exit(1);
        }
    }
    Ok(())
}

fn write_ws_csv(
    run: &str,
    first_ws: &HashMap<(String, String), DateTime<Utc>>,
) -> anyhow::Result<()> {
    let dir = run_dir(run);
    std::fs::create_dir_all(&dir)?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(dir.join("ws.csv"))?);
    for ((key, state), at) in first_ws {
        writeln!(f, "{key},{state},{}", at.timestamp_micros())?;
    }
    Ok(())
}

/// Reload every conversation of the run over REST (all pages); includes read-merged pending messages.
async fn resync(
    http: &reqwest::Client,
    api: &str,
    args: &ListenArgs,
    state: &mut ClientState,
) -> anyhow::Result<()> {
    state.resyncs += 1;
    let scope = format!("channels={}", args.channels);
    let mut convs = Vec::new();
    let mut conv_cursor: Option<String> = None;
    loop {
        let mut url = format!("{api}/conversations?{scope}&limit=200");
        if let Some(c) = &conv_cursor {
            url.push_str("&before=");
            url.push_str(&urlencode(c));
        }
        let page: serde_json::Value = http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        convs.extend(
            page["items"]
                .as_array()
                .context("conversations.items")?
                .iter()
                .cloned(),
        );
        match page["nextCursor"].as_str() {
            Some(c) => conv_cursor = Some(c.to_string()),
            None => break,
        }
    }
    let prefix = format!("{}-", args.run);
    let mut seen_convs = BTreeSet::new();
    for conv in &convs {
        // The first page may repeat a conversation of a later page (read merge): load it once.
        if !seen_convs.insert(conv["id"].as_i64()) {
            continue;
        }
        if !conv["externalConversationId"]
            .as_str()
            .unwrap_or_default()
            .starts_with(&prefix)
        {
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
            let page: serde_json::Value = http
                .get(url)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            for m in page["items"].as_array().context("messages.items")? {
                let key = m["messageKey"].as_str().unwrap_or_default().to_string();
                if !listed.insert(key.clone()) {
                    state.rest_duplicates += 1;
                }
                let st = m["state"].as_str().unwrap_or("persisted");
                state.rest_rows += 1;
                if st == "pending" {
                    state.rest_pending_rows += 1;
                }
                state.upsert(key, st);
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
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
