//! Whether a request may be sent again, said where a client looks for it: `error.retryable`, and the header
//! `x-should-retry` beside it. OpenAI's SDKs send a 408, a 409, a 429 and any 5xx again by themselves, twice, unless
//! that header says no: a picture that came late was three jobs at its vendor, each of them billed.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use litegen::config::{AppConfig, Mode};
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::testing::TestStore;
use litegen::providers::image::mock::{rate_limited_calls, slow_image_calls};
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::harness;

const MASTER: &str = "send-again-master-key";
const IMAGES: &str = "/v1/images/generations";
const VIDEOS: &str = "/v1/videos/generations";

struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or_default()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// What it says of sending the request again: in the header, and in the body where that does.
    fn again(&self) -> (Option<&str>, Option<bool>) {
        (self.header("x-should-retry"), self.body["error"]["retryable"].as_bool())
    }
}

async fn send(app: &Router, verb: &str, uri: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Answer {
    let mut req = Request::builder().method(verb).uri(uri).header("content-type", "application/json");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let resp = app.clone().oneshot(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 32 << 20).await.unwrap();
    Answer { status, headers, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) }
}

/// Sent as OpenAI's SDKs send it (7.82 for TypeScript, 3.76 for Python): up to twice more, where the header says so, or
/// where there is none, by the status. The last answer, and how often it was sent.
async fn as_openais_sdk_sends(app: &Router, uri: &str, body: &Value) -> (Answer, u32) {
    let mut sent = 0;
    loop {
        sent += 1;
        let answer = send(app, "POST", uri, &[], Some(body)).await;
        let again = match answer.header("x-should-retry") {
            Some(said) => said == "true",
            None => matches!(answer.status, 408 | 409 | 429) || answer.status >= 500,
        };
        if !again || sent > 2 {
            return (answer, sent);
        }
    }
}

/// A vendor that didn't answer in time may still make the picture, and bill it. So nobody is told to send it again,
/// whether or not it is delivered later.
#[tokio::test]
async fn a_picture_that_comes_late_is_one_job_at_its_vendor() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |c| c.server.vendor_timeout_secs = Some(1)).await;
    let prompt = "a lighthouse that takes its time";
    let (answer, sent) = as_openais_sdk_sends(&app, IMAGES, &json!({ "model": "mock/slow-image", "prompt": prompt })).await;
    assert_eq!((answer.status, answer.code()), (504, "vendor_timeout"), "{}", answer.body);
    assert_eq!((sent, slow_image_calls(prompt)), (1, 1), "the vendor was sent it again");
    assert_eq!(answer.again(), (Some("false"), Some(false)), "{}", answer.body);

    let (answer, sent) = as_openais_sdk_sends(&app, IMAGES, &json!({ "model": "mock/priced-image", "prompt": "a lighthouse job_ms=60000" })).await;
    assert_eq!((answer.status, answer.code(), sent), (504, "vendor_timeout", 1), "{}", answer.body);
    assert!(answer.body["error"]["generation_id"].is_string(), "{}", answer.body);
    assert_eq!(answer.again(), (Some("false"), Some(false)), "{}", answer.body);
}

/// A litegen with a master key, whose fal refuses one model's requests and fails for another's.
async fn gateway(tweak: impl FnOnce(&mut AppConfig)) -> (Router, Arc<SqliteDatabase>, MockServer) {
    let fal = MockServer::start().await;
    let refusal = json!({ "detail": [{ "loc": ["body", "prompt"], "msg": "flagged by the safety checker", "type": "content_policy_violation" }] });
    Mock::given(method("POST")).and(path("/fal-ai/flux/dev")).respond_with(ResponseTemplate::new(422).set_body_json(refusal)).mount(&fal).await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(503).set_body_json(json!({ "detail": "overloaded" }))).mount(&fal).await;
    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let at = fal.uri();
    let settings = move |c: &mut AppConfig| {
        c.providers.insert("fal".into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": at })).unwrap());
        c.server.vendor_timeout_secs = Some(1);
        c.retries.max_retries = 0;
        tweak(c);
    };
    (harness::app_over_with(db.clone(), &dir, settings, Some(MASTER), Mode::SingleTenant).await, db, fal)
}

/// A key of its own, made with `extra` fields: its id and its secret.
async fn key(app: &Router, name: &str, extra: Value) -> (String, String) {
    let mut body = json!({ "name": name, "scopes": "generate,read" });
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let made = send(app, "POST", "/v1/keys", &[("authorization", &bearer(MASTER))], Some(&body)).await;
    assert!(made.status < 300, "{}", made.body);
    (made.body["id"].as_str().unwrap().to_string(), made.body["key"].as_str().unwrap().to_string())
}

fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

/// `prompt`'s slow picture, asked for by somebody else until its vendor's time is up: from the moment the vendor has it.
async fn a_slow_picture_under_way(app: &Router, prompt: &'static str, headers: &[(&'static str, String)]) -> tokio::task::JoinHandle<Answer> {
    let (app, headers) = (app.clone(), headers.to_vec());
    let task = tokio::spawn(async move {
        let headers: Vec<(&str, &str)> = headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
        send(&app, "POST", IMAGES, &headers, Some(&json!({ "model": "mock/slow-image", "prompt": prompt }))).await
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while slow_image_calls(prompt) == 0 {
        assert!(Instant::now() < deadline, "the vendor never got the call");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    task
}

/// Every error says it, one way or the other, in one voice: the body where it says anything, and the header always. What
/// went well says nothing.
#[tokio::test]
async fn every_error_says_whether_to_send_the_request_again() {
    let (app, _db, _fal) = gateway(|_| {}).await;
    let auth = bearer(MASTER);
    let image = |model: &str, prompt: &str| json!({ "model": model, "prompt": prompt });
    let ask = async |verb: &str, uri: &str, headers: &[(&str, &str)], body: Option<Value>| {
        let headers: Vec<(&str, &str)> = [("authorization", auth.as_str())].into_iter().chain(headers.iter().copied()).collect();
        send(&app, verb, uri, &headers, body.as_ref()).await
    };
    let limited = image("mock/rate-limited-image", "every error wait=2000000");
    for (verb, uri, body, status, code, header, in_body) in [
        ("POST", IMAGES, Some(limited), 429, "vendor_error", "true", Some(true)),
        ("POST", IMAGES, Some(image("fal/flux-2-pro", "a fox")), 502, "vendor_error", "true", Some(true)),
        ("POST", IMAGES, Some(image("fal/flux-dev", "a fox")), 400, "vendor_rejected", "false", Some(false)),
        ("POST", IMAGES, Some(image("nobody/nothing", "a fox")), 404, "model_not_found", "false", None),
        ("POST", IMAGES, Some(image("mock/image-gen", "")), 400, "prompt_required", "false", None),
        ("GET", "/v1/generations/nobodys", None, 404, "generation_not_found", "false", None),
        ("GET", "/v1/no-such-thing", None, 404, "unknown_route", "false", None),
        ("DELETE", "/v1/models", None, 405, "method_not_allowed", "false", None),
    ] {
        let answer = ask(verb, uri, &[], body).await;
        assert_eq!((answer.status, answer.code()), (status, code), "{verb} {uri}: {}", answer.body);
        assert_eq!(answer.again(), (Some(header), in_body), "{code}: {}", answer.body);
    }

    let first = image("mock/image-gen", "a key's first request");
    let made = ask("POST", IMAGES, &[("idempotency-key", "sent-again-1")], Some(first)).await;
    assert_eq!((made.status, made.header("x-should-retry")), (200, None), "{}", made.body);
    let reused = ask("POST", IMAGES, &[("idempotency-key", "sent-again-1")], Some(image("mock/image-gen", "another"))).await;
    assert_eq!((reused.status, reused.code(), reused.header("x-should-retry")), (409, "idempotency_key_reused", Some("false")), "{}", reused.body);

    let headers = [("authorization", auth.clone()), ("idempotency-key", "sent-again-2".to_string())];
    let running = a_slow_picture_under_way(&app, "a key still in use", &headers).await;
    let early = ask("POST", IMAGES, &[("idempotency-key", "sent-again-2")], Some(image("mock/slow-image", "a key still in use"))).await;
    assert_eq!((early.status, early.code(), early.header("x-should-retry")), (409, "idempotency_request_in_progress", Some("true")), "{}", early.body);
    assert!(early.header("retry-after").is_some());
    // What a key's record plays back says what the first answer did.
    let late = running.await.unwrap();
    let again = ask("POST", IMAGES, &[("idempotency-key", "sent-again-2")], Some(image("mock/slow-image", "a key still in use"))).await;
    assert_eq!((late.status, again.status, again.header("idempotent-replayed")), (504, 504, Some("true")), "{}", again.body);
    assert_eq!((late.again(), again.again()), ((Some("false"), Some(false)), (Some("false"), Some(false))), "{}", again.body);
}

/// The refusals most worth another try say so, and when: too many requests a minute, too many at once, no room.
#[tokio::test]
async fn a_refusal_that_passes_says_so_and_when() {
    let (app, _db, _fal) = gateway(|c| c.backpressure.max_in_flight = 2).await;
    let picture = json!({ "model": "mock/image-gen", "prompt": "a fox" });
    let worth_another_try = |answer: &Answer, status: u16, code: &str| {
        assert_eq!((answer.status, answer.code()), (status, code), "{}", answer.body);
        assert_eq!(answer.again(), (Some("true"), Some(true)), "{code}: {}", answer.body);
        let wait: u64 = answer.header("retry-after").unwrap_or_else(|| panic!("{code} doesn't say when")).parse().unwrap();
        assert!((1..=60).contains(&wait), "{code}: {wait} s");
    };

    let (_, slow) = key(&app, "one a minute", json!({ "rpm_limit": 1 })).await;
    let slow = bearer(&slow);
    assert_eq!(send(&app, "POST", IMAGES, &[("authorization", &slow)], Some(&picture)).await.status, 200);
    worth_another_try(&send(&app, "POST", IMAGES, &[("authorization", &slow)], Some(&picture)).await, 429, "rate_limit_exceeded");

    let (id, one) = key(&app, "one at a time", json!({})).await;
    let limits = send(&app, "PUT", &format!("/v1/keys/{id}/limits"), &[("authorization", &bearer(MASTER))], Some(&json!({ "max_parallel_requests": 1 }))).await;
    assert_eq!(limits.status, 200, "{}", limits.body);
    let one = bearer(&one);
    let running = a_slow_picture_under_way(&app, "the one at a time", &[("authorization", one.clone())]).await;
    worth_another_try(&send(&app, "POST", IMAGES, &[("authorization", &one)], Some(&picture)).await, 429, "parallel_limit_exceeded");
    // Beside it, one more fills the server.
    let another = a_slow_picture_under_way(&app, "the other one", &[("authorization", bearer(MASTER))]).await;
    worth_another_try(&send(&app, "POST", IMAGES, &[("authorization", &bearer(MASTER))], Some(&picture)).await, 503, "server_at_capacity");
    let _ = (running.await, another.await);
}

/// A job that its vendor took and litegen couldn't write down is billed. Sent again, it is a second one.
#[tokio::test]
async fn a_job_that_could_not_be_recorded_is_not_to_be_sent_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let db = Arc::new(SqliteDatabase::connect(&file).await.unwrap());
    let raw = sqlx::SqlitePool::connect(&file).await.unwrap();
    sqlx::query("CREATE TRIGGER refuse_generations BEFORE INSERT ON generations BEGIN SELECT RAISE(ABORT, 'disk full'); END;").execute(&raw).await.unwrap();
    let app = harness::app_over(db, dir.path(), |_| {}).await;
    let (answer, sent) = as_openais_sdk_sends(&app, VIDEOS, &json!({ "model": "mock/held-video", "prompt": "a wave" })).await;
    assert_eq!((answer.status, answer.code(), sent), (500, "generation_record_failed", 1), "{}", answer.body);
    assert_eq!(answer.again(), (Some("false"), Some(false)), "{}", answer.body);
}

/// A failure that may pass, and of which the vendor made nothing, leaves its key for the next try, which is how people
/// are told to send one. It was answered again for 24 hours, while the same request under a new key went through. The
/// vendor's word on the request itself is still played back.
#[tokio::test]
async fn a_failure_that_may_pass_does_not_spend_its_key() {
    let (app, db, fal) = gateway(|_| {}).await;
    let auth = bearer(MASTER);
    let sent = async |key: &str, body: &Value| send(&app, "POST", IMAGES, &[("authorization", &auth), ("idempotency-key", key)], Some(body)).await;
    let prompt = "a key kept wait=2000000";
    let limited = json!({ "model": "mock/rate-limited-image", "prompt": prompt });
    let first = sent("kept-1", &limited).await;
    assert_eq!((first.status, first.code()), (429, "vendor_error"), "{}", first.body);
    let second = sent("kept-1", &limited).await;
    assert_eq!((second.status, second.header("idempotent-replayed")), (200, None), "{}", second.body);
    let third = sent("kept-1", &limited).await;
    assert_eq!((third.status, third.header("idempotent-replayed")), (200, Some("true")), "what came of it is played back");
    assert_eq!(rate_limited_calls(prompt), 2);
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), 2, "each try is in the log, the third is none");

    let overloaded = json!({ "model": "fal/flux-2-pro", "prompt": "a fox" });
    let refused = json!({ "model": "fal/flux-dev", "prompt": "a fox" });
    for (key, body, status, replayed) in [("kept-2", &overloaded, 502, None), ("spent-1", &refused, 400, Some("true"))] {
        let before = fal.received_requests().await.unwrap().len();
        assert_eq!(sent(key, body).await.status, status);
        let again = sent(key, body).await;
        assert_eq!((again.status, again.header("idempotent-replayed")), (status, replayed), "{}", again.body);
        let asked = fal.received_requests().await.unwrap().len() - before;
        assert_eq!(asked, if replayed.is_some() { 1 } else { 2 }, "{key}");
    }
}

/// Asking how a job is doing takes nothing of the requests that a key may send a minute. Each job that runs is asked
/// about thirty times a minute, so two of them took a key's whole allowance, and every new picture was refused.
#[tokio::test]
async fn asking_about_a_job_takes_nothing_of_what_a_key_may_send() {
    let (app, _db, _fal) = gateway(|_| {}).await;
    let (_, secret) = key(&app, "four a minute", json!({ "rpm_limit": 4 })).await;
    let auth = bearer(&secret);
    let ask = async |verb: &str, uri: &str, body: Option<&Value>| send(&app, verb, uri, &[("authorization", &auth)], body).await;
    let clip = json!({ "model": "mock/held-video", "prompt": "a wave" });
    let job = ask("POST", VIDEOS, Some(&clip)).await;
    assert_eq!((job.status, job.header("x-ratelimit-remaining")), (200, Some("3")), "{}", job.body);
    let id = job.body["id"].as_str().unwrap().to_string();
    let mut asked = 0;
    for _ in 0..8 {
        for uri in [format!("/v1/videos/{id}"), format!("/v1/generations/{id}")] {
            let state = ask("GET", &uri, None).await;
            assert_eq!(state.status, 200, "after {asked} questions: {}", state.body);
            // What is left for new ones.
            assert_eq!((state.header("x-ratelimit-limit"), state.header("x-ratelimit-remaining")), (Some("4"), Some("3")), "{uri}");
            asked += 1;
        }
    }
    // A list is a request like any other.
    let list = ask("GET", "/v1/generations", None).await;
    assert_eq!((list.status, list.header("x-ratelimit-remaining")), (200, Some("2")), "{}", list.body);
    for _ in 0..2 {
        assert_eq!(ask("POST", VIDEOS, Some(&clip)).await.status, 200);
    }
    let over = ask("POST", VIDEOS, Some(&clip)).await;
    assert_eq!((over.status, over.code()), (429, "rate_limit_exceeded"), "{}", over.body);

    // Asking has a bound of its own, ten times as high.
    let refused = loop {
        let state = ask("GET", &format!("/v1/videos/{id}"), None).await;
        if state.status != 200 {
            break state;
        }
        asked += 1;
        assert!(asked < 60, "nothing holds back who asks without end");
    };
    assert!(asked >= 40, "refused after {asked} questions");
    assert_eq!((refused.status, refused.code(), refused.again()), (429, "rate_limit_exceeded", (Some("true"), Some(true))), "{}", refused.body);
    assert!(refused.header("retry-after").is_some());
}

/// While the database is away, nothing has been asked of a vendor and nobody's sign-in is wrong: each is told when to ask again.
/// What may be sent again without a second thought says so: a picture that no vendor has heard of, and whatever only reads.
/// A change may have been made just before the database went, and nobody can tell.
#[tokio::test]
async fn while_the_database_is_away_a_request_may_be_sent_again() {
    use litegen::db::DatabaseStore;
    let (app, db, _fal) = gateway(|_| {}).await;
    let (_, of_a_key) = key(&app, "somebody", json!({})).await;
    DatabaseStore::close(&*db).await;
    let (master, a_key) = (bearer(MASTER), bearer(&of_a_key));
    let (master, a_key) = (master.as_str(), a_key.as_str());
    let picture = json!({ "model": "mock/image-gen", "prompt": "a fox" });
    let clip = json!({ "model": "mock/video-gen", "prompt": "a fox" });
    let person = json!({ "email": "ann@example.com", "password": "a-long-test-password-1" });
    let another = json!({ "name": "one more" });
    let asked = [
        ("POST", IMAGES, Some(master), Some(&picture), "true"),
        ("POST", IMAGES, Some(a_key), Some(&picture), "true"),
        ("POST", VIDEOS, Some(master), Some(&clip), "true"),
        ("POST", "/v1/images/cost", Some(master), Some(&picture), "true"),
        ("GET", "/v1/models", Some(master), None, "true"),
        ("GET", "/v1/keys", Some(master), None, "true"),
        ("GET", "/v1/logs", Some(master), None, "true"),
        ("GET", "/v1/spend/report", Some(master), None, "true"),
        ("DELETE", "/v1/keys/0b9f3c3e-2f0a-4a7e-9d53-1f1c5a1f0b11", Some(master), None, "true"),
        ("POST", "/v1/keys", Some(master), Some(&another), "false"),
        ("POST", "/v1/auth/login", None, Some(&person), "false"),
        ("POST", "/v1/auth/signup", None, Some(&person), "false"),
        ("GET", "/v1/auth/invitations/some-token", None, None, "true"),
    ];
    let mut wrong = Vec::new();
    for (verb, uri, authorization, body, again) in asked {
        let headers: Vec<(&str, &str)> = authorization.map(|key| ("authorization", key)).into_iter().collect();
        let answer = send(&app, verb, uri, &headers, body).await;
        let said = (answer.status, answer.code(), answer.header("x-should-retry"), answer.header("retry-after").is_some());
        if said != (503, "service_unavailable", Some(again), true) {
            wrong.push(format!("{verb} {uri} ({}): {said:?}: {}", if authorization == Some(master) { "master key" } else { "others" }, answer.body));
        }
        // What the body says of it, where it says something, is no other thing.
        assert!(answer.again().1.is_none_or(|said| said.to_string() == again), "{verb} {uri}: {}", answer.body);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
