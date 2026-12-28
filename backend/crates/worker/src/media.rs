//! Downloads what customers send into the media store (ADR-011, ADR-013, ADR-017, ADR-018). The `media` rows are the queue: a claim is a
//! lease, so a killed worker loses nothing, and downloading twice is harmless.
//! Only hosts in `MEDIA_ALLOWED_HOSTS` are contacted and redirects are not followed: the URL comes from
//! a webhook body and must not be able to reach internal services.

use std::{sync::Arc, time::Duration};

use common::AppConfig;
use database::media::{self as rows, DownloadJob};
use media::{
    AMR, MAX_IMAGE_BYTES, MAX_INBOUND_FILE_BYTES, MAX_VOICE_BYTES, MediaStore, MediaWriter, audio_content_type,
    image_content_type, video_content_type,
};
use reqwest::{StatusCode, Url};
use sqlx::PgPool;
use tokio::sync::{Semaphore, watch};

use crate::voice;

const POLL: Duration = Duration::from_millis(300);
/// While there may be more to claim than free slots.
const BUSY_POLL: Duration = Duration::from_millis(20);
const ERROR_BACKOFF: Duration = Duration::from_secs(1);
/// Downloads at the same time.
const PARALLEL: usize = 16;
/// Opening the connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Without a byte for this long, the download is given up: the link is dead, not slow.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Whole download, however steady: 50 MB in this time is about 60 KB/s. The claim is extended meanwhile.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// How often a download still going on extends its claim, well inside `DOWNLOAD_LEASE_SECS`.
const LEASE_EVERY: Duration = Duration::from_secs(20);
/// With the delays below, about 20 minutes of platform outage. Also checked when claiming (`claim_downloads`).
const MAX_ATTEMPTS: i32 = rows::MAX_DOWNLOAD_ATTEMPTS;
/// Enough of an image to recognize it.
const HEAD_BYTES: usize = 16;
const SAVE_ONLY: &str = "application/octet-stream";
const RETRY_MAX: Duration = Duration::from_secs(300);

pub struct Downloader {
    pool: PgPool,
    http: reqwest::Client,
    store: MediaStore,
    allowed_hosts: Vec<String>,
    ffmpeg: String,
}

enum DownloadError {
    Transient(String),
    /// Refused host, 4xx, an image that is none, too large: retrying cannot help.
    Permanent(String),
}

impl Downloader {
    pub fn new(pool: PgPool, cfg: &AppConfig) -> anyhow::Result<Self> {
        // No overall timeout here: a large file on a slow but steady link must finish. `DOWNLOAD_TIMEOUT` is
        // checked between reads, so that a partial file is discarded.
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(STALL_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            pool,
            http,
            store: MediaStore::configured(cfg)?,
            allowed_hosts: cfg.media_allowed_hosts.clone(),
            ffmpeg: cfg.ffmpeg.clone(),
        })
    }

    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        tracing::info!(stage = "media.start", allowed_hosts = ?self.allowed_hosts, "media downloader started");
        if let Err(e) = voice::check(&self.ffmpeg).await {
            tracing::warn!(stage = "media.no_ffmpeg", program = %self.ffmpeg, error = %e, "voice messages can only be downloaded, not played: install ffmpeg or set FFMPEG");
        }
        let this = Arc::new(self);
        let slots = Arc::new(Semaphore::new(PARALLEL));
        let mut wait = POLL;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shutdown.wait_for(|stop| *stop) => return,
            }
            // Each download has its own slot: a large file must not hold back the images behind it.
            let free = slots.available_permits();
            if free == 0 {
                wait = BUSY_POLL;
                continue;
            }
            wait = match rows::claim_downloads(&this.pool, free as i64).await {
                Ok(jobs) => {
                    let more = jobs.len() == free;
                    for job in jobs {
                        let slot = slots.clone().acquire_owned().await.expect("never closed");
                        let this = this.clone();
                        tokio::spawn(async move {
                            this.process(&job).await;
                            drop(slot);
                        });
                    }
                    if more { BUSY_POLL } else { POLL }
                }
                Err(e) => {
                    tracing::warn!(stage = "media.error", error = %e, "claim failed, backing off");
                    ERROR_BACKOFF
                }
            };
        }
    }

    async fn process(&self, job: &DownloadJob) {
        let recorded = match self.download_leased(job).await {
            Ok((content_type, size)) => {
                tracing::info!(stage = "media.stored", media_id = %job.id, attempt = job.attempts, content_type, bytes = size);
                rows::mark_stored(&self.pool, &job.id, content_type, size as i64).await
            }
            Err(DownloadError::Transient(e)) if job.attempts < MAX_ATTEMPTS => {
                let delay = backoff(job.attempts);
                tracing::info!(stage = "media.retry", media_id = %job.id, attempt = job.attempts, retry_in_ms = delay.as_millis() as u64, error = %e);
                rows::mark_retry(&self.pool, &job.id, &e, delay).await
            }
            Err(DownloadError::Transient(e) | DownloadError::Permanent(e)) => {
                tracing::warn!(stage = "media.failed", media_id = %job.id, attempt = job.attempts, error = %e);
                rows::mark_failed(&self.pool, &job.id, &e).await
            }
        };
        if let Err(e) = recorded {
            tracing::error!(stage = "media.record_failed", media_id = %job.id, error = %e, "retried after the lease");
        }
    }

    /// [`Self::download`], extending the claim every `LEASE_EVERY` while it goes on.
    async fn download_leased(&self, job: &DownloadJob) -> Result<(&'static str, usize), DownloadError> {
        let work = self.download(job, tokio::time::Instant::now() + DOWNLOAD_TIMEOUT);
        tokio::pin!(work);
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + LEASE_EVERY, LEASE_EVERY);
        let mut leased = true;
        loop {
            tokio::select! {
                done = &mut work => return done,
                _ = tick.tick(), if leased => match rows::extend_lease(&self.pool, &job.id, job.attempts).await {
                    Ok(true) => {}
                    // Another worker has it (downloading twice is harmless): finish, but stop extending.
                    Ok(false) => {
                        tracing::warn!(stage = "media.lease_lost", media_id = %job.id, attempt = job.attempts);
                        leased = false;
                    }
                    Err(e) => tracing::warn!(stage = "media.lease_error", media_id = %job.id, error = %e,
                        "claim not extended, tried again shortly"),
                },
            }
        }
    }

    /// Gives up at `deadline`, between two reads.
    async fn download(
        &self,
        job: &DownloadJob,
        deadline: tokio::time::Instant,
    ) -> Result<(&'static str, usize), DownloadError> {
        use DownloadError::{Permanent, Transient};
        let url = Url::parse(&job.source_url).map_err(|e| Permanent(format!("invalid url: {e}")))?;
        if !host_allowed(&url, &self.allowed_hosts) {
            return Err(Permanent(format!(
                "host '{}' is not in MEDIA_ALLOWED_HOSTS",
                url.host_str().unwrap_or("")
            )));
        }
        let mut response = tokio::time::timeout_at(deadline, self.http.get(url).send())
            .await
            .map_err(|_| too_long())?
            .map_err(|e| Transient(format!("request failed: {}", e.without_url())))?;
        let status = response.status();
        if !status.is_success() {
            let retryable = status.is_server_error()
                || matches!(status, StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS);
            let error = format!("HTTP {}", status.as_u16());
            return Err(if retryable { Transient(error) } else { Permanent(error) });
        }
        let disk = |e: std::io::Error| Transient(format!("cannot write the file: {e}"));
        if job.kind == "audio" {
            let (bytes, content_type) = self.playable(job, read_voice(&mut response, deadline).await?).await;
            self.store.write(&job.id, &bytes).await.map_err(disk)?;
            return Ok((content_type, bytes.len()));
        }
        let mut writer = self.store.create(&job.id).await.map_err(disk)?;
        match copy(&mut response, &mut writer, &job.kind, deadline).await {
            Ok(done) => writer.commit().await.map(|()| done).map_err(disk),
            Err(e) => {
                writer.discard().await;
                Err(e)
            }
        }
    }

    /// Browsers cannot play AMR, the format of Zalo's voice messages. If it cannot be converted, the original is kept.
    async fn playable(&self, job: &DownloadJob, original: Vec<u8>) -> (Vec<u8>, &'static str) {
        let content_type = audio_content_type(&original).unwrap_or(SAVE_ONLY);
        if content_type != AMR {
            return (original, content_type);
        }
        match voice::to_mp3(&self.ffmpeg, &original).await {
            Ok(mp3) => (mp3, "audio/mpeg"),
            Err(e) => {
                tracing::warn!(stage = "media.not_converted", media_id = %job.id, error = %e, "the original is kept");
                (original, AMR)
            }
        }
    }
}

fn too_long() -> DownloadError {
    DownloadError::Transient(format!("not done after {} min", DOWNLOAD_TIMEOUT.as_secs() / 60))
}

/// The next piece of the body, `None` at its end. A stall longer than `STALL_TIMEOUT` is an error of `chunk`.
async fn next_chunk(
    response: &mut reqwest::Response,
    deadline: tokio::time::Instant,
) -> Result<Option<impl std::ops::Deref<Target = [u8]>>, DownloadError> {
    tokio::time::timeout_at(deadline, response.chunk())
        .await
        .map_err(|_| too_long())?
        .map_err(|e| DownloadError::Transient(format!("read failed: {}", e.without_url())))
}

async fn read_voice(
    response: &mut reqwest::Response,
    deadline: tokio::time::Instant,
) -> Result<Vec<u8>, DownloadError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = next_chunk(response, deadline).await? {
        if bytes.len() + chunk.len() > MAX_VOICE_BYTES {
            return Err(DownloadError::Permanent(format!("larger than {MAX_VOICE_BYTES} bytes")));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// In pieces, so a large file does not fill the memory.
async fn copy(
    response: &mut reqwest::Response,
    writer: &mut MediaWriter,
    kind: &str,
    deadline: tokio::time::Instant,
) -> Result<(&'static str, usize), DownloadError> {
    use DownloadError::{Permanent, Transient};
    let limit = if matches!(kind, "file" | "video") {
        MAX_INBOUND_FILE_BYTES
    } else {
        MAX_IMAGE_BYTES
    };
    let (mut head, mut size) = (Vec::with_capacity(HEAD_BYTES), 0);
    while let Some(chunk) = next_chunk(response, deadline).await? {
        // Counted while reading: Content-Length may be missing or wrong.
        size += chunk.len();
        if size > limit {
            return Err(Permanent(format!("larger than {limit} bytes")));
        }
        head.extend(chunk.iter().take(HEAD_BYTES - head.len()));
        writer
            .write(&chunk)
            .await
            .map_err(|e| Transient(format!("cannot write the file: {e}")))?;
    }
    let content_type = match kind {
        // Not looked at: it is only ever offered for download.
        "file" => SAVE_ONLY,
        // One that browsers cannot play is still worth keeping.
        "video" => video_content_type(&head).unwrap_or(SAVE_ONLY),
        _ => image_content_type(&head).ok_or_else(|| Permanent("not a supported image".into()))?,
    };
    Ok((content_type, size))
}

/// An entry is `host` (default port only), `host:port`, or `*.domain`: any host under the domain, default port only
/// (Meta's CDN has a host per region, like `scontent-sin6-2.xx.fbcdn.net`).
fn host_allowed(url: &Url, allowed: &[String]) -> bool {
    let Some(host) = url.host_str() else { return false };
    let target = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    let host = host.to_ascii_lowercase();
    let under = |domain: &str| {
        url.port().is_none()
            && host.len() > domain.len() + 1
            && host.ends_with(&domain.to_ascii_lowercase())
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
    };
    matches!(url.scheme(), "http" | "https")
        && allowed.iter().any(|a| match a.strip_prefix("*.") {
            Some(domain) => !domain.is_empty() && under(domain),
            None => a.eq_ignore_ascii_case(&target),
        })
}

fn backoff(attempts: i32) -> Duration {
    Duration::from_secs(1 << (attempts.clamp(1, 16) - 1)).min(RETRY_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_hosts_are_contacted() {
        let allowed = ["127.0.0.1:3002".to_string(), "cdn.example.com".to_string()];
        let ok = |u: &str| host_allowed(&Url::parse(u).unwrap(), &allowed);
        assert!(ok("http://127.0.0.1:3002/images/a.png"));
        assert!(ok("https://CDN.example.com/a.png"));
        for bad in [
            "http://127.0.0.1:55432/",
            "http://127.0.0.1/",
            "http://cdn.example.com:8080/a.png",
            "http://cdn.example.com.evil.test/a.png",
            "http://cdn.example.com@evil.test/a.png",
            "http://169.254.169.254/latest/meta-data",
            "ftp://cdn.example.com/a.png",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_wildcard_takes_the_hosts_under_its_domain_only() {
        let allowed = ["*.fbcdn.net".to_string(), "lookaside.fbsbx.com".to_string()];
        let ok = |u: &str| host_allowed(&Url::parse(u).unwrap(), &allowed);
        assert!(ok("https://scontent-sin6-2.xx.fbcdn.net/v/t1/a.jpg?oh=1"));
        assert!(ok("https://SCONTENT.xx.FBCDN.net/a.jpg"));
        assert!(ok("https://lookaside.fbsbx.com/ig_messaging_cdn/?asset_id=1"));
        for bad in [
            "https://fbcdn.net/a.jpg",
            "https://evilfbcdn.net/a.jpg",
            "https://scontent.fbcdn.net.evil.test/a.jpg",
            "https://scontent.xx.fbcdn.net:8443/a.jpg",
            "https://cdn.fbsbx.com/a.jpg",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        assert!(!host_allowed(&Url::parse("https://a.b/").unwrap(), &["*.".to_string()]));
    }

    #[test]
    fn backoff_doubles_then_caps() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(4), Duration::from_secs(8));
        assert_eq!(backoff(12), RETRY_MAX);
    }
}
