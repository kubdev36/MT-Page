//! The names of Zalo and Messenger customers (ADR-030). A webhook carries only the customer's id, so a new customer
//! would be shown by a number: each customer of a page without a name is asked about once (Zalo:
//! `GET /v3.0/oa/user/detail`, Meta: `GET /{PSID}`). The name is taken only while the customer has none, so a name a
//! staff member typed always wins.
//!
//! On Zalo the requests come out of the OA's own limit, the one replies use: only from its spare quarter, a few per
//! round. A customer the platform will not tell about is not asked again (Meta gives no name to an app without
//! Advanced Access to profiles); one whose request did not get an answer is, next round.

use std::{sync::Arc, time::Duration};

use sqlx::PgPool;
use tokio::sync::watch;

use crate::channels::{Adapter, Registry, SendError, zalo_oa::ZaloError};

const EVERY: Duration = Duration::from_secs(15);
/// Per round, every page together: replies keep most of the limit.
const PER_ROUND: i64 = 5;

pub async fn run(registry: Arc<Registry>, pool: PgPool, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(EVERY) => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
        if let Err(e) = round(&registry, &pool).await {
            tracing::warn!(stage = "profiles.round", error = %e, "customer names not fetched this round");
        }
    }
}

async fn round(registry: &Registry, pool: &PgPool) -> Result<(), sqlx::Error> {
    let pages = registry.named_pages();
    if pages.is_empty() {
        return Ok(());
    }
    let customers = database::contacts::unnamed(pool, &pages, PER_ROUND).await?;
    // A page that cannot be asked this round is left until the next one.
    let mut skipped: Vec<String> = Vec::new();
    for customer in customers {
        if skipped.contains(&customer.channel_id) {
            continue;
        }
        let asked = match registry.adapter(&customer.channel_id) {
            Ok(Adapter::ZaloOa(zalo)) => zalo.customer_name(&customer.external_customer_id).await,
            Ok(Adapter::Facebook(page)) => {
                page.customer_name(&customer.external_customer_id)
                    .await
                    .map_err(|e| match e {
                        SendError::Refused(m) => ZaloError::Refused(m),
                        other => ZaloError::NotSent(format!("{other:?}")),
                    })
            }
            _ => continue,
        };
        match asked {
            Ok(name) => {
                let named = database::contacts::platform_name(pool, customer.id, name.as_deref()).await?;
                tracing::info!(stage = "profiles.checked", channel_id = %customer.channel_id, customer_id = customer.id, named);
            }
            Err(ZaloError::Refused(reason)) => {
                database::contacts::platform_name(pool, customer.id, None).await?;
                tracing::info!(stage = "profiles.unknown", channel_id = %customer.channel_id, customer_id = customer.id, reason = %reason);
            }
            Err(e) => {
                tracing::debug!(stage = "profiles.later", channel_id = %customer.channel_id, error = ?e);
                skipped.push(customer.channel_id);
            }
        }
    }
    Ok(())
}
