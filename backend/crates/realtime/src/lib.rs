//! Realtime transport (Redis Pub/Sub), shared by both processes.
//!
//!   worker: outbox dispatcher --[Publisher]--> Redis channel `mtm:events`
//!   api:    [run_redis_subscriber] --> [Hub] (tokio broadcast) --> every WebSocket session
//!
//! Redis Pub/Sub does not store messages. It is a fast hint only: PG (outbox + REST) is the truth,
//! and clients reload over REST after any reconnect or `resync` event.

//!
//! Mode C adds a pending cache (`pending.rs`): messages accepted (job durable) but not yet in PG.
//! `waker.rs`: API -> worker "job enqueued" hint on `mtm:queue:ingest` (`QUEUE_WAKEUP=redis`).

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
