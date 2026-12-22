//! REST = PostgreSQL + Redis pending messages (write-behind). Pending never overrides persisted:
//! a pending key already in PG is stale, dropped from the answer and deleted from Redis.
//! Pending-only conversations get a provisional negative id. Redis down: PG only.

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use contracts::{ConversationDto, MessageDto, message_preview, provisional_conversation_id};
use database::assignment::Visibility;
use realtime::PendingStore;
use sqlx::PgPool;

type ConvKey = (String, String);

fn conv_key(m: &MessageDto) -> ConvKey {
    (m.channel_id.clone(), m.external_conversation_id.clone())
}

fn newest_first(a: &MessageDto, b: &MessageDto) -> std::cmp::Ordering {
    (b.sent_at, &b.external_message_id).cmp(&(a.sent_at, &a.external_message_id))
}

async fn live_pending(
    pool: &PgPool,
    store: &Arc<PendingStore>,
    channels: &[String],
) -> Result<Vec<MessageDto>, sqlx::Error> {
    let view = match store.list().await {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(stage = "pending.read_failed", error = %e, "read merge skipped (PG data only)");
            return Ok(Vec::new());
        }
    };
    let in_scope = |m: &MessageDto| channels.iter().any(|c| c == &m.channel_id);
    if view.verified || view.messages.is_empty() {
        return Ok(view.messages.into_iter().filter(in_scope).collect());
    }
    // Every channel, not only this scope: the result is shared with the next readers of this snapshot.
    let keys: Vec<ConvKey> = view
        .messages
        .iter()
        .map(|m| (m.channel_id.clone(), m.external_message_id.clone()))
        .collect();
    let stored: HashSet<ConvKey> = common::timing::pg(database::read::existing_messages(pool, &keys)).await?;
    let (stale, live): (Vec<MessageDto>, Vec<MessageDto>) = view
        .messages
        .into_iter()
        .partition(|m| stored.contains(&(m.channel_id.clone(), m.external_message_id.clone())));
    let stale: Vec<String> = stale.into_iter().map(|m| m.message_key).collect();
    store.verified(view.generation, &stale);
    if !stale.is_empty() {
        tracing::info!(stage = "pending.stale_removed", count = stale.len());
        let store = store.clone();
        tokio::spawn(async move {
            let _ = store.remove(&stale).await;
        });
    }
    Ok(live.into_iter().filter(in_scope).collect())
}

pub async fn merge_conversations(
    pool: &PgPool,
    store: &Arc<PendingStore>,
    channels: &[String],
    mut items: Vec<ConversationDto>,
) -> Result<Vec<ConversationDto>, sqlx::Error> {
    let pending = live_pending(pool, store, channels).await?;
    if pending.is_empty() {
        return Ok(items);
    }
    let mut by_conv: BTreeMap<ConvKey, Vec<MessageDto>> = BTreeMap::new();
    for m in pending {
        by_conv.entry(conv_key(&m)).or_default().push(m);
    }

    // Stored conversations with pending messages may be outside the page: load them.
    let listed: HashSet<ConvKey> = items
        .iter()
        .map(|c| (c.channel_id.clone(), c.external_conversation_id.clone()))
        .collect();
    let missing: Vec<ConvKey> = by_conv.keys().filter(|k| !listed.contains(*k)).cloned().collect();
    items.extend(common::timing::pg(database::read::conversations_by_keys(pool, channels, &missing)).await?);

    for (key, mut msgs) in by_conv {
        msgs.sort_by(newest_first);
        let newest = &msgs[0];
        let pending_count = msgs.len() as i32;
        match items
            .iter_mut()
            .find(|c| c.channel_id == key.0 && c.external_conversation_id == key.1)
        {
            Some(c) => {
                c.unread_count += pending_count;
                let newer = match (c.last_message_at, c.last_message_external_id.as_deref()) {
                    (Some(at), Some(ext)) => (newest.sent_at, newest.external_message_id.as_str()) > (at, ext),
                    _ => true,
                };
                if newer {
                    c.last_message_at = Some(newest.sent_at);
                    c.last_message_external_id = Some(newest.external_message_id.clone());
                    c.last_message_preview = Some(message_preview(&newest.content, &newest.attachments));
                    c.last_message_outbound = false;
                }
            }
            None => items.push(ConversationDto {
                id: provisional_conversation_id(&key.0, &key.1),
                channel_id: key.0.clone(),
                external_conversation_id: key.1.clone(),
                external_customer_id: newest.sender_id.clone(),
                last_message_at: Some(newest.sent_at),
                last_message_external_id: Some(newest.external_message_id.clone()),
                last_message_preview: Some(message_preview(&newest.content, &newest.attachments)),
                unread_count: pending_count,
                updated_at: newest.received_at,
                label_ids: Vec::new(),
                labels_version: 0,
                assignee_id: None,
                team_id: None,
                assignment_version: 0,
                last_message_outbound: false,
                last_staff_id: None,
                customer_name: None,
                customer_phone: None,
            }),
        }
    }
    items.sort_by(|a, b| b.last_message_at.cmp(&a.last_message_at).then(b.id.cmp(&a.id)));
    Ok(items)
}

/// Conversations with unread messages, as the merged list would show them: stored ones with
/// `unread_count > 0`, plus every conversation with a live pending message (each pending message is
/// unread), counting a stored conversation in both sets once.
/// Only those `vis` sees; pending ones only in channels it sees whole (nobody has them yet).
pub async fn unread_conversations(
    pool: &PgPool,
    store: &Arc<PendingStore>,
    scope: &[String],
    vis: &Visibility,
) -> Result<i64, sqlx::Error> {
    let stored = common::timing::pg(database::read::count_unread_for(pool, scope, vis)).await?;
    let channels = &vis.whole(scope);
    let pending: HashSet<ConvKey> = live_pending(pool, store, channels)
        .await?
        .iter()
        .map(conv_key)
        .collect();
    if pending.is_empty() {
        return Ok(stored);
    }
    let keys: Vec<ConvKey> = pending.into_iter().collect();
    let both = common::timing::pg(database::read::count_unread_among(pool, channels, &keys, vis.staff_id)).await?;
    Ok(stored + keys.len() as i64 - both)
}

/// Newest first. Negative id = provisional conversation.
pub async fn pending_for_conversation(
    pool: &PgPool,
    store: &Arc<PendingStore>,
    channels: &[String],
    conversation_id: i64,
) -> Result<Vec<MessageDto>, sqlx::Error> {
    let stored_key = if conversation_id > 0 {
        match common::timing::pg(database::read::conversation_key(pool, channels, conversation_id)).await? {
            Some(k) => Some(k),
            None => return Ok(Vec::new()),
        }
    } else {
        None
    };
    let mut msgs: Vec<MessageDto> = live_pending(pool, store, channels)
        .await?
        .into_iter()
        .filter(|m| match &stored_key {
            Some(k) => &conv_key(m) == k,
            None => provisional_conversation_id(&m.channel_id, &m.external_conversation_id) == conversation_id,
        })
        .map(|mut m| {
            m.conversation_id = Some(conversation_id);
            m
        })
        .collect();
    msgs.sort_by(newest_first);
    Ok(msgs)
}

pub fn merge_page(mut db_items: Vec<MessageDto>, pending: Vec<MessageDto>) -> Vec<MessageDto> {
    let have: HashSet<String> = db_items.iter().map(|m| m.message_key.clone()).collect();
    db_items.extend(pending.into_iter().filter(|m| !have.contains(&m.message_key)));
    db_items.sort_by(newest_first);
    db_items
}
