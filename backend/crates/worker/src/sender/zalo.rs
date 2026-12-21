//! Replies of Zalo OAs (ADR-012). Zalo has no idempotency key, so after a blind retry the customer could have the
//! message twice. One claim does one step: send the next part of a reply (`begin_send` first), or, when
//! `send_started_at` is already set (answer lost, or the worker died), look that part up in Zalo's history.

use std::time::Duration;

use chrono::{DateTime, Utc};
use contracts::{AttachmentDto, AttachmentKind};
use database::{
    media as media_rows,
    outbound::{self, OutboundJob},
};

use super::{Sender, backoff, short};
use crate::zalo::{HistoryItem, HistoryKind, MAX_IMAGE_BYTES, MAX_TEXT_CHARS, OutMessage, Uploaded, ZaloError};

/// When to look: after the answer was lost, then after each lookup that did not find it. About 14 s in all.
const CHECK_DELAYS: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(4),
    Duration::from_secs(5),
];
/// The history itself cannot be read: try again after this, but do not hold the conversation back forever.
const CHECK_RETRY: Duration = Duration::from_secs(5);
const CHECK_GIVE_UP: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
/// Our clock may be ahead of Zalo's.
const CLOCK_SKEW: chrono::TimeDelta = chrono::TimeDelta::seconds(5);

/// One Zalo message.
#[derive(Debug, PartialEq)]
struct Part<'a> {
    text: &'a str,
    attachment: Option<&'a AttachmentDto>,
}

/// Part `n` of a reply. The text goes with the first attachment, but a file cannot carry one: then the text is a part
/// of its own. Same rule as the SQL function `reply_part_count`.
fn part<'a>(text: &'a str, attachments: &'a [AttachmentDto], n: usize) -> Part<'a> {
    let text_alone = !text.is_empty() && attachments.first().is_none_or(|a| a.kind == AttachmentKind::File);
    match n.checked_sub(usize::from(text_alone)) {
        None => Part { text, attachment: None },
        Some(i) => Part {
            text: if n == 0 { text } else { "" },
            attachment: attachments.get(i),
        },
    }
}

fn next_part(job: &OutboundJob) -> Part<'_> {
    part(&job.content, &job.attachments, job.provider_part_ids.len())
}

#[derive(Debug, PartialEq)]
enum Found {
    Yes(String),
    No,
    /// Several new messages look like it.
    Ambiguous,
}

/// `known` = ids that already belong to another reply.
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
        (Some(one), None) => Found::Yes(one.id.clone()),
        _ => Found::Ambiguous,
    }
}

type Recorded = Result<bool, sqlx::Error>;

impl Sender {
    pub(super) async fn deliver_zalo(&self, job: &OutboundJob) -> Recorded {
        match job.send_started_at {
            Some(started) => self.check_part(job, started).await,
            None => self.send_part(job).await,
        }
    }

    async fn send_part(&self, job: &OutboundJob) -> Recorded {
        let part = next_part(job);
        let ready = match self.prepare(job, &part).await {
            Ok(attachment) => self.zalo.acquire(&job.channel_id).map(|()| attachment),
            Err(e) => Err(e),
        };
        let attachment = match ready {
            Ok(v) => v,
            Err(e) => return self.not_sent(job, &part, e).await,
        };
        if !outbound::begin_send(&self.pool, job.id, &self.claimer).await? {
            return Ok(false);
        }
        let message = OutMessage {
            text: part.text,
            with: attachment.as_ref(),
            quote: job.quoted_id.as_deref(),
        };
        match self.zalo.send(&job.channel_id, &job.recipient_id, &message).await {
            Ok(id) => {
                self.fault_after_send(&job.message_key()).await;
                tracing::info!(stage = "outbound.sent", message_key = %job.message_key(), trace_id = %job.trace_id,
                    attempt = job.delivery_attempts, part = job.provider_part_ids.len() + 1, provider_message_id = %id);
                outbound::mark_part_sent(&self.pool, job.id, &self.claimer, &id).await
            }
            Err(ZaloError::Unknown(e)) => {
                tracing::warn!(stage = "outbound.unknown", message_key = %job.message_key(), trace_id = %job.trace_id,
                    error = %e, "outcome unknown, checking Zalo's history before anything else");
                let error = format!("{e}; đang kiểm tra trong lịch sử Zalo");
                outbound::schedule_check(&self.pool, job.id, &self.claimer, 0, &error, CHECK_DELAYS[0]).await
            }
            Err(e) => self.not_sent(job, &part, e).await,
        }
    }

    /// Everything that can fail before the customer may get anything. Returns the part's upload.
    async fn prepare(&self, job: &OutboundJob, part: &Part<'_>) -> Result<Option<Uploaded>, ZaloError> {
        if part.text.chars().count() > MAX_TEXT_CHARS {
            return Err(ZaloError::Refused(format!(
                "tin dài quá {MAX_TEXT_CHARS} ký tự, Zalo không nhận"
            )));
        }
        if job.provider_part_ids.is_empty() {
            // All of them before the first one goes out, so the customer does not get half a reply.
            for a in job.attachments.iter().filter(|a| a.kind != AttachmentKind::Sticker) {
                self.read_for_zalo(a).await?;
            }
        }
        let Some(a) = part.attachment else { return Ok(None) };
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
        if a.kind == AttachmentKind::Sticker {
            return Ok(uploaded(a.id.clone()));
        }
        let db = |e: sqlx::Error| ZaloError::NotSent(short(format!("database: {e}")));
        if let Some(id) = media_rows::provider_attachment(&self.pool, &a.id).await.map_err(db)? {
            return Ok(uploaded(id));
        }
        let (bytes, content_type) = self.read_for_zalo(a).await?;
        self.zalo.acquire(&job.channel_id)?;
        let id = self
            .zalo
            .upload(&job.channel_id, bytes, content_type, a.name.as_deref())
            .await?;
        media_rows::set_provider_attachment(&self.pool, &a.id, Some(&id))
            .await
            .map_err(db)?;
        Ok(uploaded(id))
    }

    async fn read_for_zalo(&self, a: &AttachmentDto) -> Result<(Vec<u8>, &'static str), ZaloError> {
        let bytes = self.media.read(&a.id).await.map_err(|e| {
            let msg = short(format!("không đọc được tệp {}: {e}", a.id));
            if e.kind() == std::io::ErrorKind::NotFound {
                ZaloError::Refused(msg)
            } else {
                ZaloError::NotSent(msg)
            }
        })?;
        if a.kind == AttachmentKind::File {
            // The API has checked the size and the type with the same rules.
            return media::document_type(a.name.as_deref().unwrap_or_default(), &bytes)
                .map(|t| (bytes, t))
                .ok_or_else(|| ZaloError::Refused("Zalo chỉ nhận file PDF, DOC, DOCX và CSV".into()));
        }
        match media::image_content_type(&bytes) {
            Some(_) if bytes.len() > MAX_IMAGE_BYTES => Err(ZaloError::Refused(format!(
                "ảnh nặng {:.1} MB, Zalo chỉ nhận tối đa 1 MB",
                bytes.len() as f64 / MAX_IMAGE_BYTES as f64
            ))),
            Some(t @ ("image/jpeg" | "image/png")) => Ok((bytes, t)),
            _ => Err(ZaloError::Refused("Zalo chỉ nhận ảnh JPG và PNG".into())),
        }
    }

    /// The customer surely did not get the part.
    async fn not_sent(&self, job: &OutboundJob, part: &Part<'_>, error: ZaloError) -> Recorded {
        let (retry, reason) = match error {
            ZaloError::Limited(wait) => {
                tracing::info!(stage = "outbound.rate_limited", message_key = %job.message_key(), oa = %job.channel_id,
                    wait_ms = wait.as_millis() as u64);
                return outbound::postpone(&self.pool, job.id, &self.claimer, false, wait).await;
            }
            ZaloError::UploadExpired => {
                if let Some(a) = part.attachment {
                    media_rows::set_provider_attachment(&self.pool, &a.id, None).await?;
                }
                (true, "ảnh hoặc file đã tải lên Zalo hết hạn (-100)".to_string())
            }
            ZaloError::NotSent(e) | ZaloError::Unknown(e) => (true, e),
            ZaloError::Refused(e) => (false, e),
        };
        if retry && job.delivery_attempts < self.max_attempts {
            let delay = backoff(job.delivery_attempts);
            tracing::info!(stage = "outbound.retry", message_key = %job.message_key(), trace_id = %job.trace_id,
                attempt = job.delivery_attempts, retry_in_ms = delay.as_millis() as u64, error = %reason);
            return outbound::mark_retry(&self.pool, job.id, &self.claimer, &reason, delay).await;
        }
        tracing::warn!(stage = "outbound.failed", message_key = %job.message_key(), trace_id = %job.trace_id,
            attempt = job.delivery_attempts, error = %reason);
        let reason = if retry {
            format!("đã thử {} lần: {reason}", job.delivery_attempts)
        } else {
            reason
        };
        outbound::mark_failed(&self.pool, job.id, &self.claimer, &reason).await
    }

    async fn check_part(&self, job: &OutboundJob, started: DateTime<Utc>) -> Recorded {
        // The whole check, up to three calls, stays below the claim timeout.
        let history = self
            .zalo
            .history(&job.channel_id, &job.recipient_id, started - CLOCK_SKEW);
        let items = match tokio::time::timeout(self.timeout, history).await {
            Ok(Ok(items)) => items,
            failed => {
                if Utc::now() - started > CHECK_GIVE_UP {
                    return self.unknown(job, "không xem được lịch sử Zalo để kiểm tra").await;
                }
                let wait = match failed {
                    Ok(Err(ZaloError::Limited(wait))) => wait,
                    _ => CHECK_RETRY,
                };
                tracing::info!(stage = "outbound.check_retry", message_key = %job.message_key(), "history not available");
                return outbound::postpone(&self.pool, job.id, &self.claimer, true, wait).await;
            }
        };
        let ids: Vec<String> = items.iter().filter(|i| i.from_oa).map(|i| i.id.clone()).collect();
        let known = outbound::known_parts(&self.pool, job.conversation_id, &ids).await?;
        match find_part(&next_part(job), &items, &known) {
            Found::Yes(id) => {
                tracing::info!(stage = "outbound.found", message_key = %job.message_key(), trace_id = %job.trace_id,
                    provider_message_id = %id, "found in Zalo's history, not sent again");
                outbound::mark_part_sent(&self.pool, job.id, &self.claimer, &id).await
            }
            Found::Ambiguous => self.unknown(job, "có nhiều tin giống nhau trong lịch sử Zalo").await,
            Found::No => {
                let checks = job.delivery_checks + 1;
                match CHECK_DELAYS.get(checks as usize) {
                    Some(delay) => {
                        let error = "chưa rõ kết quả gửi; đang kiểm tra trong lịch sử Zalo";
                        outbound::schedule_check(&self.pool, job.id, &self.claimer, checks, error, *delay).await
                    }
                    None => {
                        self.unknown(job, "chưa rõ kết quả gửi và chưa thấy tin trong lịch sử Zalo")
                            .await
                    }
                }
            }
        }
    }

    async fn unknown(&self, job: &OutboundJob, reason: &str) -> Recorded {
        tracing::warn!(stage = "outbound.undecided", message_key = %job.message_key(), trace_id = %job.trace_id,
            reason, "left to the agent");
        outbound::mark_unknown(&self.pool, job.id, &self.claimer, reason).await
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

    #[test]
    fn a_file_is_not_mistaken_for_a_photo() {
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
        assert_eq!(find_part(&part, &items, &[]), Found::Yes("f".into()));
        assert_eq!(find_part(&part, &items[..2], &[]), Found::No);

        let sticker = attachment("s1", AttachmentKind::Sticker);
        let part = Part {
            text: "",
            attachment: Some(&sticker),
        };
        assert_eq!(find_part(&part, &items, &[]), Found::No);
        assert_eq!(
            find_part(&part, &[item("s", true, Sticker, "")], &[]),
            Found::Yes("s".into())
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
