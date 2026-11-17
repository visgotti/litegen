use super::super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::{middleware, routing::{delete, get}};
use tower::ServiceExt;
use crate::api::middleware::{auth_middleware, AppState};
use crate::auth::tokens::{generate_csrf_token, generate_session_token};
use crate::capabilities::CapabilityRegistry;
use crate::config::{AppConfig, CacheGlobalConfig};
use crate::db::sqlite::SqliteDatabase;
use crate::db::DatabaseStore;
use crate::proxy::cache::GenerationCache;
use crate::proxy::materializer::{Materializer, MaterializeError, TempStorage};
use crate::proxy::registry::ProviderRegistry;
use crate::proxy::router::ProxyRouter;
use crate::proxy::storage::LocalStore;
use crate::types::{Role, Session, User};
use bytes::Bytes;

struct NoopStorage2;
#[async_trait::async_trait]
impl TempStorage for NoopStorage2 {
    async fn put(&self, key: &str, _b: Bytes, _ct: &str) -> Result<String, MaterializeError> {
        Ok(format!("local://{}", key))
    }
    async fn delete(&self, _k: &str) -> Result<(), MaterializeError> { Ok(()) }
}

async fn build_db() -> Arc<SqliteDatabase> {
    Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("db"))
}

async fn build_state_with_key(db: Arc<SqliteDatabase>) -> Arc<AppState> {
    let registry = Arc::new(ProviderRegistry::new());
    let config = Arc::new(AppConfig::default());
    let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
    let image_store = Arc::new(LocalStore);
    let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));
    let mat = Arc::new(Materializer::new(Arc::new(NoopStorage2), reqwest::Client::new()));
    let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop(); p.push("models");
    let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("models"));
    Arc::new(AppState {
        router,
        db,
        master_key: Some("master".to_string()),
        registry: cap_registry,
        materializer: mat,
        rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
        in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),
        oauth: crate::auth::oauth::OAuthConfig::default(),
        mode: crate::config::Mode::SingleTenant,
        secrets_key: None,
        dev: crate::config::DevFlags::default(),
        allow_password: true,
    })
}

async fn seed_user_session(db: &Arc<SqliteDatabase>, role: Role, email: &str) -> (User, String, String) {
    let user = User {
        id: format!("u-{}", uuid::Uuid::new_v4()),
        email: email.to_string(),
        password_hash: None,
        role,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    db.create_user(&user).await.expect("create user");
    // Every account joins the default org at signup or invitation; the role
    // it holds there is the one its permissions come from.
    db.add_org_member(crate::api::middleware::DEFAULT_ORG_ID, &user.id, role).await.expect("join the default org");
    let session_token = generate_session_token();
    let csrf_token = generate_csrf_token();
    let sess = Session {
        id: session_token.clone(),
        user_id: user.id.clone(),
        created_at: chrono::Utc::now(),
        expires_at: chrono::Utc::now() + chrono::Duration::days(7),
        ip: None, user_agent: None,
        csrf_token: csrf_token.clone(),
    };
    db.create_session(&sess).await.expect("create session");
    (user, session_token, csrf_token)
}

fn build_keys_router_authed(state: Arc<AppState>) -> axum::Router {
    let auth_state = state.clone();
    axum::Router::new()
        .route("/v1/keys", get(list_api_keys).post(create_api_key))
        .route("/v1/keys/{id}", delete(revoke_api_key))
        .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
            let s = auth_state.clone();
            async move {
                let headers = req.headers().clone();
                auth_middleware(headers, s, req, next).await
            }
        }))
        .with_state(state)
}

#[tokio::test]
async fn member_session_only_sees_own_keys() {
    let db = build_db().await;
    let (member, member_sess, _) = seed_user_session(&db, Role::Member, "member@t.com").await;

    // Create one key as member (via DB directly, setting owner)
    db.create_api_key("member-key", "hash1", "lg-m", None, None, "generate,read", None).await.unwrap();
    let keys = db.list_api_keys().await.unwrap();
    db.set_api_key_owner(&keys[0].id, &member.id).await.unwrap();

    // Create another key not owned by member
    db.create_api_key("other-key", "hash2", "lg-o", None, None, "generate,read", None).await.unwrap();
    // no owner set for second key

    let app = build_keys_router_authed(build_state_with_key(db).await);
    let req = Request::builder()
        .uri("/v1/keys")
        .header("cookie", format!("litegen_session={}", member_sess))
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    // Member should only see their own key (1 row)
    assert_eq!(json["data"].as_array().unwrap().len(), 1);
    assert_eq!(json["data"][0]["name"], "member-key");
}

#[tokio::test]
async fn admin_sees_all_keys() {
    let db = build_db().await;
    let (_, admin_sess, _) = seed_user_session(&db, Role::Admin, "admin@t.com").await;

    // Create 2 keys with no owner
    db.create_api_key("k1", "h1", "lg-1", None, None, "generate", None).await.unwrap();
    db.create_api_key("k2", "h2", "lg-2", None, None, "generate", None).await.unwrap();

    let app = build_keys_router_authed(build_state_with_key(db).await);
    let req = Request::builder()
        .uri("/v1/keys")
        .header("cookie", format!("litegen_session={}", admin_sess))
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["data"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn member_cannot_revoke_other_users_key() {
    let db = build_db().await;
    let (member, member_sess, member_csrf) = seed_user_session(&db, Role::Member, "m@t.com").await;
    let (other, _, _) = seed_user_session(&db, Role::Member, "o@t.com").await;

    // Create a key owned by `other`
    db.create_api_key("others-key", "h1", "lg-x", None, None, "generate", None).await.unwrap();
    let keys = db.list_api_keys().await.unwrap();
    let key_id = keys[0].id;
    db.set_api_key_owner(&key_id, &other.id).await.unwrap();
    let _ = member.id; // suppress unused warning

    let app = build_keys_router_authed(build_state_with_key(db).await);
    let req = Request::builder()
        .method("DELETE")
        .uri(format!("/v1/keys/{}", key_id))
        .header("cookie", format!("litegen_session={}", member_sess))
        .header("x-csrf-token", member_csrf)
        .body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

/// A key made by a key takes that key's owner. When the calling key's row
/// is gone by the time it's read (deleted with its org or app mid-request),
/// the new key would have no owner and outlive everyone: refuse it instead.
#[tokio::test]
async fn a_key_whose_making_key_is_gone_is_refused() {
    let db = build_db().await;
    let state = build_state_with_key(db.clone()).await;
    let gone = KeyContext {
        key_id: Some(uuid::Uuid::new_v4()),
        scopes: vec![crate::api::middleware::Scope::Generate, crate::api::middleware::Scope::Read],
        rpm_limit: None,
        quota_remaining: None,
        webhook_url: None,
        user: None,
        permissions: vec![],
        session_id: None,
        org_id: Some(crate::api::middleware::DEFAULT_ORG_ID.to_string()),
        app_id: Some(crate::api::middleware::DEFAULT_APP_ID.to_string()),
        oauth_grant_id: None,
    };
    let request = CreateApiKeyRequest {
        name: "child".into(),
        token_quota: None,
        rpm_limit: None,
        scopes: "generate,read".into(),
        webhook_url: None,
        expires_at: None,
    };
    let resp = create_api_key(State(state), OptionalKeyContext(Some(gone)), Json(request)).await.into_response();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(db.list_api_keys().await.unwrap().is_empty(), "no ownerless key was left behind");
}
