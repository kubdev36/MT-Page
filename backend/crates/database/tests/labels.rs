//! Labels (ADR-023). Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.
//! Each test uses its own channels and groups, so other data does not matter.

use chrono::Utc;
use contracts::{ENVELOPE_SCHEMA_VERSION, LabelGroupDto, LabelInput, MessageEnvelope};
use database::{
    ingest_batch::persist_batch,
    labels::{self, LabelChange},
    read::{list_conversations, list_labelled, list_unlabelled},
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn label(name: &str, shortcut: Option<&str>) -> LabelInput {
    LabelInput {
        name: name.into(),
        shortcut: shortcut.map(Into::into),
        background: "#f43f5e".into(),
        color: "#ffffff".into(),
        position: None,
        enabled: true,
        version: None,
    }
}

async fn write(pool: &PgPool, channel: &str, who: &str) {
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
}

async fn labels_group_of(pool: &PgPool, label: i64) -> i64 {
    sqlx::query_scalar("SELECT group_id FROM labels WHERE id = $1")
        .bind(label)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn group(pool: &PgPool, id: i64) -> LabelGroupDto {
    labels::groups(pool)
        .await
        .unwrap()
        .into_iter()
        .find(|g| g.id == id)
        .unwrap()
}

fn constraint<T>(result: Result<T, sqlx::Error>) -> String {
    let Err(e) = result else { panic!("must be refused") };
    e.as_database_error()
        .and_then(|d| d.constraint())
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_conversation_has_a_label_once_and_keeps_the_history() {
    let pool = pool().await;
    let (ch, other) = (unique("labels"), unique("labels-other"));
    let (scope, away) = ([ch.clone()], [other.clone()]);
    let g = labels::create_group(&pool, &unique("g")).await.unwrap();
    assert!(labels::update_group(&pool, g, &unique("g"), &scope).await.unwrap());
    let a = labels::create_label(&pool, g, &label("A", Some("1")))
        .await
        .unwrap()
        .unwrap();
    let b = labels::create_label(&pool, g, &label("B", Some("2")))
        .await
        .unwrap()
        .unwrap();
    for who in ["x", "y", "z"] {
        write(&pool, &ch, who).await;
    }
    write(&pool, &other, "x").await;
    let ids = async |r: Result<database::read::ConversationPage, sqlx::Error>| -> Vec<String> {
        r.unwrap().items.into_iter().map(|c| c.external_customer_id).collect()
    };
    let all = list_conversations(&pool, &scope, None, 10).await.unwrap().items;
    let (x, y) = (all[2].id, all[1].id);

    // Two agents at once: one change, one line of history.
    let (r1, r2) = tokio::join!(
        labels::add_label(&pool, &scope, x, a, "Thu Hà"),
        labels::add_label(&pool, &scope, x, a, "Thu Hà")
    );
    let changed = [r1.unwrap(), r2.unwrap()]
        .iter()
        .filter(|r| matches!(r, LabelChange::Changed(_)))
        .count();
    assert_eq!(changed, 1);
    // Different ones at once: both are kept.
    let (r1, r2) = tokio::join!(
        labels::add_label(&pool, &scope, y, a, "Thu Hà"),
        labels::add_label(&pool, &scope, y, b, "Thu Hà")
    );
    assert!(matches!(
        (r1.unwrap(), r2.unwrap()),
        (LabelChange::Changed(_), LabelChange::Changed(_))
    ));

    assert_eq!(
        ids(list_labelled(&pool, &scope, &[a], None, 10).await).await,
        ["y", "x"]
    );
    assert_eq!(ids(list_labelled(&pool, &scope, &[b], None, 10).await).await, ["y"]);
    assert_eq!(
        ids(list_labelled(&pool, &scope, &[a, b], None, 10).await).await,
        ["y", "x"]
    );
    assert_eq!(ids(list_unlabelled(&pool, &scope, None, 10).await).await, ["z"]);
    let first = list_labelled(&pool, &scope, &[a], None, 1).await.unwrap();
    let cursor = database::read::ConversationCursor::decode(&first.next_cursor.unwrap()).unwrap();
    assert_eq!(
        ids(list_labelled(&pool, &scope, &[a], Some(&cursor), 1).await).await,
        ["x"]
    );

    // A new message keeps the labels, and its event has them.
    write(&pool, &ch, "x").await;
    let event = sqlx::query_scalar::<_, serde_json::Value>(
        "SELECT payload -> 'conversation' FROM outbox_events WHERE event_type = 'message.persisted' AND aggregate_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(x)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (&event["labelIds"], &event["labelsVersion"]),
        (&serde_json::json!([a]), &serde_json::json!(1))
    );

    assert!(
        matches!(labels::remove_label(&pool, &scope, x, a, "Thu Hà").await.unwrap(), LabelChange::Changed(c) if c.label_ids.is_empty())
    );
    assert!(matches!(
        labels::remove_label(&pool, &scope, x, a, "Thu Hà").await.unwrap(),
        LabelChange::Unchanged(_)
    ));
    let history: Vec<_> = labels::history(&pool, &scope, x, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.label_name, e.action))
        .collect();
    assert_eq!(
        history,
        [
            ("A".to_string(), "removed".to_string()),
            ("A".to_string(), "added".to_string())
        ]
    );

    // Out of scope.
    assert!(matches!(
        labels::add_label(&pool, &away, x, a, "Thu Hà").await.unwrap(),
        LabelChange::ConversationNotFound
    ));
    assert!(matches!(
        labels::remove_label(&pool, &away, y, a, "Thu Hà").await.unwrap(),
        LabelChange::ConversationNotFound
    ));
    assert!(labels::history(&pool, &away, x, 10).await.unwrap().is_empty());
    // The channel does not use this group.
    let elsewhere = list_conversations(&pool, &away, None, 1).await.unwrap().items[0].id;
    assert!(matches!(
        labels::add_label(&pool, &away, elsewhere, a, "Thu Hà").await.unwrap(),
        LabelChange::LabelNotUsable
    ));
    labels::delete_group(&pool, g).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn switched_off_stays_and_deleted_goes() {
    let pool = pool().await;
    let ch = unique("labels-off");
    let scope = [ch.clone()];
    let g = labels::create_group(&pool, &unique("g")).await.unwrap();
    labels::update_group(&pool, g, &unique("g"), &scope).await.unwrap();
    let a = labels::create_label(&pool, g, &label("A", None))
        .await
        .unwrap()
        .unwrap();
    let b = labels::create_label(&pool, g, &label("B", None))
        .await
        .unwrap()
        .unwrap();
    write(&pool, &ch, "x").await;
    write(&pool, &ch, "y").await;
    let all = list_conversations(&pool, &scope, None, 10).await.unwrap().items;
    let (y, x) = (all[0].id, all[1].id);
    labels::add_label(&pool, &scope, x, a, "Thu Hà").await.unwrap();

    let opened = group(&pool, labels_group_of(&pool, a).await).await;
    let version = opened.labels.iter().find(|l| l.id == a).unwrap().version;
    assert_eq!(
        labels::update_label(
            &pool,
            a,
            &LabelInput {
                enabled: false,
                version: Some(version),
                ..label("A", None)
            }
        )
        .await
        .unwrap(),
        labels::Edit::Saved
    );
    // A form opened before that save: refused, the label stays turned off.
    assert_eq!(
        labels::update_label(
            &pool,
            a,
            &LabelInput {
                version: Some(version),
                ..label("A đổi tên", None)
            }
        )
        .await
        .unwrap(),
        labels::Edit::Stale
    );
    assert_eq!(
        list_labelled(&pool, &scope, &[a], None, 10).await.unwrap().items.len(),
        1
    );
    assert!(matches!(
        labels::add_label(&pool, &scope, y, a, "Thu Hà").await.unwrap(),
        LabelChange::LabelNotUsable
    ));

    assert_eq!(labels::delete_labels(&pool, &[a]).await.unwrap(), 1);
    // x counts as unlabelled, and the old id goes with its next change.
    assert_eq!(list_unlabelled(&pool, &scope, None, 10).await.unwrap().items.len(), 2);
    assert!(
        matches!(labels::add_label(&pool, &scope, x, b, "Thu Hà").await.unwrap(), LabelChange::Changed(c) if c.label_ids == [b])
    );
    labels::delete_group(&pool, g).await.unwrap();
    assert!(labels::groups(&pool).await.unwrap().iter().all(|x| x.id != g));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn names_shortcuts_and_channels_are_used_once() {
    let pool = pool().await;
    let (c1, c2) = (unique("c1"), unique("c2"));
    let (n1, n2) = (unique("G1"), unique("G2"));
    let g1 = labels::create_group(&pool, &n1).await.unwrap();
    let g2 = labels::create_group(&pool, &n2).await.unwrap();
    assert_eq!(
        constraint(labels::create_group(&pool, &n1.to_lowercase()).await),
        "uq_label_groups_name"
    );

    labels::update_group(&pool, g1, &n1, &[c1.clone(), c2.clone()])
        .await
        .unwrap();
    assert_eq!(
        constraint(labels::update_group(&pool, g2, &n2, std::slice::from_ref(&c2)).await),
        "uq_label_group_channels"
    );
    labels::update_group(&pool, g1, &n1, std::slice::from_ref(&c1))
        .await
        .unwrap();
    assert!(
        labels::update_group(&pool, g2, &n2, std::slice::from_ref(&c2))
            .await
            .unwrap()
    );
    assert_eq!(
        (group(&pool, g1).await.channels, group(&pool, g2).await.channels),
        (vec![c1], vec![c2])
    );

    let a = labels::create_label(&pool, g1, &label("Hết hàng", Some("H")))
        .await
        .unwrap()
        .unwrap();
    let b = labels::create_label(&pool, g1, &label("Đã tạo đơn", Some("D")))
        .await
        .unwrap()
        .unwrap();
    let c = labels::create_label(&pool, g1, &label("Khách phá", Some("K")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        constraint(labels::create_label(&pool, g1, &label("HẾT HÀNG", None)).await),
        "uq_labels_name"
    );
    assert_eq!(
        constraint(labels::create_label(&pool, g1, &label("Khác", Some("H"))).await),
        "uq_labels_shortcut"
    );
    assert_eq!(
        constraint(labels::update_label(&pool, a, &label("Hết hàng", Some("D"))).await),
        "uq_labels_shortcut"
    );
    assert_eq!(labels::create_label(&pool, -1, &label("x", None)).await.unwrap(), None);
    labels::update_label(
        &pool,
        c,
        &LabelInput {
            position: Some(0),
            ..label("Khách phá", Some("K"))
        },
    )
    .await
    .unwrap();
    let order: Vec<_> = group(&pool, g1).await.labels.into_iter().map(|l| l.id).collect();
    assert_eq!(order, [c, a, b]);

    // Copies in the same order. A name that is there is not copied, a shortcut that is taken is left out.
    labels::create_label(&pool, g2, &label("hết hàng", Some("K")))
        .await
        .unwrap();
    assert_eq!(labels::copy_labels(&pool, &[a, b, c], g2).await.unwrap(), Some(2));
    let copied: Vec<_> = group(&pool, g2)
        .await
        .labels
        .into_iter()
        .map(|l| (l.name, l.shortcut))
        .collect();
    let pair = |name: &str, key: Option<&str>| (name.to_string(), key.map(String::from));
    assert_eq!(
        copied,
        [
            pair("hết hàng", Some("K")),
            pair("Khách phá", None),
            pair("Đã tạo đơn", Some("D"))
        ]
    );
    assert_eq!(labels::copy_labels(&pool, &[a, b, c], g2).await.unwrap(), Some(0));
    assert_eq!(labels::copy_labels(&pool, &[a], -1).await.unwrap(), None);
    labels::delete_group(&pool, g1).await.unwrap();
    labels::delete_group(&pool, g2).await.unwrap();
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn labels_match_one_of_them_all_of_them_or_only_them_and_are_counted() {
    use database::{
        assignment::Visibility,
        read::{AssigneeFilter, LabelMatch, ListFilter, label_counts, list_labelled_for},
    };
    let pool = pool().await;
    let ch = unique("label-match");
    let scope = [ch.clone()];
    let g = labels::create_group(&pool, &unique("g")).await.unwrap();
    assert!(labels::update_group(&pool, g, &unique("g"), &scope).await.unwrap());
    let mut ids = Vec::new();
    for name in ["A", "B", "C"] {
        ids.push(
            labels::create_label(&pool, g, &label(name, None))
                .await
                .unwrap()
                .unwrap(),
        );
    }
    let (a, b, c) = (ids[0], ids[1], ids[2]);
    // ab: A and B; a: A only; abc: all three; c: C only.
    for who in ["ab", "a", "abc", "c"] {
        write(&pool, &ch, who).await;
    }
    let all = list_conversations(&pool, &scope, None, 10).await.unwrap().items;
    let id_of = |who: &str| all.iter().find(|c| c.external_customer_id == who).unwrap().id;
    for (who, on) in [
        ("ab", vec![a, b]),
        ("a", vec![a]),
        ("abc", vec![a, b, c]),
        ("c", vec![c]),
    ] {
        for l in on {
            labels::add_label(&pool, &scope, id_of(who), l, "Thu Hà").await.unwrap();
        }
    }
    let vis = Visibility::everything(0);
    let found = async |chosen: &[i64], label_match: LabelMatch| -> Vec<String> {
        let filter = ListFilter {
            label_match,
            ..AssigneeFilter::default().into()
        };
        let mut who: Vec<String> = list_labelled_for(&pool, &scope, &vis, filter, chosen, None, 10)
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|c| c.external_customer_id)
            .collect();
        who.sort();
        who
    };
    assert_eq!(found(&[a, b], LabelMatch::Any).await, ["a", "ab", "abc"]);
    assert_eq!(found(&[a, b], LabelMatch::All).await, ["ab", "abc"]);
    assert_eq!(found(&[a, b], LabelMatch::Only).await, ["a", "ab"]);
    // A deleted label does not count against "only them".
    labels::delete_labels(&pool, &[c]).await.unwrap();
    assert_eq!(found(&[a, b], LabelMatch::Only).await, ["a", "ab", "abc"]);

    let mut counts = label_counts(&pool, &scope, &vis).await.unwrap();
    counts.retain(|(id, _)| *id == a || *id == b);
    counts.sort();
    assert_eq!(counts, [(a, 3), (b, 2)]);
}
