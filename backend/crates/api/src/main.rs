//! MTMPage API: HTTP + WebSocket.
//!
//! Usage:
//!   mtm-api            start the HTTP server (default)
//!   mtm-api migrate    apply business + apalis migrations, then exit

mod conversations;
mod read_merge;
mod replies;
mod health;
mod state;
mod webhook;
mod ws;

use std::sync::Arc;

use actix_web::{App, HttpServer, dev::Service, web};
use anyhow::{Context, Result, bail};
use common::{AppConfig, ProcessingMode, QueueWakeup};

use realtime::Hub;
use crate::state::AppState;

#[actix_web::main]
async fn main() -> Result<()> {
    common::telemetry::init("api");
    let cfg = AppConfig::load()?;

    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => serve(cfg).await,
        Some("migrate") => migrate(&cfg).await,
        Some(other) => bail!("unknown command '{other}'. Use: serve | migrate"),
    }
}

async fn migrate(cfg: &AppConfig) -> Result<()> {
    let pool = database::connect(cfg).await?;
    database::run_migrations(&pool).await?;
    queue::run_migrations(&pool).await?;
    tracing::info!(stage = "migrate", "all migrations applied");
    Ok(())
}

/// The API owns the producer side of the queue, so it sets the apalis NOTIFY trigger to match
/// `QUEUE_WAKEUP`. Retries until PG answers (the API may start while PG is down).
/// Mismatch is never unsafe: workers always poll every `QUEUE_POLL_MS` as well.
async fn sync_notify_trigger(pg: sqlx::PgPool, wakeup: QueueWakeup) {
    let enabled = wakeup == QueueWakeup::Notify;
    let mut delay = std::time::Duration::from_secs(1);
    loop {
        match queue::set_insert_notify(&pg, enabled).await {
            Ok(changed) => {
                tracing::info!(stage = "startup", queue_wakeup = %wakeup, notify_trigger = enabled, changed, "queue wake-up configured");
                return;
            }
            Err(e) => {
                tracing::warn!(stage = "startup", error = %format!("{e:#}"), "cannot configure the notify trigger yet, retrying");
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(std::time::Duration::from_secs(30));
            }
        }
    }
}

async fn serve(cfg: AppConfig) -> Result<()> {
    let pg = database::connect_lazy(&cfg)?;
    let redis = redis::Client::open(cfg.redis_url.as_str()).context("invalid REDIS_URL")?;
    let bind = cfg.api_bind.clone();

    tracing::info!(
        stage = "startup",
        bind = %bind,
        mode = %cfg.processing_mode,
        channels = ?cfg.mock_channels,
        database = %cfg.database_url_redacted(),
        "api starting"
    );

    let hub = Hub::new();
    tokio::spawn(realtime::run_redis_subscriber(redis.clone(), hub.clone()));

    let storage = queue::ingest_storage(&pg, &cfg);
    let pending = (cfg.processing_mode == ProcessingMode::WriteBehind)
        .then(|| Arc::new(realtime::PendingStore::new(redis.clone())));
    let waker = (cfg.queue_wakeup == QueueWakeup::Redis).then(|| realtime::QueueWaker::spawn(redis.clone()));
    let outbound_waker = realtime::QueueWaker::spawn_on(redis.clone(), contracts::OUTBOUND_WAKE_CHANNEL);
    tokio::spawn(sync_notify_trigger(pg.clone(), cfg.queue_wakeup));
    let state = web::Data::new(AppState { pg, redis, cfg: Arc::new(cfg), storage, hub, pending, waker, outbound_waker });

    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .app_data(web::PayloadConfig::new(webhook::MAX_BODY_BYTES))
            // Access log: one structured line per request.
            .wrap_fn(|req, srv| {
                let method = req.method().to_string();
                let path = req.path().to_string();
                let started = std::time::Instant::now();
                let fut = srv.call(req);
                async move {
                    let res = fut.await?;
                    tracing::info!(
                        stage = "http",
                        method = %method,
                        path = %path,
                        status = res.status().as_u16(),
                        duration_ms = started.elapsed().as_millis() as u64,
                        "request"
                    );
                    Ok(res)
                }
            })
            .configure(health::routes)
            .configure(webhook::routes)
            .configure(conversations::routes)
            .configure(replies::routes)
            .configure(ws::routes)
    })
    .bind(&bind)
    .with_context(|| format!("cannot bind {bind}"))?
    .run()
    .await
    .context("http server stopped with error")
}
