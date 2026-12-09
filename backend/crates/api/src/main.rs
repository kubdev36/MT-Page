//! MTMPage API: HTTP + WebSocket.
//!
//! Usage:
//!   mtm-api            start the HTTP server (default)
//!   mtm-api migrate    apply business + apalis migrations, then exit

mod conversations;
mod read_merge;
mod health;
mod state;
mod webhook;
mod ws;

use std::sync::Arc;

use actix_web::{App, HttpServer, dev::Service, web};
use anyhow::{Context, Result, bail};
use common::{AppConfig, ProcessingMode};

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
    let state = web::Data::new(AppState { pg, redis, cfg: Arc::new(cfg), storage, hub, pending });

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
            .configure(ws::routes)
    })
    .bind(&bind)
    .with_context(|| format!("cannot bind {bind}"))?
    .run()
    .await
    .context("http server stopped with error")
}
