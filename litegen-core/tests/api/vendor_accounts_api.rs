//! What a gateway's operator learns when a vendor account, a model, a receiver of webhooks or the store of its files is in
//! trouble: from `GET /health`, and without asking, from the alert webhook.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use harness::ReplicaOptions;
use litegen::config::AppConfig;
use litegen::db::sqlite::SqliteDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

use crate::harness;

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

// ─── The alert webhook ──────────────────────────────────────────────────────

/// Where the operator reads alerts.
async fn chat() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
    server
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
    for secret in [PROMPT, "sk-the-gateways-own"] {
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

/// The same of a model that keeps failing at its vendor, once its breaker opens.
#[tokio::test]
async fn the_operator_is_told_of_a_model_that_keeps_failing() {
    let (server, chat) = (openai(500, broken()).await, chat().await);
    let app = gateway(&database().await, "openai", at(&server), |_| {}).await;
    alerts_go_to(&app, &chat).await;
    for expected in [502, 502, 503] {
        assert_eq!(picture(&app, FLARE).await.0, expected);
    }
    let alert = only(told(&chat).await);
    assert_eq!((alert["type"].as_str(), alert["provider"].as_str(), alert["model"].as_str()), (Some("vendor.failing"), Some("openai"), Some(FLARE)), "{alert}");
    assert_eq!(alert["failures"].as_u64(), Some(2), "{alert}");
    reads(&alert, &[FLARE, "The server had an error while processing your request."]);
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
