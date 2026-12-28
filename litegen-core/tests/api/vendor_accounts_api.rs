//! What a gateway's operator learns when a vendor account, a model, a receiver of webhooks or the store of its files is in
//! trouble: from `GET /health`, and without asking, from the alert webhook.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use harness::ReplicaOptions;
use litegen::config::{AppConfig, Mode};
use litegen::db::sqlite::SqliteDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

use crate::harness;
use crate::people::{on_each_database, Gateway, Person};

const MASTER: &str = "vendor-accounts-master-key";
const FLARE: &str = "openai/gpt-image-2.6-flare";
const PROMPT: &str = "a lighthouse that nobody else hears of";

// ─── The gateway and its vendors ────────────────────────────────────────────

async fn database() -> Arc<SqliteDatabase> {
    Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap())
}

/// A replica of a gateway over `db`, whose `provider` is set up as `config` says.
async fn gateway(db: &Arc<SqliteDatabase>, provider: &str, config: Value, tweak: impl FnOnce(&mut AppConfig)) -> Router {
    let files = tempfile::tempdir().unwrap().keep();
    gateway_in(db, &files, provider, config, tweak).await
}

async fn gateway_in(db: &Arc<SqliteDatabase>, files: &std::path::Path, provider: &str, mut config: Value, tweak: impl FnOnce(&mut AppConfig)) -> Router {
    config["enabled"] = true.into();
    let (app, _) = harness::replica(db.clone(), None, files, ReplicaOptions::default(), |c| {
        c.master_key = Some(MASTER.into());
        c.providers.insert(provider.into(), serde_json::from_value(config).unwrap());
        c.retries.max_retries = 0;
        c.circuit_breaker.threshold = 2;
        tweak(c);
    })
    .await;
    app
}

async fn send(app: &Router, verb: &str, uri: &str, bearer: &str, body: Option<Value>) -> (u16, Value) {
    let req = Request::builder().method(verb).uri(uri).header("authorization", format!("Bearer {bearer}")).header("content-type", "application/json");
    let resp = app.clone().oneshot(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
    let status = resp.status().as_u16();
    let bytes = axum::body::to_bytes(resp.into_body(), 32 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn picture(app: &Router, model: &str) -> (u16, Value) {
    send(app, "POST", "/v1/images/generations", MASTER, Some(json!({ "model": model, "prompt": PROMPT, "response_format": "b64_json" }))).await
}

/// An OpenAI that takes every key where it is only asked about, and answers a picture with `status` and `error`.
async fn openai(status: u16, error: Value) -> MockServer {
    let server = MockServer::start().await;
    let models = ResponseTemplate::new(200).set_body_json(json!({ "object": "list", "data": [] }));
    Mock::given(method("GET")).and(path("/v1/models")).respond_with(models).mount(&server).await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_json(json!({ "error": error }))).mount(&server).await;
    server
}

fn at(openai: &MockServer) -> Value {
    json!({ "api_key": "sk-the-gateways-own-7x9z", "api_base": format!("{}/v1", openai.uri()) })
}

fn broken() -> Value {
    json!({ "message": "The server had an error while processing your request.", "type": "server_error", "param": null, "code": null })
}

// ─── GET /health ────────────────────────────────────────────────────────────

/// The first entry of `provider` in a health report.
fn of(health: &Value, provider: &str) -> Value {
    let entries = health["providers"].as_array().unwrap();
    entries.iter().find(|entry| entry["provider"] == provider).unwrap_or_else(|| panic!("no {provider}: {health}")).clone()
}

/// A vendor that knows the key, on an account that can't pay, makes nothing. It read as healthy.
#[tokio::test]
async fn an_account_that_cannot_pay_is_no_healthy_provider() {
    let google = MockServer::start().await;
    let depleted = json!({ "error": { "code": 402, "message": "Your Prepay credit balance is depleted.", "status": "PAYMENT_REQUIRED" } });
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(402).set_body_json(depleted)).mount(&google).await;
    let app = gateway(&database().await, "google", json!({ "api_key": "the-gateways", "api_base": google.uri() }), |_| {}).await;
    let (status, health) = send(&app, "GET", "/health", MASTER, None).await;
    assert_eq!((status, health["status"].as_str()), (503, Some("degraded")), "{health}");
    let google = of(&health, "google");
    assert_eq!((google["healthy"].as_bool(), google["key"].as_str(), google["no_credit"].as_bool()), (Some(false), Some("accepted"), Some(true)), "{google}");
}

/// Recraft, which says what an account has left, by the last word of the key.
struct Recraft;

impl Respond for Recraft {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let key = request.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let left = |credits: u32| ResponseTemplate::new(200).set_body_json(json!({ "credits": credits, "email": "ops@example.com", "id": "1", "name": "Ops" }));
        match key.rsplit('-').next() {
            Some("good") => left(1000),
            Some("none") => left(0),
            _ => ResponseTemplate::new(401).set_body_string("request unauthorized"),
        }
    }
}

/// Each key of a pool is asked about, every time. One of them was, whichever had the turn, so that a report changed from one
/// look to the next. A provider is healthy while one of its keys can be used, and the report names the others.
#[tokio::test]
async fn health_says_what_each_key_of_a_pool_is_worth() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(Recraft).mount(&server).await;
    let pool = |keys: &str| json!({ "api_keys": keys, "api_base": server.uri() });
    let app = gateway(&database().await, "recraft", pool("recraft-dead,recraft-good,recraft-none"), |_| {}).await;
    for look in 1..=4 {
        let (status, health) = send(&app, "GET", "/health", MASTER, None).await;
        let recraft = of(&health, "recraft");
        assert_eq!((status, recraft["healthy"].as_bool(), recraft["no_credit"].as_bool()), (200, Some(true), Some(false)), "look {look}: {health}");
        let keys = recraft["keys"].as_array().map(|keys| keys.iter().map(|key| json!([key["name"], key["key"], key["no_credit"]])).collect::<Vec<_>>());
        let each = vec![json!(["…dead", "refused", false]), json!(["…good", "accepted", false]), json!(["…none", "accepted", true])];
        assert_eq!(keys, Some(each), "look {look}: {recraft}");
    }
    let app = gateway(&database().await, "recraft", pool("recraft-dead,recraft-none"), |_| {}).await;
    let (status, health) = send(&app, "GET", "/health", MASTER, None).await;
    let recraft = of(&health, "recraft");
    assert_eq!((status, recraft["healthy"].as_bool(), recraft["no_credit"].as_bool()), (503, Some(false), Some(true)), "{health}");
}

/// A vendor may take the key and make nothing all the same. While every picture failed, health had no word of it.
#[tokio::test]
async fn health_says_what_is_left_alone_and_how_much_failed_lately() {
    let refused = json!({ "message": "Incorrect API key provided.", "type": "invalid_request_error", "param": null, "code": "invalid_api_key" });
    for (server, answers, model) in [(openai(500, broken()).await, [502, 502, 503], json!(FLARE)), (openai(401, refused).await, [424, 424, 503], Value::Null)] {
        let app = gateway(&database().await, "openai", at(&server), |_| {}).await;
        let (_, before) = send(&app, "GET", "/health", MASTER, None).await;
        assert_eq!((&before["circuits"], &of(&before, "openai")["recent"]), (&json!([]), &json!({ "minutes": 15, "requests": 0, "failed": 0 })), "{before}");
        for expected in answers {
            let (status, body) = picture(&app, FLARE).await;
            assert_eq!(status, expected, "{body}");
        }
        let (status, health) = send(&app, "GET", "/health", MASTER, None).await;
        assert_eq!((status, health["status"].as_str()), (503, Some("degraded")), "{health}");
        let circuits = health["circuits"].as_array().unwrap();
        assert_eq!(circuits.len(), 1, "{health}");
        assert_eq!((&circuits[0]["provider"], &circuits[0]["model"]), (&json!("openai"), &model), "{health}");
        assert!((1..=60).contains(&circuits[0]["for_seconds"].as_u64().unwrap()), "{health}");
        assert_eq!(of(&health, "openai")["recent"], json!({ "minutes": 15, "requests": 3, "failed": 3 }), "{health}");
    }
}

/// OpenAI takes a key where it is only asked about, whatever its account can pay. litegen had just been told otherwise, and
/// its report called the account healthy: the runbook reads that as the end of the trouble.
#[tokio::test]
async fn health_goes_by_what_the_last_requests_met_on_a_key() {
    let broke = || json!({ "message": "You exceeded your current quota, please check your plan and billing details.", "type": "insufficient_quota", "param": null, "code": "insufficient_quota" });
    let refused = || json!({ "message": "Incorrect API key provided.", "type": "invalid_request_error", "param": null, "code": "invalid_api_key" });
    let (one, two) = (
        |uri: String| json!({ "api_key": "sk-the-only-one-7x9z", "api_base": uri }),
        |uri: String| json!({ "api_keys": "sk-the-first-aaaa,sk-the-second-bbbb", "api_base": uri }),
    );
    for (status, error, key, no_credit) in [(429, broke(), "accepted", true), (401, refused(), "refused", false)] {
        for config in [&one as &dyn Fn(String) -> Value, &two] {
            let server = openai(status, error.clone()).await;
            let app = gateway(&database().await, "openai", config(format!("{}/v1", server.uri())), |_| {}).await;
            let (code, before) = send(&app, "GET", "/health", MASTER, None).await;
            assert_eq!((code, before["status"].as_str()), (200, Some("healthy")), "{before}");
            let (answered, body) = picture(&app, FLARE).await;
            assert_eq!(answered, 424, "{body}");
            let (code, health) = send(&app, "GET", "/health", MASTER, None).await;
            let openai = of(&health, "openai");
            assert_eq!((code, health["status"].as_str(), health["circuits"].as_array().map(Vec::len)), (503, Some("degraded"), Some(0)), "{health}");
            assert_eq!(
                (openai["healthy"].as_bool(), openai["key"].as_str(), openai["no_credit"].as_bool()),
                (Some(false), Some(key), Some(no_credit)),
                "{openai}"
            );
            for one in openai["keys"].as_array().unwrap() {
                assert_eq!((one["key"].as_str(), one["no_credit"].as_bool()), (Some(key), Some(no_credit)), "{openai}");
                assert!(one["message"].as_str().is_some_and(|said| said.contains("a request")), "it says where it knows that from: {openai}");
            }

            // Topped up, or mended: the first request that is served says so.
            server.reset().await;
            let made = ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] }));
            Mock::given(method("GET"))
                .and(path("/v1/models"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "object": "list", "data": [] })))
                .mount(&server)
                .await;
            Mock::given(method("POST")).respond_with(made).mount(&server).await;
            let (answered, body) = picture(&app, FLARE).await;
            assert_eq!(answered, 200, "{body}");
            let (code, health) = send(&app, "GET", "/health", MASTER, None).await;
            assert_eq!((code, of(&health, "openai")["healthy"].as_bool()), (200, Some(true)), "{health}");
        }
    }
}

/// What passes by itself is no trouble of the account's: a vendor that is busy leaves the report as it is.
#[tokio::test]
async fn health_is_none_the_worse_for_a_vendor_that_was_busy() {
    let server = openai(429, json!({ "message": "Rate limit reached for images", "type": "requests", "code": "rate_limit_exceeded" })).await;
    let app = gateway(&database().await, "openai", at(&server), |_| {}).await;
    let (answered, body) = picture(&app, FLARE).await;
    assert_eq!(answered, 429, "{body}");
    let (code, health) = send(&app, "GET", "/health", MASTER, None).await;
    let openai = of(&health, "openai");
    assert_eq!((code, openai["healthy"].as_bool(), openai["key"].as_str()), (200, Some(true), Some("accepted")), "{health}");
    assert_eq!(openai["keys"][0]["left_alone"], Value::Null, "it is the only one, and asked all the same: {openai}");
}

// ─── The alert webhook ──────────────────────────────────────────────────────

/// Where the operator reads alerts.
async fn chat() -> Chat {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let alone = ONE.lock().await;
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
    Chat { server, _alone: alone }
}

/// Where alerts go, for one test at a time. What goes on being wrong is told of once an hour, under an id that is the same wherever
/// it is found out, and a process sends what has one id once at a time. A gateway's process has one database; the tests of this
/// program have one each, and two that were told of the same took it from each other.
struct Chat {
    server: MockServer,
    _alone: tokio::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for Chat {
    type Target = MockServer;

    fn deref(&self) -> &MockServer {
        &self.server
    }
}

async fn alerts_go_to(app: &Router, chat: &MockServer) {
    let (status, body) = send(app, "PUT", "/v1/admin/settings", MASTER, Some(json!({ "alert_webhook_url": chat.uri() }))).await;
    assert_eq!(status, 200, "{body}");
}

/// The one alert that `chat` was sent.
#[track_caller]
fn only(alerts: Vec<Value>) -> Value {
    assert_eq!(alerts.len(), 1, "{alerts:#?}");
    alerts.into_iter().next().unwrap()
}

/// What `chat` was sent: at least one alert, given the time, and whatever comes right behind it.
async fn told(chat: &MockServer) -> Vec<Value> {
    let by = Instant::now() + Duration::from_secs(5);
    while chat.received_requests().await.unwrap().is_empty() && Instant::now() < by {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    chat.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice(&r.body).unwrap()).collect()
}

/// `alert` is a message for people, that says all of `says`, and holds neither a prompt nor a key.
#[track_caller]
fn reads(alert: &Value, says: &[&str]) {
    let (slack, discord) = (alert["text"].as_str().unwrap_or_default(), alert["content"].as_str().unwrap_or_default());
    assert!(slack.starts_with("litegen: ") && discord.starts_with("litegen: "), "{alert}");
    for words in says {
        assert!(discord.contains(words), "no {words:?}: {discord}");
    }
    for secret in [PROMPT, "sk-the-gateways-own", "sk-saved"] {
        assert!(!alert.to_string().contains(secret), "{alert}");
    }
}

/// A key of the gateway's that its vendor refuses, or an account there that can't pay, is the operator's to see to, and
/// nobody told them. Once an hour is enough, however many requests it fails and on however many replicas.
#[tokio::test]
async fn the_operator_is_told_once_of_an_account_that_no_request_can_use() {
    let broke = "You exceeded your current quota, please check your plan and billing details";
    for (status, code, words, read, event) in [
        // A vendor that repeats the key: that is for nobody to read.
        (401, "invalid_api_key", "Incorrect API key provided: sk-the-gateways-own-7x9z.", "Incorrect API key provided: [key]", "vendor.key_refused"),
        (429, "insufficient_quota", broke, broke, "vendor.no_credit"),
    ] {
        let server = openai(status, json!({ "message": words, "type": code, "param": null, "code": code })).await;
        let (db, chat) = (database().await, chat().await);
        let first = gateway(&db, "openai", at(&server), |_| {}).await;
        alerts_go_to(&first, &chat).await;
        let second = gateway(&db, "openai", at(&server), |_| {}).await;
        for app in [&first, &second, &first, &second] {
            let (status, body) = picture(app, FLARE).await;
            assert!(status >= 400 && !body.to_string().contains("sk-the-gateways-own"), "{body}");
        }
        let alert = only(told(&chat).await);
        assert_eq!((alert["type"].as_str(), alert["provider"].as_str(), alert["key"].as_str()), (Some(event), Some("openai"), Some("…7x9z")), "{alert}");
        reads(&alert, &["openai", "…7x9z", read]);
    }
}

/// The same of a model that keeps failing at its vendor, once its breaker opens. A vendor may repeat what a customer asked for,
/// so the alert has its status and the request to look up, and none of its words.
#[tokio::test]
async fn the_operator_is_told_of_a_model_that_keeps_failing() {
    let picture = json!({ "model": FLARE, "prompt": PROMPT });
    let by_an_agent = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "generate_image", "arguments": picture } });
    for (route, body) in [("/v1/images/generations", picture), ("/mcp", by_an_agent)] {
        let repeats = json!({ "message": format!("The server had an error processing '{PROMPT}'"), "type": "server_error", "param": null, "code": null });
        let (server, chat) = (openai(500, repeats).await, chat().await);
        let app = gateway(&database().await, "openai", at(&server), |_| {}).await;
        // As the program serves it: every request has its id.
        let app = litegen::api::requests::noted(app, "/metrics");
        alerts_go_to(&app, &chat).await;
        let mut asked = Vec::new();
        for _ in 0..3 {
            let req = Request::post(route).header("authorization", format!("Bearer {MASTER}")).header("content-type", "application/json");
            let req = req.header("accept", "application/json, text/event-stream").header("host", "localhost");
            let answer = app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
            asked.push(answer.headers()["x-request-id"].to_str().unwrap().to_string());
            axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap();
        }
        let alert = only(told(&chat).await);
        assert_eq!(
            (alert["type"].as_str(), alert["provider"].as_str(), alert["model"].as_str()),
            (Some("vendor.failing"), Some("openai"), Some(FLARE)),
            "{alert}"
        );
        assert_eq!(alert["failures"].as_u64(), Some(2), "{alert}");
        let last = (alert["status"].as_u64(), alert["code"].as_str(), alert["request_id"].as_str());
        assert_eq!(last, (Some(500), Some("vendor_error"), Some(asked[1].as_str())), "{route}: {alert}");
        reads(&alert, &[FLARE, "HTTP 500", &asked[1]]);
        assert!(!alert.to_string().contains("The server had an error"), "{alert}");
    }
}

/// The same of a receiver that never takes what jobs send it: a customer waits for a webhook that nobody sends any more.
#[tokio::test]
async fn the_operator_is_told_of_a_receiver_that_takes_no_webhook() {
    let (receiver, chat) = (MockServer::start().await, chat().await);
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(410)).mount(&receiver).await;
    let app = gateway(&database().await, "openai", json!({ "api_key": "unused" }), |_| {}).await;
    alerts_go_to(&app, &chat).await;
    let hooked = json!({ "name": "the shop's", "webhook_url": format!("{}/hook?token=hush", receiver.uri()) });
    let (status, key) = send(&app, "POST", "/v1/keys", MASTER, Some(hooked)).await;
    assert!(status < 300, "{key}");
    let secret = key["key"].as_str().unwrap();
    for _ in 0..2 {
        let (_, clip) = send(&app, "POST", "/v1/videos/generations", secret, Some(json!({ "model": "mock/video-gen", "prompt": PROMPT }))).await;
        let clip_at = format!("/v1/videos/{}", clip["id"].as_str().unwrap_or_else(|| panic!("{clip}")));
        let by = Instant::now() + Duration::from_secs(10);
        while send(&app, "GET", &clip_at, secret, None).await.1["status"] != "completed" {
            assert!(Instant::now() < by, "{clip}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let alert = only(told(&chat).await);
    assert_eq!((alert["type"].as_str(), alert["key_id"].as_str()), (Some("webhook.failing"), key["id"].as_str()), "{alert}");
    reads(&alert, &["the shop's", "410"]);
    assert!(!alert.to_string().contains("hush"), "{alert}");
}

/// The same of a store that takes no more files: a full disk, a bucket whose key has run out. Pictures are answered all the
/// same, and nobody can fetch them again.
#[tokio::test]
async fn the_operator_is_told_when_results_cannot_be_kept() {
    let (dir, chat) = (tempfile::tempdir().unwrap(), chat().await);
    let files = dir.path().join("files");
    std::fs::create_dir(&files).unwrap();
    let app = gateway_in(&database().await, &files, "openai", json!({ "api_key": "unused" }), |_| {}).await;
    alerts_go_to(&app, &chat).await;
    std::fs::remove_dir_all(&files).unwrap();
    std::fs::write(&files, "no folder any more").unwrap();
    for _ in 0..2 {
        let (status, body) = picture(&app, "mock/image-gen").await;
        assert_eq!(status, 200, "{body}");
    }
    let alert = only(told(&chat).await);
    assert_eq!(alert["type"].as_str(), Some("storage.failing"), "{alert}");
    reads(&alert, &["can't be kept"]);
}

/// Of a bucket that refuses the alert said `S3 returned HTTP 404`, and not which bucket, where it is, or what S3 calls that.
#[tokio::test]
async fn the_operator_is_told_which_bucket_refuses_and_why() {
    let (bucket, chat) = (MockServer::start().await, chat().await);
    let xml = "<?xml version=\"1.0\"?><Error><Code>NoSuchBucket</Code><Message>The specified bucket does not exist</Message></Error>";
    Mock::given(method("PUT")).respond_with(ResponseTemplate::new(404).set_body_raw(xml, "application/xml")).mount(&bucket).await;
    let uri = bucket.uri();
    let app = gateway(&database().await, "openai", json!({ "api_key": "unused" }), |c| {
        c.image_storage.backend = "s3".into();
        c.image_storage.s3 = Some(
            serde_json::from_value(json!({
                "bucket_name": "the-studios-pictures", "region": "us-east-1", "access_key_id": "AKIATEST", "secret_access_key": "hush", "endpoint_url": uri,
            }))
            .unwrap(),
        );
    })
    .await;
    alerts_go_to(&app, &chat).await;
    let (status, body) = picture(&app, "mock/image-gen").await;
    assert_eq!(status, 200, "{body}");
    let alert = only(told(&chat).await);
    assert_eq!(alert["type"].as_str(), Some("storage.failing"), "{alert}");
    reads(&alert, &["can't be kept", "404", "NoSuchBucket", "the-studios-pictures", uri.trim_start_matches("http://")]);
    assert!(!alert.to_string().contains("X-Amz") && !alert.to_string().contains("hush"), "{alert}");
}

/// Whether alerts arrive is known before one is needed: a test one goes out when it is asked for, and the answer says what
/// its receiver said.
#[tokio::test]
async fn a_test_alert_says_whether_it_arrived() {
    let app = gateway(&database().await, "openai", json!({ "api_key": "unused" }), |_| {}).await;
    let test = async |bearer: &str| send(&app, "POST", "/v1/admin/alerts/test", bearer, None).await;
    let (status, none) = test(MASTER).await;
    assert_eq!((status, none["error"]["code"].as_str()), (400, Some("no_alert_webhook")), "{none}");

    let chat = chat().await;
    alerts_go_to(&app, &chat).await;
    let (status, sent) = test(MASTER).await;
    assert_eq!((status, sent["delivered"].as_bool(), sent["status_code"].as_u64()), (200, Some(true), Some(200)), "{sent}");
    let alert = only(told(&chat).await);
    assert_eq!(alert["type"].as_str(), Some("alert.test"), "{alert}");
    reads(&alert, &["test"]);

    let deaf = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(404).set_body_string("no_service")).mount(&deaf).await;
    alerts_go_to(&app, &deaf).await;
    let (status, sent) = test(MASTER).await;
    assert_eq!((status, sent["delivered"].as_bool(), sent["status_code"].as_u64()), (200, Some(false), Some(404)), "{sent}");
    assert!(sent["error"].as_str().unwrap_or_default().contains("no_service"), "{sent}");

    let (_, key) = send(&app, "POST", "/v1/keys", MASTER, Some(json!({ "name": "plain", "scopes": "generate,read" }))).await;
    assert_eq!(test(key["key"].as_str().unwrap()).await.0, 403);
}

// ─── A key that an organization saved itself ────────────────────────────────

/// The key that somebody saves under Providers, which is their organization's own.
const SAVED: &str = "sk-saved-on-the-page-dkey";

async fn save(g: &Gateway, who: &Person, provider: &str) {
    let saved = json!({ "provider": provider, "credentials": { "api_keys": [{ "key": SAVED }] } });
    g.person(who, "POST", &format!("/v1/orgs/{}/provider-credentials", who.org), Some(saved)).await.ok();
}

async fn tell(g: &Gateway, chat: &MockServer) {
    g.operator("PUT", "/v1/admin/settings", Some(json!({ "alert_webhook_url": chat.uri() }))).await.ok();
}

fn a_picture() -> Option<Value> {
    Some(json!({ "model": FLARE, "prompt": PROMPT, "response_format": "b64_json" }))
}

/// `provider` at `at`, with this key of the gateway's own, if any.
fn provider_at(c: &mut AppConfig, provider: &str, at: String, key: Option<&str>) {
    let mut config = json!({ "enabled": true, "api_base": at });
    if let Some(key) = key {
        config["api_key"] = key.into();
    }
    c.providers.insert(provider.into(), serde_json::from_value(config).unwrap());
    c.retries.max_retries = 0;
}

/// The entries of `provider` in a health report, by whose keys they are about.
fn by_whose(health: &Value, provider: &str) -> std::collections::BTreeMap<String, Value> {
    let entries = health["providers"].as_array().unwrap().iter().filter(|entry| entry["provider"] == provider);
    entries.map(|entry| (entry["whose"].as_str().unwrap_or("(nobody's)").to_string(), entry.clone())).collect()
}

/// The README has a vendor's key added under Providers, which is the organization's own. When its account had no credit every
/// request failed, no alert came, and the health report was good and didn't name the vendor. On a single-tenant gateway the
/// organization it runs on is its operator's. Whatever stands in `.env` behind that key is asked about beside it.
#[tokio::test]
async fn the_operator_hears_of_a_key_saved_under_providers_as_of_the_gateways() {
    let broke = ("You exceeded your current quota, please check your plan and billing details", "insufficient_quota");
    let refused = ("Incorrect API key provided", "invalid_api_key");
    for (status, (words, code), event, verdict, no_credit) in
        [(429, broke, "vendor.no_credit", "accepted", true), (401, refused, "vendor.key_refused", "refused", false)]
    {
        let server = openai(status, json!({ "message": words, "type": code, "param": null, "code": code })).await;
        for behind in [None, Some("sk-the-gateways-own-7x9z")] {
            let tweak = |c: &mut AppConfig| provider_at(c, "openai", format!("{}/v1", server.uri()), behind);
            on_each_database(Mode::SingleTenant, tweak, async |g| {
                let chat = chat().await;
                tell(g, &chat).await;
                let owner = g.sign_up("owner@example.com").await;
                save(g, &owner, "openai").await;
                for _ in 0..3 {
                    let answer = g.person(&owner, "POST", "/v1/images/generations", a_picture()).await;
                    assert_eq!(answer.said(), (424, "vendor_rejected"), "{}", answer.body);
                }
                let alert = only(told(&chat).await);
                assert_eq!(
                    (alert["type"].as_str(), alert["provider"].as_str(), alert["key"].as_str()),
                    (Some(event), Some("openai"), Some("…dkey")),
                    "{alert}"
                );
                reads(&alert, &["openai", "…dkey", "saved under Providers", words]);

                let health = g.operator("GET", "/health", None).await;
                assert_eq!((health.status, health.body["status"].as_str()), (503, Some("degraded")), "{}", health.body);
                let entries = by_whose(&health.body, "openai");
                let saved = entries.get("organization").unwrap_or_else(|| panic!("no word of it: {}", health.body));
                assert_eq!(
                    (saved["healthy"].as_bool(), saved["key"].as_str(), saved["no_credit"].as_bool()),
                    (Some(false), Some(verdict), Some(no_credit)),
                    "{saved}"
                );
                assert_eq!((saved["keys"].as_array().map(Vec::len), saved["keys"][0]["name"].as_str()), (Some(1), Some("…dkey")), "{saved}");
                assert!(saved["message"].as_str().is_some_and(|said| said.starts_with("Saved under Providers: ")), "{saved}");
                assert_eq!(entries.get("gateway").map(|own| own["healthy"].as_bool()), behind.map(|_| Some(true)), "{}", health.body);
            })
            .await;
        }
    }
}

/// What another organization's own key meets is that one's matter: a customer's, or that of a further organization on a
/// single-tenant gateway. No alert tells of it, and the health report has no word of it. And whoever's request runs on the
/// gateway's own key reads nothing of which that is.
#[tokio::test]
async fn what_another_organizations_own_key_meets_is_told_to_nobody_else() {
    let refused = json!({ "message": "Incorrect API key provided", "type": "invalid_api_key", "param": null, "code": "invalid_api_key" });
    let server = openai(401, refused).await;
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        let tweak = |c: &mut AppConfig| provider_at(c, "openai", format!("{}/v1", server.uri()), Some("sk-the-gateways-own-7x9z"));
        on_each_database(mode, tweak, async |g| {
            let chat = chat().await;
            tell(g, &chat).await;
            let ann = g.sign_up("ann@example.com").await;
            let (studio, without) = if mode == Mode::Hosted {
                (ann, g.sign_up("bob@example.com").await)
            } else {
                let made = g.person(&ann, "POST", "/v1/orgs", Some(json!({ "name": "Studio" }))).await.ok();
                (Person { org: made["id"].as_str().unwrap().to_string(), ..ann.clone() }, ann)
            };
            save(g, &studio, "openai").await;
            let theirs = g.person(&studio, "POST", "/v1/images/generations", a_picture()).await;
            assert_eq!(theirs.said(), (424, "vendor_rejected"), "{}", theirs.body);
            assert!(theirs.message().contains("the key saved under Providers (…dkey)"), "{mode:?}: {}", theirs.message());
            // Nor how they call it: who runs the gateway reads their log too, and may read there how it ends, as their Providers page shows.
            let named = json!({ "provider": "openai", "credentials": { "api_keys": [{ "key": "sk-a-studios-own-dkey", "label": "Jane's card" }] } });
            g.person(&studio, "POST", &format!("/v1/orgs/{}/provider-credentials", studio.org), Some(named)).await.ok();
            let theirs = g.person(&studio, "POST", "/v1/images/generations", a_picture()).await;
            assert!(
                theirs.message().contains("the key saved under Providers (…dkey)") && !theirs.body.to_string().contains("Jane"),
                "{mode:?}: {}",
                theirs.body
            );

            let on_the_gateways = g.person(&without, "POST", "/v1/images/generations", a_picture()).await;
            assert_eq!(on_the_gateways.said(), (424, "vendor_rejected"), "{}", on_the_gateways.body);
            for word in ["7x9z", "dkey", "saved under Providers"] {
                assert!(!on_the_gateways.body.to_string().contains(word), "{mode:?}, {word}: {}", on_the_gateways.body);
            }
            let alert = only(told(&chat).await);
            assert_eq!(alert["key"].as_str(), Some("…7x9z"), "{mode:?}: the operator hears of the gateway's alone: {alert}");
            assert!(!alert["content"].as_str().unwrap().contains("saved under Providers"), "{alert}");
            let health = g.operator("GET", "/health", None).await.body;
            assert_eq!(by_whose(&health, "openai").into_keys().collect::<Vec<_>>(), ["gateway"], "{mode:?}: {health}");
            assert!(!health.to_string().contains("dkey"), "{mode:?}: {health}");
        })
        .await;
    }
}

/// Somebody had saved a wrong key under Providers, and then put the right one into `.env`. Every request was refused as before,
/// in the vendor's words alone: which key that was, nobody said. Whatever is made, the answer and the request log say so now, and
/// the operator hears of each.
#[tokio::test]
async fn a_refusal_of_a_saved_key_says_that_it_was_that_one() {
    const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let server = MockServer::start().await;
    let refused = json!({ "error": { "message": "Incorrect API key provided", "code": "invalid_api_key" } });
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(401).set_body_json(refused)).mount(&server).await;
    let asks = [
        ("openai", "/v1/images/generations", json!({ "model": FLARE, "prompt": PROMPT })),
        ("luma", "/v1/videos/generations", json!({ "model": "luma/ray-2", "prompt": PROMPT })),
        ("meshy", "/v1/models3d/generations", json!({ "model": "meshy/meshy-7.5", "prompt": PROMPT })),
        ("fal", "/v1/images/segmentations", json!({ "model": "fal/sam-3", "image": PIXEL, "prompts": [{ "type": "point", "x": 0, "y": 0 }] })),
    ];
    let tweak = |c: &mut AppConfig| asks.iter().for_each(|(provider, ..)| provider_at(c, provider, server.uri(), Some("sk-the-gateways-own-7x9z")));
    on_each_database(Mode::SingleTenant, tweak, async |g| {
        let chat = chat().await;
        tell(g, &chat).await;
        let owner = g.sign_up("owner@example.com").await;
        for (provider, path, body) in &asks {
            for saved in [false, true] {
                if saved {
                    save(g, &owner, provider).await;
                }
                let refused = g.person(&owner, "POST", path, Some(body.clone())).await;
                assert_eq!(refused.said(), (424, "vendor_rejected"), "{provider}: {}", refused.body);
                let id = refused.body["error"]["generation_id"].as_str().unwrap_or_else(|| panic!("{}", refused.body));
                let logged = g.person(&owner, "GET", &format!("/v1/logs/{id}"), None).await.ok();
                for said in [refused.message(), logged["error"].as_str().unwrap_or_default()] {
                    assert!(said.contains("Incorrect API key provided") && !said.contains("7x9z"), "{provider}: {said}");
                    assert_eq!(said.contains("the key saved under Providers (…dkey)"), saved, "{provider}: {said}");
                }
                let vendors = refused.body["error"]["provider_error"]["message"].as_str().unwrap_or_default();
                assert!(!vendors.contains("Providers"), "{provider}: these are the vendor's words: {vendors}");
            }
        }
        let by = Instant::now() + Duration::from_secs(10);
        while told(&chat).await.len() < 2 * asks.len() && Instant::now() < by {}
        let mut keys: Vec<String> =
            told(&chat).await.iter().map(|alert| format!("{} {}", alert["provider"].as_str().unwrap(), alert["key"].as_str().unwrap())).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["fal …7x9z", "fal …dkey", "luma …7x9z", "luma …dkey", "meshy …7x9z", "meshy …dkey", "openai …7x9z", "openai …dkey"]);
    })
    .await;
}
