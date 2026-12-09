//! `GET /health/live`  - the process is running (no dependency check).
//! `GET /health/ready` - dependencies this role needs are usable. 200 = ready, 503 = not ready.
//!
//! Redis is reported but never required, in both modes: a webhook is accepted once its job is committed
//! in PG. Without Redis, mode C shows messages after the DB commit (fallback) and workers poll for jobs
//! (T14). Marking the API unready on a Redis outage would make a load balancer stop taking webhooks.

use std::time::Duration;

use actix_web::{HttpResponse, get, web};
use common::ProcessingMode;
use serde::Serialize;

use crate::state::AppState;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(live).service(ready);
}

#[derive(Serialize)]
struct Check {
    ok: bool,
    required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl Check {
    fn from(result: Result<(), String>, required: bool) -> Self {
        match result {
            Ok(()) => Self { ok: true, required, error: None },
            Err(e) => Self { ok: false, required, error: Some(e) },
        }
    }
}

#[derive(Serialize)]
struct ReadyReport {
    status: &'static str,
    mode: ProcessingMode,
    checks: Checks,
}

#[derive(Serialize)]
struct Checks {
    postgres: Check,
    queue_schema: Check,
    redis: Check,
}

#[get("/health/live")]
async fn live() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({ "status": "live" }))
}

#[get("/health/ready")]
async fn ready(state: web::Data<AppState>) -> HttpResponse {
    let pg = database::ping(&state.pg, Duration::from_secs(1))
        .await
        .map_err(|e| format!("{e:#}"));

    // The queue lives in PG: if PG is down this check is skipped rather than reported twice.
    let queue_schema = match &pg {
        Ok(()) => match database::table_exists(&state.pg, "apalis.jobs").await {
            Ok(true) => Ok(()),
            Ok(false) => Err("apalis.jobs missing: run `mtm-api migrate`".to_string()),
            Err(e) => Err(format!("{e:#}")),
        },
        Err(_) => Err("skipped: postgres not reachable".to_string()),
    };

    let redis = ping_redis(&state.redis).await;

    let checks = Checks {
        postgres: Check::from(pg, true),
        queue_schema: Check::from(queue_schema, true),
        redis: Check::from(redis, false),
    };
    let is_ready = [&checks.postgres, &checks.queue_schema, &checks.redis]
        .iter()
        .all(|c| c.ok || !c.required);

    let report = ReadyReport {
        status: if is_ready { "ready" } else { "unready" },
        mode: state.cfg.processing_mode,
        checks,
    };
    if is_ready {
        HttpResponse::Ok().json(report)
    } else {
        tracing::warn!(stage = "health", "not ready");
        HttpResponse::ServiceUnavailable().json(report)
    }
}

async fn ping_redis(client: &redis::Client) -> Result<(), String> {
    let attempt = async {
        let mut con = client.get_multiplexed_async_connection().await?;
        redis::cmd("PING").query_async::<String>(&mut con).await
    };
    match tokio::time::timeout(Duration::from_millis(500), attempt).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("redis ping timed out".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::{App, test};

    #[actix_web::test]
    async fn live_returns_200_without_dependencies() {
        let app = test::init_service(App::new().service(live)).await;
        let resp = test::call_service(&app, test::TestRequest::get().uri("/health/live").to_request()).await;
        assert!(resp.status().is_success());
    }
}
