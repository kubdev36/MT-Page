//! Graph API client for Messenger (ADR-030), written from Meta's docs (Graph v27.0, read 2026-12-24), not yet tried
//! on a real page. Every call is made with the page's token on `me`, which is the page itself.
//!
//! Meta has no idempotency key. A call ends in one of two ways: an `error` we can read, or [`SendError::Unknown`],
//! after which a message is looked up before it is sent again.

use std::time::Duration;

use chrono::{DateTime, Utc};
use common::AppConfig;
use serde_json::{Value, json};

use super::super::SendError;

/// ASSUMPTION: Meta's docs give no limit for a text; 2000 characters is what Messenger has long taken.
pub const MAX_TEXT_CHARS: usize = 2000;
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// After "too many calls": Meta gives no figures, and counts per page over an hour.
const LIMITED_PAUSE: Duration = Duration::from_secs(60);
/// Messages looked at to find one whose answer was lost: Meta gives the details of the 20 most recent only.
const LOOKUP_MESSAGES: usize = 20;

/// One message of a conversation, as the Conversations API gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    pub id: String,
    /// The page sent it, not the customer.
    pub from_page: bool,
    pub time: DateTime<Utc>,
    pub text: String,
}

/// What goes out as one Messenger message.
pub enum OutMessage<'a> {
    Text {
        text: &'a str,
        /// Meta's id of the message to quote.
        reply_to: Option<&'a str>,
    },
    /// Uploaded with the message, in one call.
    Upload {
        /// `image` or `file`.
        kind: &'static str,
        bytes: Vec<u8>,
        content_type: &'static str,
        name: String,
    },
}

pub struct GraphApi {
    http: reqwest::Client,
    /// Like `https://graph.facebook.com/v27.0`.
    base: String,
}

impl GraphApi {
    pub fn new(cfg: &AppConfig) -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(cfg.platform_timeout)
                .connect_timeout(CONNECT_TIMEOUT)
                // Following a redirect could repeat a send.
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            base: format!(
                "{}/{}",
                cfg.facebook_graph_url.trim_end_matches('/'),
                cfg.facebook_graph_version
            ),
        })
    }

    /// Returns Meta's message id. `metadata` comes back in the echo of the message.
    pub async fn send(
        &self,
        token: &str,
        psid: &str,
        message: OutMessage<'_>,
        metadata: &str,
    ) -> Result<String, SendError> {
        let url = format!("{}/me/messages", self.base);
        let request = match message {
            OutMessage::Text { text, reply_to } => {
                let mut body = json!({
                    "recipient": { "id": psid },
                    "messaging_type": "RESPONSE",
                    "message": { "text": text, "metadata": metadata },
                });
                if let Some(mid) = reply_to {
                    body["reply_to"] = json!({ "mid": mid });
                }
                self.http.post(url).json(&body)
            }
            OutMessage::Upload {
                kind,
                bytes,
                content_type,
                name,
            } => {
                let file = reqwest::multipart::Part::bytes(bytes)
                    .file_name(name)
                    .mime_str(content_type)
                    .map_err(|e| SendError::NotSent(e.to_string()))?;
                let message = json!({
                    "attachment": { "type": kind, "payload": { "is_reusable": false } },
                    "metadata": metadata,
                });
                let form = reqwest::multipart::Form::new()
                    .text("recipient", json!({ "id": psid }).to_string())
                    .text("messaging_type", "RESPONSE")
                    .text("message", message.to_string())
                    .part("filedata", file);
                self.http.post(url).multipart(form)
            }
        };
        let answer = self.call(token, request).await?;
        // "Success" without an id is not proof enough to call it sent.
        answer["message_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| SendError::Unknown("Messenger trả lời thiếu mã tin nhắn".into()))
    }

    /// The page's messages and the customer's since `since`, newest first, from the 20 most recent.
    pub async fn recent(&self, token: &str, psid: &str, since: DateTime<Utc>) -> Result<Vec<Sent>, SendError> {
        let request = self
            .http
            .get(format!("{}/me/conversations", self.base))
            .query(&[("platform", "messenger"), ("user_id", psid)]);
        let answer = self.call(token, request).await?;
        let Some(conversation) = answer["data"][0]["id"].as_str() else {
            return Ok(Vec::new());
        };
        let request = self
            .http
            .get(format!("{}/{conversation}", self.base))
            .query(&[("fields", "messages")]);
        let answer = self.call(token, request).await?;
        let listed = answer["messages"]["data"].as_array().cloned().unwrap_or_default();
        // `created_time` is to the second.
        let since = since - chrono::Duration::seconds(1);
        let mut out = Vec::new();
        for item in listed.iter().take(LOOKUP_MESSAGES) {
            let Some(time) = item["created_time"].as_str().and_then(graph_time) else {
                return Err(SendError::Unknown("không đọc được lịch sử của Messenger".into()));
            };
            if time < since {
                break;
            }
            let id = item["id"].as_str().unwrap_or_default();
            let request = self
                .http
                .get(format!("{}/{id}", self.base))
                .query(&[("fields", "id,created_time,from,to,message")]);
            let detail = self.call(token, request).await?;
            out.push(Sent {
                id: id.to_string(),
                from_page: detail["from"]["id"].as_str() != Some(psid),
                time,
                text: detail["message"].as_str().unwrap_or_default().to_string(),
            });
        }
        Ok(out)
    }

    /// The name the customer shows on Messenger. `Ok(None)`: Meta does not give it (the app has no Advanced Access
    /// to the profile, or the account has a phone number only).
    pub async fn customer_name(&self, token: &str, psid: &str) -> Result<Option<String>, SendError> {
        let request = self
            .http
            .get(format!("{}/{psid}", self.base))
            .query(&[("fields", "first_name,last_name,name")]);
        let answer = self.call(token, request).await?;
        let name = answer["name"].as_str().map(str::to_string).or_else(|| {
            let part = |k: &str| answer[k].as_str().unwrap_or_default().trim().to_string();
            Some(format!("{} {}", part("first_name"), part("last_name")))
        });
        Ok(name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()))
    }

    async fn call(&self, token: &str, request: reqwest::RequestBuilder) -> Result<Value, SendError> {
        // In the query, as in every example of the docs. The address is never logged: a reqwest error is not printed.
        let answer = request.query(&[("access_token", token)]).send().await.map_err(|e| {
            if e.is_connect() {
                SendError::NotSent("không kết nối được tới Messenger".into())
            } else {
                SendError::Unknown("mất kết nối khi chờ Messenger trả lời".into())
            }
        })?;
        let status = answer.status();
        let unreadable = || {
            SendError::Unknown(format!(
                "không đọc được trả lời của Messenger (HTTP {})",
                status.as_u16()
            ))
        };
        let body: Value = answer.json().await.map_err(|_| unreadable())?;
        if body["error"].is_object() {
            let e = &body["error"];
            let (code, subcode) = (e["code"].as_i64().unwrap_or_default(), e["error_subcode"].as_i64());
            tracing::warn!(
                stage = "facebook.error",
                code,
                subcode,
                message = e["message"].as_str(),
                fbtrace_id = e["fbtrace_id"].as_str(),
                "Meta refused a request"
            );
            return Err(classify(code, subcode, e["message"].as_str().unwrap_or_default()));
        }
        if !status.is_success() {
            return Err(unreadable());
        }
        Ok(body)
    }
}

/// Meta's documented codes for Messenger. An unlisted code is refused, never retried: an `error` is still a clear
/// answer.
pub fn classify(code: i64, subcode: Option<i64>, message: &str) -> SendError {
    let both = |text: &str| match subcode {
        Some(s) => format!("{text} ({code}/{s})"),
        None => format!("{text} ({code})"),
    };
    let reason = match (code, subcode) {
        (4 | 17 | 32 | 613, _) | (_, Some(2534040)) => return SendError::Limited(LIMITED_PAUSE),
        // Fixed by connecting the page again (a new token), not by changing the message.
        (190, _) => {
            return SendError::TokenInvalid(both(
                "mã truy cập của page không còn dùng được (đổi mật khẩu, gỡ ứng dụng...), cần kết nối lại page",
            ));
        }
        // Meta says to try again: whether it was sent is not said.
        (1 | 2, _) => return SendError::Unknown(both("Messenger đang lỗi tạm thời")),
        (10, Some(2534022 | 2018278)) => "khách chưa nhắn cho page trong 24 giờ qua nên Messenger không cho gửi",
        (10, Some(2018300)) => "cuộc trò chuyện đang do ứng dụng khác giữ (chuyển giao hội thoại)",
        (551, _) | (10, Some(2018108)) => "khách hiện không nhận được tin của page",
        (200, _) => "ứng dụng chưa có quyền gửi tin cho khách này (ứng dụng chưa được Meta duyệt?)",
        (100, Some(2018109)) => "tệp quá lớn, Messenger không nhận",
        (100, Some(2018001)) => "không tìm thấy khách này trên Messenger",
        (100, Some(2534015)) => "Messenger báo nội dung tin không hợp lệ",
        _ => return SendError::Refused(both(&format!("Messenger từ chối: {message}"))),
    };
    SendError::Refused(both(reason))
}

/// Like `2026-12-24T07:10:06+0000`.
fn graph_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z")
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_errors_are_retried_waited_or_refused_never_guessed() {
        assert_eq!(classify(4, None, ""), SendError::Limited(LIMITED_PAUSE));
        assert_eq!(classify(613, Some(1), ""), SendError::Limited(LIMITED_PAUSE));
        assert_eq!(classify(10, Some(2534040), ""), SendError::Limited(LIMITED_PAUSE));
        assert!(matches!(classify(190, Some(460), ""), SendError::TokenInvalid(m) if m.contains("190/460")));
        assert!(
            matches!(classify(2, None, ""), SendError::Unknown(_)),
            "a send that may have gone out"
        );
        assert!(matches!(classify(10, Some(2534022), ""), SendError::Refused(m) if m.contains("24 giờ")));
        assert!(matches!(classify(10, Some(2018300), ""), SendError::Refused(m) if m.contains("ứng dụng khác")));
        assert!(matches!(classify(551, None, ""), SendError::Refused(m) if m.contains("(551)")));
        assert!(
            matches!(classify(999, Some(7), "Something odd"), SendError::Refused(m) if m.contains("Something odd (999/7)"))
        );
    }

    #[test]
    fn graph_times_are_read_to_the_second() {
        assert_eq!(
            graph_time("2026-12-24T07:10:06+0000").map(|t| t.timestamp()),
            Some(1798096206)
        );
        assert_eq!(graph_time("yesterday"), None);
    }
}
