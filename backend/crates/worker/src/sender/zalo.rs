//! Replies of Zalo OAs (ADR-012). Zalo has no idempotency key, so after a blind retry the customer could have the
//! message twice. One claim does one step: send the next part of a reply (`begin_send` first), or, when
//! `send_started_at` is already set (answer lost, or the worker died), look that part up in Zalo's history.

use std::time::Duration;

use chrono::{DateTime, Utc};
use database::{
    media as media_rows,
    outbound::{self, OutboundJob},
};

use super::{Sender, backoff, short};
use crate::zalo::{HistoryItem, MAX_IMAGE_BYTES, MAX_TEXT_CHARS, ZaloError};

/// When to look: after the answer was lost, then after each lookup that did not find it. About 14 s in all.
const CHECK_DELAYS: [Duration; 4] =
    [Duration::from_secs(2), Duration::from_secs(3), Duration::from_secs(4), Duration::from_secs(5)];
/// The history itself cannot be read: try again after this, but do not hold the conversation back forever.
const CHECK_RETRY: Duration = Duration::from_secs(5);
const CHECK_GIVE_UP: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
/// Our clock may be ahead of Zalo's.
const CLOCK_SKEW: chrono::TimeDelta = chrono::TimeDelta::seconds(5);

/// One Zalo message. A reply's text goes with its first image.
struct Part<'a> {
    text: &'a str,
    /// Our media id.
    image: Option<&'a str>,
}

fn next_part(job: &OutboundJob) -> Part<'_> {
    let n = job.provider_part_ids.len();
    Part { text: if n == 0 { &job.content } else { "" }, image: job.attachments.get(n).map(|a| a.id.as_str()) }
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
    // A photo is compared by kind only: the docs do not say whether its caption is in the history.
    let same = |i: &&HistoryItem| match part.image {
        Some(_) => i.image,
        None => !i.image && i.text.trim() == part.text.trim(),
    };
    let mut matches = items.iter().filter(|i| i.from_oa && !known.contains(&i.id)).filter(same);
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
        match self.zalo.send(&job.channel_id, &job.recipient_id, part.text, attachment.as_deref()).await {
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

    /// Everything that can fail before the customer may get anything. Returns Zalo's id of the part's image.
    async fn prepare(&self, job: &OutboundJob, part: &Part<'_>) -> Result<Option<String>, ZaloError> {
        if part.text.chars().count() > MAX_TEXT_CHARS {
            return Err(ZaloError::Refused(format!("tin dài quá {MAX_TEXT_CHARS} ký tự, Zalo không nhận")));
        }
        if job.provider_part_ids.is_empty() {
            // All of them before the first one goes out, so the customer does not get half a reply.
            for a in job.attachments.iter() {
                self.image_for_zalo(&a.id).await?;
            }
        }
        let Some(media_id) = part.image else { return Ok(None) };
        let db = |e: sqlx::Error| ZaloError::NotSent(short(format!("database: {e}")));
        if let Some(id) = media_rows::provider_attachment(&self.pool, media_id).await.map_err(db)? {
            return Ok(Some(id));
        }
        let (bytes, content_type) = self.image_for_zalo(media_id).await?;
        self.zalo.acquire(&job.channel_id)?;
        let id = self.zalo.upload_image(&job.channel_id, bytes, content_type).await?;
        media_rows::set_provider_attachment(&self.pool, media_id, Some(&id)).await.map_err(db)?;
        Ok(Some(id))
    }

    async fn image_for_zalo(&self, media_id: &str) -> Result<(Vec<u8>, &'static str), ZaloError> {
        let bytes = self.media.read(media_id).await.map_err(|e| {
            let msg = short(format!("không đọc được ảnh {media_id}: {e}"));
            if e.kind() == std::io::ErrorKind::NotFound { ZaloError::Refused(msg) } else { ZaloError::NotSent(msg) }
        })?;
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
                if let Some(id) = part.image {
                    media_rows::set_provider_attachment(&self.pool, id, None).await?;
                }
                (true, "ảnh đã tải lên Zalo hết hạn (-100)".to_string())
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
        let reason = if retry { format!("đã thử {} lần: {reason}", job.delivery_attempts) } else { reason };
        outbound::mark_failed(&self.pool, job.id, &self.claimer, &reason).await
    }

    async fn check_part(&self, job: &OutboundJob, started: DateTime<Utc>) -> Recorded {
        // The whole check, up to three calls, stays below the claim timeout.
        let history = self.zalo.history(&job.channel_id, &job.recipient_id, started - CLOCK_SKEW);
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
                    None => self.unknown(job, "chưa rõ kết quả gửi và chưa thấy tin trong lịch sử Zalo").await,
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

    fn item(id: &str, from_oa: bool, image: bool, text: &str) -> HistoryItem {
        HistoryItem { id: id.into(), from_oa, time: Utc::now(), image, text: text.into() }
    }

    #[test]
    fn finds_our_text_only() {
        let part = Part { text: "Dạ còn ạ", image: None };
        let items = [item("c", false, false, "Dạ còn ạ"), item("p", true, true, "Dạ còn ạ"), item("m", true, false, "Dạ còn ạ ")];
        assert_eq!(find_part(&part, &items, &[]), Found::Yes("m".into()));
        assert_eq!(find_part(&part, &items[..2], &[]), Found::No);
    }

    #[test]
    fn a_message_of_another_reply_is_not_ours() {
        let part = Part { text: "ok", image: None };
        let items = [item("m2", true, false, "ok"), item("m1", true, false, "ok")];
        assert_eq!(find_part(&part, &items, &["m1".into()]), Found::Yes("m2".into()));
        assert_eq!(find_part(&part, &items, &["m1".into(), "m2".into()]), Found::No);
        assert_eq!(find_part(&part, &items, &[]), Found::Ambiguous);
    }
}
