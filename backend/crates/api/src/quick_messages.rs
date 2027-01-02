//! Quick messages and their groups (settings, ADR-026). Like labels (ADR-023).
//! 400 invalid or an attachment that is not a quick message's, 404 unknown, 409 a name, a shortcut or a channel already in use.

use actix_web::{HttpResponse, delete, get, post, put, web};
use contracts::{AttachmentDto, QuickChildDto, QuickMessageInput};
use database::quick_messages::{self, QuickMessage};
use serde::Deserialize;

use crate::{
    conversations::{db_error, forbidden},
    replies::{bad_request, unusable_attachment},
    state::AppState,
};

/// Rows of one import.
const MAX_IMPORT: usize = 1000;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list)
        .service(create_group)
        .service(update_group)
        .service(delete_group)
        .service(create)
        .service(import)
        .service(copy)
        .service(update)
        .service(delete_messages);
}

#[get("/quick-message-groups")]
async fn list(state: web::Data<AppState>) -> HttpResponse {
    match common::timing::pg(quick_messages::groups(&state.pg)).await {
        Ok(items) => HttpResponse::Ok().json(serde_json::json!({ "items": items })),
        Err(e) => db_error("quick.list", e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewGroup {
    name: String,
}

#[post("/quick-message-groups")]
async fn create_group(state: web::Data<AppState>, body: web::Json<NewGroup>) -> HttpResponse {
    let name = match domain::label_name(&body.name) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    match common::timing::pg(quick_messages::create_group(&state.pg, name)).await {
        Ok(id) => HttpResponse::Created().json(serde_json::json!({ "id": id })),
        Err(e) => write_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupInput {
    name: String,
    channels: Vec<String>,
    /// Absent = not changed.
    #[serde(default, rename = "autoNumbers")]
    auto_numbers: Option<bool>,
}

#[put("/quick-message-groups/{id}")]
async fn update_group(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<GroupInput>) -> HttpResponse {
    let name = match domain::label_name(&body.name) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    let connected = state.channels.ids();
    if let Some(unknown) = body.channels.iter().find(|c| !connected.contains(c)) {
        return forbidden(format!("channel '{unknown}' is not allowed"));
    }
    done(
        common::timing::pg(quick_messages::update_group(
            &state.pg,
            path.into_inner(),
            name,
            &body.channels,
            body.auto_numbers,
        ))
        .await,
    )
}

#[delete("/quick-message-groups/{id}")]
async fn delete_group(state: web::Data<AppState>, path: web::Path<i64>) -> HttpResponse {
    done(common::timing::pg(quick_messages::delete_group(&state.pg, path.into_inner())).await)
}

#[post("/quick-message-groups/{id}/messages")]
async fn create(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<QuickMessageInput>) -> HttpResponse {
    store_new(&state, path.into_inner(), vec![body.into_inner()]).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    items: Vec<QuickMessageInput>,
}

/// From a spreadsheet: all rows or none.
#[post("/quick-message-groups/{id}/import")]
async fn import(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<Import>) -> HttpResponse {
    let Import { items } = body.into_inner();
    if items.is_empty() || items.len() > MAX_IMPORT {
        return bad_request(format!("an import has 1 to {MAX_IMPORT} messages"));
    }
    store_new(&state, path.into_inner(), items).await
}

async fn store_new(state: &AppState, group_id: i64, inputs: Vec<QuickMessageInput>) -> HttpResponse {
    let mut cleaned = Vec::with_capacity(inputs.len());
    for (row, input) in inputs.into_iter().enumerate() {
        match domain::clean_quick_message(input) {
            Ok(v) => cleaned.push(v),
            Err(e) => {
                return bad_request(if row == 0 {
                    e
                } else {
                    format!("message {}: {e}", row + 1)
                });
            }
        }
    }
    let mut messages = Vec::with_capacity(cleaned.len());
    for input in &cleaned {
        match described(state, input).await {
            Ok(m) => messages.push(m),
            Err(response) => return *response,
        }
    }
    match common::timing::pg(quick_messages::create(&state.pg, group_id, &messages)).await {
        Ok(Some(ids)) => HttpResponse::Created().json(serde_json::json!({ "id": ids[0], "ids": ids })),
        Ok(None) => unknown(),
        Err(e) => write_error(e),
    }
}

#[put("/quick-messages/{id}")]
async fn update(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<QuickMessageInput>) -> HttpResponse {
    let input = match domain::clean_quick_message(body.into_inner()) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    match described(&state, &input).await {
        Ok(m) => {
            edited(common::timing::pg(quick_messages::update(&state.pg, path.into_inner(), &m, input.version)).await)
        }
        Err(response) => *response,
    }
}

/// Looks up the attachments; `Err` is the answer to give.
async fn described<'a>(state: &AppState, input: &'a QuickMessageInput) -> Result<QuickMessage<'a>, Box<HttpResponse>> {
    let lookup = async |ids: &[String]| -> Result<Vec<AttachmentDto>, Box<HttpResponse>> {
        match common::timing::pg(database::media::quick_uploads(&state.pg, ids)).await {
            Ok(Some(v)) => Ok(v),
            Ok(None) => Err(Box::new(unusable_attachment())),
            Err(e) => Err(Box::new(db_error("quick.attachments", e))),
        }
    };
    let mut children = Vec::with_capacity(input.children.len());
    for child in &input.children {
        children.push(QuickChildDto {
            content: child.content.clone(),
            attachments: lookup(&child.attachment_ids).await?,
        });
    }
    Ok(QuickMessage {
        shortcut: input.shortcut.as_deref(),
        title: &input.title,
        background: &input.background,
        color: &input.color,
        category: input.category.as_deref(),
        position: input.position,
        content: &input.content,
        attachments: lookup(&input.attachment_ids).await?,
        children,
        enabled: input.enabled,
        text_first: input.text_first,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ids {
    ids: Vec<i64>,
}

/// Into this group.
#[post("/quick-message-groups/{id}/copy")]
async fn copy(state: web::Data<AppState>, path: web::Path<i64>, body: web::Json<Ids>) -> HttpResponse {
    match common::timing::pg(quick_messages::copy(&state.pg, &body.ids, path.into_inner())).await {
        Ok(Some(copied)) => HttpResponse::Ok().json(serde_json::json!({ "copied": copied })),
        Ok(None) => unknown(),
        Err(e) => write_error(e),
    }
}

#[post("/quick-messages/delete")]
async fn delete_messages(state: web::Data<AppState>, body: web::Json<Ids>) -> HttpResponse {
    match common::timing::pg(quick_messages::delete(&state.pg, &body.ids)).await {
        Ok(deleted) => HttpResponse::Ok().json(serde_json::json!({ "deleted": deleted })),
        Err(e) => write_error(e),
    }
}

fn done(result: Result<bool, sqlx::Error>) -> HttpResponse {
    match result {
        Ok(true) => HttpResponse::Ok().json(serde_json::json!({})),
        Ok(false) => unknown(),
        Err(e) => write_error(e),
    }
}

fn unknown() -> HttpResponse {
    HttpResponse::NotFound().json(serde_json::json!({ "error": "no such quick message or group" }))
}

fn edited(result: Result<quick_messages::Edit, sqlx::Error>) -> HttpResponse {
    match result {
        Ok(quick_messages::Edit::Saved) => HttpResponse::Ok().json(serde_json::json!({})),
        Ok(quick_messages::Edit::Missing) => unknown(),
        Ok(quick_messages::Edit::Stale) => HttpResponse::Conflict().json(serde_json::json!({
            "error": "stale",
            "message": "Người khác vừa sửa tin nhắn nhanh này. Danh sách đã được tải lại, hãy mở lại để sửa.",
        })),
        Err(e) => write_error(e),
    }
}

/// `conflict` tells the UI what is in use already.
fn write_error(e: sqlx::Error) -> HttpResponse {
    let conflict = match e.as_database_error().and_then(|d| d.constraint()) {
        Some("uq_quick_groups_name") => "name",
        Some("uq_quick_shortcut") => "shortcut",
        Some("uq_quick_group_channels") => "channel",
        _ => return db_error("quick.write", e),
    };
    HttpResponse::Conflict()
        .json(serde_json::json!({ "error": format!("this {conflict} is already in use"), "conflict": conflict }))
}
