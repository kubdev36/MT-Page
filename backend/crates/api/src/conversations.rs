use actix_web::{HttpResponse, get, post, web};
use database::read::{
    AssigneeFilter, ConversationCursor, LabelMatch, ListFilter, MessageCursor, label_counts, list_conversations_for,
    list_labelled_for, list_messages, list_shared, list_unlabelled_for, mark_read,
};
use serde::{Deserialize, Serialize};

use crate::{auth::Me, read_merge, state::AppState};

const DEFAULT_PAGE: i64 = 50;
const MAX_PAGE: i64 = 200;
const MAX_UNDELIVERED: i64 = 100;
const MAX_SEARCH_CHARS: usize = 100;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(conversations)
        .service(unread_count)
        .service(labels_count)
        .service(undelivered)
        .service(search)
        .service(messages)
        .service(shared)
        .service(search_in)
        .service(read);
}

/// Inbox header counter. The list is paged, so the client cannot count it from what it has loaded.
#[get("/conversations/unread-count")]
async fn unread_count(state: web::Data<AppState>, me: Me, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("conversations.visibility", e),
    };
    match read_merge::unread_conversations(&state.pg, &state.pending, &scope, &vis).await {
        Ok(count) => HttpResponse::Ok().json(serde_json::json!({ "count": count })),
        Err(e) => db_error("conversations.unread_count", e),
    }
}

/// "Lọc hội thoại theo nhãn": how many conversations the person sees have each label.
#[get("/conversations/label-counts")]
async fn labels_count(state: web::Data<AppState>, me: Me, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("conversations.visibility", e),
    };
    match common::timing::pg(label_counts(&state.pg, &scope, &vis)).await {
        Ok(rows) => HttpResponse::Ok().json(serde_json::json!({
            "items": rows.into_iter().map(|(id, count)| serde_json::json!({ "labelId": id, "count": count })).collect::<Vec<_>>(),
        })),
        Err(e) => db_error("conversations.label_counts", e),
    }
}

/// Conversations with a reply that did not reach the customer, wherever they are in the paged list.
#[get("/conversations/undelivered")]
async fn undelivered(state: web::Data<AppState>, me: Me, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("conversations.visibility", e),
    };
    match common::timing::pg(database::read::undelivered_conversations(
        &state.pg,
        &scope,
        MAX_UNDELIVERED,
    ))
    .await
    {
        Ok(mut items) => {
            items.retain(|c| vis.sees_conversation(c));
            HttpResponse::Ok().json(serde_json::json!({ "items": items }))
        }
        Err(e) => db_error("conversations.undelivered", e),
    }
}

#[derive(Deserialize)]
struct SearchQuery {
    channels: Option<String>,
    q: String,
}

/// Stored messages only: one that is still pending is found a moment later.
#[get("/conversations/search")]
async fn search(state: web::Data<AppState>, me: Me, q: web::Query<SearchQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    if q.q.chars().count() > MAX_SEARCH_CHARS {
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "the text to search for is too long" }));
    }
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("conversations.visibility", e),
    };
    match common::timing::pg(database::search::search(&state.pg, &scope, &q.q)).await {
        Ok(mut items) => {
            items.retain(|h| vis.sees_conversation(&h.conversation));
            HttpResponse::Ok().json(serde_json::json!({ "items": items }))
        }
        Err(e) => db_error("conversations.search", e),
    }
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[derive(Deserialize)]
struct HistoryQuery {
    channels: Option<String>,
    before: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Page<T: Serialize> {
    items: Vec<T>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct ListQuery {
    channels: Option<String>,
    before: Option<String>,
    limit: Option<i64>,
    /// Label ids separated by commas (any of them), or `none`. Stored conversations only.
    labels: Option<String>,
    /// "Lọc hội thoại được phân công": staff ids, `me`, `team:<id>` and `none` (waiting), separated by commas; one of them
    /// is enough. Stored conversations only.
    assignee: Option<String>,
    /// `1`: "Có SĐT", only those whose customer has a phone. Stored conversations only.
    phone: Option<String>,
    /// With `labels` (ids): `any` (default, one of them), `all` (all of them) or `only` (none but them).
    #[serde(rename = "match")]
    label_match: Option<String>,
    /// `1`: "Chưa trả lời", only those whose last message is the customer's. Stored conversations only.
    unreplied: Option<String>,
}

/// More choices than this is not a person's filter.
const MAX_ASSIGNEES: usize = 200;

fn assignee_filter(raw: Option<&str>, me: i64) -> Result<AssigneeFilter, ()> {
    let mut who = AssigneeFilter::default();
    let parts: Vec<&str> = raw
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > MAX_ASSIGNEES {
        return Err(());
    }
    for part in parts {
        match part {
            "none" => who.unassigned = true,
            "me" => who.staff.push(me),
            _ => match part.strip_prefix("team:") {
                Some(id) => who.teams.push(id.parse().map_err(|_| ())?),
                None => who.staff.push(part.parse().map_err(|_| ())?),
            },
        }
    }
    who.staff.sort_unstable();
    who.staff.dedup();
    who.teams.sort_unstable();
    who.teams.dedup();
    Ok(who)
}

#[get("/conversations")]
async fn conversations(state: web::Data<AppState>, me: Me, q: web::Query<ListQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let Ok(who) = assignee_filter(q.assignee.as_deref(), me.0.id) else {
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid assignee" }));
    };
    let with_phone = match q.phone.as_deref() {
        None | Some("") | Some("0") => false,
        Some("1") => true,
        Some(_) => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid phone" })),
    };
    let label_match = match q.label_match.as_deref() {
        None | Some("") | Some("any") => LabelMatch::Any,
        Some("all") => LabelMatch::All,
        Some("only") => LabelMatch::Only,
        Some(_) => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid match" })),
    };
    let unreplied = match q.unreplied.as_deref() {
        None | Some("") | Some("0") => false,
        Some("1") => true,
        Some(_) => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid unreplied" })),
    };
    let filter = ListFilter {
        unreplied,
        who,
        with_phone,
        label_match,
    };
    let vis = match state.visibility(&me.0).await {
        Ok(v) => v,
        Err(e) => return db_error("conversations.visibility", e),
    };
    let before = match q.before.as_deref() {
        None | Some("") => None,
        Some(raw) => match ConversationCursor::decode(raw) {
            Some(c) => Some(c),
            None => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid cursor" })),
        },
    };
    let limit = q.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    if let Some(labels) = q.labels.as_deref() {
        let page = if labels == "none" {
            common::timing::pg(list_unlabelled_for(
                &state.pg,
                &scope,
                &vis,
                filter,
                before.as_ref(),
                limit,
            ))
            .await
        } else {
            let Ok(ids) = labels.split(',').map(str::parse).collect::<Result<Vec<i64>, _>>() else {
                return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid labels" }));
            };
            common::timing::pg(list_labelled_for(
                &state.pg,
                &scope,
                &vis,
                filter,
                &ids,
                before.as_ref(),
                limit,
            ))
            .await
        };
        return match page {
            Ok(page) => HttpResponse::Ok().json(Page {
                items: page.items,
                next_cursor: page.next_cursor,
            }),
            Err(e) => db_error("conversations.by_label", e),
        };
    }
    let unfiltered = filter == ListFilter::default();
    let page = match common::timing::pg(list_conversations_for(
        &state.pg,
        &scope,
        &vis,
        filter,
        before.as_ref(),
        limit,
    ))
    .await
    {
        Ok(page) => page,
        Err(e) => return db_error("conversations.list", e),
    };
    // Pending conversations are the newest, so only the first page gets them. The merge may also pull in a
    // stored conversation from a later page; the client keeps the first copy of each conversation.
    // Not yet stored means nobody has it yet: only those who see the whole channel get it, and no filter by owner keeps
    // it. Nor "Có SĐT": its phone is taken when it is stored.
    let items = match before {
        None if unfiltered => {
            match read_merge::merge_conversations(&state.pg, &state.pending, &vis.whole(&scope), page.items).await {
                Ok(items) => items,
                Err(e) => return db_error("conversations.read_merge", e),
            }
        }
        _ => page.items,
    };
    HttpResponse::Ok().json(Page {
        items,
        next_cursor: page.next_cursor,
    })
}

#[get("/conversations/{id}/messages")]
async fn messages(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<HistoryQuery>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let before = match q.before.as_deref() {
        None | Some("") => None,
        Some(raw) => match MessageCursor::decode(raw) {
            Some(c) => Some(c),
            None => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid cursor" })),
        },
    };
    let limit = q.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let id = path.into_inner();

    // Negative id = provisional conversation; empty once committed (the client switches to the real one).
    // The route guard cannot look it up (it is not stored): as in the list, not yet stored means nobody has it yet,
    // so only those who see the whole channel get its messages (Chia hội thoại).
    if id < 0 {
        let vis = match state.visibility(&me.0).await {
            Ok(v) => v,
            Err(e) => return db_error("messages.visibility", e),
        };
        return match read_merge::pending_for_conversation(&state.pg, &state.pending, &vis.whole(&scope), id).await {
            Ok(items) => HttpResponse::Ok().json(Page {
                items,
                next_cursor: None,
            }),
            Err(e) => db_error("messages.read_merge", e),
        };
    }

    let page = match common::timing::pg(list_messages(&state.pg, &scope, id, before, limit)).await {
        Ok(Some(page)) => page,
        Ok(None) => return not_found(),
        Err(e) => return db_error("messages.list", e),
    };
    // Pending messages are the newest, so they belong to the first page only.
    let items = match before {
        None => match read_merge::pending_for_conversation(&state.pg, &state.pending, &scope, id).await {
            Ok(pending) => read_merge::merge_page(page.items, pending),
            Err(e) => return db_error("messages.read_merge", e),
        },
        Some(_) => page.items,
    };
    HttpResponse::Ok().json(Page {
        items,
        next_cursor: page.next_cursor,
    })
}

/// Stored messages with images, videos, files or links, newest first. A pending one is announced again once stored.
#[derive(Deserialize)]
struct SearchInQuery {
    channels: Option<String>,
    q: Option<String>,
}

/// "Tìm tin nhắn": the messages of one conversation that hold the text, newest first (at most 50).
#[get("/conversations/{id}/search")]
async fn search_in(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<SearchInQuery>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let text = q.q.as_deref().unwrap_or("");
    if text.chars().count() > MAX_SEARCH_CHARS {
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "search text too long" }));
    }
    match common::timing::pg(database::search::search_conversation(
        &state.pg,
        &scope,
        path.into_inner(),
        text,
    ))
    .await
    {
        Ok(Some(items)) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Ok(None) => not_found(),
        Err(e) => db_error("conversations.search_in", e),
    }
}

#[get("/conversations/{id}/shared")]
async fn shared(state: web::Data<AppState>, me: Me, path: web::Path<i64>, q: web::Query<HistoryQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let before = match q.before.as_deref() {
        None | Some("") => None,
        Some(raw) => match MessageCursor::decode(raw) {
            Some(c) => Some(c),
            None => return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid cursor" })),
        },
    };
    let limit = q.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    match common::timing::pg(list_shared(&state.pg, &scope, path.into_inner(), before, limit)).await {
        Ok(Some(page)) => HttpResponse::Ok().json(Page {
            items: page.items,
            next_cursor: page.next_cursor,
        }),
        Ok(None) => not_found(),
        Err(e) => db_error("messages.shared", e),
    }
}

#[post("/conversations/{id}/read")]
async fn read(state: web::Data<AppState>, me: Me, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match common::timing::pg(mark_read(&state.pg, &scope, path.into_inner())).await {
        Ok(Some(conv)) => HttpResponse::Ok().json(conv),
        Ok(None) => not_found(),
        Err(e) => db_error("conversations.read", e),
    }
}

pub(crate) fn forbidden(error: String) -> HttpResponse {
    HttpResponse::Forbidden().json(serde_json::json!({ "error": error }))
}

pub(crate) fn not_found() -> HttpResponse {
    HttpResponse::NotFound().json(serde_json::json!({ "error": "conversation not found in your scope" }))
}

/// [`db_error`], but a report cut by its time limit ([`database::report_tx`]) says so: 503, not retryable as is.
pub(crate) fn report_error(stage: &'static str, e: sqlx::Error) -> HttpResponse {
    if database::errors::is_timeout(&e) {
        tracing::warn!(stage, "report over its time limit");
        return HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "report too slow",
            "retryable": false,
            "message": "Báo cáo chạy quá lâu. Hãy chọn khoảng thời gian ngắn hơn hoặc ít page hơn."
        }));
    }
    db_error(stage, e)
}

pub(crate) fn db_error(stage: &'static str, e: sqlx::Error) -> HttpResponse {
    let transient = database::errors::is_transient(&e);
    tracing::error!(stage, error = %e, transient, "database error");
    let body = serde_json::json!({ "error": "database unavailable", "retryable": transient });
    if transient {
        HttpResponse::ServiceUnavailable().json(body)
    } else {
        HttpResponse::InternalServerError().json(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignees_are_read_from_a_comma_list() {
        assert_eq!(assignee_filter(None, 7), Ok(AssigneeFilter::default()));
        assert_eq!(assignee_filter(Some(" "), 7), Ok(AssigneeFilter::default()));
        assert_eq!(
            assignee_filter(Some("none, 5,me,team:2,5,"), 7),
            Ok(AssigneeFilter {
                unassigned: true,
                staff: vec![5, 7],
                teams: vec![2],
            })
        );
        assert_eq!(assignee_filter(Some("5,abc"), 7), Err(()));
        assert_eq!(assignee_filter(Some("team:x"), 7), Err(()));
        let many = vec!["1"; MAX_ASSIGNEES + 1].join(",");
        assert_eq!(assignee_filter(Some(&many), 7), Err(()));
    }
}
