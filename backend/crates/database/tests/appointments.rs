//! Lịch hẹn. Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`. Each test uses
//! its own channel and staff; the sweep may take other tests' appointments too, which they allow.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use contracts::{AppointmentDto, AppointmentInput, ENVELOPE_SCHEMA_VERSION, MessageEnvelope, Repeat};
use database::{
    appointments::{self, Finish, Save, Tab},
    assignment::Visibility,
    ingest_batch::persist_batch,
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

async fn conversation(pool: &PgPool, channel: &str) -> i64 {
    let who = unique("c");
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: unique("m"),
        external_customer_id: who.clone(),
        external_conversation_id: who.clone(),
        content: "hi".into(),
        sent_at: Utc::now(),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    };
    persist_batch(pool, &[env]).await.unwrap();
    sqlx::query_scalar("SELECT id FROM conversations WHERE channel_id = $1 AND external_conversation_id = $2")
        .bind(channel)
        .bind(&who)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn staff(pool: &PgPool, name: &str) -> i64 {
    let username = format!("it.{}", ulid_like());
    sqlx::query_scalar(
        "INSERT INTO staff (username, display_name, group_id)
         VALUES ($1, $2, (SELECT id FROM permission_groups WHERE kind = 'agent' LIMIT 1)) RETURNING id",
    )
    .bind(username)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Unique across tests running at once.
fn ulid_like() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}{n}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn input(content: &str, at: DateTime<Utc>, recipients: &[i64]) -> AppointmentInput {
    AppointmentInput {
        content: content.into(),
        remind_at: at,
        recipient_ids: recipients.to_vec(),
        repeat: Repeat::None,
        repeat_until: None,
    }
}

fn saved(s: Save) -> AppointmentDto {
    match s {
        Save::Saved(a) => *a,
        _ => panic!("not saved"),
    }
}

/// Moves it into the past, as time would.
async fn make_due(pool: &PgPool, id: i64, ago: Duration) {
    sqlx::query("UPDATE appointments SET remind_at = now() - $2, series_anchor = now() - $2 WHERE id = $1")
        .bind(id)
        .bind(ago)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires docker compose postgres (docker compose up -d --wait)"]
async fn made_listed_by_tab_and_only_in_scope() {
    let pool = pool().await;
    let channel = unique("ch");
    let scope = vec![channel.clone()];
    let conv = conversation(&pool, &channel).await;
    let lan = staff(&pool, "Lan").await;
    let minh = staff(&pool, "Minh").await;
    let soon = Utc::now() + Duration::minutes(10);
    let later = Utc::now() + Duration::days(2);

    let a = saved(
        appointments::create(&pool, &scope, conv, &input("Gọi lại báo giá", soon, &[minh, minh]), lan)
            .await
            .unwrap(),
    );
    assert_eq!(a.recipient_ids, vec![minh], "deduplicated");
    assert_eq!(a.created_by_name.as_deref(), Some("Lan"));
    assert_eq!(a.status, "pending");
    let b = saved(
        appointments::create(&pool, &scope, conv, &input("Hỏi lại size", later, &[lan]), lan)
            .await
            .unwrap(),
    );

    // Out of scope, or someone who is not there.
    assert!(matches!(
        appointments::create(&pool, &[unique("other")], conv, &input("x", soon, &[lan]), lan)
            .await
            .unwrap(),
        Save::NotFound
    ));
    assert!(matches!(
        appointments::create(&pool, &scope, conv, &input("x", soon, &[lan, -5]), lan)
            .await
            .unwrap(),
        Save::InvalidRecipient
    ));

    let listed = appointments::of_conversation(&pool, &scope, conv, 50).await.unwrap();
    assert_eq!(
        listed.iter().map(|x| x.id).collect::<Vec<_>>(),
        vec![b.id, a.id],
        "latest reminder first"
    );

    // Minh is told of the first only; Lan made both.
    let (items, counts) = appointments::mine(&pool, &scope, &Visibility::everything(minh), Tab::All, 50)
        .await
        .unwrap();
    assert_eq!(items.iter().map(|x| x.id).collect::<Vec<_>>(), vec![a.id]);
    assert_eq!(items[0].conversation.as_ref().map(|c| c.id), Some(conv));
    assert_eq!((counts.all, counts.upcoming), (1, 1));
    let (items, counts) = appointments::mine(&pool, &scope, &Visibility::everything(lan), Tab::Upcoming, 50)
        .await
        .unwrap();
    assert_eq!(
        items.iter().map(|x| x.id).collect::<Vec<_>>(),
        vec![a.id],
        "within 15 minutes"
    );
    assert_eq!((counts.all, counts.upcoming, counts.overdue), (2, 1, 0));

    // The ⏰ mark of the conversation: the soonest of the two, for anyone who sees it; none for who does not.
    let marks = appointments::open_marks(&pool, &scope, &Visibility::everything(minh), 100)
        .await
        .unwrap();
    let mark = marks.iter().find(|m| m.conversation_id == conv).expect("marked");
    assert_eq!((mark.appointment_id, mark.count), (a.id, 2));
    let hidden = Visibility {
        all: false,
        channels: Vec::new(),
        staff_id: minh,
        teams: Vec::new(),
    };
    assert!(
        appointments::open_marks(&pool, &scope, &hidden, 100)
            .await
            .unwrap()
            .is_empty()
    );

    // Someone neither told, nor its maker, who does not see the conversation (Chia hội thoại) cannot touch it.
    let stranger = staff(&pool, "Hùng").await;
    let unseen = Visibility {
        all: false,
        channels: Vec::new(),
        staff_id: stranger,
        teams: Vec::new(),
    };
    assert!(matches!(
        appointments::finish(&pool, &scope, &unseen, a.id, false).await.unwrap(),
        Finish::NotFound
    ));
    assert!(matches!(
        appointments::update(&pool, &scope, &unseen, a.id, &input("y", later, &[lan]), Utc::now())
            .await
            .unwrap(),
        Save::NotFound
    ));

    // Finished: done, then cancelling it is refused; doing it again is fine.
    let Finish::Finished(done) = appointments::finish(&pool, &scope, &Visibility::everything(minh), a.id, true)
        .await
        .unwrap()
    else {
        panic!("not finished");
    };
    assert_eq!(
        (done.status.as_str(), done.finished_by_name.as_deref()),
        ("done", Some("Minh"))
    );
    assert!(matches!(
        appointments::finish(&pool, &scope, &Visibility::everything(minh), a.id, true)
            .await
            .unwrap(),
        Finish::Finished(_)
    ));
    assert!(matches!(
        appointments::finish(&pool, &scope, &Visibility::everything(minh), a.id, false).await.unwrap(),
        Finish::Already(s) if s == "done"
    ));
    assert!(matches!(
        appointments::update(&pool, &scope, &Visibility::everything(lan), a.id, &input("y", later, &[lan]), Utc::now())
            .await
            .unwrap(),
        Save::Finished(s) if s == "done"
    ));
    let (_, counts) = appointments::mine(&pool, &scope, &Visibility::everything(lan), Tab::Done, 50)
        .await
        .unwrap();
    assert_eq!((counts.done, counts.upcoming), (1, 0));
}

#[tokio::test]
#[ignore = "requires docker compose postgres (docker compose up -d --wait)"]
async fn due_told_once_repeated_and_counted() {
    let pool = pool().await;
    let channel = unique("ch");
    let scope = vec![channel.clone()];
    let conv = conversation(&pool, &channel).await;
    let lan = staff(&pool, "Lan").await;
    let minh = staff(&pool, "Minh").await;
    let mut daily = input("Nhắc khách chuyển khoản", Utc::now() + Duration::hours(1), &[minh]);
    daily.repeat = Repeat::Daily;
    let a = saved(appointments::create(&pool, &scope, conv, &daily, lan).await.unwrap());
    make_due(&pool, a.id, Duration::minutes(2)).await;

    // "Bạn có 1 lịch nhắc hẹn" for its recipient, not for the one who made it.
    assert_eq!(appointments::waiting(&pool, &scope, minh).await.unwrap(), 1);
    assert_eq!(appointments::waiting(&pool, &scope, lan).await.unwrap(), 0);
    let (_, counts) = appointments::mine(&pool, &scope, &Visibility::everything(minh), Tab::Overdue, 50)
        .await
        .unwrap();
    assert_eq!(counts.overdue, 1);

    // The sweep tells them once and makes tomorrow's, for the same people.
    appointments::sweep(&pool, 1000).await.unwrap();
    appointments::sweep(&pool, 1000).await.unwrap();
    let all = appointments::of_conversation(&pool, &scope, conv, 50).await.unwrap();
    assert_eq!(all.len(), 2, "one next occurrence, however many sweeps");
    let next = &all[0];
    assert_eq!(next.remind_at - all[1].remind_at, Duration::days(1));
    assert_eq!((next.recipient_ids.clone(), next.repeat), (vec![minh], Repeat::Daily));
    let told: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT payload FROM outbox_events WHERE event_type = 'appointments.changed' AND aggregate_id = $1
         AND event_key LIKE '%:due'",
    )
    .bind(a.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(told.len(), 1);
    let mut staff_told = told[0]["staff"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect::<Vec<_>>();
    staff_told.sort_unstable();
    assert_eq!(staff_told, {
        let mut v = vec![lan, minh];
        v.sort_unstable();
        v
    });

    // A new time is told again, but makes no second next occurrence.
    let at = Utc::now() + Duration::minutes(30);
    assert!(matches!(
        appointments::update(
            &pool,
            &scope,
            &Visibility::everything(lan),
            a.id,
            &input("x", Utc::now() - Duration::hours(1), &[minh]),
            Utc::now()
        )
        .await
        .unwrap(),
        Save::PastTime
    ));
    let mut moved = daily.clone();
    moved.remind_at = at;
    saved(
        appointments::update(&pool, &scope, &Visibility::everything(lan), a.id, &moved, Utc::now())
            .await
            .unwrap(),
    );
    make_due(&pool, a.id, Duration::seconds(1)).await;
    appointments::sweep(&pool, 1000).await.unwrap();
    assert_eq!(
        appointments::of_conversation(&pool, &scope, conv, 50)
            .await
            .unwrap()
            .len(),
        2
    );

    // Counted until finished, tomorrow's too; a cancelled one is never due.
    assert_eq!(appointments::waiting(&pool, &scope, minh).await.unwrap(), 2);
    assert!(matches!(
        appointments::finish(&pool, &scope, &Visibility::everything(minh), a.id, true)
            .await
            .unwrap(),
        Finish::Finished(_)
    ));
    assert_eq!(appointments::waiting(&pool, &scope, minh).await.unwrap(), 1);
    let mut until = input("Hết hạn", Utc::now() + Duration::hours(1), &[minh]);
    until.repeat = Repeat::Weekly;
    until.repeat_until = Some(NaiveDate::from_ymd_opt(2000, 1, 1).unwrap());
    let c = saved(appointments::create(&pool, &scope, conv, &until, lan).await.unwrap());
    assert!(matches!(
        appointments::finish(&pool, &scope, &Visibility::everything(lan), c.id, false)
            .await
            .unwrap(),
        Finish::Finished(_)
    ));
    make_due(&pool, c.id, Duration::minutes(1)).await;
    appointments::sweep(&pool, 1000).await.unwrap();
    assert_eq!(
        appointments::of_conversation(&pool, &scope, conv, 50)
            .await
            .unwrap()
            .len(),
        3,
        "cancelled: no next"
    );
}

#[tokio::test]
#[ignore = "requires docker compose postgres (docker compose up -d --wait)"]
async fn a_one_off_already_told_then_made_to_repeat_repeats() {
    let pool = pool().await;
    let channel = unique("ch");
    let scope = vec![channel.clone()];
    let conv = conversation(&pool, &channel).await;
    let lan = staff(&pool, "Lan").await;
    let once = input("Gọi lại khách", Utc::now() + Duration::hours(1), &[lan]);
    let a = saved(appointments::create(&pool, &scope, conv, &once, lan).await.unwrap());
    make_due(&pool, a.id, Duration::minutes(2)).await;
    appointments::sweep(&pool, 1000).await.unwrap();
    let count = || async {
        appointments::of_conversation(&pool, &scope, conv, 50)
            .await
            .unwrap()
            .len()
    };
    assert_eq!(count().await, 1, "a one-off makes no next occurrence");

    // Still pending (told, not finished): the agent makes it daily from a new time.
    let mut daily = once.clone();
    daily.remind_at = Utc::now() + Duration::minutes(30);
    daily.repeat = Repeat::Daily;
    saved(
        appointments::update(&pool, &scope, &Visibility::everything(lan), a.id, &daily, Utc::now())
            .await
            .unwrap(),
    );
    make_due(&pool, a.id, Duration::seconds(1)).await;
    appointments::sweep(&pool, 1000).await.unwrap();
    let all = appointments::of_conversation(&pool, &scope, conv, 50).await.unwrap();
    assert_eq!(all.len(), 2, "told again, and tomorrow's made");
    assert_eq!(all[0].repeat, Repeat::Daily);
    assert_eq!(all[0].remind_at - all[1].remind_at, Duration::days(1));
}
