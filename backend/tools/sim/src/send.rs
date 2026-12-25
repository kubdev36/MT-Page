use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context;
use chrono::Utc;
use clap::Args;
use futures::{StreamExt, stream::FuturesUnordered};
use tokio::sync::Semaphore;

use crate::{new_run_id, percentile, run_dir};

#[derive(Args)]
pub struct SendArgs {
    /// Run id (prefix of every message id). Default: generated from the clock.
    #[arg(long)]
    pub run: Option<String>,
    /// Number of distinct messages.
    #[arg(long, default_value_t = 100)]
    pub count: usize,
    /// Requests per second (constant arrival rate).
    #[arg(long, default_value_t = 50)]
    pub rate: u32,
    /// Messages are spread over this many conversations.
    #[arg(long, default_value_t = 10)]
    pub conversations: usize,
    #[arg(long, default_value = "oa-test-001")]
    pub channel: String,
    /// Send every message this many EXTRA times (duplicate webhooks), e.g. 9 = 10 sends per message.
    #[arg(long, default_value_t = 0)]
    pub dup_each: usize,
    /// Send in a shuffled order so messages arrive out of `sentAt` order.
    #[arg(long)]
    pub shuffle: bool,
    /// Max requests in flight.
    #[arg(long, default_value_t = 64)]
    pub concurrency: usize,
    /// Readable sample customer questions instead of "Tin thử N" (for the live demo).
    #[arg(long)]
    pub demo: bool,
    /// Every K-th message carries an image, half of them without text. 0 = no images.
    #[arg(long, default_value_t = 0)]
    pub image_every: usize,
    /// Platform that serves the images.
    #[arg(long, env = "MTM_PLATFORM", default_value = "http://127.0.0.1:3002")]
    pub platform: String,
}

const DEMO_TEXTS: &[&str] = &[
    "Shop ơi cho mình hỏi chút",
    "Máy này còn màu xanh không shop?",
    "Giá hiện tại là bao nhiêu vậy ạ?",
    "Có hỗ trợ trả góp 0% không shop?",
    "Mình ở quận 7, giao trong ngày được không?",
    "Thu cũ đổi mới thì máy cũ được giá bao nhiêu?",
    "Bảo hành chính hãng mấy tháng vậy shop?",
    "Ok shop, để mình qua cửa hàng xem trực tiếp",
    "Cửa hàng mở cửa tới mấy giờ ạ?",
    "Cảm ơn shop nhiều nha",
];

struct Outcome {
    message_id: String,
    status: u16,
    duplicate: bool,
    latency_ms: f64,
}

pub async fn run(api: &str, args: SendArgs) -> anyhow::Result<()> {
    let run = args.run.clone().unwrap_or_else(new_run_id);
    let dir = run_dir(&run);
    std::fs::create_dir_all(&dir)?;
    let url = format!("{api}/webhooks/mock");
    let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build()?;

    // Message i has sentAt = base + i ms, so "newest" is well defined even when sent shuffled.
    let base = Utc::now() - chrono::Duration::seconds(1);
    let mut plan: Vec<usize> = (0..args.count)
        .flat_map(|i| std::iter::repeat_n(i, 1 + args.dup_each))
        .collect();
    if args.shuffle {
        shuffle(&mut plan, 0x9E37_79B9_7F4A_7C15);
    }
    let total = plan.len();
    println!(
        "run={run} messages={} sends={total} rate={}/s conversations={} channel={} shuffle={} dup_each={}",
        args.count, args.rate, args.conversations, args.channel, args.shuffle, args.dup_each
    );

    let sem = Arc::new(Semaphore::new(args.concurrency));
    let interval = Duration::from_secs_f64(1.0 / f64::from(args.rate.max(1)));
    let started = Instant::now();
    let mut inflight = FuturesUnordered::new();
    let mut outcomes = Vec::with_capacity(total);

    for (n, i) in plan.into_iter().enumerate() {
        // Constant arrival rate (open loop): send n is due at started + n * interval.
        let due = started + interval * n as u32;
        while Instant::now() < due {
            tokio::select! {
                Some(o) = inflight.next(), if !inflight.is_empty() => outcomes.push(o?),
                _ = tokio::time::sleep_until(due.into()) => {}
            }
        }
        let permit = sem.clone().acquire_owned().await?;
        let with_image = args.image_every > 0 && i.is_multiple_of(args.image_every);
        let image_only = with_image && (i / args.image_every).is_multiple_of(2);
        let mut body = serde_json::json!({
            "platform": "mock",
            "channelId": args.channel,
            "messageId": format!("{run}-{i:06}"),
            "senderId": format!("{run}-cust-{:03}", i % args.conversations),
            "conversationId": format!("{run}-conv-{:03}", i % args.conversations),
            "content": if image_only {
                String::new()
            } else if args.demo {
                DEMO_TEXTS[(i / args.conversations.max(1)) % DEMO_TEXTS.len()].to_string()
            } else {
                format!("Tin thử {i} của {run}")
            },
            "sentAt": (base + chrono::Duration::milliseconds(i as i64)).to_rfc3339(),
        });
        if with_image {
            let url = format!("{}/images/{run}-{i:06}.png", args.platform);
            body["attachments"] = serde_json::json!([{ "type": "image", "url": url }]);
        }
        let client = client.clone();
        let url = url.clone();
        let message_id = format!("{run}-{i:06}");
        // Own task: latency must not depend on how often this loop polls.
        inflight.push(tokio::spawn(async move {
            let t = Instant::now();
            let res = client.post(&url).json(&body).send().await;
            let latency_ms = t.elapsed().as_secs_f64() * 1000.0;
            drop(permit);
            match res {
                Ok(r) => {
                    let status = r.status().as_u16();
                    let json: serde_json::Value = r.json().await.unwrap_or_default();
                    Outcome {
                        message_id,
                        status,
                        duplicate: json["duplicate"].as_bool() == Some(true),
                        latency_ms,
                    }
                }
                Err(_) => Outcome {
                    message_id,
                    status: 0,
                    duplicate: false,
                    latency_ms,
                },
            }
        }));
    }
    while let Some(o) = inflight.next().await {
        outcomes.push(o?);
    }
    let elapsed = started.elapsed();

    // Every id that got at least one 200 must end up in the database.
    let accepted: BTreeSet<&str> = outcomes
        .iter()
        .filter(|o| o.status == 200)
        .map(|o| o.message_id.as_str())
        .collect();
    let path = dir.join("accepted.txt");
    std::fs::write(&path, accepted.iter().copied().collect::<Vec<_>>().join("\n"))
        .with_context(|| format!("write {}", path.display()))?;

    let count = |f: &dyn Fn(&Outcome) -> bool| outcomes.iter().filter(|o| f(o)).count();
    let mut lat: Vec<f64> = outcomes
        .iter()
        .filter(|o| o.status == 200)
        .map(|o| o.latency_ms)
        .collect();
    lat.sort_by(|a, b| a.total_cmp(b));

    println!("--- send summary ({run})");
    println!(
        "sent={total} in {:.1}s (actual {:.0} req/s)",
        elapsed.as_secs_f64(),
        total as f64 / elapsed.as_secs_f64()
    );
    println!(
        "200 new={} 200 duplicate={} 4xx={} 5xx={} network_error={}",
        count(&|o| o.status == 200 && !o.duplicate),
        count(&|o| o.status == 200 && o.duplicate),
        count(&|o| (400..500).contains(&o.status)),
        count(&|o| o.status >= 500),
        count(&|o| o.status == 0),
    );
    println!("distinct accepted message ids={} -> {}", accepted.len(), path.display());
    println!(
        "webhook latency (200) p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
        percentile(&lat, 0.50),
        percentile(&lat, 0.95),
        percentile(&lat, 0.99),
        lat.last().copied().unwrap_or(f64::NAN)
    );
    println!("RUN={run}");
    Ok(())
}

/// Deterministic Fisher-Yates (xorshift64), so a failing shuffled run can be replayed exactly.
fn shuffle<T>(v: &mut [T], mut seed: u64) {
    for i in (1..v.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        v.swap(i, (seed % (i as u64 + 1)) as usize);
    }
}
