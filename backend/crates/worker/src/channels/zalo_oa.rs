//! Zalo OAs (ADR-012). Zalo has no idempotency key, so after a blind retry the customer could have the message twice:
//! the sender commits `send_started_at` before each part, and a part whose answer was lost is looked up in Zalo's
//! history ([`Channel::find_sent`]). A reply is one Zalo message per image or file ([`part`]).

mod api;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use contracts::{AttachmentDto, AttachmentKind};
use database::{
    media as media_rows,
    outbound::{self, OutboundJob},
};
use media::MediaStore;
use sqlx::PgPool;

use api::{HistoryItem, HistoryKind, MAX_IMAGE_BYTES, MAX_TEXT_CHARS, OutMessage, Uploaded};
pub use api::{ZaloApi, ZaloError};

use super::{Channel, Delivery, Found, SendError, Token};
use crate::sender::short;

const UPLOAD_EXPIRED: &str = "ảnh hoặc file đã tải lên Zalo hết hạn (-100)";

/// What every OA shares: one client, so one request limit per OA however many adapters are made.
pub struct ZaloShared {
    pub api: ZaloApi,
    pub pool: PgPool,
    pub media: MediaStore,
}

/// One OA, with its token: from ZALO_ACCESS_TOKENS, or from the page's sealed credentials.
pub struct ZaloChannel {
    shared: Arc<ZaloShared>,
    oa: String,
    token: Token,
}

impl ZaloChannel {
    pub fn new(shared: Arc<ZaloShared>, oa: &str, token: Token) -> Self {
        Self {
            shared,
            oa: oa.to_string(),
            token,
        }
    }

    /// The name a customer shows on Zalo, from the same request limit as the replies.
    pub async fn customer_name(&self, user: &str) -> Result<Option<String>, ZaloError> {
        self.shared.api.user_name(&self.oa, self.token.expose(), user).await
    }

    #[cfg(test)]
    pub fn token(&self) -> &str {
        self.token.expose()
    }

    async fn read_for_zalo(&self, a: &AttachmentDto) -> Result<(Vec<u8>, &'static str), SendError> {
        let bytes = self.shared.media.read(&a.id).await.map_err(|e| {
            let msg = short(format!("không đọc được tệp {}: {e}", a.id));
            if e.kind() == std::io::ErrorKind::NotFound {
                SendError::Refused(msg)
            } else {
                SendError::NotSent(msg)
            }
        })?;
        if a.kind == AttachmentKind::File {
            // The API has checked the size and the type with the same rules.
            return media::document_type(a.name.as_deref().unwrap_or_default(), &bytes)
                .map(|t| (bytes, t))
                .ok_or_else(|| SendError::Refused("Zalo chỉ nhận file PDF, DOC, DOCX và CSV".into()));
        }
        match media::image_content_type(&bytes) {
            Some(_) if bytes.len() > MAX_IMAGE_BYTES => Err(SendError::Refused(format!(
                "ảnh nặng {:.1} MB, Zalo chỉ nhận tối đa 1 MB",
                bytes.len() as f64 / MAX_IMAGE_BYTES as f64
            ))),
            Some(t @ ("image/jpeg" | "image/png")) => Ok((bytes, t)),
            _ => Err(SendError::Refused("Zalo chỉ nhận ảnh JPG và PNG".into())),
        }
    }

    fn acquire(&self) -> Result<(), SendError> {
        self.shared.api.acquire(&self.oa).map_err(from_zalo)
    }
}

impl Channel for ZaloChannel {
    /// The part's upload, or Zalo's sticker.
    type Ready = Option<Uploaded>;

    fn name(&self) -> &'static str {
        "Zalo"
    }

    fn delivery(&self) -> Delivery {
        Delivery::LookedUp
    }

    fn parts(&self, content: &str, attachments: &[AttachmentDto]) -> usize {
        (usize::from(text_alone(content, attachments)) + attachments.len()).max(1)
    }

    async fn prepare(&self, job: &OutboundJob, n: usize) -> Result<Self::Ready, SendError> {
        let part = part(&job.content, &job.attachments, n);
        if part.text.chars().count() > MAX_TEXT_CHARS {
            return Err(SendError::Refused(format!(
                "tin dài quá {MAX_TEXT_CHARS} ký tự, Zalo không nhận"
            )));
        }
        if n == 0 {
            // All of them before the first one goes out, so the customer does not get half a reply.
            for a in job.attachments.iter().filter(|a| a.kind != AttachmentKind::Sticker) {
                self.read_for_zalo(a).await?;
            }
        }
        let ready = match part.attachment {
            None => None,
            Some(a) => {
                let uploaded = |id| match a.kind {
                    AttachmentKind::Sticker => Some(Uploaded::Sticker(id)),
                    AttachmentKind::Image => Some(Uploaded::Image(id)),
                    AttachmentKind::File => Some(Uploaded::File(id)),
                    AttachmentKind::Location
                    | AttachmentKind::Link
                    | AttachmentKind::Video
                    | AttachmentKind::Audio
                    | AttachmentKind::Unsupported => None,
                };
                let db = |e: sqlx::Error| SendError::NotSent(short(format!("database: {e}")));
                if a.kind == AttachmentKind::Sticker {
                    uploaded(a.id.clone())
                } else if let Some(id) = media_rows::provider_attachment(&self.shared.pool, &a.id)
                    .await
                    .map_err(db)?
                {
                    uploaded(id)
                } else {
                    let (bytes, content_type) = self.read_for_zalo(a).await?;
                    self.acquire()?;
                    let id = self
                        .shared
                        .api
                        .upload(&self.oa, self.token.expose(), bytes, content_type, a.name.as_deref())
                        .await
                        .map_err(from_zalo)?;
                    media_rows::set_provider_attachment(&self.shared.pool, &a.id, Some(&id))
                        .await
                        .map_err(db)?;
                    uploaded(id)
                }
            }
        };
        // The request of the message itself.
        self.acquire()?;
        Ok(ready)
    }

    async fn send(&self, job: &OutboundJob, n: usize, ready: Self::Ready, _key: &str) -> Result<String, SendError> {
        let part = part(&job.content, &job.attachments, n);
        let message = OutMessage {
            text: part.text,
            with: ready.as_ref(),
            quote: job.quoted_id.as_deref(),
        };
        match self
            .shared
            .api
            .send(&self.oa, self.token.expose(), &job.recipient_id, &message)
            .await
        {
            Ok(id) => Ok(id),
            Err(ZaloError::UploadExpired) => {
                if let Some(a) = part.attachment {
                    media_rows::set_provider_attachment(&self.shared.pool, &a.id, None)
                        .await
                        .map_err(|e| SendError::NotSent(short(format!("database: {e}"))))?;
                }
                Err(SendError::NotSent(UPLOAD_EXPIRED.into()))
            }
            Err(e) => Err(from_zalo(e)),
        }
    }

    async fn find_sent(&self, job: &OutboundJob, n: usize, since: DateTime<Utc>) -> Result<Found, SendError> {
        let items = self
            .shared
            .api
            .history(&self.oa, self.token.expose(), &job.recipient_id, since)
            .await
            .map_err(from_zalo)?;
        let ids: Vec<String> = items.iter().filter(|i| i.from_oa).map(|i| i.id.clone()).collect();
        let known = outbound::known_parts(&self.shared.pool, job.conversation_id, &ids)
            .await
            .map_err(|e| SendError::NotSent(short(format!("database: {e}"))))?;
        Ok(find_part(&part(&job.content, &job.attachments, n), &items, &known))
    }
}

fn from_zalo(e: ZaloError) -> SendError {
    match e {
        ZaloError::NotSent(m) => SendError::NotSent(m),
        ZaloError::Limited(wait) => SendError::Limited(wait),
        ZaloError::UploadExpired => SendError::NotSent(UPLOAD_EXPIRED.into()),
        ZaloError::Refused(m) => SendError::Refused(m),
        ZaloError::Unknown(m) => SendError::Unknown(m),
        ZaloError::TokenInvalid(m) => SendError::TokenInvalid(m),
    }
}

/// One Zalo message.
#[derive(Debug, PartialEq)]
struct Part<'a> {
    text: &'a str,
    attachment: Option<&'a AttachmentDto>,
}

/// A file cannot carry a text: then the text is a message of its own.
fn text_alone(text: &str, attachments: &[AttachmentDto]) -> bool {
    !text.is_empty() && attachments.first().is_none_or(|a| a.kind == AttachmentKind::File)
}

/// Part `n` of a reply. The text goes with the first attachment, unless [`text_alone`]. The SQL function
/// `reply_part_count` counts the same way, for the replies started before `messages.delivery_parts` existed.
fn part<'a>(text: &'a str, attachments: &'a [AttachmentDto], n: usize) -> Part<'a> {
    match n.checked_sub(usize::from(text_alone(text, attachments))) {
        None => Part { text, attachment: None },
        Some(i) => Part {
            text: if n == 0 { text } else { "" },
            attachment: attachments.get(i),
        },
    }
}

/// `known` = ids that already belong to another reply. A text is found by its words; a photo, file or sticker only
/// by its kind, which one sent from the OA's Zalo app would share: [`Found::Unsure`], left to the agent.
fn find_part(part: &Part, items: &[HistoryItem], known: &[String]) -> Found {
    // Photos, files and stickers are compared by kind only: the docs do not say what else the history has of them.
    let same = |i: &&HistoryItem| match part.attachment.map(|a| a.kind) {
        Some(AttachmentKind::Image) => i.kind == HistoryKind::Image,
        Some(AttachmentKind::File) => i.kind == HistoryKind::File,
        Some(AttachmentKind::Sticker) => i.kind == HistoryKind::Sticker,
        // The API never puts one in a reply.
        Some(
            AttachmentKind::Location
            | AttachmentKind::Link
            | AttachmentKind::Video
            | AttachmentKind::Audio
            | AttachmentKind::Unsupported,
        ) => false,
        None => i.kind == HistoryKind::Other && i.text.trim() == part.text.trim(),
    };
    let mut matches = items
        .iter()
        .filter(|i| i.from_oa && !known.contains(&i.id))
        .filter(same);
    match (matches.next(), matches.next()) {
        (None, _) => Found::No,
        // A photo sent from the OA's own Zalo app meanwhile would look the same: not taken as this one.
        (Some(_), _) if part.attachment.is_some() => Found::Unsure,
        (Some(one), None) => Found::Yes(one.id.clone()),
        _ => Found::Ambiguous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use HistoryKind::{File, Image, Other, Sticker};

    fn item(id: &str, from_oa: bool, kind: HistoryKind, text: &str) -> HistoryItem {
        HistoryItem {
            id: id.into(),
            from_oa,
            time: Utc::now(),
            kind,
            text: text.into(),
        }
    }

    fn attachment(id: &str, kind: AttachmentKind) -> AttachmentDto {
        AttachmentDto {
            id: id.into(),
            kind,
            ..Default::default()
        }
    }

    #[test]
    fn a_text_goes_with_an_image_but_before_a_file() {
        let image = [
            attachment("i1", AttachmentKind::Image),
            attachment("f1", AttachmentKind::File),
        ];
        assert_eq!(
            part("hi", &image, 0),
            Part {
                text: "hi",
                attachment: Some(&image[0])
            }
        );
        assert_eq!(
            part("hi", &image, 1),
            Part {
                text: "",
                attachment: Some(&image[1])
            }
        );

        let file = [
            attachment("f1", AttachmentKind::File),
            attachment("f2", AttachmentKind::File),
        ];
        assert_eq!(
            part("hi", &file, 0),
            Part {
                text: "hi",
                attachment: None
            }
        );
        assert_eq!(
            part("hi", &file, 1),
            Part {
                text: "",
                attachment: Some(&file[0])
            }
        );
        assert_eq!(
            part("hi", &file, 2),
            Part {
                text: "",
                attachment: Some(&file[1])
            }
        );
        assert_eq!(
            part("", &file, 0),
            Part {
                text: "",
                attachment: Some(&file[0])
            }
        );
        assert_eq!(
            part("hi", &[], 0),
            Part {
                text: "hi",
                attachment: None
            }
        );
    }

    /// Same counts as the SQL function `reply_part_count` (tested in database/tests/media.rs).
    #[test]
    fn one_message_per_attachment_and_one_for_a_text_before_a_file() {
        let count = |text: &str, kinds: &[AttachmentKind]| {
            let a: Vec<_> = kinds.iter().map(|k| attachment("x", *k)).collect();
            let n = (usize::from(text_alone(text, &a)) + a.len()).max(1);
            // Every part but the last has something to send.
            assert!((0..n).all(|i| {
                let p = part(text, &a, i);
                !p.text.is_empty() || p.attachment.is_some() || text.is_empty() && a.is_empty()
            }));
            n
        };
        use AttachmentKind::{File as F, Image as I, Sticker as S};
        assert_eq!(count("hi", &[]), 1);
        assert_eq!(count("", &[]), 1);
        assert_eq!(count("hi", &[I, I, I]), 3);
        assert_eq!(count("", &[F]), 1);
        assert_eq!(count("hi", &[F, I]), 3);
        assert_eq!(count("hi", &[I, F]), 2);
        assert_eq!(count("", &[S]), 1);
    }

    #[test]
    fn a_photo_file_or_sticker_is_never_taken_as_sent() {
        // Only the kind can be compared: one sent from the OA's Zalo app meanwhile would look the same.
        let file = attachment("f1", AttachmentKind::File);
        let part = Part {
            text: "",
            attachment: Some(&file),
        };
        let items = [
            item("p", true, Image, ""),
            item("t", true, Other, ""),
            item("f", true, File, ""),
        ];
        assert_eq!(find_part(&part, &items, &[]), Found::Unsure);
        // Nothing of its kind: not a photo, not a text.
        assert_eq!(find_part(&part, &items[..2], &[]), Found::No);
        // A file of another reply is not this one.
        assert_eq!(find_part(&part, &items, &["f".into()]), Found::No);

        let image = attachment("i1", AttachmentKind::Image);
        let part = Part {
            text: "Dạ đây ạ",
            attachment: Some(&image),
        };
        assert_eq!(find_part(&part, &items, &[]), Found::Unsure);

        let sticker = attachment("s1", AttachmentKind::Sticker);
        let part = Part {
            text: "",
            attachment: Some(&sticker),
        };
        assert_eq!(find_part(&part, &items, &[]), Found::No);
        assert_eq!(
            find_part(
                &part,
                &[item("s", true, Sticker, ""), item("s2", true, Sticker, "")],
                &[]
            ),
            Found::Unsure
        );
    }

    #[test]
    fn finds_our_text_only() {
        let part = Part {
            text: "Dạ còn ạ",
            attachment: None,
        };
        let items = [
            item("c", false, Other, "Dạ còn ạ"),
            item("p", true, Image, "Dạ còn ạ"),
            item("m", true, Other, "Dạ còn ạ "),
        ];
        assert_eq!(find_part(&part, &items, &[]), Found::Yes("m".into()));
        assert_eq!(find_part(&part, &items[..2], &[]), Found::No);
    }

    #[test]
    fn a_message_of_another_reply_is_not_ours() {
        let part = Part {
            text: "ok",
            attachment: None,
        };
        let items = [item("m2", true, Other, "ok"), item("m1", true, Other, "ok")];
        assert_eq!(find_part(&part, &items, &["m1".into()]), Found::Yes("m2".into()));
        assert_eq!(find_part(&part, &items, &["m1".into(), "m2".into()]), Found::No);
        assert_eq!(find_part(&part, &items, &[]), Found::Ambiguous);
    }
}
