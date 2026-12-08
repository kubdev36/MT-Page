//! `GET /ws?channels=a,b` - WebSocket (plain WebSocket protocol, not Socket.IO).
//!
//! Server -> client: JSON text frames, `{"type": "hello" | "message.persisted" | "resync", ...}`.
//! The client must treat the socket as a hint, not as the source of truth:
//! on connect/reconnect and on `resync` it reloads over REST, and it upserts messages by `messageKey`.

use std::time::Duration;

use actix_web::{HttpRequest, HttpResponse, get, web};
use actix_ws::Message;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use crate::state::AppState;

const PING_EVERY: Duration = Duration::from_secs(15);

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
) -> actix_web::Result<HttpResponse> {
    // Check scope BEFORE upgrading: a client must never receive another channel's messages.
    let scope = match state.scope(q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return Ok(HttpResponse::Forbidden().json(serde_json::json!({ "error": e }))),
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

        let reason = loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Ok(msg) => {
                        let in_scope = msg.channel_id.as_ref().is_none_or(|c| scope.contains(c));
                        if in_scope && session.text(msg.json.to_string()).await.is_err() {
                            break "send failed";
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
                    Some(Ok(_)) => {} // client->server messages are not used yet
                    Some(Err(_)) => break "protocol error",
                },
                _ = ping.tick() => {
                    if session.ping(b"").await.is_err() {
                        break "ping failed";
                    }
                }
            }
        };
        tracing::info!(stage = "ws.disconnected", ws_id = %ws_id, reason);
        let _ = session.close(None).await;
    });

    Ok(response)
}
