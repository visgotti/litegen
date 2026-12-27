//! One vendor key per job. A provider's pool
//! may hold keys of several accounts, and a vendor knows a job, or a file it
//! was sent, only on the account that made it. So everything litegen does for
//! one job goes out on the key that started it: the uploads and the checks
//! before the submit, the submit, every poll and the cancel, on this replica
//! and after a restart.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use litegen::api::middleware::DEFAULT_ORG_ID;
use litegen::config::{AppConfig, DeploymentConfig, ModelRouteConfig};
use litegen::db::prelude::*;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

use crate::harness;

type State = Arc<litegen::api::middleware::AppState>;

/// A vendor with an account per key. Each account knows only the jobs and the
/// files it was sent; asked about another's it answers as vendors do, 404 on a
/// poll and 400 on a request that names it. One answer carries the fields of
/// every vendor these tests stand in for (fal, Tripo, Luma).
#[derive(Clone, Default)]
struct Accounts(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    /// The jobs and files made, each with the key that made it and the path
    /// it was made at.
    made: Vec<(String, String, String)>,
    /// Every call as `METHOD path`, with its key.
    calls: Vec<(String, String)>,
    /// The calls that named something another account made.
    strangers: Vec<String>,
    /// Creates still to be turned away with a 429.
    busy: usize,
    /// The keys it doesn't take for now.
    refused: Vec<String>,
}

impl Accounts {
    async fn start(&self) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(self.clone()).mount(&server).await;
        server
    }

    fn calls(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().calls.clone()
    }

    /// The keys the creates went out on, in order.
    fn submits(&self) -> Vec<String> {
        self.calls().into_iter().filter(|(call, _)| call.starts_with("POST")).map(|(_, key)| key).collect()
    }

    /// Fails with every call that reached an account that knew nothing of
    /// what it named, and says how many calls there were.
    fn each_stayed_on_its_account(&self) -> usize {
        let (strangers, calls) = {
            let seen = self.0.lock().unwrap();
            (seen.strangers.clone(), seen.calls.clone())
        };
        assert!(strangers.is_empty(), "asked on another account's key: {strangers:#?}\nof {calls:#?}");
        calls.len()
    }
}

impl Respond for Accounts {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let mut seen = self.0.lock().unwrap();
        let auth = request.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
        let key = auth.rsplit(' ').next().unwrap_or("").to_string();
        let path = request.url.path().to_string();
        let call = format!("{} {path}", request.method);
        seen.calls.push((call.clone(), key.clone()));
        if seen.refused.contains(&key) {
            return ResponseTemplate::new(401).set_body_json(json!({ "detail": "Invalid key" }));
        }
        let named = format!("{path}?{} {}", request.url.query().unwrap_or(""), String::from_utf8_lossy(&request.body));
        let known = seen.made.iter().find(|(id, ..)| named.contains(id.as_str())).cloned();
        if known.as_ref().is_some_and(|(_, owner, _)| *owner != key) {
            seen.strangers.push(format!("{call} on {key}"));
            let status = if request.method.as_str() == "POST" { 400 } else { 404 };
            return ResponseTemplate::new(status).set_body_json(json!({
                "code": 2001, "message": "not found on this account",
                "detail": "The request does not exist, or it belongs to a different account.",
            }));
        }
        match request.method.as_str() {
            "POST" => {
                if seen.busy > 0 {
                    seen.busy -= 1;
                    return ResponseTemplate::new(429).insert_header("retry-after", "0").set_body_json(json!({ "detail": "slow down" }));
                }
                let id = format!("made-{}-{}", seen.made.len(), uuid::Uuid::new_v4().simple());
                seen.made.push((id.clone(), key, path));
                ResponseTemplate::new(200).set_body_json(json!({
                    "request_id": id, "id": id, "state": "queued", "status": "IN_QUEUE",
                    "code": 0, "data": { "task_id": id, "file_token": id },
                }))
            }
            // fal's cancel.
            "PUT" => ResponseTemplate::new(202).set_body_json(json!({ "status": "CANCELLATION_REQUESTED" })),
            _ => {
                // Tripo's free rig-check ends at once; every other job runs on.
                let data = match known {
                    Some((_, _, at)) if at.ends_with("/rig-check") => {
                        json!({ "status": "success", "output": { "riggable": true, "rig_type": "biped" } })
                    }
                    _ => json!({ "status": "running", "progress": 10 }),
                };
                ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_PROGRESS", "state": "dreaming", "code": 0, "data": data }))
            }
        }
    }
}

/// A litegen over `db` whose `provider` takes `keys`, a pool, in turn. Built
/// twice over one database, it is a process before and after a restart.
async fn litegen(db: &Arc<litegen::db::SqliteDatabase>, vendor: &MockServer, provider: &str, keys: &str) -> (axum::Router, State) {
    litegen_with(db, vendor, provider, keys, |_| {}).await
}

/// [`litegen`], with the rest of its config changed by `tweak`.
async fn litegen_with(
    db: &Arc<litegen::db::SqliteDatabase>,
    vendor: &MockServer,
    provider: &str,
    keys: &str,
    tweak: impl FnOnce(&mut AppConfig),
) -> (axum::Router, State) {
    let dir = tempfile::tempdir().unwrap().keep();
    let config = json!({ "enabled": true, "api_keys": keys, "api_base": vendor.uri() });
    harness::app_and_state_over_with(db.clone(), &dir, |cfg| {
        cfg.providers.insert(provider.to_string(), serde_json::from_value(config).unwrap());
        cfg.retries.backoff_ms = 1;
        tweak(cfg);
    })
    .await
}

/// Send `model` through a route, whose one deployment is `provider`'s: its
/// jobs go another way through the router than a model no route names.
fn route(cfg: &mut AppConfig, model: &str, provider: &str) {
    let deployment = DeploymentConfig { provider: provider.into(), model: None, weight: 1, max_retries: 1, timeout_seconds: 30, rpm_limit: 0 };
    cfg.model_routes = vec![ModelRouteConfig { model: model.into(), deployments: vec![deployment], strategy: None, cache: None }];
}

async fn database() -> Arc<litegen::db::SqliteDatabase> {
    Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap())
}

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn post(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    call(app, Request::post(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await
}

/// One tick of the background poller.
async fn tick(state: &State) {
    litegen::proxy::poller::poll_once_presenting(
        &state.db,
        &state.router.registry,
        state.secrets_key,
        state.mode,
        &state.router.model3d_store,
        None,
    )
    .await;
}

async fn row(app: &axum::Router, id: &str) -> Value {
    let (status, body) = call(app, Request::get(format!("/v1/generations/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn still_running(row: &Value) {
    assert!(matches!(row["status"].as_str(), Some("pending" | "processing")), "the vendor is still working on it: {row}");
}

fn video() -> Value {
    json!({ "model": "fal/ltx-2.3", "prompt": "a lighthouse at dusk" })
}

#[tokio::test]
async fn a_video_is_polled_and_cancelled_on_the_key_that_made_it() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let keys = "video-account-a,video-account-b";
    let (app, _state) = litegen(&db, &server, "fal", keys).await;
    let (status, body) = post(&app, "/v1/videos/generations", video()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_string();

    // A client's polls, on the replica that took the submit.
    for _ in 0..3 {
        let (status, polled) = call(&app, Request::get(format!("/v1/videos/{id}")).body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK, "{polled}");
    }
    vendor.each_stayed_on_its_account();

    // The poller's, after a restart: the row is all it has.
    let (app, state) = litegen(&db, &server, "fal", keys).await;
    for _ in 0..3 {
        tick(&state).await;
        still_running(&row(&app, &id).await);
    }
    vendor.each_stayed_on_its_account();

    let (status, cancelled) = call(
        &app,
        Request::patch(format!("/v1/generations/{id}")).header("content-type", "application/json").body(Body::from(r#"{"status":"cancelled"}"#)).unwrap(),
    )
    .await;
    assert_eq!((status, cancelled["vendor_cancelled"].as_bool()), (StatusCode::OK, Some(true)), "{cancelled}");
    let calls = vendor.each_stayed_on_its_account();
    assert!(calls >= 8, "a submit, six polls and a cancel: {:?}", vendor.calls());
}

/// Both accounts take new work: the pool still spreads its jobs over its keys.
#[tokio::test]
async fn each_new_job_takes_the_pools_next_key() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let (app, state) = litegen(&db, &server, "fal", "spread-account-a,spread-account-b").await;
    for _ in 0..4 {
        let (status, body) = post(&app, "/v1/videos/generations", video()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    tick(&state).await;
    tick(&state).await;
    vendor.each_stayed_on_its_account();
    let mut submits: HashMap<String, usize> = HashMap::new();
    for key in vendor.submits() {
        *submits.entry(key).or_default() += 1;
    }
    assert_eq!(submits, HashMap::from([("spread-account-a".to_string(), 2), ("spread-account-b".to_string(), 2)]));
}

/// A submit the vendor turned away is sent again on the pool's next key,
/// which may have room, and the job then stays on the key that took it; on a
/// model route too.
#[tokio::test]
async fn a_submit_sent_again_goes_out_on_the_next_key_and_the_job_stays_there() {
    for (routed, keys) in [(false, "retry-account-a,retry-account-b"), (true, "routed-account-a,routed-account-b")] {
        let (vendor, db) = (Accounts::default(), database().await);
        vendor.0.lock().unwrap().busy = 1;
        let server = vendor.start().await;
        let (app, state) = litegen_with(&db, &server, "fal", keys, |cfg| {
            if routed {
                route(cfg, "fal/ltx-2.3", "fal");
            }
        })
        .await;
        let (status, body) = post(&app, "/v1/videos/generations", video()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for _ in 0..3 {
            tick(&state).await;
            still_running(&row(&app, body["id"].as_str().unwrap()).await);
        }
        vendor.each_stayed_on_its_account();
        let submits = vendor.submits();
        assert_eq!(submits.len(), 2, "{submits:?}");
        assert_ne!(submits[0], submits[1], "the second try went out on the busy account again (routed: {routed})");
    }
}

/// A vendor that stops taking a key says nothing of the job that runs on it. The
/// job was failed and its price given back, while the vendor went on with it and
/// billed it. It waits, and is there once the account is put right.
#[tokio::test]
async fn a_job_outlives_the_refusal_of_its_key() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let (app, state) = litegen(&db, &server, "fal", "refused-for-a-while").await;
    let (status, body) = post(&app, "/v1/videos/generations", video()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    vendor.0.lock().unwrap().refused.push("refused-for-a-while".into());
    for _ in 0..2 {
        tick(&state).await;
        let (status, asked) = call(&app, Request::get(format!("/v1/videos/{id}")).body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK, "{asked}");
        still_running(&asked);
        assert!(!asked.to_string().contains("Invalid key"), "{asked}");
    }
    vendor.0.lock().unwrap().refused.clear();
    tick(&state).await;
    still_running(&row(&app, &id).await);
    assert!(vendor.each_stayed_on_its_account() >= 4, "{:?}", vendor.calls());
}

/// A key that stands in the list twice is one key: a vendor that refuses it is asked with it once, and with the next one then.
/// The request asked with the refused one for ever, at some 10,000 calls a second, and went on when its caller had left.
#[tokio::test]
async fn a_refused_key_that_is_listed_twice_is_asked_once() {
    let submits = async |keys: &str, own: Option<Value>| {
        let (vendor, db) = (Accounts::default(), database().await);
        vendor.0.lock().unwrap().refused.push("refused".into());
        let server = vendor.start().await;
        let secret = [7u8; 32];
        if let Some(own) = own {
            let (ciphertext, nonce) = litegen::auth::secrets::encrypt(&secret, own.to_string().as_bytes()).unwrap();
            db.upsert_org_provider_credential(DEFAULT_ORG_ID, "fal", &ciphertext, &nonce, None).await.unwrap();
        }
        let (app, _state) = litegen_with(&db, &server, "fal", keys, |cfg| cfg.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode(secret))).await;
        let answer = tokio::time::timeout(std::time::Duration::from_secs(2), post(&app, "/v1/videos/generations", video())).await;
        let submits = vendor.submits();
        let (status, body) = answer.unwrap_or_else(|_| panic!("no end after {} calls", submits.len()));
        (status, submits, body)
    };
    let (status, asked, body) = submits("refused,refused,good", None).await;
    assert_eq!((status, asked), (StatusCode::OK, vec!["refused".to_string(), "good".into()]), "{body}");
    let (_, asked, body) = submits("refused:3,refused", None).await;
    assert_eq!(asked, ["refused"], "{body}");
    let (_, asked, body) = submits("operators-key", Some(json!({ "api_keys": [{ "key": "refused" }, { "key": "refused" }] }))).await;
    assert_eq!(asked, ["refused"], "{body}");
}

/// An org's own keys are a pool like the operator's, read from the database
/// again for every call about a job.
#[tokio::test]
async fn an_orgs_own_pool_keeps_each_job_on_its_key_too() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let secret = [7u8; 32];
    let own = json!({ "api_keys": "org-account-a,org-account-b" }).to_string();
    let (ciphertext, nonce) = litegen::auth::secrets::encrypt(&secret, own.as_bytes()).unwrap();
    db.upsert_org_provider_credential(DEFAULT_ORG_ID, "fal", &ciphertext, &nonce, None).await.unwrap();
    let (app, state) = litegen_with(&db, &server, "fal", "operators-key", |cfg| {
        cfg.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode(secret));
    })
    .await;
    for _ in 0..2 {
        let (status, body) = post(&app, "/v1/videos/generations", video()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let id = body["id"].as_str().unwrap();
        for _ in 0..2 {
            let (status, polled) = call(&app, Request::get(format!("/v1/videos/{id}")).body(Body::empty()).unwrap()).await;
            assert_eq!(status, StatusCode::OK, "{polled}");
        }
    }
    tick(&state).await;
    tick(&state).await;
    vendor.each_stayed_on_its_account();
    assert_eq!(vendor.submits(), ["org-account-a", "org-account-b"]);
    assert!(vendor.calls().iter().all(|(_, key)| key.starts_with("org-account-")), "{:?}", vendor.calls());
}

/// An org that stored one key, and not a list of one, adds a second account's
/// beside it while its jobs run (docs/provider-config.md). Their rows name the
/// one key as they would a pool's, so they are still asked about on it.
#[tokio::test]
async fn a_key_added_beside_an_orgs_only_one_leaves_its_jobs_where_they_are() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let secret = [7u8; 32];
    let keep = async |keys: Value| {
        let (ciphertext, nonce) = litegen::auth::secrets::encrypt(&secret, keys.to_string().as_bytes()).unwrap();
        db.upsert_org_provider_credential(DEFAULT_ORG_ID, "fal", &ciphertext, &nonce, None).await.unwrap();
    };
    keep(json!({ "api_key": "only-account" })).await;
    let (app, state) = litegen_with(&db, &server, "fal", "operators-key", |cfg| {
        cfg.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode(secret));
    })
    .await;
    let (status, body) = post(&app, "/v1/videos/generations", video()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["id"].as_str().unwrap().to_string();

    keep(json!({ "api_keys": "new-account,only-account" })).await;
    for _ in 0..3 {
        tick(&state).await;
        still_running(&row(&app, &id).await);
    }
    assert_eq!(vendor.each_stayed_on_its_account(), 4, "a submit and three polls: {:?}", vendor.calls());
}

/// A job whose row can't be written is stopped at its vendor, which knows it
/// only on the key that took it.
#[tokio::test]
async fn an_unrecorded_job_is_stopped_on_the_key_that_took_it() {
    let mesh = json!({ "model": "fal/meshy-v7.5", "prompt": "a crate" });
    for (path, request, keys) in [
        ("/v1/videos/generations", video(), "stray-account-a,stray-account-b"),
        ("/v1/models3d/generations", mesh, "stray-account-c,stray-account-d"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
        let db = Arc::new(litegen::db::SqliteDatabase::connect(&file).await.unwrap());
        let raw = sqlx::SqlitePool::connect(&file).await.unwrap();
        sqlx::query("CREATE TRIGGER refuse_generations BEFORE INSERT ON generations BEGIN SELECT RAISE(ABORT, 'disk full'); END;")
            .execute(&raw)
            .await
            .unwrap();
        let vendor = Accounts::default();
        let server = vendor.start().await;
        let (app, _state) = litegen(&db, &server, "fal", keys).await;
        let (status, body) = post(&app, path, request).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::INTERNAL_SERVER_ERROR, Some("generation_record_failed")), "{body}");
        // The caller has its answer; the vendor is asked beside it.
        let asked = async {
            while !vendor.calls().iter().any(|(call, _)| call.starts_with("PUT")) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), asked).await.expect("the vendor is asked to stop the job");
        vendor.each_stayed_on_its_account();
    }
}

fn png() -> String {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(64, 64).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
}

/// Tripo names an image by the token its upload answered, which only the
/// uploading account can use.
#[tokio::test]
async fn an_image_is_uploaded_and_used_on_one_key() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let keys = "mesh-account-a,mesh-account-b";
    let (app, _state) = litegen(&db, &server, "tripo", keys).await;
    let (status, body) = post(
        &app,
        "/v1/models3d/generations",
        json!({ "model": "tripo/h3.1", "reference_images": [{ "type": "base64", "value": png(), "role": "init" }] }),
    )
    .await;
    vendor.each_stayed_on_its_account();
    assert_eq!(status, StatusCode::OK, "{body}");

    let (app, state) = litegen(&db, &server, "tripo", keys).await;
    for _ in 0..3 {
        tick(&state).await;
        still_running(&row(&app, body["id"].as_str().unwrap()).await);
    }
    assert!(vendor.each_stayed_on_its_account() >= 5, "an upload, a submit and three polls: {:?}", vendor.calls());
}

/// A rig is checked before it is billed, on a mesh uploaded for the check;
/// the rig itself reuses that upload.
#[tokio::test]
async fn a_rig_is_checked_and_made_on_one_key() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let (app, _state) = litegen(&db, &server, "tripo", "rig-account-a,rig-account-b").await;
    let obj = base64::engine::general_purpose::STANDARD.encode("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    let (status, body) = post(
        &app,
        "/v1/models3d/generations",
        json!({ "model": "tripo/rig", "source_model": { "type": "base64", "value": obj, "format": "obj" } }),
    )
    .await;
    vendor.each_stayed_on_its_account();
    assert_eq!(status, StatusCode::OK, "{body}");
    let made: Vec<String> = vendor.calls().into_iter().map(|(call, _)| call).filter(|c| c.starts_with("POST")).collect();
    assert_eq!(made, ["POST /files", "POST /animations/rig-check", "POST /animations/rig"], "one upload serves both");
}

/// The mesh and the free check before a rig go to the next key as well when the
/// first is refused, and the rig is made where they went.
#[tokio::test]
async fn a_rig_whose_first_key_is_refused_is_checked_and_made_on_the_next() {
    let (vendor, db) = (Accounts::default(), database().await);
    vendor.0.lock().unwrap().refused.push("rig-refused-a".into());
    let server = vendor.start().await;
    let (app, _state) = litegen(&db, &server, "tripo", "rig-refused-a,rig-taken-b").await;
    let obj = base64::engine::general_purpose::STANDARD.encode("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    let source = json!({ "type": "base64", "value": obj, "format": "obj" });
    let (status, body) = post(&app, "/v1/models3d/generations", json!({ "model": "tripo/rig", "source_model": source })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let calls = vendor.calls();
    assert_eq!(calls.iter().filter(|(_, key)| key == "rig-refused-a").count(), 1, "asked on the refused key again: {calls:?}");
    assert!(calls[1..].iter().all(|(_, key)| key == "rig-taken-b") && calls.len() >= 4, "{calls:?}");
    vendor.each_stayed_on_its_account();
}

/// The mesh of a finished mock generation, on the row of `id`: what its
/// delivery would have recorded. (The stand-in vendor is on loopback, where no
/// adapter downloads a result from.)
async fn deliver(db: &Arc<litegen::db::SqliteDatabase>, app: &axum::Router, id: &str, like: &str) {
    harness::poll_until_terminal(app, like).await;
    let made = db.get_generation(like).await.unwrap().unwrap().metadata.unwrap();
    assert!(made["assets"].is_array(), "{made}");
    let delivered = json!({ "assets": made["assets"] });
    db.update_generation_if_active(id, "completed", 100, None, None, Some(chrono::Utc::now()), Some(&delivered)).await.unwrap();
}

/// A chain names its source by the task that made it, which only that task's
/// account knows: a rig, its free check and an animation of the rig all go out
/// on the mesh's key, whichever has the next turn.
#[tokio::test]
async fn a_chain_goes_out_on_the_key_that_made_its_source() {
    let (vendor, db) = (Accounts::default(), database().await);
    let server = vendor.start().await;
    let (app, _state) = litegen(&db, &server, "tripo", "chain-account-a,chain-account-b").await;
    let make = |body: Value| {
        let app = app.clone();
        async move {
            let (status, body) = post(&app, "/v1/models3d/generations", body).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["id"].as_str().unwrap().to_string()
        }
    };
    let from = |id: &str| json!({ "type": "generation", "value": id });
    let (a_mesh, a_rig) = (make(json!({ "model": "mock/mesh-3d", "prompt": "a crate" })).await, "mock/rig-3d");
    let mesh = make(json!({ "model": "tripo/h3.1", "prompt": "a crate" })).await;
    deliver(&db, &app, &mesh, &a_mesh).await;
    let rig = make(json!({ "model": "tripo/rig", "source_model": from(&mesh) })).await;
    vendor.each_stayed_on_its_account();
    deliver(&db, &app, &rig, &make(json!({ "model": a_rig, "source_model": from(&a_mesh) })).await).await;
    make(json!({ "model": "tripo/animate", "source_model": from(&rig), "animations": [{ "preset": "walk" }] })).await;
    vendor.each_stayed_on_its_account();
    let made: Vec<String> = vendor.calls().into_iter().map(|(call, _)| call).filter(|c| c.starts_with("POST")).collect();
    assert_eq!(made, ["POST /generation/text-to-model", "POST /animations/rig-check", "POST /animations/rig", "POST /animations/retarget"], "nothing uploaded");
    // And the pool goes on turning where it was: the next job is another account's.
    make(json!({ "model": "tripo/h3.1", "prompt": "a barrel" })).await;
    let submits = vendor.submits();
    assert_ne!(submits.first(), submits.last(), "{submits:?}");
}

/// An image job is asked about on its own key by the call that waits for it,
/// and by the poller, from the row, once it has outlasted that call; on a
/// model route too.
#[tokio::test]
async fn a_late_image_is_asked_about_on_the_key_that_took_it() {
    for (routed, keys) in [(false, "image-account-a,image-account-b"), (true, "image-account-c,image-account-d")] {
        let (vendor, db) = (Accounts::default(), database().await);
        let server = vendor.start().await;
        let tweak = |cfg: &mut AppConfig| {
            if routed {
                route(cfg, "luma/photon-1", "luma");
            }
        };
        let (app, _state) = litegen_with(&db, &server, "luma", keys, tweak).await;
        let request = Request::post("/v1/images/generations")
            .header("content-type", "application/json")
            .header("prefer", "wait=1")
            .body(Body::from(json!({ "model": "luma/photon-1", "prompt": "a lighthouse at dusk" }).to_string()))
            .unwrap();
        let (status, body) = call(&app, request).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let in_the_call = vendor.each_stayed_on_its_account();
        assert!(in_the_call >= 2, "a submit and a poll: {:?}", vendor.calls());
        let (app, state) = litegen_with(&db, &server, "luma", keys, tweak).await;
        for _ in 0..3 {
            tick(&state).await;
            still_running(&row(&app, body["id"].as_str().unwrap()).await);
        }
        assert_eq!(vendor.each_stayed_on_its_account(), in_the_call + 3, "{:?}", vendor.calls());
    }
}
