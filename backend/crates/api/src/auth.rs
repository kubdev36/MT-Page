//! Login (ADR-027). `POST /auth/login` sets an HttpOnly cookie, `POST /auth/logout` ends that session,
//! `GET /auth/me` says who is signed in. Every other route needs the cookie, except the webhooks
//! (called by the platforms), the health checks, login and logout: 401 without it.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use actix_web::{
    Error, FromRequest, HttpMessage, HttpRequest, HttpResponse,
    body::{EitherBody, MessageBody},
    cookie::{Cookie, SameSite, time},
    dev::{Payload, ServiceRequest, ServiceResponse},
    get,
    middleware::Next,
    post, web,
};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{
        SaltString,
        rand_core::{OsRng, RngCore},
    },
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use contracts::MeDto;
use database::staff::{self, Staff};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{conversations::db_error, state::AppState};

pub const COOKIE: &str = "mtm_session";
/// Wrong passwords counted over this window...
const FAILURE_WINDOW_MINUTES: i32 = 15;
/// ...before this username is refused for a while from this address (from anywhere when the address is not
/// known). Counted per address so that a stranger who knows a username cannot keep its owner out...
const MAX_FAILURES_PER_USER: i64 = 10;
/// ...or this address (it may try many usernames)...
const MAX_FAILURES_PER_IP: i64 = 50;
/// ...or this username from everywhere: guessing one password from many addresses.
const MAX_FAILURES_PER_USER_ANYWHERE: i64 = 100;

/// Too many wrong passwords to try this one. `ip_known`: the sender's address is known (see `client_ip_from`).
fn throttled(f: &staff::Failures, ip_known: bool) -> bool {
    if !ip_known {
        return f.by_user >= MAX_FAILURES_PER_USER;
    }
    f.by_user_and_ip >= MAX_FAILURES_PER_USER
        || f.by_ip >= MAX_FAILURES_PER_IP
        || f.by_user >= MAX_FAILURES_PER_USER_ANYWHERE
}
/// `last_seen_at` is written at most this often.
const TOUCH_EVERY: Duration = Duration::from_secs(60);
/// A session found in the database is trusted this long without asking again: one query less per request.
/// So a lock or a new password reaches this API instance up to this late (a logout here is at once).
const SESSION_CACHE_FOR: Duration = Duration::from_secs(5);
/// Beyond this many cached sessions the cache starts over: it only saves queries.
const SESSION_CACHE_MAX: usize = 10_000;
/// Characters, not bytes: a Vietnamese letter takes 2 or 3 bytes.
pub const MIN_PASSWORD: usize = 8;
pub const MAX_PASSWORD: usize = 128;
/// Logins checked at once. Each password check (Argon2) takes about 19 MB and some CPU: without a limit,
/// a flood of logins could use up the server's memory. It also bounds how far guesses sent in parallel can
/// run past the failure counts, which are read before the check and written after it.
const MAX_CHECKING: usize = 8;
/// A login waits this long for its turn, then is told the server is busy.
const WAIT_FOR_TURN: Duration = Duration::from_secs(3);

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(login).service(logout).service(current);
}

/// The person signed in, put there by [`guard`].
pub struct Me(pub Staff);

impl FromRequest for Me {
    type Error = Error;
    type Future = std::future::Ready<Result<Self, Error>>;

    fn from_request(req: &HttpRequest, _: &mut Payload) -> Self::Future {
        // Only reachable without one if a route was left out of `guard`.
        std::future::ready(
            req.extensions()
                .get::<Staff>()
                .cloned()
                .map(Me)
                .ok_or_else(|| actix_web::error::ErrorUnauthorized("not signed in")),
        )
    }
}

/// Sessions recently found in the database, by token hash.
#[derive(Default)]
pub struct SessionCache(Mutex<HashMap<Vec<u8>, Cached>>);

#[derive(Clone)]
struct Cached {
    staff: Staff,
    last_seen_at: chrono::DateTime<chrono::Utc>,
    at: Instant,
}

impl SessionCache {
    fn get(&self, hash: &[u8]) -> Option<Cached> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(hash).filter(|c| c.at.elapsed() < SESSION_CACHE_FOR).cloned()
    }

    fn put(&self, hash: Vec<u8>, cached: Cached) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= SESSION_CACHE_MAX {
            map.clear();
        }
        map.insert(hash, cached);
    }

    fn forget(&self, hash: &[u8]) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(hash);
    }
}

/// Logout too: with a session that ran out it must still take the cookie away.
fn is_public(path: &str) -> bool {
    path.starts_with("/webhooks/") || path.starts_with("/health/") || path == "/auth/login" || path == "/auth/logout"
}

/// Middleware on every route.
pub async fn guard(
    req: ServiceRequest,
    next: Next<impl MessageBody>,
) -> Result<ServiceResponse<EitherBody<impl MessageBody>>, Error> {
    // The path the router matches: decoded, all but %2F, %25 and %2B. Read as sent (`req.path()`), `/%63onversations/1`
    // would not look like a conversation here yet reach its handler, skipping every check below.
    let path = req.match_info().as_str().to_owned();
    if !path.starts_with("/webhooks/") && !same_origin(req.request()) {
        let refused = HttpResponse::Forbidden().json(serde_json::json!({ "error": "origin not allowed" }));
        return Ok(req.into_response(refused).map_into_right_body());
    }
    if is_public(&path) {
        return Ok(next.call(req).await?.map_into_left_body());
    }
    let Some(hash) = req.cookie(COOKIE).map(|c| token_hash(c.value())) else {
        return Ok(req.into_response(unauthorized()).map_into_right_body());
    };
    let Some(state) = req.app_data::<web::Data<AppState>>().cloned() else {
        return Ok(req
            .into_response(HttpResponse::InternalServerError().finish())
            .map_into_right_body());
    };
    let mut session = match state.sessions.get(&hash) {
        Some(c) => c,
        None => match common::timing::pg(staff::session(&state.pg, &hash)).await {
            Ok(Some(s)) => {
                let cached = Cached {
                    staff: s.staff,
                    last_seen_at: s.last_seen_at,
                    at: Instant::now(),
                };
                state.sessions.put(hash.clone(), cached.clone());
                cached
            }
            Ok(None) => return Ok(req.into_response(unauthorized()).map_into_right_body()),
            Err(e) => {
                return Ok(req.into_response(db_error("auth.session", e)).map_into_right_body());
            }
        },
    };
    let now = chrono::Utc::now();
    if now - session.last_seen_at > chrono::Duration::from_std(TOUCH_EVERY).unwrap_or_default() {
        // Once per minute, not once per request until the cache entry runs out.
        session.last_seen_at = now;
        state.sessions.put(hash.clone(), session.clone());
        let pg = state.pg.clone();
        let id = session.staff.id;
        // Not awaited: the request does not wait for this write, and a lost one only shortens the session.
        actix_web::rt::spawn(async move {
            if let Err(e) = staff::touch(&pg, &hash, id).await {
                tracing::warn!(stage = "auth.touch", error = %e, "cannot keep the session alive");
            }
        });
    }
    match required_right(req.method().as_str(), &path) {
        Need::SignedIn => {}
        Need::Right(right) if session.staff.can(right) => {}
        Need::Right(right) => {
            let refused = HttpResponse::Forbidden().json(serde_json::json!({
                "error": "no right",
                "right": right,
                "message": "Nhóm quyền của bạn không được làm việc này.",
            }));
            return Ok(req.into_response(refused).map_into_right_body());
        }
        Need::Unknown => {
            tracing::error!(
                stage = "auth.rights",
                method = %req.method(),
                path = %path,
                "a write route has no rule in required_right; refused"
            );
            let refused = HttpResponse::Forbidden().json(serde_json::json!({
                "error": "no rule",
                "message": "Thao tác này chưa được khai báo quyền.",
            }));
            return Ok(req.into_response(refused).map_into_right_body());
        }
    }
    // Chia hội thoại: a conversation someone does not see is, for them, not there.
    if let Some(about) = about_in_path(&path) {
        if about == About::Unreadable {
            return Ok(req
                .into_response(crate::conversations::not_found())
                .map_into_right_body());
        }
        match hidden(&state, &session.staff, about).await {
            Ok(false) => {}
            Ok(true) => {
                return Ok(req
                    .into_response(crate::conversations::not_found())
                    .map_into_right_body());
            }
            Err(e) => return Ok(req.into_response(db_error("auth.visibility", e)).map_into_right_body()),
        }
    }
    req.extensions_mut().insert(session.staff);
    Ok(next.call(req).await?.map_into_left_body())
}

/// What a request needs before its handler runs.
#[derive(Debug, PartialEq, Eq)]
pub enum Need {
    /// Being signed in is enough: reading, or a write whose handler checks the rest itself.
    SignedIn,
    /// A right from Cài đặt > Nhân viên > Phân quyền.
    Right(&'static str),
    /// A write this table does not know. Refused, so that a new route without a rule is closed, not open.
    Unknown,
}

/// The right a request needs, from its method and path. Reading needs none. Every write route is listed here;
/// one that is not (a new route somebody forgot) is refused with 403 until it is.
pub fn required_right(method: &str, path: &str) -> Need {
    if matches!(method, "GET" | "HEAD" | "OPTIONS") {
        return Need::SignedIn;
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method, parts.as_slice()) {
        // Signing in and out are public; the guard never asks about them, but they are writes all the same.
        ("POST", ["auth", "login" | "logout"]) => Need::SignedIn,
        // Marking as read is part of looking at a conversation.
        ("POST", ["conversations", _, "read"]) => Need::SignedIn,
        // An upload is only stored; it is the reply or the note that uses it that needs the right.
        ("POST", ["conversations", _, "media"]) => Need::SignedIn,
        // Ghim hội thoại, Tắt thông báo: each person's own.
        ("PUT" | "DELETE", ["conversations", _, "pin" | "mute"]) => Need::SignedIn,
        // Chọn các pages cần quản lý: each person's own.
        ("PUT", ["pages", "selection"]) => Need::SignedIn,
        // Danh sách pages: the handlers let directors only, a role rather than a right.
        ("POST", ["connections", "zalo_oa", "start" | "finish"]) | ("DELETE", ["connections", _]) => Need::SignedIn,
        // The handlers decide: settings.assignment, conversation.assign, or one's own receiving and presence.
        ("POST", ["conversations", _, "assignment"])
        | ("PUT", ["assignment"])
        | ("PUT", ["assignment", "me", "receiving"])
        | ("POST", ["assignment", "presence" | "split"]) => Need::SignedIn,
        ("POST", ["conversations", _, "messages"])
        | ("POST", ["conversations", _, "media", "copy"])
        | ("POST", ["messages", _, "retry" | "confirm-sent" | "dismiss"]) => Need::Right("conversation.reply"),
        ("PUT" | "DELETE", ["conversations", _, "labels", _]) => Need::Right("conversation.labels"),
        ("POST", ["conversations", _, "notes"]) | ("DELETE", ["conversations", _, "notes", _]) => {
            Need::Right("conversation.notes")
        }
        ("PUT", ["conversations", _, "customer"]) => Need::Right("customer.edit"),
        // Lịch hẹn: anyone who sees the conversation, as in Vpage; the handlers check who may touch one.
        ("POST", ["conversations", _, "appointments"])
        | ("PUT", ["appointments", _])
        | ("POST", ["appointments", _, "done" | "cancel"]) => Need::SignedIn,
        ("POST", ["label-groups"])
        | ("PUT" | "DELETE", ["label-groups", _])
        | ("POST", ["label-groups", _, "copy" | "labels"])
        | ("POST", ["labels", "delete"])
        | ("PUT", ["labels", _]) => Need::Right("settings.labels"),
        ("POST", ["quick-message-groups"])
        | ("PUT" | "DELETE", ["quick-message-groups", _])
        | ("POST", ["quick-message-groups", _, "copy" | "import" | "messages"])
        | ("POST", ["quick-messages", "delete" | "media"])
        | ("PUT", ["quick-messages", _]) => Need::Right("settings.quick"),
        // staff_admin checks this too; here it is a second lock on the same door.
        ("POST", ["staff"])
        | ("PUT" | "DELETE", ["staff", _])
        | ("PUT", ["staff", _, "password"])
        | ("POST", ["permission-groups"])
        | ("PUT" | "DELETE", ["permission-groups", _])
        | ("PUT", ["permission-groups", _, "rights", _]) => Need::Right(database::permission_groups::STAFF_MANAGE),
        _ => Need::Unknown,
    }
}

/// What a request is about, when it names a stored conversation, message, appointment or file.
#[derive(Debug, PartialEq)]
enum About {
    Conversation(i64),
    Message(i64),
    /// Lịch hẹn: hidden with its conversation.
    Appointment(i64),
    /// A stored file: hidden with the conversation of its message or note.
    Media(String),
    /// An id that is not plain digits once decoded, e.g. `1%2B` or `%2D`: no client of ours writes one; refused for
    /// everyone rather than guessed at.
    Unreadable,
}

/// `/conversations/{id}/...`, `/messages/{id}/...`, `/appointments/{id}...` or `/media/{id}`, in the path as the
/// router reads it. What it leaves encoded (`%2F`, `%25`, `%2B`) is refused: an id is plain digits.
fn about_in_path(path: &str) -> Option<About> {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    // Only plain digits, with a minus for the provisional conversations (not yet stored, nothing to check).
    let id = |s: &str, about: fn(i64) -> About| {
        let digits = s.strip_prefix('-').unwrap_or(s);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Some(About::Unreadable);
        }
        s.parse().ok().filter(|id: &i64| *id > 0).map(about)
    };
    match parts.as_slice() {
        // Every route under these with a third part has the id second (`/conversations/search` has two parts).
        ["conversations", s, _, ..] => id(s, About::Conversation),
        ["messages", s, _, ..] => id(s, About::Message),
        // `/appointments/{id}` has two parts, like the lists `/appointments/waiting` and `/appointments/open`: a
        // part starting with a letter is a list.
        ["appointments", s, ..] if !s.starts_with(|c: char| c.is_ascii_alphabetic()) => id(s, About::Appointment),
        ["media", s] if s.contains('%') => Some(About::Unreadable),
        ["media", s] if !s.is_empty() => Some(About::Media(s.to_string())),
        _ => None,
    }
}

/// The conversation `about` names is not there for `staff`: on a page they are not given (Phân quyền page), or one
/// Chia hội thoại does not show them. Checked here for every route that names one, so a handler that forgets
/// `state.scope` still shows nothing of a page someone does not work on.
async fn hidden(state: &AppState, staff: &Staff, about: About) -> Result<bool, sqlx::Error> {
    let vis = state.visibility(staff).await?;
    // Every page and everything on them: no query. A page no longer connected is left to the handlers' scope.
    if vis.all && staff.pages.is_none() {
        return Ok(false);
    }
    let owner = match about {
        About::Conversation(id) => database::assignment::owner(&state.pg, id).await?,
        About::Message(id) => database::assignment::message_owner(&state.pg, id).await?,
        About::Appointment(id) => database::assignment::appointment_owner(&state.pg, id).await?,
        About::Media(id) => database::assignment::media_owner(&state.pg, &id).await?,
        About::Unreadable => return Ok(true),
    };
    Ok(match owner {
        Some((channel, assignee, team)) => {
            !state.allowed_pages(staff).contains(&channel) || !vis.sees(&channel, assignee, team)
        }
        // The handler says it is not there.
        None => false,
    })
}

/// For a socket that stays open: the account as it is now, `None` once its session has ended. `Err` = cannot tell now.
pub async fn still_signed_in(state: &AppState, hash: &[u8]) -> Result<Option<Staff>, sqlx::Error> {
    Ok(staff::session(&state.pg, hash).await?.map(|s| s.staff))
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn unauthorized() -> HttpResponse {
    HttpResponse::Unauthorized().json(serde_json::json!({ "error": "not signed in" }))
}

#[derive(Deserialize)]
struct LoginInput {
    username: String,
    password: String,
}

#[post("/auth/login")]
async fn login(state: web::Data<AppState>, req: HttpRequest, body: web::Json<LoginInput>) -> HttpResponse {
    let LoginInput { username, password } = body.into_inner();
    let username = username.trim().to_lowercase();
    let ip = client_ip(&req);
    // Same answer for an unknown username and a wrong password: it does not tell which usernames exist.
    let wrong = || {
        HttpResponse::Unauthorized()
            .json(serde_json::json!({ "error": "wrong", "message": "Sai tên đăng nhập hoặc mật khẩu." }))
    };
    if username.is_empty() || username.len() > 50 || password.is_empty() || password.chars().count() > MAX_PASSWORD {
        return wrong();
    }
    // Held until the attempt is recorded, so that at most MAX_CHECKING guesses run past the counts below.
    let Ok(Ok(_turn)) = tokio::time::timeout(WAIT_FOR_TURN, checking().acquire()).await else {
        tracing::warn!(stage = "auth.login", "too many logins at once");
        return HttpResponse::ServiceUnavailable()
            .json(serde_json::json!({ "error": "busy", "message": "Máy chủ đang bận. Hãy thử lại." }));
    };

    let failures = match staff::recent_failures(&state.pg, &username, ip.as_deref(), FAILURE_WINDOW_MINUTES).await {
        Ok(v) => v,
        Err(e) => return db_error("auth.login", e),
    };
    if throttled(&failures, ip.is_some()) {
        // Not recorded: it costs the sender nothing, so a flood of them would fill the table.
        tracing::debug!(stage = "auth.login", ?failures, "throttled");
        return HttpResponse::TooManyRequests().json(serde_json::json!({
            "error": "throttled",
            "message": format!("Sai quá nhiều lần. Hãy thử lại sau {FAILURE_WINDOW_MINUTES} phút."),
        }));
    }

    let account = match staff::credentials(&state.pg, &username).await {
        Ok(v) => v,
        Err(e) => return db_error("auth.login", e),
    };
    // An unknown username takes as long as a known one.
    let stored = account
        .as_ref()
        .and_then(|a| a.password_hash.clone())
        .unwrap_or_else(|| dummy_hash().to_string());
    let matches = web::block(move || verify_password(&password, &stored))
        .await
        .unwrap_or(false);
    // Recorded with the account when there is one, for Lịch sử đăng nhập; the answer is the same either way.
    let known = account.as_ref().map(|a| a.id);
    let Some(account) = account.filter(|a| matches && a.password_hash.is_some()) else {
        record(&state, &req, &username, known, "wrong").await;
        return wrong();
    };
    if account.locked {
        record(&state, &req, &username, Some(account.id), "locked").await;
        return HttpResponse::Forbidden()
            .json(serde_json::json!({ "error": "locked", "message": "Tài khoản đã bị khóa." }));
    }
    if !account.in_hours {
        record(&state, &req, &username, Some(account.id), "hours").await;
        return HttpResponse::Forbidden().json(serde_json::json!({
            "error": "hours",
            "message": format!(
                "Tài khoản chỉ được đăng nhập từ {} đến {}.",
                clock(account.login_from),
                clock(account.login_to)
            ),
        }));
    }

    // Signing in again in this browser: the session of the cookie being replaced would otherwise stay valid
    // until it runs out, usable by anyone who copied that cookie.
    if let Some(old) = req.cookie(COOKIE) {
        let hash = token_hash(old.value());
        state.sessions.forget(&hash);
        if let Err(e) = staff::end_session(&state.pg, &hash).await {
            return db_error("auth.login", e);
        }
    }
    let token = new_token();
    if let Err(e) = staff::create_session(
        &state.pg,
        account.id,
        &token_hash(&token),
        ip.as_deref(),
        user_agent(&req).as_deref(),
    )
    .await
    {
        return db_error("auth.login", e);
    }
    record(&state, &req, &username, Some(account.id), "ok").await;
    tracing::info!(stage = "auth.login", staff_id = account.id, "signed in");
    let rights = match staff::rights(&state.pg, account.id).await {
        Ok(v) => v,
        Err(e) => return db_error("auth.login", e),
    };
    let cookie = Cookie::build(COOKIE, token)
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.cfg.cookie_secure)
        // The browser keeps it this long; the server ends it sooner when it is not used.
        .max_age(time::Duration::days(i64::from(staff::SESSION_MAX_DAYS)))
        .finish();
    HttpResponse::Ok().cookie(cookie).json(MeDto {
        id: account.id,
        username,
        display_name: account.display_name,
        role: staff::Role::parse(&account.role)
            .unwrap_or(staff::Role::Agent)
            .as_str()
            .to_string(),
        rights,
    })
}

#[post("/auth/logout")]
async fn logout(state: web::Data<AppState>, req: HttpRequest) -> HttpResponse {
    // Open to anyone (`is_public`): it only ends the session of the cookie sent, and always takes the cookie away.
    if let Some(c) = req.cookie(COOKIE) {
        let hash = token_hash(c.value());
        state.sessions.forget(&hash);
        match staff::end_session(&state.pg, &hash).await {
            Ok(Some((id, username))) => record(&state, &req, &username, Some(id), "logout").await,
            Ok(None) => {}
            Err(e) => return db_error("auth.logout", e),
        }
    }
    let mut gone = Cookie::build(COOKIE, "").path("/").finish();
    gone.make_removal();
    HttpResponse::NoContent().cookie(gone).finish()
}

#[get("/auth/me")]
async fn current(me: Me) -> HttpResponse {
    HttpResponse::Ok().json(MeDto {
        id: me.0.id,
        username: me.0.username,
        display_name: me.0.display_name,
        role: me.0.role.as_str().to_string(),
        rights: me.0.rights,
    })
}

/// "07:30" from minutes after midnight.
pub fn clock(minutes: i16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The browser's User-Agent, cut to 300 characters (it is shown, not trusted).
fn user_agent(req: &HttpRequest) -> Option<String> {
    req.headers()
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(300).collect())
}

/// With the address and the browser of `req`. A lost record is logged, not answered: it must not keep anyone out.
async fn record(state: &AppState, req: &HttpRequest, username: &str, staff_id: Option<i64>, result: &str) {
    let (ip, agent) = (client_ip(req), user_agent(req));
    if let Err(e) = staff::record_login(&state.pg, username, staff_id, ip.as_deref(), agent.as_deref(), result).await {
        tracing::warn!(stage = "auth.record", error = %e, result, "cannot record a login attempt");
    }
}

/// `None`: the sender's address is not known (see [`client_ip_from`]).
fn client_ip(req: &HttpRequest) -> Option<String> {
    let state = req.app_data::<web::Data<AppState>>();
    let trusted = state.map_or(&[][..], |s| s.cfg.trusted_proxies.as_slice());
    let headers = req.headers();
    let forwarded = headers
        .get_all("x-forwarded-for")
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(",");
    let proxied = ["x-forwarded-for", "x-forwarded-host", "forwarded"]
        .iter()
        .any(|h| headers.contains_key(*h));
    client_ip_from(req.peer_addr().map(|a| a.ip()), &forwarded, proxied, trusted).map(|ip| ip.to_string())
}

/// The address of whoever reached the first of our proxies, or `None` when it cannot be known. Failed logins
/// are counted by this address too, so a wrong one would put many people under one count: through Next alone,
/// every browser would share Next's address, and 50 wrong passwords would keep everyone out.
/// - TRUSTED_PROXIES empty: a connection that came through a proxy (it has forwarding headers) has an unknown
///   sender; Next passes on whatever X-Forwarded-For the browser wrote, so that header proves nothing.
///   Without those headers the connection comes straight from the sender.
/// - TRUSTED_PROXIES set: a connection from elsewhere is the sender itself, whatever headers it wrote
///   (a real proxy of ours would be in the list). From a trusted proxy, X-Forwarded-For is read from the right:
///   each proxy appends the address it saw, so the entries on the left are the sender's and may be made up.
///   Junk, or only proxies, gives `None`.
fn client_ip_from(peer: Option<IpAddr>, forwarded: &str, proxied: bool, trusted: &[IpAddr]) -> Option<IpAddr> {
    let peer = peer?;
    if trusted.is_empty() {
        return (!proxied).then_some(peer);
    }
    if !trusted.contains(&peer) {
        return Some(peer);
    }
    for entry in forwarded.rsplit(',').map(str::trim).filter(|s| !s.is_empty()) {
        let ip = entry.parse::<IpAddr>().ok()?;
        if !trusted.contains(&ip) {
            return Some(ip);
        }
    }
    None
}

/// Said once at start: what the login limits and the cookie rest on.
pub fn log_setup(cfg: &common::AppConfig) {
    if cfg.trusted_proxies.is_empty() {
        tracing::warn!(
            stage = "auth.setup",
            "TRUSTED_PROXIES is empty: logins through Next are limited per username only, not per address"
        );
    }
    if cfg.web_origins.is_empty() {
        tracing::warn!(
            stage = "auth.setup",
            "WEB_ORIGINS is empty: sockets are opened only from port 3000 of the same host; set it for production"
        );
    }
    if !cfg.cookie_secure {
        tracing::warn!(
            stage = "auth.setup",
            "COOKIE_SECURE is false: set it when the web app is served over https"
        );
    }
}

/// Against a page of another site making the browser send a change with our cookie (CSRF). SameSite=Lax
/// already stops other sites; this also stops another site of the same domain. A browser always sends Origin
/// with POST, PUT and DELETE; without one it is not a browser, and the cookie is what counts.
/// Behind Next the Host header is the API's own: X-Forwarded-Host keeps the one the browser used.
/// A page of another site cannot set that header itself (it would need CORS, which the API does not allow).
fn same_origin(req: &HttpRequest) -> bool {
    if matches!(req.method().as_str(), "GET" | "HEAD" | "OPTIONS") {
        return true;
    }
    let Some(origin) = req.headers().get("origin").and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let host = req
        .headers()
        .get("x-forwarded-host")
        .or_else(|| req.headers().get("host"))
        .and_then(|v| v.to_str().ok());
    host.is_some_and(|h| {
        origin_authority(origin).is_some_and(|o| o.eq_ignore_ascii_case(h.split(',').next().unwrap_or_default().trim()))
    })
}

/// "https://chat.example.vn:8443/x" = "chat.example.vn:8443"; "null" and other non-URLs = None.
pub fn origin_authority(origin: &str) -> Option<&str> {
    let (_, rest) = origin.split_once("://")?;
    let authority = rest.split('/').next().unwrap_or_default();
    (!authority.is_empty()).then_some(authority)
}

fn checking() -> &'static tokio::sync::Semaphore {
    static TURNS: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    TURNS.get_or_init(|| tokio::sync::Semaphore::new(MAX_CHECKING))
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("{e}"))
}

fn verify_password(password: &str, stored: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

fn dummy_hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| hash_password("not a password of anyone").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_salted_and_verified() {
        let a = hash_password("mat-khau-1").unwrap();
        let b = hash_password("mat-khau-1").unwrap();
        assert_ne!(a, b);
        assert!(a.starts_with("$argon2id$"));
        assert!(verify_password("mat-khau-1", &a));
        assert!(!verify_password("mat-khau-2", &a));
        assert!(!verify_password("mat-khau-1", "not a hash"));
    }

    #[test]
    fn a_stranger_cannot_keep_the_owner_of_a_username_out() {
        let f = |by_user, by_user_and_ip, by_ip| staff::Failures {
            by_user,
            by_user_and_ip,
            by_ip,
        };
        // 10 wrong from another address: this one may still try.
        assert!(!throttled(&f(10, 0, 0), true));
        // 10 wrong from this address for this username.
        assert!(throttled(&f(10, 10, 10), true));
        // 50 from this address over many usernames.
        assert!(throttled(&f(0, 0, 50), true));
        // Guessing one password from many addresses.
        assert!(!throttled(&f(99, 0, 0), true));
        assert!(throttled(&f(100, 0, 0), true));
        // Address not known: only the username can be counted.
        assert!(!throttled(&f(9, 0, 0), false));
        assert!(throttled(&f(10, 0, 0), false));
    }

    #[test]
    fn tokens_are_long_and_different() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 43);
        assert_ne!(a, b);
        assert_eq!(token_hash(&a).len(), 32);
    }

    #[test]
    fn the_client_address_is_taken_from_the_right() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let proxies = [ip("127.0.0.1"), ip("10.0.0.5")];
        // Nothing trusted (the default). Straight from the sender: its address.
        assert_eq!(
            client_ip_from(Some(ip("203.0.113.7")), "", false, &[]),
            Some(ip("203.0.113.7"))
        );
        // Through Next: unknown, so that all the browsers behind it do not share one count.
        assert_eq!(client_ip_from(Some(ip("127.0.0.1")), "10.9.9.9", true, &[]), None);
        assert_eq!(client_ip_from(Some(ip("127.0.0.1")), "", true, &[]), None);
        // Proxies listed, but this connection is not one of them: it is the sender, whatever it wrote.
        assert_eq!(
            client_ip_from(Some(ip("203.0.113.7")), "10.9.9.9", true, &proxies),
            Some(ip("203.0.113.7"))
        );
        // nginx appended what it saw; what the sender wrote on the left does not count.
        assert_eq!(
            client_ip_from(Some(ip("127.0.0.1")), "10.9.9.9, 198.51.100.4", true, &proxies),
            Some(ip("198.51.100.4"))
        );
        assert_eq!(
            client_ip_from(Some(ip("127.0.0.1")), "1.1.1.1, 198.51.100.4, 10.0.0.5", true, &proxies),
            Some(ip("198.51.100.4"))
        );
        // Junk, or only our own proxies: unknown.
        assert_eq!(
            client_ip_from(Some(ip("127.0.0.1")), "198.51.100.4, junk", true, &proxies),
            None
        );
        assert_eq!(client_ip_from(Some(ip("127.0.0.1")), "", false, &proxies), None);
        assert_eq!(client_ip_from(None, "", false, &[]), None);
    }

    #[test]
    fn changes_need_a_page_of_the_same_origin() {
        use actix_web::test::TestRequest;
        let post = |origin: Option<&str>, host: &str, forwarded_host: Option<&str>| {
            let mut r = TestRequest::post()
                .uri("/conversations/1/read")
                .insert_header(("host", host));
            if let Some(o) = origin {
                r = r.insert_header(("origin", o));
            }
            if let Some(f) = forwarded_host {
                r = r.insert_header(("x-forwarded-host", f));
            }
            same_origin(&r.to_http_request())
        };
        // Through Next: Host is the API's, X-Forwarded-Host the page's.
        assert!(post(
            Some("http://localhost:3000"),
            "127.0.0.1:3001",
            Some("localhost:3000")
        ));
        assert!(!post(
            Some("http://evil.example"),
            "127.0.0.1:3001",
            Some("localhost:3000")
        ));
        assert!(!post(
            Some("http://other.localhost:3000"),
            "127.0.0.1:3001",
            Some("localhost:3000")
        ));
        // Behind nginx on one domain.
        assert!(post(Some("https://chat.example.vn"), "chat.example.vn", None));
        assert!(!post(Some("https://shop.example.vn"), "chat.example.vn", None));
        assert!(!post(Some("null"), "chat.example.vn", None));
        // Not a browser.
        assert!(post(None, "127.0.0.1:3001", None));
        // Reading is never refused for its Origin.
        let get = TestRequest::get()
            .insert_header(("origin", "http://evil.example"))
            .insert_header(("host", "a"))
            .to_http_request();
        assert!(same_origin(&get));
    }

    #[test]
    fn writes_need_the_right_of_their_feature() {
        use super::{Need, required_right as need};
        let signed_in = [
            ("GET", "/conversations/5/messages"),
            ("GET", "/staff"),
            ("POST", "/auth/login"),
            ("POST", "/auth/logout"),
            ("POST", "/conversations/5/read"),
            ("POST", "/conversations/5/media"),
            ("POST", "/conversations/5/assignment"),
            ("PUT", "/assignment"),
            ("PUT", "/assignment/me/receiving"),
            ("POST", "/assignment/presence"),
            ("POST", "/assignment/split"),
            ("PUT", "/conversations/5/pin"),
            ("DELETE", "/conversations/5/mute"),
            ("PUT", "/pages/selection"),
        ];
        for (method, path) in signed_in {
            assert_eq!(need(method, path), Need::SignedIn, "{method} {path}");
        }
        // Every write route the api serves, with the right it needs (the webhooks never reach the guard's check).
        let rights = [
            ("POST", "/conversations/5/messages", "conversation.reply"),
            ("POST", "/conversations/5/media/copy", "conversation.reply"),
            ("POST", "/messages/7/retry", "conversation.reply"),
            ("POST", "/messages/7/confirm-sent", "conversation.reply"),
            ("POST", "/messages/7/dismiss", "conversation.reply"),
            ("PUT", "/conversations/5/labels/3", "conversation.labels"),
            ("DELETE", "/conversations/5/labels/3", "conversation.labels"),
            ("POST", "/conversations/5/notes", "conversation.notes"),
            ("PUT", "/conversations/5/customer", "customer.edit"),
            ("DELETE", "/conversations/5/notes/9", "conversation.notes"),
            ("POST", "/label-groups", "settings.labels"),
            ("PUT", "/label-groups/2", "settings.labels"),
            ("DELETE", "/label-groups/2", "settings.labels"),
            ("POST", "/label-groups/2/copy", "settings.labels"),
            ("POST", "/label-groups/2/labels", "settings.labels"),
            ("POST", "/labels/delete", "settings.labels"),
            ("PUT", "/labels/4", "settings.labels"),
            ("POST", "/quick-message-groups", "settings.quick"),
            ("PUT", "/quick-message-groups/2", "settings.quick"),
            ("DELETE", "/quick-message-groups/2", "settings.quick"),
            ("POST", "/quick-message-groups/2/copy", "settings.quick"),
            ("POST", "/quick-message-groups/2/import", "settings.quick"),
            ("POST", "/quick-message-groups/2/messages", "settings.quick"),
            ("POST", "/quick-messages/delete", "settings.quick"),
            ("POST", "/quick-messages/media", "settings.quick"),
            ("PUT", "/quick-messages/4", "settings.quick"),
            ("POST", "/staff", "staff.manage"),
            ("PUT", "/staff/annv", "staff.manage"),
            ("DELETE", "/staff/annv", "staff.manage"),
            ("PUT", "/staff/annv/password", "staff.manage"),
            ("POST", "/permission-groups", "staff.manage"),
            ("PUT", "/permission-groups/3", "staff.manage"),
            ("DELETE", "/permission-groups/3", "staff.manage"),
            ("PUT", "/permission-groups/3/rights/settings.quick", "staff.manage"),
        ];
        for (method, path, right) in rights {
            assert_eq!(need(method, path), Need::Right(right), "{method} {path}");
        }
        // A write nobody wrote a rule for is closed, including a known path with another method.
        for (method, path) in [
            ("POST", "/something-new"),
            ("DELETE", "/conversations/5"),
            ("PATCH", "/labels/4"),
            ("DELETE", "/conversations/5/read"),
            ("PUT", "/conversations/5/messages"),
        ] {
            assert_eq!(need(method, path), Need::Unknown, "{method} {path}");
        }
    }

    #[test]
    fn requests_about_a_conversation_or_a_message_are_found() {
        use super::{About, about_in_path as about};
        assert_eq!(about("/conversations/5/messages"), Some(About::Conversation(5)));
        assert_eq!(about("/conversations/5/notes/9"), Some(About::Conversation(5)));
        assert_eq!(about("/messages/7/retry"), Some(About::Message(7)));
        assert_eq!(about("/appointments/4"), Some(About::Appointment(4)));
        assert_eq!(about("/appointments/4/done"), Some(About::Appointment(4)));
        assert_eq!(about("/appointments/%34/cancel"), Some(About::Unreadable));
        assert_eq!(about("/appointments/-4"), None);
        assert_eq!(about("/appointments/waiting"), None);
        assert_eq!(about("/appointments/open"), None);
        assert_eq!(about("/appointments"), None);
        assert_eq!(about("/conversations"), None);
        assert_eq!(about("/conversations/0/messages"), None);
        // Provisional (not stored yet): nothing to check.
        assert_eq!(about("/conversations/-3/messages"), None);
        // Still encoded (the guard reads the decoded path, so only by a caller of this function): never guessed.
        for unreadable in [
            "/conversations/%31/messages",
            "/conversations/1%30/notes",
            "/conversations/+1/messages",
            "/conversations/abc/messages",
            "/conversations/-/messages",
            "/messages/%37/retry",
            "/media/%30ABC",
        ] {
            assert_eq!(about(unreadable), Some(About::Unreadable), "{unreadable}");
        }
        assert_eq!(about("/conversations/unread-count"), None);
        assert_eq!(about("/media/01ABC"), Some(About::Media("01ABC".into())));
        assert_eq!(about("/media/"), None);
        assert_eq!(about("/quick-messages/media"), None);
    }

    #[test]
    fn the_guard_reads_the_path_the_router_matches() {
        use super::{About, about_in_path as about};
        // Any part may be encoded, the name of the route too: the router decodes it before matching.
        for (sent, read) in [
            ("/%63onversations/%31/messages", "/conversations/1/messages"),
            ("/m%65ssages/7/retry", "/messages/7/retry"),
            ("/%6Dedia/01ABC", "/media/01ABC"),
        ] {
            let req = actix_web::test::TestRequest::with_uri(sent).to_srv_request();
            assert_eq!(req.match_info().as_str(), read, "{sent}");
            assert!(about(req.match_info().as_str()).is_some(), "{sent}");
        }
        // Left encoded by the router, so never a plain id.
        let req = actix_web::test::TestRequest::with_uri("/conversations/1%2B/messages").to_srv_request();
        assert_eq!(about(req.match_info().as_str()), Some(About::Unreadable));
    }

    #[test]
    fn only_webhooks_health_login_and_logout_are_open() {
        for open in [
            "/webhooks/mock",
            "/webhooks/mock/receipts",
            "/health/ready",
            "/auth/login",
            "/auth/logout",
        ] {
            assert!(is_public(open), "{open}");
        }
        for closed in [
            "/conversations",
            "/ws",
            "/media/1",
            "/auth/me",
            "/auth/logout2",
            "/auth/login2",
            "/label-groups",
        ] {
            assert!(!is_public(closed), "{closed}");
        }
    }
}
