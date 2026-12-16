//! Downloads inbound images into the media store (ADR-011). The `media` rows are the queue: a claim is a
//! lease, so a killed worker loses nothing, and downloading an image twice is harmless.
//! Only hosts in `MEDIA_ALLOWED_HOSTS` are contacted and redirects are not followed: the URL comes from
//! a webhook body and must not be able to reach internal services.

use std::time::Duration;

use common::AppConfig;
use database::media::{self as rows, DownloadJob};
use media::{MAX_IMAGE_BYTES, MediaStore, image_content_type};
use reqwest::{StatusCode, Url};
use sqlx::PgPool;
use tokio::sync::watch;

const POLL: Duration = Duration::from_millis(300);
const ERROR_BACKOFF: Duration = Duration::from_secs(1);
const BATCH: i64 = 16;
/// Whole download. Well below `DOWNLOAD_LEASE_SECS`.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// With the delays below, about 20 minutes of platform outage.
const MAX_ATTEMPTS: i32 = 12;
const RETRY_MAX: Duration = Duration::from_secs(300);

pub struct Downloader {
    pool: PgPool,
    http: reqwest::Client,
    store: MediaStore,
    allowed_hosts: Vec<String>,
}

enum DownloadError {
    Transient(String),
    /// Refused host, 4xx, not an image, too large: retrying cannot help.
    Permanent(String),
}

impl Downloader {
    pub fn new(pool: PgPool, cfg: &AppConfig) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(DOWNLOAD_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { pool, http, store: MediaStore::new(&cfg.media_dir), allowed_hosts: cfg.media_allowed_hosts.clone() })
    }

    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        tracing::info!(stage = "media.start", allowed_hosts = ?self.allowed_hosts, "image downloader started");
        let mut wait = POLL;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shutdown.wait_for(|stop| *stop) => return,
            }
            wait = match rows::claim_downloads(&self.pool, BATCH).await {
                Ok(jobs) => {
                    let full = jobs.len() as i64 == BATCH;
                    futures::future::join_all(jobs.iter().map(|job| self.process(job))).await;
                    if full { Duration::ZERO } else { POLL }
                }
                Err(e) => {
                    tracing::warn!(stage = "media.error", error = %e, "claim failed, backing off");
                    ERROR_BACKOFF
                }
            };
        }
    }

    async fn process(&self, job: &DownloadJob) {
        let recorded = match self.download(job).await {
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

    async fn download(&self, job: &DownloadJob) -> Result<(&'static str, usize), DownloadError> {
        use DownloadError::{Permanent, Transient};
        let url = Url::parse(&job.source_url).map_err(|e| Permanent(format!("invalid url: {e}")))?;
        if !host_allowed(&url, &self.allowed_hosts) {
            return Err(Permanent(format!("host '{}' is not in MEDIA_ALLOWED_HOSTS", url.host_str().unwrap_or(""))));
        }
        let mut response =
            self.http.get(url).send().await.map_err(|e| Transient(format!("request failed: {}", e.without_url())))?;
        let status = response.status();
        if !status.is_success() {
            let retryable = status.is_server_error()
                || matches!(status, StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS);
            let error = format!("HTTP {}", status.as_u16());
            return Err(if retryable { Transient(error) } else { Permanent(error) });
        }
        // Counted while reading: Content-Length may be missing or wrong.
        let mut bytes = Vec::new();
        while let Some(chunk) =
            response.chunk().await.map_err(|e| Transient(format!("read failed: {}", e.without_url())))?
        {
            if bytes.len() + chunk.len() > MAX_IMAGE_BYTES {
                return Err(Permanent(format!("larger than {MAX_IMAGE_BYTES} bytes")));
            }
            bytes.extend_from_slice(&chunk);
        }
        let content_type = image_content_type(&bytes).ok_or_else(|| Permanent("not a supported image".into()))?;
        self.store.write(&job.id, &bytes).await.map_err(|e| Transient(format!("cannot write the file: {e}")))?;
        Ok((content_type, bytes.len()))
    }
}

/// An entry is `host` (default port only) or `host:port`.
fn host_allowed(url: &Url, allowed: &[String]) -> bool {
    let Some(host) = url.host_str() else { return false };
    let target = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    matches!(url.scheme(), "http" | "https") && allowed.iter().any(|a| a.eq_ignore_ascii_case(&target))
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
    fn backoff_doubles_then_caps() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(4), Duration::from_secs(8));
        assert_eq!(backoff(12), RETRY_MAX);
    }
}
