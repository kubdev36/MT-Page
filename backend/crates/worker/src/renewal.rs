//! Renewing the access tokens of connected Zalo pages (ADR-030). A Zalo access token lasts about 25 hours; its refresh
//! token about 3 months, and only once: each renewal gives the pair to use next.
//!
//! - A page connected with a refresh token is renewed at once (which tells when the token expires), then an hour
//!   before it expires, and at once when Zalo no longer takes its access token (the sender marks it token_invalid).
//! - A worker takes the page for a while (`renewing_until`) and asks Zalo without holding a lock: another worker
//!   skips the page meanwhile, so two never spend the same refresh token. The new pair is written only if the page
//!   still has the credentials it was taken with, and written again for a while if the database fails.
//! - Zalo does not answer, or cannot be reached: tried again in a minute. If the answer was lost, the refresh token
//!   may be used up already; the next try then shows it.
//! - Zalo refuses the refresh token: the page is token_invalid with the reason, and must be connected again.

use std::{sync::Arc, time::Duration};

use chrono::Utc;
use common::{AppConfig, PageCredentials, SecretKey, ZaloApp};
use database::pages;
use sqlx::PgPool;
use tokio::sync::watch;

use crate::channels::{Registry, zalo_oa::ZaloError};

const EVERY: Duration = Duration::from_secs(10);
/// How long before it expires a token is renewed.
const AHEAD: chrono::Duration = chrono::Duration::hours(1);
const RETRY: chrono::Duration = chrono::Duration::minutes(1);
/// How long a worker holds a page it renews. Zalo is given half of it to answer.
const LEASE: Duration = Duration::from_secs(120);
/// Saving the new pair: 1 + 2 + 4 + 8 + 16 s of waiting, well inside the lease.
const SAVE_ATTEMPTS: u32 = 6;

pub async fn run(registry: Arc<Registry>, pool: PgPool, cfg: AppConfig, mut shutdown: watch::Receiver<bool>) {
    let (Some(key), Some(app)) = (cfg.channel_secret_key.clone(), cfg.zalo_app.clone()) else {
        tracing::info!(
            stage = "renewal.off",
            "ZALO_APP_ID, ZALO_APP_SECRET or CHANNEL_SECRET_KEY not set: tokens of connected pages are not renewed"
        );
        return;
    };
    loop {
        tokio::select! {
            _ = tokio::time::sleep(EVERY) => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
        // One page after another, until none is due. Stopping: none started any more; the one under way ends, as the
        // worker waits for this task (main.rs, finish_work).
        loop {
            if *shutdown.borrow() {
                return;
            }
            match renew_next(&registry, &pool, &key, &app).await {
                Ok(true) => continue,
                Ok(false) => break,
                Err(e) => {
                    tracing::warn!(stage = "renewal.round", error = %e, "tokens not renewed this round");
                    break;
                }
            }
        }
    }
}

/// `false`: no page is due.
async fn renew_next(registry: &Registry, pool: &PgPool, key: &SecretKey, app: &ZaloApp) -> Result<bool, sqlx::Error> {
    let Some(page) = pages::take_renewal(pool, "zalo_oa", LEASE).await? else {
        return Ok(false);
    };
    let channel = page.channel_id.as_str();
    let refresh_token = match PageCredentials::open(key, channel, &page.credentials) {
        Ok(PageCredentials {
            refresh_token: Some(t), ..
        }) => t,
        Ok(_) => {
            pages::renewal_refused(pool, &page, "page không có refresh token: cần kết nối lại page").await?;
            return Ok(true);
        }
        Err(e) => {
            tracing::error!(stage = "renewal.credentials", channel_id = channel, error = %e);
            let reason = "không mở được mã truy cập của page: CHANNEL_SECRET_KEY đã đổi? Cần kết nối lại page";
            pages::renewal_refused(pool, &page, reason).await?;
            return Ok(true);
        }
    };
    let answer = tokio::time::timeout(LEASE / 2, registry.zalo_api().renew(app, &refresh_token)).await;
    match answer {
        Ok(Ok(renewed)) => {
            let credentials = PageCredentials {
                access_token: renewed.access_token,
                refresh_token: Some(renewed.refresh_token),
            };
            let sealed = match credentials.seal(key, channel) {
                Ok(s) => s,
                Err(e) => {
                    // Cannot happen with a valid key; the new pair is lost and the old one used up.
                    tracing::error!(stage = "renewal.seal", channel_id = channel, error = %e);
                    pages::renewal_refused(pool, &page, "không lưu được mã truy cập mới: cần kết nối lại page").await?;
                    return Ok(true);
                }
            };
            let now = Utc::now();
            let lifetime = chrono::Duration::from_std(renewed.expires_in).unwrap_or(chrono::Duration::hours(25));
            let next = now + (lifetime - AHEAD).max(RETRY);
            save(pool, &page, &sealed, now + lifetime, next).await;
        }
        Ok(Err(ZaloError::Refused(reason))) => {
            let reason = format!("Zalo không gia hạn mã truy cập ({reason}): cần kết nối lại page");
            if pages::renewal_refused(pool, &page, &reason).await? {
                tracing::warn!(stage = "renewal.refused", channel_id = channel, reason = %reason);
            }
        }
        failed => {
            let error = match failed {
                Ok(Err(e)) => format!("{e:?}"),
                _ => "timed out".to_string(),
            };
            pages::renew_later(pool, &page, Utc::now() + RETRY).await?;
            tracing::warn!(stage = "renewal.later", channel_id = channel, error = %error, "tried again in a minute");
        }
    }
    Ok(true)
}

/// The new pair exists only here once Zalo has answered, and the old refresh token is used up: the database is
/// asked again for a while rather than lose it.
async fn save(
    pool: &PgPool,
    page: &pages::DueRenewal,
    sealed: &[u8],
    expires_at: chrono::DateTime<Utc>,
    next: chrono::DateTime<Utc>,
) {
    let channel = page.channel_id.as_str();
    let mut wait = Duration::from_secs(1);
    for attempt in 1..=SAVE_ATTEMPTS {
        match pages::renewed(pool, page, sealed, expires_at, next).await {
            Ok(true) => {
                tracing::info!(stage = "renewal.done", channel_id = channel, expires_at = %expires_at, next = %next);
                return;
            }
            Ok(false) => {
                tracing::info!(
                    stage = "renewal.superseded",
                    channel_id = channel,
                    "page connected again or disconnected while renewing: the new pair is not kept"
                );
                return;
            }
            Err(e) if attempt < SAVE_ATTEMPTS => {
                tracing::warn!(stage = "renewal.save_retry", channel_id = channel, attempt, error = %e);
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            Err(e) => {
                tracing::error!(stage = "renewal.save_failed", channel_id = channel, error = %e,
                    "new token pair not saved: the page needs to be connected again if the old one is refused");
            }
        }
    }
}
