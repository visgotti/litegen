use super::super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;
use crate::db::sqlite::SqliteDatabase;
use crate::db::testing::TestStore;
use crate::capabilities::CapabilityRegistry;
use crate::config::{AppConfig, CacheGlobalConfig};
use crate::proxy::cache::GenerationCache;
use crate::proxy::registry::ProviderRegistry;
use crate::proxy::router::ProxyRouter;
use crate::proxy::materializer::Materializer;
use crate::api::middleware::rate_limit::RateLimiter;

async fn build_state() -> Arc<AppState> {
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
    let registry = Arc::new(ProviderRegistry::new());
    let config = Arc::new(AppConfig::default());
    let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
    let router = Arc::new(ProxyRouter::new(registry, cache, config));
    let materializer = Arc::new(Materializer::new());
    let cap_registry = Arc::new(CapabilityRegistry::shipped());
    Arc::new(AppState {
        router, db, master_key: None, registry: cap_registry, materializer,
        rate_limiter: Arc::new(RateLimiter::new()),
        in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),

        oauth: crate::auth::oauth::OAuthConfig::default(),
        mode: crate::config::Mode::SingleTenant,
        secrets_key: None,
        dev: crate::config::DevFlags::default(),
        allow_password: true,
    })
}

fn build_test_router(state: Arc<AppState>) -> axum::Router {
    use axum::routing::{get, patch, post};
    use crate::api::middleware::auth_middleware;
    use axum::middleware;

    let auth_state = state.clone();
    axum::Router::new()
        .route("/v1/generations", get(list_generations))
        .route("/v1/generations/{id}", patch(cancel_generation))
        .route("/v1/keys", post(create_api_key))
        .route("/v1/keys/{id}/rotate", post(rotate_api_key))
        .route("/v1/keys/{id}/test-webhook", post(test_webhook))
        .route("/v1/logs", get(get_logs_filtered))
        .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
            let s = auth_state.clone();
            async move {
                let headers = req.headers().clone();
                auth_middleware(headers, s, req, next).await
            }
        }))
        .with_state(state)
}

// ── GET /v1/generations ─────────────────────────────────────────────────

#[tokio::test]
async fn list_generations_returns_owned_rows() {
    let state = build_state().await;
    state.db.insert_generation("lg-list-test-1", None, "mock/v", "mock", "video", None, 0.0, None, None).await.unwrap();

    let app = build_test_router(state);
    let req = Request::builder()
        .method("GET").uri("/v1/generations")
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["total"], 1);
    assert_eq!(body["data"][0]["id"], "lg-list-test-1");
}

// ── PATCH /v1/generations/{id} cancel ──────────────────────────────────

#[tokio::test]
async fn cancel_generation_pending_returns_cancelled() {
    let state = build_state().await;
    state.db.insert_generation("lg-cancel-ep-1", None, "mock/v", "mock", "video", None, 0.0, None, None).await.unwrap();

    let app = build_test_router(state);
    let body = serde_json::to_vec(&serde_json::json!({"status": "cancelled"})).unwrap();
    let req = Request::builder()
        .method("PATCH").uri("/v1/generations/lg-cancel-ep-1")
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let gen: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(gen["status"], "cancelled");
}

#[tokio::test]
async fn cancel_generation_completed_returns_409() {
    let state = build_state().await;
    state.db.insert_generation("lg-cancel-ep-2", None, "mock/v", "mock", "video", None, 0.0, None, None).await.unwrap();
    state.db.update_generation_status("lg-cancel-ep-2", "completed", 100, None, None, Some(chrono::Utc::now())).await.unwrap();

    let app = build_test_router(state);
    let body = serde_json::to_vec(&serde_json::json!({"status": "cancelled"})).unwrap();
    let req = Request::builder()
        .method("PATCH").uri("/v1/generations/lg-cancel-ep-2")
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn cancel_generation_marks_the_request_log_cancelled() {
    // A cancelled job leaves the poller's active window, so the cancel is
    // the only terminal transition its `pending` log row will ever see.
    let state = build_state().await;
    state.db.log_request("lg-cancel-log-1", "mock/v", "mock", "pending", "video", 0.0, 5, None, None, None, None).await.unwrap();
    state.db.insert_generation("lg-cancel-log-1", None, "mock/v", "mock", "video", None, 0.0, None, None).await.unwrap();
    let db = state.db.clone();

    let app = build_test_router(state);
    let body = serde_json::to_vec(&serde_json::json!({"status": "cancelled"})).unwrap();
    let req = Request::builder()
        .method("PATCH").uri("/v1/generations/lg-cancel-log-1")
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let (logs, _) = db.get_request_logs(1, 50).await.unwrap();
    let log = logs.iter().find(|l| l.id == "lg-cancel-log-1").unwrap();
    assert_eq!(log.status, GenerationStatus::Cancelled);
}

/// L18: a cancel gives back what the job was billed, and sends the
/// terminal webhook every other ending sends — the row as settled, with the
/// caller's metadata (L17).
#[tokio::test]
async fn a_cancel_refunds_the_job_and_sends_its_webhook() {
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/wh"))
        .and(body_partial_json(serde_json::json!({
            "status": "cancelled",
            "cost_usd": 0.0,
            "metadata": { "request": { "metadata": { "asset": "knight" } } },
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let state = build_state().await;
    let key = state.db.create_api_key(
        "wh", "wh-hash-cancel", "lg-wh", Some(5.0), None, "generate,read", Some(&format!("{}/wh", server.uri())),
    ).await.unwrap();
    state.db.atomic_charge_tokens(&key.id, 0.5).await.unwrap();
    state.db.log_request("lg-cancel-refund-1", "mock/priced-video", "mock", "pending", "video", 0.5, 5, None, None, None, None).await.unwrap();
    state.db.insert_generation(
        "lg-cancel-refund-1", Some(&key.id), "mock/priced-video", "mock", "video", Some("job-1"), 0.5, None, None,
    ).await.unwrap();
    state.db.merge_generation_metadata_if_active(
        "lg-cancel-refund-1", &serde_json::json!({ "request": { "metadata": { "asset": "knight" } } }),
    ).await.unwrap();
    let db = state.db.clone();

    let app = build_test_router(state);
    let req = Request::builder()
        .method("PATCH").uri("/v1/generations/lg-cancel-refund-1")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"status":"cancelled"}"#)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    // No mock video provider is registered here: nothing took the cancel.
    assert_eq!((body["status"].as_str(), body["cost_usd"].as_f64(), body["vendor_cancelled"].as_bool()), (Some("cancelled"), Some(0.0), Some(false)), "{body}");
    assert_eq!(db.get_api_key(&key.id).await.unwrap().unwrap().tokens_used, 0.0, "the quota is back");

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    server.verify().await;
}

// ── POST /v1/keys/{id}/rotate ───────────────────────────────────────────

#[tokio::test]
async fn rotate_key_issues_new_secret_in_place() {
    let state = build_state().await;
    let create_body = serde_json::to_vec(&serde_json::json!({
        "name": "rotate-test", "scopes": "generate,read", "token_quota": 10.0
    })).unwrap();
    let app = build_test_router(state.clone());
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json").body(Body::from(create_body)).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);

    let keys = state.db.list_api_keys().await.unwrap();
    let key_id = keys[0].id;
    let old_hash = keys[0].key_hash.clone();

    let req = Request::builder().method("POST")
        .uri(format!("/v1/keys/{}/rotate", key_id))
        .body(Body::empty()).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "rotate should return 200");
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let rotated: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

    // (a) name/scopes/quota preserved; same row id; new sk_live_ secret returned
    assert_eq!(rotated["name"], "rotate-test");
    assert_eq!(rotated["scopes"], "generate,read");
    assert_eq!(rotated["token_quota"], 10.0);
    assert_eq!(rotated["id"].as_str().unwrap(), key_id.to_string());
    assert!(rotated["key"].as_str().unwrap().starts_with("sk_live_"));
    assert!(rotated["public_id"].as_str().unwrap().starts_with("pk_live_"));

    // (b) same id stays active, but the stored hash changed (secret rotated)
    let key = state.db.get_api_key(&key_id).await.unwrap().unwrap();
    assert!(key.is_active, "rotated key should stay active");
    assert_ne!(key.key_hash, old_hash, "key hash should change after rotate");
}

// ── POST /v1/keys/{id}/test-webhook ────────────────────────────────────

#[tokio::test]
async fn test_webhook_without_url_returns_400() {
    let state = build_state().await;
    let create_body = serde_json::to_vec(&serde_json::json!({"name": "no-hook"})).unwrap();
    let app = build_test_router(state.clone());
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json").body(Body::from(create_body)).unwrap();
    app.clone().oneshot(req).await.unwrap();
    let keys = state.db.list_api_keys().await.unwrap();
    let key_id = keys[0].id;

    let req = Request::builder().method("POST")
        .uri(format!("/v1/keys/{}/test-webhook", key_id))
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], "no_webhook_configured");
}

#[tokio::test]
async fn test_webhook_delivers_to_mock_server() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let state = build_state().await;
    let webhook_url = format!("{}/hook", server.uri());
    let create_body = serde_json::to_vec(&serde_json::json!({
        "name": "hook-key", "webhook_url": webhook_url
    })).unwrap();
    let app = build_test_router(state.clone());
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json").body(Body::from(create_body)).unwrap();
    app.clone().oneshot(req).await.unwrap();
    let keys = state.db.list_api_keys().await.unwrap();
    let key_id = keys[0].id;

    let req = Request::builder().method("POST")
        .uri(format!("/v1/keys/{}/test-webhook", key_id))
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result["delivered"], true, "should be delivered");
    assert_eq!(result["status_code"], 200);
    server.verify().await;
}

#[tokio::test]
async fn test_webhook_503_returns_delivered_false() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/hook503"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;

    let state = build_state().await;
    let webhook_url = format!("{}/hook503", server.uri());
    let create_body = serde_json::to_vec(&serde_json::json!({
        "name": "hook-503-key", "webhook_url": webhook_url
    })).unwrap();
    let app = build_test_router(state.clone());
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json").body(Body::from(create_body)).unwrap();
    app.clone().oneshot(req).await.unwrap();
    let keys = state.db.list_api_keys().await.unwrap();
    let key_id = keys[0].id;

    let req = Request::builder().method("POST")
        .uri(format!("/v1/keys/{}/test-webhook", key_id))
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result["delivered"], false);
    assert_eq!(result["status_code"], 503);
    server.verify().await;
}

/// A test webhook is signed as a job's webhook is: HMAC-SHA256 of the raw
/// body with the key's stored `key_hash` as the secret (docs/RUNBOOK.md,
/// "Webhook deliveries failing", step 3), so a receiver that checks
/// signatures accepts it. It carries a delivery id too.
#[tokio::test]
async fn test_webhook_is_signed_with_the_keys_secret() {
    use hmac::{Hmac, Mac};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/signed-hook")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
    let state = build_state().await;
    let create_body = serde_json::to_vec(&serde_json::json!({
        "name": "signed-hook-key", "webhook_url": format!("{}/signed-hook", server.uri())
    })).unwrap();
    let app = build_test_router(state.clone());
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json").body(Body::from(create_body)).unwrap();
    app.clone().oneshot(req).await.unwrap();
    let key = state.db.list_api_keys().await.unwrap().remove(0);

    let req = Request::builder().method("POST")
        .uri(format!("/v1/keys/{}/test-webhook", key.id))
        .body(Body::empty()).unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::OK);

    let received = server.received_requests().await.unwrap_or_default();
    assert_eq!(received.len(), 1, "one test webhook");
    let header = |name: &str| received[0].headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.key_hash.as_bytes()).unwrap();
    mac.update(&received[0].body);
    let signed = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    assert_eq!(header("x-litegen-signature"), signed, "signed with the key's key_hash, as a job's webhook is");
    assert!(header("x-litegen-delivery-id").starts_with("whd-"), "it carries a delivery id");
}

// ── GET /v1/logs?format=csv ─────────────────────────────────────────────

#[tokio::test]
async fn logs_csv_export_returns_csv_content_type() {
    let state = build_state().await;
    state.db.log_request("csv1", "mock/v", "mock", "completed", "image", 0.01, 100, None, None, None, None).await.unwrap();

    let app = build_test_router(state);
    let req = Request::builder()
        .method("GET").uri("/v1/logs?format=csv")
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let ct = resp.headers().get("content-type").unwrap().to_str().unwrap();
    assert!(ct.starts_with("text/csv"), "content-type should be text/csv, got: {}", ct);

    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body = std::str::from_utf8(&bytes).unwrap();
    // Header row
    assert!(body.starts_with("id,"), "CSV should start with header row 'id,...', got: {}", &body[..body.len().min(50)]);
    // Data row contains our log
    assert!(body.contains("csv1"), "CSV should contain the log id");
}

// ── GET /v1/logs with filters ───────────────────────────────────────────

#[tokio::test]
async fn logs_filter_by_model_via_handler() {
    let state = build_state().await;
    state.db.log_request("log1", "mock/image-gen", "mock", "completed", "image", 0.0, 10, None, None, None, None).await.unwrap();
    state.db.log_request("log2", "openai/dall-e-3", "openai", "completed", "image", 0.01, 20, None, None, None, None).await.unwrap();
    state.db.log_request("log3", "mock/image-gen", "mock", "failed", "image", 0.0, 5, Some("err"), None, None, None).await.unwrap();

    let app = build_test_router(state);
    let req = Request::builder()
        .method("GET").uri("/v1/logs?model=mock%2Fimage-gen")
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["total"], 2, "should return 2 mock logs");
    assert!(body["data"].as_array().unwrap().iter().all(|l| l["model"] == "mock/image-gen"));
}

/// Create a key via the API, then query the audit log for key.create action.
#[tokio::test]
async fn audit_log_records_key_create() {
    use axum::routing::{get, post};
    use axum::middleware;
    use crate::api::middleware::auth_middleware;

    let state = build_state().await;
    let auth_state = state.clone();
    let app = axum::Router::new()
        .route("/v1/keys", post(create_api_key))
        .route("/v1/audit", get(list_audit))
        .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
            let s = auth_state.clone();
            async move {
                let headers = req.headers().clone();
                auth_middleware(headers, s, req, next).await
            }
        }))
        .with_state(state);

    // POST /v1/keys
    let body = serde_json::to_vec(&serde_json::json!({
        "name": "audit-test-key",
        "scopes": "generate"
    })).unwrap();
    let req = Request::builder()
        .method("POST").uri("/v1/keys")
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED, "POST /v1/keys should return 201");

    // The entry is written in the background, after the answer.
    let body = async {
        loop {
            let req = Request::get("/v1/audit?action=key.create").body(Body::empty()).unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            if body["total"] != 0 {
                break body;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    let body = tokio::time::timeout(std::time::Duration::from_secs(20), body).await.expect("the entry is written");
    assert_eq!(body["total"], 1, "should have 1 audit entry for key.create");
    assert_eq!(body["data"][0]["action"], "key.create");
    assert_eq!(body["data"][0]["actor_label"], "master-key");
}

/// A handler that panics is answered as every other failure of litegen's own,
/// a 500 with the API's error body: only a billed request's was, and any
/// other's connection dropped with no answer at all. What it panicked with is
/// for the log, never the caller.
#[tokio::test]
async fn a_request_whose_handler_panics_is_answered_500() {
    use crate::providers::{GenerationOutput, ImageExtras, ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig};

    struct Panics;
    #[async_trait::async_trait]
    impl ImageProvider for Panics {
        fn name(&self) -> &str { "mock" }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool { true }
        async fn generate(
            &self,
            _model: &crate::capabilities::ModelSchema,
            _base: &BaseGenerationRequest,
            _extras: &ImageExtras,
            _materialized: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<GenerationOutput, ProviderError> {
            panic!("a vendor adapter that panics")
        }
        // Asked by the quote, and by the generation before it calls the vendor.
        fn preflight(&self, _model: &crate::capabilities::ModelSchema, _base: &BaseGenerationRequest, _extras: &ImageExtras, _roles: &[&str]) -> Result<(), ProviderError> {
            panic!("a check that panics")
        }
        async fn check_key(&self) -> KeyCheck {
            panic!("a key check that panics")
        }
    }

    let state = build_state().await;
    state.router.registry.register_mock_image(Arc::new(Panics)).await;
    let app = create_router(state);
    for (method, path) in [("POST", "/v1/images/generations"), ("GET", "/health")] {
        let request = Request::builder().method(method).uri(path).header("content-type", "application/json");
        let request = request.body(Body::from(r#"{"model":"mock/image-gen","prompt":"a fox"}"#)).unwrap();
        let mut resp = None;
        let lines = crate::util::test_logs::log_lines_of(async { resp = Some(app.clone().oneshot(request).await.unwrap()) }).await;
        let resp = resp.unwrap();
        assert!(lines.iter().any(|l| l.contains("ERROR") && l.contains("that panics")), "{path}: what it panicked with is in the log: {lines:#?}");
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR, "{path}");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!((&body["error"]["type"], &body["error"]["message"]), (&"internal_error".into(), &"internal server error".into()), "{path}: {body}");
        if path == "/health" {
            assert!(lines.iter().any(|l| l.contains("method=GET") && l.contains("route=/health")), "and where: {lines:#?}");
        }
    }
}

// ── GET /v1/refs/{token} ────────────────────────────────────────────────

/// A published image that can't be read just now isn't called gone: its vendor
/// would give up the job over it. It is told to ask again, and the log says why,
/// without the token, which opens the image.
#[tokio::test]
async fn a_published_reference_that_cannot_be_read_now_is_not_called_gone() {
    let dir = tempfile::tempdir().unwrap();
    let (base, secret) = ("https://litegen.example.com", "x".repeat(43));
    let token = format!("{}-{secret}.png", chrono::Utc::now().timestamp() + 600);
    // What is there can't be read.
    std::fs::create_dir_all(dir.path().join(crate::proxy::ref_publish::REFS_PREFIX).join(&token)).unwrap();
    let state = build_state().await;
    let store = Arc::new(crate::store::LocalModel3dStorage::new(dir.path(), base.into()));
    let later = Arc::new(crate::proxy::tenant_files::FileQueue(state.db.clone()));
    state.materializer.set_publisher(Arc::new(crate::proxy::ref_publish::RefPublisher::new(store, base.into(), later)));
    let app = create_router(state);
    let mut resp = None;
    let request = Request::get(format!("/v1/refs/{token}")).body(Body::empty()).unwrap();
    let lines = crate::util::test_logs::log_lines_of(async { resp = Some(app.oneshot(request).await.unwrap()) }).await;
    let resp = resp.unwrap();
    assert_eq!((resp.status(), resp.headers().get("retry-after").and_then(|v| v.to_str().ok())), (StatusCode::SERVICE_UNAVAILABLE, Some("1")));
    assert!(lines.iter().any(|l| l.contains("ERROR") && l.contains("reference") && l.contains("local read failed")), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains(&secret)), "{lines:#?}");
}
