//! A pool of a provider's keys, one or more of which can't be used: revoked, unpaid, or sent all they take for now. What
//! its good keys can serve is served, whichever key had the turn, and a bad one is left alone for a while.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use base64::Engine as _;
use litegen::api::middleware::DEFAULT_ORG_ID;
use litegen::config::{AppConfig, Mode};
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

use crate::{harness, people};

/// A vendor with an account per key, each of which answers in a way of its own, by the key's first word: as OpenAI does.
#[derive(Clone, Default)]
struct Accounts(Arc<Mutex<Vec<String>>>);

impl Accounts {
    async fn start(&self) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(self.clone()).mount(&server).await;
        server
    }

    /// The keys its calls came on, in order.
    fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// How many calls came on each key, by its first word.
    fn asked(&self) -> BTreeMap<String, usize> {
        let mut asked = BTreeMap::new();
        for key in self.calls() {
            *asked.entry(key.split('-').next().unwrap().to_string()).or_default() += 1;
        }
        asked
    }
}

impl Respond for Accounts {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let auth = request.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
        let key = auth.trim_start_matches("Bearer ").to_string();
        let mut calls = self.0.lock().unwrap();
        let first = !calls.contains(&key);
        calls.push(key.clone());
        let refused = |status: u16, code: &str, message: &str| {
            ResponseTemplate::new(status).set_body_json(json!({ "error": { "message": message, "type": "invalid_request_error", "param": null, "code": code } }))
        };
        let made = || ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] }));
        match key.split('-').next().unwrap() {
            "revoked" => refused(401, "invalid_api_key", "Incorrect API key provided."),
            "unpaid" => refused(400, "billing_hard_limit_reached", "Billing hard limit has been reached."),
            "broke" => refused(429, "insufficient_quota", "You exceeded your current quota, please check your plan and billing details."),
            "busy" => refused(429, "rate_limit_exceeded", "Rate limit reached.").insert_header("retry-after", "20"),
            "soon" if first => refused(429, "rate_limit_exceeded", "Rate limit reached.").insert_header("retry-after", "1"),
            "strict" => ResponseTemplate::new(400).set_body_json(json!({ "error": {
                "message": "Your request was rejected by the safety system.", "type": "image_generation_user_error", "param": null,
                "code": "moderation_blocked", "moderation_details": { "moderation_stage": "input", "categories": ["violence"] },
            }})),
            "abroad" => refused(403, "unsupported_country_region_territory", "Country, region, or territory not supported"),
            _ => made(),
        }
    }
}

const MODEL: &str = "openai/gpt-image-2.6-flare";

async fn database() -> Arc<SqliteDatabase> {
    Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap())
}

/// A litegen whose OpenAI is `vendor`, called on the gateway's own `keys`.
async fn gateway(db: &Arc<SqliteDatabase>, vendor: &MockServer, keys: &str, tweak: impl FnOnce(&mut AppConfig)) -> Router {
    let dir = tempfile::tempdir().unwrap().keep();
    let config = json!({ "enabled": true, "api_keys": keys, "api_base": format!("{}/v1", vendor.uri()) });
    harness::app_and_state_over_with(db.clone(), &dir, |cfg| {
        cfg.providers.insert("openai".into(), serde_json::from_value(config).unwrap());
        cfg.retries.backoff_ms = 1;
        tweak(cfg);
    })
    .await
    .0
}

fn a_lighthouse() -> Value {
    json!({ "model": MODEL, "prompt": "a lighthouse", "response_format": "b64_json" })
}

async fn picture(app: &Router) -> (u16, Value) {
    let (status, _, body) = picture_with(app, &[]).await;
    (status, body)
}

async fn picture_with(app: &Router, headers: &[(&str, &str)]) -> (u16, axum::http::HeaderMap, Value) {
    let mut req = Request::post("/v1/images/generations").header("content-type", "application/json");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let resp = app.clone().oneshot(req.body(Body::from(a_lighthouse().to_string())).unwrap()).await.unwrap();
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 32 << 20).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// `keys` as the names in them say, made this test's own: a pool's place in its rotation is kept by its keys.
fn own(keys: &str, test: &str) -> String {
    let named = |key: &str| match key.split_once(':') {
        Some((name, weight)) => format!("{name}-{test}:{weight}"),
        None => format!("{key}-{test}"),
    };
    keys.split(',').map(named).collect::<Vec<_>>().join(",")
}

/// Whatever stands beside it in the pool, and however heavy, a good key serves every request, and the vendor is asked on
/// a bad one once: then it rests. With one bad key of two, every second request was refused, and with a heavier one the
/// provider's breaker opened before the good key was asked at all.
#[tokio::test]
async fn a_bad_key_fails_no_request_that_a_good_one_can_serve() {
    for keys in [
        "good",
        "revoked,good",
        "unpaid,good",
        "broke,good",
        "busy,good",
        "revoked:5,good",
        "broke:3,good",
        "revoked,unpaid:2,busy,broke,good",
    ] {
        let vendor = Accounts::default();
        let server = vendor.start().await;
        let app = gateway(&database().await, &server, &own(keys, &format!("table-{}", keys.len())), |_| {}).await;
        for n in 1..=12 {
            let (status, body) = picture(&app).await;
            assert_eq!(status, 200, "{keys}, request {n}: {body}");
        }
        let expected: BTreeMap<String, usize> =
            keys.split(',').map(|key| key.split(':').next().unwrap()).map(|name| (name.to_string(), if name == "good" { 12 } else { 1 })).collect();
        assert_eq!(vendor.asked(), expected, "{keys}");
    }
}

/// An organization's own keys are a pool like the gateway's, and no breaker stands behind them.
#[tokio::test]
async fn an_organizations_bad_key_fails_none_of_its_requests_either() {
    let secret = [9u8; 32];
    for keys in ["revoked,good", "busy,good", "unpaid,good"] {
        let (vendor, db) = (Accounts::default(), database().await);
        let server = vendor.start().await;
        let stored = json!({ "api_keys": own(keys, "org") }).to_string();
        let (ciphertext, nonce) = litegen::auth::secrets::encrypt(&secret, stored.as_bytes()).unwrap();
        db.upsert_org_provider_credential(DEFAULT_ORG_ID, "openai", &ciphertext, &nonce, None).await.unwrap();
        let app = gateway(&db, &server, "revoked-the-gateways", |cfg| {
            cfg.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode(secret));
        })
        .await;
        for n in 1..=10 {
            let (status, body) = picture(&app).await;
            assert_eq!(status, 200, "{keys}, request {n}: {body}");
        }
        assert_eq!(vendor.asked().values().sum::<usize>(), 11, "{keys}: {:?}", vendor.calls());
        assert!(vendor.calls().iter().all(|key| !key.contains("gateways")), "{:?}", vendor.calls());
    }
}

/// A request refused for what it asks, or for where the server stands, is asked on one key: any other would hear the
/// same.
#[tokio::test]
async fn a_refusal_of_the_request_walks_through_no_other_key() {
    for (keys, status) in [("strict,strict-two", 400), ("abroad,abroad-two", 424)] {
        let vendor = Accounts::default();
        let server = vendor.start().await;
        let app = gateway(&database().await, &server, &own(keys, "refused"), |_| {}).await;
        for _ in 0..4 {
            let (answered, body) = picture(&app).await;
            assert_eq!((answered, body["error"]["code"].as_str()), (status, Some("vendor_rejected")), "{keys}: {body}");
        }
        assert_eq!(vendor.calls().len(), 4, "{keys}: {:?}", vendor.calls());
    }
}

/// With every key busy the request waits as before, for the first of them to have room again.
#[tokio::test]
async fn with_every_key_busy_a_request_waits_for_the_first_that_has_room_again() {
    let vendor = Accounts::default();
    let server = vendor.start().await;
    let app = gateway(&database().await, &server, "soon-a,soon-b", |_| {}).await;
    let begun = Instant::now();
    let (status, body) = picture(&app).await;
    assert_eq!(status, 200, "{body}");
    assert!(begun.elapsed() >= Duration::from_millis(900), "asked again after {:?}", begun.elapsed());
    assert_eq!(vendor.calls(), ["soon-a", "soon-b", "soon-a"], "the second key at once, and then the one that rested longest");
}

/// With no good key at all, each is asked once for a request, the answer says whose trouble it is, and after a few the
/// provider is left alone.
#[tokio::test]
async fn with_no_good_key_the_provider_is_left_alone_after_a_few_requests() {
    let vendor = Accounts::default();
    let server = vendor.start().await;
    let app = gateway(&database().await, &server, "revoked-x,unpaid-x", |cfg| cfg.circuit_breaker.threshold = 3).await;
    let mut answers = Vec::new();
    for _ in 0..5 {
        let (status, body) = picture(&app).await;
        answers.push((status, body["error"]["code"].as_str().unwrap_or_default().to_string()));
    }
    let (refused, open) = ((424, "vendor_rejected".to_string()), (503, "circuit_open".to_string()));
    assert_eq!(answers, [refused.clone(), refused.clone(), refused, open.clone(), open], "{:?}", vendor.calls());
    assert_eq!(vendor.asked(), BTreeMap::from([("revoked".to_string(), 3), ("unpaid".to_string(), 3)]));
}

/// With one key, or none that has room, the answer says when the first has room again, as its vendor said it.
#[tokio::test]
async fn a_vendors_busy_says_when_to_come_back() {
    for keys in ["busy", "revoked,busy"] {
        let vendor = Accounts::default();
        let server = vendor.start().await;
        let app = gateway(&database().await, &server, &own(keys, "later"), |_| {}).await;
        let (status, headers, body) = picture_with(&app, &[]).await;
        assert_eq!((status, body["error"]["code"].as_str(), body["error"]["retryable"].as_bool()), (429, Some("vendor_error"), Some(true)), "{keys}: {body}");
        let wait: u64 = headers.get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or_default();
        assert!((15..=20).contains(&wait), "{keys}: Retry-After {wait}");
    }
}

/// An account that is out of credit is no limit that passes in a moment, whatever status its vendor gives it. And the
/// request can be sent again with its `Idempotency-Key` once the account is put right: nothing was made.
#[tokio::test]
async fn an_account_in_trouble_is_not_the_callers_and_spends_no_idempotency_key() {
    for name in ["revoked", "unpaid", "broke"] {
        let vendor = Accounts::default();
        let server = vendor.start().await;
        let app = gateway(&database().await, &server, &own(name, "spends-none"), |_| {}).await;
        for n in 1..=2 {
            let (status, headers, body) = picture_with(&app, &[("idempotency-key", "one-picture")]).await;
            let error = &body["error"];
            assert_eq!((status, error["code"].as_str(), error["retryable"].as_bool()), (424, Some("vendor_rejected"), Some(false)), "{name}: {body}");
            assert!(!headers.contains_key("idempotent-replayed"), "{name}");
            assert_eq!(vendor.calls().len(), n, "{name}");
        }
    }
}

/// What a vendor says of the gateway's own account is for its operator: whose it is, how much of it is left. It read to
/// a customer like a bill of their own. They learn that the account can't be used now, from the answer and from their log.
#[tokio::test]
async fn a_customer_reads_nothing_of_the_gateways_own_account() {
    for (name, status, vendors_words) in [("revoked", 424, "Incorrect API key"), ("broke", 424, "exceeded your current quota"), ("busy", 429, "Rate limit reached")] {
        let vendor = Accounts::default();
        let server = vendor.start().await;
        let config = json!({ "enabled": true, "api_keys": own(name, "hosted"), "api_base": format!("{}/v1", server.uri()) });
        let tweak = |cfg: &mut AppConfig| {
            cfg.providers.insert("openai".into(), serde_json::from_value(config.clone()).unwrap());
            cfg.retries.max_retries = 0;
        };
        people::on_each_database(Mode::Hosted, tweak, async |g| {
            let ann = g.sign_up("ann@example.com").await;
            let (_, key) = g.key_of(&ann).await;
            let refused = g.bearer(&key, "POST", "/v1/images/generations", Some(a_lighthouse())).await;
            let logged = g.bearer(&key, "GET", "/v1/logs?per_page=5", None).await.ok();
            assert_eq!(refused.status, status, "{name}: {}", refused.body);
            assert_eq!(logged["data"].as_array().map(Vec::len), Some(1), "{logged}");
            for said in [refused.message(), logged["data"][0]["error"].as_str().unwrap_or_default()] {
                assert!(said.contains("the gateway's account at openai"), "{name}: {said}");
            }
            for told in [&refused.body, &logged] {
                assert!(!told.to_string().contains(vendors_words), "{name}: {told}");
            }
        })
        .await;
    }
}

/// The mock calls no vendor and asks for no key, so that it has no next one to go to, whatever is stored for it: its limit
/// ends the request, as a key that its operator took out of the pool meanwhile does.
#[tokio::test]
async fn a_refusal_on_a_key_that_nobody_knows_ends_the_request() {
    let (secret, db) = ([9u8; 32], database().await);
    let (ciphertext, nonce) = litegen::auth::secrets::encrypt(&secret, json!({ "api_keys": "one-key,another-key" }).to_string().as_bytes()).unwrap();
    db.upsert_org_provider_credential(DEFAULT_ORG_ID, "mock", &ciphertext, &nonce, None).await.unwrap();
    let app = gateway(&db, &Accounts::default().start().await, "unused", |cfg| {
        cfg.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode(secret));
        cfg.retries.max_retries = 0;
    })
    .await;
    let prompt = "a lighthouse with no key to it";
    let body = json!({ "model": "mock/rate-limited-image", "prompt": prompt });
    let req = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(10), app.oneshot(req)).await.expect("it goes round and round").unwrap();
    assert_eq!((answer.status().as_u16(), litegen::providers::image::mock::rate_limited_calls(prompt)), (429, 1));
}
