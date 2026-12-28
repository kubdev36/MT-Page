//! `GET /ws?channels=a,b`. The socket is a hint, not the source of truth: clients reload over REST
//! on (re)connect and `resync`, and upsert by `messageKey`.
//! Signed in like any other route (ADR-027); the session is checked again while the socket is open,
//! so a logout, a lock or a password change closes it within `RECHECK_EVERY`, and so does a page of the socket
//! taken away from the person (Phân quyền page); changed rights apply from then on.

use std::time::Duration;

use actix_web::{HttpRequest, HttpResponse, get, web};
use actix_ws::Message;
use contracts::Audience;
use database::assignment::Visibility;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use crate::{auth, state::AppState};

const PING_EVERY: Duration = Duration::from_secs(15);
const RECHECK_EVERY: Duration = Duration::from_secs(30);
/// What the person sees (Chia hội thoại) is worked out again this often, and at once when the settings change.
const VISIBILITY_EVERY: Duration = Duration::from_secs(10);
/// Close code (private range) telling the client to sign in again.
const SIGNED_OUT: u16 = 4401;

#[derive(Deserialize)]
struct WsQuery {
    channels: Option<String>,
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(ws);
}

#[get("/ws")]
async fn ws(
    req: HttpRequest,
    body: web::Payload,
    state: web::Data<AppState>,
    q: web::Query<WsQuery>,
    me: auth::Me,
) -> actix_web::Result<HttpResponse> {
    // Check scope BEFORE upgrading: a client must never receive another channel's messages.
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return Ok(HttpResponse::Forbidden().json(serde_json::json!({ "error": e }))),
    };
    // Only a page of the web app may open a socket with our cookie (another site, or another program on this host,
    // must not read the conversations).
    if !allowed_origin(&req, &state.cfg.web_origins) {
        return Ok(HttpResponse::Forbidden().json(serde_json::json!({ "error": "origin not allowed" })));
    }
    // The guard let the request in, so the cookie is there.
    let token_hash = req
        .cookie(auth::COOKIE)
        .map(|c| auth::token_hash(c.value()))
        .unwrap_or_default();
    let mut staff = me.0;
    let mut vis = match state.visibility(&staff).await {
        Ok(v) => v,
        Err(_) => {
            return Ok(HttpResponse::ServiceUnavailable().json(serde_json::json!({ "error": "database unavailable" })));
        }
    };
    let (response, mut session, mut stream) = actix_ws::handle(&req, body)?;
    let mut events = state.hub.subscribe();
    let ws_id = ulid::Ulid::generate().to_string();
    tracing::info!(stage = "ws.connected", ws_id = %ws_id, channels = ?scope);

    actix_web::rt::spawn(async move {
        let hello = serde_json::json!({ "type": "hello", "wsId": ws_id, "channels": scope }).to_string();
        if session.text(hello).await.is_err() {
            return;
        }
        let mut ping = tokio::time::interval(PING_EVERY);
        ping.tick().await; // first tick is immediate
        let mut recheck = tokio::time::interval(RECHECK_EVERY);
        recheck.tick().await;
        let mut revisit = tokio::time::interval(VISIBILITY_EVERY);
        revisit.tick().await;

        let reason = loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Ok(msg) => {
                        let in_scope = msg.channel_id.as_ref().is_none_or(|c| scope.contains(c));
                        if in_scope && meant_for(&vis, msg.channel_id.as_deref(), &msg.audience)
                            && session.text(msg.json.to_string()).await.is_err()
                        {
                            break "send failed";
                        }
                        // The hub has already marked the setup as changed: the first socket reads it again, the
                        // others use that.
                        if msg.assignment_changed
                            && let Ok(v) = state.visibility(&staff).await
                        {
                            vis = v;
                        }
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!(stage = "ws.lagged", ws_id = %ws_id, skipped);
                        let resync = serde_json::json!({ "type": "resync", "reason": format!("client lagged, {skipped} events skipped") });
                        if session.text(resync.to_string()).await.is_err() {
                            break "send failed";
                        }
                    }
                    Err(RecvError::Closed) => break "hub closed",
                },
                msg = stream.recv() => match msg {
                    Some(Ok(Message::Ping(bytes))) => {
                        if session.pong(&bytes).await.is_err() {
                            break "pong failed";
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break "client closed",
                    // The page's own heartbeat: a browser cannot see protocol pings, so it asks, and a socket that
                    // stops answering is one it closes and opens again (apps/web lib/realtime).
                    Some(Ok(Message::Text(text))) if text.trim() == "ping" => {
                        if session.text(r#"{"type":"pong"}"#).await.is_err() {
                            break "send failed";
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break "protocol error",
                },
                _ = ping.tick() => {
                    if session.ping(b"").await.is_err() {
                        break "ping failed";
                    }
                }
                _ = revisit.tick() => {
                    if let Ok(v) = state.visibility(&staff).await {
                        vis = v;
                    }
                }
                _ = recheck.tick() => {
                    // A database that does not answer now keeps the socket: REST still refuses a dead session.
                    match auth::still_signed_in(&state, &token_hash).await {
                        Ok(None) => break "signed out",
                        // Phân quyền page changed: a page of this socket taken away closes it. The client opens a
                        // new one, which is refused for that page (403), and the web app picks its pages again.
                        Ok(Some(now)) if !still_allowed(&scope, &state.allowed_pages(&now)) => break "pages changed",
                        Ok(Some(now)) => {
                            // Rights (e.g. "Xem tất cả hội thoại") as they are now, for what it is sent.
                            if now.rights != staff.rights {
                                staff = now;
                                if let Ok(v) = state.visibility(&staff).await {
                                    vis = v;
                                }
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
        };
        tracing::info!(stage = "ws.disconnected", ws_id = %ws_id, reason);
        let close = (reason == "signed out").then(|| actix_ws::CloseReason {
            code: actix_ws::CloseCode::Other(SIGNED_OUT),
            description: Some("signed out".to_string()),
        });
        let _ = session.close(close).await;
    });

    Ok(response)
}

/// Every page of the socket is one the account may still work on.
fn still_allowed(scope: &[String], allowed: &[String]) -> bool {
    scope.iter().all(|c| allowed.contains(c))
}

/// Chia hội thoại: an event about a conversation goes to those who see it, and to the one who just lost it.
fn meant_for(vis: &Visibility, channel: Option<&str>, audience: &Audience) -> bool {
    match (audience, channel) {
        (Audience::Staff(staff), _) => staff.contains(&vis.staff_id),
        (Audience::Owners { staff, teams }, Some(channel)) => {
            vis.sees(channel, None, None)
                || staff.contains(&vis.staff_id)
                || teams.iter().any(|t| vis.teams.contains(t))
        }
        _ => true,
    }
}

/// Port of the web app (`pnpm web`) when WEB_ORIGINS is not set.
const WEB_PORT: &str = "3000";

fn allowed_origin(req: &HttpRequest, web_origins: &[String]) -> bool {
    let origin = req.headers().get("origin").and_then(|v| v.to_str().ok());
    origin_allowed(origin, req.connection_info().host(), web_origins)
}

/// No Origin (not a browser) is let in: the cookie is what is checked.
/// The web app and the API are on different ports, so the socket's own host says little: a page of any other
/// program on that host (another port) would match it. So the page must be the web app's itself:
/// one of WEB_ORIGINS, or else port 3000 of the host the socket was opened on.
fn origin_allowed(origin: Option<&str>, host: &str, web_origins: &[String]) -> bool {
    let Some(origin) = origin else { return true };
    let origin = origin.trim_end_matches('/').to_ascii_lowercase();
    if !web_origins.is_empty() {
        return web_origins.contains(&origin);
    }
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    let (origin_host, port) = split_port(authority);
    let (socket_host, _) = split_port(host);
    matches!(scheme, "http" | "https")
        && !socket_host.is_empty()
        && origin_host.eq_ignore_ascii_case(socket_host)
        && port == Some(WEB_PORT)
}

/// "localhost:3000" = ("localhost", Some("3000")); "[::1]:3000" = ("[::1]", Some("3000")); "localhost" = (…, None).
fn split_port(authority: &str) -> (&str, Option<&str>) {
    match authority.rfind(':') {
        Some(i) if !authority[i..].contains(']') => (&authority[..i], Some(&authority[i + 1..])),
        _ => (authority, None),
    }
}

#[cfg(test)]
mod tests {
    use super::origin_allowed;

    #[test]
    fn without_web_origins_only_port_3000_of_the_same_host() {
        let ok = |origin: Option<&str>| origin_allowed(origin, "localhost:3001", &[]);
        assert!(ok(Some("http://localhost:3000")));
        assert!(ok(Some("http://LOCALHOST:3000")));
        assert!(ok(None));
        assert!(origin_allowed(Some("http://[::1]:3000"), "[::1]:3001", &[]));
        // Another program on the same host.
        assert!(!ok(Some("http://localhost:3002")));
        assert!(!ok(Some("http://localhost")));
        assert!(!ok(Some("http://evil.example:3000")));
        assert!(!ok(Some("http://localhost.evil.example:3000")));
        assert!(!ok(Some("null")));
        assert!(!ok(Some("file://localhost:3000")));
    }

    #[test]
    fn with_web_origins_only_those() {
        let origins = ["https://chat.example.vn".to_string()];
        let ok = |origin: &str| origin_allowed(Some(origin), "api.example.vn:3001", &origins);
        assert!(ok("https://chat.example.vn"));
        assert!(ok("https://CHAT.example.vn/"));
        assert!(!ok("http://chat.example.vn"));
        assert!(!ok("https://chat.example.vn:8443"));
        assert!(!ok("https://api.example.vn:3000"));
    }
}
