//! `/health/ready`: 200 = ready, 503 = not. Redis is reported but never required: webhooks only need
//! PG, and an unready API on a Redis outage would make a load balancer stop taking webhooks.

use std::time::Duration;

use actix_web::{HttpResponse, get, web};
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
            Ok(()) => Self {
                ok: true,
                required,
                error: None,
            },
            Err(e) => Self {
                ok: false,
                required,
                error: Some(e),
            },
        }
    }
}

#[derive(Serialize)]
struct ReadyReport {
    status: &'static str,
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

    let queue_schema = match &pg {
        Ok(()) => match database::table_exists(&state.pg, "apalis.jobs").await {
            Ok(true) => Ok(()),
            Ok(false) => Err("apalis.jobs missing: run `mtm-api migrate`".to_string()),
            Err(e) => Err(format!("{e:#}")),
        },
        Err(_) => Err("skipped: postgres not reachable".to_string()),
    };

    let redis = ping_redis(&state.redis).await;

    let mut checks = Checks {
        postgres: Check::from(pg, true),
        queue_schema: Check::from(queue_schema, true),
        redis: Check::from(redis, false),
    };
    let is_ready = [&checks.postgres, &checks.queue_schema, &checks.redis]
        .iter()
        .all(|c| c.ok || !c.required);

    if !is_ready || !checks.redis.ok {
        tracing::warn!(stage = "health", postgres = ?checks.postgres.error, queue_schema = ?checks.queue_schema.error,
            redis = ?checks.redis.error, "not ready, or Redis down");
    }
    // Public (anyone reaches /api/health/ready): in production the errors, with host names and the like, stay in
    // the log; only ok / not ok is answered.
    if state.cfg.production {
        for c in [&mut checks.postgres, &mut checks.queue_schema, &mut checks.redis] {
            c.error = None;
        }
    }
    let report = ReadyReport {
        status: if is_ready { "ready" } else { "unready" },
        checks,
    };
    if is_ready {
        HttpResponse::Ok().json(report)
    } else {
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
