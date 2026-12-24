//! Messenger-style API on the mock platform (Graph API), written from Meta's docs (read 2026-12-24, Graph API v27.0).
//! As strict as Meta where the docs say so:
//! - no idempotency key: the same request twice = two messages for the customer;
//! - errors are an HTTP error with `{"error": {"message", "type", "code", "error_subcode", "fbtrace_id"}}`;
//! - a reply only within 24 hours of the customer's last message;
//! - events go only to pages subscribed to them (`subscribed_apps`), signed with the app secret.
//!
//! What the docs do not say is marked ASSUMPTION; switches cover the doubtful points (how the signature is computed).

use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};

use actix_multipart::Multipart;
use actix_web::{HttpRequest, HttpResponse, get, post, web};
use chrono::{DateTime, Utc};
use futures::{TryStreamExt, stream};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::platform::{Fault, Shared, next_fault};

/// Test values, not secrets.
pub const APP_ID: &str = "fb-app-test";
pub const APP_SECRET: &str = "fb-app-secret-test";
/// What Meta's docs give as the app of the Page inbox. A message typed there comes back as an echo of this app.
pub const PAGE_INBOX_APP_ID: &str = "263902037430900";

/// ASSUMPTION: the docs give no figure; 2000 is what Meta's older docs said.
const MAX_TEXT_CHARS: usize = 2000;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
const MAX_IMAGES: usize = 30;
const WINDOW_HOURS: i64 = 24;
/// "You can only get details about the 20 most recent messages in the conversation."
const DETAILS_KEPT: usize = 20;
const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(5);
/// "We will immediately try a few more times": ASSUMPTION, 3 more, 1 s apart.
const WEBHOOK_RETRIES: u32 = 3;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Where events go. None: no events.
    pub webhook_url: Option<String>,
    /// Echo events for messages sent through the API.
    pub echo: bool,
    pub echo_delay_ms: u64,
    /// Send API calls per page and minute. ASSUMPTION: Meta publishes no figure.
    pub rate_limit: u32,
    /// The app has Business Asset User Profile Access: the profile API gives names. Without it, `{}`.
    pub profile_access: bool,
    /// How Meta computes the signature, which its docs do not settle: false = the body is sent as UTF-8 and
    /// signed over its escaped form (`\u00e4`), as the docs' text says; true = the body itself is escaped.
    pub body_escaped: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            webhook_url: None,
            echo: true,
            echo_delay_ms: 200,
            rate_limit: 200,
            profile_access: true,
            body_escaped: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    mid: String,
    page_id: String,
    psid: String,
    from_page: bool,
    /// For a page's message: the app that sent it.
    app_id: Option<String>,
    text: String,
    /// As in webhooks: `{type, payload}`.
    attachments: Vec<Value>,
    reply_to: Option<String>,
    metadata: Option<String>,
    time: DateTime<Utc>,
}

struct Page {
    generation: u32,
    token_valid: bool,
    subscribed: Vec<String>,
    window_started: Instant,
    window_requests: u32,
}

impl Page {
    fn token(id: &str, generation: u32) -> String {
        format!("pt-{id}-{generation}")
    }
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counters {
    sent: u64,
    uploads: u64,
    webhooks_ok: u64,
    webhook_retries: u64,
    webhooks_lost: u64,
    /// Events not sent: the page is not subscribed to their field.
    not_subscribed: u64,
    injected_failures: u64,
    lost_responses: u64,
    errors: BTreeMap<i32, u64>,
}

pub struct Messenger {
    settings: Settings,
    base_url: String,
    pages: HashMap<String, Page>,
    /// When each customer of a page last wrote: the 24-hour window.
    last_from_user: HashMap<(String, String), DateTime<Utc>>,
    messages: Vec<Message>,
    uploads: HashMap<String, web::Bytes>,
    counters: Counters,
    seq: u64,
}

type MessengerData = web::Data<Mutex<Messenger>>;

/// Graph's `code`, `error_subcode`, HTTP status and message.
type ApiError = (i32, Option<i32>, u16, &'static str);

const TEMPORARY: ApiError = (
    2,
    None,
    503,
    "An unexpected error has occurred. Please retry your request later.",
);
const RATE_LIMITED: ApiError = (4, None, 400, "Application request limit reached");
const OUTSIDE_WINDOW: ApiError = (
    10,
    Some(2534022),
    400,
    "This message is sent outside of allowed window.",
);
const BAD_PARAM: ApiError = (100, Some(2534015), 400, "Invalid message data");
const NO_USER: ApiError = (100, Some(2018001), 400, "No matching user found");
const TOO_LARGE: ApiError = (100, Some(2018109), 400, "Attachment size exceeds allowable limit");
const DELETED: ApiError = (100, None, 400, "The message has been deleted");
const BAD_TOKEN: ApiError = (190, None, 400, "Invalid OAuth access token.");
const PASSWORD_CHANGED: ApiError = (
    190,
    Some(460),
    400,
    "Error validating access token: The session has been invalidated because the user changed their password.",
);

impl Messenger {
    pub fn new(page_ids: &[String], settings: Settings, base_url: String) -> Self {
        let pages = page_ids
            .iter()
            .map(|id| {
                let page = Page {
                    generation: 1,
                    token_valid: true,
                    subscribed: Vec::new(),
                    window_started: Instant::now(),
                    window_requests: 0,
                };
                (id.clone(), page)
            })
            .collect();
        Self {
            settings,
            base_url,
            pages,
            last_from_user: HashMap::new(),
            messages: Vec::new(),
            uploads: HashMap::new(),
            counters: Counters::default(),
            // Ids stay unique across restarts and resets, as at Meta.
            seq: Utc::now().timestamp_micros() as u64,
        }
    }

    pub fn reset(&mut self) {
        let ids: Vec<String> = self.pages.keys().cloned().collect();
        *self = Self::new(&ids, self.settings.clone(), self.base_url.clone());
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.seq += 1;
        format!("{prefix}{:016x}", self.seq)
    }

    /// The page of a page token.
    fn page_of(&self, token: &str) -> Result<String, ApiError> {
        let (id, page) = self
            .pages
            .iter()
            .find(|(id, p)| Page::token(id, p.generation) == token)
            .ok_or(BAD_TOKEN)?;
        if !page.token_valid {
            return Err(PASSWORD_CHANGED);
        }
        Ok(id.clone())
    }

    fn take_request(&mut self, page_id: &str) -> Result<(), ApiError> {
        let limit = self.settings.rate_limit;
        let page = self.pages.get_mut(page_id).ok_or(BAD_TOKEN)?;
        if page.window_started.elapsed() >= Duration::from_secs(60) {
            page.window_started = Instant::now();
            page.window_requests = 0;
        }
        if page.window_requests >= limit {
            return Err(RATE_LIMITED);
        }
        page.window_requests += 1;
        Ok(())
    }

    fn record(&mut self, mut m: Message) -> Message {
        m.mid = self.next_id("m_");
        if m.from_page {
            self.counters.sent += 1;
        } else {
            let last = self
                .last_from_user
                .entry((m.page_id.clone(), m.psid.clone()))
                .or_insert(m.time);
            *last = (*last).max(m.time);
        }
        self.messages.push(m.clone());
        m
    }

    fn conversation(&self, page_id: &str, psid: &str) -> Vec<&Message> {
        let mut of_user: Vec<&Message> = self
            .messages
            .iter()
            .filter(|m| m.page_id == page_id && m.psid == psid)
            .collect();
        of_user.sort_by_key(|m| std::cmp::Reverse(m.time));
        of_user
    }

    fn upload_url(&self, id: &str) -> String {
        format!("{}/messenger/uploads/{id}", self.base_url)
    }

    fn subscribed(&self, page_id: &str, field: &str) -> bool {
        self.pages
            .get(page_id)
            .is_some_and(|p| p.subscribed.iter().any(|f| f == field))
    }
}

/// One item of `entry[].messaging`, as Meta sends it.
fn messaging_of(m: &Message) -> Value {
    let mut message = json!({ "mid": m.mid });
    if !m.text.is_empty() {
        message["text"] = json!(m.text);
    }
    if !m.attachments.is_empty() {
        message["attachments"] = json!(m.attachments);
    }
    if let Some(mid) = &m.reply_to {
        message["reply_to"] = json!({ "mid": mid, "is_self_reply": false });
    }
    let (from, to) = if m.from_page {
        message["is_echo"] = json!(true);
        message["app_id"] = json!(m.app_id);
        if let Some(meta) = &m.metadata {
            message["metadata"] = json!(meta);
        }
        (&m.page_id, &m.psid)
    } else {
        (&m.psid, &m.page_id)
    };
    json!({ "sender": { "id": from }, "recipient": { "id": to }, "timestamp": m.time.timestamp_millis(),
            "message": message })
}

/// `\uXXXX` (lowercase) for every character past ASCII, as Meta says it signs: the escaped form of the payload.
pub fn escape_unicode(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    for c in body.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// `sha256=` + lowercase hex of HMAC-SHA256 with the app secret.
pub fn signature(signed: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(APP_SECRET.as_bytes()).expect("any key length");
    mac.update(signed.as_bytes());
    let hex: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256={hex}")
}

/// Sends `{object: page, entry: [...]}` in the background, with a few quick retries. `field`: the subscription it
/// needs; an event of a field the page is not subscribed to is not sent.
fn emit(state: &MessengerData, page_id: &str, field: &str, messaging: Value, delay: Duration) {
    let (url, escaped) = {
        let mut s = state.lock().unwrap();
        if !s.subscribed(page_id, field) {
            s.counters.not_subscribed += 1;
            return;
        }
        let Some(url) = s.settings.webhook_url.clone() else {
            return;
        };
        (url, s.settings.body_escaped)
    };
    let body = json!({ "object": "page", "entry": [{ "id": page_id, "time": Utc::now().timestamp_millis(),
                                                     "messaging": [messaging] }] })
    .to_string();
    let (body, signed) = if escaped {
        let e = escape_unicode(&body);
        (e.clone(), e)
    } else {
        let e = escape_unicode(&body);
        (body, e)
    };
    let header = signature(&signed);
    let state = state.clone();
    actix_web::rt::spawn(async move {
        tokio::time::sleep(delay).await;
        let client = reqwest::Client::builder()
            .timeout(WEBHOOK_TIMEOUT)
            .build()
            .expect("http client");
        for attempt in 0..=WEBHOOK_RETRIES {
            let sent = client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("X-Hub-Signature-256", &header)
                .body(body.clone())
                .send()
                .await;
            if matches!(&sent, Ok(r) if r.status().as_u16() == 200) {
                state.lock().unwrap().counters.webhooks_ok += 1;
                return;
            }
            if attempt < WEBHOOK_RETRIES {
                state.lock().unwrap().counters.webhook_retries += 1;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
        state.lock().unwrap().counters.webhooks_lost += 1;
    });
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    // debug_token before `/{id}`: both are two segments.
    cfg.service(debug_token)
        .service(send)
        .service(conversations)
        .service(subscribe)
        .service(subscriptions)
        .service(node)
        .service(uploaded)
        .service(admin_message)
        .service(admin_replay)
        .service(admin_receipt)
        .service(admin_raw)
        .service(admin_token)
        .service(admin_config)
        .service(admin_state);
}

fn refuse(state: &MessengerData, (code, subcode, status, message): ApiError) -> HttpResponse {
    let fbtrace = state.lock().unwrap().next_id("A");
    *state.lock().unwrap().counters.errors.entry(code).or_default() += 1;
    let kind = if code == 190 {
        "OAuthException"
    } else {
        "FacebookApiException"
    };
    let status = actix_web::http::StatusCode::from_u16(status).unwrap_or(actix_web::http::StatusCode::BAD_REQUEST);
    HttpResponse::build(status).json(json!({ "error": {
        "message": message, "type": kind, "code": code, "error_subcode": subcode, "fbtrace_id": fbtrace,
    }}))
}

/// The caller cannot know whether the call was executed: the connection breaks inside the body.
fn broken_answer() -> HttpResponse {
    let parts = [
        Ok(web::Bytes::from_static(b"{\"recipient_id\":")),
        Err(std::io::Error::other("connection lost (injected)")),
    ];
    HttpResponse::Ok()
        .content_type("application/json")
        .streaming(stream::iter(parts))
}

#[derive(Deserialize)]
struct TokenQuery {
    #[serde(default)]
    access_token: String,
}

#[derive(Deserialize)]
struct SendBody {
    recipient: SendRecipient,
    #[serde(default)]
    messaging_type: String,
    message: SendMessage,
    reply_to: Option<MidRef>,
}

#[derive(Deserialize)]
struct SendRecipient {
    id: String,
}

#[derive(Deserialize, Default)]
struct SendMessage {
    #[serde(default)]
    text: String,
    attachment: Option<SendAttachment>,
    #[serde(default)]
    attachments: Vec<SendAttachment>,
    metadata: Option<String>,
}

#[derive(Deserialize)]
struct SendAttachment {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    payload: SendPayload,
}

#[derive(Deserialize, Default)]
struct SendPayload {
    url: Option<String>,
}

#[derive(Deserialize)]
struct MidRef {
    mid: String,
}

/// A file in the same multipart request (`filedata`).
struct FileData {
    bytes: web::Bytes,
}

/// `POST /{version}/{page or me}/messages`: JSON, or multipart with `recipient`, `message` and `filedata`.
#[post("/{ver:v[0-9]+\\.[0-9]+}/{page}/messages")]
async fn send(
    req: HttpRequest,
    path: web::Path<(String, String)>,
    query: web::Query<TokenQuery>,
    faults: Shared,
    state: MessengerData,
    payload: web::Payload,
) -> HttpResponse {
    let fault = next_fault(&faults).await;
    if fault == Fault::Down {
        return HttpResponse::ServiceUnavailable().body("<html>503 Service Unavailable</html>");
    }
    let multipart = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.starts_with("multipart/"));
    let (body, file, form_token) = match read_send(req.headers(), payload, multipart).await {
        Ok(read) => read,
        Err(()) => return refuse(&state, BAD_PARAM),
    };
    let token = form_token.unwrap_or_else(|| query.access_token.clone());
    // Bound first: a guard in the match head would be held through refuse(), which locks again.
    let found = state.lock().unwrap().page_of(&token);
    let page_id = match found {
        Ok(p) => p,
        Err(e) => return refuse(&state, e),
    };
    let path_page = &path.1;
    if path_page != "me" && path_page != &page_id {
        return refuse(&state, BAD_TOKEN);
    }
    if fault == Fault::Fail {
        state.lock().unwrap().counters.injected_failures += 1;
        return refuse(&state, TEMPORARY);
    }
    let taken = state.lock().unwrap().take_request(&page_id);
    if let Err(e) = taken {
        return refuse(&state, e);
    }
    let checked = check_send(&state, &page_id, &body, file);
    let (attachments, text) = match checked {
        Ok(c) => c,
        Err(e) => return refuse(&state, e),
    };
    let (sent, echo, delay) = {
        let mut s = state.lock().unwrap();
        let sent = s.record(Message {
            mid: String::new(),
            page_id: page_id.clone(),
            psid: body.recipient.id.clone(),
            from_page: true,
            app_id: Some(APP_ID.to_string()),
            text,
            attachments,
            reply_to: body.reply_to.as_ref().map(|r| r.mid.clone()),
            metadata: body.message.metadata.clone(),
            time: Utc::now(),
        });
        (sent, s.settings.echo, Duration::from_millis(s.settings.echo_delay_ms))
    };
    if echo {
        emit(&state, &page_id, "message_echoes", messaging_of(&sent), delay);
    }
    if fault == Fault::LoseResponse {
        state.lock().unwrap().counters.lost_responses += 1;
        return broken_answer();
    }
    HttpResponse::Ok().json(json!({ "recipient_id": sent.psid, "message_id": sent.mid }))
}

/// The body as JSON, or the parts of a multipart request (where the token may be a field).
async fn read_send(
    headers: &actix_web::http::header::HeaderMap,
    payload: web::Payload,
    multipart: bool,
) -> Result<(SendBody, Option<FileData>, Option<String>), ()> {
    if !multipart {
        let bytes = payload
            .to_bytes_limited(MAX_FILE_BYTES + 1024 * 1024)
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        return Ok((serde_json::from_slice(&bytes).map_err(|_| ())?, None, None));
    }
    let mut form = Multipart::new(headers, payload);
    let (mut recipient, mut message, mut file, mut token, mut reply_to) = (None, None, None, None, None);
    while let Some(mut field) = form.try_next().await.map_err(|_| ())? {
        let name = field.name().unwrap_or_default().to_string();
        let mut bytes = Vec::new();
        while let Some(chunk) = field.try_next().await.map_err(|_| ())? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > MAX_FILE_BYTES + 1 {
                break;
            }
        }
        let text = || String::from_utf8(bytes.clone()).map_err(|_| ());
        match name.as_str() {
            "recipient" => recipient = Some(serde_json::from_str::<SendRecipient>(&text()?).map_err(|_| ())?),
            "message" => message = Some(serde_json::from_str::<SendMessage>(&text()?).map_err(|_| ())?),
            "reply_to" => reply_to = Some(serde_json::from_str::<MidRef>(&text()?).map_err(|_| ())?),
            "access_token" => token = Some(text()?),
            "filedata" => file = Some(FileData { bytes: bytes.into() }),
            _ => {}
        }
    }
    let body = SendBody {
        recipient: recipient.ok_or(())?,
        messaging_type: "RESPONSE".into(),
        message: message.ok_or(())?,
        reply_to,
    };
    Ok((body, file, token))
}

/// Everything Meta can refuse before sending. Returns the attachments as the echo shows them, and the text.
fn check_send(
    state: &MessengerData,
    page_id: &str,
    body: &SendBody,
    file: Option<FileData>,
) -> Result<(Vec<Value>, String), ApiError> {
    let mut s = state.lock().unwrap();
    let m = &body.message;
    if body.messaging_type != "RESPONSE" {
        // Updates and tagged messages are out of scope of the simulator.
        return Err(BAD_PARAM);
    }
    let psid = &body.recipient.id;
    let last = s
        .last_from_user
        .get(&(page_id.to_string(), psid.clone()))
        .copied()
        .ok_or(NO_USER)?;
    if Utc::now() - last > chrono::Duration::hours(WINDOW_HOURS) {
        return Err(OUTSIDE_WINDOW);
    }
    let mut wanted: Vec<&SendAttachment> = m.attachment.iter().collect();
    wanted.extend(m.attachments.iter());
    // A message is a text or attachments, not both.
    if m.text.trim().is_empty() == wanted.is_empty() {
        return Err(BAD_PARAM);
    }
    if m.text.chars().count() > MAX_TEXT_CHARS {
        return Err(BAD_PARAM);
    }
    if !m.attachments.is_empty()
        && (m.attachment.is_some()
            || m.attachments.len() > MAX_IMAGES
            || m.attachments.iter().any(|a| a.kind != "image"))
    {
        return Err(BAD_PARAM);
    }
    if let Some(r) = &body.reply_to
        && !s
            .messages
            .iter()
            .any(|x| x.mid == r.mid && x.page_id == page_id && &x.psid == psid)
    {
        return Err(BAD_PARAM);
    }
    let mut shown = Vec::new();
    let mut file = file;
    for a in wanted {
        if !["image", "video", "audio", "file"].contains(&a.kind.as_str()) {
            return Err(BAD_PARAM);
        }
        let url = match (&a.payload.url, file.take()) {
            (Some(url), None) => url.clone(),
            (None, Some(f)) => {
                let limit = if a.kind == "image" {
                    MAX_IMAGE_BYTES
                } else {
                    MAX_FILE_BYTES
                };
                if f.bytes.len() > limit {
                    return Err(TOO_LARGE);
                }
                if f.bytes.is_empty() {
                    return Err(BAD_PARAM);
                }
                let id = s.next_id("u");
                s.uploads.insert(id.clone(), f.bytes);
                s.counters.uploads += 1;
                s.upload_url(&id)
            }
            _ => return Err(BAD_PARAM),
        };
        shown.push(json!({ "type": a.kind, "payload": { "url": url } }));
    }
    Ok((shown, m.text.clone()))
}

#[derive(Deserialize)]
struct ConversationsQuery {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    platform: String,
    user_id: Option<String>,
}

/// `GET /{version}/{page}/conversations?platform=messenger&user_id={PSID}`.
#[get("/{ver:v[0-9]+\\.[0-9]+}/{page}/conversations")]
async fn conversations(
    path: web::Path<(String, String)>,
    q: web::Query<ConversationsQuery>,
    faults: Shared,
    state: MessengerData,
) -> HttpResponse {
    if next_fault(&faults).await == Fault::Down {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let found = state.lock().unwrap().page_of(&q.access_token);
    let page_id = match found {
        Ok(p) if path.1 == "me" || path.1 == p => p,
        Ok(_) => return refuse(&state, BAD_TOKEN),
        Err(e) => return refuse(&state, e),
    };
    if q.platform != "messenger" {
        return refuse(&state, BAD_PARAM);
    }
    let s = state.lock().unwrap();
    let mut users: Vec<&String> = s
        .messages
        .iter()
        .filter(|m| m.page_id == page_id && q.user_id.as_ref().is_none_or(|u| &m.psid == u))
        .map(|m| &m.psid)
        .collect();
    users.sort();
    users.dedup();
    let data: Vec<Value> = users
        .into_iter()
        .map(|u| json!({ "id": format!("t_{page_id}_{u}"), "updated_time": s.conversation(&page_id, u)[0].time.to_rfc3339() }))
        .collect();
    HttpResponse::Ok().json(json!({ "data": data }))
}

#[derive(Deserialize)]
struct NodeQuery {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    fields: String,
}

/// `GET /{version}/{id}`: a conversation (`t_...`), a message (`m_...`), or a customer's profile (a PSID).
#[get("/{ver:v[0-9]+\\.[0-9]+}/{id}")]
async fn node(
    path: web::Path<(String, String)>,
    q: web::Query<NodeQuery>,
    faults: Shared,
    state: MessengerData,
) -> HttpResponse {
    if next_fault(&faults).await == Fault::Down {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let found = state.lock().unwrap().page_of(&q.access_token);
    let page_id = match found {
        Ok(p) => p,
        Err(e) => return refuse(&state, e),
    };
    let id = &path.1;
    let s = state.lock().unwrap();
    // The page itself: `me` with a page token.
    if id == "me" || id == &page_id {
        return HttpResponse::Ok().json(json!({ "id": page_id, "name": format!("Page {page_id}") }));
    }
    if let Some(user) = id.strip_prefix(&format!("t_{page_id}_")) {
        if !q.fields.split(',').any(|f| f.trim() == "messages") {
            return HttpResponse::Ok().json(json!({ "id": id }));
        }
        let data: Vec<Value> = s
            .conversation(&page_id, user)
            .iter()
            .map(|m| json!({ "id": m.mid, "created_time": m.time.format("%Y-%m-%dT%H:%M:%S%z").to_string() }))
            .collect();
        return HttpResponse::Ok().json(json!({ "messages": { "data": data }, "id": id }));
    }
    if id.starts_with("m_") {
        let Some(m) = s.messages.iter().find(|m| &m.mid == id && m.page_id == page_id) else {
            drop(s);
            return refuse(&state, BAD_PARAM);
        };
        let recent = s
            .conversation(&page_id, &m.psid)
            .iter()
            .take(DETAILS_KEPT)
            .any(|x| x.mid == m.mid);
        if !recent {
            drop(s);
            return refuse(&state, DELETED);
        }
        let (from, to) = if m.from_page {
            (&m.page_id, &m.psid)
        } else {
            (&m.psid, &m.page_id)
        };
        let mut out = json!({ "id": m.mid, "created_time": m.time.format("%Y-%m-%dT%H:%M:%S%z").to_string(),
                              "from": { "id": from }, "to": { "data": [{ "id": to }] }, "message": m.text });
        if let Some(r) = &m.reply_to {
            out["reply_to"] = json!({ "mid": r, "is_self_reply": false });
        }
        return HttpResponse::Ok().json(out);
    }
    // A customer's profile.
    if !s.last_from_user.contains_key(&(page_id.clone(), id.clone())) {
        drop(s);
        return refuse(&state, NO_USER);
    }
    if !s.settings.profile_access {
        return HttpResponse::Ok().json(json!({}));
    }
    HttpResponse::Ok().json(
        json!({ "id": id, "first_name": "Khách", "last_name": id, "name": format!("Khách {id}"),
                                    "profile_pic": format!("{}/images/avatar-{id}.png", s.base_url) }),
    )
}

#[derive(Deserialize)]
struct SubscribeForm {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    subscribed_fields: String,
}

/// `POST /{version}/{page}/subscribed_apps`, fields as `a,b` or a JSON array, in the query or the form.
#[post("/{ver:v[0-9]+\\.[0-9]+}/{page}/subscribed_apps")]
async fn subscribe(
    path: web::Path<(String, String)>,
    query: web::Query<SubscribeForm>,
    form: Option<web::Form<SubscribeForm>>,
    state: MessengerData,
) -> HttpResponse {
    let form = form.map(|f| f.into_inner());
    let token = form
        .as_ref()
        .map(|f| f.access_token.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or(query.access_token.clone());
    let fields = form
        .as_ref()
        .map(|f| f.subscribed_fields.clone())
        .filter(|f| !f.is_empty())
        .unwrap_or(query.subscribed_fields.clone());
    let found = state.lock().unwrap().page_of(&token);
    let page_id = match found {
        Ok(p) if path.1 == "me" || p == path.1 => p,
        Ok(_) => return refuse(&state, BAD_TOKEN),
        Err(e) => return refuse(&state, e),
    };
    let fields: Vec<String> = serde_json::from_str::<Vec<String>>(&fields).unwrap_or_else(|_| {
        fields
            .split(',')
            .map(|f| f.trim().trim_matches('"').to_string())
            .filter(|f| !f.is_empty())
            .collect()
    });
    if fields.is_empty() {
        return refuse(&state, BAD_PARAM);
    }
    let mut s = state.lock().unwrap();
    let page = s.pages.get_mut(&page_id).expect("page of a token");
    // Fields this simulator does not send are kept too, as Meta keeps them.
    page.subscribed = fields;
    HttpResponse::Ok().json(json!({ "success": true }))
}

#[get("/{ver:v[0-9]+\\.[0-9]+}/{page}/subscribed_apps")]
async fn subscriptions(
    path: web::Path<(String, String)>,
    q: web::Query<TokenQuery>,
    state: MessengerData,
) -> HttpResponse {
    let found = state.lock().unwrap().page_of(&q.access_token);
    let page_id = match found {
        Ok(p) if path.1 == "me" || p == path.1 => p,
        Ok(_) => return refuse(&state, BAD_TOKEN),
        Err(e) => return refuse(&state, e),
    };
    let s = state.lock().unwrap();
    let fields = &s.pages[&page_id].subscribed;
    let data = if fields.is_empty() {
        json!([])
    } else {
        json!([{ "id": APP_ID, "name": "MTMPage test", "subscribed_fields": fields }])
    };
    HttpResponse::Ok().json(json!({ "data": data }))
}

#[derive(Deserialize)]
struct DebugQuery {
    #[serde(default)]
    input_token: String,
    #[serde(default)]
    access_token: String,
}

/// `GET /{version}/debug_token?input_token=...`, asked with the app token `{app id}|{app secret}`.
#[get("/{ver:v[0-9]+\\.[0-9]+}/debug_token")]
async fn debug_token(q: web::Query<DebugQuery>, state: MessengerData) -> HttpResponse {
    if q.access_token != format!("{APP_ID}|{APP_SECRET}") {
        return refuse(&state, BAD_TOKEN);
    }
    let s = state.lock().unwrap();
    let found = s
        .pages
        .iter()
        .find(|(id, p)| Page::token(id, p.generation) == q.input_token);
    let data = match found {
        Some((id, p)) if p.token_valid => json!({
            "app_id": APP_ID, "type": "PAGE", "application": "MTMPage test", "is_valid": true, "expires_at": 0,
            "data_access_expires_at": 0, "profile_id": id,
            "scopes": ["pages_messaging", "pages_manage_metadata", "pages_read_engagement", "pages_show_list"],
        }),
        Some((id, _)) => json!({
            "app_id": APP_ID, "type": "PAGE", "is_valid": false, "expires_at": 0, "profile_id": id,
            "error": { "code": 190, "subcode": 460, "message": PASSWORD_CHANGED.3 },
        }),
        None => json!({ "is_valid": false, "error": { "code": 190, "message": BAD_TOKEN.3 } }),
    };
    HttpResponse::Ok().json(json!({ "data": data }))
}

/// What a customer sees when opening a file we sent.
#[get("/messenger/uploads/{id}")]
async fn uploaded(state: MessengerData, id: web::Path<String>) -> HttpResponse {
    match state.lock().unwrap().uploads.get(id.as_str()) {
        Some(bytes) => HttpResponse::Ok()
            .content_type("application/octet-stream")
            .body(bytes.clone()),
        None => HttpResponse::NotFound().finish(),
    }
}

// --- test control ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminMessage {
    page_id: String,
    psid: String,
    #[serde(default)]
    text: String,
    /// Shortcut for one image.
    image_url: Option<String>,
    /// Shortcut for one sticker, with its picture.
    sticker_id: Option<u64>,
    /// As Meta sends them: `[{type, payload}]`.
    #[serde(default)]
    attachments: Vec<Value>,
    reply_to: Option<String>,
    /// Set: someone of the shop types in the Page inbox (an echo of the inbox's app). Not set: the customer writes.
    #[serde(default)]
    from_inbox: bool,
    #[serde(default)]
    hours_ago: i64,
}

#[post("/admin/messenger/message")]
async fn admin_message(state: MessengerData, body: web::Json<AdminMessage>) -> HttpResponse {
    let b = body.into_inner();
    let message = {
        let mut s = state.lock().unwrap();
        if !s.pages.contains_key(&b.page_id) {
            return HttpResponse::NotFound().json(json!({ "error": "unknown page" }));
        }
        let mut attachments = b.attachments;
        if let Some(url) = b.image_url {
            attachments.push(json!({ "type": "image", "payload": { "url": url } }));
        }
        if let Some(id) = b.sticker_id {
            let url = format!("{}/api/emoticon/oasticker?eid=fb{id}", s.base_url);
            attachments.push(json!({ "type": "sticker", "payload": { "url": url, "sticker_id": id } }));
        }
        s.record(Message {
            mid: String::new(),
            page_id: b.page_id,
            psid: b.psid,
            from_page: b.from_inbox,
            app_id: b.from_inbox.then(|| PAGE_INBOX_APP_ID.to_string()),
            text: b.text,
            attachments,
            reply_to: b.reply_to,
            metadata: None,
            time: Utc::now() - chrono::Duration::hours(b.hours_ago),
        })
    };
    let field = if message.from_page {
        "message_echoes"
    } else {
        "messages"
    };
    emit(&state, &message.page_id, field, messaging_of(&message), Duration::ZERO);
    HttpResponse::Ok().json(message)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Replay {
    mid: String,
}

/// Meta sending the event of a message again.
#[post("/admin/messenger/replay")]
async fn admin_replay(state: MessengerData, body: web::Json<Replay>) -> HttpResponse {
    let found = state
        .lock()
        .unwrap()
        .messages
        .iter()
        .find(|m| m.mid == body.mid)
        .cloned();
    match found {
        Some(m) => {
            let field = if m.from_page { "message_echoes" } else { "messages" };
            emit(&state, &m.page_id, field, messaging_of(&m), Duration::ZERO);
            HttpResponse::Ok().json(m)
        }
        None => HttpResponse::NotFound().json(json!({ "error": "unknown message" })),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminReceipt {
    page_id: String,
    psid: String,
    /// `read` or `delivery`.
    event: String,
    /// Milliseconds; default now.
    watermark: Option<i64>,
    /// Deliveries only: also name the messages (Meta does it sometimes).
    #[serde(default)]
    with_mids: bool,
}

/// The customer's phone got, or the customer read, the page's messages up to `watermark`.
#[post("/admin/messenger/receipt")]
async fn admin_receipt(state: MessengerData, body: web::Json<AdminReceipt>) -> HttpResponse {
    let b = body.into_inner();
    let now = Utc::now().timestamp_millis();
    let watermark = b.watermark.unwrap_or(now);
    let mids: Vec<String> = state
        .lock()
        .unwrap()
        .messages
        .iter()
        .filter(|m| m.page_id == b.page_id && m.psid == b.psid && m.from_page && m.time.timestamp_millis() <= watermark)
        .map(|m| m.mid.clone())
        .collect();
    let (field, key, inner) = match b.event.as_str() {
        "read" => ("message_reads", "read", json!({ "watermark": watermark })),
        "delivery" if b.with_mids => (
            "message_deliveries",
            "delivery",
            json!({ "watermark": watermark, "mids": mids }),
        ),
        "delivery" => ("message_deliveries", "delivery", json!({ "watermark": watermark })),
        _ => return HttpResponse::BadRequest().json(json!({ "error": "event must be read or delivery" })),
    };
    let mut messaging = json!({ "sender": { "id": b.psid }, "recipient": { "id": b.page_id }, "timestamp": now });
    messaging[key] = inner;
    emit(&state, &b.page_id, field, messaging, Duration::ZERO);
    HttpResponse::Ok().json(json!({ "sent": true, "messages": mids.len() }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminRaw {
    page_id: String,
    /// The subscription it needs, e.g. `message_reactions`.
    field: String,
    /// One item of `entry[].messaging`, sent as it is.
    messaging: Value,
}

/// Any event, as given: reactions, edits, handovers, kinds MTMPage does not know.
#[post("/admin/messenger/raw")]
async fn admin_raw(state: MessengerData, body: web::Json<AdminRaw>) -> HttpResponse {
    let b = body.into_inner();
    emit(&state, &b.page_id, &b.field, b.messaging, Duration::ZERO);
    HttpResponse::Ok().json(json!({ "sent": true }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminToken {
    page_id: String,
}

/// An admin of the page gives the app a new page token, as when connecting again: the old one stops working.
#[post("/admin/messenger/token")]
async fn admin_token(state: MessengerData, body: web::Json<AdminToken>) -> HttpResponse {
    let mut s = state.lock().unwrap();
    let Some(page) = s.pages.get_mut(&body.page_id) else {
        return HttpResponse::NotFound().json(json!({ "error": "unknown page" }));
    };
    page.generation += 1;
    page.token_valid = true;
    HttpResponse::Ok().json(json!({ "accessToken": Page::token(&body.page_id, page.generation) }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsPatch {
    webhook_url: Option<String>,
    echo: Option<bool>,
    echo_delay_ms: Option<u64>,
    rate_limit: Option<u32>,
    profile_access: Option<bool>,
    body_escaped: Option<bool>,
    /// Every page token stops working, as when the person who gave them changes their password (190/460).
    #[serde(default)]
    invalidate_tokens: bool,
    /// Meta drops the app's subscription of this page, as after an hour of failing webhooks.
    unsubscribe: Option<String>,
}

#[post("/admin/messenger/config")]
async fn admin_config(state: MessengerData, patch: web::Json<SettingsPatch>) -> HttpResponse {
    let p = patch.into_inner();
    let mut s = state.lock().unwrap();
    let c = &mut s.settings;
    c.webhook_url = p.webhook_url.or(c.webhook_url.take());
    c.echo = p.echo.unwrap_or(c.echo);
    c.echo_delay_ms = p.echo_delay_ms.unwrap_or(c.echo_delay_ms);
    c.rate_limit = p.rate_limit.unwrap_or(c.rate_limit);
    c.profile_access = p.profile_access.unwrap_or(c.profile_access);
    c.body_escaped = p.body_escaped.unwrap_or(c.body_escaped);
    if p.invalidate_tokens {
        s.pages.values_mut().for_each(|page| page.token_valid = false);
    }
    if let Some(page) = p.unsubscribe.and_then(|id| s.pages.get_mut(&id)) {
        page.subscribed.clear();
    }
    HttpResponse::Ok().json(&s.settings)
}

#[get("/admin/messenger/state")]
async fn admin_state(state: MessengerData) -> HttpResponse {
    let s = state.lock().unwrap();
    let pages: BTreeMap<&String, Value> = s
        .pages
        .iter()
        .map(|(id, p)| {
            (
                id,
                json!({ "subscribed": p.subscribed, "tokenValid": p.token_valid, "generation": p.generation }),
            )
        })
        .collect();
    HttpResponse::Ok().json(json!({
        "settings": s.settings, "counters": s.counters, "pages": pages, "messages": s.messages,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_is_lowercase_and_pairs_past_the_basic_plane() {
        assert_eq!(escape_unicode("äöå"), "\\u00e4\\u00f6\\u00e5");
        assert_eq!(escape_unicode("Dạ"), "D\\u1ea1");
        assert_eq!(escape_unicode("👍"), "\\ud83d\\udc4d");
        assert_eq!(escape_unicode("plain {\"a\":1}"), "plain {\"a\":1}");
    }

    #[test]
    fn the_signature_is_hmac_sha256_of_what_is_signed() {
        // From `printf %s {} | openssl dgst -sha256 -hmac fb-app-secret-test`.
        let s = signature("{}");
        assert!(s.starts_with("sha256=") && s.len() == 7 + 64, "{s}");
        assert_eq!(
            s,
            "sha256=7ecdd096694772cfb599cc69f5fcf0abf26ea47303306a5ff6e8676e7a2f0013"
        );
        assert_ne!(signature("{}"), signature("{ }"));
    }
}
