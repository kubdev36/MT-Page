//! Zalo OA API client (ADR-012), written from the official docs (read 2026-12-16), not yet tried on a real OA.
//! Zalo reports errors in the `error` field of an HTTP 200, and has no idempotency key. So every call ends in one of
//! two ways: an `error` we can read, or [`ZaloError::Unknown`], after which a message must not be sent again.

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use common::{AppConfig, ZaloApp};
use serde_json::{Value, json};

pub const MAX_TEXT_CHARS: usize = 2000;
pub const MAX_IMAGE_BYTES: usize = 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// After Zalo itself says "too many requests": something else is using the same limit.
const LIMITED_PAUSE: Duration = Duration::from_secs(10);
/// Zalo returns at most 10 messages per call.
const HISTORY_PAGE: usize = 10;
const HISTORY_PAGES: usize = 3;

#[derive(Debug, PartialEq)]
pub enum ZaloError {
    /// Surely not executed: try again later.
    NotSent(String),
    /// Surely not executed: the OA is at its request limit.
    Limited(Duration),
    /// Surely not executed: the upload is gone, upload it again.
    UploadExpired,
    /// Zalo refused it; the same request cannot succeed. The reason is for the agent.
    Refused(String),
    /// No readable answer, or one that does not tell: it may or may not have been executed.
    Unknown(String),
    /// Surely not executed: Zalo no longer takes the OA's access token. Fixed by connecting the OA again.
    TokenInvalid(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryItem {
    pub id: String,
    pub from_oa: bool,
    pub time: DateTime<Utc>,
    pub kind: HistoryKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryKind {
    Image,
    /// ASSUMPTION: the docs list no type for a file message. If Zalo uses another word, a file whose answer was lost
    /// is not found and is left to the agent; it is never sent twice.
    File,
    Sticker,
    /// Text, and everything the sender does not produce.
    Other,
}

/// Zalo's id of what goes with a message: our upload, or one of Zalo's stickers.
#[derive(Debug, Clone, PartialEq)]
pub enum Uploaded {
    Image(String),
    File(String),
    Sticker(String),
}

#[derive(Default)]
pub struct OutMessage<'a> {
    pub text: &'a str,
    pub with: Option<&'a Uploaded>,
    /// Zalo's id of the message to quote. The docs have it with a text only.
    pub quote: Option<&'a str>,
}

/// One client for every OA: the request limit is counted per OA, each request carries the OA's own token.
pub struct ZaloApi {
    http: reqwest::Client,
    base: String,
    /// Where access tokens are renewed: another host on Zalo.
    oauth: String,
    limiter: RateLimiter,
}

impl ZaloApi {
    pub fn new(cfg: &AppConfig) -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(cfg.platform_timeout)
                .connect_timeout(CONNECT_TIMEOUT)
                // Following a redirect could repeat a send.
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            base: cfg.zalo_api_url.trim_end_matches('/').to_string(),
            oauth: cfg.zalo_oauth_url.trim_end_matches('/').to_string(),
            limiter: RateLimiter::new(cfg.zalo_rate_per_minute),
        })
    }

    /// Takes one request from the OA's limit, or returns how long to wait. Call before every request.
    pub fn acquire(&self, oa: &str) -> Result<(), ZaloError> {
        self.limiter.acquire(oa, Instant::now()).map_err(ZaloError::Limited)
    }

    /// Returns Zalo's message id.
    pub async fn send(&self, oa: &str, token: &str, user: &str, message: &OutMessage<'_>) -> Result<String, ZaloError> {
        let body = message_body(user, message);
        let data = self
            .call(
                oa,
                token,
                self.http.post(format!("{}/v3.0/oa/message/cs", self.base)).json(&body),
            )
            .await?;
        // "Success" without an id is not proof enough to call it sent.
        string(&data["message_id"]).ok_or_else(|| ZaloError::Unknown("Zalo trả lời thiếu mã tin nhắn".into()))
    }

    /// `file_name`: `None` for an image. Returns Zalo's id of the upload. The customer sees nothing yet, so an unknown
    /// outcome only costs one upload.
    pub async fn upload(
        &self,
        oa: &str,
        token: &str,
        bytes: Vec<u8>,
        content_type: &str,
        file_name: Option<&str>,
    ) -> Result<String, ZaloError> {
        let (path, id_field, name) = match file_name {
            Some(name) => ("file", "token", name),
            None if content_type == "image/png" => ("image", "attachment_id", "image.png"),
            None => ("image", "attachment_id", "image.jpg"),
        };
        let file = reqwest::multipart::Part::bytes(bytes)
            .file_name(name.to_string())
            .mime_str(content_type)
            .map_err(|e| ZaloError::NotSent(e.to_string()))?;
        // The name as plain UTF-8, like `curl -F` in Zalo's docs: a percent-encoded one could reach the customer as is.
        let form = reqwest::multipart::Form::new().percent_encode_noop().part("file", file);
        let request = self
            .http
            .post(format!("{}/v2.0/oa/upload/{path}", self.base))
            .multipart(form);
        let data = self.call(oa, token, request).await.map_err(|e| match e {
            ZaloError::Unknown(e) => ZaloError::NotSent(e),
            e => e,
        })?;
        string(&data[id_field]).ok_or_else(|| ZaloError::NotSent("Zalo trả lời thiếu mã tệp đã tải lên".into()))
    }

    /// Messages between the OA and the user since `since`, newest first.
    pub async fn history(
        &self,
        oa: &str,
        token: &str,
        user: &str,
        since: DateTime<Utc>,
    ) -> Result<Vec<HistoryItem>, ZaloError> {
        let mut items = Vec::new();
        for page in 0..HISTORY_PAGES {
            self.acquire(oa)?;
            let data = json!({ "user_id": user, "offset": page * HISTORY_PAGE, "count": HISTORY_PAGE }).to_string();
            let request = self
                .http
                .get(format!("{}/v2.0/oa/conversation", self.base))
                .query(&[("data", data)]);
            let answer = self.call(oa, token, request).await?;
            let batch: Option<Vec<HistoryItem>> = answer.as_array().and_then(|a| a.iter().map(history_item).collect());
            let batch = batch.ok_or_else(|| ZaloError::Unknown("không đọc được lịch sử của Zalo".into()))?;
            let last = batch.len() < HISTORY_PAGE || batch.iter().any(|i| i.time < since);
            items.extend(batch.into_iter().filter(|i| i.time >= since));
            if last {
                break;
            }
        }
        Ok(items)
    }

    /// The name the user shows on Zalo, if any. `Refused`: Zalo will not tell (the user never wrote to the OA).
    /// Only from the spare part of the OA's limit: `Limited` when replies may need it.
    pub async fn user_name(&self, oa: &str, token: &str, user: &str) -> Result<Option<String>, ZaloError> {
        self.limiter
            .acquire_spare(oa, Instant::now())
            .map_err(ZaloError::Limited)?;
        let data = json!({ "user_id": user }).to_string();
        let request = self
            .http
            .get(format!("{}/v3.0/oa/user/detail", self.base))
            .query(&[("data", data)]);
        let answer = self.call(oa, token, request).await?;
        Ok(answer["display_name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string))
    }

    /// A new access token, and the refresh token to use next time: the one given works once. `Unknown`: it may be
    /// used up, so trying it again can be refused.
    pub async fn renew(&self, app: &ZaloApp, refresh_token: &str) -> Result<Renewed, ZaloError> {
        let form = [
            ("app_id", app.app_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        let answer = self
            .http
            .post(format!("{}/v4/oa/access_token", self.oauth))
            .header("secret_key", &app.app_secret)
            .form(&form)
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() {
                    ZaloError::NotSent("không kết nối được tới Zalo".into())
                } else {
                    ZaloError::Unknown("mất kết nối khi chờ Zalo gia hạn mã truy cập".into())
                }
            })?;
        let status = answer.status().as_u16();
        let body: Value = answer
            .json()
            .await
            .map_err(|_| ZaloError::Unknown(format!("không đọc được trả lời của Zalo (HTTP {status})")))?;
        renewed(&body)
    }

    async fn call(&self, oa: &str, token: &str, request: reqwest::RequestBuilder) -> Result<Value, ZaloError> {
        let answer = request.header("access_token", token).send().await.map_err(|e| {
            if e.is_connect() {
                ZaloError::NotSent("không kết nối được tới Zalo".into())
            } else {
                ZaloError::Unknown("mất kết nối khi chờ Zalo trả lời".into())
            }
        })?;
        let status = answer.status().as_u16();
        // Not JSON, or cut off: a proxy or a broken connection answered, not Zalo.
        let unreadable = || ZaloError::Unknown(format!("không đọc được trả lời của Zalo (HTTP {status})"));
        let mut body: Value = answer.json().await.map_err(|_| unreadable())?;
        match body["error"].as_i64() {
            Some(0) => Ok(body["data"].take()),
            Some(code) => {
                let error = classify(code, body["message"].as_str().unwrap_or_default());
                if let ZaloError::Limited(pause) = error {
                    self.limiter.pause(oa, Instant::now() + pause);
                }
                tracing::warn!(
                    stage = "zalo.error",
                    oa,
                    code,
                    message = body["message"].as_str(),
                    "Zalo refused a request"
                );
                Err(error)
            }
            None => Err(unreadable()),
        }
    }
}

fn message_body(user: &str, &OutMessage { text, with, quote }: &OutMessage<'_>) -> Value {
    let mut message = json!({});
    if let Some(id) = quote {
        message["quote_message_id"] = json!(id);
    }
    if !text.is_empty() {
        message["text"] = json!(text);
    }
    let media = |kind: &str, id: &str| {
        json!({ "type": "template", "payload": {
            "template_type": "media", "elements": [{ "media_type": kind, "attachment_id": id }],
        }})
    };
    match with {
        Some(Uploaded::Image(id)) => message["attachment"] = media("image", id),
        Some(Uploaded::Sticker(id)) => message["attachment"] = media("sticker", id),
        Some(Uploaded::File(token)) => message["attachment"] = json!({ "type": "file", "payload": { "token": token } }),
        None => {}
    }
    json!({ "recipient": { "user_id": user }, "message": message })
}

/// Zalo's documented codes. An unlisted code is refused, never retried: an `error` is still a clear answer.
fn classify(code: i64, message: &str) -> ZaloError {
    let reason = match code {
        -32 => return ZaloError::Limited(LIMITED_PAUSE),
        -100 => return ZaloError::UploadExpired,
        // The docs give no details for "Send message failed". Resending would be a bet that nothing was delivered.
        -200 => return ZaloError::Unknown("Zalo báo gửi không thành công (-200)".into()),
        // Fixed by connecting the OA again, not by changing the message.
        -216 | -220 => {
            return ZaloError::TokenInvalid(format!("mã truy cập của OA đã hết hạn, cần kết nối lại OA ({code})"));
        }
        -201 => "Zalo báo nội dung tin không hợp lệ",
        -204 | -205 => "OA đã bị xóa hoặc không tồn tại",
        -210 => "tin vượt giới hạn cho phép của Zalo",
        -211 => "OA đã dùng hết hạn mức của tính năng này",
        -213 => "khách chưa quan tâm OA",
        -217 | -244 => "khách đã chặn hoặc hạn chế nhận tin từ OA",
        -218 => "khách đã nhận đủ số tin cho phép",
        -221 => "OA chưa được xác thực",
        -212 | -223 | -224 | -235 => "gói hoặc quyền của OA chưa cho phép gửi tin này",
        -227 => "tài khoản Zalo của khách bị khóa hoặc không còn hoạt động",
        -230 | -232 => "khách chưa nhắn cho OA trong 7 ngày gần đây nên Zalo không cho gửi",
        -233 => "Zalo không hỗ trợ loại tin này",
        -248 => "tin vi phạm chính sách của Zalo",
        -320 | -321 => "tài khoản Zalo Cloud chưa liên kết hoặc hết tiền",
        _ => return ZaloError::Refused(format!("Zalo từ chối: {message} ({code})")),
    };
    ZaloError::Refused(format!("{reason} ({code})"))
}

/// What Zalo gave for a refresh token.
#[derive(PartialEq)]
pub struct Renewed {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: Duration,
}

impl std::fmt::Debug for Renewed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renewed")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

/// ASSUMPTION: the docs show only the answer that works; an error is taken to come as `error` with a code, as
/// elsewhere. Zalo's OAuth codes are -14xxx (a refresh token, app or secret it does not take): the page must be
/// connected again. Any other code (a request limit, an error on Zalo's side) is tried again later, so a passing
/// fault never makes a director connect every page again. To check against Zalo's real answers (tunnel test).
fn renewed(body: &Value) -> Result<Renewed, ZaloError> {
    if let Some(code) = body["error"].as_i64().filter(|c| *c != 0) {
        let name = body["error_name"]
            .as_str()
            .or(body["message"].as_str())
            .unwrap_or_default();
        return Err(if is_oauth_refusal(code) {
            ZaloError::Refused(format!("{name} ({code})"))
        } else {
            ZaloError::NotSent(format!("Zalo chưa gia hạn được: {name} ({code})"))
        });
    }
    let field = |name: &str| string(&body[name]);
    match (
        field("access_token"),
        field("refresh_token"),
        field("expires_in").and_then(|s| s.parse::<u64>().ok()),
    ) {
        (Some(access_token), Some(refresh_token), Some(secs)) if secs > 0 => Ok(Renewed {
            access_token,
            refresh_token,
            expires_in: Duration::from_secs(secs),
        }),
        // The refresh token may be used up already: not tried again blindly.
        _ => Err(ZaloError::Unknown("Zalo trả lời thiếu mã truy cập mới".into())),
    }
}

fn is_oauth_refusal(code: i64) -> bool {
    (-14999..=-14000).contains(&code)
}

/// Zalo's own examples show the same field both as a string and as a number.
fn string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn history_item(v: &Value) -> Option<HistoryItem> {
    Some(HistoryItem {
        id: string(&v["message_id"])?,
        from_oa: string(&v["src"])? == "0",
        time: DateTime::from_timestamp_millis(string(&v["time"])?.parse().ok()?)?,
        kind: match v["type"].as_str() {
            Some("photo") => HistoryKind::Image,
            Some("file") => HistoryKind::File,
            Some("sticker") => HistoryKind::Sticker,
            _ => HistoryKind::Other,
        },
        text: v["message"].as_str().unwrap_or_default().to_string(),
    })
}

/// At most `per_minute` requests per OA in any 60 s. In memory: with several workers Zalo's -32 is the real limit.
struct RateLimiter {
    per_minute: usize,
    oas: Mutex<HashMap<String, OaRequests>>,
}

#[derive(Default)]
struct OaRequests {
    recent: VecDeque<Instant>,
    paused_until: Option<Instant>,
}

impl RateLimiter {
    fn new(per_minute: usize) -> Self {
        Self {
            per_minute,
            oas: Mutex::default(),
        }
    }

    fn acquire(&self, oa: &str, now: Instant) -> Result<(), Duration> {
        self.acquire_within(oa, now, self.per_minute)
    }

    /// For what can wait (a customer's name): only while the OA has used less than a quarter of its limit, so that
    /// replies, and the history lookups that keep them from going twice, always have the rest.
    fn acquire_spare(&self, oa: &str, now: Instant) -> Result<(), Duration> {
        self.acquire_within(oa, now, self.per_minute / 4)
    }

    fn acquire_within(&self, oa: &str, now: Instant, cap: usize) -> Result<(), Duration> {
        let mut oas = self.oas.lock().unwrap();
        let state = oas.entry(oa.to_string()).or_default();
        if let Some(until) = state.paused_until.filter(|t| *t > now) {
            return Err(until - now);
        }
        while state
            .recent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= RATE_WINDOW)
        {
            state.recent.pop_front();
        }
        match state.recent.front() {
            Some(oldest) if state.recent.len() >= cap => Err(*oldest + RATE_WINDOW - now),
            None if cap == 0 => Err(RATE_WINDOW),
            _ => {
                state.recent.push_back(now);
                Ok(())
            }
        }
    }

    fn pause(&self, oa: &str, until: Instant) {
        self.oas.lock().unwrap().entry(oa.to_string()).or_default().paused_until = Some(until);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renewal_answer_is_read_or_refused_never_guessed() {
        let ok = renewed(&json!({ "access_token": "a2", "refresh_token": "r2", "expires_in": "90000" })).unwrap();
        assert_eq!((ok.access_token.as_str(), ok.refresh_token.as_str()), ("a2", "r2"));
        assert_eq!(ok.expires_in, Duration::from_secs(90000));
        assert!(!format!("{ok:?}").contains("a2"), "never printed");
        assert!(matches!(
            renewed(&json!({ "error": -14014, "error_name": "Invalid refresh token" })),
            Err(ZaloError::Refused(r)) if r.contains("-14014")
        ));
        // Not an OAuth refusal: a limit or an error on Zalo's side passes, tried again later.
        for code in [-32, -1, -500] {
            assert!(
                matches!(
                    renewed(&json!({ "error": code, "message": "busy" })),
                    Err(ZaloError::NotSent(_))
                ),
                "{code}"
            );
        }
        assert!(matches!(
            renewed(&json!({ "access_token": "a2" })),
            Err(ZaloError::Unknown(_))
        ));
    }

    #[test]
    fn what_can_wait_takes_only_a_quarter_of_the_limit() {
        let (l, t) = (RateLimiter::new(8), Instant::now());
        assert_eq!(l.acquire_spare("a", t), Ok(()));
        assert_eq!(l.acquire_spare("a", t), Ok(()));
        assert!(l.acquire_spare("a", t).is_err());
        for _ in 0..6 {
            assert_eq!(l.acquire("a", t), Ok(()), "replies still have the rest");
        }
        assert!(l.acquire("a", t).is_err());
        assert!(RateLimiter::new(3).acquire_spare("b", t).is_err(), "no quarter of 3");
    }

    #[test]
    fn limiter_counts_any_60_seconds_per_oa() {
        let (l, t) = (RateLimiter::new(2), Instant::now());
        let at = |s| t + Duration::from_secs(s);
        assert_eq!(l.acquire("a", at(0)), Ok(()));
        assert_eq!(l.acquire("a", at(50)), Ok(()));
        assert_eq!(l.acquire("a", at(55)), Err(Duration::from_secs(5)));
        assert_eq!(l.acquire("b", at(55)), Ok(()));
        assert_eq!(l.acquire("a", at(60)), Ok(()));
        assert_eq!(l.acquire("a", at(61)), Err(Duration::from_secs(49)));
    }

    #[test]
    fn limiter_pauses_one_oa() {
        let (l, t) = (RateLimiter::new(5), Instant::now());
        l.pause("a", t + Duration::from_secs(10));
        assert_eq!(l.acquire("a", t), Err(Duration::from_secs(10)));
        assert_eq!(l.acquire("b", t), Ok(()));
        assert_eq!(l.acquire("a", t + Duration::from_secs(10)), Ok(()));
    }

    #[test]
    fn codes_are_retried_only_when_retrying_can_help() {
        assert_eq!(classify(-32, ""), ZaloError::Limited(LIMITED_PAUSE));
        assert_eq!(classify(-100, ""), ZaloError::UploadExpired);
        assert!(matches!(classify(-220, ""), ZaloError::TokenInvalid(_)));
        assert!(matches!(classify(-216, ""), ZaloError::TokenInvalid(_)));
        assert!(matches!(classify(-200, ""), ZaloError::Unknown(_)));
        assert!(matches!(classify(-230, ""), ZaloError::Refused(r) if r.contains("7 ngày")));
        assert!(matches!(classify(-999, "new rule"), ZaloError::Refused(r) if r.contains("new rule")));
    }

    #[test]
    fn body_has_one_image_and_its_caption() {
        let image = Uploaded::Image("att".into());
        let body = |text: &str, with: Option<&Uploaded>| {
            message_body(
                "u1",
                &OutMessage {
                    text,
                    with,
                    quote: None,
                },
            )
        };
        let b = body("Dạ đây ạ", Some(&image));
        assert_eq!(b["recipient"]["user_id"], "u1");
        assert_eq!(b["message"]["text"], "Dạ đây ạ");
        assert_eq!(
            b["message"]["attachment"]["payload"]["elements"][0]["attachment_id"],
            "att"
        );
        assert!(body("", Some(&image))["message"].get("text").is_none());
        assert!(body("hi", None)["message"].get("attachment").is_none());
        let quoting = message_body(
            "u1",
            &OutMessage {
                text: "hi",
                quote: Some("m1"),
                ..Default::default()
            },
        );
        assert_eq!(quoting["message"], json!({ "text": "hi", "quote_message_id": "m1" }));
        let file = body("", Some(&Uploaded::File("tok".into())));
        assert_eq!(
            file["message"],
            json!({ "attachment": { "type": "file", "payload": { "token": "tok" } } })
        );
        let sticker = body("", Some(&Uploaded::Sticker("stk".into())));
        assert_eq!(
            sticker["message"]["attachment"]["payload"]["elements"],
            json!([{ "media_type": "sticker", "attachment_id": "stk" }])
        );
    }

    #[test]
    fn history_accepts_numbers_as_strings() {
        let item = history_item(&json!({ "src": "0", "time": "1765850000000", "message_id": "m1", "type": "photo" }));
        let item = item.expect("parse");
        assert!(item.from_oa && item.kind == HistoryKind::Image && item.text.is_empty());
        assert!(history_item(&json!({ "src": 0, "message_id": "m1" })).is_none());
    }
}
