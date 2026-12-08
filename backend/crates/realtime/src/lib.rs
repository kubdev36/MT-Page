//! Realtime transport (Redis Pub/Sub), shared by both processes.
//!
//!   worker: outbox dispatcher --[Publisher]--> Redis channel `mtm:events`
//!   api:    [run_redis_subscriber] --> [Hub] (tokio broadcast) --> every WebSocket session
//!
//! Redis Pub/Sub does not store messages. It is a fast hint only: PG (outbox + REST) is the truth,
//! and clients reload over REST after any reconnect or `resync` event.

mod hub;
mod publisher;
mod subscriber;

pub use hub::{Hub, HubMessage};
pub use publisher::Publisher;
pub use subscriber::run_redis_subscriber;
