//! `mtm-sim platform`: mock messaging platform for agent replies (ADR-009). In-memory, local only.
//!
//!   POST /send            deliver a reply. Header `Idempotency-Key` (required): the same key is
//!                         delivered once; a repeat returns the same providerMessageId.
//!   GET  /deliveries      what customers "received", in delivery order, plus counters
//!   POST /admin/config    change behaviour live: {"failRate":0.3,"lostResponseRate":0.1,"latencyMs":50,"down":true}
//!   POST /admin/reset     forget everything
//!
//! Failure modes it can inject:
//! - down              every request -> 503, nothing delivered
//! - failRate          503 BEFORE delivering (the reply did not go out)
//! - lostResponseRate  delivers, then answers 503 as if the response was lost: the sender retries and
//!                     the idempotency key is what prevents a second copy
//! - content containing `#reject` -> 400 (permanent refusal, the sender must not retry)

use std::{collections::HashMap, sync::Mutex, time::Duration};

use actix_web::{App, HttpRequest, HttpResponse, HttpServer, get, post, web};
use chrono::{DateTime, Utc};
use clap::Args;
use contracts::{PlatformSendRequest, PlatformSendResponse};
use serde::{Deserialize, Serialize};

#[derive(Args)]
pub struct PlatformArgs {
    #[arg(long, default_value = "127.0.0.1:3002")]
    pub bind: String,
    /// Probability of a 503 before delivering.
    #[arg(long, default_value_t = 0.0)]
    pub fail_rate: f64,
    /// Probability of delivering and then answering 503 (lost response).
    #[arg(long, default_value_t = 0.0)]
    pub lost_response_rate: f64,
    /// Processing time of one request.
    #[arg(long, default_value_t = 30)]
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Behaviour {
    fail_rate: f64,
    lost_response_rate: f64,
    latency_ms: u64,
    down: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BehaviourPatch {
    fail_rate: Option<f64>,
    lost_response_rate: Option<f64>,
    latency_ms: Option<u64>,
    down: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    seq: u64,
    key: String,
    channel_id: String,
    conversation_id: String,
    recipient_id: String,
    content: String,
    provider_message_id: String,
    /// Send requests received for this key (> 1 = retries the idempotency key absorbed).
    requests: u32,
    delivered_at: DateTime<Utc>,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counters {
    requests: u64,
    delivered: u64,
    /// Requests for a key already delivered (answered with the same id, not delivered again).
    duplicate_requests: u64,
    injected_failures: u64,
    lost_responses: u64,
    rejected: u64,
    refused_while_down: u64,
}

struct Inner {
    behaviour: Behaviour,
    counters: Counters,
    by_key: HashMap<String, usize>,
    deliveries: Vec<Delivery>,
    rng: u64,
}

impl Inner {
    /// xorshift64: good enough to pick which requests fail.
    fn roll(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
}

type Shared = web::Data<Mutex<Inner>>;

pub async fn run(args: PlatformArgs) -> anyhow::Result<()> {
    let seed = Utc::now().timestamp_nanos_opt().unwrap_or(1) as u64 | 1;
    let state = web::Data::new(Mutex::new(Inner {
        behaviour: Behaviour {
            fail_rate: args.fail_rate,
            lost_response_rate: args.lost_response_rate,
            latency_ms: args.latency_ms,
            down: false,
        },
        counters: Counters::default(),
        by_key: HashMap::new(),
        deliveries: Vec::new(),
        rng: seed,
    }));
    println!(
        "mock platform on http://{} fail_rate={} lost_response_rate={} latency_ms={}",
        args.bind, args.fail_rate, args.lost_response_rate, args.latency_ms
    );
    let bind = args.bind.clone();
    // actix-web needs its own system; run it on a dedicated thread.
    tokio::task::spawn_blocking(move || {
        actix_web::rt::System::new().block_on(async move {
            HttpServer::new(move || {
                App::new()
                    .app_data(state.clone())
                    .service(send)
                    .service(deliveries)
                    .service(config)
                    .service(reset)
                    .service(health)
            })
            .workers(2)
            .bind(&bind)?
            .run()
            .await
        })
    })
    .await??;
    Ok(())
}

#[post("/send")]
async fn send(req: HttpRequest, state: Shared, body: web::Json<PlatformSendRequest>) -> HttpResponse {
    let Some(key) = req.headers().get("idempotency-key").and_then(|v| v.to_str().ok()).map(str::to_string) else {
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "Idempotency-Key header is required" }));
    };
    let latency = {
        let mut s = state.lock().unwrap();
        s.counters.requests += 1;
        if s.behaviour.down {
            s.counters.refused_while_down += 1;
            return HttpResponse::ServiceUnavailable().json(serde_json::json!({ "error": "platform is down" }));
        }
        s.behaviour.latency_ms
    };
    if latency > 0 {
        tokio::time::sleep(Duration::from_millis(latency)).await;
    }

    let mut s = state.lock().unwrap();
    let fail_rate = s.behaviour.fail_rate;
    if s.roll() < fail_rate {
        s.counters.injected_failures += 1;
        return HttpResponse::ServiceUnavailable().json(serde_json::json!({ "error": "temporary failure (injected)" }));
    }
    if body.content.contains("#reject") {
        s.counters.rejected += 1;
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "content refused by the platform" }));
    }
    let provider_message_id = if let Some(&i) = s.by_key.get(&key) {
        s.counters.duplicate_requests += 1;
        s.deliveries[i].requests += 1;
        s.deliveries[i].provider_message_id.clone()
    } else {
        s.counters.delivered += 1;
        let seq = s.counters.delivered;
        let id = format!("pm-{seq:07}");
        let i = s.deliveries.len();
        s.deliveries.push(Delivery {
            seq,
            key: key.clone(),
            channel_id: body.channel_id.clone(),
            conversation_id: body.conversation_id.clone(),
            recipient_id: body.recipient_id.clone(),
            content: body.content.clone(),
            provider_message_id: id.clone(),
            requests: 1,
            delivered_at: Utc::now(),
        });
        s.by_key.insert(key, i);
        id
    };
    let lost_rate = s.behaviour.lost_response_rate;
    if s.roll() < lost_rate {
        // Delivered, but the sender never learns it: it must retry, and must not cause a second copy.
        s.counters.lost_responses += 1;
        return HttpResponse::ServiceUnavailable().json(serde_json::json!({ "error": "response lost (injected)" }));
    }
    HttpResponse::Ok().json(PlatformSendResponse { provider_message_id })
}

#[derive(Deserialize)]
struct DeliveriesQuery {
    /// Only keys containing this text (e.g. a run id).
    contains: Option<String>,
}

#[get("/deliveries")]
async fn deliveries(state: Shared, q: web::Query<DeliveriesQuery>) -> HttpResponse {
    let s = state.lock().unwrap();
    let items: Vec<&Delivery> = s
        .deliveries
        .iter()
        .filter(|d| q.contains.as_deref().is_none_or(|c| d.key.contains(c)))
        .collect();
    HttpResponse::Ok().json(serde_json::json!({
        "behaviour": s.behaviour,
        "counters": s.counters,
        "items": items,
    }))
}

#[post("/admin/config")]
async fn config(state: Shared, patch: web::Json<BehaviourPatch>) -> HttpResponse {
    let mut s = state.lock().unwrap();
    let p = patch.into_inner();
    if let Some(v) = p.fail_rate {
        s.behaviour.fail_rate = v.clamp(0.0, 1.0);
    }
    if let Some(v) = p.lost_response_rate {
        s.behaviour.lost_response_rate = v.clamp(0.0, 1.0);
    }
    if let Some(v) = p.latency_ms {
        s.behaviour.latency_ms = v;
    }
    if let Some(v) = p.down {
        s.behaviour.down = v;
    }
    println!("behaviour changed: {:?}", s.behaviour);
    HttpResponse::Ok().json(&s.behaviour)
}

#[post("/admin/reset")]
async fn reset(state: Shared) -> HttpResponse {
    let mut s = state.lock().unwrap();
    s.counters = Counters::default();
    s.by_key.clear();
    s.deliveries.clear();
    HttpResponse::Ok().json(serde_json::json!({ "reset": true }))
}

#[get("/health")]
async fn health() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({ "ok": true }))
}
