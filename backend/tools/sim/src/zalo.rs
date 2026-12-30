//! Zalo-style API on the mock platform, written from the official docs (read 2026-12-16).
//! On purpose as strict as Zalo, unlike `/send`:
//! - no idempotency key: the same request twice = two messages for the customer;
//! - errors are HTTP 200 with a non-zero `error` in the body;
//! - a webhook is retried only when the connection cannot be opened, never after an HTTP error or a timeout.
//!
//! What the docs do not say is marked ASSUMPTION; it must be checked on a real OA.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};

use actix_multipart::Multipart;
use actix_web::{HttpRequest, HttpResponse, get, post, web};
use chrono::{DateTime, Utc};
use futures::{TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::platform::{Fault, Shared, next_fault};

/// Test values, not secrets.
pub const APP_ID: &str = "zalo-app-test";
pub const APP_SECRET: &str = "zalo-app-secret-test";
pub const OA_SECRET: &str = "zalo-oa-secret-test";

const MAX_TEXT_CHARS: usize = 2000;
const MAX_IMAGE_BYTES: usize = 1024 * 1024;
const MAX_FILE_BYTES: usize = 5 * 1024 * 1024;
const FILE_TYPES: [&str; 4] = ["pdf", "doc", "docx", "csv"];
const UPLOADS_PER_MONTH: u32 = 5000;
const HISTORY_PAGE: u64 = 10;
const FREE_WINDOW_HOURS: i64 = 48;
const REPLY_WINDOW_HOURS: i64 = 7 * 24;
const TOKEN_LIFETIME_SECS: i64 = 25 * 3600;
const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(2);
/// Shorter than the answer timeout: Windows needs about 2 s to report a closed port, and that must count as
/// "connection not opened", not as a slow answer.
const WEBHOOK_CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const WEBHOOK_RETRY_SECS: [u64; 5] = [30, 5 * 60, 15 * 60, 30 * 60, 60 * 60];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Where events go. None: no events.
    pub webhook_url: Option<String>,
    /// Multiplies the webhook retry delays (30 s to 1 h), so a test does not wait for hours.
    pub retry_scale: f64,
    /// Requests per OA and minute (100 = "Tăng trưởng" plan, 2000 = "Toàn diện").
    pub rate_limit: u32,
    /// Send `oa_send_*` events for messages sent through the API.
    pub echo: bool,
    /// Delay of those events. ASSUMPTION: the docs give no figure.
    pub echo_delay_ms: u64,
    /// A message shows up in the history API only after this long. ASSUMPTION: the docs give no figure.
    pub history_lag_ms: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            webhook_url: None,
            retry_scale: 1.0,
            rate_limit: 100,
            echo: true,
            echo_delay_ms: 200,
            history_lag_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    message_id: String,
    oa_id: String,
    user_id: String,
    /// As in Zalo's history API: 0 = from the OA, 1 = from the customer.
    src: u8,
    /// Set when an employee answered in Zalo's own OA page.
    admin_id: Option<String>,
    text: String,
    image_url: Option<String>,
    file: Option<SentFile>,
    sticker_id: Option<String>,
    quote_message_id: Option<String>,
    time: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
struct SentFile {
    name: String,
    size: usize,
    url: String,
}

struct Upload {
    oa_id: String,
    /// `None` for an image.
    file_name: Option<String>,
    bytes: web::Bytes,
}

/// What the customer will see.
#[derive(Debug, PartialEq)]
enum Attached {
    Image(String),
    File(String),
    Sticker(String),
}

struct Oa {
    access_token: String,
    access_expires_at: DateTime<Utc>,
    refresh_token: String,
    generation: u32,
    window_started: Instant,
    window_requests: u32,
    uploads: u32,
    last_interaction: HashMap<String, DateTime<Utc>>,
}

impl Oa {
    /// Generation 1 is the pair an admin would get from the consent page.
    fn new(id: &str) -> Self {
        Self {
            access_token: format!("at-{id}-1"),
            access_expires_at: Utc::now() + chrono::Duration::seconds(TOKEN_LIFETIME_SECS),
            refresh_token: format!("rt-{id}-1"),
            generation: 1,
            window_started: Instant::now(),
            window_requests: 0,
            uploads: 0,
            last_interaction: HashMap::new(),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counters {
    /// Messages customers received from the OAs.
    delivered: u64,
    /// Delivered, but the caller got a broken answer.
    lost_responses: u64,
    injected_failures: u64,
    /// Answers with a non-zero `error`, by code.
    errors: BTreeMap<i32, u64>,
    token_refreshes: u64,
    webhooks_ok: u64,
    webhook_retries: u64,
    /// Given up: the event is never sent again, so it is lost for the receiver.
    webhooks_lost: u64,
}

pub struct Zalo {
    settings: Settings,
    base_url: String,
    oas: HashMap<String, Oa>,
    messages: Vec<Message>,
    /// By attachment id (images) or token (files).
    uploads: HashMap<String, Upload>,
    counters: Counters,
    /// Zalo turns the webhook off after the last retry; a person must turn it on again.
    webhook_disabled: bool,
    /// Authorization codes of the consent page, by code.
    grants: HashMap<String, Grant>,
    seq: u64,
}

/// What an admin allowed on the consent page (OAuth v4 with PKCE): the code is for this OA, once, for 10 minutes,
/// and only with the verifier of this challenge.
struct Grant {
    oa_id: String,
    challenge: String,
    expires_at: DateTime<Utc>,
}

const CODE_LIFETIME_SECS: i64 = 10 * 60;

type ZaloData = web::Data<Mutex<Zalo>>;

/// Zalo's `error` and `message`.
type ApiError = (i32, &'static str);

const RATE_LIMITED: ApiError = (-32, "Your OA reached limit call api");
const SEND_FAILED: ApiError = (-200, "Send message failed");
const INVALID: ApiError = (-201, "Parameter is invalid!");
const TOO_LARGE: ApiError = (-210, "Parameter exceeds allowable limit");
const OUT_OF_QUOTA: ApiError = (-211, "Out of quota");
const BAD_TOKEN: ApiError = (-216, "Access token is invalid");
const EXPIRED_TOKEN: ApiError = (-220, "access_token is expired or removed");
const WINDOW_CLOSED: ApiError = (-230, "User has not interacted with the OA in the past 7 days");
const NEVER_INTERACTED: ApiError = (
    -232,
    "User has not interacted with the OA, or the last interaction has expired",
);

#[derive(Deserialize)]
struct SendRequest {
    recipient: Recipient,
    message: OutMessage,
}

#[derive(Deserialize)]
struct Recipient {
    user_id: String,
}

#[derive(Deserialize)]
struct OutMessage {
    #[serde(default)]
    text: String,
    attachment: Option<Attachment>,
    quote_message_id: Option<String>,
}

#[derive(Deserialize)]
struct Attachment {
    #[serde(rename = "type")]
    kind: String,
    payload: AttachmentPayload,
}

#[derive(Deserialize)]
struct AttachmentPayload {
    #[serde(default)]
    template_type: String,
    #[serde(default)]
    elements: Vec<Element>,
    /// Files.
    #[serde(default)]
    token: String,
}

#[derive(Deserialize)]
struct Element {
    media_type: String,
    attachment_id: Option<String>,
    url: Option<String>,
}

impl Zalo {
    pub fn new(oa_ids: &[String], settings: Settings, base_url: String) -> Self {
        Self {
            settings,
            base_url,
            oas: oa_ids.iter().map(|id| (id.clone(), Oa::new(id))).collect(),
            messages: Vec::new(),
            uploads: HashMap::new(),
            counters: Counters::default(),
            webhook_disabled: false,
            grants: HashMap::new(),
            // Ids stay unique across restarts and resets, as at Zalo.
            seq: Utc::now().timestamp_micros() as u64,
        }
    }

    /// Forgets messages, uploads and tokens; keeps the settings.
    pub fn reset(&mut self) {
        let ids: Vec<String> = self.oas.keys().cloned().collect();
        *self = Self::new(&ids, self.settings.clone(), self.base_url.clone());
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.seq += 1;
        format!("{prefix}{:012x}", self.seq)
    }

    /// Token, then rate limit. Returns the OA.
    fn authorize(&mut self, token: &str, now: DateTime<Utc>) -> Result<String, ApiError> {
        let limit = self.settings.rate_limit;
        let (id, oa) = self
            .oas
            .iter_mut()
            .find(|(_, oa)| oa.access_token == token)
            .ok_or(BAD_TOKEN)?;
        if oa.access_expires_at <= now {
            return Err(EXPIRED_TOKEN);
        }
        if oa.window_started.elapsed() >= Duration::from_secs(60) {
            oa.window_started = Instant::now();
            oa.window_requests = 0;
        }
        if oa.window_requests >= limit {
            return Err(RATE_LIMITED);
        }
        oa.window_requests += 1;
        Ok(id.clone())
    }

    /// Everything Zalo can refuse before sending. Returns the attachment.
    fn check_send(&self, oa_id: &str, req: &SendRequest, now: DateTime<Utc>) -> Result<Option<Attached>, ApiError> {
        let (user, m) = (&req.recipient.user_id, &req.message);
        if user.is_empty() || (m.text.trim().is_empty() && m.attachment.is_none()) {
            return Err(INVALID);
        }
        if m.text.chars().count() > MAX_TEXT_CHARS {
            return Err(TOO_LARGE);
        }
        let attached = m
            .attachment
            .as_ref()
            .map(|a| self.check_attachment(oa_id, a))
            .transpose()?;
        // ASSUMPTION: the docs show no text next to a file or a sticker.
        if matches!(attached, Some(Attached::File(_) | Attached::Sticker(_))) && !m.text.is_empty() {
            return Err(INVALID);
        }
        if let Some(quoted) = &m.quote_message_id
            && !self
                .messages
                .iter()
                .any(|x| &x.message_id == quoted && &x.user_id == user)
        {
            return Err(INVALID);
        }
        let last = self.oas[oa_id].last_interaction.get(user).ok_or(NEVER_INTERACTED)?;
        if now - *last > chrono::Duration::hours(REPLY_WINDOW_HOURS) {
            return Err(WINDOW_CLOSED);
        }
        Ok(attached)
    }

    fn check_attachment(&self, oa_id: &str, a: &Attachment) -> Result<Attached, ApiError> {
        let known = |id: &str, file: bool| {
            self.uploads
                .get(id)
                .is_some_and(|u| u.oa_id == oa_id && u.file_name.is_some() == file)
        };
        if a.kind == "file" {
            let token = &a.payload.token;
            return if known(token, true) {
                Ok(Attached::File(token.clone()))
            } else {
                Err(INVALID)
            };
        }
        if a.kind != "template" || a.payload.template_type != "media" {
            return Err(INVALID);
        }
        // Zalo takes one image per message.
        let [element] = a.payload.elements.as_slice() else {
            return Err(INVALID);
        };
        match (element.media_type.as_str(), &element.attachment_id, &element.url) {
            ("image", Some(id), None) if known(id, false) => Ok(Attached::Image(self.upload_url(id))),
            ("image", None, Some(url)) => Ok(Attached::Image(url.clone())),
            ("sticker", Some(id), None) if id.len() == 20 => Ok(Attached::Sticker(id.clone())),
            _ => Err(INVALID),
        }
    }

    fn upload_url(&self, id: &str) -> String {
        format!("{}/zalo/uploads/{id}", self.base_url)
    }

    fn sent_file(&self, token: &str) -> SentFile {
        let upload = &self.uploads[token];
        let name = upload.file_name.clone().unwrap_or_default();
        SentFile {
            name,
            size: upload.bytes.len(),
            url: self.upload_url(token),
        }
    }

    fn record(&mut self, mut m: Message) -> Message {
        m.message_id = self.next_id("zm");
        if m.src == 0 {
            self.counters.delivered += 1;
        } else if let Some(oa) = self.oas.get_mut(&m.oa_id) {
            let last = oa.last_interaction.entry(m.user_id.clone()).or_insert(m.time);
            *last = (*last).max(m.time);
        }
        self.messages.push(m.clone());
        m
    }

    /// Single use: the old pair stops working as soon as the new one exists.
    fn refresh(&mut self, token: &str, now: DateTime<Utc>) -> Option<(String, String)> {
        let (id, oa) = self.oas.iter_mut().find(|(_, oa)| oa.refresh_token == token)?;
        oa.generation += 1;
        oa.access_token = format!("at-{id}-{}", oa.generation);
        oa.refresh_token = format!("rt-{id}-{}", oa.generation);
        oa.access_expires_at = now + chrono::Duration::seconds(TOKEN_LIFETIME_SECS);
        self.counters.token_refreshes += 1;
        Some((oa.access_token.clone(), oa.refresh_token.clone()))
    }

    /// The admin allowed the app on the consent page: a code for `oa_id`.
    fn grant(&mut self, oa_id: &str, challenge: &str, now: DateTime<Utc>) -> Option<String> {
        if !self.oas.contains_key(oa_id) {
            return None;
        }
        let code = self.next_id("code-");
        self.grants.retain(|_, g| g.expires_at > now);
        self.grants.insert(
            code.clone(),
            Grant {
                oa_id: oa_id.to_string(),
                challenge: challenge.to_string(),
                expires_at: now + chrono::Duration::seconds(CODE_LIFETIME_SECS),
            },
        );
        Some(code)
    }

    /// A code for a new pair of tokens: once, in time, with the verifier of its challenge. Like a renewal, the
    /// OA's tokens before it stop working.
    fn redeem(&mut self, code: &str, verifier: &str, now: DateTime<Utc>) -> Option<(String, String)> {
        let grant = self.grants.remove(code)?;
        if grant.expires_at <= now || challenge_of(verifier) != grant.challenge {
            return None;
        }
        let oa = self.oas.get_mut(&grant.oa_id)?;
        oa.generation += 1;
        oa.access_token = format!("at-{}-{}", grant.oa_id, oa.generation);
        oa.refresh_token = format!("rt-{}-{}", grant.oa_id, oa.generation);
        oa.access_expires_at = now + chrono::Duration::seconds(TOKEN_LIFETIME_SECS);
        Some((oa.access_token.clone(), oa.refresh_token.clone()))
    }

    /// Newest first.
    fn history(&self, oa_id: &str, user_id: &str, offset: usize, count: usize, now: DateTime<Utc>) -> Vec<Value> {
        let visible = now - chrono::Duration::milliseconds(self.settings.history_lag_ms);
        let of_user = |m: &&Message| m.oa_id == oa_id && m.user_id == user_id && m.time <= visible;
        self.messages
            .iter()
            .rev()
            .filter(of_user)
            .skip(offset)
            .take(count)
            .map(history_item)
            .collect()
    }
}

fn history_item(m: &Message) -> Value {
    let (from, to) = if m.src == 0 {
        (&m.oa_id, &m.user_id)
    } else {
        (&m.user_id, &m.oa_id)
    };
    let mut item = json!({
        "src": m.src, "time": m.time.timestamp_millis(), "message_id": m.message_id, "message": m.text,
        "from_id": from, "to_id": to,
        // ASSUMPTION: the docs list no type for a file message.
        "type": if m.image_url.is_some() { "photo" } else if m.file.is_some() { "file" } else if m.sticker_id.is_some() { "sticker" } else { "text" },
    });
    if let Some(url) = &m.image_url {
        item["url"] = json!(url);
        item["thumb"] = json!(url);
    }
    item
}

// --- webhook events ---

/// PKCE S256: Base64 without padding (URL-safe) of SHA-256 of the verifier.
pub fn challenge_of(verifier: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// `X-ZEvent-Signature`: sha256(appId + data + timestamp + OA secret key), `data` being the exact body.
/// ASSUMPTION: sent with the `mac=` prefix, as the docs write it.
fn signature(body: &str, timestamp: &str) -> String {
    let digest = Sha256::digest(format!("{APP_ID}{body}{timestamp}{OA_SECRET}").as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("mac={hex}")
}

/// Returns the body and its timestamp. `base`: where the sticker pictures are, as on Zalo's own server.
fn event_of(m: &Message, base: &str) -> (String, String) {
    let timestamp = Utc::now().timestamp_millis().to_string();
    let kind = match (&m.image_url, &m.file, &m.sticker_id) {
        (Some(_), ..) => "image",
        (_, Some(_), _) => "file",
        (.., Some(_)) => "sticker",
        _ => "text",
    };
    let mut message = json!({ "msg_id": m.message_id });
    if !m.text.is_empty() {
        message["text"] = json!(m.text);
    }
    if let Some(url) = &m.image_url {
        message["attachments"] = json!([{ "type": "image", "payload": { "url": url, "thumbnail": url } }]);
    }
    if let Some(f) = &m.file {
        let extension = f.name.rsplit('.').next();
        message["attachments"] = json!([{ "type": "file", "payload": {
            "size": f.size.to_string(), "name": f.name, "type": extension, "url": f.url,
        }}]);
    }
    if let Some(id) = &m.sticker_id {
        // ASSUMPTION: Zalo sends the sticker's picture as on its own pages.
        let url = format!("{base}/api/emoticon/oasticker?eid={id}&size=130");
        message["attachments"] = json!([{ "type": "sticker", "payload": { "id": id, "url": url } }]);
    }
    if let Some(quoted) = &m.quote_message_id {
        message["quote_msg_id"] = json!(quoted);
    }
    let (by, from, to) = if m.src == 0 {
        ("oa", &m.oa_id, &m.user_id)
    } else {
        ("user", &m.user_id, &m.oa_id)
    };
    let mut sender = json!({ "id": from });
    if let Some(admin) = &m.admin_id {
        sender["admin_id"] = json!(admin);
    }
    let body = json!({
        "app_id": APP_ID, "sender": sender, "recipient": { "id": to }, "event_name": format!("{by}_send_{kind}"),
        "message": message, "timestamp": timestamp,
    });
    (body.to_string(), timestamp)
}

/// Sends the event of a message in the background, with Zalo's retry rule.
fn emit(state: &ZaloData, m: &Message, delay: Duration) {
    let base = state.lock().unwrap().base_url.clone();
    let (body, timestamp) = event_of(m, &base);
    emit_body(state, body, timestamp, delay);
}

/// `user_received_message` or `user_seen_message`. ASSUMPTION: the ids are in `message.msg_ids`.
fn receipt_of(oa: &str, user: &str, seen: bool, ids: &[String]) -> (String, String) {
    let timestamp = Utc::now().timestamp_millis().to_string();
    let name = if seen {
        "user_seen_message"
    } else {
        "user_received_message"
    };
    let body = json!({
        "app_id": APP_ID, "sender": { "id": user }, "recipient": { "id": oa }, "event_name": name,
        "message": { "msg_ids": ids }, "timestamp": timestamp,
    });
    (body.to_string(), timestamp)
}

fn emit_body(state: &ZaloData, body: String, timestamp: String, delay: Duration) {
    let state = state.clone();
    actix_web::rt::spawn(async move {
        tokio::time::sleep(delay).await;
        let client = reqwest::Client::builder()
            .connect_timeout(WEBHOOK_CONNECT_TIMEOUT)
            .timeout(WEBHOOK_TIMEOUT)
            .build()
            .expect("http client");
        for attempt in 0..=WEBHOOK_RETRY_SECS.len() {
            let (url, scale) = {
                let s = state.lock().unwrap();
                let Some(url) = s.settings.webhook_url.clone() else {
                    return;
                };
                if s.webhook_disabled {
                    break;
                }
                (url, s.settings.retry_scale)
            };
            let mut request = client
                .post(url)
                .header("Content-Type", "application/json")
                .header("X-ZEvent-Signature", signature(&body, &timestamp))
                .body(body.clone());
            if attempt > 0 {
                request = request.header("num_retry", attempt.to_string());
            }
            match request.send().await {
                Ok(r) if r.status().as_u16() == 200 => {
                    state.lock().unwrap().counters.webhooks_ok += 1;
                    return;
                }
                Err(e) if e.is_connect() => {
                    let Some(secs) = WEBHOOK_RETRY_SECS.get(attempt) else {
                        state.lock().unwrap().webhook_disabled = true;
                        break;
                    };
                    state.lock().unwrap().counters.webhook_retries += 1;
                    tokio::time::sleep(Duration::from_secs_f64(*secs as f64 * scale)).await;
                }
                // ASSUMPTION, the worst case: an HTTP error or a slow answer is not retried.
                _ => break,
            }
        }
        state.lock().unwrap().counters.webhooks_lost += 1;
    });
}

// --- HTTP ---

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(send)
        .service(upload_image)
        .service(upload_file)
        .service(conversation)
        .service(user_detail)
        .service(access_token)
        .service(permission)
        .service(permission_allow)
        .service(get_oa)
        .service(uploaded)
        .service(admin_message)
        .service(admin_replay)
        .service(admin_receipt)
        .service(admin_config)
        .service(admin_state);
}

fn success(data: Value) -> HttpResponse {
    HttpResponse::Ok().json(json!({ "data": data, "error": 0, "message": "Success" }))
}

fn refuse(state: &ZaloData, (code, message): ApiError) -> HttpResponse {
    *state.lock().unwrap().counters.errors.entry(code).or_default() += 1;
    HttpResponse::Ok().json(json!({ "error": code, "message": message }))
}

/// The call was not executed.
fn injected_failure(state: &ZaloData) -> HttpResponse {
    state.lock().unwrap().counters.injected_failures += 1;
    refuse(state, SEND_FAILED)
}

/// The caller cannot know whether the call was executed: the connection breaks inside the body.
fn broken_answer() -> HttpResponse {
    let parts = [
        Ok(web::Bytes::from_static(b"{\"data\":")),
        Err(std::io::Error::other("connection lost (injected)")),
    ];
    HttpResponse::Ok()
        .content_type("application/json")
        .streaming(stream::iter(parts))
}

/// The start of every API call: fault, token, rate limit. `Err` is the answer to give.
#[allow(clippy::result_large_err)] // a test tool: the size of the answer does not matter
async fn enter(req: &HttpRequest, faults: &Shared, state: &ZaloData) -> Result<(String, Fault), HttpResponse> {
    let fault = next_fault(faults).await;
    if fault == Fault::Down {
        return Err(HttpResponse::ServiceUnavailable().body("<html>503 Service Unavailable</html>"));
    }
    let token = req
        .headers()
        .get("access_token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let authorized = state.lock().unwrap().authorize(token, Utc::now());
    authorized.map(|oa| (oa, fault)).map_err(|e| refuse(state, e))
}

#[post("/v3.0/oa/message/cs")]
async fn send(req: HttpRequest, faults: Shared, state: ZaloData, body: web::Bytes) -> HttpResponse {
    let (oa_id, fault) = match enter(&req, &faults, &state).await {
        Ok(v) => v,
        Err(answer) => return answer,
    };
    let Ok(input) = serde_json::from_slice::<SendRequest>(&body) else {
        return refuse(&state, INVALID);
    };
    let now = Utc::now();
    let checked = state.lock().unwrap().check_send(&oa_id, &input, now);
    let attached = match checked {
        Ok(v) => v,
        Err(e) => return refuse(&state, e),
    };
    if fault == Fault::Fail {
        return injected_failure(&state);
    }
    let (message, echo, free) = {
        let mut s = state.lock().unwrap();
        let last = s.oas[&oa_id].last_interaction[&input.recipient.user_id];
        let (image_url, file, sticker_id) = match attached {
            Some(Attached::Image(url)) => (Some(url), None, None),
            Some(Attached::File(token)) => (None, Some(s.sent_file(&token)), None),
            Some(Attached::Sticker(id)) => (None, None, Some(id)),
            None => (None, None, None),
        };
        let message = s.record(Message {
            message_id: String::new(),
            oa_id,
            user_id: input.recipient.user_id,
            src: 0,
            admin_id: None,
            text: input.message.text,
            image_url,
            file,
            sticker_id,
            quote_message_id: input.message.quote_message_id,
            time: now,
        });
        s.counters.lost_responses += u64::from(fault == Fault::LoseResponse);
        let echo = s.settings.echo.then(|| Duration::from_millis(s.settings.echo_delay_ms));
        (message, echo, now - last <= chrono::Duration::hours(FREE_WINDOW_HOURS))
    };
    if let Some(delay) = echo {
        emit(&state, &message, delay);
    }
    if fault == Fault::LoseResponse {
        return broken_answer();
    }
    let mut data = json!({
        "message_id": message.message_id, "user_id": message.user_id,
        "sent_time": message.time.timestamp_millis().to_string(),
    });
    // After 48 h the message is charged, and the answer has no quota.
    if free {
        data["quota"] = json!({ "quota_type": "reply" });
    }
    success(data)
}

#[post("/v2.0/oa/upload/image")]
async fn upload_image(req: HttpRequest, faults: Shared, state: ZaloData, form: Multipart) -> HttpResponse {
    upload(req, faults, state, form, false).await
}

#[post("/v2.0/oa/upload/file")]
async fn upload_file(req: HttpRequest, faults: Shared, state: ZaloData, form: Multipart) -> HttpResponse {
    upload(req, faults, state, form, true).await
}

async fn upload(req: HttpRequest, faults: Shared, state: ZaloData, mut form: Multipart, as_file: bool) -> HttpResponse {
    let (oa_id, fault) = match enter(&req, &faults, &state).await {
        Ok(v) => v,
        Err(answer) => return answer,
    };
    let limit = if as_file { MAX_FILE_BYTES } else { MAX_IMAGE_BYTES };
    let (mut bytes, mut name) = (web::BytesMut::new(), String::new());
    while let Ok(Some(mut field)) = form.try_next().await {
        let is_file = field.name() == Some("file");
        if let Some(given) = field
            .content_disposition()
            .and_then(|d| d.get_filename())
            .filter(|_| is_file)
        {
            name = given.to_string();
        }
        while let Ok(Some(chunk)) = field.try_next().await {
            // Past the limit the rest is read and dropped.
            if is_file && bytes.len() <= limit {
                bytes.extend_from_slice(&chunk);
            }
        }
    }
    if bytes.len() > limit {
        return refuse(&state, TOO_LARGE);
    }
    let accepted = if as_file {
        let extension = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        FILE_TYPES.contains(&extension.as_str()) && !bytes.is_empty()
    } else {
        bytes.starts_with(&[0xFF, 0xD8, 0xFF]) || bytes.starts_with(b"\x89PNG")
    };
    if !accepted {
        return refuse(&state, INVALID);
    }
    if fault == Fault::Fail {
        return injected_failure(&state);
    }
    let id = {
        let mut s = state.lock().unwrap();
        let used = &mut s.oas.get_mut(&oa_id).expect("authorized OA").uploads;
        (*used < UPLOADS_PER_MONTH).then(|| *used += 1).map(|()| {
            let id = s.next_id("za");
            s.uploads.insert(
                id.clone(),
                Upload {
                    oa_id,
                    file_name: as_file.then_some(name),
                    bytes: bytes.freeze(),
                },
            );
            id
        })
    };
    match id {
        None => refuse(&state, OUT_OF_QUOTA),
        Some(_) if fault == Fault::LoseResponse => broken_answer(),
        Some(id) if as_file => success(json!({ "token": id })),
        Some(id) => success(json!({ "attachment_id": id })),
    }
}

/// `?data={...}`, how Zalo passes parameters to its GET endpoints.
#[derive(Deserialize)]
struct DataQuery {
    data: String,
}

impl DataQuery {
    fn json(&self) -> Value {
        serde_json::from_str(&self.data).unwrap_or_default()
    }
}

/// Zalo's own examples pass `user_id` both as a number and as a string.
fn user_id_of(data: &Value) -> Option<String> {
    match &data["user_id"] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

#[get("/v2.0/oa/conversation")]
async fn conversation(req: HttpRequest, faults: Shared, state: ZaloData, q: web::Query<DataQuery>) -> HttpResponse {
    let oa_id = match enter(&req, &faults, &state).await {
        Ok((oa, _)) => oa,
        Err(answer) => return answer,
    };
    let data = q.json();
    let (Some(user), Some(offset), Some(count)) = (user_id_of(&data), data["offset"].as_u64(), data["count"].as_u64())
    else {
        return refuse(&state, INVALID);
    };
    if !(1..=HISTORY_PAGE).contains(&count) {
        return refuse(&state, TOO_LARGE);
    }
    let items = state
        .lock()
        .unwrap()
        .history(&oa_id, &user, offset as usize, count as usize, Utc::now());
    success(json!(items))
}

#[get("/v3.0/oa/user/detail")]
async fn user_detail(req: HttpRequest, faults: Shared, state: ZaloData, q: web::Query<DataQuery>) -> HttpResponse {
    let oa_id = match enter(&req, &faults, &state).await {
        Ok((oa, _)) => oa,
        Err(answer) => return answer,
    };
    let Some(user) = user_id_of(&q.json()) else {
        return refuse(&state, INVALID);
    };
    let (last, base) = {
        let s = state.lock().unwrap();
        (s.oas[&oa_id].last_interaction.get(&user).copied(), s.base_url.clone())
    };
    let Some(last) = last else {
        return refuse(&state, NEVER_INTERACTED);
    };
    success(json!({
        "user_id": user, "display_name": format!("Khách {user}"), "avatar": format!("{base}/images/avatar-{user}.png"),
        "user_is_follower": false, "user_last_interaction_date": last.format("%d/%m/%Y").to_string(),
    }))
}

#[derive(Deserialize)]
struct TokenForm {
    app_id: String,
    grant_type: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    code_verifier: String,
}

#[post("/v4/oa/access_token")]
async fn access_token(req: HttpRequest, faults: Shared, state: ZaloData, form: web::Form<TokenForm>) -> HttpResponse {
    // ASSUMPTION: the docs show no error answer for this endpoint; the code and the fields are a guess.
    let refused = |name: &str| HttpResponse::Ok().json(json!({ "error": -14014, "error_name": name }));
    let fault = next_fault(&faults).await;
    if fault == Fault::Down {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let secret = req.headers().get("secret_key").and_then(|v| v.to_str().ok());
    if secret != Some(APP_SECRET) || form.app_id != APP_ID {
        return refused("Invalid request");
    }
    let tokens = match form.grant_type.as_str() {
        "refresh_token" => match state.lock().unwrap().refresh(&form.refresh_token, Utc::now()) {
            Some(t) => t,
            None => return refused("Invalid refresh token"),
        },
        "authorization_code" => match state
            .lock()
            .unwrap()
            .redeem(&form.code, &form.code_verifier, Utc::now())
        {
            Some(t) => t,
            None => return refused("Invalid authorization code"),
        },
        _ => return refused("Invalid request"),
    };
    let (access, refresh) = tokens;
    if fault == Fault::LoseResponse {
        return broken_answer(); // the old refresh token is used up: the OA must be connected again
    }
    HttpResponse::Ok().json(
        json!({ "access_token": access, "refresh_token": refresh, "expires_in": TOKEN_LIFETIME_SECS.to_string() }),
    )
}

#[derive(Deserialize)]
struct Consent {
    app_id: String,
    redirect_uri: String,
    code_challenge: String,
    #[serde(default)]
    state: String,
    /// Set by the page's own buttons: the OA chosen.
    oa_id: Option<String>,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Zalo's consent page (`https://oauth.zaloapp.com/v4/oa/permission`): the OA's admin chooses an OA and allows the
/// app. Here every OA of the simulator is offered, with no login.
#[get("/v4/oa/permission")]
async fn permission(state: ZaloData, q: web::Query<Consent>) -> HttpResponse {
    if q.app_id != APP_ID || q.code_challenge.is_empty() || reqwest::Url::parse(&q.redirect_uri).is_err() {
        return HttpResponse::BadRequest().body("app_id, redirect_uri or code_challenge is wrong");
    }
    let mut oas: Vec<String> = state.lock().unwrap().oas.keys().cloned().collect();
    oas.sort();
    let link = |oa: &str| {
        let params = [
            ("app_id", q.app_id.as_str()),
            ("redirect_uri", q.redirect_uri.as_str()),
            ("code_challenge", q.code_challenge.as_str()),
            ("state", q.state.as_str()),
            ("oa_id", oa),
        ];
        reqwest::Url::parse_with_params("http://sim/v4/oa/permission/allow", &params)
            .map(|u| format!("/v4/oa/permission/allow?{}", u.query().unwrap_or_default()))
            .unwrap_or_default()
    };
    let items: String = oas
        .iter()
        .map(|oa| {
            format!(
                r#"<li><a href="{}">Cho phép với OA {}</a></li>"#,
                escape(&link(oa)),
                escape(oa)
            )
        })
        .collect();
    let mut cancel = reqwest::Url::parse(&q.redirect_uri).expect("checked above");
    // ASSUMPTION: what Zalo sends back when the admin refuses is not in the docs.
    cancel
        .query_pairs_mut()
        .append_pair("error", "access_denied")
        .append_pair("state", &q.state);
    let html = format!(
        r#"<!DOCTYPE html><html lang="vi"><meta charset="utf-8"><title>Cấp quyền (mtm-sim)</title>
<body style="font-family:sans-serif;max-width:32rem;margin:3rem auto">
<h1>Ứng dụng {app} xin quyền với Official Account</h1>
<p>Trang giả lập trang cấp quyền của Zalo. Chọn OA:</p><ul>{items}</ul>
<p><a href="{cancel}">Từ chối</a></p></body></html>"#,
        app = escape(&q.app_id),
        cancel = escape(cancel.as_str()),
    );
    HttpResponse::Ok().content_type("text/html; charset=utf-8").body(html)
}

/// "Cho phép": back to the app with a code for the OA, as Zalo does (`?code=&oa_id=&state=`).
#[get("/v4/oa/permission/allow")]
async fn permission_allow(state: ZaloData, q: web::Query<Consent>) -> HttpResponse {
    let (Some(oa), Ok(mut back)) = (q.oa_id.as_deref(), reqwest::Url::parse(&q.redirect_uri)) else {
        return HttpResponse::BadRequest().body("oa_id or redirect_uri is wrong");
    };
    let Some(code) = state.lock().unwrap().grant(oa, &q.code_challenge, Utc::now()) else {
        return HttpResponse::BadRequest().body("no such OA");
    };
    back.query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("oa_id", oa)
        .append_pair("state", &q.state);
    HttpResponse::Found()
        .insert_header(("Location", back.as_str()))
        .finish()
}

/// The OA's own information (`GET /v2.0/oa/getoa`).
#[get("/v2.0/oa/getoa")]
async fn get_oa(req: HttpRequest, faults: Shared, state: ZaloData) -> HttpResponse {
    let oa_id = match enter(&req, &faults, &state).await {
        Ok((oa, _)) => oa,
        Err(answer) => return answer,
    };
    let base = state.lock().unwrap().base_url.clone();
    success(json!({
        "oa_id": oa_id, "name": format!("Cửa hàng {oa_id}"), "description": "",
        "avatar": format!("{base}/images/avatar-{oa_id}.png"), "is_verified": false,
    }))
}

/// What a customer sees when opening an image or a file we sent.
#[get("/zalo/uploads/{id}")]
async fn uploaded(state: ZaloData, id: web::Path<String>) -> HttpResponse {
    match state.lock().unwrap().uploads.get(id.as_str()) {
        Some(u) => HttpResponse::Ok()
            .content_type("application/octet-stream")
            .body(u.bytes.clone()),
        None => HttpResponse::NotFound().finish(),
    }
}

// --- test control ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminMessage {
    oa_id: String,
    user_id: String,
    #[serde(default)]
    text: String,
    image_url: Option<String>,
    /// One of Zalo's stickers.
    sticker_id: Option<String>,
    /// Zalo's id of the message this one answers.
    quote_message_id: Option<String>,
    /// Set: an employee answers in Zalo's own OA page. Not set: the customer writes.
    admin_id: Option<String>,
    /// Backdates the message, to test the 48 h and 7 day windows.
    #[serde(default)]
    hours_ago: i64,
}

#[post("/admin/zalo/message")]
async fn admin_message(state: ZaloData, body: web::Json<AdminMessage>) -> HttpResponse {
    let b = body.into_inner();
    let message = {
        let mut s = state.lock().unwrap();
        if !s.oas.contains_key(&b.oa_id) {
            return HttpResponse::NotFound().json(json!({ "error": "unknown OA" }));
        }
        s.record(Message {
            message_id: String::new(),
            oa_id: b.oa_id,
            user_id: b.user_id,
            src: u8::from(b.admin_id.is_none()),
            admin_id: b.admin_id,
            text: b.text,
            image_url: b.image_url,
            file: None,
            sticker_id: b.sticker_id,
            quote_message_id: b.quote_message_id,
            time: Utc::now() - chrono::Duration::hours(b.hours_ago),
        })
    };
    emit(&state, &message, Duration::ZERO);
    HttpResponse::Ok().json(message)
}

/// Zalo sending the event of a message again, as after a failed connection.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Replay {
    message_id: String,
}

#[post("/admin/zalo/replay")]
async fn admin_replay(state: ZaloData, body: web::Json<Replay>) -> HttpResponse {
    let found = state
        .lock()
        .unwrap()
        .messages
        .iter()
        .find(|m| m.message_id == body.message_id)
        .cloned();
    match found {
        Some(m) => {
            emit(&state, &m, Duration::ZERO);
            HttpResponse::Ok().json(m)
        }
        None => HttpResponse::NotFound().json(json!({ "error": "unknown message" })),
    }
}

/// The customer's phone got (or the customer read) messages of the OA.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminReceipt {
    oa_id: String,
    user_id: String,
    /// `seen` or `received`.
    event: String,
    message_ids: Vec<String>,
}

#[post("/admin/zalo/receipt")]
async fn admin_receipt(state: ZaloData, body: web::Json<AdminReceipt>) -> HttpResponse {
    let b = body.into_inner();
    let seen = match b.event.as_str() {
        "seen" => true,
        "received" => false,
        _ => return HttpResponse::BadRequest().json(json!({ "error": "event must be seen or received" })),
    };
    let (body, timestamp) = receipt_of(&b.oa_id, &b.user_id, seen, &b.message_ids);
    emit_body(&state, body, timestamp, Duration::ZERO);
    HttpResponse::Ok().json(json!({ "sent": true }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsPatch {
    webhook_url: Option<String>,
    retry_scale: Option<f64>,
    rate_limit: Option<u32>,
    echo: Option<bool>,
    echo_delay_ms: Option<u64>,
    history_lag_ms: Option<i64>,
    /// Every access token expires now, as after 25 hours.
    #[serde(default)]
    expire_access_tokens: bool,
    /// Like the app owner turning the webhook on again.
    #[serde(default)]
    enable_webhook: bool,
}

#[post("/admin/zalo/config")]
async fn admin_config(state: ZaloData, patch: web::Json<SettingsPatch>) -> HttpResponse {
    let p = patch.into_inner();
    let mut s = state.lock().unwrap();
    let c = &mut s.settings;
    c.webhook_url = p.webhook_url.or(c.webhook_url.take());
    c.retry_scale = p.retry_scale.unwrap_or(c.retry_scale).clamp(0.0, 1.0);
    c.rate_limit = p.rate_limit.unwrap_or(c.rate_limit);
    c.echo = p.echo.unwrap_or(c.echo);
    c.echo_delay_ms = p.echo_delay_ms.unwrap_or(c.echo_delay_ms);
    c.history_lag_ms = p.history_lag_ms.unwrap_or(c.history_lag_ms);
    if p.expire_access_tokens {
        s.oas.values_mut().for_each(|oa| oa.access_expires_at = Utc::now());
    }
    if p.enable_webhook {
        s.webhook_disabled = false;
    }
    HttpResponse::Ok().json(&s.settings)
}

#[get("/admin/zalo/state")]
async fn admin_state(state: ZaloData) -> HttpResponse {
    let s = state.lock().unwrap();
    HttpResponse::Ok().json(json!({
        "settings": s.settings, "counters": s.counters, "webhookDisabled": s.webhook_disabled, "messages": s.messages,
    }))
}

#[cfg(test)]
mod tests;
