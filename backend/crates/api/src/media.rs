//! Images (ADR-011).
//! `POST /conversations/{id}/media` (image bytes as the body): 201 `{id}`, used once in a reply's `attachmentIds`.
//!   404 conversation, 409 still provisional, 413 over 10 MB, 415 not JPEG/PNG/GIF/WebP, 503 retry.
//! `GET /media/{id}`: 200 the image, 404 unknown or not downloaded yet (retry), 410 could not be downloaded.

use actix_web::{HttpResponse, get, http::header, web};
use database::media::MediaState;
use media::MAX_IMAGE_BYTES;
use serde::Deserialize;

use crate::{
    conversations::{db_error, forbidden, not_found},
    replies::not_stored_yet,
    state::AppState,
};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::resource("/conversations/{id}/media")
            .app_data(web::PayloadConfig::new(MAX_IMAGE_BYTES))
            .route(web::post().to(upload)),
    )
    .service(download);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

async fn upload(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
    body: web::Bytes,
) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        return not_stored_yet();
    }
    let Some(content_type) = media::image_content_type(&body) else {
        return HttpResponse::UnsupportedMediaType()
            .json(serde_json::json!({ "error": "only JPEG, PNG, GIF and WebP images are accepted" }));
    };
    let channel_id =
        match common::timing::pg(database::read::conversation_key(&state.pg, &scope, conversation_id)).await {
            Ok(Some((channel_id, _))) => channel_id,
            Ok(None) => return not_found(),
            Err(e) => return db_error("media.upload", e),
        };

    // File first: a `stored` row must always have its file.
    let id = ulid::Ulid::generate().to_string();
    if let Err(e) = state.media.write(&id, &body).await {
        tracing::error!(stage = "media.write_failed", media_id = %id, error = %e);
        return HttpResponse::ServiceUnavailable()
            .json(serde_json::json!({ "error": "cannot store the image", "retryable": true }));
    }
    let inserted =
        database::media::insert_upload(&state.pg, &id, &channel_id, content_type, body.len() as i64);
    if let Err(e) = common::timing::pg(inserted).await {
        // Unless the INSERT did commit and only its answer was lost, nothing refers to the file.
        let _ = state.media.remove(&id).await;
        return db_error("media.upload", e);
    }
    tracing::info!(stage = "media.uploaded", media_id = %id, conversation_id, content_type, bytes = body.len());
    HttpResponse::Created().json(serde_json::json!({ "id": id }))
}

#[get("/media/{id}")]
async fn download(state: web::Data<AppState>, path: web::Path<String>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let id = path.into_inner();
    match common::timing::pg(database::media::find(&state.pg, &scope, &id)).await {
        Ok(Some(MediaState::Stored { content_type })) => match state.media.read(&id).await {
            Ok(bytes) => HttpResponse::Ok()
                .content_type(content_type)
                // The bytes of an id never change. `private`: customer data, not for shared caches.
                .insert_header((header::CACHE_CONTROL, "private, max-age=86400, immutable"))
                .insert_header((header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
                .body(bytes),
            Err(e) => {
                tracing::error!(stage = "media.read_failed", media_id = %id, error = %e, "stored image has no readable file");
                unavailable(HttpResponse::InternalServerError(), "image file is not readable")
            }
        },
        Ok(Some(MediaState::Failed)) => unavailable(HttpResponse::Gone(), "the image could not be downloaded"),
        Ok(Some(MediaState::Pending)) | Ok(None) => unavailable(HttpResponse::NotFound(), "image not available yet"),
        Err(e) => db_error("media.read", e),
    }
}

fn unavailable(mut response: actix_web::HttpResponseBuilder, error: &str) -> HttpResponse {
    response.insert_header((header::CACHE_CONTROL, "no-store")).json(serde_json::json!({ "error": error }))
}
