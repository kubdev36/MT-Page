//! API side: keep one Redis subscription per process alive and feed the Hub.

use std::time::Duration;

use contracts::{REALTIME_CHANNEL, RealtimeEvent};
use futures::StreamExt;

use crate::Hub;

/// Keep a Redis subscription alive forever; reconnect with backoff.
pub async fn run_redis_subscriber(client: redis::Client, hub: Hub) {
    let mut backoff = Duration::from_millis(500);
    let mut connected_before = false;
    loop {
        match subscribe_once(&client, &hub, connected_before).await {
            Ok(()) => tracing::warn!(stage = "realtime.redis", "subscription ended (connection closed)"),
            Err(e) => tracing::warn!(stage = "realtime.redis", error = %e, "subscription failed"),
        }
        connected_before = true;
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

async fn subscribe_once(client: &redis::Client, hub: &Hub, is_reconnect: bool) -> redis::RedisResult<()> {
    let mut pubsub = client.get_async_pubsub().await?;
    pubsub.subscribe(REALTIME_CHANNEL).await?;
    tracing::info!(stage = "realtime.redis", channel = REALTIME_CHANNEL, "subscribed");
    if is_reconnect {
        // Events published while we were away are gone from Pub/Sub; tell clients to reload.
        hub.publish(&RealtimeEvent::Resync { reason: "server realtime link reconnected".into() });
    }

    let mut stream = pubsub.on_message();
    while let Some(msg) = stream.next().await {
        let payload: String = match msg.get_payload() {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(stage = "realtime.redis", error = %e, "non-text payload ignored");
                continue;
            }
        };
        match serde_json::from_str::<RealtimeEvent>(&payload) {
            Ok(event) => {
                if let RealtimeEvent::MessagePersisted { event_id, message, .. }
                | RealtimeEvent::MessagePending { event_id, message, .. }
                | RealtimeEvent::MessageUpdated { event_id, message, .. } = &event
                {
                    tracing::info!(
                        stage = "ws.fanout", event_id = %event_id, state = ?message.state,
                        trace_id = %message.trace_id, message_key = %message.message_key,
                    );
                }
                hub.publish(&event);
            }
            Err(e) => tracing::warn!(stage = "realtime.redis", error = %e, "unknown event ignored"),
        }
    }
    Ok(())
}
