//! Images (ADR-011) and files (ADR-013).
//! `POST /conversations/{id}/media` (the bytes as the body): 201 `{id}`, used once in a reply's `attachmentIds`.
//!   An image by default; `?type=file&name=...` for a file.
//!   404 conversation, 409 still provisional, 413 too large (image 10 MB, file 5 MB), 415 not JPEG/PNG/GIF/WebP, or
//!   not PDF/DOC/DOCX/CSV, 503 retry.
//! `GET /media/{id}` (or HEAD): 200 the bytes, 404 unknown or not downloaded yet (retry), 410 could not be downloaded.

use actix_web::{
    HttpResponse,
    body::SizedStream,
    http::header::{self, Charset, ContentDisposition, DispositionParam, DispositionType, ExtendedValue},
    web,
};
use contracts::AttachmentKind;
use database::media::MediaState;
use media::{MAX_IMAGE_BYTES, MAX_OUTBOUND_FILE_BYTES};
use serde::Deserialize;
use tokio::io::AsyncReadExt;

use crate::{
    conversations::{db_error, forbidden, not_found},
    replies::not_stored_yet,
    state::AppState,
};

const CHUNK_BYTES: usize = 64 * 1024;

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

#[derive(Deserialize)]
struct UploadQuery {
    channels: Option<String>,
    #[serde(rename = "type", default)]
    kind: AttachmentKind,
    /// Files only.
    #[serde(default)]
    name: String,
}

async fn upload(
    state: web::Data<AppState>,
    path: web::Path<i64>,
    q: web::Query<UploadQuery>,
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
    if !matches!(q.kind, AttachmentKind::Image | AttachmentKind::File) {
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "only images and files can be uploaded" }));
    }
    let file_name = (q.kind == AttachmentKind::File).then(|| domain::clean_file_name(&q.name));
    let (content_type, accepted) = match &file_name {
        None => (media::image_content_type(&body), "JPEG, PNG, GIF and WebP images"),
        Some(_) if body.len() > MAX_OUTBOUND_FILE_BYTES => {
            return HttpResponse::PayloadTooLarge().json(serde_json::json!({ "error": "file larger than 5 MB" }));
        }
        Some(name) => (media::document_type(name, &body), "PDF, DOC, DOCX and CSV files"),
    };
    let Some(content_type) = content_type else {
        return HttpResponse::UnsupportedMediaType()
            .json(serde_json::json!({ "error": format!("only {accepted} are accepted") }));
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
            .json(serde_json::json!({ "error": "cannot store the upload", "retryable": true }));
    }
    let inserted = database::media::insert_upload(
        &state.pg,
        &id,
        &channel_id,
        content_type,
        body.len() as i64,
        file_name.as_deref(),
    );
    if let Err(e) = common::timing::pg(inserted).await {
        // Unless the INSERT did commit and only its answer was lost, nothing refers to the file.
        let _ = state.media.remove(&id).await;
        return db_error("media.upload", e);
    }
    tracing::info!(stage = "media.uploaded", media_id = %id, conversation_id, content_type, bytes = body.len());
    HttpResponse::Created().json(serde_json::json!({ "id": id }))
}

#[actix_web::route("/media/{id}", method = "GET", method = "HEAD")]
async fn download(state: web::Data<AppState>, path: web::Path<String>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let id = path.into_inner();
    match common::timing::pg(database::media::find(&state.pg, &scope, &id)).await {
        Ok(Some(MediaState::Stored { content_type, file_name })) => match state.media.open(&id).await {
            Ok((file, size)) => {
                let mut response = HttpResponse::Ok();
                // The bytes of an id never change. `private`: customer data, not for shared caches.
                response
                    .insert_header((header::CACHE_CONTROL, "private, max-age=86400, immutable"))
                    .insert_header((header::X_CONTENT_TYPE_OPTIONS, "nosniff"));
                match file_name {
                    None => response.content_type(content_type),
                    // A customer's file can be anything, HTML with scripts too: saved, never opened on our origin.
                    Some(name) => response.content_type("application/octet-stream").insert_header(save_as(name)),
                };
                response.body(SizedStream::new(size, chunks(file)))
            }
            Err(e) => {
                tracing::error!(stage = "media.read_failed", media_id = %id, error = %e, "stored media has no readable file");
                unavailable(HttpResponse::InternalServerError(), "the file is not readable")
            }
        },
        Ok(Some(MediaState::Failed)) => unavailable(HttpResponse::Gone(), "the file could not be downloaded"),
        Ok(Some(MediaState::Pending)) | Ok(None) => unavailable(HttpResponse::NotFound(), "file not available yet"),
        Err(e) => db_error("media.read", e),
    }
}

fn save_as(name: String) -> ContentDisposition {
    ContentDisposition {
        disposition: DispositionType::Attachment,
        parameters: vec![DispositionParam::FilenameExt(ExtendedValue {
            charset: Charset::Ext("UTF-8".to_string()),
            language_tag: None,
            value: name.into_bytes(),
        })],
    }
}

fn chunks(file: tokio::fs::File) -> impl futures::Stream<Item = std::io::Result<web::Bytes>> {
    futures::stream::try_unfold(file, |mut file| async move {
        let mut chunk = web::BytesMut::with_capacity(CHUNK_BYTES);
        let read = file.read_buf(&mut chunk).await?;
        Ok((read > 0).then(|| (chunk.freeze(), file)))
    })
}

fn unavailable(mut response: actix_web::HttpResponseBuilder, error: &str) -> HttpResponse {
    response.insert_header((header::CACHE_CONTROL, "no-store")).json(serde_json::json!({ "error": error }))
}
