//! Model routes over HTTP (`docs/gateway-settings.md`, README): deployments
//! that run a catalog row of their own, what each strategy picks, a
//! deployment's rate limit, and the routes litegen refuses. The mock's own rows stand in for the
//! vendors: each has its price, so what a call cost says which one ran.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use litegen::api::middleware::AppState;
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::testing::TestStore;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

/// What a caller asks for: free, and routed.
const ASKED: &str = "mock/visual-image-gen";
/// $5.00 an image.
const DEAR: &str = "mock/expensive-image";
/// $0.10 an image, $0.20 at `quality: hd`.
const CHEAP: &str = "mock/priced-image";

/// The whole gateway, with no auth: the dev bypass is its admin.
async fn gateway() -> (Router, Arc<AppState>, Arc<SqliteDatabase>) {
    let dir = tempfile::tempdir().expect("asset dir").keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over(db.clone(), &dir).await;
    (app, state, db)
}

async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, HeaderMap, Value) {
    let req = Request::builder().method(method).uri(uri).header("content-type", "application/json");
    let resp = app.clone().oneshot(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// An image request with one header more.
async fn ask_as(app: &Router, (name, value): (&str, &str), body: Value) -> (StatusCode, HeaderMap, Value) {
    let req = Request::post("/v1/images/generations").header("content-type", "application/json").header(name, value);
    let resp = app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn route(app: &Router, model: &str, strategy: &str, deployments: Value) {
    let routes = json!({ "routes": [{ "model": model, "strategy": strategy, "deployments": deployments }] });
    let (status, _, body) = send(app, "PUT", "/v1/admin/routes", Some(routes)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// What an image of `model` cost.
async fn image_costs(app: &Router, model: &str, prompt: &str) -> f64 {
    let (status, _, body) = send(app, "POST", "/v1/images/generations", Some(json!({ "model": model, "prompt": prompt }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["model"].as_str(), body["provider"].as_str()), (Some(model), Some("mock")), "{body}");
    body["usage"]["cost_usd"].as_f64().unwrap()
}

/// `lowest_cost` compares each deployment's own price. Every one was
/// priced by the row that was asked for, so all tied and the first ran.
#[tokio::test]
async fn lowest_cost_runs_the_cheapest_row() {
    let (app, _state, _db) = gateway().await;
    route(&app, ASKED, "lowest_cost", json!([{ "provider": "mock", "model": DEAR }, { "provider": "mock", "model": CHEAP }])).await;
    assert_eq!(image_costs(&app, ASKED, "a lighthouse").await, 0.10);
}

/// `weighted_round_robin` deals requests out by weight. The turn was
/// a hash of the prompt, so an app with one prompt sent all of them one way.
#[tokio::test]
async fn weighted_round_robin_deals_one_prompt_out_by_weight() {
    let (app, _state, _db) = gateway().await;
    let deployments = json!([{ "provider": "mock", "model": DEAR, "weight": 3 }, { "provider": "mock", "model": CHEAP, "weight": 1 }]);
    route(&app, ASKED, "weighted_round_robin", deployments).await;
    let mut dear = 0;
    for _ in 0..8 {
        dear += usize::from(image_costs(&app, ASKED, "one fixed prompt").await == 5.0);
    }
    assert_eq!(dear, 6, "of 8 requests, at weights 3 and 1");
}

/// One that nobody here has a key for has no share: the requests of its turns
/// all went to whichever stood behind it.
#[tokio::test]
async fn a_deployment_out_of_reach_takes_no_turns() {
    let (app, _state, _db) = gateway().await;
    let deployments =
        json!([{ "provider": "fal", "model": "fal/flux-dev", "weight": 4 }, { "provider": "mock", "model": DEAR }, { "provider": "mock", "model": CHEAP }]);
    route(&app, ASKED, "weighted_round_robin", deployments).await;
    let mut dear = 0;
    for _ in 0..12 {
        dear += usize::from(image_costs(&app, ASKED, "one fixed prompt").await == 5.0);
    }
    assert_eq!(dear, 6, "of 12 requests, at one weight");
    let (status, _, quote) = send(&app, "POST", "/v1/images/cost", Some(json!({ "model": ASKED, "prompt": "x" }))).await;
    assert_eq!((status, quote["total_cost_usd"].as_f64()), (StatusCode::OK, Some(5.0)), "{quote}");
}

/// A quote is refused for the reason the generation is. It named the provider
/// nobody had set up, and not what the other one refused the request for.
#[tokio::test]
async fn a_quote_is_refused_for_what_the_generation_is() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let app = harness::app_over(db, dir.path(), |c| {
        c.providers.insert("fal".into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k" })).unwrap());
    })
    .await;
    route(&app, "bfl/flux-3-image", "fallback", json!([{ "provider": "fal" }, { "provider": "bfl" }])).await;
    let layout = json!([{ "box": { "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5 }, "kind": "object", "prompt": "a hat, ".repeat(80) }]);
    let mut answers = Vec::new();
    for path in ["/v1/images/generations", "/v1/images/cost"] {
        let (status, _, body) = send(&app, "POST", path, Some(json!({ "model": "bfl/flux-3-image", "prompt": "a portrait", "layout": layout }))).await;
        let said = body["error"]["message"].as_str().unwrap_or_default().to_string();
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("request_unsupported")), "{path}: {body}");
        assert!(said.contains("layout box 0") && said.contains("bfl: not configured"), "{path}: {said}");
        answers.push(said);
    }
    assert_eq!(answers[0], answers[1]);
}

/// A fallback runs the row it names, at that row's price. The other
/// vendor was asked for a model name it doesn't have.
#[tokio::test]
async fn a_fallback_runs_its_own_row_at_its_own_price() {
    let (app, _state, db) = gateway().await;
    // Turned away with a 429 the first time each prompt is asked for.
    let first = "mock/rate-limited-image";
    route(&app, first, "fallback", json!([{ "provider": "mock", "max_retries": 0 }, { "provider": "mock", "model": CHEAP, "max_retries": 0 }])).await;
    assert_eq!(image_costs(&app, first, "a lighthouse on a fallback").await, 0.10);
    let (rows, _) = db.get_request_logs(1, 10).await.unwrap();
    assert_eq!((rows[0].model.as_str(), rows[0].cost_usd), (first, 0.10), "logged under what was asked for, at what it cost");
}

/// A row that doesn't take what the caller asked for is passed over: a strict
/// request is never answered by a model that ignores part of it.
#[tokio::test]
async fn a_row_that_does_not_take_the_request_is_passed_over() {
    let (app, _state, _db) = gateway().await;
    route(&app, CHEAP, "fallback", json!([{ "provider": "mock", "model": DEAR }, { "provider": "mock" }])).await;
    let ask = |body: Value| {
        let app = app.clone();
        async move { send(&app, "POST", "/v1/images/generations", Some(body)).await }
    };
    let (status, _, body) = ask(json!({ "model": CHEAP, "prompt": "a lighthouse", "quality": "hd" })).await;
    assert_eq!((status, body["usage"]["cost_usd"].as_f64()), (StatusCode::OK, Some(0.20)), "the dear row has no `quality`: {body}");
    let (status, _, body) = ask(json!({ "model": CHEAP, "prompt": "a lighthouse" })).await;
    assert_eq!((status, body["usage"]["cost_usd"].as_f64()), (StatusCode::OK, Some(5.0)), "{body}");
}

/// A quote is what the route's first choice costs, and a cap holds the dearest
/// row the route may run: a fallback never spends past a budget.
#[tokio::test]
async fn a_routes_quote_and_reservation_follow_its_rows() {
    let (app, _state, _db) = gateway().await;
    route(&app, ASKED, "lowest_cost", json!([{ "provider": "mock", "model": DEAR }, { "provider": "mock", "model": CHEAP }])).await;
    let (status, _, quote) = send(&app, "POST", "/v1/images/cost", Some(json!({ "model": ASKED, "prompt": "x" }))).await;
    assert_eq!((status, quote["total_cost_usd"].as_f64()), (StatusCode::OK, Some(0.10)), "{quote}");
    route(&app, ASKED, "fallback", json!([{ "provider": "mock", "model": DEAR }, { "provider": "mock", "model": CHEAP }])).await;
    let (_, _, quote) = send(&app, "POST", "/v1/images/cost", Some(json!({ "model": ASKED, "prompt": "x" }))).await;
    assert_eq!(quote["total_cost_usd"].as_f64(), Some(5.0), "{quote}");

    route(&app, ASKED, "fallback", json!([{ "provider": "mock", "model": CHEAP }, { "provider": "mock", "model": DEAR }])).await;
    let (status, _, body) = send(&app, "PUT", "/v1/end-users/u1/limits", Some(json!({ "max_budget_usd": 1.0 }))).await;
    assert!(status.is_success(), "{body}");
    let (status, _, body) = ask_as(&app, ("x-litegen-end-user", "u1"), json!({ "model": ASKED, "prompt": "x" })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::PAYMENT_REQUIRED, Some("budget_exceeded")), "$1 doesn't cover the fallback: {body}");
}

/// A quote passes over a deployment whose adapter refuses the request, as the
/// request itself does: Kling ends a clip on a last frame at 1080p only, and
/// Tencent's row of the same model at 720p too, for more.
#[tokio::test]
async fn a_quote_is_of_the_first_deployment_that_takes_the_request() {
    const CLIP: &str = "kling/video-kling-v2-6";
    const RESOLD: &str = "tokenhub/kling-video-v2.6";
    let dir = tempfile::tempdir().expect("asset dir").keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, _state) = harness::app_and_state_over_with(db, &dir, |cfg| {
        for vendor in ["kling", "tokenhub"] {
            cfg.providers.insert(vendor.into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k" })).unwrap());
        }
    })
    .await;
    route(&app, CLIP, "fallback", json!([{ "provider": "kling" }, { "provider": "tokenhub", "model": RESOLD }])).await;
    let frame = |role: &str| json!({ "type": "url", "value": "https://pictures.example/frame.png", "role": role });
    let cost = async |model: &str, resolution: &str| {
        let asked = json!({
            "model": model, "prompt": "a lighthouse", "duration_seconds": 5, "resolution": resolution,
            "reference_images": [frame("first_frame"), frame("last_frame")],
        });
        let (status, _, quote) = send(&app, "POST", "/v1/videos/cost", Some(asked)).await;
        assert_eq!(status, StatusCode::OK, "{model} at {resolution}: {quote}");
        quote["total_cost_usd"].as_f64().unwrap()
    };
    let resold = cost(RESOLD, "720p").await;
    assert_eq!(cost(CLIP, "720p").await, resold, "Kling refuses it, so it is Tencent's to make, at Tencent's price");
    assert_ne!(cost(CLIP, "1080p").await, resold, "and this one Kling takes");
}

/// An image that outlasts its caller's wait is billed and followed by the row
/// that took it.
#[tokio::test]
async fn a_late_image_is_billed_and_followed_by_the_row_that_took_it() {
    let (app, state, db) = gateway().await;
    route(&app, ASKED, "fallback", json!([{ "provider": "mock", "model": CHEAP }])).await;
    let (status, _, taken) = ask_as(&app, ("prefer", "respond-async"), json!({ "model": ASKED, "prompt": "a lighthouse on its way job_ms=300" })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{taken}");
    let id = taken["id"].as_str().unwrap();
    let row = db.get_generation(id).await.unwrap().unwrap();
    assert_eq!((row.model.as_str(), row.cost_usd), (ASKED, 0.10));
    assert_eq!(row.metadata.as_ref().unwrap()["vendor_model"], CHEAP, "what its vendor is asked about: {:?}", row.metadata);
    let mut status = row.status;
    for _ in 0..200 {
        if status.is_terminal() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        litegen::proxy::poller::poll_once_presenting(&state.db, &state.router.registry, None, state.mode, &state.router.model3d_store, None).await;
        status = db.get_generation(id).await.unwrap().unwrap().status;
    }
    assert_eq!(status.to_string(), "completed");
}

/// A deployment that runs a row of its own is handed the images in that row's
/// form, so litegen reads each once more. That makes a copy, not one file more
/// that the request names: on the smallest server, the largest image there may
/// be was passed on to the next deployment, or refused as too many files.
#[tokio::test]
async fn a_deployments_own_copy_of_an_image_is_no_file_more_that_the_request_names() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    // Room for 25 MiB of bodies, and no file more once a request names 12.5 MiB.
    let (app, _state) = harness::app_and_state_over_with(db.clone(), dir.path(), |c| c.backpressure.memory_mb = Some(1)).await;
    let (asked, own) = ("mock/base64-refs-image", "mock/multipart-refs-image");
    route(&app, asked, "fallback", json!([{ "provider": "mock", "model": own }, { "provider": "mock" }])).await;
    let row_that_ran = async |bytes: usize| {
        let ask = json!({ "model": asked, "prompt": "a lighthouse job_ms=1", "reference_images": [{ "type": "upload", "value": uploaded(&app, bytes).await, "role": "init" }] });
        let (status, _, taken) = ask_as(&app, ("prefer", "respond-async"), ask).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{taken}");
        db.get_generation(taken["id"].as_str().unwrap()).await.unwrap().unwrap().vendor_model().to_string()
    };
    for bytes in [4096, 19 * 1024 * 1024] {
        assert_eq!(row_that_ran(bytes).await, own, "{bytes}");
    }
}

/// The id of an uploaded image of so many bytes.
async fn uploaded(app: &Router, bytes: usize) -> String {
    let mut file = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255])).write_to(&mut std::io::Cursor::new(&mut file), image::ImageFormat::Png).unwrap();
    file.resize(bytes, 0);
    let (_, _, upload) = send(app, "POST", "/v1/uploads", Some(json!({}))).await;
    let link = upload["upload_url"].as_str().unwrap();
    let sent = app.clone().oneshot(Request::put(&link[link.find("/v1/").unwrap()..]).body(Body::from(file)).unwrap()).await.unwrap();
    assert_eq!(sent.status(), StatusCode::CREATED);
    upload["id"].as_str().unwrap().to_string()
}

/// With no room for that copy just now, and no other deployment, the request
/// may work in a moment, and is told so, as one that finds no room for its
/// first copy is.
#[tokio::test]
async fn a_route_without_room_for_a_deployments_own_copy_says_when_to_come_back() {
    const MIB: usize = 1024 * 1024;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    // Of it the API has 49 MiB, for bodies and what requests name.
    let (app, _state) = harness::app_and_state_over_with(db, dir.path(), |c| c.backpressure.memory_mb = Some(73)).await;
    let asked = "mock/base64-refs-image";
    route(&app, asked, "fallback", json!([{ "provider": "mock", "model": "mock/multipart-refs-image" }])).await;
    let ask =
        json!({ "model": asked, "prompt": "a lighthouse", "reference_images": [{ "type": "upload", "value": uploaded(&app, 6 * MIB).await, "role": "init" }] });

    // Somebody else's body, as large as one may be, whose end doesn't come
    // before they hang up.
    let (all_of_it, taken) = tokio::sync::oneshot::channel();
    let (hang_up, hung_up) = tokio::sync::oneshot::channel::<()>();
    let pieces = futures::stream::iter((0..25).map(|_| Ok(bytes::Bytes::from(vec![b' '; MIB]))));
    let unending = futures::StreamExt::chain(
        pieces,
        futures::stream::once(async move {
            let _ = all_of_it.send(());
            let _ = hung_up.await;
            Err(std::io::Error::other("the connection was closed"))
        }),
    );
    let other = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from_stream(unending)).unwrap();
    let other = tokio::spawn(app.clone().oneshot(other));
    taken.await.unwrap();

    let (status, headers, body) = send(&app, "POST", "/v1/images/generations", Some(ask.clone())).await;
    assert_eq!(
        (status, body["error"]["code"].as_str(), body["error"]["retryable"].as_bool()),
        (StatusCode::SERVICE_UNAVAILABLE, Some("server_at_capacity"), Some(true)),
        "{body}"
    );
    assert_eq!(headers.get("retry-after").and_then(|v| v.to_str().ok()), Some("1"));
    drop(hang_up);
    assert_eq!(other.await.unwrap().unwrap().status(), StatusCode::BAD_REQUEST);
    let (status, _, body) = send(&app, "POST", "/v1/images/generations", Some(ask)).await;
    assert_eq!(status, StatusCode::OK, "with the other gone there is room: {body}");
}

/// Without `strict`, what the row that ran doesn't take is dropped, and named
/// to the caller as what the model asked for drops is.
#[tokio::test]
async fn what_the_row_that_ran_dropped_is_named() {
    let (app, _state, _db) = gateway().await;
    route(&app, CHEAP, "fallback", json!([{ "provider": "mock", "model": DEAR }])).await;
    let ask = json!({ "model": CHEAP, "prompt": "a lighthouse", "quality": "hd", "strict": false });
    let (status, headers, body) = send(&app, "POST", "/v1/images/generations", Some(ask)).await;
    assert_eq!((status, body["usage"]["cost_usd"].as_f64()), (StatusCode::OK, Some(5.0)), "{body}");
    assert_eq!(headers.get("x-litegen-dropped-params").and_then(|v| v.to_str().ok()), Some("quality"));
}

/// A deployment's `rpm_limit` holds: past it the next deployment
/// serves, and with none left the caller is told when to come back.
#[tokio::test]
async fn a_deployments_rate_limit_sends_the_rest_to_the_next() {
    let (app, _state, _db) = gateway().await;
    route(&app, ASKED, "fallback", json!([{ "provider": "mock", "model": DEAR, "rpm_limit": 1 }, { "provider": "mock", "model": CHEAP, "rpm_limit": 1 }]))
        .await;
    assert_eq!(image_costs(&app, ASKED, "one").await, 5.0);
    assert_eq!(image_costs(&app, ASKED, "two").await, 0.10);
    let (status, headers, body) = send(&app, "POST", "/v1/images/generations", Some(json!({ "model": ASKED, "prompt": "three" }))).await;
    assert_eq!((status, body["error"]["retryable"].as_bool()), (StatusCode::SERVICE_UNAVAILABLE, Some(true)), "{body}");
    let wait: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
}

/// A quote is of the deployment that a request would go to if it were sent now, and one that is left alone, since it keeps failing
/// or was sent as many as it may be, is passed over. Asking takes nothing of a limit, and always has an answer.
#[tokio::test]
async fn a_quote_passes_over_a_deployment_that_is_left_alone() {
    let vendor = wiremock::MockServer::start().await;
    let down = wiremock::ResponseTemplate::new(500).set_body_json(json!({ "error": { "message": "an error of the server", "type": "server_error" } }));
    wiremock::Mock::given(wiremock::matchers::method("POST")).respond_with(down).mount(&vendor).await;
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, _state) = harness::app_and_state_over_with(db, dir.path(), |c| {
        c.providers.insert("openai".into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": vendor.uri() })).unwrap());
        c.circuit_breaker.threshold = 1;
    })
    .await;
    let quoted = async |model: &str| {
        let (status, _, quote) = send(&app, "POST", "/v1/images/cost", Some(json!({ "model": model, "prompt": "x" }))).await;
        assert_eq!(status, StatusCode::OK, "{quote}");
        (quote["breakdown"]["model"].as_str().unwrap().to_string(), quote["total_cost_usd"].as_f64().unwrap())
    };
    let (dear, cheap) = ((DEAR.to_string(), 5.0), (CHEAP.to_string(), 0.10));

    route(&app, ASKED, "fallback", json!([{ "provider": "mock", "model": DEAR, "rpm_limit": 1 }, { "provider": "mock", "model": CHEAP, "rpm_limit": 1 }]))
        .await;
    for _ in 0..3 {
        assert_eq!(quoted(ASKED).await, dear, "asking takes nothing of the limit");
    }
    assert_eq!(image_costs(&app, ASKED, "one").await, 5.0);
    assert_eq!(quoted(ASKED).await, cheap);
    assert_eq!(image_costs(&app, ASKED, "two").await, 0.10);
    assert_eq!(quoted(ASKED).await, dear, "with nobody left, the first's, which serves again first");

    let failing = "openai/gpt-image-2.6-flare";
    route(&app, failing, "fallback", json!([{ "provider": "openai", "max_retries": 0 }, { "provider": "mock", "model": CHEAP }])).await;
    let (first, price) = quoted(failing).await;
    assert!(first == failing && price < 0.10, "{first} at {price}");
    assert_eq!(image_costs(&app, failing, "it fails there").await, 0.10);
    assert_eq!(quoted(failing).await, cheap, "its circuit is open");
}

/// A video on a row of its own is followed on that row, by the
/// caller's poll and by the background poller alike.
#[tokio::test]
async fn a_routed_video_is_followed_on_the_row_that_took_it() {
    let (app, state, db) = gateway().await;
    // A row the mock never finishes, at $0.25.
    route(&app, "mock/video-gen", "fallback", json!([{ "provider": "mock", "model": "mock/held-video" }])).await;
    let (status, _, made) = send(&app, "POST", "/v1/videos/generations", Some(json!({ "model": "mock/video-gen", "prompt": "a wave" }))).await;
    assert_eq!((status, made["usage"]["cost_usd"].as_f64()), (StatusCode::OK, Some(0.25)), "{made}");
    let id = made["id"].as_str().unwrap();
    let (_, _, polled) = send(&app, "GET", &format!("/v1/videos/{id}"), None).await;
    assert_eq!((polled["status"].as_str(), polled["model"].as_str()), (Some("processing"), Some("mock/video-gen")), "{polled}");
    litegen::proxy::poller::poll_once_presenting(&state.db, &state.router.registry, None, state.mode, &state.router.model3d_store, None).await;
    let row = db.get_generation(id).await.unwrap().unwrap();
    assert_eq!((row.status.to_string().as_str(), row.model.as_str()), ("processing", "mock/video-gen"), "{:?}", row.error_message);
}

/// A route that could never match, or that sends a vendor a model it
/// doesn't have, is refused with the reason. It was saved, and said nothing
/// until the day it was needed.
#[tokio::test]
async fn a_route_that_cannot_work_is_refused() {
    let (app, _state, _db) = gateway().await;
    let openai = json!({ "provider": "openai" });
    let refused = [
        ("no model has this name", json!({ "model": "gpt-image-2", "deployments": [openai] })),
        ("the start of a provider's name", json!({ "model": "open/*", "deployments": [openai] })),
        ("a vendor without the model", json!({ "model": "openai/gpt-image-2", "deployments": [openai, { "provider": "bfl" }] })),
        ("a row that isn't there", json!({ "model": "openai/gpt-image-2", "deployments": [{ "provider": "fal", "model": "fal/no-such-model" }] })),
        ("another vendor's row", json!({ "model": "openai/gpt-image-2", "deployments": [{ "provider": "fal", "model": "openai/gpt-image-2" }] })),
        ("a row that makes something else", json!({ "model": "openai/gpt-image-2", "deployments": [{ "provider": "fal", "model": "fal/ltx-2.5-fast" }] })),
    ];
    for (why, route) in refused {
        let (status, _, body) = send(&app, "PUT", "/v1/admin/routes", Some(json!({ "routes": [route] }))).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_routes")), "{why}: {body}");
    }
    // fal carries it under the same name, so it needs no `model`.
    let fine = [
        json!({ "model": "openai/gpt-image-2", "deployments": [openai, { "provider": "fal" }] }),
        json!({ "model": "openai/*", "deployments": [openai, { "provider": "fal", "model": "fal/gpt-image-2" }] }),
        json!({ "model": "*", "deployments": [{ "provider": "mock" }] }),
    ];
    for route in fine {
        let (status, _, body) = send(&app, "PUT", "/v1/admin/routes", Some(json!({ "routes": [route] }))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}
