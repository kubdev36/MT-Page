//! `mtm-api` serves HTTP + WebSocket; `mtm-api migrate` applies migrations and exits;
//! `mtm-api staff ...` manages the accounts that sign in (ADR-027).
//! `mtm-api media ...` checks where images and files are kept, and copies them to S3 (ADR-029).

mod appointments;
mod assignment;
mod auth;
mod channels;
mod connections;
mod conversations;
mod customers;
mod health;
mod inbound;
mod jobs_cli;
mod label_report;
mod labels;
mod login_history;
mod marks;
mod media;
mod media_cli;
mod notes;
mod ops_cli;
mod page_cli;
mod pages;
mod quick_messages;
mod read_merge;
mod replies;
mod review_cli;
mod staff_admin;
mod staff_cli;
mod staff_report;
mod state;
mod webhook;
mod ws;

use std::sync::Arc;

use actix_web::{App, HttpServer, dev::Service, web};
use anyhow::{Context, Result, bail};
use common::{AppConfig, QueueWakeup};

use crate::state::AppState;
use realtime::Hub;

#[actix_web::main]
async fn main() -> Result<()> {
    common::telemetry::init("api");
    let cfg = AppConfig::load()?;

    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => serve(cfg).await,
        Some("migrate") => migrate(&cfg).await,
        Some("staff") => staff_cli::run(&cfg, &std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some("media") => media_cli::run(&cfg, &std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some("page") => page_cli::run(&cfg, &std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some("review") => review_cli::run(&cfg, &std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some("ops") => ops_cli::run(&cfg, &std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some("jobs") => jobs_cli::run(&cfg, &std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some(other) => {
            bail!("unknown command '{other}'. Use: serve | migrate | staff | media | page | review | ops | jobs")
        }
    }
}

async fn migrate(cfg: &AppConfig) -> Result<()> {
    let pool = database::connect(cfg).await?;
    database::run_migrations(&pool).await?;
    queue::run_migrations(&pool).await?;
    tracing::info!(stage = "migrate", "all migrations applied");
    Ok(())
}

/// Sets the apalis NOTIFY trigger to match `QUEUE_WAKEUP`; retries until PG answers.
/// A mismatch is never unsafe: workers also poll every `QUEUE_POLL_MS`.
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
    auth::log_setup(&cfg);
    let pg = database::connect_lazy(&cfg)?;
    let redis = redis::Client::open(cfg.redis_url.as_str()).context("invalid REDIS_URL")?;
    let bind = cfg.api_bind.clone();
    let mock_webhooks = cfg.mock_webhooks;
    let zalo_webhook = cfg.zalo_webhook.is_some();
    let facebook_webhook = cfg.facebook.is_some();

    tracing::info!(
        stage = "startup",
        bind = %bind,
        production = cfg.production,
        mock_webhooks,
        zalo_webhook,
        facebook_webhook,
        configured_channels = ?cfg.mock_channels,
        database = %cfg.database_url_redacted(),
        "api starting"
    );

    let hub = Hub::new();
    tokio::spawn(realtime::run_redis_subscriber(redis.clone(), hub.clone()));

    // Webhook enqueue only: reads and agent writes on `pg` cannot use up its connections.
    let ingest_pg = database::connect_lazy_sized(&cfg, cfg.pg_ingest_connections)?;
    let storage = queue::ingest_storage(&ingest_pg, &cfg);
    let pending = Arc::new(realtime::PendingStore::new(redis.clone()));
    let waker = (cfg.queue_wakeup == QueueWakeup::Redis).then(|| realtime::QueueWaker::spawn(redis.clone()));
    let outbound_waker = realtime::QueueWaker::spawn_on(redis.clone(), contracts::OUTBOUND_WAKE_CHANNEL);
    tokio::spawn(sync_notify_trigger(pg.clone(), cfg.queue_wakeup));
    let media = ::media::MediaStore::configured(&cfg)?;
    // Not fatal, like the database: the API still starts, and the error says what to fix.
    match media.check().await {
        Ok(()) => tracing::info!(stage = "startup", media = %media.describe(), "media store reachable"),
        Err(e) => {
            tracing::error!(stage = "media.unreachable", media = %media.describe(), error = %e, "images and files cannot be stored or shown")
        }
    }
    let channels = Arc::new(channels::Channels::new(cfg.mock_channels.clone()));
    tokio::spawn(channels.clone().keep_fresh(pg.clone()));
    let state = web::Data::new(AppState {
        pg,
        redis,
        cfg: Arc::new(cfg),
        storage,
        hub,
        pending,
        waker,
        outbound_waker,
        media,
        sessions: auth::SessionCache::default(),
        assignment: state::AssignmentCache::default(),
        channels,
    });

    HttpServer::new(move || {
        let pool = state.pg.clone();
        let ingest_pool = ingest_pg.clone();
        App::new()
            .app_data(state.clone())
            .app_data(web::PayloadConfig::new(webhook::MAX_BODY_BYTES))
            // Inside the timing below, so that refused requests are logged too.
            .wrap(actix_web::middleware::from_fn(auth::guard))
            .wrap_fn(move |req, srv| {
                let method = req.method().to_string();
                let path = req.path().to_string();
                let started = std::time::Instant::now();
                let fut = srv.call(req);
                let pool = pool.clone();
                let ingest_pool = ingest_pool.clone();
                async move {
                    // pg_ms well above the query time with pg_idle = 0 means waiting for a pool connection.
                    let (res, t) = common::timing::measure(fut).await;
                    let res = res?;
                    tracing::info!(
                        stage = "http",
                        method = %method,
                        path = %path,
                        status = res.status().as_u16(),
                        duration_ms = started.elapsed().as_millis() as u64,
                        pg_ms = t.pg_ms.round() as u64,
                        pg_calls = t.pg_calls,
                        redis_ms = t.redis_ms.round() as u64,
                        redis_calls = t.redis_calls,
                        pg_idle = pool.num_idle(),
                        ingest_idle = ingest_pool.num_idle(),
                        "request"
                    );
                    Ok(res)
                }
            })
            // Outermost: on every answer, the 401s and 403s of the guard too.
            .wrap(security_headers())
            .configure(health::routes)
            .configure(auth::routes)
            .configure(|c| {
                if mock_webhooks {
                    webhook::routes(c);
                }
                if zalo_webhook {
                    inbound::zalo_oa::routes(c);
                }
                if facebook_webhook {
                    inbound::facebook::routes(c);
                }
            })
            .configure(conversations::routes)
            .configure(replies::routes)
            .configure(labels::routes)
            .configure(label_report::routes)
            .configure(staff_report::routes)
            .configure(login_history::routes)
            .configure(pages::routes)
            .configure(connections::routes)
            .configure(notes::routes)
            .configure(appointments::routes)
            .configure(customers::routes)
            .configure(marks::routes)
            .configure(quick_messages::routes)
            .configure(staff_admin::routes)
            .configure(assignment::routes)
            .configure(media::routes)
            .configure(ws::routes)
    })
    // The web app's proxy (Next, every /api request) keeps idle connections about 5 s, actix's default too: at that
    // edge it sent a request down a connection this side had just closed, and the person got a 500 ("socket hang up").
    // Longer here, so the proxy always lets go first.
    .keep_alive(std::time::Duration::from_secs(75))
    .bind(&bind)
    .with_context(|| format!("cannot bind {bind}"))?
    .run()
    .await
    .context("http server stopped with error")
}

/// On every answer of the API. It serves JSON and files, never a page: nothing it sends may run a script, load
/// anything, or be framed by another site, even a file opened in a tab on its own. A header a handler set itself
/// is kept.
fn security_headers() -> actix_web::middleware::DefaultHeaders {
    actix_web::middleware::DefaultHeaders::new()
        .add((
            "Content-Security-Policy",
            "default-src 'none'; frame-ancestors 'none'; sandbox",
        ))
        .add(("X-Content-Type-Options", "nosniff"))
        .add(("X-Frame-Options", "DENY"))
        .add(("Referrer-Policy", "no-referrer"))
        .add(("Cross-Origin-Resource-Policy", "same-site"))
}

#[cfg(test)]
mod tests {
    use actix_web::{App, HttpResponse, test, web};

    #[actix_web::test]
    async fn every_answer_has_the_security_headers_and_a_handler_keeps_its_own() {
        let app = test::init_service(
            App::new()
                .wrap(super::security_headers())
                .route(
                    "/json",
                    web::get().to(|| async { HttpResponse::Unauthorized().finish() }),
                )
                .route(
                    "/own",
                    web::get()
                        .to(|| async { HttpResponse::Ok().insert_header(("Referrer-Policy", "origin")).finish() }),
                ),
        )
        .await;
        let res = test::call_service(&app, test::TestRequest::get().uri("/json").to_request()).await;
        let h = res.headers();
        assert_eq!(
            h.get("content-security-policy").unwrap(),
            "default-src 'none'; frame-ancestors 'none'; sandbox"
        );
        assert_eq!(h.get("x-content-type-options").unwrap(), "nosniff");
        assert_eq!(h.get("x-frame-options").unwrap(), "DENY");
        let res = test::call_service(&app, test::TestRequest::get().uri("/own").to_request()).await;
        assert_eq!(res.headers().get("referrer-policy").unwrap(), "origin");
    }
}
