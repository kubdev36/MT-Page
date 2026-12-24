//! Chia hội thoại. Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.
//! Each test makes its own channel, staff and configuration and removes the staff and configuration at the end.
//! The settings are passed to `sweep_config`. Like every DB test, it runs in its own database
//! (`database::testing`), so the worker of the running app never splits these conversations.

use chrono::{Duration, Utc};
use contracts::{AssignmentSettings, ENVELOPE_SCHEMA_VERSION, MessageEnvelope};
use database::{
    assignment::{self, Assign, Visibility},
    ingest_batch::persist_batch,
    outbound::{CreateReply, NewReply, create_reply},
    read::{AssigneeFilter, list_conversations, list_conversations_for, list_messages},
    staff::{self, AddStaff, GroupRef, Role},
};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

fn unique(tag: &str) -> String {
    format!(
        "it-{tag}-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default() % 1_000_000_000_000
    )
}

fn envelope(channel: &str, who: &str, ago_minutes: i64) -> MessageEnvelope {
    let at = Utc::now() - Duration::minutes(ago_minutes);
    MessageEnvelope {
        schema_version: ENVELOPE_SCHEMA_VERSION,
        trace_id: "t".into(),
        platform: "mock".into(),
        channel_id: channel.into(),
        external_message_id: unique("m"),
        external_customer_id: who.into(),
        external_conversation_id: who.into(),
        content: "hi".into(),
        sent_at: at,
        received_at: at,
        raw_payload: serde_json::json!({}),
        source: "test".into(),
        attachments: Vec::new(),
        quoted_id: None,
        direction: Default::default(),
    }
}

/// `n` customers write once each.
async fn customers(pool: &PgPool, channel: &str, n: usize, ago_minutes: i64) {
    let envs: Vec<_> = (0..n)
        .map(|i| envelope(channel, &format!("kh-{i}"), ago_minutes))
        .collect();
    persist_batch(pool, &envs).await.unwrap();
}

struct World {
    channel: String,
    staff: Vec<(i64, String)>,
    config: i64,
}

impl World {
    /// Staff with these ratios (None = not in the list), online and receiving.
    async fn new(pool: &PgPool, mode: &str, ratios: &[Option<i32>]) -> World {
        let channel = unique("ch");
        let mut staff = Vec::new();
        for i in 0..ratios.len() {
            let name = unique(&format!("as{i}"));
            let AddStaff::Added(id) = staff::add(pool, &name, &format!("NV {i}"), "x", GroupRef::BuiltIn(Role::Agent))
                .await
                .unwrap()
            else {
                panic!("added")
            };
            assignment::report_presence(pool, id, true).await.unwrap();
            assignment::set_receiving(pool, id, true).await.unwrap();
            staff.push((id, name));
        }
        let config: i64 = sqlx::query_scalar(
            "INSERT INTO assignment_configs (mode, name, channels) VALUES ($1, 'it', $2) RETURNING id",
        )
        .bind(mode)
        .bind(vec![channel.clone()])
        .fetch_one(pool)
        .await
        .unwrap();
        for (pos, ((id, _), ratio)) in staff.iter().zip(ratios).enumerate() {
            if let Some(r) = ratio {
                sqlx::query(
                    "INSERT INTO assignment_members (config_id, staff_id, position, ratio) VALUES ($1, $2, $3, $4)",
                )
                .bind(config)
                .bind(id)
                .bind(pos as i32)
                .bind(r)
                .execute(pool)
                .await
                .unwrap();
            }
        }
        World { channel, staff, config }
    }

    fn id(&self, i: usize) -> i64 {
        self.staff[i].0
    }

    async fn count(&self, pool: &PgPool, i: usize) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM conversations WHERE channel_id = $1 AND assignee_id = $2")
            .bind(&self.channel)
            .bind(self.id(i))
            .fetch_one(pool)
            .await
            .unwrap()
    }

    async fn offline(&self, pool: &PgPool, i: usize) {
        sqlx::query("UPDATE staff SET online_until = now() - interval '1 second' WHERE id = $1")
            .bind(self.id(i))
            .execute(pool)
            .await
            .unwrap();
    }

    async fn done(self, pool: &PgPool) {
        sqlx::query("DELETE FROM assignment_configs WHERE id = $1")
            .bind(self.config)
            .execute(pool)
            .await
            .unwrap();
        for (id, _) in &self.staff {
            sqlx::query("DELETE FROM staff WHERE id = $1")
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
        }
    }
}

fn on(mode: &str) -> AssignmentSettings {
    AssignmentSettings {
        enabled: true,
        mode: mode.into(),
        ..Default::default()
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn ratios_two_one_one_split_forty_customers_twenty_ten_ten() {
    let pool = pool().await;
    let w = World::new(&pool, "staff", &[Some(2), Some(1), Some(1)]).await;
    customers(&pool, &w.channel, 40, 0).await;
    assert_eq!(
        assignment::sweep_config(&pool, &on("staff"), w.config).await.unwrap(),
        40
    );
    assert_eq!(
        (
            w.count(&pool, 0).await,
            w.count(&pool, 1).await,
            w.count(&pool, 2).await
        ),
        (20, 10, 10)
    );
    // Nothing left to do.
    assert_eq!(
        assignment::sweep_config(&pool, &on("staff"), w.config).await.unwrap(),
        0
    );

    // Someone in the list sees only their own conversations; with the split on.
    let scope = vec![w.channel.clone()];
    let s = on("staff");
    let configs = assignment::configs(&pool).await.unwrap();
    let vis = assignment::visibility_with(&s, &configs, w.id(1), false, &scope);
    assert!(!vis.all && vis.channels.is_empty());
    let mine = list_conversations_for(&pool, &scope, &vis, AssigneeFilter::default(), None, 100)
        .await
        .unwrap();
    assert_eq!(mine.items.len(), 10);
    assert!(mine.items.iter().all(|c| c.assignee_id == Some(w.id(1))));
    let all = Visibility::everything(0);
    let waiting = list_conversations_for(&pool, &scope, &all, AssigneeFilter::unassigned(), None, 100)
        .await
        .unwrap();
    assert!(waiting.items.is_empty());
    // "Lọc hội thoại được phân công" with two people: those of either, 20 + 10.
    let two = AssigneeFilter {
        staff: vec![w.id(0), w.id(1)],
        ..AssigneeFilter::default()
    };
    let theirs = list_conversations_for(&pool, &scope, &all, two, None, 100)
        .await
        .unwrap();
    assert_eq!(theirs.items.len(), 30);
    assert!(theirs.items.iter().all(|c| c.assignee_id != Some(w.id(2))));
    // With "chưa được phân công" too: none are waiting, so the same.
    let or_waiting = AssigneeFilter {
        unassigned: true,
        staff: vec![w.id(2)],
        ..AssigneeFilter::default()
    };
    let got = list_conversations_for(&pool, &scope, &all, or_waiting, None, 100)
        .await
        .unwrap();
    assert_eq!(got.items.len(), 10);
    w.done(&pool).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn nobody_online_waits_then_returning_customer_goes_back() {
    let pool = pool().await;
    let w = World::new(&pool, "staff", &[Some(1), Some(1)]).await;
    w.offline(&pool, 0).await;
    w.offline(&pool, 1).await;
    customers(&pool, &w.channel, 3, 0).await;
    let s = on("staff");
    assert_eq!(
        assignment::sweep_config(&pool, &s, w.config).await.unwrap(),
        0,
        "nobody online: they wait"
    );

    // "Chia hội thoại theo tỉ lệ cho tất cả nhân viên khi không có nhân viên nào online".
    let mut fallback = on("staff");
    fallback.staff.fallback_all = true;
    assert_eq!(assignment::sweep_config(&pool, &fallback, w.config).await.unwrap(), 3);
    let c = list_conversations(&pool, std::slice::from_ref(&w.channel), None, 10)
        .await
        .unwrap()
        .items;
    // Back to the waiting list by hand: with nobody online they stay there.
    for c in &c {
        let Assign::Done(_) = assignment::assign(&pool, c.id, c.assignment_version, None, None, w.id(0), "manual")
            .await
            .unwrap()
        else {
            panic!("done")
        };
    }

    // One comes online: everything goes to them.
    assignment::report_presence(&pool, w.id(0), true).await.unwrap();
    // A returning customer goes back to the one who had them (if still there), others by ratio: all to 0 here.
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 3);
    assert_eq!(w.count(&pool, 0).await, 3);

    // 0 goes away, 1 comes: the customers waiting move to 1.
    w.offline(&pool, 0).await;
    assignment::report_presence(&pool, w.id(1), true).await.unwrap();
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 3);
    assert_eq!((w.count(&pool, 0).await, w.count(&pool, 1).await), (0, 3));

    // Stopping ("Ngừng nhận hội thoại") is the same as going away.
    assignment::report_presence(&pool, w.id(0), true).await.unwrap();
    assignment::set_receiving(&pool, w.id(1), false).await.unwrap();
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 3);
    assert_eq!(w.count(&pool, 0).await, 3);

    // A change based on what someone saw before is refused.
    let c = assignment::conversation(&pool, c[0].id).await.unwrap().unwrap();
    let Assign::Done(after) = assignment::assign(
        &pool,
        c.id,
        c.assignment_version,
        Some(w.id(1)),
        None,
        w.id(0),
        "manual",
    )
    .await
    .unwrap() else {
        panic!("done")
    };
    assert_eq!(
        (after.assignee_id, after.assignment_version),
        (Some(w.id(1)), c.assignment_version + 1)
    );
    let Assign::Stale(now) = assignment::assign(
        &pool,
        c.id,
        c.assignment_version,
        Some(w.id(0)),
        None,
        w.id(0),
        "manual",
    )
    .await
    .unwrap() else {
        panic!("stale")
    };
    assert_eq!(now.assignee_id, Some(w.id(1)));
    let history = assignment::history(&pool, c.id, 10).await.unwrap();
    assert_eq!(history[0].reason, "manual");
    assert_eq!(history.len(), 6, "fallback, back to waiting, to 0, to 1, to 0, by hand");
    w.done(&pool).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn limit_lock_and_reclaim() {
    let pool = pool().await;
    let w = World::new(&pool, "staff", &[Some(1), Some(1)]).await;
    let mut s = on("staff");
    s.staff.limit_enabled = true;
    s.staff.limit_kind = "unreplied".into();
    s.staff.limit = 2;
    // Locked ("khóa nhận hội thoại mới"): gets nothing new.
    sqlx::query("UPDATE assignment_members SET paused = true WHERE config_id = $1 AND staff_id = $2")
        .bind(w.config)
        .bind(w.id(1))
        .execute(&pool)
        .await
        .unwrap();
    customers(&pool, &w.channel, 5, 90).await;
    assert_eq!(
        assignment::sweep_config(&pool, &s, w.config).await.unwrap(),
        2,
        "limit of 2 unanswered"
    );
    assert_eq!(w.count(&pool, 0).await, 2);

    // Unlocked; not answered within 60 minutes ("Chuyển hội thoại cho nhân viên khác"): 0's go to 1.
    sqlx::query("UPDATE assignment_members SET paused = false WHERE config_id = $1")
        .bind(w.config)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE conversations SET assigned_at = now() - interval '2 hours' WHERE channel_id = $1")
        .bind(&w.channel)
        .execute(&pool)
        .await
        .unwrap();
    s.staff.limit_enabled = false;
    s.staff.transfer_enabled = true;
    s.staff.transfer_minutes = 60;
    assignment::sweep_config(&pool, &s, w.config).await.unwrap();
    assert_eq!(w.count(&pool, 0).await + w.count(&pool, 1).await, 5);
    assert!(w.count(&pool, 1).await >= 2, "the two late ones moved to 1");
    w.done(&pool).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn teams_by_ratio_and_manual_return() {
    let pool = pool().await;
    let w = World::new(&pool, "team", &[None, None]).await;
    let mut teams = Vec::new();
    for (i, name) in ["A", "B"].iter().enumerate() {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO assignment_teams (config_id, name, ratio, position) VALUES ($1, $2, 1, $3) RETURNING id",
        )
        .bind(w.config)
        .bind(name)
        .bind(i as i32)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO assignment_team_members (team_id, staff_id) VALUES ($1, $2)")
            .bind(id)
            .bind(w.id(i))
            .execute(&pool)
            .await
            .unwrap();
        teams.push(id);
    }
    customers(&pool, &w.channel, 4, 0).await;
    assert_eq!(assignment::sweep_config(&pool, &on("team"), w.config).await.unwrap(), 4);
    let scope = vec![w.channel.clone()];
    let configs = assignment::configs(&pool).await.unwrap();
    let vis = assignment::visibility_with(&on("team"), &configs, w.id(0), false, &scope);
    assert_eq!(vis.teams, [teams[0]]);
    let mine = list_conversations_for(&pool, &scope, &vis, AssigneeFilter::default(), None, 10)
        .await
        .unwrap();
    assert_eq!(mine.items.len(), 2);
    assert!(
        mine.items
            .iter()
            .all(|c| c.team_id == Some(teams[0]) && c.assignee_id.is_none())
    );

    // Chia thủ công: given by hand, not answered within 20 minutes, back to the waiting list.
    sqlx::query("UPDATE assignment_configs SET mode = 'manual' WHERE id = $1")
        .bind(w.config)
        .execute(&pool)
        .await
        .unwrap();
    let other = unique("ch");
    sqlx::query("UPDATE assignment_configs SET channels = $2 WHERE id = $1")
        .bind(w.config)
        .bind(vec![other.clone()])
        .execute(&pool)
        .await
        .unwrap();
    customers(&pool, &other, 2, 30).await;
    let list = list_conversations(&pool, std::slice::from_ref(&other), None, 10)
        .await
        .unwrap()
        .items;
    for c in &list {
        assignment::assign(
            &pool,
            c.id,
            c.assignment_version,
            Some(w.id(0)),
            None,
            w.id(1),
            "manual",
        )
        .await
        .unwrap();
    }
    let mut manual = on("manual");
    assert_eq!(
        assignment::sweep_config(&pool, &manual, w.config).await.unwrap(),
        0,
        "off by default"
    );
    manual.manual.return_enabled = true;
    manual.manual.return_minutes = 20;
    assert_eq!(
        assignment::sweep_config(&pool, &manual, w.config).await.unwrap(),
        0,
        "just given: not late yet"
    );
    sqlx::query("UPDATE conversations SET assigned_at = now() - interval '25 minutes' WHERE channel_id = $1")
        .bind(&other)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(assignment::sweep_config(&pool, &manual, w.config).await.unwrap(), 2);
    let waiting = list_conversations_for(
        &pool,
        &[other],
        &Visibility::everything(0),
        AssigneeFilter::unassigned(),
        None,
        10,
    )
    .await
    .unwrap();
    assert_eq!(waiting.items.len(), 2);
    w.done(&pool).await;
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn reply_keeps_who_sent_it() {
    let pool = pool().await;
    let w = World::new(&pool, "manual", &[None]).await;
    // Earlier than the reply even if this machine's clock is ahead of the database's.
    customers(&pool, &w.channel, 1, 5).await;
    let scope = vec![w.channel.clone()];
    let conversation: i64 = sqlx::query_scalar("SELECT id FROM conversations WHERE channel_id = $1")
        .bind(&w.channel)
        .fetch_one(&pool)
        .await
        .unwrap();
    let reply = |client: &'static str, staff_id| NewReply {
        client_message_id: client,
        content: "dạ",
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id,
    };
    let CreateReply::Created(m) = create_reply(&pool, &scope, conversation, &reply("who-1", Some(w.id(0))))
        .await
        .unwrap()
    else {
        panic!("created")
    };
    assert_eq!(m.staff_id, Some(w.id(0)));
    // A retry with the same client id keeps the first sender.
    let CreateReply::Existing(again) = create_reply(&pool, &scope, conversation, &reply("who-1", None))
        .await
        .unwrap()
    else {
        panic!("existing")
    };
    assert_eq!(again.staff_id, Some(w.id(0)));
    let page = list_messages(&pool, &scope, conversation, None, 10)
        .await
        .unwrap()
        .unwrap();
    let senders: Vec<_> = page.items.iter().map(|m| (m.direction.as_str(), m.staff_id)).collect();
    assert_eq!(senders, [("outbound", Some(w.id(0))), ("inbound", None)]);
    let last_staff = || {
        sqlx::query_scalar::<_, Option<i64>>("SELECT last_staff_id FROM conversations WHERE id = $1")
            .bind(conversation)
            .fetch_one(&pool)
    };
    assert_eq!(
        last_staff().await.unwrap(),
        Some(w.id(0)),
        "the list shows who replied last"
    );

    // A reply nobody signed (a test, a tool) keeps the last one who did.
    create_reply(&pool, &scope, conversation, &reply("who-2", None))
        .await
        .unwrap();
    assert_eq!(last_staff().await.unwrap(), Some(w.id(0)));

    // The message stays when the account is deleted; only who sent it is forgotten.
    w.done(&pool).await;
    let left: Option<i64> = sqlx::query_scalar("SELECT staff_id FROM messages WHERE id = $1")
        .bind(m.id.unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, None);
    assert_eq!(last_staff().await.unwrap(), None);
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn note_events_and_messages_know_who_has_the_conversation() {
    let pool = pool().await;
    let w = World::new(&pool, "manual", &[None]).await;
    customers(&pool, &w.channel, 1, 5).await;
    let scope = vec![w.channel.clone()];
    let conversation: i64 =
        sqlx::query_scalar("UPDATE conversations SET assignee_id = $2 WHERE channel_id = $1 RETURNING id")
            .bind(&w.channel)
            .bind(w.id(0))
            .fetch_one(&pool)
            .await
            .unwrap();
    let message: i64 = sqlx::query_scalar("SELECT id FROM messages WHERE conversation_id = $1")
        .bind(conversation)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        assignment::message_owner(&pool, message).await.unwrap(),
        Some((w.channel.clone(), Some(w.id(0)), None))
    );
    assert_eq!(assignment::message_owner(&pool, -1).await.unwrap(), None);

    // A file goes with the conversation of its message; one not sent yet belongs to no conversation.
    let (sent, unsent) = (unique("md-sent"), unique("md-unsent"));
    for (id, message) in [(&sent, Some(message)), (&unsent, None)] {
        sqlx::query("INSERT INTO media (id, channel_id, message_id, status, content_type, size_bytes) VALUES ($1, $2, $3, 'stored', 'image/png', 1)")
            .bind(id)
            .bind(&w.channel)
            .bind(message)
            .execute(&pool)
            .await
            .unwrap();
    }
    assert_eq!(
        assignment::media_owner(&pool, &sent).await.unwrap(),
        Some((w.channel.clone(), Some(w.id(0)), None))
    );
    assert_eq!(assignment::media_owner(&pool, &unsent).await.unwrap(), None);

    let input = contracts::NoteInput {
        client_note_id: unique("note"),
        content: "ghi chú".into(),
        color: None,
        attachment_ids: Vec::new(),
    };
    let database::notes::CreateNote::Created(note) =
        database::notes::create(&pool, &scope, conversation, &input, &[], "it")
            .await
            .unwrap()
    else {
        panic!("created")
    };
    let payload: serde_json::Value = sqlx::query_scalar("SELECT payload FROM outbox_events WHERE event_key = $1")
        .bind(format!("conversation.notes:{}:created", note.id))
        .fetch_one(&pool)
        .await
        .unwrap();
    let event: contracts::RealtimeEvent = serde_json::from_value(payload).unwrap();
    assert_eq!(
        event.audience(),
        contracts::Audience::Owners {
            staff: vec![w.id(0)],
            teams: vec![]
        }
    );
    w.done(&pool).await;
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn stats_count_given_handled_and_moved() {
    let pool = pool().await;
    let w = World::new(&pool, "manual", &[Some(1), Some(1)]).await;
    customers(&pool, &w.channel, 3, 5).await;
    let scope = vec![w.channel.clone()];
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM conversations WHERE channel_id = $1 ORDER BY id")
        .bind(&w.channel)
        .fetch_all(&pool)
        .await
        .unwrap();
    let (a, b) = (w.id(0), w.id(1));
    let give = async |id: i64, to: i64| {
        let c = assignment::conversation(&pool, id).await.unwrap().unwrap();
        let Assign::Done(_) = assignment::assign(&pool, id, c.assignment_version, Some(to), None, a, "manual")
            .await
            .unwrap()
        else {
            panic!("given")
        };
    };
    give(ids[0], a).await;
    give(ids[1], a).await;
    give(ids[2], b).await;
    // A answers the first; the second goes on to B before A answers it.
    let reply = NewReply {
        client_message_id: "stats-1",
        content: "dạ",
        attachments: &[],
        quote: None,
        trace_id: "t",
        staff_id: Some(a),
    };
    assert!(matches!(
        create_reply(&pool, &scope, ids[0], &reply).await.unwrap(),
        CreateReply::Created(_)
    ));
    give(ids[1], b).await;

    let stats_scope = assignment::StatsScope {
        channels: Some(scope.clone()),
        staff: vec![a, b],
        teams: vec![],
    };
    let s = assignment::stats(
        &pool,
        &stats_scope,
        Utc::now() - Duration::hours(1),
        Utc::now() + Duration::hours(1),
    )
    .await
    .unwrap();
    let row = |id: i64| s.staff.iter().find(|r| r.id == id).unwrap();
    // Đã chia: total, new customers, from someone else, answered.
    let given = |id: i64| {
        (
            row(id).assigned,
            row(id).new_customers,
            row(id).from_others,
            row(id).handled,
        )
    };
    assert_eq!(given(a), (2, 2, 0, 1));
    assert_eq!(given(b), (2, 2, 1, 0));
    // Đã chuyển: offline, late, by hand.
    let moved = |id: i64| (row(id).moved_offline, row(id).moved_late, row(id).moved_manual);
    assert_eq!(moved(a), (0, 0, 1));
    assert_eq!(moved(b), (0, 0, 0));
    // Trạng thái now: held, read and waiting, unread (nobody opened them; a reply does not mark them read).
    let now = |id: i64| (row(id).holding, row(id).processing, row(id).unhandled);
    assert_eq!(now(a), (1, 0, 1));
    assert_eq!(now(b), (2, 0, 2));
    sqlx::query("UPDATE conversations SET unread_count = 0 WHERE id = $1")
        .bind(ids[2])
        .execute(&pool)
        .await
        .unwrap();
    let s = assignment::stats(
        &pool,
        &stats_scope,
        Utc::now() - Duration::hours(1),
        Utc::now() + Duration::hours(1),
    )
    .await
    .unwrap();
    let b_now = s
        .staff
        .iter()
        .find(|r| r.id == b)
        .map(|r| (r.holding, r.processing, r.unhandled));
    assert_eq!(b_now, Some((2, 1, 1)));
    assert_eq!(s.staff.len(), 2);
    assert_eq!((s.new_customers, s.old_customers), (3, 0));
    // The customers wrote before this range: old customers.
    let later = assignment::stats(
        &pool,
        &stats_scope,
        Utc::now() - Duration::minutes(2),
        Utc::now() + Duration::hours(1),
    )
    .await
    .unwrap();
    assert_eq!((later.new_customers, later.old_customers), (0, 3));
    // Another page: nothing given, but the list is still shown.
    let other = assignment::StatsScope {
        channels: Some(vec![unique("none")]),
        staff: vec![a],
        teams: vec![],
    };
    let s = assignment::stats(
        &pool,
        &other,
        Utc::now() - Duration::hours(1),
        Utc::now() + Duration::hours(1),
    )
    .await
    .unwrap();
    assert_eq!(s.staff.iter().map(|r| (r.id, r.assigned)).collect::<Vec<_>>(), [(a, 0)]);
    w.done(&pool).await;
}

/// A shift of the configuration, all week, from `from` to `to` minutes after midnight (Vietnam time).
async fn shift(pool: &PgPool, w: &World, from: i32, to: i32, staff: &[i64]) {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO assignment_shifts (config_id, name, weekdays, from_min, to_min) VALUES ($1, 'Ca', '{1,2,3,4,5,6,7}', $2, $3)
         RETURNING id",
    )
    .bind(w.config)
    .bind(from.rem_euclid(1440) as i16)
    .bind(to.rem_euclid(1440) as i16)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO assignment_shift_members (shift_id, staff_id) SELECT $1, * FROM UNNEST($2::int8[])")
        .bind(id)
        .bind(staff)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn by_shift_only_those_in_a_shift_get_conversations_and_keep_them_when_it_ends() {
    let pool = pool().await;
    let w = World::new(&pool, "shift", &[Some(1), Some(1), Some(1)]).await;
    let now = assignment::minute_of_day(Utc::now());
    // A shift running now for 0 and 1; one that is over for 2.
    shift(&pool, &w, now - 60, now + 60, &[w.id(0), w.id(1)]).await;
    shift(&pool, &w, now - 180, now - 120, &[w.id(2)]).await;
    customers(&pool, &w.channel, 6, 0).await;
    let s = on("shift");
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 6);
    assert_eq!(
        (
            w.count(&pool, 0).await,
            w.count(&pool, 1).await,
            w.count(&pool, 2).await
        ),
        (3, 3, 0)
    );

    // 1 is off today: their shift does not count, but what they hold stays with them (the shift is over for them).
    let today = (Utc::now() + Duration::hours(7)).date_naive();
    sqlx::query("UPDATE assignment_members SET days_off = $3 WHERE config_id = $1 AND staff_id = $2")
        .bind(w.config)
        .bind(w.id(1))
        .bind(vec![today])
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 0);
    assert_eq!(w.count(&pool, 1).await, 3);
    // New customers go to 0, the only one in a shift.
    let more: Vec<_> = (0..2).map(|i| envelope(&w.channel, &format!("moi-{i}"), 0)).collect();
    persist_batch(&pool, &more).await.unwrap();
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 2);
    assert_eq!((w.count(&pool, 0).await, w.count(&pool, 1).await), (5, 3));

    // With "Chuyển hội thoại cho nhân viên khác nếu chưa trả lời sau...", those of 1 go to someone in a shift; 0
    // has nobody else in a shift to give theirs to.
    let mut transfer = on("shift");
    transfer.shift.transfer_enabled = true;
    transfer.shift.transfer_minutes = 1;
    sqlx::query("UPDATE conversations SET assigned_at = now() - interval '10 minutes', last_message_at = now() - interval '10 minutes' WHERE channel_id = $1")
        .bind(&w.channel)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(assignment::sweep_config(&pool, &transfer, w.config).await.unwrap(), 3);
    assert_eq!(
        (
            w.count(&pool, 0).await,
            w.count(&pool, 1).await,
            w.count(&pool, 2).await
        ),
        (8, 0, 0)
    );

    // 0 goes away while in a shift: as in Chia theo nhân viên, the customers waiting leave them; nobody is there.
    w.offline(&pool, 0).await;
    assert_eq!(
        assignment::sweep_config(&pool, &s, w.config).await.unwrap(),
        0,
        "nobody in a shift and online"
    );
    w.done(&pool).await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn only_those_given_the_page_get_its_conversations() {
    let pool = pool().await;
    let w = World::new(&pool, "staff", &[Some(1), Some(1)]).await;
    let other = unique("other");
    // Phân quyền page: 1 only has another page.
    assert!(
        staff::set_pages(&pool, &w.staff[1].1, false, std::slice::from_ref(&other))
            .await
            .unwrap()
    );
    customers(&pool, &w.channel, 6, 0).await;
    let s = on("staff");
    assert_eq!(assignment::sweep_config(&pool, &s, w.config).await.unwrap(), 6);
    assert_eq!((w.count(&pool, 0).await, w.count(&pool, 1).await), (6, 0), "none to 1");

    // The page is taken from 0 and given to 1: what 0 holds, with a customer waiting, goes to 1.
    assert!(
        staff::set_pages(&pool, &w.staff[0].1, false, std::slice::from_ref(&other))
            .await
            .unwrap()
    );
    assert!(
        staff::set_pages(&pool, &w.staff[1].1, false, std::slice::from_ref(&w.channel))
            .await
            .unwrap()
    );
    assert_eq!(
        assignment::sweep_config(&pool, &s, w.config).await.unwrap(),
        12,
        "6 back to waiting, then 6 split"
    );
    assert_eq!((w.count(&pool, 0).await, w.count(&pool, 1).await), (0, 6));
    let c = list_conversations(&pool, std::slice::from_ref(&w.channel), None, 1)
        .await
        .unwrap()
        .items
        .remove(0);
    let history = assignment::history(&pool, c.id, 10).await.unwrap();
    assert_eq!(history[0].reason, "auto");
    assert_eq!(history[1].reason, "page");

    // Nobody may take it: back to waiting all the same, not left with someone who cannot open it.
    assert!(
        staff::set_pages(&pool, &w.staff[1].1, false, std::slice::from_ref(&other))
            .await
            .unwrap()
    );
    assignment::sweep_config(&pool, &s, w.config).await.unwrap();
    assert_eq!((w.count(&pool, 0).await, w.count(&pool, 1).await), (0, 0));

    // By hand: not to someone without the page.
    let c = assignment::conversation(&pool, c.id).await.unwrap().unwrap();
    assert!(matches!(
        assignment::assign(
            &pool,
            c.id,
            c.assignment_version,
            Some(w.id(0)),
            None,
            w.id(1),
            "manual"
        )
        .await
        .unwrap(),
        Assign::NoPage
    ));
    assert_eq!(
        assignment::on_page(&pool, &[w.id(0), w.id(1)], &w.channel)
            .await
            .unwrap(),
        Vec::<i64>::new()
    );
    // Chia hàng loạt: "Chia đều" skips those without the page; nobody with it = an error for each.
    let ids: Vec<i64> = list_conversations(&pool, std::slice::from_ref(&w.channel), None, 10)
        .await
        .unwrap()
        .items
        .iter()
        .map(|c| c.id)
        .collect();
    let refused = assignment::split(&pool, &ids, &[w.id(0), w.id(1)], w.id(0))
        .await
        .unwrap();
    assert!(refused.iter().all(|(_, r)| r.is_err()));
    assert!(staff::set_pages(&pool, &w.staff[1].1, true, &[]).await.unwrap());
    let given = assignment::split(&pool, &ids, &[w.id(0), w.id(1)], w.id(0))
        .await
        .unwrap();
    assert!(
        given
            .iter()
            .all(|(_, r)| r.as_ref().is_ok_and(|c| c.assignee_id == Some(w.id(1))))
    );
    // "Chia theo tỉ lệ đã cài đặt": the same.
    assert!(staff::set_pages(&pool, &w.staff[0].1, true, &[]).await.unwrap());
    assert!(staff::set_pages(&pool, &w.staff[1].1, false, &[other]).await.unwrap());
    let by_ratio = assignment::split(&pool, &ids, &[], w.id(0)).await.unwrap();
    assert!(
        by_ratio
            .iter()
            .all(|(_, r)| r.as_ref().is_ok_and(|c| c.assignee_id == Some(w.id(0))))
    );
    w.done(&pool).await;
}
