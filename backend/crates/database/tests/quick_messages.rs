//! Quick messages (ADR-026). Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.
//! Each test uses its own groups and channels, so other data does not matter.

use chrono::Utc;
use contracts::{AttachmentDto, ENVELOPE_SCHEMA_VERSION, MessageEnvelope, QuickChildDto};
use database::{
    ingest_batch::persist_batch,
    media::{self, MediaState, QUICK_CHANNEL},
    outbound::{CreateReply, NewReply, create_reply},
    quick_messages::{self, QuickMessage},
    read::list_conversations,
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn quick<'a>(shortcut: Option<&'a str>, title: &'a str, attachments: Vec<AttachmentDto>) -> QuickMessage<'a> {
    QuickMessage {
        shortcut,
        title,
        background: "#ff0000",
        color: "#ffffff",
        category: None,
        position: None,
        content: "Dạ",
        attachments,
        children: vec![QuickChildDto {
            content: "Con".into(),
            attachments: Vec::new(),
        }],
        enabled: true,
        text_first: false,
    }
}

fn constraint<T>(result: Result<T, sqlx::Error>) -> String {
    let Err(e) = result else { panic!("must be refused") };
    e.as_database_error()
        .and_then(|d| d.constraint())
        .unwrap_or_default()
        .to_string()
}

async fn group_of(pool: &PgPool, id: i64) -> contracts::QuickMessageGroupDto {
    quick_messages::groups(pool)
        .await
        .unwrap()
        .into_iter()
        .find(|g| g.id == id)
        .unwrap()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn shortcuts_are_unique_in_a_group_and_copies_leave_them_out() {
    let pool = pool().await;
    let (a, b) = (
        quick_messages::create_group(&pool, &unique("a")).await.unwrap(),
        quick_messages::create_group(&pool, &unique("b")).await.unwrap(),
    );
    let ids = quick_messages::create(
        &pool,
        a,
        &[quick(Some("1"), "Một", Vec::new()), quick(Some("2"), "Hai", Vec::new())],
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        constraint(quick_messages::create(&pool, a, &[quick(Some("1"), "Lại", Vec::new())]).await),
        "uq_quick_shortcut"
    );
    let before = group_of(&pool, a).await.messages.len();
    assert_eq!(
        constraint(
            quick_messages::create(
                &pool,
                a,
                &[quick(Some("3"), "Ba", Vec::new()), quick(Some("3"), "Ba", Vec::new())]
            )
            .await
        ),
        "uq_quick_shortcut"
    );
    assert_eq!(
        group_of(&pool, a).await.messages.len(),
        before,
        "an import is all or nothing"
    );
    assert!(
        quick_messages::create(&pool, i64::MAX, &[quick(None, "x", Vec::new())])
            .await
            .unwrap()
            .is_none()
    );

    quick_messages::create(&pool, b, &[quick(Some("1"), "Có sẵn", Vec::new())])
        .await
        .unwrap();
    assert_eq!(quick_messages::copy(&pool, &ids, b).await.unwrap(), Some(2));
    let copied = group_of(&pool, b).await.messages;
    let seen: Vec<_> = copied
        .iter()
        .map(|m| (m.title.as_str(), m.shortcut.as_deref(), m.position))
        .collect();
    assert_eq!(
        seen,
        [("Có sẵn", Some("1"), 1), ("Một", None, 2), ("Hai", Some("2"), 3)]
    );
    assert_eq!(copied[1].children[0].content, "Con");

    let mut edited = quick(Some("9"), "Một sửa", Vec::new());
    edited.enabled = false;
    assert_eq!(
        quick_messages::update(&pool, ids[0], &edited, None).await.unwrap(),
        quick_messages::Edit::Saved
    );
    let first = group_of(&pool, a)
        .await
        .messages
        .into_iter()
        .find(|m| m.id == ids[0])
        .unwrap();
    assert_eq!(
        (
            first.title.as_str(),
            first.shortcut.as_deref(),
            first.enabled,
            first.position
        ),
        ("Một sửa", Some("9"), false, 1)
    );

    // Two forms opened on the same version: the first save wins, the second is refused and changes nothing.
    let opened = first.version;
    let mine = quick(Some("9"), "Của tôi", Vec::new());
    assert_eq!(
        quick_messages::update(&pool, ids[0], &mine, Some(opened))
            .await
            .unwrap(),
        quick_messages::Edit::Saved
    );
    let theirs = quick(Some("9"), "Của người khác", Vec::new());
    assert_eq!(
        quick_messages::update(&pool, ids[0], &theirs, Some(opened))
            .await
            .unwrap(),
        quick_messages::Edit::Stale
    );
    let now = group_of(&pool, a)
        .await
        .messages
        .into_iter()
        .find(|m| m.id == ids[0])
        .unwrap();
    assert_eq!(now.title, "Của tôi");
    assert_ne!(now.version, opened);
    assert_eq!(
        quick_messages::update(&pool, -1, &mine, None).await.unwrap(),
        quick_messages::Edit::Missing
    );
    assert_eq!(quick_messages::delete(&pool, &ids).await.unwrap(), 2);
    assert!(quick_messages::delete_group(&pool, b).await.unwrap());
    assert!(quick_messages::groups(&pool).await.unwrap().iter().all(|g| g.id != b));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_quick_picture_is_seen_everywhere_and_only_sent_as_a_copy() {
    let pool = pool().await;
    let channel = unique("quick");
    let scope = [channel.clone()];
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.clone(),
        external_message_id: unique("m"),
        external_customer_id: "x".into(),
        external_conversation_id: "x".into(),
        content: "hi".into(),
        sent_at: Utc::now(),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    };
    persist_batch(&pool, &[env]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 1).await.unwrap().items[0].id;
    let (picture, upload) = (unique("p"), unique("u"));
    media::insert_upload(&pool, &picture, QUICK_CHANNEL, "image/png", 3, None)
        .await
        .unwrap();
    media::insert_upload(&pool, &upload, &channel, "image/png", 3, None)
        .await
        .unwrap();

    assert!(matches!(
        media::find(&pool, &[unique("any")], &picture).await.unwrap(),
        Some(MediaState::Stored { .. })
    ));
    assert_eq!(
        media::quick_uploads(&pool, std::slice::from_ref(&picture))
            .await
            .unwrap()
            .unwrap()[0]
            .id,
        picture
    );
    assert!(
        media::quick_uploads(&pool, &[picture.clone(), upload.clone()])
            .await
            .unwrap()
            .is_none(),
        "a conversation's upload"
    );
    assert_eq!(
        media::quick_source(&pool, &picture)
            .await
            .unwrap()
            .unwrap()
            .content_type,
        "image/png"
    );
    assert!(media::quick_source(&pool, &upload).await.unwrap().is_none());

    let attachments = media::uploads(&pool, std::slice::from_ref(&picture))
        .await
        .unwrap()
        .unwrap();
    let new = NewReply {
        client_message_id: "quick-reply-1",
        content: "",
        attachments: &attachments,
        quote: None,
        trace_id: "t",
        staff_id: None,
    };
    assert!(matches!(
        create_reply(&pool, &scope, conversation, &new).await.unwrap(),
        CreateReply::InvalidAttachment
    ));
}
