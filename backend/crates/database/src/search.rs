//! Search by customer and by message text, without accents or case (ADR-022).

use std::collections::HashMap;

use contracts::{ConversationDto, MatchedMessage, SearchHit, message_key};
use sqlx::PgPool;

use crate::assignment::Visibility;

/// A trigram index cannot help with less, and such a text would match nearly every message.
pub const MIN_MESSAGE_CHARS: usize = 3;
const MAX_CUSTOMERS: i64 = 20;
/// Only the newest matching messages are looked at, so a very common word stays cheap.
const MAX_MESSAGES: i64 = 500;
const MAX_CONVERSATIONS: usize = 50;

/// Matching customers first, then the conversations with the newest matching messages.
/// Only the conversations `vis` sees, filtered in SQL before the limits: filtered after them, conversations
/// of other agents would take the slots and an agent who sees only their own could get no result.
pub async fn search(
    pool: &PgPool,
    channels: &[String],
    vis: &Visibility,
    text: &str,
) -> Result<Vec<SearchHit>, sqlx::Error> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = escape_like(text);
    let mut tx = pool.begin().await?;
    // The right plan depends on how common the text is, so a plan made for any text is not good enough.
    sqlx::raw_sql("SET LOCAL plan_cache_mode = force_custom_plan; SET LOCAL statement_timeout = '3s'")
        .execute(&mut *tx)
        .await?;

    // By the customer's id or name, or by phone when the text is only a phone or a part of one.
    let customers: Vec<ConversationDto> = select_conversations!(
        " WHERE c.channel_id = ANY($1)
            AND ($5 OR c.channel_id = ANY($6) OR c.assignee_id = $7 OR c.team_id = ANY($8))
            AND (search_text(cu.external_customer_id) LIKE '%' || search_text($2) || '%'
                 OR search_text(cu.name) LIKE '%' || search_text($2) || '%'
                 OR cu.phone LIKE '%' || $4::text || '%')
          ORDER BY c.last_message_at DESC NULLS LAST, c.id DESC
          LIMIT $3",
        channels,
        pattern,
        MAX_CUSTOMERS,
        phone_part(text),
        vis.all,
        &vis.channels,
        vis.staff_id,
        &vis.teams,
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(Into::into)
    .collect();

    let mut matched: HashMap<i64, MatchedMessage> = HashMap::new();
    let mut order = Vec::new();
    if text.chars().count() >= MIN_MESSAGE_CHARS {
        let rows = sqlx::query!(
            "SELECT m.conversation_id, m.channel_id, m.external_message_id, m.content, m.sent_at
             FROM messages m JOIN conversations c ON c.id = m.conversation_id
             WHERE m.channel_id = ANY($1) AND search_text(m.content) LIKE '%' || search_text($2) || '%'
               AND ($4 OR c.channel_id = ANY($5) OR c.assignee_id = $6 OR c.team_id = ANY($7))
             ORDER BY m.id DESC
             LIMIT $3",
            channels,
            pattern,
            MAX_MESSAGES,
            vis.all,
            &vis.channels,
            vis.staff_id,
            &vis.teams,
        )
        .fetch_all(&mut *tx)
        .await?;
        for r in rows {
            matched.entry(r.conversation_id).or_insert_with(|| {
                order.push(r.conversation_id);
                MatchedMessage {
                    message_key: message_key(&r.channel_id, &r.external_message_id),
                    content: r.content,
                    sent_at: r.sent_at,
                }
            });
        }
    }

    let listed: Vec<i64> = customers.iter().map(|c| c.id).collect();
    order.retain(|id| !listed.contains(id));
    order.truncate(MAX_CONVERSATIONS.saturating_sub(customers.len()));
    let mut others: HashMap<i64, ConversationDto> = if order.is_empty() {
        HashMap::new()
    } else {
        select_conversations!(" WHERE c.id = ANY($1)", &order)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|r| (r.id, r.into()))
            .collect()
    };
    tx.commit().await?;

    let others = order.iter().filter_map(|id| others.remove(id));
    Ok(customers
        .into_iter()
        .chain(others)
        .map(|conversation| SearchHit {
            message: matched.remove(&conversation.id),
            conversation,
        })
        .collect())
}

/// `%` and `_` typed by the agent are ordinary characters.
/// The digits of a text that is only a phone, or a part of one (4 digits or more), `+84` read as `0`.
fn phone_part(text: &str) -> Option<String> {
    if !text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | '-' | '+'))
    {
        return None;
    }
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let digits = match text.trim_start().strip_prefix("+84") {
        Some(_) => format!("0{}", &digits[2..]),
        None => digits,
    };
    (digits.len() >= 4).then_some(digits)
}

fn escape_like(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// "Tìm tin nhắn" in one conversation: the messages whose text holds `text`, without accents or case, newest first.
pub const MAX_CONVERSATION_MATCHES: i64 = 50;

/// `None` if the conversation is out of `channels`.
pub async fn search_conversation(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    text: &str,
) -> Result<Option<Vec<MatchedMessage>>, sqlx::Error> {
    let known = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM conversations WHERE id = $1 AND channel_id = ANY($2)) AS "known!""#,
        conversation_id,
        channels,
    )
    .fetch_one(pool)
    .await?;
    if !known {
        return Ok(None);
    }
    let text = text.trim();
    if text.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut tx = pool.begin().await?;
    sqlx::raw_sql("SET LOCAL statement_timeout = '3s'")
        .execute(&mut *tx)
        .await?;
    // The history of one conversation, walked newest first: its index, not the trigram one of every message.
    let rows = sqlx::query!(
        "SELECT channel_id, external_message_id, content, sent_at FROM messages
         WHERE conversation_id = $1 AND content <> ''
           AND search_text(content) LIKE '%' || search_text($2) || '%'
         ORDER BY sent_at DESC, id DESC
         LIMIT $3",
        conversation_id,
        escape_like(text),
        MAX_CONVERSATION_MATCHES,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(
        rows.into_iter()
            .map(|r| MatchedMessage {
                message_key: message_key(&r.channel_id, &r.external_message_id),
                content: r.content,
                sent_at: r.sent_at,
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn wildcards_are_escaped() {
        assert_eq!(super::escape_like(r"50%_a\b"), r"50\%\_a\\b");
    }
}
