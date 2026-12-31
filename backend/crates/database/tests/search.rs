//! Search and undelivered replies (ADR-022). Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. Each test uses its own channel, so other data is invisible.

use chrono::{Duration, Utc};
use contracts::{DeliveryDto, ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{
    assignment::Visibility,
    ingest_batch::persist_batch,
    outbound::{CreateReply, NewReply, ReplyChange, create_reply, dismiss, mark_failed, retry_failed},
    read::{list_conversations, undelivered_conversations},
    search::search,
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn channel(tag: &str) -> String {
    format!("it-{tag}-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

/// `n` = order in time.
fn env(channel: &str, who: &str, n: i64, content: &str) -> MessageEnvelope {
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: format!("m{n}"),
        external_customer_id: who.into(),
        external_conversation_id: who.into(),
        content: content.into(),
        sent_at: Utc::now() - Duration::minutes(60 - n),
        received_at: Utc::now(),
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    }
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn search_ignores_accents_and_finds_old_messages_and_customers() {
    let pool = pool().await;
    let (ch, other) = (channel("search"), channel("search-other"));
    let batch = [
        env(&ch, "Nguyễn Thu Hà", 1, "Shop có SỬA MÀN HÌNH không?"),
        env(&ch, "Nguyễn Thu Hà", 2, "Cảm ơn shop"),
        env(&ch, "Đỗ Ngọc Anh", 3, "Giảm 50% đúng không ạ"),
        // "ử" and "à" as letter + separate marks, as some keyboards send them.
        env(&ch, "Lê Mai", 4, "su\u{031B}\u{0309}a ma\u{0300}n hi\u{0300}nh iPhone"),
        env(&other, "Khác", 5, "sửa màn hình"),
    ];
    persist_batch(&pool, &batch).await.unwrap();
    let scope = [ch.clone()];
    let find = async |text: &str| -> Vec<(String, Option<String>)> {
        let hits = search(&pool, &scope, &Visibility::everything(0), text).await.unwrap();
        hits.into_iter()
            .map(|h| (h.conversation.external_customer_id, h.message.map(|m| m.message_key)))
            .collect()
    };
    let by = |who: &str, n: Option<i64>| (who.to_string(), n.map(|n| format!("{ch}:m{n}")));

    // Newest first, not only the last message of a conversation, and never another channel.
    let both = vec![by("Lê Mai", Some(4)), by("Nguyễn Thu Hà", Some(1))];
    assert_eq!(find("sua man hinh").await, both);
    assert_eq!(find("  Sửa Màn Hình ").await, both);
    // Customers first; a short text only looks at customers.
    assert_eq!(find("do ngoc").await, vec![by("Đỗ Ngọc Anh", None)]);
    assert_eq!(find("hà").await, vec![by("Nguyễn Thu Hà", None)]);
    // `%` and `_` are ordinary characters.
    assert_eq!(find("50%").await, vec![by("Đỗ Ngọc Anh", Some(3))]);
    assert_eq!(find("s_a").await, vec![]);
    assert_eq!(find(" ").await, vec![]);
}

/// With the split on, an agent who sees only their own conversations still finds them when many conversations of
/// others match first: what they may not see is left out before the limits, not after.
#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn search_finds_my_conversation_behind_many_i_cannot_see() {
    let pool = pool().await;
    let ch = channel("search-vis");
    // Mine is the oldest; 60 newer ones match too (more than every limit of conversations).
    let batch: Vec<_> = (0..61)
        .map(|n| env(&ch, &format!("Khách Hàng {n:02}"), n, &format!("hỏi giá ốp lưng {n}")))
        .collect();
    persist_batch(&pool, &batch).await.unwrap();
    let me: i64 = sqlx::query_scalar(
        "INSERT INTO staff (username, display_name, group_id)
         VALUES ($1, 'me', (SELECT id FROM permission_groups WHERE kind = 'agent' LIMIT 1)) RETURNING id",
    )
    .bind(format!("it.{ch}"))
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE conversations SET assignee_id = $1 WHERE channel_id = $2 AND external_conversation_id = $3")
        .bind(me)
        .bind(&ch)
        .bind("Khách Hàng 00")
        .execute(&pool)
        .await
        .unwrap();
    let mine = Visibility {
        all: false,
        channels: Vec::new(),
        staff_id: me,
        teams: Vec::new(),
    };
    let scope = [ch.clone()];
    for text in ["khach hang", "op lung"] {
        let hits = search(&pool, &scope, &mine, text).await.unwrap();
        let who: Vec<_> = hits
            .iter()
            .map(|h| h.conversation.external_customer_id.as_str())
            .collect();
        assert_eq!(who, ["Khách Hàng 00"], "{text}");
    }
    let everyone = search(&pool, &scope, &Visibility::everything(me), "op lung")
        .await
        .unwrap();
    assert_eq!(everyone.len(), 50);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn an_undelivered_reply_asks_for_attention_until_it_is_dealt_with() {
    let pool = pool().await;
    let ch = channel("undelivered");
    let scope = [ch.clone()];
    persist_batch(&pool, &[env(&ch, "a", 1, "hi"), env(&ch, "b", 2, "hi")])
        .await
        .unwrap();
    let mut both = list_conversations(&pool, &scope, None, 10).await.unwrap().items;
    let (conversation, other) = (both.remove(1), both.remove(0));
    let waiting = async || -> Vec<i64> {
        undelivered_conversations(&pool, &scope, &Visibility::everything(0), 10)
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect()
    };
    let delivery = |change: ReplyChange| -> DeliveryDto {
        let ReplyChange::Changed(m) = change else {
            panic!("not changed")
        };
        m.delivery.unwrap()
    };

    let reply = NewReply {
        client_message_id: "r1",
        content: "dạ",
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id: None,
    };
    let CreateReply::Created(m) = create_reply(&pool, &scope, conversation.id, &reply).await.unwrap() else {
        panic!()
    };
    let id = m.id.unwrap();
    // The same client id sent to another conversation is not taken for that reply: nothing is stored there.
    assert!(matches!(
        create_reply(&pool, &scope, other.id, &reply).await.unwrap(),
        CreateReply::IdTaken
    ));
    assert!(matches!(
        create_reply(&pool, &scope, conversation.id, &reply).await.unwrap(),
        CreateReply::Existing(again) if again.id == Some(id)
    ));
    let fail = async || {
        sqlx::query!("UPDATE messages SET claimed_by = 'test' WHERE id = $1", id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(mark_failed(&pool, id, "test", "refused").await.unwrap());
    };
    assert!(
        matches!(dismiss(&pool, &scope, id).await.unwrap(), ReplyChange::Unchanged(_)),
        "still being sent"
    );
    assert!(waiting().await.is_empty());

    fail().await;
    assert_eq!(waiting().await, [conversation.id]);
    assert!(matches!(
        dismiss(&pool, &["another".into()], id).await.unwrap(),
        ReplyChange::NotFound
    ));
    assert!(delivery(dismiss(&pool, &scope, id).await.unwrap()).dismissed);
    assert!(waiting().await.is_empty());

    // Sent again and failed again: it asks again.
    assert!(!delivery(retry_failed(&pool, &scope, id).await.unwrap()).dismissed);
    fail().await;
    assert_eq!(waiting().await, [conversation.id]);

    // While the split is on, an agent gets only the ones they see, filtered before the limit.
    let agent = Visibility {
        all: false,
        channels: Vec::new(),
        staff_id: -1,
        teams: Vec::new(),
    };
    assert!(
        undelivered_conversations(&pool, &scope, &agent, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let whole_page = Visibility {
        channels: scope.to_vec(),
        ..agent
    };
    assert_eq!(
        undelivered_conversations(&pool, &scope, &whole_page, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect::<Vec<_>>(),
        [conversation.id]
    );
}
