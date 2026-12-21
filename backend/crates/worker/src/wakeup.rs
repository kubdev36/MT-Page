//! Apalis parks after an empty fetch and fetches again only when its poll stream yields: on a
//! wake-up hint (Redis or PG LISTEN) or every QUEUE_POLL_MS as a fallback for lost hints.
//! `notify_one` keeps one permit, so a hint arriving while the worker is busy is not lost.

use std::{sync::Arc, time::Duration};

use common::{AppConfig, QueueWakeup};
use contracts::QUEUE_WAKE_CHANNEL;
use futures::{StreamExt, stream::BoxStream};
use tokio::sync::Notify;

const APALIS_CHANNEL: &str = "apalis::job::insert";

pub fn spawn_source(cfg: &AppConfig, redis: redis::Client, pool: sqlx::PgPool) -> Arc<Notify> {
    let notify = Arc::new(Notify::new());
    match cfg.queue_wakeup {
        QueueWakeup::Redis => tokio::spawn(redis_loop(redis, QUEUE_WAKE_CHANNEL, notify.clone())),
        QueueWakeup::Notify => tokio::spawn(pg_loop(pool, notify.clone())),
    };
    notify
}

pub fn stream(notify: Arc<Notify>, poll: Duration) -> BoxStream<'static, ()> {
    futures::stream::unfold(notify, move |n| async move {
        tokio::select! {
            _ = n.notified() => {}
            _ = tokio::time::sleep(poll) => {}
        }
        Some(((), n))
    })
    .boxed()
}

pub fn spawn_redis_source(redis: redis::Client, channel: &'static str) -> Arc<Notify> {
    let notify = Arc::new(Notify::new());
    tokio::spawn(redis_loop(redis, channel, notify.clone()));
    notify
}

async fn redis_loop(client: redis::Client, channel: &'static str, notify: Arc<Notify>) {
    let mut backoff = Duration::from_millis(500);
    loop {
        match redis_once(&client, channel, &notify).await {
            Ok(()) => tracing::warn!(stage = "queue.wake", channel, "redis wake-up subscription ended"),
            Err(e) => {
                tracing::warn!(stage = "queue.wake", channel, error = %e, "redis wake-up subscription failed, polling only")
            }
        }
        // A hint may have been missed while disconnected: fetch once now.
        notify.notify_one();
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

async fn redis_once(client: &redis::Client, channel: &str, notify: &Notify) -> redis::RedisResult<()> {
    let mut pubsub = client.get_async_pubsub().await?;
    pubsub.subscribe(channel).await?;
    tracing::info!(stage = "queue.wake", channel, "subscribed (redis wake-up)");
    let mut messages = pubsub.on_message();
    while messages.next().await.is_some() {
        notify.notify_one();
    }
    Ok(())
}

async fn pg_loop(pool: sqlx::PgPool, notify: Arc<Notify>) {
    let mut backoff = Duration::from_millis(500);
    loop {
        match pg_once(&pool, &notify).await {
            Ok(()) => tracing::warn!(stage = "queue.wake", "pg listener ended"),
            Err(e) => tracing::warn!(stage = "queue.wake", error = %e, "pg listener failed, polling only"),
        }
        notify.notify_one();
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

async fn pg_once(pool: &sqlx::PgPool, notify: &Notify) -> Result<(), sqlx::Error> {
    let mut listener = sqlx::postgres::PgListener::connect_with(pool).await?;
    listener.listen(APALIS_CHANNEL).await?;
    tracing::info!(
        stage = "queue.wake",
        channel = APALIS_CHANNEL,
        "listening (pg notify wake-up)"
    );
    loop {
        listener.recv().await?;
        notify.notify_one();
    }
}
