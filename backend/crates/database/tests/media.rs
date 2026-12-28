//! Image rows (ADR-011). Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. Ids and channels are unique per test.

use std::time::Duration;

use chrono::Utc;
use contracts::{
    AttachmentDto, AttachmentKind, Coordinates, ENVELOPE_SCHEMA_VERSION, EnvelopeAttachment, IMAGE_PREVIEW,
    LOCATION_PREVIEW, Link, MessageEnvelope, STICKER_PREVIEW, UNSUPPORTED_PREVIEW, VIDEO_PREVIEW, VOICE_PREVIEW, Video,
};
use database::{
    ingest::persist_one,
    ingest_batch::persist_batch,
    media::{self, MediaState},
    outbound::{CreateReply, NewReply, create_reply},
    read::{MessageCursor, list_conversations, list_messages, list_shared},
};
use sqlx::PgPool;

/// `claim_downloads` takes any due row, so the tests that depend on it must not run at the same time.
static CLAIMS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

fn image_message(channel: &str, n: u32, images: u32) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: format!("trace-{n}"),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: format!("m{n}"),
        external_customer_id: "cust".into(),
        external_conversation_id: "conv".into(),
        content: String::new(),
        sent_at: Utc::now() + chrono::Duration::milliseconds(n.into()),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: (0..images)
            .map(|i| EnvelopeAttachment {
                id: format!("{channel}-{n}-{i}"),
                kind: AttachmentKind::Image,
                source_url: Some(format!("http://127.0.0.1:3002/images/{n}-{i}.png")),
                ..Default::default()
            })
            .collect(),
        quoted_id: None,
        direction: Default::default(),
    }
}

async fn media_count(pool: &PgPool, channel: &str) -> i64 {
    sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM media WHERE channel_id = $1"#, channel)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn both_ingest_paths_schedule_each_image_once_and_preview_it() {
    for mode in ["one", "batch"] {
        let _guard = CLAIMS.lock().await;
        let pool = pool().await;
        let channel = unique(mode);
        let scope = [channel.clone()];
        let (a, b) = (image_message(&channel, 1, 2), image_message(&channel, 2, 1));
        // The second round is a redelivery with NEW image ids (the webhook draws them): nothing may be scheduled.
        let redelivered = MessageEnvelope {
            attachments: vec![EnvelopeAttachment {
                id: format!("{channel}-again"),
                ..a.attachments[0].clone()
            }],
            ..a.clone()
        };
        for round in [vec![a.clone(), b.clone()], vec![redelivered]] {
            if mode == "one" {
                for e in &round {
                    persist_one(&pool, e).await.unwrap();
                }
            } else {
                persist_batch(&pool, &round).await.unwrap();
            }
        }
        assert_eq!(media_count(&pool, &channel).await, 3, "{mode}");

        let conversation = list_conversations(&pool, &scope, None, 10)
            .await
            .unwrap()
            .items
            .remove(0);
        assert_eq!(
            conversation.last_message_preview.as_deref(),
            Some(IMAGE_PREVIEW),
            "{mode}"
        );
        let messages = list_messages(&pool, &scope, conversation.id, None, 10)
            .await
            .unwrap()
            .unwrap()
            .items;
        assert_eq!(messages[1].attachments, a.attachment_dtos(), "{mode}");
        assert_eq!(messages[0].attachments, b.attachment_dtos(), "{mode}");
    }
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn files_keep_their_name_and_rust_and_sql_agree_on_previews_and_parts() {
    let pool = pool().await;
    let channel = unique("file");
    let scope = [channel.clone()];
    let mut inbound = image_message(&channel, 1, 1);
    let a = &mut inbound.attachments[0];
    (a.kind, a.name, a.size) = (AttachmentKind::File, Some("Báo giá.pdf".into()), Some(7));
    persist_batch(&pool, &[inbound.clone()]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(conversation.last_message_preview.as_deref(), Some("[File] Báo giá.pdf"));
    let stored = list_messages(&pool, &scope, conversation.id, None, 10)
        .await
        .unwrap()
        .unwrap()
        .items
        .remove(0);
    assert_eq!(stored.attachments, inbound.attachment_dtos());

    let mut sticker = image_message(&channel, 2, 1);
    sticker.attachments[0].kind = AttachmentKind::Sticker;
    persist_batch(&pool, &[sticker]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(conversation.last_message_preview.as_deref(), Some(STICKER_PREVIEW));

    let mut location = image_message(&channel, 3, 1);
    let a = &mut location.attachments[0];
    (a.kind, a.source_url) = (AttachmentKind::Location, None);
    a.coordinates = Some(Coordinates {
        latitude: 10.7642473,
        longitude: 106.6564314,
    });
    persist_batch(&pool, &[location.clone()]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(conversation.last_message_preview.as_deref(), Some(LOCATION_PREVIEW));
    let stored = list_messages(&pool, &scope, conversation.id, None, 10)
        .await
        .unwrap()
        .unwrap()
        .items
        .remove(0);
    assert_eq!(stored.attachments, location.attachment_dtos());
    assert_eq!(
        media_count(&pool, &channel).await,
        2,
        "nothing to download for a location"
    );

    for (n, description, thumbnail, preview) in [
        (4, Some("iPhone 17 Pro"), true, "[Liên kết] iPhone 17 Pro"),
        (5, None, false, "[Liên kết] https://shopee.vn/a"),
    ] {
        let mut link = image_message(&channel, n, 1);
        let a = &mut link.attachments[0];
        a.kind = AttachmentKind::Link;
        a.source_url = a.source_url.take().filter(|_| thumbnail);
        a.link = Some(Link {
            url: "https://shopee.vn/a".into(),
            description: description.map(Into::into),
            has_thumbnail: thumbnail,
        });
        persist_batch(&pool, &[link.clone()]).await.unwrap();
        let conversation = list_conversations(&pool, &scope, None, 10)
            .await
            .unwrap()
            .items
            .remove(0);
        assert_eq!(conversation.last_message_preview.as_deref(), Some(preview));
        assert_eq!(contracts::message_preview("", &link.attachment_dtos()), preview);
        let stored = list_messages(&pool, &scope, conversation.id, None, 10)
            .await
            .unwrap()
            .unwrap()
            .items
            .remove(0);
        assert_eq!(stored.attachments, link.attachment_dtos());
    }
    assert_eq!(
        media_count(&pool, &channel).await,
        3,
        "only the picture of the first link"
    );

    let mut video = image_message(&channel, 6, 1);
    let a = &mut video.attachments[0];
    a.kind = AttachmentKind::Video;
    a.video = Some(Video {
        poster_id: Some(format!("{channel}-poster")),
        description: Some("máy bị sọc".into()),
    });
    a.poster_url = Some("http://127.0.0.1:3002/images/poster.png".into());
    persist_batch(&pool, &[video.clone()]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(conversation.last_message_preview.as_deref(), Some(VIDEO_PREVIEW));
    let stored = list_messages(&pool, &scope, conversation.id, None, 10)
        .await
        .unwrap()
        .unwrap()
        .items
        .remove(0);
    assert_eq!(stored.attachments, video.attachment_dtos());
    assert_eq!(media_count(&pool, &channel).await, 5, "the video and its poster");

    let mut voice = image_message(&channel, 7, 1);
    voice.attachments[0].kind = AttachmentKind::Audio;
    persist_batch(&pool, &[voice.clone()]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(conversation.last_message_preview.as_deref(), Some(VOICE_PREVIEW));
    let stored = list_messages(&pool, &scope, conversation.id, None, 10)
        .await
        .unwrap()
        .unwrap()
        .items
        .remove(0);
    assert_eq!(stored.attachments, voice.attachment_dtos());

    let media_before = media_count(&pool, &channel).await;
    let mut unsupported = image_message(&channel, 8, 1);
    let a = &mut unsupported.attachments[0];
    (a.kind, a.source_url) = (AttachmentKind::Unsupported, None);
    persist_batch(&pool, &[unsupported.clone()]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(conversation.last_message_preview.as_deref(), Some(UNSUPPORTED_PREVIEW));
    let stored = list_messages(&pool, &scope, conversation.id, None, 10)
        .await
        .unwrap()
        .unwrap()
        .items
        .remove(0);
    assert_eq!(stored.attachments, unsupported.attachment_dtos());
    assert_eq!(media_count(&pool, &channel).await, media_before, "nothing to download");

    let (file_id, image_id) = (format!("{channel}-f"), format!("{channel}-i"));
    media::insert_upload(&pool, &file_id, &channel, "application/pdf", 9, Some("a.pdf"))
        .await
        .unwrap();
    media::insert_upload(&pool, &image_id, &channel, "image/png", 10, None)
        .await
        .unwrap();
    assert!(
        media::uploads(&pool, &[file_id.clone(), "nope".into()])
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        media::uploads(&pool, &[inbound.attachments[0].id.clone()])
            .await
            .unwrap()
            .is_none(),
        "a customer's file"
    );
    let file_first = media::uploads(&pool, &[file_id, image_id]).await.unwrap().unwrap();
    assert_eq!(file_first[0].name.as_deref(), Some("a.pdf"));
    assert_eq!((file_first[0].size, file_first[1].size), (Some(9), None));
    let image_first: Vec<AttachmentDto> = file_first.iter().rev().cloned().collect();

    for (text, attachments, parts) in [
        ("hi", vec![], 1),
        ("hi", file_first.clone(), 3),
        ("", file_first, 2),
        ("hi", image_first.clone(), 2),
        ("", image_first, 2),
    ] {
        let sql = sqlx::query!(
            r#"SELECT message_preview($1, $2) AS "preview!", reply_part_count($1, $2) AS "parts!""#,
            text,
            sqlx::types::Json(&attachments) as _,
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(sql.preview, contracts::message_preview(text, &attachments));
        assert_eq!(sql.parts, parts, "{text:?} {attachments:?}");
    }
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_claim_is_a_lease_that_expires() {
    let _guard = CLAIMS.lock().await;
    let pool = pool().await;
    let channel = unique("lease");
    let scope = [channel.clone()];
    persist_batch(&pool, &[image_message(&channel, 1, 1)]).await.unwrap();
    let id = format!("{channel}-1-0");
    let claim = || async {
        media::claim_downloads(&pool, 10_000)
            .await
            .unwrap()
            .into_iter()
            .find(|j| j.id == id)
            .map(|j| j.attempts)
    };

    assert_eq!(claim().await, Some(1));
    assert_eq!(claim().await, None, "leased by the first worker");
    // The first worker died: its lease runs out.
    sqlx::query!("UPDATE media SET next_attempt_at = now() WHERE id = $1", id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(claim().await, Some(2));

    media::mark_retry(&pool, &id, "HTTP 503", Duration::ZERO).await.unwrap();
    assert!(matches!(
        media::find(&pool, &scope, &id).await.unwrap(),
        Some(MediaState::Pending)
    ));
    assert_eq!(claim().await, Some(3));
    media::mark_stored(&pool, &id, "image/png", 10).await.unwrap();
    // A slower worker reporting a failure afterwards must not lose the stored image.
    media::mark_failed(&pool, &id, "late").await.unwrap();
    assert!(matches!(
        media::find(&pool, &scope, &id).await.unwrap(),
        Some(MediaState::Stored { .. })
    ));
    assert!(
        media::find(&pool, &["other".to_string()], &id).await.unwrap().is_none(),
        "out of scope"
    );
    assert_eq!(claim().await, None);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_long_download_keeps_its_claim_and_a_file_is_not_claimed_forever() {
    let _guard = CLAIMS.lock().await;
    let pool = pool().await;
    let channel = unique("tries");
    let scope = [channel.clone()];
    persist_batch(&pool, &[image_message(&channel, 1, 1)]).await.unwrap();
    let id = format!("{channel}-1-0");
    let claim = || async {
        media::claim_downloads(&pool, 10_000)
            .await
            .unwrap()
            .into_iter()
            .find(|j| j.id == id)
            .map(|j| j.attempts)
    };
    let lease_runs_out = || async {
        sqlx::query!("UPDATE media SET next_attempt_at = now() WHERE id = $1", id)
            .execute(&pool)
            .await
            .unwrap();
    };

    // Still downloading when the lease would run out: extended, so nobody else takes the file.
    assert_eq!(claim().await, Some(1));
    lease_runs_out().await;
    assert!(media::extend_lease(&pool, &id, 1).await.unwrap());
    assert_eq!(claim().await, None, "extended");
    // Too late: another worker took it meanwhile. The first one no longer extends the second one's claim.
    lease_runs_out().await;
    assert_eq!(claim().await, Some(2));
    assert!(!media::extend_lease(&pool, &id, 1).await.unwrap());

    // Each claim ends with the worker dying: no result is ever recorded.
    for attempt in 3..=media::MAX_DOWNLOAD_ATTEMPTS {
        lease_runs_out().await;
        assert_eq!(claim().await, Some(attempt));
    }
    lease_runs_out().await;
    assert_eq!(claim().await, None, "not claimed a 13th time");
    assert!(matches!(
        media::find(&pool, &scope, &id).await.unwrap(),
        Some(MediaState::Failed)
    ));
    let error = sqlx::query_scalar!("SELECT last_error FROM media WHERE id = $1", id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        error.as_deref(),
        Some("no result after 12 tries (the worker stopped during the download)")
    );
    // A worker still downloading that file in the end stores it all the same.
    media::mark_stored(&pool, &id, "image/png", 10).await.unwrap();
    assert!(matches!(
        media::find(&pool, &scope, &id).await.unwrap(),
        Some(MediaState::Stored { .. })
    ));
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_reply_uses_each_upload_once_and_only_from_its_channel() {
    let pool = pool().await;
    let channel = unique("reply");
    let scope = [channel.clone()];
    persist_batch(&pool, &[image_message(&channel, 1, 0)]).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0)
        .id;
    let upload = |id: String, channel: String| {
        let pool = pool.clone();
        async move {
            media::insert_upload(&pool, &id, &channel, "image/png", 10, None)
                .await
                .unwrap();
            vec![AttachmentDto {
                id,
                ..Default::default()
            }]
        }
    };
    let mine = upload(format!("{channel}-mine"), channel.clone()).await;
    let foreign = upload(format!("{channel}-foreign"), format!("{channel}-other")).await;
    let reply = |client_id: &'static str, images: Vec<AttachmentDto>| {
        let (pool, scope) = (pool.clone(), scope.clone());
        async move {
            let reply = NewReply {
                client_message_id: client_id,
                content: "",
                attachments: &images,
                quote: None,
                trace_id: "t",
                staff_id: None,
            };
            create_reply(&pool, &scope, conversation, &reply).await.unwrap()
        }
    };

    let CreateReply::Created(message) = reply("cm-000001", mine.clone()).await else {
        panic!("not created")
    };
    assert_eq!(message.attachments, mine);
    // Same request again (double click, lost answer): the stored reply, not an "already sent" error.
    assert!(matches!(reply("cm-000001", mine.clone()).await, CreateReply::Existing(m) if m.id == message.id));

    assert!(matches!(reply("cm-000002", mine).await, CreateReply::InvalidAttachment));
    assert!(matches!(
        reply("cm-000003", foreign).await,
        CreateReply::InvalidAttachment
    ));
    let stored = list_messages(&pool, &scope, conversation, None, 10)
        .await
        .unwrap()
        .unwrap()
        .items
        .len();
    assert_eq!(stored, 2, "a refused reply must leave no message");
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn shared_lists_images_videos_files_and_links_in_pages() {
    let pool = pool().await;
    let channel = unique("shared");
    let scope = [channel.clone()];
    let of_kind = |n: u32, kind: AttachmentKind| {
        let mut e = image_message(&channel, n, 1);
        e.attachments[0].kind = kind;
        e.attachments[0].name = Some("a.pdf".into());
        e
    };
    let text = |n: u32, content: &str| MessageEnvelope {
        content: content.into(),
        ..image_message(&channel, n, 0)
    };
    let messages = [
        of_kind(1, AttachmentKind::Image),
        of_kind(2, AttachmentKind::Sticker),
        of_kind(3, AttachmentKind::Video),
        text(4, "xem HTTPS://example.com/a nhé"),
        text(5, "không có gì"),
        of_kind(6, AttachmentKind::File),
        of_kind(7, AttachmentKind::Audio),
        of_kind(8, AttachmentKind::Link),
    ];
    persist_batch(&pool, &messages).await.unwrap();
    let conversation = list_conversations(&pool, &scope, None, 10)
        .await
        .unwrap()
        .items
        .remove(0)
        .id;

    let mut found = Vec::new();
    let mut before = None;
    loop {
        let page = list_shared(&pool, &scope, conversation, before, 2)
            .await
            .unwrap()
            .unwrap();
        found.extend(page.items.into_iter().map(|m| m.external_message_id));
        match page.next_cursor {
            Some(c) => before = MessageCursor::decode(&c),
            None => break,
        }
    }
    assert_eq!(found, ["m8", "m6", "m4", "m3", "m1"]);
    assert!(
        list_shared(&pool, &[unique("away")], conversation, None, 2)
            .await
            .unwrap()
            .is_none()
    );
}
