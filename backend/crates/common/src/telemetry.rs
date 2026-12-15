//! JSON logs by default, `LOG_FORMAT=pretty` for humans, level via `RUST_LOG`.

use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

/// Call once, at the start of `main`.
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
