//! Notes (ADR-025). Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

use chrono::Utc;
use common::AppConfig;
use contracts::{ENVELOPE_SCHEMA_VERSION, MessageEnvelope, NoteInput};
use database::{
    ingest_batch::persist_batch,
    media,
    notes::{self, CreateNote},
    outbound::{CreateReply, NewReply, create_reply},
    read::list_conversations,
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    let cfg = AppConfig::load().expect("config");
    let pool = database::connect(&cfg).await.expect("connect");
    database::run_migrations(&pool).await.expect("migrate");
    pool
}

fn unique(tag: &str) -> String {
    format!(
        "it-{tag}-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    )
}

async fn conversation(pool: &PgPool, channel: &str) -> i64 {
    let env = MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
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
    };
    persist_batch(pool, &[env]).await.unwrap();
    list_conversations(pool, &[channel.into()], None, 1)
        .await
        .unwrap()
        .items[0]
        .id
}

fn note(id: &str, content: &str, files: &[&str]) -> NoteInput {
    NoteInput {
        client_note_id: id.into(),
        content: content.into(),
        color: Some("#fef3c7".into()),
        attachment_ids: files.iter().map(|f| f.to_string()).collect(),
    }
}

async fn create(pool: &PgPool, scope: &[String], id: i64, input: &NoteInput) -> CreateNote {
    let files = media::uploads(pool, &input.attachment_ids)
        .await
        .unwrap()
        .unwrap();
    notes::create(pool, scope, id, input, &files, "Thu Hà")
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_note_is_stored_once_listed_and_deleted() {
    let pool = pool().await;
    let channel = unique("notes");
    let (scope, away) = ([channel.clone()], [unique("away")]);
    let id = conversation(&pool, &channel).await;

    let first = note("client-1", "Khách hẹn chiều mai", &[]);
    let (a, b) = tokio::join!(
        create(&pool, &scope, id, &first),
        create(&pool, &scope, id, &first)
    );
    assert!(matches!(
        (&a, &b),
        (CreateNote::Created(_), CreateNote::Existing(_))
            | (CreateNote::Existing(_), CreateNote::Created(_))
    ));
    assert!(matches!(
        create(&pool, &scope, id, &note("client-2", "Hai", &[])).await,
        CreateNote::Created(_)
    ));
    assert!(matches!(
        create(&pool, &away, id, &note("client-3", "Ba", &[])).await,
        CreateNote::ConversationNotFound
    ));

    let listed = notes::list(&pool, &scope, id, 10).await.unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|n| n.content.as_str())
            .collect::<Vec<_>>(),
        ["Hai", "Khách hẹn chiều mai"]
    );
    assert_eq!(
        (listed[1].color.as_deref(), listed[1].actor.as_str()),
        (Some("#fef3c7"), "Thu Hà")
    );
    assert!(notes::list(&pool, &away, id, 10).await.unwrap().is_empty());

    let gone = listed[1].id;
    assert!(
        !notes::delete(&pool, &away, id, gone, "Thu Hà")
            .await
            .unwrap()
    );
    assert!(
        notes::delete(&pool, &scope, id, gone, "Thu Hà")
            .await
            .unwrap()
    );
    assert!(
        notes::delete(&pool, &scope, id, gone, "Thu Hà")
            .await
            .unwrap(),
        "again"
    );
    assert!(
        !notes::delete(&pool, &scope, id, i64::MAX, "Thu Hà")
            .await
            .unwrap()
    );
    assert_eq!(notes::list(&pool, &scope, id, 10).await.unwrap().len(), 1);
    let events = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox_events WHERE event_type = 'conversation.notes' AND aggregate_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(events, 3, "two created, one deleted");
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_file_is_in_one_note_or_one_reply() {
    let pool = pool().await;
    let channel = unique("note-files");
    let scope = [channel.clone()];
    let id = conversation(&pool, &channel).await;
    let (in_note, in_reply, elsewhere) = (unique("a"), unique("b"), unique("c"));
    for (file, of) in [
        (&in_note, &channel),
        (&in_reply, &channel),
        (&elsewhere, &unique("other")),
    ] {
        media::insert_upload(&pool, file, of, "application/pdf", 3, Some("a.pdf"))
            .await
            .unwrap();
    }
    let reply = async |client: &str, file: &String| {
        let attachments = media::uploads(&pool, std::slice::from_ref(file))
            .await
            .unwrap()
            .unwrap();
        let new = NewReply {
            client_message_id: client,
            content: "",
            attachments: &attachments,
            quote: None,
            trace_id: "t",
            staff_id: None,
        };
        create_reply(&pool, &scope, id, &new).await.unwrap()
    };

    let CreateNote::Created(stored) =
        create(&pool, &scope, id, &note("client-1", "", &[&in_note])).await
    else {
        panic!()
    };
    assert_eq!(stored.attachments[0].name.as_deref(), Some("a.pdf"));
    assert!(
        matches!(
            reply("reply-01", &in_note).await,
            CreateReply::InvalidAttachment
        ),
        "a note never goes to the customer"
    );
    assert!(matches!(
        reply("reply-02", &in_reply).await,
        CreateReply::Created(_)
    ));
    for (client, file) in [
        ("client-2", &in_note),
        ("client-3", &in_reply),
        ("client-4", &elsewhere),
    ] {
        assert!(
            matches!(
                create(&pool, &scope, id, &note(client, "x", &[file])).await,
                CreateNote::InvalidAttachment
            ),
            "{client}"
        );
    }
    assert_eq!(
        notes::list(&pool, &scope, id, 10).await.unwrap().len(),
        1,
        "a refused note leaves nothing"
    );
}
