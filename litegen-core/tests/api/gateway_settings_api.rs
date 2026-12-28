//! Gateway settings held in the database over `litegen.yaml`
//! (`docs/gateway-settings.md`), over the real route table: the cache, its
//! per-route and per-request controls, retries, the vendor timeout, the
//! circuit breaker, and replicas kept in step.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

/// The full app (no auth: the dev bypass is the gateway admin) with `tweak`.
async fn app(tweak: impl FnOnce(&mut litegen::config::AppConfig)) -> Router {
    let dir = tempfile::tempdir().expect("asset dir").keep();
    harness::app_with(&dir, tweak).await.0
}

async fn send(app: &Router, method: &str, uri: &str, headers: &[(&str, &str)], body: Option<Value>) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = match body {
        Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())).unwrap(),
        None => req.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// An image answer's `X-Litegen-Cache`.
async fn image(app: &Router, prompt: &str, headers: &[(&str, &str)]) -> String {
    let (status, h, body) = send(app, "POST", "/v1/images/generations", headers, Some(json!({ "model": "mock/image-gen", "prompt": prompt }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    h.get("x-litegen-cache").map(|v| v.to_str().unwrap().to_string()).unwrap_or_else(|| "absent".into())
}

async fn put_settings(app: &Router, body: Value) -> Value {
    let (status, _, view) = send(app, "PUT", "/v1/admin/settings", &[], Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view
}

async fn put_routes(app: &Router, routes: Value) {
    let (status, _, body) = send(app, "PUT", "/v1/admin/routes", &[], Some(json!({ "routes": routes }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

// ─── The cache ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_cache_header_says_hit_miss_or_bypass() {
    let app_on = app(|c| c.cache.enabled = true).await;
    assert_eq!(image(&app_on, "a fox", &[]).await, "miss");
    assert_eq!(image(&app_on, "a fox", &[]).await, "hit");
    assert_eq!(image(&app_on, "another fox", &[]).await, "miss", "a different request");
    let app_off = app(|_| {}).await;
    assert_eq!(image(&app_off, "a fox", &[]).await, "bypass");
    assert_eq!(image(&app_off, "a fox", &[]).await, "bypass");
}

/// A multipart edit of `file`, sent as the part `photo`: its cache header and
/// the image it answers.
async fn edit_of(app: &Router, file: &[u8]) -> (String, String) {
    let request = json!({
        "model": "mock/image-gen", "prompt": "make it a watercolour", "response_format": "b64_json",
        "reference_images": [{ "type": "blob", "value": "photo", "role": "init" }],
    });
    let mut body = format!(
        "--b42\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{request}\r\n\
         --b42\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(file);
    body.extend_from_slice(b"\r\n--b42--\r\n");
    let req = Request::post("/v1/images/generations").header("content-type", "multipart/form-data; boundary=b42").body(Body::from(body)).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    (headers["x-litegen-cache"].to_str().unwrap().to_string(), body["id"].as_str().unwrap().to_string())
}

fn png(shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 64, image::Rgb([shade, 40, 90])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A multipart reference is its bytes, not its part's name. Two
/// people's photos, sent under one name with one prompt, used to share a
/// cache entry: the second got the first one's picture.
#[tokio::test]
async fn two_photos_sent_under_one_part_name_are_two_answers() {
    let app = app(|c| c.cache.enabled = true).await;
    let (first, a) = edit_of(&app, &png(200)).await;
    let (second, b) = edit_of(&app, &png(20)).await;
    assert_eq!((first.as_str(), second.as_str()), ("miss", "miss"), "another photo was answered from the cache");
    assert_ne!(a, b);
    let (again, c) = edit_of(&app, &png(200)).await;
    assert_eq!((again.as_str(), c), ("hit", a), "the same photo is still a hit");
}

#[tokio::test]
async fn cache_control_no_cache_and_no_store_opt_out() {
    let app = app(|c| c.cache.enabled = true).await;
    // no-store: looked up, never kept.
    assert_eq!(image(&app, "a hare", &[("cache-control", "no-store")]).await, "miss");
    assert_eq!(image(&app, "a hare", &[]).await, "miss", "the no-store answer was not kept");
    assert_eq!(image(&app, "a hare", &[]).await, "hit");
    // no-cache: a fresh answer, which is kept.
    assert_eq!(image(&app, "a hare", &[("cache-control", "no-cache")]).await, "bypass");
    assert_eq!(image(&app, "a hare", &[]).await, "hit");
    // Both: the cache is not touched at all.
    assert_eq!(image(&app, "an owl", &[("cache-control", "No-Cache, no-store")]).await, "bypass");
    assert_eq!(image(&app, "an owl", &[]).await, "miss", "nothing was kept");
}

#[tokio::test]
async fn a_route_turns_the_cache_on_or_off_for_its_models() {
    // Off globally, on for the route.
    let app_on = app(|_| {}).await;
    put_routes(&app_on, json!([{ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }], "cache_enabled": true, "cache_ttl_seconds": 60 }])).await;
    assert_eq!(image(&app_on, "a lynx", &[]).await, "miss");
    assert_eq!(image(&app_on, "a lynx", &[]).await, "hit");
    // On globally, off for the route.
    let app_off = app(|c| c.cache.enabled = true).await;
    put_routes(&app_off, json!([{ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }], "cache_enabled": false }])).await;
    assert_eq!(image(&app_off, "a lynx", &[]).await, "bypass");
    assert_eq!(image(&app_off, "a lynx", &[]).await, "bypass");
}

#[tokio::test]
async fn a_routes_ttl_expires_its_entries() {
    let app = app(|c| c.cache.enabled = true).await;
    put_routes(&app, json!([{ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }], "cache_enabled": true, "cache_ttl_seconds": 1 }])).await;
    assert_eq!(image(&app, "a wren", &[]).await, "miss");
    assert_eq!(image(&app, "a wren", &[]).await, "hit");
    tokio::time::sleep(std::time::Duration::from_millis(1300)).await;
    assert_eq!(image(&app, "a wren", &[]).await, "miss", "expired after the route's 1 s, not the global hour");
}

/// What a route leaves out of its cache settings is as the gateway's say: how
/// long its answers are kept neither turns the cache off (in YAML) nor goes
/// unheard (over the API) when it stands alone.
#[tokio::test]
async fn a_route_may_say_only_how_long_its_answers_are_kept() {
    let route = json!({ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }], "cache": { "ttl_seconds": 60 } });
    let in_yaml = app(|c| {
        c.cache.enabled = true;
        c.model_routes = vec![serde_json::from_value(route).unwrap()];
    })
    .await;
    assert_eq!(image(&in_yaml, "a wren", &[]).await, "miss");
    assert_eq!(image(&in_yaml, "a wren", &[]).await, "hit", "the cache is on, as for the gateway");

    let app = app(|c| c.cache.enabled = true).await;
    put_routes(&app, json!([{ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }], "cache_ttl_seconds": 1 }])).await;
    let (_, _, routes) = send(&app, "GET", "/v1/admin/routes", &[], None).await;
    assert_eq!((&routes["routes"][0]["cache_enabled"], &routes["routes"][0]["cache_ttl_seconds"]), (&Value::Null, &json!(1)), "{routes}");
    assert_eq!(image(&app, "a wren", &[]).await, "miss");
    assert_eq!(image(&app, "a wren", &[]).await, "hit");
    tokio::time::sleep(std::time::Duration::from_millis(1300)).await;
    assert_eq!(image(&app, "a wren", &[]).await, "miss", "expired after the route's 1 s, not the gateway's hour");
}

#[tokio::test]
async fn turning_the_cache_off_live_empties_it_and_resizing_rebuilds_it() {
    let app = app(|_| {}).await;
    let view = put_settings(&app, json!({ "cache_enabled": true })).await;
    assert_eq!(
        view["effective_cache"],
        json!({ "enabled": true, "ttl_seconds": 3600, "max_items": 10000, "max_bytes": 268435456, "charge_hits": true }),
        "{view}"
    );
    assert_eq!(image(&app, "a newt", &[]).await, "miss");
    assert_eq!(image(&app, "a newt", &[]).await, "hit");

    let view = put_settings(&app, json!({ "cache_enabled": false })).await;
    assert_eq!(view["cache_entries"], 0, "turned off, it is emptied: {view}");
    assert_eq!(image(&app, "a newt", &[]).await, "bypass");

    put_settings(&app, json!({ "cache_enabled": true })).await;
    assert_eq!(image(&app, "a newt", &[]).await, "miss", "nothing survived the switch-off");
    assert_eq!(image(&app, "a newt", &[]).await, "hit");
    let view = put_settings(&app, json!({ "cache_enabled": true, "cache_max_items": 5 })).await;
    assert_eq!(view["effective_cache"]["max_items"], 5, "{view}");
    assert_eq!(image(&app, "a newt", &[]).await, "miss", "a new size is a new, empty cache");
}

/// P7 (code review 2026-11-11): the local cache is bounded in memory by
/// default, not only in answers: a `b64_json` answer carries its image.
#[tokio::test]
async fn the_cache_is_bounded_in_bytes_by_default() {
    let app = app(|_| {}).await;
    let view = put_settings(&app, json!({ "cache_enabled": true })).await;
    assert_eq!(view["effective_cache"]["max_bytes"], 268_435_456, "{view}");
}

/// P7: `cache_max_bytes` is held to its range, 1 MiB to 64 GiB, as the
/// other cache settings are.
#[tokio::test]
async fn a_cache_max_bytes_outside_its_range_is_refused() {
    let app = app(|_| {}).await;
    for bad in [json!(1024), json!(68_719_476_737u64)] {
        let (status, _, body) = send(&app, "PUT", "/v1/admin/settings", &[], Some(json!({ "cache_max_bytes": bad }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "cache_max_bytes {bad}: {body}");
    }
    let view = put_settings(&app, json!({ "cache_enabled": true, "cache_max_bytes": 1_048_576 })).await;
    assert_eq!(view["effective_cache"]["max_bytes"], 1_048_576, "{view}");
}

/// Round 3 (2026-11-15): the view says the range each numeric setting takes
/// (`limits`), so a client such as the dashboard's Gateway form reads it
/// instead of keeping a copy, and the PUT holds every setting to exactly
/// that range: both ends are taken, one past either end is a 400 that names
/// the setting.
#[tokio::test]
async fn the_settings_view_says_the_range_each_setting_takes() {
    let app = app(|_| {}).await;
    let (status, _, view) = send(&app, "GET", "/v1/admin/settings", &[], None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let limits = view["limits"].as_object().cloned().unwrap_or_default();
    let mut named: Vec<&str> = limits.keys().map(String::as_str).collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [
            "cache_max_bytes",
            "cache_max_items",
            "cache_ttl_seconds",
            "circuit_breaker_open_for_seconds",
            "circuit_breaker_threshold",
            "cost_markup_percent",
            "retry_backoff_ms",
            "retry_max_backoff_ms",
            "retry_max_retries",
            "storage_access_retention_days",
            "storage_access_signed_url_ttl_seconds",
            "vendor_timeout_seconds",
        ],
        "{view}"
    );
    for (field, range) in &limits {
        let (min, max) = (range["min"].as_u64().expect("a whole min"), range["max"].as_u64().expect("a whole max"));
        let setting = |v: u64| {
            let mut body = json!({});
            body[field.as_str()] = json!(v);
            body
        };
        for taken in [min, max] {
            let (status, _, body) = send(&app, "PUT", "/v1/admin/settings", &[], Some(setting(taken))).await;
            assert_eq!(status, StatusCode::OK, "{field} {taken}: {body}");
        }
        for refused in [Some(max + 1), min.checked_sub(1)].into_iter().flatten() {
            let (status, _, body) = send(&app, "PUT", "/v1/admin/settings", &[], Some(setting(refused))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{field} {refused}: {body}");
            let message = body["error"]["message"].as_str().unwrap_or_default();
            assert!(message.contains(field.as_str()), "{field} {refused}: {message}");
        }
    }
    assert_eq!(put_settings(&app, json!({})).await["limits"], view["limits"], "the PUT's answer says them too");
}

/// P7: a new `cache_max_bytes` is a new, empty cache, as a new `max_items` is.
#[tokio::test]
async fn changing_cache_max_bytes_live_rebuilds_the_cache() {
    let app = app(|c| c.cache.enabled = true).await;
    assert_eq!(image(&app, "a toad", &[]).await, "miss");
    assert_eq!(image(&app, "a toad", &[]).await, "hit");
    put_settings(&app, json!({ "cache_max_bytes": 8_388_608 })).await;
    assert_eq!(image(&app, "a toad", &[]).await, "miss", "a new byte budget is a new, empty cache");
    assert_eq!(image(&app, "a toad", &[]).await, "hit");
}

#[tokio::test]
async fn the_settings_view_counts_what_the_cache_holds() {
    let app = app(|c| c.cache.enabled = true).await;
    image(&app, "a vole", &[]).await;
    image(&app, "a mole", &[]).await;
    let (_, _, view) = send(&app, "GET", "/v1/admin/settings", &[], None).await;
    assert_eq!(view["cache_entries"], 2, "{view}");
    let (_, _, health) = send(&app, "GET", "/health", &[], None).await;
    assert_eq!(health["cache"], json!({ "enabled": true, "entries": 2 }), "{health}");
}

#[tokio::test]
async fn cache_counters_reach_metrics() {
    litegen::api::metrics::init_prometheus();
    let app = app(|c| c.cache.enabled = true).await;
    image(&app, "a crane", &[]).await;
    image(&app, "a crane", &[]).await;
    let (status, _, _) = send(&app, "GET", "/metrics", &[], None).await;
    assert_eq!(status, StatusCode::OK);
    let resp = app.clone().oneshot(Request::get("/metrics").body(Body::empty()).unwrap()).await.unwrap();
    let text = String::from_utf8(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap();
    assert!(text.contains(r#"litegen_cache_requests_total{result="hit"}"#), "{text}");
    assert!(text.contains(r#"litegen_cache_requests_total{result="miss"}"#), "{text}");
}

// ─── The metrics endpoint's settings (S7) ───────────────────────────────────

#[tokio::test]
async fn metrics_can_be_switched_off() {
    let app = app(|c| c.observability.metrics_enabled = false).await;
    let (status, _, _) = send(&app, "GET", "/metrics", &[], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "observability.metrics_enabled: false still served /metrics");
}

#[tokio::test]
async fn metrics_are_served_at_the_configured_path() {
    litegen::api::metrics::init_prometheus();
    let app = app(|c| c.observability.metrics_path = "/internal/metrics".into()).await;
    let (moved, _, _) = send(&app, "GET", "/internal/metrics", &[], None).await;
    let (old, _, _) = send(&app, "GET", "/metrics", &[], None).await;
    assert_eq!((moved, old), (StatusCode::OK, StatusCode::NOT_FOUND), "GET /internal/metrics, then GET /metrics");
}

/// With `metrics_require_auth`, the metrics need a credential that may read
/// the deployment: in single-tenant mode, any key with `read` acting in the
/// deployment's org, and the master key.
#[tokio::test]
async fn metrics_can_require_a_key() {
    use litegen::db::sqlite::SqliteDatabase;
    let db = std::sync::Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let dir = tempfile::tempdir().unwrap();
    let app =
        harness::app_over_with(db, dir.path(), |c| c.observability.metrics_require_auth = true, Some("test-master"), litegen::config::Mode::SingleTenant).await;
    let master = [("authorization", "Bearer test-master")];
    let key = |scopes: &'static str| {
        let app = app.clone();
        async move {
            let (status, _, created) = send(&app, "POST", "/v1/keys", &master, Some(json!({ "name": format!("metrics-{scopes}"), "scopes": scopes }))).await;
            assert_eq!(status, StatusCode::CREATED, "{created}");
            format!("Bearer {}", created["key"].as_str().unwrap())
        }
    };
    let (reader, generator) = (key("read").await, key("generate").await);
    let (anonymous, _, _) = send(&app, "GET", "/metrics", &[], None).await;
    let (as_master, _, _) = send(&app, "GET", "/metrics", &master, None).await;
    let (as_reader, _, _) = send(&app, "GET", "/metrics", &[("authorization", reader.as_str())], None).await;
    let (as_generator, _, _) = send(&app, "GET", "/metrics", &[("authorization", generator.as_str())], None).await;
    assert_eq!(
        (anonymous, as_master, as_reader, as_generator),
        (StatusCode::UNAUTHORIZED, StatusCode::OK, StatusCode::OK, StatusCode::FORBIDDEN),
        "no credential, the master key, a read key, a generate-only key"
    );
}

/// The credential `metrics_require_auth` asks for guards the metrics route
/// only: a path litegen doesn't serve stays a plain 404 for every caller, as
/// with the setting off, whether MCP is on or off (review M1).
#[tokio::test]
async fn requiring_a_key_for_metrics_leaves_unknown_paths_a_plain_404() {
    use litegen::db::sqlite::SqliteDatabase;
    for mcp in [false, true] {
        let db = std::sync::Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let dir = tempfile::tempdir().unwrap();
        let app = harness::app_over_with(
            db,
            dir.path(),
            move |c| {
                c.observability.metrics_require_auth = true;
                c.mcp.enabled = mcp;
            },
            Some("test-master"),
            litegen::config::Mode::SingleTenant,
        )
        .await;
        let master = [("authorization", "Bearer test-master")];
        let (status, _, created) = send(&app, "POST", "/v1/keys", &master, Some(json!({ "name": "unknown-paths", "scopes": "generate" }))).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let generator = format!("Bearer {}", created["key"].as_str().unwrap());
        for path in ["/no-such-path", "/v1/no-such-path"] {
            let (anonymous, _, _) = send(&app, "GET", path, &[], None).await;
            let (as_generator, _, _) = send(&app, "GET", path, &[("authorization", generator.as_str())], None).await;
            assert_eq!(
                (anonymous, as_generator),
                (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND),
                "GET {path} with no credential, then with a generate-only key (mcp.enabled: {mcp}): the metrics route's auth reached a path litegen doesn't serve"
            );
        }
        let (metrics, _, _) = send(&app, "GET", "/metrics", &[], None).await;
        assert_eq!(metrics, StatusCode::UNAUTHORIZED, "the metrics route itself still needs a credential (mcp.enabled: {mcp})");
    }
}

// ─── Retries ────────────────────────────────────────────────────────────────

/// `mock/rate-limited-image` answers its first call per prompt with a 429
/// whose `Retry-After` the prompt names (`wait=<ms>`), then an image.
async fn rate_limited(app: &Router, prompt: &str) -> (StatusCode, std::time::Duration, u32, Value) {
    let before = litegen::providers::image::mock::rate_limited_calls(prompt);
    let started = std::time::Instant::now();
    let (status, _, body) = send(app, "POST", "/v1/images/generations", &[], Some(json!({ "model": "mock/rate-limited-image", "prompt": prompt }))).await;
    (status, started.elapsed(), litegen::providers::image::mock::rate_limited_calls(prompt) - before, body)
}

#[tokio::test]
async fn a_rate_limited_call_is_retried_after_its_retry_after() {
    let app = app(|_| {}).await;
    let (status, took, calls, body) = rate_limited(&app, "wait=300 a heron").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(calls, 2, "refused once, then answered");
    assert!(took >= std::time::Duration::from_millis(300), "waited the vendor's Retry-After: {took:?}");
}

#[tokio::test]
async fn no_retries_allowed_means_the_first_refusal_stands() {
    let app = app(|c| c.retries.max_retries = 0).await;
    let (status, _, calls, body) = rate_limited(&app, "wait=50 a stork").await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert_eq!(calls, 1);
    assert!(body.to_string().contains("429"), "the vendor's refusal reaches the caller: {body}");
}

#[tokio::test]
async fn a_retry_after_past_the_ceiling_is_not_waited_for() {
    let app = app(|_| {}).await;
    put_settings(&app, json!({ "retry_max_backoff_ms": 1000 })).await;
    let (status, took, calls, body) = rate_limited(&app, "wait=5000 an ibis").await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert_eq!(calls, 1, "not retried");
    assert!(took < std::time::Duration::from_secs(2), "the request did not hold for 5 s: {took:?}");
}

// ─── The vendor timeout and the breaker, live ───────────────────────────────

#[tokio::test]
async fn the_vendor_timeout_changes_live() {
    let app = app(|_| {}).await;
    let view = put_settings(&app, json!({ "vendor_timeout_seconds": 5, "circuit_breaker_threshold": 9, "circuit_breaker_open_for_seconds": 7 })).await;
    assert_eq!(view["effective_vendor_timeout_seconds"], 5, "{view}");
    assert_eq!(view["effective_circuit_breaker"], json!({ "threshold": 9, "open_for_seconds": 7 }), "{view}");
    // mock/slow-image answers after a day: litegen gives up at the new 5 s.
    let started = std::time::Instant::now();
    let (status, _, body) =
        send(&app, "POST", "/v1/images/generations", &[], Some(json!({ "model": "mock/slow-image", "prompt": "a sloth, live timeout" }))).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{body}");
    let took = started.elapsed();
    assert!(took >= std::time::Duration::from_secs(5) && took < std::time::Duration::from_secs(9), "{took:?}");
}

// ─── Every replica in step ──────────────────────────────────────────────────

#[tokio::test]
async fn a_setting_saved_on_one_instance_reaches_another_after_a_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let open = || async { std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.expect("file sqlite")) };
    let (a, _) = harness::app_and_state_over(open().await, &dir.path().join("assets-a")).await;
    let (b, b_state) = harness::app_and_state_over(open().await, &dir.path().join("assets-b")).await;

    put_settings(&a, json!({ "cache_enabled": true, "retry_max_retries": 4 })).await;
    assert_eq!(image(&b, "a heron", &[]).await, "bypass", "B has not looked yet");

    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap(), "B found a change");
    let (_, _, after) = send(&b, "GET", "/v1/admin/settings", &[], None).await;
    assert_eq!(after["effective_cache"]["enabled"], true, "{after}");
    assert_eq!(after["effective_retries"]["max_retries"], 4, "{after}");
    assert_eq!(image(&b, "a gull", &[]).await, "miss", "B caches now");
    assert!(!litegen::management::runtime::refresh(&b_state).await.unwrap(), "nothing new the second time");

    // A runtime route saved on A reaches B the same way.
    put_routes(&a, json!([{ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }], "cache_enabled": false }])).await;
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    assert_eq!(image(&b, "a gull", &[]).await, "bypass", "B follows A's route");
}

// Two instances over one database file: two replicas of one deployment. Both
// hold the same secrets key, so a provider key saved on A decrypts on B.
async fn two_instances() -> (Router, std::sync::Arc<litegen::api::middleware::AppState>, Router, std::sync::Arc<litegen::api::middleware::AppState>) {
    let dir = tempfile::tempdir().unwrap().keep();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.display());
    let open = || async { std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.expect("file sqlite")) };
    let keyed = |c: &mut litegen::config::AppConfig| {
        c.secrets_key = Some(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [5u8; 32]));
    };
    let (a, a_state) = harness::app_and_state_over_with(open().await, &dir.join("assets-a"), keyed).await;
    let (b, b_state) = harness::app_and_state_over_with(open().await, &dir.join("assets-b"), keyed).await;
    (a, a_state, b, b_state)
}

/// A model that passes the runtime-model rules: the mock adapter's image model.
fn runtime_model_json(id: &str) -> Value {
    json!({
        "id": id,
        "provider": "mock",
        "media_type": "image",
        "display_name": "Runtime Mock",
        "description": "Created through the API",
        "pricing": { "base_cost_usd": 2.0 },
        "capabilities": { "text_to_image": true },
        "prompt": { "required": true, "max_length": 500 }
    })
}

#[tokio::test]
async fn a_runtime_model_saved_on_one_instance_reaches_another_after_a_refresh() {
    let (a, _, b, b_state) = two_instances().await;
    let (s, _, body) = send(&a, "POST", "/v1/admin/models", &[], Some(runtime_model_json("mock/runtime-one"))).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    assert_eq!(send(&b, "GET", "/v1/models/mock/runtime-one", &[], None).await.0, StatusCode::NOT_FOUND, "B hasn't looked");
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    assert_eq!(send(&b, "GET", "/v1/models/mock/runtime-one", &[], None).await.0, StatusCode::OK);
    assert!(!litegen::management::runtime::refresh(&b_state).await.unwrap(), "nothing new the second time");
    send(&a, "DELETE", "/v1/admin/models/mock/runtime-one", &[], None).await;
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    assert_eq!(send(&b, "GET", "/v1/models/mock/runtime-one", &[], None).await.0, StatusCode::NOT_FOUND, "gone from B too");
}

/// Behind one address an operator's page saves on one replica and reads from
/// another. That one showed what stood there before the save, for some seconds,
/// and the page's next save put it back.
#[tokio::test]
async fn an_operator_is_shown_what_was_saved_on_another_instance() {
    let (a, _, b, _) = two_instances().await;
    let on_b = async |path: &str| send(&b, "GET", path, &[], None).await.2;
    put_settings(&a, json!({ "cost_markup_percent": 7.5 })).await;
    let settings = on_b("/v1/admin/settings").await;
    assert_eq!(
        (settings["settings"]["cost_markup_percent"].as_f64(), settings["effective_cost_markup_percent"].as_f64()),
        (Some(7.5), Some(7.5)),
        "{settings}"
    );
    put_routes(&a, json!([{ "model": "mock/image-gen", "deployments": [{ "provider": "mock" }] }])).await;
    let routes = on_b("/v1/admin/routes").await;
    assert_eq!((routes["source"].as_str(), routes["routes"][0]["model"].as_str()), (Some("runtime"), Some("mock/image-gen")), "{routes}");
    send(&a, "POST", "/v1/admin/models", &[], Some(runtime_model_json("mock/runtime-one"))).await;
    assert_eq!(on_b("/v1/admin/models/mock/runtime-one").await["id"], "mock/runtime-one");
    send(&a, "PATCH", "/v1/admin/models/mock/runtime-one", &[], Some(json!({ "disabled": true }))).await;
    let models = on_b("/v1/admin/models").await;
    let one = models["data"].as_array().unwrap().iter().find(|m| m["id"] == "mock/runtime-one").cloned();
    assert_eq!(one.map(|m| m["disabled"].clone()), Some(json!(true)));
}

/// What an operator's page has just been shown by one instance, the next one lets them change: a save goes by what is stored.
/// B answered 404 for a model it hadn't heard of yet, and wrote its own over one that was there.
#[tokio::test]
async fn an_operator_changes_what_was_saved_on_another_instance() {
    let (a, _, b, _) = two_instances().await;
    let on = async |app: &Router, method: &str, path: &str, body: Option<Value>| {
        let (status, _, answer) = send(app, method, path, &[], body).await;
        (status.as_u16(), answer["error"]["code"].as_str().unwrap_or_default().to_string())
    };
    let done = |status: u16| (status, String::new());
    let at = |id: &str| format!("/v1/admin/models/{id}");
    for id in ["mock/one", "mock/two", "mock/three", "mock/four"] {
        // Nothing asks B between A's save and the change on B.
        assert_eq!(on(&a, "POST", "/v1/admin/models", Some(runtime_model_json(id))).await, done(201));
        let changed = match id {
            "mock/one" => on(&b, "POST", "/v1/admin/models", Some(runtime_model_json(id))).await,
            "mock/two" => on(&b, "PUT", &at(id), Some(runtime_model_json(id))).await,
            "mock/three" => on(&b, "PATCH", &at(id), Some(json!({ "disabled": true }))).await,
            _ => on(&b, "PUT", "/v1/admin/routes", Some(json!({ "routes": [{ "model": id, "deployments": [{ "provider": "mock" }] }] }))).await,
        };
        let expected = if id == "mock/one" { (409, "model_exists".to_string()) } else { done(200) };
        assert_eq!(changed, expected, "{id}");
    }
    assert_eq!(on(&a, "DELETE", &at("mock/two"), None).await, done(200));
    assert_eq!(on(&b, "PUT", &at("mock/two"), Some(runtime_model_json("mock/two"))).await, (404, "model_not_found".to_string()), "it isn't made again");
}

#[tokio::test]
async fn a_model_disabled_on_one_instance_is_refused_on_another() {
    let (a, _, b, b_state) = two_instances().await;
    send(&a, "PATCH", "/v1/admin/models/mock/image-gen", &[], Some(json!({ "disabled": true }))).await;
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    let (s, _, _) = send(&b, "POST", "/v1/images/generations", &[], Some(json!({ "model": "mock/image-gen", "prompt": "x" }))).await;
    assert_ne!(s, StatusCode::OK, "disabled on B");
    send(&a, "PATCH", "/v1/admin/models/mock/image-gen", &[], Some(json!({ "disabled": false }))).await;
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    let (s, _, body) = send(&b, "POST", "/v1/images/generations", &[], Some(json!({ "model": "mock/image-gen", "prompt": "x" }))).await;
    assert_eq!(s, StatusCode::OK, "enabled again on B: {body}");
}

#[tokio::test]
async fn a_provider_config_saved_on_one_instance_reaches_another() {
    let (a, _, b, b_state) = two_instances().await;
    let (s, _, put) = send(&a, "PUT", "/v1/admin/providers/openai", &[], Some(json!({ "api_key": "sk-test-123456" }))).await;
    assert_eq!(s, StatusCode::OK, "{put}");
    // A page is shown what is stored, not what B remembers.
    let (_, _, view) = send(&b, "GET", "/v1/admin/providers/openai", &[], None).await;
    assert_eq!((view["source"].as_str(), view["active"].as_bool()), (Some("runtime"), Some(true)), "{view}");
    assert!(!litegen::management::runtime::refresh(&b_state).await.unwrap(), "nothing new the second time");
    // Dropping the config on A takes the provider out of service on B too.
    send(&a, "DELETE", "/v1/admin/providers/openai", &[], None).await;
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    let (_, _, view) = send(&b, "GET", "/v1/admin/providers/openai", &[], None).await;
    assert_eq!(view["active"], false, "{view}");
}

/// provider-secrets (2026-11-15): an api_base from `litegen.yaml` or the
/// environment shows `[redacted]` for its user info too, and a save that
/// sends it back as shown (the dashboard's Configure form, before any
/// runtime config exists) keeps the whole URL in force.
#[tokio::test]
async fn a_configured_api_base_sent_back_as_shown_keeps_its_user_info() {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory sqlite"));
    let base = "https://proxy-user:proxy-pass-4410@gateway.example/v1";
    let (app, state) = harness::app_and_state_over_with(db, &dir, |c| {
        let openai = json!({ "api_key": "sk-env-key-4410", "api_base": base, "enabled": true });
        c.providers.insert("openai".into(), serde_json::from_value(openai).expect("openai config"));
    })
    .await;
    let (_, _, view) = send(&app, "GET", "/v1/admin/providers/openai", &[], None).await;
    assert_eq!(view["api_base"], "https://[redacted]@gateway.example/v1", "{view}");
    let (s, _, put) = send(&app, "PUT", "/v1/admin/providers/openai", &[], Some(json!({ "api_base": view["api_base"], "enabled": true }))).await;
    assert_eq!(s, StatusCode::OK, "{put}");
    assert_eq!(state.router.registry.registered_config("openai").await.unwrap().api_base.as_deref(), Some(base));
}

/// A provider row's `settings_json`, read from the database.
async fn stored_settings(state: &litegen::api::middleware::AppState, provider: &str) -> Value {
    let row = state.db.management().expect("a management store").get_provider_config(provider).await.unwrap().expect("a stored row");
    serde_json::from_str(&row.settings_json).unwrap()
}

/// provider-config (2026-11-15): `encrypt_provider_credentials` is one setting
/// for every replica, stored with the gateway settings. Turned on on one
/// instance, it encrypts the stored rows there. Another instance's save is
/// stored encrypted before that instance has even refreshed (a save reads the
/// stored setting after its write), and it reads the values from the rows
/// the first one encrypted. Turned off on the second, every row is stored as
/// versions before 2026-11-15 read it again.
#[tokio::test]
async fn the_credential_encryption_switch_holds_on_every_instance() {
    let (a, a_state, b, b_state) = two_instances().await;
    let (s, _, put) = send(
        &a,
        "PUT",
        "/v1/admin/providers/openai",
        &[],
        Some(json!({ "api_key": "sk-test-123456", "extra_headers": { "cf-aig-authorization": "Bearer cf-aig-token-9904" } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{put}");
    put_settings(&a, json!({ "encrypt_provider_credentials": true })).await;
    assert_eq!(stored_settings(&a_state, "openai").await["extra_headers"], json!({ "cf-aig-authorization": "[redacted]" }));

    let (s, _, put) =
        send(&b, "PUT", "/v1/admin/providers/mock", &[], Some(json!({ "extra_headers": { "Helicone-Auth": "Bearer helicone-token-9904" } }))).await;
    assert_eq!(s, StatusCode::OK, "{put}");
    assert_eq!(stored_settings(&b_state, "mock").await["extra_headers"], json!({ "Helicone-Auth": "[redacted]" }), "B's save follows the stored setting");
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap(), "B found A's changes");
    let openai = b_state.router.registry.registered_config("openai").await.unwrap();
    assert_eq!(openai.extra_headers.get("cf-aig-authorization").map(String::as_str), Some("Bearer cf-aig-token-9904"), "B sends the value A encrypted");

    put_settings(&b, json!({ "encrypt_provider_credentials": null })).await;
    assert_eq!(stored_settings(&a_state, "openai").await["extra_headers"], json!({ "cf-aig-authorization": "Bearer cf-aig-token-9904" }));
    assert_eq!(stored_settings(&a_state, "mock").await["extra_headers"], json!({ "Helicone-Auth": "Bearer helicone-token-9904" }));
}

/// provider-config (2026-11-15, a customer's bug): the dashboard's Configure
/// form saves only the key, the api_base and the enabled flag. Sent as a PUT,
/// that dropped the headers, model mapping, options and region set through
/// the API; sent as a PATCH, as the form sends it (a blank key is `null`), it
/// keeps them, and the key from the environment stays in force.
#[tokio::test]
async fn a_dashboard_save_keeps_the_settings_set_through_the_api() {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory sqlite"));
    let (app, state) = harness::app_and_state_over_with(db, &dir, |c| {
        c.secrets_key = Some(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [5u8; 32]));
        let openai = json!({ "api_key": "sk-env-key-7731", "enabled": true });
        c.providers.insert("openai".into(), serde_json::from_value(openai).expect("openai config"));
    })
    .await;
    let set = json!({
        "extra_headers": { "OpenAI-Organization": "org-7731" },
        "model_mapping": { "openai/gpt-image-2": "my-deployment" },
        "region": "eu-west-1",
    });
    let (s, _, put) = send(&app, "PUT", "/v1/admin/providers/openai", &[], Some(set)).await;
    assert_eq!(s, StatusCode::OK, "{put}");
    let (_, _, view) = send(&app, "GET", "/v1/admin/providers/openai", &[], None).await;
    let form = json!({ "api_key": null, "api_base": "https://gateway.example/v1", "enabled": view["enabled"] });
    let (s, _, saved) = send(&app, "PATCH", "/v1/admin/providers/openai", &[], Some(form)).await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(
        (&saved["extra_header_names"], &saved["model_mapping"], &saved["region"], &saved["api_base"]),
        (&json!(["OpenAI-Organization"]), &json!({ "openai/gpt-image-2": "my-deployment" }), &json!("eu-west-1"), &json!("https://gateway.example/v1")),
        "{saved}"
    );
    let live = state.router.registry.registered_config("openai").await.unwrap();
    assert_eq!((live.api_key.as_str(), live.extra_headers.get("OpenAI-Organization").map(String::as_str)), ("sk-env-key-7731", Some("org-7731")));
}

/// provider-config follow-up (2026-11-15): a key saved through the API over
/// the environment's could only go with the whole runtime config. A PATCH
/// that sends it as `""` removes that key alone: the environment's key is in
/// force again, and the rest of the runtime config stays.
#[tokio::test]
async fn a_key_a_patch_removes_falls_back_to_the_environments() {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory sqlite"));
    let (app, state) = harness::app_and_state_over_with(db, &dir, |c| {
        c.secrets_key = Some(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [5u8; 32]));
        let openai = json!({ "api_key": "sk-env-key-5520", "enabled": true });
        c.providers.insert("openai".into(), serde_json::from_value(openai).expect("openai config"));
    })
    .await;
    let set = json!({ "api_key": "sk-runtime-key-6631", "extra_headers": { "OpenAI-Organization": "org-5520" } });
    let (s, _, put) = send(&app, "PUT", "/v1/admin/providers/openai", &[], Some(set)).await;
    assert_eq!(s, StatusCode::OK, "{put}");
    assert_eq!(state.router.registry.registered_config("openai").await.unwrap().api_key, "sk-runtime-key-6631");

    let (s, _, saved) = send(&app, "PATCH", "/v1/admin/providers/openai", &[], Some(json!({ "api_key": "" }))).await;
    assert_eq!((s, &saved["key_hint"]), (StatusCode::OK, &json!("…5520")), "{saved}");
    let live = state.router.registry.registered_config("openai").await.unwrap();
    assert_eq!((live.api_key.as_str(), live.extra_headers.get("OpenAI-Organization").map(String::as_str)), ("sk-env-key-5520", Some("org-5520")));
}

#[tokio::test]
async fn a_failed_refresh_keeps_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.expect("file sqlite"));
    let (app, state) = harness::app_and_state_over(db, &dir.path().join("assets")).await;
    put_settings(&app, json!({ "cache_enabled": true })).await;
    // The settings table gone: every read of it fails.
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query("DROP TABLE gateway_settings").execute(&pool).await.unwrap();
    assert!(litegen::management::runtime::refresh(&state).await.is_err());
    let (_, _, view) = send(&app, "GET", "/v1/admin/settings", &[], None).await;
    assert_eq!(view["effective_cache"]["enabled"], true, "kept: {view}");
}

// ─── The cache's shared tier ────────────────────────────────────────────────

/// Two replicas over one database whose caches share a Redis (the harness's
/// routers have none of their own, so the tier goes onto each cache). Skipped
/// without `LITEGEN_REDIS_TEST_URL`.
#[tokio::test]
async fn turning_the_cache_off_empties_the_shared_tier_and_every_replicas_memory() {
    let Some((shared_a, shared_b)) = litegen::shared::testing::two_shared().await else { return };
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let open = || async { std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.expect("file sqlite")) };
    let cached = |c: &mut litegen::config::AppConfig| c.cache.enabled = true;
    let (a, a_state) = harness::app_and_state_over_with(open().await, &dir.path().join("assets-a"), cached).await;
    let (b, b_state) = harness::app_and_state_over_with(open().await, &dir.path().join("assets-b"), cached).await;
    a_state.router.cache.attach_shared(shared_a);
    b_state.router.cache.attach_shared(shared_b);

    assert_eq!(image(&a, "a heron", &[]).await, "miss");
    a_state.router.cache.flush_shared_writes().await;
    assert_eq!(image(&b, "a heron", &[]).await, "hit", "B reads A's answer from the shared tier");
    assert_eq!(b_state.router.cache.entry_count().await, 1, "and keeps a copy");

    put_settings(&a, json!({ "cache_enabled": false })).await;
    // Before B has applied the change, only the epoch can tell it.
    b_state.router.cache.sync_epoch().await;
    assert_eq!(b_state.router.cache.entry_count().await, 0, "B's memory is emptied by the epoch");
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap(), "B applies the change");
    assert_eq!(image(&b, "a heron", &[]).await, "bypass");

    // Back on: nothing the shared tier held before the switch-off is left.
    put_settings(&a, json!({ "cache_enabled": true })).await;
    assert!(litegen::management::runtime::refresh(&b_state).await.unwrap());
    assert_eq!(image(&b, "a heron", &[]).await, "miss", "the shared tier was emptied with the cache");
    b_state.router.cache.flush_shared_writes().await;
    assert_eq!(image(&a, "a heron", &[]).await, "hit", "and B's new answer is shared again");
}
