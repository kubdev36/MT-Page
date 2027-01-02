//! Báo cáo > Nhãn hội thoại and Lịch sử gắn gỡ nhãn. Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. Each test uses its own channels and groups, so other data does
//! not matter.

use chrono::{Duration, NaiveDate, Utc};
use contracts::{ENVELOPE_SCHEMA_VERSION, LabelInput, LabelReportDto, MessageEnvelope};
use database::{
    assignment::vietnam_day,
    ingest_batch::persist_batch,
    label_report::{self, LabelReportQuery},
    labels::{self, LabelChange},
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn label(name: &str) -> LabelInput {
    LabelInput {
        name: name.into(),
        shortcut: None,
        background: "#f43f5e".into(),
        color: "#ffffff".into(),
        position: None,
        enabled: true,
        version: None,
    }
}

/// A customer of `channel` writes; answers the conversation id.
async fn conversation(pool: &PgPool, channel: &str, who: &str) -> i64 {
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: unique("m"),
        external_customer_id: who.into(),
        external_conversation_id: who.into(),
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
        .bind(who)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A group used by `channel`, with labels of these names.
async fn group_with(pool: &PgPool, channel: &str, names: &[&str]) -> (i64, Vec<i64>) {
    let g = labels::create_group(pool, &unique("g")).await.unwrap();
    assert!(
        labels::update_group(pool, g, &unique("g"), &[channel.to_string()])
            .await
            .unwrap()
    );
    let mut ids = Vec::new();
    for n in names {
        ids.push(labels::create_label(pool, g, &label(n)).await.unwrap().unwrap());
    }
    (g, ids)
}

async fn add(pool: &PgPool, channel: &str, conversation: i64, label: i64) {
    let r = labels::add_label(pool, &[channel.to_string()], conversation, label, "Lan")
        .await
        .unwrap();
    assert!(matches!(r, LabelChange::Changed(_)));
}

async fn remove(pool: &PgPool, channel: &str, conversation: i64, label: i64) {
    let r = labels::remove_label(pool, &[channel.to_string()], conversation, label, "Lan")
        .await
        .unwrap();
    assert!(matches!(r, LabelChange::Changed(_)));
}

fn today() -> NaiveDate {
    (Utc::now() + Duration::hours(7)).date_naive()
}

/// Yesterday and today, Vietnam time.
fn two_days<'a>(channels: &'a [String], group: Option<i64>) -> LabelReportQuery<'a> {
    LabelReportQuery {
        from: vietnam_day(today() - Duration::days(1)),
        to: vietnam_day(today() + Duration::days(1)),
        days: 2,
        channels,
        group,
    }
}

/// (name, total, added, removed, by day) of each row.
fn rows(r: &LabelReportDto) -> Vec<(String, i64, i64, i64, Vec<i64>)> {
    r.rows
        .iter()
        .map(|x| (x.name.clone(), x.total, x.added, x.removed, x.by_day.clone()))
        .collect()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn usage_counts_the_labels_conversations_have_on_the_day_of_their_last_message() {
    let pool = pool().await;
    let (ch, other) = (unique("lr-use"), unique("lr-use-other"));
    let (g, ids) = group_with(&pool, &ch, &["Khách tiềm năng", "Đã tạo đơn"]).await;
    let (potential, ordered) = (ids[0], ids[1]);
    let (_, away) = group_with(&pool, &other, &["Khác"]).await;
    let (x, y, z) = (
        conversation(&pool, &ch, "x").await,
        conversation(&pool, &ch, "y").await,
        conversation(&pool, &other, "z").await,
    );
    add(&pool, &ch, x, potential).await;
    add(&pool, &ch, y, potential).await;
    add(&pool, &ch, x, ordered).await;
    add(&pool, &other, z, away[0]).await;
    // x last wrote yesterday at noon; y today.
    sqlx::query("UPDATE conversations SET last_message_at = $2 WHERE id = $1")
        .bind(x)
        .bind(vietnam_day(today() - Duration::days(1)) + Duration::hours(12))
        .execute(&pool)
        .await
        .unwrap();

    let mine = [ch.clone()];
    let r = label_report::usage(&pool, &two_days(&mine, None)).await.unwrap();
    assert_eq!(r.days, 2);
    assert_eq!(
        rows(&r),
        [
            ("Khách tiềm năng".to_string(), 2, 0, 0, vec![1, 1]),
            ("Đã tạo đơn".to_string(), 1, 0, 0, vec![1, 0]),
        ]
    );
    assert!(r.rows.iter().all(|row| row.group_id == Some(g)));

    // Today only: x is not counted.
    let today_only = LabelReportQuery {
        from: vietnam_day(today()),
        days: 1,
        ..two_days(&mine, None)
    };
    assert_eq!(
        rows(&label_report::usage(&pool, &today_only).await.unwrap()),
        [("Khách tiềm năng".to_string(), 1, 0, 0, vec![1])]
    );

    // Both pages: the other's label too; "Chọn nhóm" keeps one group.
    let both = [ch.clone(), other.clone()];
    assert_eq!(
        label_report::usage(&pool, &two_days(&both, None))
            .await
            .unwrap()
            .rows
            .len(),
        3
    );
    let in_group = label_report::usage(&pool, &two_days(&both, Some(g))).await.unwrap();
    assert_eq!(in_group.rows.len(), 2);

    // A deleted label is no label any more.
    labels::delete_labels(&pool, &[ordered]).await.unwrap();
    assert_eq!(
        rows(&label_report::usage(&pool, &two_days(&mine, None)).await.unwrap()),
        [("Khách tiềm năng".to_string(), 2, 0, 0, vec![1, 1])]
    );
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn history_counts_each_add_and_remove_on_its_day_and_keeps_deleted_labels() {
    let pool = pool().await;
    let ch = unique("lr-hist");
    let (g, ids) = group_with(&pool, &ch, &["Hết hàng", "SOS"]).await;
    let (out, sos) = (ids[0], ids[1]);
    let (x, y) = (conversation(&pool, &ch, "x").await, conversation(&pool, &ch, "y").await);
    add(&pool, &ch, x, out).await;
    add(&pool, &ch, y, out).await;
    remove(&pool, &ch, y, out).await;
    add(&pool, &ch, x, sos).await;
    remove(&pool, &ch, x, sos).await;
    // The first of them yesterday.
    sqlx::query(
        "UPDATE conversation_label_events SET created_at = $2
         WHERE id = (SELECT min(id) FROM conversation_label_events WHERE conversation_id = $1)",
    )
    .bind(x)
    .bind(vietnam_day(today() - Duration::days(1)) + Duration::hours(9))
    .execute(&pool)
    .await
    .unwrap();

    let mine = [ch.clone()];
    let r = label_report::history(&pool, &two_days(&mine, None)).await.unwrap();
    assert_eq!(
        rows(&r),
        [
            ("Hết hàng".to_string(), 3, 2, 1, vec![1, 2]),
            ("SOS".to_string(), 2, 1, 1, vec![0, 2]),
        ]
    );

    // Deleted: still in the history under its name, in no group, so "Chọn nhóm" leaves it out.
    labels::delete_labels(&pool, &[sos]).await.unwrap();
    let r = label_report::history(&pool, &two_days(&mine, None)).await.unwrap();
    let deleted = r.rows.iter().find(|row| row.label_id == sos).unwrap();
    assert_eq!(
        (deleted.name.as_str(), deleted.group_id, deleted.total),
        ("SOS", None, 2)
    );
    let in_group = label_report::history(&pool, &two_days(&mine, Some(g))).await.unwrap();
    assert_eq!(rows(&in_group), [("Hết hàng".to_string(), 3, 2, 1, vec![1, 2])]);

    // Another page's history is not this one's.
    assert!(
        label_report::history(&pool, &two_days(&[unique("lr-none")], None))
            .await
            .unwrap()
            .rows
            .is_empty()
    );
}
