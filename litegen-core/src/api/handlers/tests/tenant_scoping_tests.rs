use super::super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::{middleware, routing::{get, post}};
use tower::ServiceExt;
use crate::api::middleware::{auth_middleware, AppState, DEFAULT_ORG_ID, DEFAULT_APP_ID};
use crate::capabilities::CapabilityRegistry;
use crate::config::{AppConfig, CacheGlobalConfig, Mode};
use crate::db::sqlite::SqliteDatabase;
use crate::db::DatabaseStore;
use crate::proxy::cache::GenerationCache;
use crate::proxy::materializer::{Materializer, MaterializeError, TempStorage};
use crate::proxy::registry::ProviderRegistry;
use crate::proxy::router::ProxyRouter;
use crate::proxy::storage::LocalStore;
use crate::types::{Application, Organization};
use bytes::Bytes;

struct NoopStorageT;
#[async_trait::async_trait]
impl TempStorage for NoopStorageT {
    async fn put(&self, key: &str, _b: Bytes, _ct: &str) -> Result<String, MaterializeError> {
        Ok(format!("local://{}", key))
    }
    async fn delete(&self, _k: &str) -> Result<(), MaterializeError> { Ok(()) }
}

async fn build_db() -> Arc<SqliteDatabase> {
    Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("db"))
}

fn make_org(id: &str, slug: &str) -> Organization {
    let now = chrono::Utc::now();
    Organization {
        id: id.to_string(), name: format!("Org {slug}"), slug: slug.to_string(),
        plan: "free".to_string(), status: "active".to_string(),
        created_at: now, updated_at: now,
    }
}
fn make_app(id: &str, org_id: &str, slug: &str) -> Application {
    let now = chrono::Utc::now();
    Application {
        id: id.to_string(), org_id: org_id.to_string(), name: format!("App {slug}"),
        slug: slug.to_string(), status: "active".to_string(),
        created_at: now, updated_at: now,
    }
}

pub(in crate::api::handlers) async fn build_state(db: Arc<SqliteDatabase>, mode: Mode, master_key: Option<String>) -> Arc<AppState> {
    let registry = Arc::new(ProviderRegistry::new());
    let config = Arc::new(AppConfig::default());
    let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
    let image_store = Arc::new(LocalStore);
    let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));
    let mat = Arc::new(Materializer::new(Arc::new(NoopStorageT), reqwest::Client::new()));
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); p.push("models");
    let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("models"));
    Arc::new(AppState {
        router, db, master_key, registry: cap_registry, materializer: mat,
        rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
        in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),
        oauth: crate::auth::oauth::OAuthConfig::default(),
        mode,
        secrets_key: None,
        dev: crate::config::DevFlags::default(),
        allow_password: true,
    })
}

fn build_router(state: Arc<AppState>) -> axum::Router {
    let auth_state = state.clone();
    axum::Router::new()
        .route("/v1/keys", post(create_api_key).get(list_api_keys))
        .route("/v1/generations", get(list_generations))
        .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
            let s = auth_state.clone();
            async move {
                let headers = req.headers().clone();
                auth_middleware(headers, s, req, next).await
            }
        }))
        .with_state(state)
}

// POST /v1/keys returns a pk_live_ id and an sk_live_ secret (single_tenant master ctx).
#[tokio::test]
async fn create_key_returns_id_and_secret() {
    let db = build_db().await;
    let state = build_state(db, Mode::SingleTenant, None).await;
    let app = build_router(state);

    let body = serde_json::to_vec(&serde_json::json!({"name": "k", "scopes": "generate,read"})).unwrap();
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json").body(Body::from(body)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(created["public_id"].as_str().unwrap().starts_with("pk_live_"), "public_id should be pk_live_");
    assert!(created["key"].as_str().unwrap().starts_with("sk_live_"), "secret should be sk_live_");
}

// A created sk_live_ secret authenticates via Bearer and is scoped to its tenant.
#[tokio::test]
async fn bearer_secret_authenticates_and_scopes() {
    let db = build_db().await;
    // master_key set so Bearer path validates DB keys (no dev bypass).
    let state = build_state(db.clone(), Mode::SingleTenant, Some("master".to_string())).await;
    let app = build_router(state.clone());

    // Create a key under the default-org master context.
    let body = serde_json::to_vec(&serde_json::json!({"name": "bk", "scopes": "generate,read,admin"})).unwrap();
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("authorization", "Bearer master")
        .header("content-type", "application/json").body(Body::from(body)).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let secret = created["key"].as_str().unwrap().to_string();

    // Use the secret as a Bearer token to call a read route → 200 + sees default-org data.
    db.insert_generation("g-bearer-1", None, "mock/v", "mock", "video", None, 0.0, Some(DEFAULT_ORG_ID), Some(DEFAULT_APP_ID)).await.unwrap();
    let req = Request::builder().method("GET").uri("/v1/generations")
        .header("authorization", format!("Bearer {}", secret))
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "bearer sk_live_ should authenticate");
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(listed["total"], 1, "should see the default-org generation");
}

// A hosted master/platform key (org_id None) is rejected by tenant-data routes.
#[tokio::test]
async fn tenant_data_route_rejects_no_org() {
    let db = build_db().await;
    let state = build_state(db, Mode::Hosted, Some("master".to_string())).await;
    let app = build_router(state);

    // GET /v1/keys with the hosted master key → 403 (no active org).
    let req = Request::builder().method("GET").uri("/v1/keys")
        .header("authorization", "Bearer master").body(Body::empty()).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "hosted master GET /v1/keys → 403");

    // GET /v1/generations likewise → 403.
    let req = Request::builder().method("GET").uri("/v1/generations")
        .header("authorization", "Bearer master").body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "hosted master GET /v1/generations → 403");
}

// A generation under app A is not visible to a Bearer key scoped to app B.
#[tokio::test]
async fn generations_are_isolated_per_tenant_via_endpoint() {
    let db = build_db().await;
    // Two orgs/apps; one key in each.
    db.create_organization(&make_org("org-a", "org-a")).await.unwrap();
    db.create_organization(&make_org("org-b", "org-b")).await.unwrap();
    db.create_application(&make_app("app-a", "org-a", "app-a")).await.unwrap();
    db.create_application(&make_app("app-b", "org-b", "app-b")).await.unwrap();

    let kp_a = crate::auth::secrets::generate_key_pair();
    let kp_b = crate::auth::secrets::generate_key_pair();
    db.create_api_key_scoped("org-a", "app-a", &kp_a.public_id, "ka", &kp_a.secret_hash, &kp_a.prefix, None, None, "generate,read", None, None).await.unwrap();
    db.create_api_key_scoped("org-b", "app-b", &kp_b.public_id, "kb", &kp_b.secret_hash, &kp_b.prefix, None, None, "generate,read", None, None).await.unwrap();

    // One generation per tenant.
    db.insert_generation("gen-org-a", None, "mock/v", "mock", "video", None, 0.0, Some("org-a"), Some("app-a")).await.unwrap();
    db.insert_generation("gen-org-b", None, "mock/v", "mock", "video", None, 0.0, Some("org-b"), Some("app-b")).await.unwrap();

    let state = build_state(db, Mode::Hosted, Some("master".to_string())).await;
    let app = build_router(state);

    // Caller with app-A key sees only A's generation.
    let req = Request::builder().method("GET").uri("/v1/generations")
        .header("authorization", format!("Bearer {}", kp_a.secret)).body(Body::empty()).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(listed["total"], 1, "app-A key should see exactly one row");
    assert_eq!(listed["data"][0]["id"], "gen-org-a");
    assert!(listed["data"].as_array().unwrap().iter().all(|g| g["id"] != "gen-org-b"), "must not see app-B's row");
}

// SSRF: in hosted mode a tenant must not be able to register a webhook URL
// that targets an internal address. Uses literal IPs so the test needs no DNS.
#[tokio::test]
async fn hosted_rejects_private_webhook_url_on_key_create() {
    let db = build_db().await;
    db.create_organization(&make_org("org-a", "org-a")).await.unwrap();
    db.create_application(&make_app("app-a", "org-a", "app-a")).await.unwrap();
    let kp = crate::auth::secrets::generate_key_pair();
    db.create_api_key_scoped("org-a", "app-a", &kp.public_id, "ka", &kp.secret_hash, &kp.prefix, None, None, "generate,read", None, None).await.unwrap();

    let state = build_state(db, Mode::Hosted, Some("master".to_string())).await;
    let app = build_router(state);

    // Cloud metadata endpoint → rejected.
    let body = serde_json::to_vec(&serde_json::json!({
        "name": "evil", "webhook_url": "http://169.254.169.254/latest/meta-data/"
    })).unwrap();
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("authorization", format!("Bearer {}", kp.secret))
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "private webhook_url must be rejected in hosted mode");

    // A public literal IP is accepted (no DNS needed).
    let body = serde_json::to_vec(&serde_json::json!({
        "name": "ok", "webhook_url": "https://93.184.216.34/hook"
    })).unwrap();
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("authorization", format!("Bearer {}", kp.secret))
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED, "public webhook_url should be accepted");
}

// In single-tenant mode the deployment's own keys may point a webhook
// inside: here the dev bypass makes the key, so it has no owner. A
// Member's key may not (SEC-STWEBHOOK, tests/key_scopes_api.rs).
#[tokio::test]
async fn single_tenant_allows_private_webhook_url() {
    let db = build_db().await;
    let state = build_state(db, Mode::SingleTenant, None).await;
    let app = build_router(state);

    let body = serde_json::to_vec(&serde_json::json!({
        "name": "local", "webhook_url": "http://127.0.0.1:9000/hook"
    })).unwrap();
    let req = Request::builder().method("POST").uri("/v1/keys")
        .header("content-type", "application/json")
        .body(Body::from(body)).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED, "the deployment's own key may use an internal webhook URL");
}
