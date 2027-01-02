//! Redis Pub/Sub is a hint only: PG (outbox + REST) is the truth, clients reload over REST after a reconnect or `resync`.

mod hub;
mod pending;
mod publisher;
mod subscriber;
mod waker;

pub use hub::{Hub, HubMessage};
pub use pending::{PendingAdd, PendingStore};
pub use publisher::Publisher;
pub use subscriber::run_redis_subscriber;
pub use waker::QueueWaker;

/// The Redis client of `REDIS_URL`, with `REDIS_PASSWORD` when it is set (any character works there, where in the
/// URL a `/` or `@` of a random password would break it).
pub fn client(cfg: &common::AppConfig) -> redis::RedisResult<redis::Client> {
    use redis::IntoConnectionInfo;
    let mut info = cfg.redis_url.as_str().into_connection_info()?;
    if let Some(password) = &cfg.redis_password {
        let settings = info.redis_settings().clone().set_password(password.expose());
        info = info.set_redis_settings(settings);
    }
    redis::Client::open(info)
}
