//! Images (ADR-011) and files (ADR-013).
//! `POST /conversations/{id}/media` (the bytes as the body): 201 `{id}`, used once in a reply's `attachmentIds`.
//!   An image by default; `?type=file&name=...` for a file.
//!   404 conversation, 409 still provisional, 413 too large (image 10 MB, file 5 MB), 415 not JPEG/PNG/GIF/WebP, or
//!   not PDF/DOC/DOCX/CSV, 503 retry.
//! `POST /quick-messages/media`: the same, for quick messages (ADR-026); usable in every channel, never sent itself.
//! `POST /conversations/{id}/media/copy?from=`: 201 `{id}`, a copy of a quick message's picture or file for one reply.
//!   404 unknown conversation or picture, 409 still provisional.
//! `GET /media/{id}` (or HEAD): 200 the bytes, 206 or 416 for one `Range` (players need it to seek), 404 unknown or not downloaded yet (retry), 410 could not be downloaded.

use std::{io::SeekFrom, str::FromStr};

use actix_web::{
    HttpRequest, HttpResponse,
    body::SizedStream,
    http::header::{self, Charset, ContentDisposition, DispositionParam, DispositionType, ExtendedValue},
    post, web,
};
use contracts::AttachmentKind;
use database::media::{MediaState, QUICK_CHANNEL};
use media::{MAX_IMAGE_BYTES, MAX_OUTBOUND_FILE_BYTES};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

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
    .service(
        web::resource("/quick-messages/media")
            .app_data(web::PayloadConfig::new(MAX_IMAGE_BYTES))
            .route(web::post().to(quick_upload)),
    )
    .service(copy_quick)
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
    let (content_type, file_name) = match accepted(&q, &body) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    let channel_id =
        match common::timing::pg(database::read::conversation_key(&state.pg, &scope, conversation_id)).await {
            Ok(Some((channel_id, _))) => channel_id,
            Ok(None) => return not_found(),
            Err(e) => return db_error("media.upload", e),
        };
    store(&state, &channel_id, content_type, file_name.as_deref(), &body).await
}

async fn quick_upload(state: web::Data<AppState>, q: web::Query<UploadQuery>, body: web::Bytes) -> HttpResponse {
    match accepted(&q, &body) {
        Ok((content_type, file_name)) => store(&state, QUICK_CHANNEL, content_type, file_name.as_deref(), &body).await,
        Err(response) => *response,
    }
}

/// Type and name, or why it is refused.
fn accepted(q: &UploadQuery, body: &[u8]) -> Result<(&'static str, Option<String>), Box<HttpResponse>> {
    if !matches!(q.kind, AttachmentKind::Image | AttachmentKind::File) {
        return Err(Box::new(HttpResponse::BadRequest().json(serde_json::json!({ "error": "only images and files can be uploaded" }))));
    }
    let file_name = (q.kind == AttachmentKind::File).then(|| domain::clean_file_name(&q.name));
    let (content_type, accepted) = match &file_name {
        None => (media::image_content_type(body), "JPEG, PNG, GIF and WebP images"),
        Some(_) if body.len() > MAX_OUTBOUND_FILE_BYTES => {
            return Err(Box::new(HttpResponse::PayloadTooLarge().json(serde_json::json!({ "error": "file larger than 5 MB" }))));
        }
        Some(name) => (media::document_type(name, body), "PDF, DOC, DOCX and CSV files"),
    };
    match content_type {
        Some(t) => Ok((t, file_name)),
        None => Err(Box::new(HttpResponse::UnsupportedMediaType().json(serde_json::json!({ "error": format!("only {accepted} are accepted") })))),
    }
}

async fn store(state: &AppState, channel_id: &str, content_type: &str, file_name: Option<&str>, body: &[u8]) -> HttpResponse {
    // File first: a `stored` row must always have its file.
    let id = ulid::Ulid::generate().to_string();
    if let Err(e) = state.media.write(&id, body).await {
        tracing::error!(stage = "media.write_failed", media_id = %id, error = %e);
        return HttpResponse::ServiceUnavailable()
            .json(serde_json::json!({ "error": "cannot store the upload", "retryable": true }));
    }
    let inserted = database::media::insert_upload(&state.pg, &id, channel_id, content_type, body.len() as i64, file_name);
    if let Err(e) = common::timing::pg(inserted).await {
        // Unless the INSERT did commit and only its answer was lost, nothing refers to the file.
        let _ = state.media.remove(&id).await;
        return db_error("media.upload", e);
    }
    tracing::info!(stage = "media.uploaded", media_id = %id, channel_id, content_type, bytes = body.len());
    HttpResponse::Created().json(serde_json::json!({ "id": id }))
}

#[derive(Deserialize)]
struct CopyQuery {
    channels: Option<String>,
    from: String,
}

/// The client asks once per picture and keeps the id, like an upload: a retry makes no second copy.
#[post("/conversations/{id}/media/copy")]
async fn copy_quick(state: web::Data<AppState>, path: web::Path<i64>, q: web::Query<CopyQuery>) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        return not_stored_yet();
    }
    let channel_id =
        match common::timing::pg(database::read::conversation_key(&state.pg, &scope, conversation_id)).await {
            Ok(Some((channel_id, _))) => channel_id,
            Ok(None) => return not_found(),
            Err(e) => return db_error("media.copy", e),
        };
    let source = match common::timing::pg(database::media::quick_source(&state.pg, &q.from)).await {
        Ok(Some(s)) => s,
        Ok(None) => return HttpResponse::NotFound().json(serde_json::json!({ "error": "no such picture or file of a quick message" })),
        Err(e) => return db_error("media.copy", e),
    };
    let body = match state.media.read(&q.from).await {
        Ok(b) => b,
        Err(e) => {
            tracing::error!(stage = "media.read_failed", media_id = %q.from, error = %e, "stored media has no readable file");
            return unavailable(HttpResponse::InternalServerError(), "the file is not readable");
        }
    };
    store(&state, &channel_id, &source.content_type, source.name.as_deref(), &body).await
}

#[actix_web::route("/media/{id}", method = "GET", method = "HEAD")]
async fn download(
    req: HttpRequest,
    state: web::Data<AppState>,
    path: web::Path<String>,
    q: web::Query<ScopeQuery>,
) -> HttpResponse {
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let id = path.into_inner();
    match common::timing::pg(database::media::find(&state.pg, &scope, &id)).await {
        Ok(Some(MediaState::Stored { content_type, file_name })) => match state.media.open(&id).await {
            Ok((mut file, size)) => {
                let range = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
                let (mut response, length) = match wanted(range, size) {
                    Wanted::All => (HttpResponse::Ok(), size),
                    Wanted::Part(first, last) => {
                        if let Err(e) = file.seek(SeekFrom::Start(first)).await {
                            tracing::error!(stage = "media.read_failed", media_id = %id, error = %e);
                            return unavailable(HttpResponse::InternalServerError(), "the file is not readable");
                        }
                        let mut response = HttpResponse::PartialContent();
                        response.insert_header((header::CONTENT_RANGE, format!("bytes {first}-{last}/{size}")));
                        (response, last - first + 1)
                    }
                    Wanted::Nothing => {
                        return HttpResponse::RangeNotSatisfiable()
                            .insert_header((header::CONTENT_RANGE, format!("bytes */{size}")))
                            .finish();
                    }
                };
                // The bytes of an id never change. `private`: customer data, not for shared caches.
                response
                    .insert_header((header::CACHE_CONTROL, "private, max-age=86400, immutable"))
                    .insert_header((header::ACCEPT_RANGES, "bytes"))
                    .insert_header((header::X_CONTENT_TYPE_OPTIONS, "nosniff"));
                match file_name {
                    None => response.content_type(content_type),
                    // A customer's file can be anything, HTML with scripts too: saved, never opened on our origin.
                    Some(name) => response.content_type("application/octet-stream").insert_header(save_as(name)),
                };
                response.body(SizedStream::new(length, chunks(file.take(length))))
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

#[derive(Debug, PartialEq)]
enum Wanted {
    All,
    /// First and last byte.
    Part(u64, u64),
    Nothing,
}

/// A range we do not understand, or several at once, gets everything, as HTTP allows.
fn wanted(range: Option<&str>, size: u64) -> Wanted {
    match range.map(header::Range::from_str) {
        Some(Ok(header::Range::Bytes(specs))) if specs.len() == 1 => {
            specs[0].to_satisfiable_range(size).map_or(Wanted::Nothing, |(first, last)| Wanted::Part(first, last))
        }
        _ => Wanted::All,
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

fn chunks(file: tokio::io::Take<tokio::fs::File>) -> impl futures::Stream<Item = std::io::Result<web::Bytes>> {
    futures::stream::try_unfold(file, |mut file| async move {
        let mut chunk = web::BytesMut::with_capacity(CHUNK_BYTES);
        let read = file.read_buf(&mut chunk).await?;
        Ok((read > 0).then(|| (chunk.freeze(), file)))
    })
}

fn unavailable(mut response: actix_web::HttpResponseBuilder, error: &str) -> HttpResponse {
    response.insert_header((header::CACHE_CONTROL, "no-store")).json(serde_json::json!({ "error": error }))
}

#[cfg(test)]
mod tests {
    use super::{Wanted::*, wanted};

    #[test]
    fn one_range_is_served_within_the_file() {
        assert_eq!(wanted(None, 10), All);
        assert_eq!(wanted(Some("bytes=0-"), 10), Part(0, 9));
        assert_eq!(wanted(Some("bytes=2-4"), 10), Part(2, 4));
        assert_eq!(wanted(Some("bytes=8-99"), 10), Part(8, 9));
        assert_eq!(wanted(Some("bytes=-3"), 10), Part(7, 9));
        for nothing in ["bytes=10-", "bytes=99-100", "bytes=-0"] {
            assert_eq!(wanted(Some(nothing), 10), Nothing, "{nothing}");
        }
        assert_eq!(wanted(Some("bytes=0-"), 0), Nothing);
        for ignored in ["bytes=0-1,4-5", "bytes=x", "pages=1-2", ""] {
            assert_eq!(wanted(Some(ignored), 10), All, "{ignored}");
        }
    }
}
