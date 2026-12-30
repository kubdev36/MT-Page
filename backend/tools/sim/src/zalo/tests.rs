use std::sync::Arc;

use actix_web::{App, HttpServer, dev::ServerHandle, web};
use clap::Parser;

use super::*;
use crate::platform::{self, PlatformArgs};

const OA: &str = "oa-test-001";
const TOKEN: &str = "at-oa-test-001-1";

#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    args: PlatformArgs,
}

fn states(flags: &[&str], settings: Settings) -> (Shared, ZaloData) {
    let args = Cli::parse_from(["sim", "--latency-ms", "0"].iter().chain(flags)).args;
    let zalo = Zalo::new(&args.zalo_oas, settings, "http://sim".into());
    (platform::new_state(&args), web::Data::new(Mutex::new(zalo)))
}

/// A real server: `test::init_service` cannot show a broken connection.
async fn serve(flags: &[&str], settings: Settings) -> (String, ZaloData) {
    let (faults, zalo) = states(flags, settings);
    let data = zalo.clone();
    let server = HttpServer::new(move || {
        App::new()
            .app_data(faults.clone())
            .app_data(data.clone())
            .configure(platform::routes)
            .configure(routes)
    })
    .workers(1)
    .bind("127.0.0.1:0")
    .unwrap();
    let url = format!("http://{}", server.addrs()[0]);
    actix_web::rt::spawn(server.run());
    (url, zalo)
}

async fn customer_writes(url: &str, user: &str, hours_ago: i64) {
    let body = json!({ "oaId": OA, "userId": user, "text": "Shop ơi", "hoursAgo": hours_ago });
    let r = reqwest::Client::new()
        .post(format!("{url}/admin/zalo/message"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

async fn send_as(url: &str, token: &str, user: &str, message: Value) -> reqwest::Result<Value> {
    let body = json!({ "recipient": { "user_id": user }, "message": message });
    let request = reqwest::Client::new()
        .post(format!("{url}/v3.0/oa/message/cs"))
        .header("access_token", token);
    request.json(&body).send().await?.json().await
}

async fn send_text(url: &str, user: &str, text: &str) -> Value {
    send_as(url, TOKEN, user, json!({ "text": text })).await.unwrap()
}

async fn history(url: &str, user: &str) -> Vec<Value> {
    let data = json!({ "user_id": user, "offset": 0, "count": 10 });
    let request = reqwest::Client::new().get(format!("{url}/v2.0/oa/conversation?data={data}"));
    let r: Value = request
        .header("access_token", TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r["data"].as_array().unwrap_or_else(|| panic!("{r}")).clone()
}

#[actix_web::test]
async fn the_same_request_twice_reaches_the_customer_twice() {
    let (url, _) = serve(&[], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    let a = send_text(&url, "u1", "Còn hàng ạ").await;
    let b = send_text(&url, "u1", "Còn hàng ạ").await;
    assert_eq!((&a["error"], &b["error"]), (&json!(0), &json!(0)));
    assert_ne!(a["data"]["message_id"], b["data"]["message_id"]);
    let sources: Vec<u64> = history(&url, "u1")
        .await
        .iter()
        .map(|m| m["src"].as_u64().unwrap())
        .collect();
    assert_eq!(sources, [0, 0, 1], "newest first");
}

#[actix_web::test]
async fn a_lost_answer_is_unreadable_but_the_message_was_sent() {
    let (url, _) = serve(&["--lost-response-rate", "1"], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    assert!(send_as(&url, TOKEN, "u1", json!({ "text": "Dạ" })).await.is_err());
    assert_eq!(history(&url, "u1").await[0]["message"], "Dạ");
}

#[actix_web::test]
async fn an_injected_failure_sends_nothing() {
    let (url, zalo) = serve(&["--fail-rate", "1"], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    assert_eq!(send_text(&url, "u1", "Dạ").await["error"], -200);
    assert_eq!(zalo.lock().unwrap().counters.delivered, 0);
}

#[actix_web::test]
async fn refusals_are_http_200_with_an_error_code() {
    let (url, _) = serve(&[], Settings::default()).await;
    customer_writes(&url, "fresh", 0).await;
    customer_writes(&url, "paid", 49).await;
    customer_writes(&url, "late", 7 * 24 + 1).await;
    assert_eq!(
        send_text(&url, "fresh", "x").await["data"]["quota"]["quota_type"],
        "reply"
    );
    let paid = send_text(&url, "paid", "x").await;
    assert_eq!((&paid["error"], paid["data"].get("quota")), (&json!(0), None));
    assert_eq!(send_text(&url, "late", "x").await["error"], -230);
    assert_eq!(send_text(&url, "stranger", "x").await["error"], -232);
    assert_eq!(send_text(&url, "fresh", &"x".repeat(MAX_TEXT_CHARS)).await["error"], 0);
    assert_eq!(
        send_text(&url, "fresh", &"x".repeat(MAX_TEXT_CHARS + 1)).await["error"],
        -210
    );
    assert_eq!(
        send_as(&url, "nope", "fresh", json!({ "text": "x" })).await.unwrap()["error"],
        -216
    );
}

#[actix_web::test]
async fn rate_limit_is_per_oa() {
    let (url, _) = serve(
        &[],
        Settings {
            rate_limit: 2,
            ..Default::default()
        },
    )
    .await;
    customer_writes(&url, "u1", 0).await;
    let mut codes = Vec::new();
    for _ in 0..3 {
        codes.push(send_text(&url, "u1", "x").await["error"].as_i64().unwrap());
    }
    assert_eq!(codes, [0, 0, -32]);
    let other = send_as(&url, "at-oa-test-002-1", "u1", json!({ "text": "x" }))
        .await
        .unwrap();
    assert_eq!(
        other["error"], -232,
        "own limit, but this customer never wrote to that OA"
    );
}

async fn upload(url: &str, bytes: &[u8]) -> Value {
    upload_to(url, "image", "a.png", bytes).await
}

async fn upload_to(url: &str, path: &str, name: &str, bytes: &[u8]) -> Value {
    let mut body =
        format!("--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\r\n").into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--B--\r\n");
    let request = reqwest::Client::new()
        .post(format!("{url}/v2.0/oa/upload/{path}"))
        .header("access_token", TOKEN)
        .header("Content-Type", "multipart/form-data; boundary=B")
        .body(body);
    request.send().await.unwrap().json().await.unwrap()
}

#[actix_web::test]
async fn one_small_image_per_message() {
    let (url, _) = serve(&[], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    let png = crate::png::image("a.png").to_vec();
    let id = upload(&url, &png).await["data"]["attachment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut huge = png.clone();
    huge.resize(MAX_IMAGE_BYTES + 1, 0);
    assert_eq!(upload(&url, &huge).await["error"], -210);
    assert_eq!(upload(&url, b"GIF89a").await["error"], -201);

    let with = |images: usize| {
        let elements = vec![json!({ "media_type": "image", "attachment_id": id }); images];
        json!({ "attachment": { "type": "template", "payload": { "template_type": "media", "elements": elements } } })
    };
    assert_eq!(send_as(&url, TOKEN, "u1", with(2)).await.unwrap()["error"], -201);
    assert_eq!(send_as(&url, TOKEN, "u1", with(1)).await.unwrap()["error"], 0);
    let newest = history(&url, "u1").await.remove(0);
    assert_eq!(newest["type"], "photo");
    let path = newest["url"].as_str().unwrap().strip_prefix("http://sim").unwrap();
    let seen = reqwest::get(format!("{url}{path}"))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(seen == png, "the customer sees the uploaded bytes");
}

#[actix_web::test]
async fn a_sticker_goes_alone() {
    let (url, zalo) = serve(&[], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    let id = "d90a1f6c2229cb779238";
    let mut message = json!({ "attachment": { "type": "template", "payload": {
        "template_type": "media", "elements": [{ "media_type": "sticker", "attachment_id": id }],
    }}});
    assert_eq!(send_as(&url, TOKEN, "u1", message.clone()).await.unwrap()["error"], 0);
    assert_eq!(history(&url, "u1").await[0]["type"], "sticker");
    assert_eq!(
        zalo.lock().unwrap().messages.last().unwrap().sticker_id.as_deref(),
        Some(id)
    );
    message["text"] = json!("Dạ");
    assert_eq!(send_as(&url, TOKEN, "u1", message).await.unwrap()["error"], -201);
}

#[actix_web::test]
async fn a_file_goes_alone_and_only_in_four_types() {
    let (url, zalo) = serve(&[], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    assert_eq!(upload_to(&url, "file", "a.xlsx", b"PK").await["error"], -201);
    assert_eq!(
        upload_to(&url, "file", "a.pdf", &vec![b'x'; MAX_FILE_BYTES + 1]).await["error"],
        -210
    );
    let answer = upload_to(&url, "file", "Báo giá.pdf", b"%PDF-1.4").await;
    let token = answer["data"]["token"].as_str().unwrap();

    let mut message = json!({ "attachment": { "type": "file", "payload": { "token": token } } });
    assert_eq!(send_as(&url, TOKEN, "u1", message.clone()).await.unwrap()["error"], 0);
    assert_eq!(history(&url, "u1").await[0]["type"], "file");
    assert_eq!(
        zalo.lock()
            .unwrap()
            .messages
            .last()
            .unwrap()
            .file
            .as_ref()
            .unwrap()
            .name,
        "Báo giá.pdf"
    );
    message["text"] = json!("Dạ đây ạ");
    assert_eq!(send_as(&url, TOKEN, "u1", message).await.unwrap()["error"], -201);
}

async fn refresh(url: &str) -> Value {
    let request = reqwest::Client::new()
        .post(format!("{url}/v4/oa/access_token"))
        .header("secret_key", APP_SECRET)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(format!(
            "app_id={APP_ID}&grant_type=refresh_token&refresh_token=rt-{OA}-1"
        ));
    request.send().await.unwrap().json().await.unwrap()
}

#[actix_web::test]
async fn a_refresh_token_works_once_and_kills_the_old_access_token() {
    let (url, zalo) = serve(&[], Settings::default()).await;
    customer_writes(&url, "u1", 0).await;
    zalo.lock().unwrap().oas.get_mut(OA).unwrap().access_expires_at = Utc::now();
    assert_eq!(send_text(&url, "u1", "x").await["error"], -220);
    let first = refresh(&url).await;
    assert!(refresh(&url).await.get("access_token").is_none(), "single use");
    let token = first["access_token"].as_str().unwrap();
    assert_eq!(
        send_as(&url, token, "u1", json!({ "text": "x" })).await.unwrap()["error"],
        0
    );
    assert_eq!(
        send_text(&url, "u1", "x").await["error"],
        -216,
        "the old access token is dead"
    );
}

/// The code of the consent page, from where it sends the browser back to.
async fn allow(url: &str, challenge: &str) -> reqwest::Url {
    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let page = no_redirect
        .get(format!("{url}/v4/oa/permission"))
        .query(&[
            ("app_id", APP_ID),
            ("redirect_uri", "https://chat.example.vn/settings/pages/zalo"),
            ("code_challenge", challenge),
            ("state", "s1"),
        ])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let href = page
        .split("href=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .replace("&amp;", "&");
    let back = no_redirect.get(format!("{url}{href}")).send().await.unwrap();
    assert_eq!(back.status(), 302);
    reqwest::Url::parse(back.headers()["location"].to_str().unwrap()).unwrap()
}

async fn redeem(url: &str, code: &str, verifier: &str) -> Value {
    let request = reqwest::Client::new()
        .post(format!("{url}/v4/oa/access_token"))
        .header("secret_key", APP_SECRET)
        .form(&[
            ("app_id", APP_ID),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier),
        ]);
    request.send().await.unwrap().json().await.unwrap()
}

#[actix_web::test]
async fn a_consent_code_works_once_with_its_verifier() {
    let (url, _zalo) = serve(&[], Settings::default()).await;
    let verifier = "v".repeat(43);
    let back = allow(&url, &challenge_of(&verifier)).await;
    let q: HashMap<String, String> = back.query_pairs().into_owned().collect();
    assert_eq!(back.path(), "/settings/pages/zalo");
    assert_eq!(q["oa_id"], OA, "the first OA, by id");
    assert_eq!(q["state"], "s1");
    let code = &q["code"];

    assert!(
        redeem(&url, code, &"w".repeat(43)).await.get("access_token").is_none(),
        "another verifier"
    );
    let back = allow(&url, &challenge_of(&verifier)).await;
    let code: String = back.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned();
    let tokens = redeem(&url, &code, &verifier).await;
    assert!(
        redeem(&url, &code, &verifier).await.get("access_token").is_none(),
        "single use"
    );

    let token = tokens["access_token"].as_str().unwrap();
    let oa: Value = reqwest::Client::new()
        .get(format!("{url}/v2.0/oa/getoa"))
        .header("access_token", token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(oa["data"]["oa_id"], OA);
    assert_eq!(oa["data"]["name"], format!("Cửa hàng {OA}"));
    assert_eq!(
        send_text(&url, "u1", "x").await["error"],
        -216,
        "the pair before stops working"
    );
}

// --- webhook ---

#[derive(Clone)]
struct Received {
    signature: Option<String>,
    num_retry: Option<String>,
    body: String,
}

type Inbox = Arc<Mutex<Vec<Received>>>;

fn receiver(listener: std::net::TcpListener, status: u16) -> (Inbox, ServerHandle) {
    let inbox = Inbox::default();
    let data = web::Data::new(inbox.clone());
    let server = HttpServer::new(move || {
        let hook = move |req: HttpRequest, body: String, inbox: web::Data<Inbox>| async move {
            let header = |name: &str| req.headers().get(name).map(|v| v.to_str().unwrap().to_string());
            let (signature, num_retry) = (header("X-ZEvent-Signature"), header("num_retry"));
            inbox.lock().unwrap().push(Received {
                signature,
                num_retry,
                body,
            });
            HttpResponse::build(actix_web::http::StatusCode::from_u16(status).unwrap()).finish()
        };
        App::new().app_data(data.clone()).default_service(web::to(hook))
    })
    .workers(1)
    .listen(listener)
    .unwrap()
    .run();
    let handle = server.handle();
    actix_web::rt::spawn(server);
    (inbox, handle)
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out: {what}");
}

#[actix_web::test]
async fn events_are_signed_over_the_exact_body() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let hook = format!("http://{}", listener.local_addr().unwrap());
    let (inbox, _handle) = receiver(listener, 200);
    let (url, _) = serve(
        &[],
        Settings {
            webhook_url: Some(hook),
            echo_delay_ms: 0,
            ..Default::default()
        },
    )
    .await;
    customer_writes(&url, "u1", 0).await;
    until("customer event", || inbox.lock().unwrap().len() == 1).await;
    let sent = send_text(&url, "u1", "Dạ còn ạ").await;
    until("echo event", || inbox.lock().unwrap().len() == 2).await;

    let events = inbox.lock().unwrap().clone();
    let parsed: Vec<Value> = events.iter().map(|e| serde_json::from_str(&e.body).unwrap()).collect();
    assert_eq!(parsed[0]["event_name"], "user_send_text");
    assert_eq!(
        (&parsed[0]["sender"]["id"], &parsed[0]["recipient"]["id"]),
        (&json!("u1"), &json!(OA))
    );
    assert_eq!(parsed[1]["event_name"], "oa_send_text");
    assert_eq!(parsed[1]["message"]["msg_id"], sent["data"]["message_id"]);
    for (event, v) in events.iter().zip(&parsed) {
        assert_eq!(
            event.signature,
            Some(signature(&event.body, v["timestamp"].as_str().unwrap()))
        );
    }
}

/// Why answering 503 while PostgreSQL is down is not enough for Zalo.
#[actix_web::test]
async fn an_http_error_loses_the_event() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let hook = format!("http://{}", listener.local_addr().unwrap());
    let (inbox, _handle) = receiver(listener, 503);
    let (url, zalo) = serve(
        &[],
        Settings {
            webhook_url: Some(hook),
            retry_scale: 0.0,
            ..Default::default()
        },
    )
    .await;
    customer_writes(&url, "u1", 0).await;
    until("event given up", || zalo.lock().unwrap().counters.webhooks_lost == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(inbox.lock().unwrap().len(), 1, "not sent again");
    assert!(!zalo.lock().unwrap().webhook_disabled);
}

#[actix_web::test]
async fn a_refused_connection_is_retried_until_the_webhook_is_disabled() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    // 30 s becomes 3 s: time to open the receiver before the retry.
    let settings = Settings {
        webhook_url: Some(format!("http://{addr}")),
        retry_scale: 0.1,
        ..Default::default()
    };
    let (url, zalo) = serve(&[], settings).await;
    customer_writes(&url, "u1", 0).await;
    until("first retry planned", || {
        zalo.lock().unwrap().counters.webhook_retries == 1
    })
    .await;
    let (inbox, handle) = receiver(std::net::TcpListener::bind(addr).unwrap(), 200);
    until("event sent again", || inbox.lock().unwrap().len() == 1).await;
    assert_eq!(inbox.lock().unwrap()[0].num_retry.as_deref(), Some("1"));

    handle.stop(false).await;
    zalo.lock().unwrap().settings.retry_scale = 0.0;
    customer_writes(&url, "u1", 0).await;
    until("webhook disabled", || zalo.lock().unwrap().webhook_disabled).await;
    until("event lost", || zalo.lock().unwrap().counters.webhooks_lost == 1).await;
}
