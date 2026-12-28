//! Facebook pages, on Messenger (ADR-030). A Messenger message is a text or one attachment, so a reply is its text,
//! then one message per image or file ([`part`]). Meta has no idempotency key: as for Zalo, the sender commits
//! `send_started_at` before each part, and a part whose answer was lost is looked up in the conversation
//! ([`Channel::find_sent`]). Each message carries the reply's key and part in `metadata`, which comes back in its
//! echo.
//!
//! Meta takes a reply within 24 hours of the customer's last message only; later, it refuses it, and the agent
//! reads why.

mod api;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use contracts::{AttachmentDto, AttachmentKind};
use database::outbound::{self, OutboundJob};
use media::MediaStore;
use sqlx::PgPool;

pub use api::GraphApi;
use api::{MAX_FILE_BYTES, MAX_IMAGE_BYTES, MAX_TEXT_CHARS, OutMessage, Sent};

use super::{Channel, Delivery, Found, SendError, Token};
use crate::sender::short;

/// What every page shares.
pub struct FacebookShared {
    pub api: GraphApi,
    pub pool: PgPool,
    pub media: MediaStore,
}

/// One page, with its page token.
pub struct FacebookChannel {
    shared: Arc<FacebookShared>,
    token: Token,
}

impl FacebookChannel {
    pub fn new(shared: Arc<FacebookShared>, token: Token) -> Self {
        Self { shared, token }
    }

    /// The name a customer shows on Messenger.
    pub async fn customer_name(&self, psid: &str) -> Result<Option<String>, SendError> {
        self.shared.api.customer_name(self.token.expose(), psid).await
    }

    #[cfg(test)]
    pub fn token(&self) -> &str {
        self.token.expose()
    }

    /// The file as Messenger takes it: `image` or `file`, its type and name.
    async fn read(&self, a: &AttachmentDto) -> Result<OutMessage<'static>, SendError> {
        if a.kind == AttachmentKind::Sticker {
            return Err(SendError::Refused("Messenger không gửi được sticker của Zalo".into()));
        }
        let bytes = self.shared.media.read(&a.id).await.map_err(|e| {
            let msg = short(format!("không đọc được tệp {}: {e}", a.id));
            if e.kind() == std::io::ErrorKind::NotFound {
                SendError::Refused(msg)
            } else {
                SendError::NotSent(msg)
            }
        })?;
        let mb = |n: usize| n as f64 / (1024.0 * 1024.0);
        if a.kind == AttachmentKind::File {
            if bytes.len() > MAX_FILE_BYTES {
                return Err(SendError::Refused(format!(
                    "file nặng {:.1} MB, Messenger chỉ nhận tối đa 25 MB",
                    mb(bytes.len())
                )));
            }
            let name = a.name.clone().unwrap_or_else(|| "file".into());
            let content_type = media::document_type(&name, &bytes).unwrap_or("application/octet-stream");
            return Ok(OutMessage::Upload {
                kind: "file",
                bytes,
                content_type,
                name,
            });
        }
        match media::image_content_type(&bytes) {
            Some(_) if bytes.len() > MAX_IMAGE_BYTES => Err(SendError::Refused(format!(
                "ảnh nặng {:.1} MB, Messenger chỉ nhận tối đa 8 MB",
                mb(bytes.len())
            ))),
            Some(content_type @ ("image/jpeg" | "image/png" | "image/gif")) => Ok(OutMessage::Upload {
                kind: "image",
                bytes,
                content_type,
                name: format!("image.{}", content_type.trim_start_matches("image/")),
            }),
            _ => Err(SendError::Refused("Messenger chỉ nhận ảnh JPG, PNG và GIF".into())),
        }
    }
}

impl Channel for FacebookChannel {
    /// The part's file, read.
    type Ready = Option<OutMessage<'static>>;

    fn name(&self) -> &'static str {
        "Messenger"
    }

    fn delivery(&self) -> Delivery {
        Delivery::LookedUp
    }

    fn parts(&self, content: &str, attachments: &[AttachmentDto]) -> usize {
        (usize::from(has_text(content)) + attachments.len()).max(1)
    }

    async fn prepare(&self, job: &OutboundJob, n: usize) -> Result<Self::Ready, SendError> {
        if job.content.chars().count() > MAX_TEXT_CHARS {
            return Err(SendError::Refused(format!(
                "tin dài quá {MAX_TEXT_CHARS} ký tự, Messenger không nhận"
            )));
        }
        if n == 0 {
            // All of them before the first one goes out, so the customer does not get half a reply.
            for a in job.attachments.iter() {
                self.read(a).await?;
            }
        }
        match part(&job.content, &job.attachments, n) {
            Part::Text(_) => Ok(None),
            Part::Attachment(a) => self.read(a).await.map(Some),
        }
    }

    async fn send(&self, job: &OutboundJob, n: usize, ready: Self::Ready, key: &str) -> Result<String, SendError> {
        let message = match (part(&job.content, &job.attachments, n), ready) {
            (Part::Text(text), _) => OutMessage::Text {
                text,
                reply_to: job.quoted_id.as_deref().filter(|_| job.attachments.is_empty()),
            },
            (Part::Attachment(_), Some(upload)) => upload,
            (Part::Attachment(a), None) => {
                return Err(SendError::NotSent(format!("tệp {} chưa được đọc", a.id)));
            }
        };
        let metadata = format!("{key}#{n}");
        self.shared
            .api
            .send(self.token.expose(), &job.recipient_id, message, &metadata)
            .await
    }

    async fn find_sent(&self, job: &OutboundJob, n: usize, since: DateTime<Utc>) -> Result<Found, SendError> {
        let items = self
            .shared
            .api
            .recent(self.token.expose(), &job.recipient_id, since)
            .await?;
        let ids: Vec<String> = items.iter().filter(|i| i.from_page).map(|i| i.id.clone()).collect();
        let known = outbound::known_parts(&self.shared.pool, job.conversation_id, &ids)
            .await
            .map_err(|e| SendError::NotSent(short(format!("database: {e}"))))?;
        Ok(find_part(&part(&job.content, &job.attachments, n), &items, &known))
    }
}

/// One Messenger message.
#[derive(Debug, PartialEq)]
enum Part<'a> {
    Text(&'a str),
    Attachment(&'a AttachmentDto),
}

fn has_text(text: &str) -> bool {
    !text.trim().is_empty()
}

/// Part `n` of a reply: the text first, then each attachment. A reply without either is an empty text, which Meta
/// refuses; the API never makes one.
fn part<'a>(text: &'a str, attachments: &'a [AttachmentDto], n: usize) -> Part<'a> {
    match n.checked_sub(usize::from(has_text(text))) {
        Some(i) if i < attachments.len() => Part::Attachment(&attachments[i]),
        _ => Part::Text(text),
    }
}

/// `known` = ids that already belong to another reply. The Conversations API has no metadata: a text is found by
/// its words. An attachment is only a message of the page without words, which one sent from the Page's own inbox
/// would look like too: [`Found::Unsure`], left to the agent.
fn find_part(part: &Part, items: &[Sent], known: &[String]) -> Found {
    let same = |i: &&Sent| match part {
        Part::Text(text) => i.text.trim() == text.trim(),
        Part::Attachment(_) => i.text.trim().is_empty(),
    };
    let mut matches = items
        .iter()
        .filter(|i| i.from_page && !known.contains(&i.id))
        .filter(same);
    match (matches.next(), matches.next()) {
        (None, _) => Found::No,
        // Any message of the page without words, from the Page's own inbox too, would look the same.
        (Some(_), _) if matches!(part, Part::Attachment(_)) => Found::Unsure,
        (Some(one), None) => Found::Yes(one.id.clone()),
        _ => Found::Ambiguous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment(id: &str, kind: AttachmentKind) -> AttachmentDto {
        AttachmentDto {
            id: id.into(),
            kind,
            ..Default::default()
        }
    }

    fn sent(id: &str, from_page: bool, text: &str) -> Sent {
        Sent {
            id: id.into(),
            from_page,
            time: Utc::now(),
            text: text.into(),
        }
    }

    #[test]
    fn the_text_goes_first_then_one_message_per_attachment() {
        let a = [
            attachment("i1", AttachmentKind::Image),
            attachment("f1", AttachmentKind::File),
        ];
        assert_eq!(part("hi", &a, 0), Part::Text("hi"));
        assert_eq!(part("hi", &a, 1), Part::Attachment(&a[0]));
        assert_eq!(part("hi", &a, 2), Part::Attachment(&a[1]));
        assert_eq!(part("", &a, 0), Part::Attachment(&a[0]));
        assert_eq!(part("  ", &a, 1), Part::Attachment(&a[1]));
        assert_eq!(part("hi", &[], 0), Part::Text("hi"));

        let count = |text: &str, n: usize| (usize::from(has_text(text)) + n).max(1);
        assert_eq!(count("hi", 0), 1);
        assert_eq!(count("", 0), 1);
        assert_eq!(count("hi", 3), 4);
        assert_eq!(count("", 2), 2);
    }

    #[test]
    fn a_lost_text_is_found_by_its_words_an_attachment_never() {
        let items = [
            sent("c", false, "Dạ còn ạ"),
            sent("p", true, ""),
            sent("m", true, "Dạ còn ạ "),
        ];
        assert_eq!(find_part(&Part::Text("Dạ còn ạ"), &items, &[]), Found::Yes("m".into()));
        assert_eq!(find_part(&Part::Text("Dạ còn ạ"), &items[..2], &[]), Found::No);
        let image = attachment("i1", AttachmentKind::Image);
        // A message of the page without words: maybe this one, maybe one from the Page's own inbox.
        assert_eq!(find_part(&Part::Attachment(&image), &items, &[]), Found::Unsure);
        assert_eq!(find_part(&Part::Attachment(&image), &items, &["p".into()]), Found::No);
        let twice = [sent("m2", true, "ok"), sent("m1", true, "ok")];
        assert_eq!(
            find_part(&Part::Text("ok"), &twice, &["m1".into()]),
            Found::Yes("m2".into())
        );
        assert_eq!(find_part(&Part::Text("ok"), &twice, &[]), Found::Ambiguous);
    }
}
