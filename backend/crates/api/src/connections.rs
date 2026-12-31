//! Cài đặt > Danh sách pages (ADR-030): a director sees whether each page works, connects a Zalo OA with Zalo's own
//! consent page, connects a page again when Zalo no longer takes its token (Cần kết nối lại), and disconnects one.
//! Directors only: a page's token reaches every conversation of the page.
//!
//! - `GET /connections`: the pages, with their status; and whether connecting a Zalo OA is set up.
//! - `DELETE /connections/{id}`: disconnects a connected page. Its token is deleted, its conversations stay. 404 none.
//! - `POST /connections/zalo_oa/start` `{"channel"?}`: the address of Zalo's consent page, with a PKCE challenge and
//!   a `state` kept 10 minutes (a Zalo code lives that long). `channel`: connecting that page again.
//! - `POST /connections/zalo_oa/finish` `{"state","code","oaId"}`: what Zalo sent the browser back with (to the web's
//!   /settings/pages/zalo, a page of the same site, so the session cookie goes with this request). The code is
//!   changed for tokens, the OA's name read, the tokens sealed with CHANNEL_SECRET_KEY and stored. 400 an unknown or
//!   expired `state`, or another OA than the page connected again; 502 Zalo refused or did not answer.
//!
//! The consent page sends the browser back to `<the web's origin>/settings/pages/zalo`: that address must be the
//! callback URL of the Zalo app (Zalo for Developers > the app > Official Account > Callback URL).

use std::time::Duration;

use actix_web::{HttpRequest, HttpResponse, delete, get, post, web};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use common::PageCredentials;
use database::{
    pages::{self, Attempt, Connect, ConnectPage},
    staff::Role,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{auth::Me, conversations::db_error, state::AppState};

/// How long a consent page may stay open: the life of a Zalo authorization code.
const ATTEMPT_LASTS: Duration = Duration::from_secs(10 * 60);
/// Where the consent page sends the browser back to, on the web's own origin.
pub const ZALO_CALLBACK_PATH: &str = "/settings/pages/zalo";

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list)
        .service(disconnect)
        .service(zalo_start)
        .service(zalo_finish);
}

fn directors_only(me: &Me) -> Option<HttpResponse> {
    (me.0.role != Role::Director).then(|| {
        HttpResponse::Forbidden().json(json!({
            "error": "director only",
            "message": "Chỉ Giám đốc được kết nối, kết nối lại hay ngắt kết nối page.",
        }))
    })
}

fn invalid(message: &str) -> HttpResponse {
    HttpResponse::BadRequest().json(json!({ "error": "invalid", "message": message }))
}

/// Set up wrong on the server: trying again does not help (not 409 or 5xx, which the web tries again).
fn not_set_up(message: &str) -> HttpResponse {
    HttpResponse::UnprocessableEntity().json(json!({ "error": "not set up", "message": message }))
}

fn zalo_failed(message: String) -> HttpResponse {
    HttpResponse::BadGateway().json(json!({ "error": "zalo", "message": message }))
}

#[get("/connections")]
async fn list(state: web::Data<AppState>, me: Me) -> HttpResponse {
    if let Some(refused) = directors_only(&me) {
        return refused;
    }
    match pages::for_directors(&state.pg, &state.cfg.mock_channels).await {
        Ok(pages) => HttpResponse::Ok().json(json!({
            "pages": pages,
            "zalo": {
                // Connecting needs the app (to change the code) and the key that seals tokens.
                "canConnect": state.cfg.zalo_app.is_some() && state.cfg.channel_secret_key.is_some(),
                // Without it Zalo's events are refused: nothing comes in.
                "webhook": state.cfg.zalo_webhook.is_some(),
                "callbackPath": ZALO_CALLBACK_PATH,
            },
        })),
        Err(e) => db_error("connections.list", e),
    }
}

#[delete("/connections/{id}")]
async fn disconnect(state: web::Data<AppState>, me: Me, id: web::Path<String>) -> HttpResponse {
    if let Some(refused) = directors_only(&me) {
        return refused;
    }
    match pages::disconnect(&state.pg, &id).await {
        Ok(true) => {
            tracing::info!(stage = "connections.disconnected", channel = %id, by = me.0.id, "page disconnected");
            refresh(&state).await;
            HttpResponse::NoContent().finish()
        }
        Ok(false) => HttpResponse::NotFound().json(json!({
            "error": "not found",
            "message": "Không có page đang kết nối này (page thử nghiệm của cấu hình được bỏ ở MOCK_CHANNELS).",
        })),
        Err(e) => db_error("connections.disconnect", e),
    }
}

/// This API sees the change at once; the others within `channels::REFRESH_EVERY`.
async fn refresh(state: &AppState) {
    if let Err(e) = state.channels.refresh(&state.pg).await {
        tracing::warn!(stage = "connections.refresh", error = %e, "pages not read again; they will be shortly");
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartBody {
    channel: Option<String>,
}

/// 32 random bytes, URL-safe Base64 without padding: 43 characters, as Zalo asks of a PKCE verifier.
fn random_word() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// PKCE S256.
fn challenge_of(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The web's origin, from the request: the auth guard has already checked a POST's Origin is this site's.
fn web_origin(req: &HttpRequest) -> Option<String> {
    let origin = req.headers().get("origin")?.to_str().ok()?.trim_end_matches('/');
    let (scheme, rest) = origin.split_once("://")?;
    (matches!(scheme, "http" | "https") && !rest.is_empty() && !rest.contains('/')).then(|| origin.to_string())
}

#[post("/connections/zalo_oa/start")]
async fn zalo_start(state: web::Data<AppState>, me: Me, req: HttpRequest, body: web::Json<StartBody>) -> HttpResponse {
    if let Some(refused) = directors_only(&me) {
        return refused;
    }
    let Some(app) = &state.cfg.zalo_app else {
        return not_set_up("Máy chủ chưa đặt ZALO_APP_ID và ZALO_APP_SECRET của ứng dụng Zalo.");
    };
    if state.cfg.channel_secret_key.is_none() {
        return not_set_up("Máy chủ chưa đặt CHANNEL_SECRET_KEY: không có khóa để cất mã truy cập của page.");
    }
    let Some(origin) = web_origin(&req) else {
        return invalid("Thiếu Origin: hãy kết nối từ trang web của MTMPage.");
    };
    let channel = body.channel.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if let Some(c) = channel {
        match pages::for_directors(&state.pg, &state.cfg.mock_channels).await {
            Ok(all) if all.iter().any(|p| p.id == c && p.platform == "zalo_oa") => {}
            Ok(_) => return invalid("Không có page Zalo OA này."),
            Err(e) => return db_error("connections.start", e),
        }
    }
    let (verifier, attempt_state) = (random_word(), random_word());
    let attempt = Attempt {
        state: &attempt_state,
        platform: "zalo_oa",
        staff_id: me.0.id,
        verifier: &verifier,
        channel_id: channel,
        lasts: ATTEMPT_LASTS,
    };
    if let Err(e) = pages::start_attempt(&state.pg, &attempt).await {
        return db_error("connections.start", e);
    }
    let redirect = format!("{origin}{ZALO_CALLBACK_PATH}");
    let challenge = challenge_of(&verifier);
    let url = reqwest::Url::parse_with_params(
        &format!("{}/v4/oa/permission", state.cfg.zalo_oauth_url.trim_end_matches('/')),
        &[
            ("app_id", app.app_id.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("code_challenge", challenge.as_str()),
            ("state", attempt_state.as_str()),
        ],
    );
    match url {
        Ok(url) => HttpResponse::Ok().json(json!({ "url": url.as_str(), "redirectUri": redirect })),
        Err(_) => not_set_up("ZALO_OAUTH_URL không phải một địa chỉ."),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FinishBody {
    state: String,
    code: String,
    /// The OA Zalo says was chosen; the one the token is of is what counts.
    oa_id: Option<String>,
}

#[post("/connections/zalo_oa/finish")]
async fn zalo_finish(state: web::Data<AppState>, me: Me, body: web::Json<FinishBody>) -> HttpResponse {
    if let Some(refused) = directors_only(&me) {
        return refused;
    }
    let (Some(app), Some(key)) = (&state.cfg.zalo_app, &state.cfg.channel_secret_key) else {
        return not_set_up("Máy chủ chưa đặt ZALO_APP_ID, ZALO_APP_SECRET và CHANNEL_SECRET_KEY.");
    };
    let attempt = match pages::take_attempt(&state.pg, body.state.trim(), me.0.id, "zalo_oa").await {
        Ok(Some(a)) => a,
        Ok(None) => {
            return invalid("Lượt kết nối này đã hết hạn hoặc đã dùng rồi. Hãy bấm kết nối lại từ Danh sách pages.");
        }
        Err(e) => return db_error("connections.finish", e),
    };
    let code = body.code.trim();
    if code.is_empty() || code.len() > 4096 {
        return invalid("Zalo không gửi mã cấp quyền.");
    }
    let http = match reqwest::Client::builder().timeout(Duration::from_secs(15)).build() {
        Ok(h) => h,
        Err(e) => {
            tracing::error!(stage = "connections.http", error = %e, "cannot build an HTTP client");
            return zalo_failed("Không gọi được Zalo.".into());
        }
    };
    let tokens = match exchange(&http, &state.cfg.zalo_oauth_url, app, code, &attempt.verifier).await {
        Ok(t) => t,
        Err(message) => {
            tracing::warn!(stage = "connections.zalo.exchange", by = me.0.id, error = %message, "code not exchanged");
            return zalo_failed(message);
        }
    };
    let oa = match oa_info(&http, &state.cfg.zalo_api_url, &tokens.access_token).await {
        Ok(oa) => oa,
        Err(message) => {
            // The tokens work for an OA, but which one is not known for sure: nothing stored.
            tracing::warn!(stage = "connections.zalo.oa", by = me.0.id, error = %message, "OA not read");
            return zalo_failed(message);
        }
    };
    if body.oa_id.as_deref().is_some_and(|said| said != oa.id) {
        tracing::warn!(stage = "connections.zalo.oa", said = ?body.oa_id, token_of = %oa.id, "the token's OA is used");
    }
    // Connecting a page again: the same OA only, or its conversations would mix with another's.
    let channel = match &attempt.channel_id {
        Some(c) => match pages::external_id_of(&state.pg, c).await {
            Ok(Some(Some(had))) if had != oa.id => {
                return invalid(&format!(
                    "Bạn đã cấp quyền cho OA {} ({}), không phải OA của page này ({had}). Hãy kết nối lại và chọn đúng OA.",
                    oa.name, oa.id
                ));
            }
            Ok(Some(Some(_))) | Ok(None) => c.clone(),
            // A page of the configuration: no OA id yet.
            Ok(Some(None)) => {
                if let Some(refused) = configured_oa_differs(&state, &http, c, &oa).await {
                    return refused;
                }
                c.clone()
            }
            Err(e) => return db_error("connections.finish", e),
        },
        None => match pages::channel_of(&state.pg, "zalo_oa", &oa.id).await {
            Ok(Some(c)) => c,
            Ok(None) => format!("zalo-{}", clean(&oa.id)),
            Err(e) => return db_error("connections.finish", e),
        },
    };
    let credentials = PageCredentials {
        access_token: tokens.access_token,
        refresh_token: Some(tokens.refresh_token),
    };
    let sealed = match credentials.seal(key, &channel) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(stage = "connections.seal", error = %e, "credentials not sealed");
            return HttpResponse::InternalServerError()
                .json(json!({ "error": "seal", "message": "Không cất được mã truy cập." }));
        }
    };
    let page = ConnectPage {
        channel_id: &channel,
        platform: "zalo_oa",
        external_id: &oa.id,
        name: Some(&oa.name).filter(|n| !n.is_empty()).map(String::as_str),
        avatar_url: oa.avatar.as_deref(),
        credentials: &sealed,
        // Renewed by the worker right away, which also tells when the access token expires.
        renewable: true,
    };
    match pages::connect(&state.pg, &page).await {
        Ok(Connect::Done) => {
            tracing::info!(stage = "connections.connected", channel = %channel, oa = %oa.id, by = me.0.id,
                again = attempt.channel_id.is_some(), "Zalo OA connected");
            refresh(&state).await;
            HttpResponse::Ok().json(json!({ "id": channel, "name": oa.name }))
        }
        Ok(Connect::TakenBy(other)) => invalid(&format!(
            "OA {} đã được kết nối thành page '{other}'. Hãy kết nối lại page đó.",
            oa.id
        )),
        Err(e) => db_error("connections.finish", e),
    }
}

/// A channel id is letters, digits, '.', '-', '_' (see page_cli): a Zalo OA id is digits.
/// A page of the configuration connected again has no OA id to compare with. Its OA is the one of its token in
/// ZALO_ACCESS_TOKENS, if Zalo still tells; without one, any OA only while the page has no conversation, or the
/// customers of two OAs would mix and the old ones' replies would go out with the new OA's token.
async fn configured_oa_differs(
    state: &AppState,
    http: &reqwest::Client,
    channel: &str,
    oa: &Oa,
) -> Option<HttpResponse> {
    if let Some(token) = state.cfg.zalo_tokens.get(channel) {
        match oa_info(http, &state.cfg.zalo_api_url, token).await {
            Ok(had) if had.id == oa.id => return None,
            Ok(had) => {
                return Some(invalid(&format!(
                    "Bạn đã cấp quyền cho OA {} ({}), không phải OA của page này ({} - {}). Hãy kết nối lại và chọn đúng OA.",
                    oa.name, oa.id, had.name, had.id
                )));
            }
            // An old token Zalo no longer takes says nothing of its OA: decided by the conversations below.
            Err(message) => {
                tracing::info!(stage = "connections.zalo.configured", channel, error = %message, "OA of the configured token not read");
            }
        }
    }
    match pages::has_conversations(&state.pg, channel).await {
        Ok(false) => None,
        Ok(true) => Some(invalid(&format!(
            "Page {channel} đã có hội thoại nhưng chưa biết là của OA nào, nên không gắn được với OA {} ({}). \
             Hãy bấm \"Thêm kết nối\" để kết nối OA này thành một page mới.",
            oa.name, oa.id
        ))),
        Err(e) => Some(db_error("connections.finish", e)),
    }
}

fn clean(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
        .take(90)
        .collect()
}

struct Tokens {
    access_token: String,
    refresh_token: String,
}

/// Zalo's answers carry a field as a string or as a number.
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// `POST /v4/oa/access_token`, grant_type=authorization_code, with the PKCE verifier. Err: what to tell the director.
async fn exchange(
    http: &reqwest::Client,
    oauth_url: &str,
    app: &common::ZaloApp,
    code: &str,
    verifier: &str,
) -> Result<Tokens, String> {
    let form = [
        ("app_id", app.app_id.as_str()),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", verifier),
    ];
    let answer = http
        .post(format!("{}/v4/oa/access_token", oauth_url.trim_end_matches('/')))
        .header("secret_key", &app.app_secret)
        .form(&form)
        .send()
        .await
        .map_err(|_| "Zalo không trả lời khi đổi mã cấp quyền. Hãy kết nối lại.".to_string())?;
    let body: Value = answer
        .json()
        .await
        .map_err(|_| "Không đọc được trả lời của Zalo. Hãy kết nối lại.".to_string())?;
    tokens_of(&body)
}

fn tokens_of(body: &Value) -> Result<Tokens, String> {
    if let Some(code) = body["error"].as_i64().filter(|c| *c != 0) {
        let name = body["error_name"]
            .as_str()
            .or(body["message"].as_str())
            .unwrap_or_default();
        return Err(format!("Zalo từ chối mã cấp quyền: {name} ({code}). Hãy kết nối lại."));
    }
    match (text(&body["access_token"]), text(&body["refresh_token"])) {
        (Some(access_token), Some(refresh_token)) => Ok(Tokens {
            access_token,
            refresh_token,
        }),
        _ => Err("Zalo không trả về mã truy cập. Hãy kết nối lại.".into()),
    }
}

struct Oa {
    id: String,
    name: String,
    avatar: Option<String>,
}

/// `GET /v2.0/oa/getoa`: which OA the token is of, its name and picture.
async fn oa_info(http: &reqwest::Client, api_url: &str, token: &str) -> Result<Oa, String> {
    let answer = http
        .get(format!("{}/v2.0/oa/getoa", api_url.trim_end_matches('/')))
        .header("access_token", token)
        .send()
        .await
        .map_err(|_| "Zalo không trả lời khi đọc thông tin OA. Hãy kết nối lại.".to_string())?;
    let body: Value = answer
        .json()
        .await
        .map_err(|_| "Không đọc được thông tin OA từ Zalo. Hãy kết nối lại.".to_string())?;
    oa_of(&body)
}

fn oa_of(body: &Value) -> Result<Oa, String> {
    if let Some(code) = body["error"].as_i64().filter(|c| *c != 0) {
        let message = body["message"].as_str().unwrap_or_default();
        return Err(format!("Zalo không cho đọc thông tin OA: {message} ({code})."));
    }
    let data = &body["data"];
    let Some(id) = text(&data["oa_id"]) else {
        return Err("Zalo không cho biết mã của OA.".into());
    };
    let name: String = text(&data["name"]).unwrap_or_default().chars().take(200).collect();
    let avatar = text(&data["avatar"]).filter(|a| a.starts_with("https://") || a.starts_with("http://"));
    Ok(Oa { id, name, avatar })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verifier_is_43_url_safe_characters() {
        let v = random_word();
        assert_eq!(v.len(), 43);
        assert!(v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_ne!(v, random_word());
        // RFC 7636, appendix B.
        assert_eq!(
            challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn zalo_answers_are_read_or_refused() {
        let ok = json!({ "access_token": "a", "refresh_token": "r", "expires_in": "90000" });
        assert!(tokens_of(&ok).is_ok());
        assert!(tokens_of(&json!({ "error": -14014, "error_name": "Invalid authorization code" })).is_err());
        assert!(
            tokens_of(&json!({ "access_token": "a" })).is_err(),
            "no refresh token: not stored"
        );

        let oa = oa_of(&json!({ "error": 0, "data": { "oa_id": 579745863508352884u64, "name": "Shop", "avatar": "https://a/b.png" } }))
            .unwrap();
        assert_eq!((oa.id.as_str(), oa.name.as_str()), ("579745863508352884", "Shop"));
        assert!(oa_of(&json!({ "error": -216, "message": "Access token is invalid" })).is_err());
        assert!(oa_of(&json!({ "error": 0, "data": {} })).is_err());
    }

    #[test]
    fn origins() {
        let req = |o: &str| {
            actix_web::test::TestRequest::default()
                .insert_header(("origin", o))
                .to_http_request()
        };
        assert_eq!(
            web_origin(&req("https://chat.example.vn")).as_deref(),
            Some("https://chat.example.vn")
        );
        assert_eq!(
            web_origin(&req("http://localhost:3000/")).as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(web_origin(&req("null")), None);
        assert_eq!(clean("579 745/8"), "5797458");
    }
}
