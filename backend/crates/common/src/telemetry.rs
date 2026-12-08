//! Structured logging.
//!
//! - Default: one JSON object per line, easy to grep/filter by `trace_id`, `message_id`, `job_id`...
//! - `LOG_FORMAT=pretty`: human-readable output for local debugging.
//! - Level via `RUST_LOG` (e.g. `RUST_LOG=info,sqlx=warn`).

use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

/// Install the global subscriber. Call once, at the start of `main`.
pub fn init(service: &'static str) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,apalis=info,actix_server=warn"));
    let pretty = std::env::var("LOG_FORMAT").is_ok_and(|v| v == "pretty");

    let registry = tracing_subscriber::registry().with(filter);
    if pretty {
        registry.with(fmt::layer().with_target(false)).init();
    } else {
        registry
            .with(
                fmt::layer()
                    .json()
                    .flatten_event(true)
                    .with_current_span(true)
                    .with_span_list(false)
                    .with_target(false),
            )
            .init();
    }
    tracing::info!(service, stage = "startup", "logging initialised");
}
