use sqlx::PgPool;
use std::time::Duration;
use tokio::sync::watch;

pub async fn run(pool: PgPool, mut shutdown: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(Duration::from_secs(10));
    loop {
        tokio::select! {
            _ = shutdown.wait_for(|stop| *stop) => return,
            _ = tick.tick() => {}
        }
        match database::shop_review::reconcile(&pool).await {
            Ok(n) if n > 0 => tracing::info!(stage = "shop_review.resolved", count = n),
            Ok(_) => {}
            Err(e) => tracing::error!(stage = "shop_review.failed", error = %e),
        }
    }
}
