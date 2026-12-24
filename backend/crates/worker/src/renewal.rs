//! Renewing the access tokens of connected Zalo pages (ADR-030). A Zalo access token lasts about 25 hours; its refresh
//! token about 3 months, and only once: each renewal gives the pair to use next.
//!
//! - A page connected with a refresh token is renewed at once (which tells when the token expires), then an hour
//!   before it expires, and at once when Zalo no longer takes its access token (the sender marks it token_invalid).
//! - The page's row stays locked while Zalo is asked, so two workers never spend the same refresh token.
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
        // One page after another, until none is due.
        loop {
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
    let mut tx = pool.begin().await?;
    let Some(page) = pages::next_renewal(&mut tx, "zalo_oa").await? else {
        return Ok(false);
    };
    let channel = page.channel_id.as_str();
    let refresh_token = match PageCredentials::open(key, channel, &page.credentials) {
        Ok(PageCredentials {
            refresh_token: Some(t), ..
        }) => t,
        Ok(_) => {
            pages::renewal_refused(&mut tx, channel, "page không có refresh token: cần kết nối lại page").await?;
            tx.commit().await?;
            return Ok(true);
        }
        Err(e) => {
            tracing::error!(stage = "renewal.credentials", channel_id = channel, error = %e);
            let reason = "không mở được mã truy cập của page: CHANNEL_SECRET_KEY đã đổi? Cần kết nối lại page";
            pages::renewal_refused(&mut tx, channel, reason).await?;
            tx.commit().await?;
            return Ok(true);
        }
    };
    match registry.zalo_api().renew(app, &refresh_token).await {
        Ok(renewed) => {
            let credentials = PageCredentials {
                access_token: renewed.access_token,
                refresh_token: Some(renewed.refresh_token),
            };
            let sealed = match credentials.seal(key, channel) {
                Ok(s) => s,
                Err(e) => {
                    // Cannot happen with a valid key; the new pair is lost and the old one used up.
                    tracing::error!(stage = "renewal.seal", channel_id = channel, error = %e);
                    pages::renewal_refused(&mut tx, channel, "không lưu được mã truy cập mới: cần kết nối lại page")
                        .await?;
                    tx.commit().await?;
                    return Ok(true);
                }
            };
            let now = Utc::now();
            let lifetime = chrono::Duration::from_std(renewed.expires_in).unwrap_or(chrono::Duration::hours(25));
            let next = now + (lifetime - AHEAD).max(RETRY);
            pages::renewed(&mut tx, channel, &sealed, now + lifetime, next).await?;
            tx.commit().await?;
            tracing::info!(stage = "renewal.done", channel_id = channel, expires_at = %(now + lifetime), next = %next);
        }
        Err(ZaloError::Refused(reason)) => {
            let reason = format!("Zalo không gia hạn mã truy cập ({reason}): cần kết nối lại page");
            pages::renewal_refused(&mut tx, channel, &reason).await?;
            tx.commit().await?;
            tracing::warn!(stage = "renewal.refused", channel_id = channel, reason = %reason);
        }
        Err(e) => {
            pages::renew_later(&mut tx, channel, Utc::now() + RETRY).await?;
            tx.commit().await?;
            tracing::warn!(stage = "renewal.later", channel_id = channel, error = ?e, "tried again in a minute");
            // The others may be fine: the next page is tried in this round only after this one's minute.
            return Ok(true);
        }
    }
    Ok(true)
}
