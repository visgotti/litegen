/// Unit tests for auth_middleware — verifies that requests are accepted/rejected
/// based on the master key configuration.
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    #[tokio::test]
    async fn an_internal_error_names_its_code_as_a_string() {
        let resp = crate::api::middleware::internal_error_response("the key store is unreachable");
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"]["code"], "internal_error", "{v}");
    }

    use axum::{
        body::Body,
        extract::Request,
        http::StatusCode,
        middleware::{self, Next},
        response::IntoResponse,
        routing::get,
        Router,
    };
    use tower::ServiceExt;
    use uuid::Uuid;

    use crate::api::middleware::{auth_middleware, AppState};
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::db::DatabaseStore;
    use crate::db::prelude::*;
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::materializer::{Materializer, MaterializeError, TempStorage};
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use crate::proxy::storage::LocalStore;
    use crate::types::*;

    // ─── No-op database ────────────────────────────────────────────────────────

    struct NoopDb;

    #[async_trait::async_trait]
    impl GenerationStore for NoopDb {
        async fn insert_generation(
            &self, _id: &str, _key_id: Option<&uuid::Uuid>, _model: &str, _provider: &str,
            _media_type: &str, _provider_job_id: Option<&str>, _cost_usd: f64,
            _org_id: Option<&str>, _app_id: Option<&str>,
        ) -> Result<(), sqlx::Error> { Ok(()) }

        async fn update_generation_status(
            &self, _id: &str, _status: &str, _progress: i32, _result_url: Option<&str>,
            _error: Option<&str>, _completed_at: Option<chrono::DateTime<chrono::Utc>>,
        ) -> Result<(), sqlx::Error> { Ok(()) }

        async fn update_generation_metadata(&self, _id: &str, _metadata: &serde_json::Value) -> Result<(), sqlx::Error> { Ok(()) }

        async fn get_generation(&self, _id: &str) -> Result<Option<crate::types::Generation>, sqlx::Error> { Ok(None) }

        async fn list_active_generations(&self, _limit: u32) -> Result<Vec<crate::types::Generation>, sqlx::Error> { Ok(vec![]) }

        async fn list_generations(&self, _key_id: Option<&Uuid>, _page: u32, _per_page: u32) -> Result<Vec<crate::types::Generation>, sqlx::Error> { Ok(vec![]) }

        async fn count_generations(&self, _key_id: Option<&Uuid>) -> Result<i64, sqlx::Error> { Ok(0) }

        async fn cancel_generation(&self, _id: &str) -> Result<Option<crate::types::Generation>, sqlx::Error> { Ok(None) }
    }

    #[async_trait::async_trait]
    impl IdempotencyStore for NoopDb {
    }

    #[async_trait::async_trait]
    impl RequestLogStore for NoopDb {
        async fn update_request_log_status(&self, _id: &str, _status: &str, _error: Option<&str>) -> Result<(), sqlx::Error> { Ok(()) }

        async fn log_request(
            &self,
            _id: &str, _model: &str, _provider: &str, _status: &str,
            _media_type: &str, _cost_usd: f64, _latency_ms: i64,
            _error: Option<&str>, _metadata: Option<&serde_json::Value>,
            _org_id: Option<&str>, _app_id: Option<&str>,
        ) -> Result<(), sqlx::Error> { Ok(()) }

        async fn get_request_logs(&self, _page: u32, _per_page: u32)
            -> Result<(Vec<RequestLog>, u64), sqlx::Error> { Ok((vec![], 0)) }

        async fn get_request_logs_filtered(&self, _filters: &crate::types::LogFilters, _page: u32, _per_page: u32)
            -> Result<(Vec<RequestLog>, u64), sqlx::Error> { Ok((vec![], 0)) }
    }

    #[async_trait::async_trait]
    impl StatsStore for NoopDb {
        async fn get_stats(&self) -> Result<ProxyStats, sqlx::Error> {
            Ok(ProxyStats {
                total_requests: 0, successful_requests: 0, failed_requests: 0,
                total_cost_usd: 0.0, avg_latency_ms: 0.0, requests_per_minute: 0.0,
                models_used: vec![], providers_used: vec![],
                latency_percentiles: LatencyPercentiles { p50_ms: 0.0, p95_ms: 0.0, p99_ms: 0.0, sample_count: 0, window_minutes: 60 },
            })
        }
    }

    #[async_trait::async_trait]
    impl AuditStore for NoopDb {
    }

    #[async_trait::async_trait]
    impl ApiKeyStore for NoopDb {
        async fn create_api_key(
            &self, name: &str, key_hash: &str, key_prefix: &str,
            _token_quota: Option<f64>, _rpm_limit: Option<u32>, _scopes: &str, _webhook_url: Option<&str>,
        ) -> Result<ApiKey, sqlx::Error> {
            Ok(ApiKey {
                id: Uuid::new_v4(),
                name: name.to_string(),
                key_hash: key_hash.to_string(),
                key_prefix: key_prefix.to_string(),
                created_at: chrono::Utc::now(),
                expires_at: None,
                is_active: true,
                token_quota: None,
                tokens_used: 0.0,
                rpm_limit: None,
                scopes: "generate,read".to_string(),
                webhook_url: None,
                owner_user_id: None,
                org_id: None,
                app_id: None,
                public_id: None,
            })
        }

        async fn get_api_key(&self, _id: &Uuid) -> Result<Option<ApiKey>, sqlx::Error> { Ok(None) }

        async fn update_api_key(&self, _id: &Uuid, _req: &crate::types::UpdateApiKeyRequest) -> Result<Option<ApiKey>, sqlx::Error> { Ok(None) }

        async fn lookup_api_key_by_hash(&self, _key_hash: &str) -> Result<Option<ApiKey>, sqlx::Error> { Ok(None) }

        async fn atomic_charge_tokens(&self, _id: &Uuid, _cost_usd: f64) -> Result<f64, sqlx::Error> { Ok(0.0) }

        async fn validate_api_key(&self, _key_hash: &str)
            -> Result<Option<ApiKey>, sqlx::Error> { Ok(None) }

        async fn list_api_keys(&self) -> Result<Vec<ApiKey>, sqlx::Error> { Ok(vec![]) }

        async fn revoke_api_key(&self, _id: &Uuid) -> Result<bool, sqlx::Error> { Ok(false) }
    }

    #[async_trait::async_trait]
    impl WebhookStore for NoopDb {
    }

    #[async_trait::async_trait]
    impl AccountStore for NoopDb {
    }

    #[async_trait::async_trait]
    impl OrgStore for NoopDb {
    }

    #[async_trait::async_trait]
    impl FileStore for NoopDb {
    }

    #[async_trait::async_trait]
    impl DatabaseStore for NoopDb {
    }

    // ─── Minimal TempStorage ──────────────────────────────────────────────────

    struct NoopStorage;

    #[async_trait::async_trait]
    impl TempStorage for NoopStorage {
        async fn put(&self, key: &str, _bytes: bytes::Bytes, _ct: &str)
            -> Result<String, MaterializeError> { Ok(format!("local://{}", key)) }
        async fn delete(&self, _key: &str) -> Result<(), MaterializeError> { Ok(()) }
    }

    // ─── Build a minimal AppState with a given master_key ────────────────────

    async fn build_state(master_key: Option<&str>) -> Arc<AppState> {
        build_state_mode(master_key, crate::config::Mode::SingleTenant).await
    }

    async fn build_state_mode(
        master_key: Option<&str>,
        mode: crate::config::Mode,
    ) -> Arc<AppState> {
        build_state_over(Arc::new(NoopDb), master_key, mode).await
    }

    async fn build_state_over(
        db: Arc<dyn DatabaseStore>,
        master_key: Option<&str>,
        mode: crate::config::Mode,
    ) -> Arc<AppState> {
        let registry = Arc::new(ProviderRegistry::new());
        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(LocalStore);
        let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));

        let materializer = Arc::new(Materializer::new(
            Arc::new(NoopStorage),
            reqwest::Client::new(),
        ));

        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let cap_registry = Arc::new(
            CapabilityRegistry::from_dir(&p).expect("load shipped models")
        );

        Arc::new(AppState {
            router,
            db,
            master_key: master_key.map(|s| s.to_string()),
            registry: cap_registry,
            materializer,
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),

            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    /// Build a test router that wraps auth_middleware via a closure so we can
    /// capture the AppState without needing axum's State extractor.
    fn build_auth_router(state: Arc<AppState>) -> Router {
        async fn noop_handler() -> impl IntoResponse {
            StatusCode::OK
        }

        let state_for_mw = state.clone();
        Router::new()
            .route("/test", get(noop_handler))
            .layer(middleware::from_fn(move |req: Request, next: Next| {
                let state = state_for_mw.clone();
                async move {
                    let headers = req.headers().clone();
                    auth_middleware(headers, state, req, next).await
                }
            }))
    }

    // ─── Test: no master key → all requests allowed ───────────────────────────

    #[tokio::test]
    async fn no_master_key_allows_all_requests() {
        let state = build_state(None).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/test")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "No master key should allow unauthenticated requests");
    }

    // ─── Test: master key set + no auth header → 401 ──────────────────────────

    #[tokio::test]
    async fn master_key_set_rejects_missing_auth_header() {
        let state = build_state(Some("secret-master-key")).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/test")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "Missing auth should be 401");
    }

    // ─── Test: master key set + wrong key → 401 ──────────────────────────────

    #[tokio::test]
    async fn master_key_set_rejects_wrong_key() {
        let state = build_state(Some("correct-key")).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/test")
            .header("authorization", "Bearer wrong-key")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "Wrong key should be 401");
    }

    // ─── Test: master key set + correct key → 200 ────────────────────────────

    #[tokio::test]
    async fn master_key_set_accepts_correct_key() {
        let state = build_state(Some("correct-key")).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/test")
            .header("authorization", "Bearer correct-key")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "Correct key should be 200");
    }

    // ─── ValidKeyDb: returns a configurable key for lookup_api_key_by_hash ─────

    struct ValidKeyDb {
        key_hash: String,
        scopes: String,
        expires_at: Option<chrono::DateTime<chrono::Utc>>,
        is_active: bool,
        token_quota: Option<f64>,
        tokens_used: f64,
        rpm_limit: Option<u32>,
    }

    impl ValidKeyDb {
        fn active(hash: &str, scopes: &str) -> Self {
            Self {
                key_hash: hash.to_string(),
                scopes: scopes.to_string(),
                expires_at: None,
                is_active: true,
                token_quota: None,
                tokens_used: 0.0,
                rpm_limit: None,
            }
        }
    }

    #[async_trait::async_trait]
    impl GenerationStore for ValidKeyDb {
        async fn insert_generation(
            &self, _id: &str, _key_id: Option<&uuid::Uuid>, _model: &str, _provider: &str,
            _media_type: &str, _provider_job_id: Option<&str>, _cost_usd: f64,
            _org_id: Option<&str>, _app_id: Option<&str>,
        ) -> Result<(), sqlx::Error> { Ok(()) }

        async fn update_generation_status(
            &self, _id: &str, _status: &str, _progress: i32, _result_url: Option<&str>,
            _error: Option<&str>, _completed_at: Option<chrono::DateTime<chrono::Utc>>,
        ) -> Result<(), sqlx::Error> { Ok(()) }

        async fn update_generation_metadata(&self, _id: &str, _metadata: &serde_json::Value) -> Result<(), sqlx::Error> { Ok(()) }

        async fn get_generation(&self, _id: &str) -> Result<Option<crate::types::Generation>, sqlx::Error> { Ok(None) }

        async fn list_active_generations(&self, _limit: u32) -> Result<Vec<crate::types::Generation>, sqlx::Error> { Ok(vec![]) }

        async fn list_generations(&self, _key_id: Option<&Uuid>, _page: u32, _per_page: u32) -> Result<Vec<crate::types::Generation>, sqlx::Error> { Ok(vec![]) }

        async fn count_generations(&self, _key_id: Option<&Uuid>) -> Result<i64, sqlx::Error> { Ok(0) }

        async fn cancel_generation(&self, _id: &str) -> Result<Option<crate::types::Generation>, sqlx::Error> { Ok(None) }
    }

    #[async_trait::async_trait]
    impl IdempotencyStore for ValidKeyDb {
    }

    #[async_trait::async_trait]
    impl RequestLogStore for ValidKeyDb {
        async fn update_request_log_status(&self, _id: &str, _status: &str, _error: Option<&str>) -> Result<(), sqlx::Error> { Ok(()) }

        async fn log_request(&self, _id: &str, _model: &str, _provider: &str, _status: &str,
            _media_type: &str, _cost_usd: f64, _latency_ms: i64,
            _error: Option<&str>, _metadata: Option<&serde_json::Value>,
            _org_id: Option<&str>, _app_id: Option<&str>) -> Result<(), sqlx::Error> { Ok(()) }

        async fn get_request_logs(&self, _page: u32, _per_page: u32)
            -> Result<(Vec<RequestLog>, u64), sqlx::Error> { Ok((vec![], 0)) }

        async fn get_request_logs_filtered(&self, _filters: &crate::types::LogFilters, _page: u32, _per_page: u32)
            -> Result<(Vec<RequestLog>, u64), sqlx::Error> { Ok((vec![], 0)) }
    }

    #[async_trait::async_trait]
    impl StatsStore for ValidKeyDb {
        async fn get_stats(&self) -> Result<ProxyStats, sqlx::Error> {
            Ok(ProxyStats {
                total_requests: 0, successful_requests: 0, failed_requests: 0,
                total_cost_usd: 0.0, avg_latency_ms: 0.0, requests_per_minute: 0.0,
                models_used: vec![], providers_used: vec![],
                latency_percentiles: LatencyPercentiles { p50_ms: 0.0, p95_ms: 0.0, p99_ms: 0.0, sample_count: 0, window_minutes: 60 },
            })
        }
    }

    #[async_trait::async_trait]
    impl AuditStore for ValidKeyDb {
    }

    #[async_trait::async_trait]
    impl ApiKeyStore for ValidKeyDb {
        async fn create_api_key(&self, name: &str, key_hash: &str, key_prefix: &str,
            _token_quota: Option<f64>, _rpm_limit: Option<u32>, _scopes: &str, _webhook_url: Option<&str>,
        ) -> Result<ApiKey, sqlx::Error> {
            Ok(ApiKey {
                id: Uuid::new_v4(), name: name.to_string(), key_hash: key_hash.to_string(),
                key_prefix: key_prefix.to_string(), created_at: chrono::Utc::now(),
                expires_at: None, is_active: true, token_quota: None, tokens_used: 0.0,
                rpm_limit: None, scopes: "generate,read".to_string(), webhook_url: None,
                owner_user_id: None, org_id: None, app_id: None, public_id: None,
            })
        }

        async fn get_api_key(&self, _id: &Uuid) -> Result<Option<ApiKey>, sqlx::Error> { Ok(None) }

        async fn update_api_key(&self, _id: &Uuid, _req: &crate::types::UpdateApiKeyRequest) -> Result<Option<ApiKey>, sqlx::Error> { Ok(None) }

        async fn lookup_api_key_by_hash(&self, key_hash: &str) -> Result<Option<ApiKey>, sqlx::Error> {
            if key_hash == self.key_hash && self.is_active {
                Ok(Some(ApiKey {
                    id: Uuid::nil(),
                    name: "test".to_string(),
                    key_hash: key_hash.to_string(),
                    key_prefix: "lg-test".to_string(),
                    created_at: chrono::Utc::now(),
                    expires_at: self.expires_at,
                    is_active: self.is_active,
                    token_quota: self.token_quota,
                    tokens_used: self.tokens_used,
                    rpm_limit: self.rpm_limit,
                    scopes: self.scopes.clone(),
                    webhook_url: None,
                    owner_user_id: None,
                    org_id: None,
                    app_id: None,
                    public_id: None,
                }))
            } else {
                Ok(None)
            }
        }

        async fn atomic_charge_tokens(&self, _id: &Uuid, _cost_usd: f64) -> Result<f64, sqlx::Error> { Ok(0.0) }

        async fn validate_api_key(&self, key_hash: &str) -> Result<Option<ApiKey>, sqlx::Error> {
            self.lookup_api_key_by_hash(key_hash).await
        }

        async fn list_api_keys(&self) -> Result<Vec<ApiKey>, sqlx::Error> { Ok(vec![]) }

        async fn revoke_api_key(&self, _id: &Uuid) -> Result<bool, sqlx::Error> { Ok(false) }
    }

    #[async_trait::async_trait]
    impl WebhookStore for ValidKeyDb {
    }

    #[async_trait::async_trait]
    impl AccountStore for ValidKeyDb {
    }

    #[async_trait::async_trait]
    impl OrgStore for ValidKeyDb {
    }

    #[async_trait::async_trait]
    impl FileStore for ValidKeyDb {
    }

    #[async_trait::async_trait]
    impl DatabaseStore for ValidKeyDb {
    }

    /// Hash a plaintext key to SHA-256 hex.
    fn sha256_hex(s: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(s.as_bytes());
        hex::encode(h.finalize())
    }

    /// Build a state that enforces auth (master_key = Some("master")) but uses a custom DB.
    async fn build_state_with_db(db: impl DatabaseStore + 'static) -> Arc<AppState> {
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(crate::proxy::storage::LocalStore);
        let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));
        let materializer = Arc::new(Materializer::new(
            Arc::new(NoopStorage), reqwest::Client::new(),
        ));
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop(); p.push("models");
        let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("load shipped models"));
        Arc::new(AppState {
            router, db: Arc::new(db),
            master_key: Some("master".to_string()),
            registry: cap_registry, materializer,
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),

            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    // ─── Test: DB key with generate,read scopes → 200 ────────────────────────

    #[tokio::test]
    async fn db_key_with_generate_scope_passes_auth() {
        let hash = sha256_hex("test-api-key");
        let db = ValidKeyDb::active(&hash, "generate,read");
        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer test-api-key")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "Valid DB key should pass auth");
    }

    // ─── Test: expired key → 401 ────────────────────────────────────────────

    #[tokio::test]
    async fn expired_key_is_rejected_with_401() {
        let hash = sha256_hex("expiring-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        // Set expiry in the past
        db.expires_at = Some(chrono::Utc::now() - chrono::Duration::hours(1));

        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer expiring-key")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "Expired key should return 401");
    }

    // ─── Test: inactive key → 401 ────────────────────────────────────────────
    // When is_active = false, lookup_api_key_by_hash returns None → 401

    #[tokio::test]
    async fn inactive_key_is_rejected_with_401() {
        let hash = sha256_hex("inactive-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.is_active = false;

        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer inactive-key")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "Inactive key should return 401");
    }

    // ─── Test: quota exceeded → 402 ─────────────────────────────────────────

    #[tokio::test]
    async fn quota_exceeded_key_returns_402() {
        let hash = sha256_hex("quota-exceeded-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.token_quota = Some(1.0);
        db.tokens_used = 2.0; // already over quota

        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer quota-exceeded-key")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::PAYMENT_REQUIRED, "Quota-exceeded key should return 402");
    }

    // ─── Test: DB key with rpm_limit gets X-RateLimit-* headers ───────────────

    #[tokio::test]
    async fn rate_limited_key_gets_x_ratelimit_headers() {
        let hash = sha256_hex("rpm-test-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(10);

        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer rpm-test-key")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            resp.headers().contains_key("x-ratelimit-limit"),
            "x-ratelimit-limit header should be present for rate-limited key"
        );
        assert!(
            resp.headers().contains_key("x-ratelimit-remaining"),
            "x-ratelimit-remaining header should be present"
        );
        assert!(
            resp.headers().contains_key("x-ratelimit-reset"),
            "x-ratelimit-reset header should be present"
        );
        let limit = resp.headers().get("x-ratelimit-limit").unwrap().to_str().unwrap();
        assert_eq!(limit, "10", "x-ratelimit-limit should match rpm_limit");
    }

    // ─── Test: master key does NOT get X-RateLimit-* headers ──────────────────

    #[tokio::test]
    async fn master_key_has_no_ratelimit_headers() {
        let db = NoopDb;
        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer master") // the master key set in build_state_with_db
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            !resp.headers().contains_key("x-ratelimit-limit"),
            "master key should NOT have x-ratelimit-limit header"
        );
        assert!(
            !resp.headers().contains_key("x-ratelimit-remaining"),
            "master key should NOT have x-ratelimit-remaining header"
        );
    }

    // ─── Test: exhausted bucket returns 429 with X-RateLimit headers ──────────

    #[tokio::test]
    async fn exhausted_rpm_returns_429_with_ratelimit_headers() {
        let hash = sha256_hex("exhausted-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(1); // only 1 request/minute

        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        // First request — should succeed (bucket has 1 token)
        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer exhausted-key")
            .body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "First request should succeed");

        // Second request — should be rate-limited
        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer exhausted-key")
            .body(Body::empty()).unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS, "Second request should be 429");
        assert!(
            resp.headers().contains_key("x-ratelimit-remaining"),
            "429 should have x-ratelimit-remaining"
        );
        let remaining = resp.headers().get("x-ratelimit-remaining").unwrap().to_str().unwrap();
        assert_eq!(remaining, "0", "remaining should be 0 on exhausted bucket");
        assert!(
            resp.headers().contains_key("retry-after"),
            "429 should have Retry-After header"
        );
    }

    // ─── Redis down: the key's limit falls back, or refuses when fail-closed ──

    /// A state whose limiter uses a Redis that is not there.
    async fn state_with_dead_redis(db: ValidKeyDb, fail_closed: bool) -> Arc<AppState> {
        let mut state = build_state_with_db(db).await;
        let limiter = crate::api::middleware::rate_limit::RateLimiter::with_shared(
            crate::shared::testing::dead_redis(fail_closed).await,
        );
        Arc::get_mut(&mut state).expect("the only handle to the new state").rate_limiter = Arc::new(limiter);
        state
    }

    fn get_test_with(key: &str) -> Request {
        Request::builder()
            .method("GET").uri("/test")
            .header("authorization", format!("Bearer {key}"))
            .body(Body::empty()).unwrap()
    }

    /// The headers on a served request report the bucket the request's own
    /// take left, not a second look taken after the handler ran.
    #[tokio::test]
    async fn the_remaining_header_counts_down_with_each_request() {
        let hash = sha256_hex("countdown-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(3);
        let app = build_auth_router(build_state_with_db(db).await);

        let mut remaining = Vec::new();
        for _ in 0..3 {
            let resp = app.clone().oneshot(get_test_with("countdown-key")).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            remaining.push(resp.headers().get("x-ratelimit-remaining").unwrap().to_str().unwrap().to_string());
        }
        assert_eq!(remaining, ["2", "1", "0"]);
    }

    /// One round trip per limited request: the header comes from the take. A
    /// second look (what this used to do) fails here, since Redis is gone by
    /// then, and falls back to a local bucket nobody has used: a full one.
    #[tokio::test]
    async fn the_remaining_header_comes_from_the_take_even_if_redis_is_gone_afterwards() {
        use crate::config::connections::RedisSettings;
        use crate::shared::testing::{addr_of, test_prefix, test_url, CutProxy};
        use crate::shared::SharedRedis;

        let Some(url) = test_url() else { return };
        let proxy = Arc::new(CutProxy::start(addr_of(&url)).await);
        let shared = SharedRedis::connect(&RedisSettings::from_url(&proxy.url()), &test_prefix()).await.unwrap();
        let hash = sha256_hex("one-round-trip-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(10);
        let mut state = build_state_with_db(db).await;
        Arc::get_mut(&mut state).expect("the only handle to the new state").rate_limiter =
            Arc::new(crate::api::middleware::rate_limit::RateLimiter::with_shared(shared));

        // The handler cuts Redis off: by the time the headers are built, it is gone.
        let cutting = proxy.clone();
        let state_for_mw = state.clone();
        let app = Router::new()
            .route("/test", get(move || {
                let proxy = cutting.clone();
                async move {
                    proxy.cut();
                    StatusCode::OK
                }
            }))
            .layer(middleware::from_fn(move |req: Request, next: Next| {
                let state = state_for_mw.clone();
                async move {
                    let headers = req.headers().clone();
                    auth_middleware(headers, state, req, next).await
                }
            }));

        let resp = app.oneshot(get_test_with("one-round-trip-key")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get("x-ratelimit-remaining").unwrap(),
            "9",
            "ten a minute, one taken; a second look at the bucket would say 10"
        );
    }

    #[tokio::test]
    async fn fail_closed_answers_503_rate_limit_unverifiable() {
        let hash = sha256_hex("fail-closed-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(60);
        let app = build_auth_router(state_with_dead_redis(db, true).await);

        let resp = app.oneshot(get_test_with("fail-closed-key")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(resp.headers().get("retry-after").unwrap(), "1");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["error"]["code"], "rate_limit_unverifiable", "{v}");
        assert_eq!(v["error"]["type"], "rate_limit_unverifiable", "{v}");
    }

    #[tokio::test]
    async fn fail_closed_leaves_keys_without_a_limit_alone() {
        let hash = sha256_hex("unlimited-key");
        let db = ValidKeyDb::active(&hash, "generate,read"); // no rpm_limit
        let app = build_auth_router(state_with_dead_redis(db, true).await);

        let resp = app.oneshot(get_test_with("unlimited-key")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "nothing to verify, so nothing to refuse");
    }

    #[tokio::test]
    async fn redis_down_without_fail_closed_keeps_the_per_replica_limit() {
        let hash = sha256_hex("fallback-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(1);
        let app = build_auth_router(state_with_dead_redis(db, false).await);

        let first = app.clone().oneshot(get_test_with("fallback-key")).await.unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(first.headers().get("x-ratelimit-limit").unwrap(), "1");
        let second = app.oneshot(get_test_with("fallback-key")).await.unwrap();
        assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(second.headers().contains_key("retry-after"));
    }

    // ─── Hosted mode disables the dev bypass: no master key + no auth → 401 ───

    #[tokio::test]
    async fn hosted_mode_no_master_key_no_auth_returns_401() {
        // master_key = None would normally trigger the dev bypass in
        // single_tenant mode. In hosted mode that bypass MUST be disabled.
        let state = build_state_mode(None, crate::config::Mode::Hosted).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/test")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "Hosted mode with no master key + no auth must be 401 (dev bypass disabled)"
        );
    }

    // ─── single_tenant master key still admin + scoped to default org ────────

    #[tokio::test]
    async fn single_tenant_master_key_still_admin() {
        use crate::api::middleware::{KeyContext, DEFAULT_ORG_ID, DEFAULT_APP_ID};

        let state = build_state_mode(Some("k"), crate::config::Mode::SingleTenant).await;

        // Handler asserts the injected ctx has all scopes + default org/app.
        async fn ctx_handler(
            axum::extract::Extension(ctx): axum::extract::Extension<KeyContext>,
        ) -> impl IntoResponse {
            let ok = ctx.scopes.contains(&crate::api::middleware::Scope::Admin)
                && ctx.org_id.as_deref() == Some(DEFAULT_ORG_ID)
                && ctx.app_id.as_deref() == Some(DEFAULT_APP_ID);
            if ok { StatusCode::OK } else { StatusCode::BAD_REQUEST }
        }

        let state_for_mw = state.clone();
        let app = Router::new()
            .route("/test", get(ctx_handler))
            .layer(middleware::from_fn(move |req: Request, next: Next| {
                let s = state_for_mw.clone();
                async move {
                    let headers = req.headers().clone();
                    auth_middleware(headers, s, req, next).await
                }
            }));

        let req = Request::builder()
            .method("GET")
            .uri("/test")
            .header("authorization", "Bearer k")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "single_tenant master key should be admin + scoped to the default org/app"
        );
    }

    // ─── Test: a key whose rpm_limit is 0 waits a minute, not forever ─────────

    #[tokio::test]
    async fn a_zero_rpm_key_is_refused_with_a_one_minute_retry_after() {
        let hash = sha256_hex("rpm-zero-key");
        let mut db = ValidKeyDb::active(&hash, "generate,read");
        db.rpm_limit = Some(0);

        let state = build_state_with_db(db).await;
        let app = build_auth_router(state);

        let req = Request::builder()
            .method("GET").uri("/test")
            .header("authorization", "Bearer rpm-zero-key")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(resp.headers().get("retry-after").unwrap(), "60");
        let reset: u64 = resp.headers().get("x-ratelimit-reset").unwrap().to_str().unwrap().parse().unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert!((now..=now + 61).contains(&reset), "the reset is a minute away: {reset} against {now}");
    }

    /// A key's owner is checked against the key's org. A key with no org is
    /// checked against the default org in single-tenant mode, where that org is
    /// the deployment. A hosted deployment's default org is nobody's, so there
    /// such a key is refused rather than judged by a membership there.
    #[tokio::test]
    async fn a_hosted_key_with_no_org_is_refused() {
        use crate::config::Mode;
        use crate::db::sqlite::SqliteDatabase;
        for (mode, works) in [(Mode::SingleTenant, true), (Mode::Hosted, false)] {
            let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
            let now = chrono::Utc::now();
            let user = User {
                id: format!("u-{}", Uuid::new_v4()),
                email: "maker@example.com".into(),
                password_hash: None,
                role: Role::Owner,
                oauth_github_id: None,
                oauth_google_id: None,
                created_at: now,
                updated_at: now,
                last_login_at: None,
                is_active: true,
                sign_in_epoch: 0,
            };
            db.create_user(&user).await.unwrap();
            db.add_org_member(crate::api::middleware::DEFAULT_ORG_ID, &user.id, Role::Owner).await.unwrap();
            sqlx::query(
                "INSERT INTO api_keys (id, name, key_hash, key_prefix, created_at, is_active, tokens_used, scopes, owner_user_id) \
                 VALUES (?, 'no org', ?, 'lg-n', datetime('now'), 1, 0, 'generate,read', ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(sha256_hex("no-org-key"))
            .bind(&user.id)
            .execute(db.pool())
            .await
            .unwrap();

            let state = build_state_over(db, Some("master"), mode).await;
            match crate::api::middleware::resolve_api_key(&state, "no-org-key").await {
                Ok(ctx) => assert!(works, "{mode:?}: a key with no org got in as {:?}", ctx.org_id),
                Err(resp) => {
                    assert!(!works, "{mode:?}: refused with {}", resp.status());
                    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{mode:?}");
                }
            }
        }
    }
}
