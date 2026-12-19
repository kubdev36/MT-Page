//! Agent replies (ADR-009). `reply` posts sequentially within a conversation (conversations in
//! parallel), retrying with the SAME clientMessageId; writes `runs/<run>/replies-<tag>.txt`.
//! `verify-out` checks PostgreSQL against the mock platform.

use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

use anyhow::Context;
use clap::Args;
use common::AppConfig;
use sqlx::PgPool;

use crate::run_dir;

const REPLY_TEXTS: &[&str] = &[
    "Dạ shop chào anh/chị ạ",
    "Dạ máy còn hàng màu xanh ạ",
    "Giá hiện tại là 21.990.000đ ạ",
    "Shop có hỗ trợ trả góp 0% qua thẻ tín dụng ạ",
    "Nội thành giao trong ngày anh/chị nhé",
    "Anh/chị cần shop tư vấn thêm gì không ạ?",
];

#[derive(Args)]
pub struct ReplyArgs {
    /// Run whose conversations get the replies (created earlier with `send --run`).
    #[arg(long)]
    pub run: String,
    /// Name of this batch of replies (default: the run). Client ids are `<tag>-r<i>`.
    #[arg(long)]
    pub tag: Option<String>,
    #[arg(long, default_value_t = 100)]
    pub count: usize,
    /// Post each reply this many extra times at once, with the same clientMessageId.
    #[arg(long, default_value_t = 0)]
    pub dup_each: usize,
    /// Every N-th reply contains `#reject` (the mock platform refuses it with 400). 0 = never.
    #[arg(long, default_value_t = 0)]
    pub reject_every: usize,
    /// Readable reply texts instead of "Phản hồi N".
    #[arg(long)]
    pub demo: bool,
}

#[derive(Debug, Clone)]
struct Planned {
    index: usize,
    client_id: String,
    conversation_id: i64,
    order: usize,
    content: String,
}

#[derive(Default)]
struct Tally {
    created: usize,
    duplicate: usize,
    retried_requests: usize,
    failed: usize,
    latency_ms: Vec<f64>,
}

pub async fn reply(api: &str, args: ReplyArgs) -> anyhow::Result<()> {
    let cfg = AppConfig::load()?;
    let pool = PgPool::connect(&cfg.database_url)
        .await
        .context("connect postgres")?;
    let tag = args.tag.clone().unwrap_or_else(|| args.run.clone());
    let conversations: Vec<i64> = sqlx::query_scalar!(
        "SELECT id FROM conversations WHERE external_conversation_id LIKE $1 ORDER BY external_conversation_id",
        format!("{}-conv-%", args.run),
    )
    .fetch_all(&pool)
    .await?;
    anyhow::ensure!(
        !conversations.is_empty(),
        "no conversation of run {} (run `send --run {}` first)",
        args.run,
        args.run
    );

    let mut per_conv: BTreeMap<i64, Vec<Planned>> = BTreeMap::new();
    for i in 0..args.count {
        let conversation_id = conversations[i % conversations.len()];
        let list = per_conv.entry(conversation_id).or_default();
        let mut content = if args.demo {
            REPLY_TEXTS[list.len() % REPLY_TEXTS.len()].to_string()
        } else {
            format!("Phản hồi {i} ({tag})")
        };
        if args.reject_every > 0 && (i + 1) % args.reject_every == 0 {
            content.push_str(" #reject");
        }
        list.push(Planned {
            index: i,
            client_id: format!("{tag}-r{i:06}"),
            conversation_id,
            order: list.len(),
            content,
        });
    }
    println!(
        "reply tag={tag} run={} replies={} conversations={} dup_each={} reject_every={}",
        args.run,
        args.count,
        per_conv.len(),
        args.dup_each,
        args.reject_every
    );

    let client =
        crate::session::client(&crate::session::login(api).await?, Duration::from_secs(5))?;
    let started = Instant::now();
    let tasks = per_conv.into_values().map(|list| {
        let client = client.clone();
        let api = api.to_string();
        let dup_each = args.dup_each;
        async move {
            let mut tally = Tally::default();
            let mut accepted = Vec::new();
            for p in list {
                let posts = (0..=dup_each).map(|_| post_with_retry(&client, &api, &p));
                let results = futures::future::join_all(posts).await;
                let mut ok = false;
                for r in results {
                    tally.retried_requests += r.retries;
                    match r.status {
                        201 => {
                            tally.created += 1;
                            ok = true;
                        }
                        200 => {
                            tally.duplicate += 1;
                            ok = true;
                        }
                        _ => tally.failed += 1,
                    }
                    tally.latency_ms.push(r.latency_ms);
                }
                if ok {
                    accepted.push(p);
                }
            }
            (tally, accepted)
        }
    });
    let results = futures::future::join_all(tasks).await;
    let elapsed = started.elapsed().as_secs_f64();

    let mut total = Tally::default();
    let mut accepted: Vec<Planned> = Vec::new();
    for (t, a) in results {
        total.created += t.created;
        total.duplicate += t.duplicate;
        total.retried_requests += t.retried_requests;
        total.failed += t.failed;
        total.latency_ms.extend(t.latency_ms);
        accepted.extend(a);
    }
    accepted.sort_by_key(|p| p.index);
    let dir = run_dir(&args.run);
    std::fs::create_dir_all(&dir)?;
    let lines: Vec<String> = accepted
        .iter()
        .map(|p| format!("{},{},{}", p.client_id, p.conversation_id, p.order))
        .collect();
    std::fs::write(dir.join(format!("replies-{tag}.txt")), lines.join("\n"))?;

    total.latency_ms.sort_by(f64::total_cmp);
    println!("--- reply summary ({tag})");
    println!(
        "posted in {elapsed:.1}s: 201 created={} 200 duplicate={} failed={} client retries={} accepted replies={}",
        total.created,
        total.duplicate,
        total.failed,
        total.retried_requests,
        accepted.len()
    );
    println!(
        "api latency p50={:.1}ms p95={:.1}ms",
        crate::percentile(&total.latency_ms, 0.5),
        crate::percentile(&total.latency_ms, 0.95)
    );
    println!("TAG={tag}");
    Ok(())
}

struct PostResult {
    status: u16,
    retries: usize,
    latency_ms: f64,
}

/// Like the UI: retry 409 (conversation not stored yet), 503 and network errors with the SAME client id.
async fn post_with_retry(client: &reqwest::Client, api: &str, p: &Planned) -> PostResult {
    let url = format!("{api}/conversations/{}/messages", p.conversation_id);
    let body = serde_json::json!({ "clientMessageId": p.client_id, "content": p.content });
    let started = Instant::now();
    let mut retries = 0;
    loop {
        let status = match client.post(&url).json(&body).send().await {
            Ok(r) => r.status().as_u16(),
            Err(_) => 0,
        };
        let retryable = status == 0 || status == 409 || status == 503;
        if !retryable || retries >= 5 {
            return PostResult {
                status,
                retries,
                latency_ms: started.elapsed().as_secs_f64() * 1000.0,
            };
        }
        retries += 1;
        tokio::time::sleep(Duration::from_millis(200 * retries as u64)).await;
    }
}

#[derive(Args)]
pub struct VerifyOutArgs {
    /// Run passed to `reply`.
    #[arg(long)]
    pub run: String,
    /// Tag passed to `reply` (default: the run).
    #[arg(long)]
    pub tag: Option<String>,
    /// Default: `PLATFORM_URL`, the platform the worker sends to.
    #[arg(long)]
    pub platform: Option<String>,
    /// Max seconds to wait until no reply of the batch is still sending.
    #[arg(long, default_value_t = 90)]
    pub wait: u64,
    /// Replies expected to end `failed` (e.g. the `--reject-every` ones).
    #[arg(long, default_value_t = 0)]
    pub expect_failed: usize,
}

struct OutRow {
    external_message_id: String,
    channel_id: String,
    conversation_id: i64,
    delivery_status: String,
    delivery_attempts: i32,
    provider_message_id: Option<String>,
}

pub async fn verify_out(args: VerifyOutArgs) -> anyhow::Result<()> {
    let cfg = AppConfig::load()?;
    let pool = PgPool::connect(&cfg.database_url)
        .await
        .context("connect postgres")?;
    let tag = args.tag.clone().unwrap_or_else(|| args.run.clone());
    let like = format!("out-{tag}-r%");

    let path = run_dir(&args.run).join(format!("replies-{tag}.txt"));
    let accepted: Vec<(String, i64, usize)> = std::fs::read_to_string(&path)
        .with_context(|| format!("read {}", path.display()))?
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let mut it = l.split(',');
            Some((
                it.next()?.to_string(),
                it.next()?.parse().ok()?,
                it.next()?.parse().ok()?,
            ))
        })
        .collect();

    // Judge only once nothing of the batch is still sending and every event is published.
    let started = Instant::now();
    let (sending, unpublished) = loop {
        let r = sqlx::query!(
            r#"SELECT (SELECT count(*) FROM messages WHERE external_message_id LIKE $1 AND delivery_status = 'sending')
                          AS "sending!",
                    (SELECT count(*) FROM outbox_events o JOIN messages m ON m.id = o.message_id
                     WHERE m.external_message_id LIKE $1 AND o.published_at IS NULL) AS "unpublished!""#,
            like,
        )
        .fetch_one(&pool)
        .await?;
        let (sending, unpublished) = (r.sending, r.unpublished);
        if (sending == 0 && unpublished == 0) || started.elapsed() > Duration::from_secs(args.wait)
        {
            break (sending, unpublished);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    println!(
        "drained after {:.1}s (sending={sending}, unpublished events={unpublished})",
        started.elapsed().as_secs_f64()
    );

    // Replies always have a delivery status ("!"): only inbound messages leave it NULL.
    let rows: Vec<OutRow> = sqlx::query_as!(
        OutRow,
        r#"SELECT external_message_id, channel_id, conversation_id, delivery_status AS "delivery_status!",
                  delivery_attempts, provider_message_id
         FROM messages WHERE external_message_id LIKE $1 ORDER BY conversation_id, sent_at, id"#,
        like,
    )
    .fetch_all(&pool)
    .await?;
    let by_ext: HashMap<&str, &OutRow> = rows
        .iter()
        .map(|r| (r.external_message_id.as_str(), r))
        .collect();
    let missing: Vec<&str> = accepted
        .iter()
        .map(|(c, _, _)| c.as_str())
        .filter(|c| !by_ext.contains_key(contracts::outbound_external_id(c).as_str()))
        .collect();
    let wrong_conversation = accepted
        .iter()
        .filter(|(c, conv, _)| {
            by_ext
                .get(contracts::outbound_external_id(c).as_str())
                .is_some_and(|r| r.conversation_id != *conv)
        })
        .count();
    let sent = rows.iter().filter(|r| r.delivery_status == "sent").count();
    let failed = rows
        .iter()
        .filter(|r| r.delivery_status == "failed")
        .count();
    let max_attempts = rows.iter().map(|r| r.delivery_attempts).max().unwrap_or(0);
    let retried = rows.iter().filter(|r| r.delivery_attempts > 1).count();
    let r = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE o.event_type = 'message.persisted') AS "events!",
                  count(*) FILTER (WHERE o.published_at IS NULL) AS "unpublished!"
         FROM outbox_events o JOIN messages m ON m.id = o.message_id WHERE m.external_message_id LIKE $1"#,
        like,
    )
    .fetch_one(&pool)
    .await?;
    let (events, events_unpublished) = (r.events, r.unpublished);

    let platform = args.platform.as_ref().unwrap_or(&cfg.platform_url);
    let url = format!(
        "{}/deliveries?contains=out-{tag}-r",
        platform.trim_end_matches('/')
    );
    let platform: serde_json::Value = reqwest::get(&url)
        .await
        .context("platform /deliveries")?
        .json()
        .await?;
    let items = platform["items"].as_array().cloned().unwrap_or_default();
    let mut delivered: HashMap<String, (u64, String, u64)> = HashMap::new(); // key -> (seq, provider id, requests)
    for d in &items {
        delivered.insert(
            d["key"].as_str().unwrap_or_default().to_string(),
            (
                d["seq"].as_u64().unwrap_or(0),
                d["providerMessageId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                d["requests"].as_u64().unwrap_or(0),
            ),
        );
    }
    let key_of = |r: &OutRow| contracts::message_key(&r.channel_id, &r.external_message_id);
    let sent_not_delivered = rows
        .iter()
        .filter(|r| r.delivery_status == "sent")
        .filter(|r| {
            delivered
                .get(&key_of(r))
                .is_none_or(|(_, pid, _)| Some(pid) != r.provider_message_id.as_ref())
        })
        .count();
    let delivered_unknown = delivered
        .keys()
        .filter(|k| !rows.iter().any(|r| &key_of(r) == *k))
        .count();
    let absorbed = delivered.values().filter(|(_, _, req)| *req > 1).count();
    // Order: within each conversation, platform delivery order == stored order (sent_at, id).
    let mut out_of_order = 0;
    let mut by_conv: BTreeMap<i64, Vec<&OutRow>> = BTreeMap::new();
    for r in rows.iter().filter(|r| delivered.contains_key(&key_of(r))) {
        by_conv.entry(r.conversation_id).or_default().push(r);
    }
    for list in by_conv.values() {
        let seqs: Vec<u64> = list.iter().map(|r| delivered[&key_of(r)].0).collect();
        out_of_order += seqs.windows(2).filter(|w| w[0] > w[1]).count();
    }

    let expected_sent = accepted.len().saturating_sub(args.expect_failed);
    let checks = [
        (
            "every accepted reply is stored (missing = 0)",
            missing.is_empty(),
        ),
        (
            "each reply stored once, in the right conversation",
            rows.len() == accepted.len() && wrong_conversation == 0,
        ),
        ("nothing left sending", sending == 0),
        (
            "sent / failed as expected",
            sent == expected_sent && failed == args.expect_failed,
        ),
        (
            "every sent reply is at the platform with the same provider id",
            sent_not_delivered == 0,
        ),
        (
            "customers received each reply exactly once",
            delivered.len() == sent && delivered_unknown == 0,
        ),
        ("order kept within each conversation", out_of_order == 0),
        (
            "one persisted event per reply, all published",
            events as usize == rows.len() && events_unpublished == 0,
        ),
    ];
    println!("--- verify-out {tag}");
    println!(
        "accepted={} stored={} sent={sent} failed={failed} missing={} platform_deliveries={} retried_replies={retried} max_attempts={max_attempts} duplicate_sends_absorbed={absorbed} out_of_order={out_of_order}",
        accepted.len(),
        rows.len(),
        missing.len(),
        delivered.len()
    );
    println!("platform counters: {}", platform["counters"]);
    let mut all_ok = true;
    for (name, ok) in checks {
        println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        all_ok &= ok;
    }
    println!("RESULT {}", if all_ok { "PASS" } else { "FAIL" });
    if !all_ok {
        std::process::exit(1);
    }
    Ok(())
}
