//! The Redis side of realtime: the pending cache (ADR-004), the subscriber that feeds the hub, the publisher and the
//! queue wake-up. Needs `docker compose up -d redis`, then `cargo test -p realtime -- --include-ignored`.
//!
//! The pending hash lives in Redis database 15 (`REDIS_TEST_URL`), away from the app's. Pub/Sub is shared by all
//! databases, so the events these tests publish also reach a dev API running on the same Redis: they are for the
//! channel `realtime-test`, which no page of the web app shows, and the sockets drop them.

use std::time::{Duration, Instant};

use chrono::Utc;
use contracts::{MessageDto, MessageState, REALTIME_CHANNEL, RealtimeEvent};
use futures::StreamExt;
use realtime::{Hub, PendingAdd, PendingStore, Publisher, QueueWaker};

const CHANNEL: &str = "realtime-test";

fn client() -> redis::Client {
    let url = std::env::var("REDIS_TEST_URL").unwrap_or_else(|_| "redis://127.0.0.1:56379/15".to_string());
    redis::Client::open(url).expect("REDIS_TEST_URL")
}

fn message(key: &str) -> MessageDto {
    MessageDto {
        message_key: key.to_string(),
        id: None,
        channel_id: CHANNEL.into(),
        conversation_id: None,
        external_conversation_id: "conv-realtime-test".into(),
        external_message_id: key.to_string(),
        sender_id: "customer".into(),
        staff_id: None,
        direction: "inbound".into(),
        content: "xin chào".into(),
        attachments: Vec::new(),
        quote: None,
        sent_at: Utc::now(),
        received_at: Utc::now(),
        persisted_at: None,
        state: MessageState::Pending,
        trace_id: format!("trace-{key}"),
        delivery: None,
    }
}

fn pending_event(m: &MessageDto) -> String {
    serde_json::to_string(&RealtimeEvent::MessagePending {
        event_id: format!("event-{}", m.message_key),
        channel_id: CHANNEL.into(),
        message: m.clone(),
    })
    .unwrap()
}

fn unique(tag: &str) -> String {
    format!("rt-{tag}-{}", ulid::Ulid::generate())
}

/// A connection subscribed to the realtime channel, for checking what was published.
async fn listen() -> redis::aio::PubSub {
    let mut pubsub = client().get_async_pubsub().await.expect("redis");
    pubsub.subscribe(REALTIME_CHANNEL).await.expect("subscribe");
    pubsub
}

/// The next payload on `pubsub` that contains `needle` (other tests, or a dev API, may publish too).
async fn published(pubsub: &mut redis::aio::PubSub, needle: &str, within: Duration) -> Option<String> {
    let mut stream = pubsub.on_message();
    tokio::time::timeout(within, async {
        while let Some(msg) = stream.next().await {
            let payload: String = msg.get_payload().unwrap_or_default();
            if payload.contains(needle) {
                return Some(payload);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

fn keys(view: &[MessageDto]) -> Vec<&str> {
    view.iter().map(|m| m.message_key.as_str()).collect()
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn a_pending_message_is_stored_once_and_published_with_it() {
    let store = PendingStore::new(client());
    let m = message(&unique("add"));
    let mut pubsub = listen().await;

    assert_eq!(store.add(&m, &pending_event(&m)).await.unwrap(), PendingAdd::Added);
    let payload = published(&mut pubsub, &m.message_key, Duration::from_secs(2)).await;
    assert!(
        payload.is_some(),
        "the event goes out in the same step as the store (Lua)"
    );

    // The same webhook again (the platform retried): nothing stored, nothing published.
    assert_eq!(store.add(&m, &pending_event(&m)).await.unwrap(), PendingAdd::Skipped);
    assert!(
        published(&mut pubsub, &m.message_key, Duration::from_millis(300))
            .await
            .is_none()
    );

    // Another process reading the hash sees it.
    let other = PendingStore::new(client());
    assert!(keys(&other.list().await.unwrap().messages).contains(&m.message_key.as_str()));
    store.complete(std::slice::from_ref(&m.message_key)).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn a_committed_message_never_comes_back_as_pending() {
    let store = PendingStore::new(client());
    let m = message(&unique("done"));
    store.add(&m, &pending_event(&m)).await.unwrap();

    // The worker committed it: the tombstone goes in before the entry goes out.
    store.complete(std::slice::from_ref(&m.message_key)).await.unwrap();
    let fresh = PendingStore::new(client());
    assert!(!keys(&fresh.list().await.unwrap().messages).contains(&m.message_key.as_str()));

    // A late add (the webhook's write-behind lost the race with the commit) is refused, and not published.
    let mut pubsub = listen().await;
    assert_eq!(store.add(&m, &pending_event(&m)).await.unwrap(), PendingAdd::Skipped);
    assert!(
        published(&mut pubsub, &m.message_key, Duration::from_millis(300))
            .await
            .is_none()
    );
    assert!(!keys(&PendingStore::new(client()).list().await.unwrap().messages).contains(&m.message_key.as_str()));

    // The tombstone does not stay for ever.
    let mut conn = client().get_multiplexed_async_connection().await.unwrap();
    let ttl: i64 = redis::cmd("TTL")
        .arg(format!("{}{}", contracts::DONE_KEY_PREFIX, m.message_key))
        .query_async(&mut conn)
        .await
        .unwrap();
    assert!(ttl > 0 && ttl <= contracts::DONE_TTL_SECS as i64, "ttl {ttl}");
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn removing_stale_entries_and_completing_nothing() {
    let store = PendingStore::new(client());
    let m = message(&unique("stale"));
    store.add(&m, &pending_event(&m)).await.unwrap();
    store.remove(std::slice::from_ref(&m.message_key)).await.unwrap();
    assert!(!keys(&PendingStore::new(client()).list().await.unwrap().messages).contains(&m.message_key.as_str()));
    // Empty lists are no-ops, not errors.
    store.remove(&[]).await.unwrap();
    store.complete(&[]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn readers_share_one_snapshot_that_follows_this_process() {
    let store = PendingStore::new(client());
    let (a, b) = (message(&unique("snap-a")), message(&unique("snap-b")));
    store.add(&a, &pending_event(&a)).await.unwrap();

    let first = store.list().await.unwrap();
    assert!(!first.verified);
    let again = store.list().await.unwrap();
    assert_eq!(
        again.generation, first.generation,
        "a second reader within 200 ms reuses the snapshot"
    );

    // What this process adds or completes shows in the snapshot at once, without reading Redis again.
    store.add(&b, &pending_event(&b)).await.unwrap();
    let with_b = store.list().await.unwrap();
    assert_eq!(with_b.generation, first.generation);
    assert!(keys(&with_b.messages).contains(&b.message_key.as_str()));
    store.complete(std::slice::from_ref(&b.message_key)).await.unwrap();
    assert!(!keys(&store.list().await.unwrap().messages).contains(&b.message_key.as_str()));

    // A reader found `a` already in PostgreSQL: later readers of this snapshot skip it and the check.
    store.verified(first.generation, std::slice::from_ref(&a.message_key));
    let checked = store.list().await.unwrap();
    assert!(checked.verified);
    assert!(!keys(&checked.messages).contains(&a.message_key.as_str()));
    // A check of an older snapshot changes nothing.
    store.verified(first.generation + 100, &[]);

    // After 200 ms the hash is read again: a new generation, not yet checked.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let later = store.list().await.unwrap();
    assert!(later.generation > first.generation);
    assert!(!later.verified);
    store.complete(std::slice::from_ref(&a.message_key)).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn the_subscriber_hands_events_to_the_hub_and_skips_junk() {
    let hub = Hub::new();
    let mut rx = hub.subscribe();
    let task = tokio::spawn(realtime::run_redis_subscriber(client(), hub.clone()));
    let conn = client().get_multiplexed_async_connection().await.unwrap();
    let publish = |payload: String| {
        let mut conn = conn.clone();
        async move {
            redis::cmd("PUBLISH")
                .arg(REALTIME_CHANNEL)
                .arg(payload)
                .query_async::<i64>(&mut conn)
                .await
                .unwrap()
        }
    };

    let m = message(&unique("sub"));
    // The subscription starts in the background: publish until it is there.
    let deadline = Instant::now() + Duration::from_secs(5);
    let got = loop {
        // Junk first: it is logged and skipped, and the next event still arrives.
        publish("not an event".into()).await;
        publish(pending_event(&m)).await;
        match tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            Ok(Ok(msg)) if msg.json.contains(&m.message_key) => break msg,
            _ if Instant::now() < deadline => continue,
            _ => panic!("the subscriber never passed the event on"),
        }
    };
    assert_eq!(got.channel_id.as_deref(), Some(CHANNEL));
    task.abort();
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn the_publisher_reaches_every_api_process() {
    let mut pubsub = listen().await;
    let mut publisher = Publisher::new(client());
    let m = message(&unique("pub"));
    let receivers = publisher.publish(&pending_event(&m)).await.unwrap();
    assert!(receivers >= 1, "at least the listener of this test");
    assert!(
        published(&mut pubsub, &m.message_key, Duration::from_secs(2))
            .await
            .is_some()
    );
    // After a reset it connects again by itself.
    publisher.reset();
    assert!(publisher.publish(&pending_event(&m)).await.unwrap() >= 1);
}

#[tokio::test]
#[ignore = "requires docker compose redis on 127.0.0.1:56379"]
async fn a_burst_of_wake_ups_becomes_a_few_publishes() {
    // A channel of this test only: the workers listen on the real one.
    let channel: &'static str = Box::leak(unique("wake").into_boxed_str());
    let mut pubsub = client().get_async_pubsub().await.unwrap();
    pubsub.subscribe(channel).await.unwrap();
    let waker = QueueWaker::spawn_on(client(), channel);

    for _ in 0..500 {
        waker.wake();
    }
    let mut count = 0;
    let mut stream = pubsub.on_message();
    while tokio::time::timeout(Duration::from_millis(500), stream.next())
        .await
        .is_ok()
    {
        count += 1;
    }
    // One slot: what comes while a publish is under way is covered by the next one.
    assert!((1..=10).contains(&count), "{count} publishes for 500 wake-ups");
}

/// Redis is down: a webhook must not wait behind it. No Redis needed, only a port nothing listens on.
#[tokio::test]
async fn with_redis_down_the_pending_cache_fails_fast_and_stops_trying_for_a_while() {
    let dead = PendingStore::new(redis::Client::open("redis://127.0.0.1:1/15").unwrap());
    let m = message("rt-dead");

    let started = Instant::now();
    assert!(dead.add(&m, &pending_event(&m)).await.is_err());
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "first try: {:?}",
        started.elapsed()
    );

    // Cooling down: the next calls do not even try to connect.
    let started = Instant::now();
    for _ in 0..20 {
        assert!(dead.add(&m, &pending_event(&m)).await.is_err());
        assert!(dead.list().await.is_err());
    }
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "while cooling down: {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn waking_the_workers_never_blocks_even_with_redis_down() {
    let waker = QueueWaker::spawn_on(redis::Client::open("redis://127.0.0.1:1").unwrap(), "rt-dead-wake");
    let started = Instant::now();
    for _ in 0..10_000 {
        waker.wake();
    }
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "{:?}",
        started.elapsed()
    );
}
