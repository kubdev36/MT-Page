//! Thông tin khách hàng: the phone and email a customer writes are taken as their messages are stored (one by one
//! and in batches alike); a phone a staff member typed is kept; a message that arrives late does not replace a newer
//! phone; a staff member's change reaches every client; search finds a customer by name and by phone.
//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::{DateTime, Duration, Utc};
use contracts::{CustomerInput, ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{assignment::Visibility, contacts, ingest::persist_one, ingest_batch::persist_batch, search::search};
use sqlx::PgPool;

const CHANNEL: &str = "oa-test-001";

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn run_id(tag: &str) -> String {
    format!("ct-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn env(run: &str, n: u32, content: &str, sent_at: DateTime<Utc>) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: format!("trace-{run}-{n}"),
        platform: "mock".into(),
        channel_id: CHANNEL.into(),
        external_message_id: format!("{run}-m{n}"),
        external_customer_id: format!("{run}-cust"),
        external_conversation_id: format!("{run}-conv"),
        content: content.into(),
        sent_at,
        received_at: Utc::now(),
        raw_payload: serde_json::json!({ "n": n }),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    }
}

fn channels() -> Vec<String> {
    vec![CHANNEL.to_string()]
}

async fn conversation_id(pool: &PgPool, run: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM conversations WHERE channel_id = $1 AND external_conversation_id = $2")
        .bind(CHANNEL)
        .bind(format!("{run}-conv"))
        .fetch_one(pool)
        .await
        .expect("conversation")
}

/// (phone, phone_by_staff, email, every phone written, oldest first)
async fn customer(pool: &PgPool, run: &str) -> (Option<String>, bool, Option<String>, Vec<String>) {
    let c = contacts::get(pool, &channels(), conversation_id(pool, run).await)
        .await
        .unwrap()
        .expect("customer");
    let mut phones: Vec<String> = c.phones.into_iter().map(|p| p.phone).collect();
    phones.reverse();
    (c.phone, c.phone_by_staff, c.email, phones)
}

/// The `customerPhone` the newest event of the conversation carries.
async fn event_phone(pool: &PgPool, run: &str, event_type: &str) -> Option<String> {
    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM outbox_events WHERE aggregate_id = $1 AND event_type = $2 ORDER BY id DESC LIMIT 1",
    )
    .bind(conversation_id(pool, run).await)
    .bind(event_type)
    .fetch_one(pool)
    .await
    .expect("event");
    payload["conversation"]["customerPhone"].as_str().map(String::from)
}

fn input(name: &str, phone: &str) -> CustomerInput {
    domain::clean_customer(CustomerInput {
        name: Some(Some(name.into())),
        phone: Some(Some(phone.into())),
        email: None,
        address: None,
    })
    .unwrap()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_phone_written_in_a_message_becomes_the_customers_phone_and_rides_on_its_event() {
    let pool = pool().await;
    let run = run_id("one");
    let t = Utc::now() - Duration::minutes(5);
    persist_one(&pool, &env(&run, 1, "em chào shop", t)).await.unwrap();
    assert_eq!(customer(&pool, &run).await.0, None);

    persist_one(
        &pool,
        &env(
            &run,
            2,
            "sdt em 0909.123.456, mail Lan@Gmail.com",
            t + Duration::seconds(1),
        ),
    )
    .await
    .unwrap();
    let (phone, by_staff, email, phones) = customer(&pool, &run).await;
    assert_eq!(phone.as_deref(), Some("0909123456"));
    assert!(!by_staff);
    assert_eq!(email.as_deref(), Some("lan@gmail.com"));
    assert_eq!(phones, ["0909123456"]);
    // The list of every agent shows it at once.
    assert_eq!(
        event_phone(&pool, &run, "message.persisted").await.as_deref(),
        Some("0909123456")
    );
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn in_a_batch_the_newest_message_gives_the_phone_and_every_number_is_kept() {
    let pool = pool().await;
    let run = run_id("batch");
    let t = Utc::now() - Duration::minutes(5);
    // Out of order on purpose: the batch is not sorted by time.
    let batch = [
        env(&run, 2, "à nhầm, số mới 0912345678", t + Duration::seconds(2)),
        env(&run, 1, "số em 0909123456 hoặc 0281234567 không, 02838221234", t),
    ];
    persist_batch(&pool, &batch).await.unwrap();
    let (phone, _, _, phones) = customer(&pool, &run).await;
    assert_eq!(phone.as_deref(), Some("0912345678"));
    assert_eq!(phones, ["0909123456", "02838221234", "0912345678"]);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_message_that_arrives_late_does_not_replace_a_newer_phone() {
    let pool = pool().await;
    let run = run_id("late");
    let t = Utc::now() - Duration::minutes(5);
    persist_one(&pool, &env(&run, 2, "số mới 0912345678", t + Duration::seconds(10)))
        .await
        .unwrap();
    persist_one(&pool, &env(&run, 1, "số cũ 0909123456", t)).await.unwrap();
    let (phone, _, _, phones) = customer(&pool, &run).await;
    assert_eq!(phone.as_deref(), Some("0912345678"));
    // Still known as one they wrote, first seen at the older time.
    assert_eq!(phones, ["0909123456", "0912345678"]);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_phone_typed_by_staff_is_kept_until_cleared() {
    let pool = pool().await;
    let run = run_id("staff");
    let t = Utc::now() - Duration::minutes(5);
    persist_one(&pool, &env(&run, 1, "0909123456", t)).await.unwrap();
    let id = conversation_id(&pool, &run).await;

    let saved = contacts::update(&pool, &channels(), id, &input("Chị Lan", "0987 654 321"))
        .await
        .unwrap()
        .expect("updated");
    assert_eq!(saved.phone.as_deref(), Some("0987654321"));
    assert!(saved.phone_by_staff);
    assert_eq!(saved.name.as_deref(), Some("Chị Lan"));
    // Every client learns the new name and phone.
    assert_eq!(
        event_phone(&pool, &run, "customer.updated").await.as_deref(),
        Some("0987654321")
    );

    persist_one(&pool, &env(&run, 2, "gọi số 0912345678 nha", t + Duration::seconds(1)))
        .await
        .unwrap();
    let (phone, by_staff, _, phones) = customer(&pool, &run).await;
    assert_eq!(phone.as_deref(), Some("0987654321"));
    assert!(by_staff);
    assert_eq!(phones, ["0909123456", "0912345678"]);

    // Cleared: the next one the customer writes is taken again.
    contacts::update(&pool, &channels(), id, &input("Chị Lan", ""))
        .await
        .unwrap();
    persist_one(&pool, &env(&run, 3, "0933333333", t + Duration::seconds(2)))
        .await
        .unwrap();
    let (phone, by_staff, _, _) = customer(&pool, &run).await;
    assert_eq!(phone.as_deref(), Some("0933333333"));
    assert!(!by_staff);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn saving_the_details_without_touching_the_phone_leaves_it_taken_from_messages() {
    let pool = pool().await;
    let run = run_id("same");
    let t = Utc::now() - Duration::minutes(5);
    persist_one(&pool, &env(&run, 1, "0909123456", t)).await.unwrap();
    let id = conversation_id(&pool, &run).await;
    // The form sends every field: the phone as it was.
    let saved = contacts::update(&pool, &channels(), id, &input("Anh Nam", "0909123456"))
        .await
        .unwrap()
        .unwrap();
    assert!(!saved.phone_by_staff);
    persist_one(&pool, &env(&run, 2, "đổi số 0912345678", t + Duration::seconds(1)))
        .await
        .unwrap();
    assert_eq!(customer(&pool, &run).await.0.as_deref(), Some("0912345678"));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_phone_written_while_staff_save_the_address_is_kept() {
    let pool = pool().await;
    let run = run_id("apart");
    let t = Utc::now() - Duration::minutes(5);
    persist_one(&pool, &env(&run, 1, "em chào shop", t)).await.unwrap();
    let id = conversation_id(&pool, &run).await;
    contacts::update(&pool, &channels(), id, &input("Chị Lan", ""))
        .await
        .unwrap();
    // The form is open with no phone; meanwhile the customer writes one.
    persist_one(&pool, &env(&run, 2, "số em 0909123456", t + Duration::seconds(1)))
        .await
        .unwrap();
    let address = domain::clean_customer(CustomerInput {
        address: Some(Some("12 Lê Lợi".into())),
        ..Default::default()
    })
    .unwrap();
    let saved = contacts::update(&pool, &channels(), id, &address)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.phone.as_deref(), Some("0909123456"));
    assert!(!saved.phone_by_staff);
    assert_eq!(saved.address.as_deref(), Some("12 Lê Lợi"));
    assert_eq!(saved.name.as_deref(), Some("Chị Lan"));

    // The header saves the name alone: the address stays; null clears only what is sent.
    let name = CustomerInput {
        name: Some(Some("Lan".into())),
        address: Some(None),
        ..Default::default()
    };
    let saved = contacts::update(&pool, &channels(), id, &domain::clean_customer(name).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.name.as_deref(), Some("Lan"));
    assert_eq!(saved.address, None);
    assert_eq!(saved.phone.as_deref(), Some("0909123456"));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn out_of_scope_is_not_found() {
    let pool = pool().await;
    let run = run_id("scope");
    persist_one(&pool, &env(&run, 1, "0909123456", Utc::now()))
        .await
        .unwrap();
    let id = conversation_id(&pool, &run).await;
    let other = vec!["oa-test-002".to_string()];
    assert!(contacts::get(&pool, &other, id).await.unwrap().is_none());
    assert!(
        contacts::update(&pool, &other, id, &input("x", ""))
            .await
            .unwrap()
            .is_none()
    );
    assert!(contacts::get(&pool, &channels(), -5).await.unwrap().is_none());
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn search_finds_a_customer_by_name_and_by_phone() {
    let pool = pool().await;
    let run = run_id("search");
    // A phone no other test writes: the last 7 digits come from the run.
    let tail = format!(
        "{:07}",
        Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or_default()
            .rem_euclid(10_000_000)
    );
    let phone = format!("098{tail}");
    persist_one(
        &pool,
        &env(
            &run,
            1,
            &format!("số em {} {} {}", &phone[..4], &phone[4..7], &phone[7..]),
            Utc::now(),
        ),
    )
    .await
    .unwrap();
    let id = conversation_id(&pool, &run).await;
    let name = format!("Khách Tìm {tail}");
    contacts::update(&pool, &channels(), id, &input(&name, &phone))
        .await
        .unwrap();

    for text in [
        phone.clone(),
        phone[3..].to_string(),
        format!("+84 {}", &phone[1..]),
        format!("khach tim {tail}"),
    ] {
        let hits = search(&pool, &channels(), &Visibility::everything(0), &text)
            .await
            .unwrap();
        assert!(hits.iter().any(|h| h.conversation.id == id), "{text}");
        let hit = hits.iter().find(|h| h.conversation.id == id).unwrap();
        assert_eq!(hit.conversation.customer_name.as_deref(), Some(name.as_str()));
    }
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn the_list_with_a_phone_keeps_only_customers_with_one() {
    use database::read::{AssigneeFilter, ListFilter, list_conversations_for};
    let pool = pool().await;
    let with = run_id("has-phone");
    let without = run_id("no-phone");
    // The newest of the channel: on the first page.
    persist_one(&pool, &env(&without, 1, "còn hàng không shop", Utc::now()))
        .await
        .unwrap();
    persist_one(&pool, &env(&with, 1, "sdt em 0909 123 456", Utc::now()))
        .await
        .unwrap();
    let (with_id, without_id) = (
        conversation_id(&pool, &with).await,
        conversation_id(&pool, &without).await,
    );

    let filter = ListFilter {
        with_phone: true,
        ..AssigneeFilter::default().into()
    };
    let page = list_conversations_for(&pool, &channels(), &Visibility::everything(0), filter, None, 50)
        .await
        .unwrap();
    let ids: Vec<i64> = page.items.iter().map(|c| c.id).collect();
    assert!(ids.contains(&with_id));
    assert!(!ids.contains(&without_id));
    assert!(page.items.iter().all(|c| c.customer_phone.is_some()));

    // Without the filter both are there.
    let all = list_conversations_for(
        &pool,
        &channels(),
        &Visibility::everything(0),
        AssigneeFilter::default(),
        None,
        50,
    )
    .await
    .unwrap();
    let ids: Vec<i64> = all.items.iter().map(|c| c.id).collect();
    assert!(ids.contains(&with_id) && ids.contains(&without_id));
}
