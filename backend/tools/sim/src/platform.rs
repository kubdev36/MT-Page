//! Mock messaging platform for agent replies (ADR-009), in memory. The same `Idempotency-Key` is
//! delivered once; a repeat returns the same providerMessageId. Content with `#reject` -> 400.
//! `GET /images/{name}`, `GET /files/{name}`, `GET /videos/{name}`, `GET /voices/{name}` and `GET /api/emoticon/oasticker` = what a customer sent; `POST /media` = upload by us, its id is then used
//! in `/send`; `GET /media/{id}` returns the uploaded bytes.
//! `POST /admin/config` changes behaviour at runtime: `down` (everything 503), `failRate`, `lostResponseRate`.
//! With `--receipts-url`, the customer receives and then sees each reply, and our webhook is told.
//! The Zalo-style API is in `zalo.rs`; `down`, the rates and the latency apply to it too.

use std::{collections::HashMap, sync::Mutex, time::Duration};

use actix_web::{App, HttpRequest, HttpResponse, HttpServer, get, post, web};
use chrono::{DateTime, Utc};
use clap::Args;
use contracts::{
    AttachmentKind, MockReceiptRequest, PlatformSendRequest, PlatformSendResponse, PlatformUploadResponse, ReceiptKind,
};
use serde::{Deserialize, Serialize};

use crate::{messenger, zalo};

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
    /// Where to tell that a customer received (after 1 s) and saw (after 4 s) a reply of `/send`.
    #[arg(long)]
    pub receipts_url: Option<String>,
    /// OAs of the Zalo-style API. Their first tokens are `at-<oa>-1` and `rt-<oa>-1`.
    #[arg(long, value_delimiter = ',', default_value = "oa-test-001,oa-test-002,oa-test-003")]
    pub zalo_oas: Vec<String>,
    /// Where the Zalo-style API sends its events.
    #[arg(long)]
    pub zalo_webhook: Option<String>,
    /// Pages of the Messenger-style API. Their first tokens are `pt-<page>-1`.
    #[arg(long, value_delimiter = ',', default_value = "fb-page-001,fb-page-002,fb-page-003")]
    pub messenger_pages: Vec<String>,
    /// Where the Messenger-style API sends its events.
    #[arg(long)]
    pub messenger_webhook: Option<String>,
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
    /// Ids of uploaded images and files, see `GET /media/{id}`, or of a sticker.
    media_ids: Vec<String>,
    /// Names of the files among them.
    file_names: Vec<String>,
    quote_message_id: Option<String>,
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
    image_downloads: u64,
    image_uploads: u64,
}

pub struct Inner {
    behaviour: Behaviour,
    counters: Counters,
    by_key: HashMap<String, usize>,
    deliveries: Vec<Delivery>,
    media: HashMap<String, web::Bytes>,
    receipts_url: Option<String>,
    rng: u64,
    /// Part of every id handed out: the counters start again at 1 on each start, while the database keeps
    /// what earlier runs were told (receipts are stored by provider id, so a reused id inherits them).
    boot: String,
}

impl Inner {
    fn roll(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub type Shared = web::Data<Mutex<Inner>>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    None,
    Down,
    /// Not executed, answered with an error.
    Fail,
    /// Executed, but the caller never learns it.
    LoseResponse,
}

/// Waits the configured latency, then draws what goes wrong with this request.
pub async fn next_fault(state: &Shared) -> Fault {
    let latency = {
        let s = state.lock().unwrap();
        if s.behaviour.down {
            return Fault::Down;
        }
        s.behaviour.latency_ms
    };
    tokio::time::sleep(Duration::from_millis(latency)).await;
    let mut s = state.lock().unwrap();
    let (fail_rate, lost_rate) = (s.behaviour.fail_rate, s.behaviour.lost_response_rate);
    if s.roll() < fail_rate {
        Fault::Fail
    } else if s.roll() < lost_rate {
        Fault::LoseResponse
    } else {
        Fault::None
    }
}

pub fn new_state(args: &PlatformArgs) -> Shared {
    web::Data::new(Mutex::new(Inner {
        behaviour: Behaviour {
            fail_rate: args.fail_rate,
            lost_response_rate: args.lost_response_rate,
            latency_ms: args.latency_ms,
            down: false,
        },
        counters: Counters::default(),
        by_key: HashMap::new(),
        deliveries: Vec::new(),
        media: HashMap::new(),
        receipts_url: args.receipts_url.clone(),
        rng: Utc::now().timestamp_nanos_opt().unwrap_or(1) as u64 | 1,
        boot: format!("{:x}", Utc::now().timestamp_millis()),
    }))
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(send)
        .service(image)
        .service(file)
        .service(sticker)
        .service(video)
        .service(voice)
        .service(upload)
        .service(uploaded)
        .service(deliveries)
        .service(config)
        .service(reset)
        .service(health);
}

pub async fn run(args: PlatformArgs) -> anyhow::Result<()> {
    let state = new_state(&args);
    let settings = zalo::Settings {
        webhook_url: args.zalo_webhook.clone(),
        ..Default::default()
    };
    let zalo = web::Data::new(Mutex::new(zalo::Zalo::new(
        &args.zalo_oas,
        settings,
        format!("http://{}", args.bind),
    )));
    let messenger = web::Data::new(Mutex::new(messenger::Messenger::new(
        &args.messenger_pages,
        messenger::Settings {
            webhook_url: args.messenger_webhook.clone(),
            ..Default::default()
        },
        format!("http://{}", args.bind),
    )));
    println!(
        "mock platform on http://{} fail_rate={} lost_response_rate={} latency_ms={}",
        args.bind, args.fail_rate, args.lost_response_rate, args.latency_ms
    );
    let bind = args.bind.clone();
    // actix-web needs its own system, on a dedicated thread.
    tokio::task::spawn_blocking(move || {
        actix_web::rt::System::new().block_on(async move {
            HttpServer::new(move || {
                App::new()
                    .app_data(state.clone())
                    .app_data(web::PayloadConfig::new(20 * 1024 * 1024))
                    .app_data(zalo.clone())
                    .app_data(messenger.clone())
                    .configure(routes)
                    .configure(zalo::routes)
                    .configure(messenger::routes)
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

/// Failure injection shared by the image endpoints; `/send` has its own because it also loses responses.
async fn injected_failure(state: &Shared) -> Option<HttpResponse> {
    let latency = {
        let mut s = state.lock().unwrap();
        if s.behaviour.down {
            s.counters.refused_while_down += 1;
            return Some(HttpResponse::ServiceUnavailable().json(serde_json::json!({ "error": "platform is down" })));
        }
        s.behaviour.latency_ms
    };
    tokio::time::sleep(Duration::from_millis(latency)).await;
    let mut s = state.lock().unwrap();
    let fail_rate = s.behaviour.fail_rate;
    (s.roll() < fail_rate).then(|| {
        s.counters.injected_failures += 1;
        HttpResponse::ServiceUnavailable().json(serde_json::json!({ "error": "temporary failure (injected)" }))
    })
}

/// Any name is an image, except `missing*` (404) and `text*` (200 but not an image).
#[get("/images/{name}")]
async fn image(state: Shared, name: web::Path<String>) -> HttpResponse {
    if let Some(failure) = injected_failure(&state).await {
        return failure;
    }
    if name.starts_with("missing") {
        return HttpResponse::NotFound().finish();
    }
    if name.starts_with("text") {
        return HttpResponse::Ok()
            .content_type("image/png")
            .body("<script>not an image</script>");
    }
    state.lock().unwrap().counters.image_downloads += 1;
    HttpResponse::Ok()
        .content_type("image/png")
        .body(crate::png::image(&name))
}

#[derive(Deserialize)]
struct StickerQuery {
    eid: String,
}

/// The path of Zalo's sticker URLs. Any `eid` is a sticker, except `missing*` (404).
#[get("/api/emoticon/oasticker")]
async fn sticker(state: Shared, q: web::Query<StickerQuery>) -> HttpResponse {
    if let Some(failure) = injected_failure(&state).await {
        return failure;
    }
    if q.eid.starts_with("missing") {
        return HttpResponse::NotFound().finish();
    }
    HttpResponse::Ok()
        .content_type("image/png")
        .body(crate::png::sticker(&q.eid))
}

/// Any name is the same ten seconds (H.264, AAC), except `missing*` (404) and `text*` (200 but not a video).
#[get("/videos/{name}")]
async fn video(state: Shared, name: web::Path<String>) -> HttpResponse {
    if let Some(failure) = injected_failure(&state).await {
        return failure;
    }
    if name.starts_with("missing") {
        return HttpResponse::NotFound().finish();
    }
    let bytes: &'static [u8] = if name.starts_with("text") {
        b"<script>not a video</script>"
    } else {
        include_bytes!("../assets/clip.mp4")
    };
    HttpResponse::Ok().content_type("video/mp4").body(bytes)
}

/// Any name is the same six seconds (AMR, as from Zalo), except `missing*` (404), `text*` (200 but no sound) and
/// `broken*` (the start of an AMR file and nothing after it).
#[get("/voices/{name}")]
async fn voice(state: Shared, name: web::Path<String>) -> HttpResponse {
    if let Some(failure) = injected_failure(&state).await {
        return failure;
    }
    let bytes: &'static [u8] = match name.as_str() {
        n if n.starts_with("missing") => return HttpResponse::NotFound().finish(),
        n if n.starts_with("text") => b"<script>not a voice</script>",
        n if n.starts_with("broken") => b"#!AMR\n",
        _ => include_bytes!("../assets/voice.amr"),
    };
    HttpResponse::Ok().content_type("audio/amr").body(bytes)
}

/// `slow*`: this many bytes...
const SLOW_BYTES: usize = 4 * 1024 * 1024;
/// ...in pieces of this size...
const SLOW_PIECE: usize = 16 * 1024;
/// ...one every this long: 64 KB/s, so about 64 s, more than a claim lasts without being extended.
const SLOW_EVERY: Duration = Duration::from_millis(250);

/// Any name is a small PDF, except `missing*` (404), `big*` (one byte over the 50 MB the worker takes), `slow*`
/// (4 MB at 64 KB/s) and `stall*` (one piece, then nothing more, the connection left open).
#[get("/files/{name}")]
async fn file(state: Shared, name: web::Path<String>) -> HttpResponse {
    if let Some(failure) = injected_failure(&state).await {
        return failure;
    }
    if name.starts_with("missing") {
        return HttpResponse::NotFound().finish();
    }
    let stall = name.starts_with("stall");
    if stall || name.starts_with("slow") {
        let pieces = if stall { 1 } else { SLOW_BYTES / SLOW_PIECE };
        let body = futures::stream::unfold(0, move |sent| async move {
            if sent == pieces {
                if stall {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
                return None;
            }
            if sent > 0 {
                tokio::time::sleep(SLOW_EVERY).await;
            }
            Some((
                Ok::<_, actix_web::Error>(web::Bytes::from(vec![b'x'; SLOW_PIECE])),
                sent + 1,
            ))
        });
        return HttpResponse::Ok()
            .content_type("application/octet-stream")
            .streaming(body);
    }
    let bytes = if name.starts_with("big") {
        vec![0; 50 * 1024 * 1024 + 1]
    } else {
        pdf(&name)
    };
    HttpResponse::Ok().content_type("application/octet-stream").body(bytes)
}

/// One page that shows `text` (ASCII).
fn pdf(text: &str) -> Vec<u8> {
    let text: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " .-_".contains(*c))
        .collect();
    let page = format!("BT /F1 18 Tf 40 780 Td ({text}) Tj ET");
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>".to_string(),
        format!("<</Length {}>>stream\n{page}\nendstream", page.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
    ];
    let (mut out, mut xref) = ("%PDF-1.4\n".to_string(), "0000000000 65535 f \n".to_string());
    for (i, object) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("xref\n0 6\n{xref}trailer<</Size 6/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n");
    out.into_bytes()
}

#[post("/media")]
async fn upload(state: Shared, body: web::Bytes) -> HttpResponse {
    if let Some(failure) = injected_failure(&state).await {
        return failure;
    }
    let mut s = state.lock().unwrap();
    s.counters.image_uploads += 1;
    let media_id = format!("up-{}-{:07}", s.boot, s.counters.image_uploads);
    s.media.insert(media_id.clone(), body);
    HttpResponse::Ok().json(PlatformUploadResponse { media_id })
}

#[get("/media/{id}")]
async fn uploaded(state: Shared, id: web::Path<String>) -> HttpResponse {
    match state.lock().unwrap().media.get(id.as_str()) {
        Some(bytes) => HttpResponse::Ok()
            .content_type("application/octet-stream")
            .body(bytes.clone()),
        None => HttpResponse::NotFound().finish(),
    }
}

async fn tell_receipts(url: String, channel_id: String, conversation_id: String, message_id: String) {
    let client = reqwest::Client::new();
    for (event, delay) in [(ReceiptKind::Received, 1), (ReceiptKind::Seen, 3)] {
        tokio::time::sleep(Duration::from_secs(delay)).await;
        let receipt = MockReceiptRequest {
            platform: "mock".into(),
            channel_id: channel_id.clone(),
            conversation_id: conversation_id.clone(),
            event,
            message_ids: vec![message_id.clone()],
            at: Utc::now(),
        };
        // Like at Zalo, a lost one is not repeated.
        let _ = client.post(&url).json(&receipt).send().await;
    }
}

#[post("/send")]
async fn send(req: HttpRequest, state: Shared, body: web::Json<PlatformSendRequest>) -> HttpResponse {
    let Some(key) = req
        .headers()
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
    else {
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
    let media_ids: Vec<String> = body.attachments.iter().map(|a| a.media_id.clone()).collect();
    // Stickers are the platform's own, not uploads.
    if body
        .attachments
        .iter()
        .any(|a| a.kind != AttachmentKind::Sticker && !s.media.contains_key(&a.media_id))
    {
        s.counters.rejected += 1;
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "unknown mediaId" }));
    }
    let known = s.by_key.get(&key).copied();
    let provider_message_id = if let Some(i) = known {
        s.counters.duplicate_requests += 1;
        s.deliveries[i].requests += 1;
        s.deliveries[i].provider_message_id.clone()
    } else {
        s.counters.delivered += 1;
        let seq = s.counters.delivered;
        let id = format!("pm-{}-{seq:07}", s.boot);
        let i = s.deliveries.len();
        s.deliveries.push(Delivery {
            seq,
            key: key.clone(),
            channel_id: body.channel_id.clone(),
            conversation_id: body.conversation_id.clone(),
            recipient_id: body.recipient_id.clone(),
            content: body.content.clone(),
            media_ids,
            file_names: body.attachments.iter().filter_map(|a| a.name.clone()).collect(),
            quote_message_id: body.quote_message_id.clone(),
            provider_message_id: id.clone(),
            requests: 1,
            delivered_at: Utc::now(),
        });
        s.by_key.insert(key, i);
        if let Some(url) = s.receipts_url.clone() {
            actix_web::rt::spawn(tell_receipts(
                url,
                body.channel_id.clone(),
                body.conversation_id.clone(),
                id.clone(),
            ));
        }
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
async fn reset(
    state: Shared,
    zalo: web::Data<Mutex<zalo::Zalo>>,
    messenger: web::Data<Mutex<messenger::Messenger>>,
) -> HttpResponse {
    zalo.lock().unwrap().reset();
    messenger.lock().unwrap().reset();
    let mut s = state.lock().unwrap();
    s.counters = Counters::default();
    s.by_key.clear();
    s.deliveries.clear();
    s.media.clear();
    HttpResponse::Ok().json(serde_json::json!({ "reset": true }))
}

#[get("/health")]
async fn health() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({ "ok": true }))
}
