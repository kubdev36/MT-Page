//! `mtm-api page ...` (ADR-030): the pages, where they come from and whether they work, and connecting a page for real
//! until the app does it with the platform's login. Never prints the credentials: only whether a page has some.
//!
//! `page connect` reads the access token from MTM_PAGE_TOKEN and the refresh token from MTM_PAGE_REFRESH_TOKEN, or
//! else from the first two lines of standard input, so that they are not seen in the process list. They are sealed
//! with CHANNEL_SECRET_KEY before they reach the database. With a refresh token the worker renews the access token at
//! once and then before it expires (ZALO_APP_ID, ZALO_APP_SECRET); without one the page stops working when it expires.
//! A Facebook page has no refresh token: its page token does not expire. The API and
//! the worker see the change within a few seconds.

use anyhow::{Context, Result, bail};
use common::{AppConfig, PageCredentials};
use database::pages::{self, Connect, ConnectPage};

const USAGE: &str = "Use: mtm-api page list | page connect <channel id> --platform zalo_oa|facebook --external-id <id of the OA or page> \
                     [--name <name>] | page disconnect <channel id>";
/// The platforms MTMPage takes (`worker/src/channels`, `api/src/inbound`).
const PLATFORMS: [&str; 2] = ["zalo_oa", "facebook"];

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("list"), None) => list(cfg).await,
        (Some("connect"), Some(channel)) => connect(cfg, channel, &args[2..]).await,
        (Some("disconnect"), Some(channel)) => {
            let channel = clean_channel(channel)?;
            let pool = database::connect(cfg).await?;
            if !pages::disconnect(&pool, &channel).await? {
                bail!("no connected page '{channel}' (pages of MOCK_CHANNELS are taken off there)");
            }
            println!("{channel} disconnected: its token is deleted, its conversations stay");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

async fn connect(cfg: &AppConfig, channel: &str, options: &[String]) -> Result<()> {
    let channel = clean_channel(channel)?;
    let option = |name: &str| {
        options
            .iter()
            .position(|a| a == name)
            .and_then(|i| options.get(i + 1))
            .map(|v| v.trim())
            .filter(|v| !v.is_empty() && !v.starts_with("--"))
    };
    let Some(platform) = option("--platform") else {
        bail!("--platform is needed. {USAGE}");
    };
    if !PLATFORMS.contains(&platform) {
        bail!(
            "platform '{platform}': MTMPage can send to {} only for now",
            PLATFORMS.join(", ")
        );
    }
    let Some(external_id) = option("--external-id") else {
        bail!("--external-id is needed: the platform's id of the page. {USAGE}");
    };
    let name = option("--name");
    if name.is_some_and(|n| n.chars().count() > 200) {
        bail!("the name has more than 200 characters");
    }
    let Some(key) = &cfg.channel_secret_key else {
        bail!("CHANNEL_SECRET_KEY is not set: tokens are only stored sealed (openssl rand -base64 32)");
    };
    let (access_token, refresh_token) = read_tokens()?;
    if platform == "facebook" {
        // A page token got from a long-lived user token does not expire; it stops working when the user changes
        // their password or takes the app off.
        if refresh_token.is_some() {
            bail!("a Facebook page has no refresh token: give the page token only");
        }
        if cfg.facebook.is_none() {
            eprintln!("FB_APP_ID, FB_APP_SECRET and FB_VERIFY_TOKEN must be set, or the page's webhook is off");
        }
    } else if refresh_token.is_none() {
        eprintln!("no refresh token: the access token is not renewed, the page stops working when it expires");
    } else if cfg.zalo_app.is_none() {
        eprintln!("ZALO_APP_ID and ZALO_APP_SECRET must be set for the worker, or it cannot renew the token");
    }
    let renewable = platform == "zalo_oa" && refresh_token.is_some();
    let meta_name = match platform {
        "facebook" => Some(facebook_page(cfg, &access_token, external_id).await?),
        _ => None,
    };
    let name = name.or(meta_name.as_deref().filter(|n| !n.is_empty()));
    let credentials = PageCredentials {
        access_token,
        refresh_token,
    };
    let sealed = credentials.seal(key, &channel)?;
    let pool = database::connect(cfg).await?;
    let page = ConnectPage {
        channel_id: &channel,
        platform,
        external_id,
        name,
        avatar_url: None,
        credentials: &sealed,
        renewable,
    };
    match pages::connect(&pool, &page).await? {
        Connect::Done => {
            println!("{channel} connected ({platform} {external_id}); the API and the worker use it within seconds")
        }
        Connect::TakenBy(other) => bail!("{platform} {external_id} is already connected as '{other}'"),
    }
    Ok(())
}

/// Facebook: checks that the token is the page's own and subscribes the page to the app's webhook, before anything
/// is stored. Returns the page's name on Facebook.
async fn facebook_page(cfg: &AppConfig, token: &str, page_id: &str) -> Result<String> {
    let base = format!(
        "{}/{}",
        cfg.facebook_graph_url.trim_end_matches('/'),
        cfg.facebook_graph_version
    );
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    // The token is in the address: a reqwest error is printed without it.
    let call = async |request: reqwest::RequestBuilder| -> Result<serde_json::Value> {
        let answer = request
            .query(&[("access_token", token)])
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("Meta did not answer: {}", e.without_url()))?;
        let body: serde_json::Value = answer
            .json()
            .await
            .map_err(|e| anyhow::anyhow!("Meta's answer is not JSON: {}", e.without_url()))?;
        if let Some(e) = body.get("error") {
            bail!(
                "Meta refused: {} (code {})",
                e["message"].as_str().unwrap_or_default(),
                e["code"]
            );
        }
        Ok(body)
    };
    let me = call(http.get(format!("{base}/me")).query(&[("fields", "id,name")]))
        .await
        .context("checking the page token")?;
    if me["id"].as_str() != Some(page_id) {
        bail!(
            "the token is of {}, not of page {page_id}: give the page's own token (a page token, not a user token)",
            me["id"]
        );
    }
    let fields = "messages,message_echoes,message_reads,message_deliveries";
    let subscribed = call(
        http.post(format!("{base}/me/subscribed_apps"))
            .query(&[("subscribed_fields", fields)]),
    )
    .await
    .context("subscribing the page to the app's webhook")?;
    if subscribed["success"].as_bool() != Some(true) {
        bail!("Meta did not subscribe the page to the app's webhook");
    }
    eprintln!("page {page_id} subscribed to the app's webhook ({fields})");
    Ok(me["name"].as_str().unwrap_or_default().trim().to_string())
}

async fn list(cfg: &AppConfig) -> Result<()> {
    let pool = database::connect(cfg).await?;
    let pages = pages::all(&pool).await?;
    if pages.is_empty() {
        println!("no page yet: the pages of MOCK_CHANNELS get their row when the API starts");
        return Ok(());
    }
    for p in pages {
        let listed = match p.source.as_str() {
            "config" if cfg.mock_channels.contains(&p.channel_id) => "config (MOCK_CHANNELS)",
            "config" => "config, no longer in MOCK_CHANNELS: not listed",
            _ => "connected",
        };
        let credentials = match (p.has_credentials, p.credentials_expires_at) {
            (false, _) if p.source == "config" && cfg.zalo_tokens.get(&p.channel_id).is_some() => {
                "in ZALO_ACCESS_TOKENS".to_string()
            }
            (false, _) => "none".to_string(),
            (true, None) => "set".to_string(),
            (true, Some(at)) => format!("set, until {}", at.format("%Y-%m-%d %H:%M UTC")),
        };
        println!("{}  {}  \"{}\"", p.channel_id, p.platform, p.name);
        println!("    source: {listed}");
        if let Some(id) = &p.external_id {
            println!("    id on the platform: {id}");
        }
        println!(
            "    status: {}{}",
            p.status,
            p.status_detail.map(|d| format!(" ({d})")).unwrap_or_default()
        );
        if let Some(at) = p.status_checked_at {
            println!("    checked: {}", at.format("%Y-%m-%d %H:%M UTC"));
        }
        println!("    credentials: {credentials}");
        if p.source == "connected" && p.has_credentials {
            match p.refresh_at {
                Some(at) => println!("    token renewed next: {}", at.format("%Y-%m-%d %H:%M UTC")),
                None => println!("    token renewed: never (no refresh token, or the platform refused it)"),
            }
        }
        match p.last_event_at {
            Some(at) => println!("    last webhook event: {}", at.format("%Y-%m-%d %H:%M UTC")),
            None if p.source == "connected" => println!("    last webhook event: none yet"),
            None => {}
        }
    }
    Ok(())
}

/// Letters, digits, dot, dash and underscore, 1 to 100: it is in URLs, logs and the web's page list.
fn clean_channel(raw: &str) -> Result<String> {
    let c = raw.trim();
    let ok = (1..=100).contains(&c.len()) && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ".-_".contains(ch));
    if !ok {
        bail!("channel id '{raw}': 1 to 100 of a-z, A-Z, 0-9, '.', '-', '_'");
    }
    Ok(c.to_string())
}

/// The access token, and the refresh token if there is one.
fn read_tokens() -> Result<(String, Option<String>)> {
    let line = |prompt: &str| -> Result<String> {
        eprintln!("{prompt}");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).context("cannot read the token")?;
        Ok(line)
    };
    let (access, refresh) = match std::env::var("MTM_PAGE_TOKEN") {
        Ok(access) => (access, std::env::var("MTM_PAGE_REFRESH_TOKEN").unwrap_or_default()),
        Err(_) => (
            line("access token (one line):")?,
            line("refresh token (one line, empty if none):")?,
        ),
    };
    let access = word(&access, "access")?.context("the access token is needed")?;
    Ok((access, word(&refresh, "refresh")?))
}

fn word(token: &str, what: &str) -> Result<Option<String>> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(None);
    }
    if token.len() > 4096 || token.chars().any(char::is_whitespace) {
        bail!("the {what} token must be one word of 1 to 4096 characters");
    }
    Ok(Some(token.to_string()))
}

#[cfg(test)]
mod tests {
    use super::clean_channel;

    #[test]
    fn channel_ids() {
        assert_eq!(clean_channel(" oa-123_4.x ").unwrap(), "oa-123_4.x");
        for bad in ["", "oa 1", "oá", "a/b", &"x".repeat(101)] {
            assert!(clean_channel(bad).is_err(), "{bad}");
        }
    }
}
