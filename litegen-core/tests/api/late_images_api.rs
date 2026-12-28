//! Late and asynchronous images (docs/async-images.md): an image job the
//! vendor took is delivered even when it outlasts litegen's deadline, and a
//! caller can ask not to wait for it (`Prefer: respond-async`, `wait=N`).
//! The mock runs a job for prompts with `job_ms=<n>`.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

use crate::harness;

const MODEL: &str = "mock/priced-image";
const PRICE: f64 = 0.10;

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn image(prompt: &str, prefer: Option<&str>) -> Request<Body> {
    let mut req = Request::post("/v1/images/generations").header("content-type", "application/json");
    if let Some(p) = prefer {
        req = req.header("prefer", p);
    }
    req.body(Body::from(json!({ "model": MODEL, "prompt": prompt }).to_string())).unwrap()
}

async fn generation(app: &axum::Router, id: &str) -> Value {
    let (status, _, body) = call(app, Request::get(format!("/v1/generations/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// One tick of the background poller.
async fn tick(state: &Arc<litegen::api::middleware::AppState>) {
    litegen::proxy::poller::poll_once_presenting(&state.db, &state.router.registry, state.secrets_key, state.mode, &state.router.model3d_store, None).await;
}

async fn app() -> (axum::Router, Arc<litegen::api::middleware::AppState>) {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    harness::app_and_state_over(db, &dir).await
}

#[tokio::test]
async fn respond_async_answers_202_and_the_poller_delivers_the_image() {
    let (app, state) = app().await;
    let (status, headers, body) = call(&app, image("a lighthouse job_ms=3000", Some("respond-async"))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(
        (body["object"].as_str(), body["status"].as_str(), body["model"].as_str()),
        (Some("image.generation"), Some("processing"), Some(MODEL)),
        "{body}"
    );
    let id = body["id"].as_str().unwrap().to_string();
    // Relative to the request's own URL, so it holds under any prefix the
    // gateway is served at.
    assert_eq!(headers.get("location").unwrap(), &format!("../generations/{id}"));
    assert_eq!(headers.get("preference-applied").unwrap(), "respond-async");

    let row = generation(&app, &id).await;
    assert!(matches!(row["status"].as_str(), Some("pending" | "processing")), "{row}");
    assert!((row["cost_usd"].as_f64().unwrap() - PRICE).abs() < 1e-9, "charged when the vendor took it: {row}");

    // Still running: the poller leaves it running.
    tick(&state).await;
    assert!(matches!(generation(&app, &id).await["status"].as_str(), Some("pending" | "processing")));

    tokio::time::sleep(std::time::Duration::from_millis(3000)).await;
    tick(&state).await;
    let done = generation(&app, &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    let asset = &done["metadata"]["assets"][0];
    assert_eq!((asset["kind"].as_str(), asset["format"].as_str()), (Some("image"), Some("png")), "{done}");
    assert!(asset["url"].as_str().is_some_and(|u| !u.is_empty()), "{done}");
    assert!((done["cost_usd"].as_f64().unwrap() - PRICE).abs() < 1e-9, "billed once: {done}");
}

/// A clip is read at `/v1/videos/{id}` and a mesh at `/v1/models3d/{id}`, each as its submit answered. An image had no such
/// route, so whoever waited for one ended with a row, which has neither `data` nor `usage`.
#[tokio::test]
async fn an_image_is_read_by_its_id_as_its_call_answers() {
    let (app, state) = app().await;
    let read = async |id: &str| call(&app, Request::get(format!("/v1/images/{id}")).body(Body::empty()).unwrap()).await;
    let submitted = async |prompt: &str| {
        let mut request = image(prompt, Some("respond-async"));
        *request.body_mut() = Body::from(json!({ "model": MODEL, "prompt": prompt, "metadata": { "project": "castle" } }).to_string());
        let (status, _, body) = call(&app, request).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        body["id"].as_str().unwrap().to_string()
    };
    let (made, fails) = (submitted("a lighthouse job_ms=300").await, submitted("a lighthouse job_ms=300 job_fails").await);
    let (status, _, running) = read(&made).await;
    assert_eq!(status, StatusCode::OK, "{running}");
    assert!(matches!(running["status"].as_str(), Some("pending" | "processing")), "{running}");
    assert_eq!((&running["id"], &running["model"], &running["data"], running.get("error")), (&json!(made), &json!(MODEL), &json!([]), None), "{running}");
    assert!((running["usage"]["cost_usd"].as_f64().unwrap() - PRICE).abs() < 1e-9, "{running}");

    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    tick(&state).await;
    let (_, _, done) = read(&made).await;
    assert_eq!(
        (&done["status"], &done["progress"], &done["provider"], &done["metadata"]),
        (&json!("completed"), &json!(100), &json!("mock"), &json!({ "project": "castle" })),
        "{done}"
    );
    let picture = &done["data"][0];
    assert_eq!((&picture["index"], &picture["content_type"]), (&json!(0), &json!("image/png")), "{done}");
    assert_eq!(picture["url"], generation(&app, &made).await["result_url"], "the file litegen kept");
    assert!(picture["width"].as_u64().is_some_and(|w| w > 0) && picture["height"].as_u64().is_some_and(|h| h > 0), "{done}");
    assert!(done["created"].as_i64().is_some_and(|at| (chrono::Utc::now().timestamp() - at).abs() < 60), "when it was asked for: {done}");

    let (_, _, failed) = read(&fails).await;
    assert_eq!((&failed["status"], &failed["data"], failed["usage"]["cost_usd"].as_f64()), (&json!("failed"), &json!([]), Some(0.0)), "{failed}");
    assert!(failed["error"].as_str().is_some_and(|why| why.contains("mock job failed")), "{failed}");

    // One that was answered at once is read the same way.
    let (_, _, at_once) = call(&app, image("a harbour", None)).await;
    let (status, _, again) = read(at_once["id"].as_str().unwrap()).await;
    assert_eq!(
        (status, &again["status"], &again["model"], &again["usage"]),
        (StatusCode::OK, &json!("completed"), &at_once["model"], &at_once["usage"]),
        "{again}"
    );
    assert_eq!((&again["data"][0]["width"], again["data"].as_array().unwrap().len()), (&at_once["data"][0]["width"], 1));

    let (status, _, body) = read("litegen-img-nobodys").await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("generation_not_found")), "{body}");
    let clip = Request::post("/v1/videos/generations")
        .header("content-type", "application/json")
        .body(Body::from(json!({ "model": "mock/video-gen", "prompt": "a wave" }).to_string()))
        .unwrap();
    let (_, _, clip) = call(&app, clip).await;
    let (status, _, body) = read(clip["id"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("/v1/videos/"), "it says where a clip is read: {body}");
}

#[tokio::test]
async fn a_sync_call_that_outlasts_the_vendor_timeout_is_delivered_later() {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over_with(db, &dir, |cfg| cfg.server.vendor_timeout_secs = Some(5)).await;
    let (status, _, body) = call(&app, image("a slow lighthouse job_ms=5600", None)).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{body}");
    let e = &body["error"];
    assert_eq!((e["code"].as_str(), e["status"].as_str(), e["retryable"].as_bool()), (Some("vendor_timeout"), Some("processing"), Some(false)), "{body}");
    let id = e["generation_id"].as_str().expect("the 504 names the generation").to_string();
    assert!(e["vendor_job_id"].as_str().is_some_and(|j| j.starts_with("mock-image-job-")), "{body}");

    // The job runs on for a while: ticks until it is delivered.
    let mut done = serde_json::Value::Null;
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        tick(&state).await;
        done = generation(&app, &id).await;
        if done["status"] != "processing" && done["status"] != "pending" {
            break;
        }
    }
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["metadata"]["assets"][0]["kind"], "image", "{done}");
    assert_eq!(done["result_url"], done["metadata"]["assets"][0]["url"], "{done}");
}

#[tokio::test]
async fn a_late_image_the_vendor_fails_ends_failed_with_its_reason() {
    let (app, state) = app().await;
    let (status, _, body) = call(&app, image("a lighthouse job_ms=50 job_fails", Some("respond-async"))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    tick(&state).await;
    let row = generation(&app, &id).await;
    assert_eq!(row["status"], "failed", "{row}");
    assert_eq!(row["cost_usd"].as_f64(), Some(0.0), "refunded: {row}");
    assert!(row["error_message"].as_str().is_some_and(|m| m.contains("mock job failed")) || row["error"].to_string().contains("mock job failed"), "{row}");
}

#[tokio::test]
async fn wait_answers_with_the_image_when_the_job_beats_it_and_202_when_it_does_not() {
    let (app, _state) = app().await;
    let (status, headers, body) = call(&app, image("a quick lighthouse job_ms=100", Some("wait=2"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["data"][0]["url"].is_string() || body["data"][0]["b64_json"].is_string(), "{body}");
    assert!(headers.get("preference-applied").is_none(), "nothing deferred: {headers:?}");

    let started = std::time::Instant::now();
    let (status, headers, body) = call(&app, image("a slower lighthouse job_ms=4000", Some("wait=1"))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(headers.get("preference-applied").unwrap(), "wait=1");
    assert!(started.elapsed() < std::time::Duration::from_secs(3), "answered after about a second: {:?}", started.elapsed());
}

#[tokio::test]
async fn a_caller_that_keeps_nothing_is_answered_synchronously() {
    let (app, _state) = app().await;
    let mut req = image("a private lighthouse job_ms=100", Some("respond-async"));
    req.headers_mut().insert("x-litegen-keep-outputs", "false".parse().unwrap());
    let (status, headers, body) = call(&app, req).await;
    assert_eq!(status, StatusCode::OK, "the preference can't be honoured, so it is not: {body}");
    assert!(body["data"][0]["b64_json"].is_string(), "{body}");
    assert!(headers.get("preference-applied").is_none());
}

#[tokio::test]
async fn a_late_image_keeps_its_request_for_the_logs_trace() {
    let (app, _state) = app().await;
    let (status, _, body) = call(&app, image("a traced lighthouse job_ms=150", Some("respond-async"))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let (status, _, artifact) = call(&app, Request::get(format!("/v1/logs/{id}/artifact")).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{artifact}");
    assert_eq!(artifact["prompt"], "a traced lighthouse job_ms=150", "{artifact}");
    assert_eq!(artifact["media_type"], "image", "{artifact}");
}

// ─── On a model route (late-route, 2026-11-14) ──────────────────────────────
// A route may send a model to another vendor's deployment. A late job is that
// deployment's: litegen records it under that vendor and the poller asks that
// vendor about it. Asked at the model's own vendor, which never had the job,
// it was failed and refunded while the deployment's vendor ran and billed it.

/// The app with the model's own vendor `own` served (its API a stand-in that
/// knows no job: 404 to everything) and a route sending `model` to the mock
/// deployment alone. litegen waits 0 s for that deployment, so a job the mock
/// takes is late as soon as it is submitted.
async fn routed_app(own: &str, model: &str) -> (axum::Router, Arc<litegen::api::middleware::AppState>, wiremock::MockServer) {
    let vendor = wiremock::MockServer::start().await;
    let own_config = json!({ "enabled": true, "api_key": "PLATFORM_KEY", "api_base": vendor.uri() });
    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over_with(db, &dir, |cfg| {
        cfg.providers.insert(own.to_string(), serde_json::from_value(own_config).unwrap());
        cfg.model_routes = vec![litegen::config::ModelRouteConfig {
            model: model.into(),
            deployments: vec![litegen::config::DeploymentConfig {
                provider: "mock".into(),
                model: None,
                weight: 1,
                max_retries: 0,
                timeout_seconds: 0,
                rpm_limit: 0,
            }],
            strategy: None,
            cache: None,
        }];
    })
    .await;
    (app, state, vendor)
}

fn routed_image(model: &str, prompt: &str) -> Request<Body> {
    Request::post("/v1/images/generations")
        .header("content-type", "application/json")
        .body(Body::from(json!({ "model": model, "prompt": prompt }).to_string()))
        .unwrap()
}

/// The generation once the poller has ended it, ticking for up to about five seconds.
async fn until_terminal(app: &axum::Router, state: &Arc<litegen::api::middleware::AppState>, id: &str) -> Value {
    for _ in 0..100 {
        tick(state).await;
        let row = generation(app, id).await;
        if matches!(row["status"].as_str(), Some("completed" | "failed" | "cancelled")) {
            return row;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    generation(app, id).await
}

#[tokio::test]
async fn a_late_routed_image_is_delivered_from_the_deployment_that_took_it() {
    // Replicate runs jobs and is served, but the route sends this one to the mock.
    let (app, state, replicate) = routed_app("replicate", "replicate/flux-schnell").await;
    let (status, _, body) = call(&app, routed_image("replicate/flux-schnell", "a routed lighthouse job_ms=100")).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{body}");
    let id = body["error"]["generation_id"].as_str().expect("the 504 names the generation").to_string();

    let done = until_terminal(&app, &state, &id).await;
    assert_eq!(done["status"], "completed", "the deployment's vendor finished the job: {done}");
    assert_eq!(done["metadata"]["assets"][0]["kind"], "image", "{done}");
    assert!((done["cost_usd"].as_f64().unwrap() - 0.003).abs() < 1e-9, "billed once: {done}");
    assert_eq!(done["provider"], "mock", "the row names the deployment that took the job: {done}");
    assert!(replicate.received_requests().await.unwrap_or_default().is_empty(), "the model's own vendor, which never had the job, was asked about it");
}

#[tokio::test]
async fn a_routed_image_is_delivered_late_by_a_deployment_that_runs_jobs_though_its_models_vendor_does_not() {
    // fal answers in one call and can't be asked about a job again; the
    // route's mock deployment runs jobs, and took this one.
    let (app, state, fal) = routed_app("fal", "fal/flux-schnell").await;
    let (status, _, body) = call(&app, routed_image("fal/flux-schnell", "a routed harbour job_ms=100")).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{body}");
    let id = body["error"]["generation_id"].as_str().expect("the deployment can deliver the job later, so the 504 names its generation").to_string();

    let done = until_terminal(&app, &state, &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["provider"], "mock", "{done}");
    assert!(fal.received_requests().await.unwrap_or_default().is_empty(), "the route never sends this model to fal");
}

#[tokio::test]
async fn respond_async_is_honoured_on_a_route_whose_deployments_all_run_jobs() {
    // fal can't deliver a job late, but every deployment its route may send
    // the model to can, whichever takes the job.
    let (app, state, _fal) = routed_app("fal", "fal/flux-schnell").await;
    let mut req = routed_image("fal/flux-schnell", "a routed pier job_ms=100");
    req.headers_mut().insert("prefer", "respond-async".parse().unwrap());
    let (status, headers, body) = call(&app, req).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(headers.get("preference-applied").unwrap(), "respond-async");
    let done = until_terminal(&app, &state, body["id"].as_str().unwrap()).await;
    assert_eq!(done["status"], "completed", "{done}");
}

// ─── A caller's wait on a model route (routed-prefer, 2026-11-15) ───────────
// `Prefer: respond-async` / `wait=N` holds on a route as on the model's own
// vendor: an attempt at a deployment ends when the caller's wait does, and the
// job runs on at that deployment. The caller's wait running out is no failure
// of the deployment's vendor; the deployment's own time running out still is.

/// A deployment of `provider`, tried once, that litegen waits `timeout_seconds` for.
fn deployment(provider: &str, timeout_seconds: u64) -> litegen::config::DeploymentConfig {
    litegen::config::DeploymentConfig { provider: provider.into(), model: None, weight: 1, max_retries: 0, timeout_seconds, rpm_limit: 0 }
}

/// [`routed_app`] with the route's `deployments` (tried in order), and a
/// breaker that opens on a deployment's first failure.
async fn routed_app_with(
    own: &str,
    model: &str,
    deployments: Vec<litegen::config::DeploymentConfig>,
) -> (axum::Router, Arc<litegen::api::middleware::AppState>, wiremock::MockServer) {
    let vendor = wiremock::MockServer::start().await;
    let own_config = json!({ "enabled": true, "api_key": "PLATFORM_KEY", "api_base": vendor.uri() });
    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over_with(db, &dir, |cfg| {
        cfg.providers.insert(own.to_string(), serde_json::from_value(own_config).unwrap());
        cfg.model_routes = vec![litegen::config::ModelRouteConfig { model: model.into(), deployments, strategy: None, cache: None }];
        cfg.circuit_breaker.threshold = 1;
    })
    .await;
    (app, state, vendor)
}

fn preferring(mut req: Request<Body>, prefer: &str) -> Request<Body> {
    req.headers_mut().insert("prefer", prefer.parse().unwrap());
    req
}

#[tokio::test]
async fn respond_async_on_a_route_answers_202_while_the_deployment_runs_the_job() {
    // The job takes 300 ms and the deployment may take 30 s; the caller waits
    // for nothing. Replicate, the next deployment, runs jobs too.
    let (app, state, replicate) = routed_app_with("replicate", "replicate/flux-schnell", vec![deployment("mock", 30), deployment("replicate", 30)]).await;
    let (status, headers, body) = call(&app, preferring(routed_image("replicate/flux-schnell", "a routed beacon job_ms=300"), "respond-async")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "the caller's wait, not the deployment's 30 s, ends the attempt: {} {}", body["provider"], body["error"]);
    assert_eq!(headers.get("preference-applied").unwrap(), "respond-async");
    let id = body["id"].as_str().unwrap().to_string();
    assert_eq!(generation(&app, &id).await["provider"], "mock", "the row names the deployment that took the job");

    let done = until_terminal(&app, &state, &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["metadata"]["assets"][0]["kind"], "image", "{done}");
    assert!(
        replicate.received_requests().await.unwrap_or_default().is_empty(),
        "the job runs on at the deployment that took it: the next one is never sent it"
    );
}

#[tokio::test]
async fn a_callers_wait_that_runs_out_on_a_route_is_no_failure_of_the_deployment() {
    // The breaker opens on a deployment's first failure (`routed_app_with`).
    let (app, state, _fal) = routed_app_with("fal", "fal/flux-schnell", vec![deployment("mock", 30)]).await;
    let (status, _, body) = call(&app, preferring(routed_image("fal/flux-schnell", "a routed buoy job_ms=100"), "respond-async")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert!(state.router.let_be("mock", "fal/flux-schnell", true).await.is_none(), "the caller stopped waiting; the vendor is running the job");
}

#[tokio::test]
async fn a_deployments_own_timeout_still_counts_when_the_caller_would_wait_longer() {
    // litegen gives the deployment 0 s, less than the caller's 5 s: the
    // deployment's own time is what runs out.
    let (app, state, _fal) = routed_app_with("fal", "fal/flux-schnell", vec![deployment("mock", 0)]).await;
    let (status, _, body) = call(&app, preferring(routed_image("fal/flux-schnell", "a routed jetty job_ms=100"), "wait=5")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "the job is still delivered later: {body}");
    assert!(state.router.let_be("mock", "fal/flux-schnell", true).await.is_some(), "the deployment outlasted its own time: a failure, as without the header");
}

#[tokio::test]
async fn respond_async_is_not_honoured_on_a_route_with_a_deployment_that_cannot_deliver_late() {
    // The mock, tried first, runs jobs; fal, the next deployment, answers in
    // one call and could not deliver a job late. Which one takes the job
    // isn't known until the call runs, so the call is synchronous.
    let (app, _state, _fal) = routed_app_with("fal", "fal/flux-schnell", vec![deployment("mock", 30), deployment("fal", 30)]).await;
    let (status, headers, body) = call(&app, preferring(routed_image("fal/flux-schnell", "a routed quay job_ms=100"), "respond-async")).await;
    assert_eq!(status, StatusCode::OK, "{} {}", body["provider"], body["error"]);
    assert_eq!(body["provider"], "mock", "the deployment that runs jobs answered, once its job was done");
    assert!(headers.get("preference-applied").is_none(), "{headers:?}");
}

// ─── What litegen notes for itself ──────────────────────────────────────────

/// Behind a proxy that asks for a password, the address litegen went back to a job at held that password. It was noted on the
/// job's row, and whoever could read the generation read it: a hosted gateway's customer the operator's. No answer has litegen's
/// notes now, that of a row an earlier version wrote neither, and the database has no password in them.
#[tokio::test]
async fn an_answer_has_nothing_of_how_its_job_goes_on() {
    use litegen::db::prelude::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    const PASSWORD: &str = "proxy-pass-5f2c";
    let says = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    let proxy = MockServer::start().await;
    // As fal answers, whatever stands before it: with addresses of its own.
    let (fals, at) = ("https://queue.fal.run/google/nano-banana-3/requests/r1", "/google/nano-banana-3/requests/r1");
    Mock::given(method("POST"))
        .respond_with(says(json!({ "request_id": "r1", "status_url": format!("{fals}/status"), "response_url": fals })))
        .mount(&proxy)
        .await;
    let running =
        Mock::given(method("GET")).and(path(format!("{at}/status"))).respond_with(says(json!({ "status": "IN_PROGRESS" }))).mount_as_scoped(&proxy).await;

    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let base = proxy.uri().replace("http://", &format!("http://operator:{PASSWORD}@"));
    let (app, state) = harness::app_and_state_over_with(db.clone(), &dir, |cfg| {
        cfg.providers.insert("fal".into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": base })).unwrap());
    })
    .await;
    let (status, _, accepted) = call(&app, preferring(routed_image("fal/nano-banana-3", "a lighthouse"), "respond-async")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let id = accepted["id"].as_str().unwrap().to_string();
    let answers = async || {
        let (_, _, page) = call(&app, Request::get("/v1/generations").body(Body::empty()).unwrap()).await;
        [generation(&app, &id).await, page["data"][0].clone()]
    };
    for answer in answers().await {
        assert!(!answer.to_string().contains(PASSWORD), "{answer}");
        let told: Vec<&String> = answer["metadata"].as_object().unwrap().keys().collect();
        assert_eq!(told, ["request"], "{answer}");
    }
    let noted = db.get_generation(&id).await.unwrap().unwrap().metadata.unwrap();
    assert!(!noted.to_string().contains(PASSWORD), "{noted}");

    // What is noted is enough to have the image in the end.
    drop(running);
    let picture = {
        use base64::Engine as _;
        let png = litegen::providers::image::visual_mock::generate_visual_image_png("a lighthouse");
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
    };
    Mock::given(method("GET")).and(path(format!("{at}/status"))).respond_with(says(json!({ "status": "COMPLETED" }))).mount(&proxy).await;
    Mock::given(method("GET")).and(path(at)).respond_with(says(json!({ "images": [{ "url": picture, "content_type": "image/png" }] }))).mount(&proxy).await;
    let done = until_terminal(&app, &state, &id).await;
    assert_eq!((&done["status"], &done["metadata"]["assets"][0]["kind"]), (&json!("completed"), &json!("image")), "{done}");

    let mut before = db.get_generation(&id).await.unwrap().unwrap().metadata.unwrap();
    before["image_job"] = json!({ "resume": { "status_url": format!("{base}{at}/status"), "response_url": format!("{base}{at}") } });
    db.update_generation_metadata(&id, &before).await.unwrap();
    for answer in answers().await {
        assert!(!answer.to_string().contains(PASSWORD), "{answer}");
    }
}
