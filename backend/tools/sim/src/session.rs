//! Signs in like the web app (ADR-027): the API refuses everything but the webhooks without the session cookie.
//! The account comes from MTM_USER and MTM_PASSWORD (scripts/lib.ps1 Connect-Api sets them).

use std::time::Duration;

use anyhow::{Context, bail};
use reqwest::header::{COOKIE, HeaderMap, HeaderValue, SET_COOKIE};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, handshake::client::Request};

/// `mtm_session=<token>`, ready for a Cookie header.
pub async fn login(api: &str) -> anyhow::Result<String> {
    let username = std::env::var("MTM_USER").unwrap_or_else(|_| "tester".into());
    let password = std::env::var("MTM_PASSWORD").unwrap_or_else(|_| "tester-password-1".into());
    let res = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?
        .post(format!("{api}/auth/login"))
        .json(&serde_json::json!({ "username": username, "password": password }))
        .send()
        .await
        .context("cannot reach the API to sign in")?;
    if !res.status().is_success() {
        bail!("cannot sign in as {username}: {}", res.status());
    }
    res.headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| {
            v.split(';')
                .next()
                .filter(|c| c.starts_with("mtm_session="))
                .map(str::to_string)
        })
        .context("signed in, but no session cookie")
}

/// A client whose every request carries the cookie.
pub fn client(cookie: &str, timeout: Duration) -> anyhow::Result<reqwest::Client> {
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, HeaderValue::from_str(cookie)?);
    Ok(reqwest::Client::builder()
        .timeout(timeout)
        .default_headers(headers)
        .build()?)
}

pub fn ws_request(url: &str, cookie: &str) -> anyhow::Result<Request> {
    let mut req = url.into_client_request()?;
    req.headers_mut().insert("cookie", cookie.parse()?);
    Ok(req)
}
