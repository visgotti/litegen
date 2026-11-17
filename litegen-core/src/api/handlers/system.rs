use super::*;

/// GET /health — Health check for all providers.
///
/// Checks each provider configured with the gateway's own keys, side by
/// side, and reports what each vendor answered. It reads the deployment's
/// own state, so it takes the master key, or, in single-tenant mode, the
/// `read` scope in the deployment's org.
#[utoipa::path(
    get,
    path = "/health",
    responses(
        (status = 200, description = "Every provider answered healthy, or none is configured with the gateway's own keys: one entry per provider and modality, each checked with the gateway's own keys", body = HealthResponse),
        (status = 403, description = "Provider health covers the gateway's own vendor keys, so it is the deployment's: the master key, or, in single-tenant mode, the `read` scope in the deployment's org", body = ErrorResponse),
        (status = 503, description = "`status: degraded`: at least one provider answered unhealthy. The same report as the 200, with what each vendor answered", body = HealthResponse),
    ),
    tag = "System"
)]
pub async fn health_check(
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    let health = state.router.registry.health_check_all().await;
    let all_healthy = health.iter().all(|h| h.healthy);
    let status_code = if all_healthy || health.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = HealthResponse {
        status: if all_healthy { "healthy".to_string() } else { "degraded".to_string() },
        providers: health,
        cache: CacheStatus {
            enabled: state.router.settings().cache.enabled,
            entries: state.router.cache.entry_count().await,
        },
    };
    (status_code, Json(body))
}

/// GET /health/live — Simple liveness probe.
#[utoipa::path(
    get,
    path = "/health/live",
    responses(
        (status = 200, description = "Liveness probe", body = LivenessResponse),
    ),
    tag = "System"
)]
pub async fn liveness() -> impl IntoResponse {
    Json(LivenessResponse { status: "ok".to_string() })
}

/// GET /health/ready — Readiness probe.
/// Returns 200 when the DB is reachable (the instance can accept requests).
/// Provider availability is resolved per-request — globally configured creds OR
/// org-scoped BYO credentials — so it does NOT gate readiness. No vendor is
/// called: the body lists the providers configured with the gateway's own
/// keys, by name, and `GET /health` checks them.
/// Returns 503 only when the DB is unreachable. No auth required.
/// Live: `curl https://app.litegen.ai/api/health/ready`
#[utoipa::path(
    get,
    path = "/health/ready",
    responses(
        (status = 200, description = "Service is ready: the database answered. No vendor is asked, so a slow vendor never fails readiness", body = ReadinessResponse),
        (status = 503, description = "Service is not ready", body = ReadinessResponse),
    ),
    tag = "System"
)]
pub async fn readiness(
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    let db_ok = state.db.ping().await.is_ok();

    // Readiness gates on the DB only: provider availability is resolved
    // per-request (global config OR org-scoped BYO credentials), so an empty
    // global-provider list must not mark a BYO deployment "not_ready" — it serves
    // fine. Nor does it ask a vendor (P1, code review 2026-11-11): an
    // anonymous probe would spend the operator's keys, and a slow vendor
    // would fail a probe with a short timeout.
    let body = ReadinessResponse {
        status: if db_ok { "ready".to_string() } else { "not_ready".to_string() },
        checks: ReadinessChecks {
            db: db_ok,
            providers: state.router.registry.configured_provider_names().await,
        },
    };

    let status_code = if db_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (status_code, Json(serde_json::to_value(body).unwrap()))
}

/// DELETE /v1/cache — Clear the generation cache.
#[utoipa::path(
    delete,
    path = "/v1/cache",
    responses(
        (status = 200, description = "Cache cleared", body = CacheClearedResponse),
        (status = 403, description = "Forbidden (tenant principals cannot flush the global cache)", body = ErrorResponse),
        (status = 503, description = "`cache_clear_incomplete`: this replica's cache was emptied, but the shared cache in Redis could not be cleared, so the other replicas keep their answers; retry once Redis answers (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn clear_cache(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
) -> impl IntoResponse {
    // The cache is a single PROCESS-GLOBAL instance shared across all tenants, so
    // a full flush evicts every tenant's entries. In hosted mode that makes it a
    // platform-admin operation: a tenant principal (session user OR bearer key)
    // must not be able to wipe other tenants' cached generations. In single-tenant
    // mode there is only one tenant, so the per-role cache:clear gate suffices.
    // (A scoped per-tenant clear is a follow-up; keys are hashed so a prefix sweep
    // isn't available today.)
    if let Some(ctx) = key_ctx.as_ref() {
        let allowed = if ctx.user.is_some() {
            // A person holds cache:clear as `person_holds` judges it, which
            // `GET /v1/auth/me` serves: from the single-tenant deployment's
            // own org, never in hosted mode.
            crate::api::middleware::person_holds(state.mode, ctx, crate::auth::permissions::Permission::CacheClear)
        } else {
            match state.mode {
                crate::config::Mode::Hosted => ctx.key_id.is_none(),
                // The cache is the deployment's: cleared from the default
                // org, by one of its admin-scope keys or the master key.
                crate::config::Mode::SingleTenant => {
                    crate::api::middleware::acts_in_default_org(ctx) || crate::api::middleware::is_platform_admin(ctx)
                }
            }
        };
        if !allowed {
            return forbidden_perm_resp("cache:clear");
        }
    }
    // Clear, then tell the other replicas to empty their local tiers (without
    // Redis the announcement does nothing, and there are no other replicas).
    // A task of its own: a client that goes away must not leave the shared tier
    // part way cleared, with no epoch raised and no one told. A clear that did
    // not reach the shared tier raised no epoch, so telling the others would
    // change nothing: it says so instead.
    let clearing = state.clone();
    let cleared = crate::management::runtime::finish_even_if_dropped_with(async move {
        let cleared = clearing.router.cache.clear().await;
        if cleared.is_ok() {
            crate::management::runtime::announce(&clearing, crate::shared::events::SharedEvent::CacheClear).await;
        }
        cleared
    })
    .await;
    match cleared {
        Some(Ok(())) => Json(CacheClearedResponse { cleared: true }).into_response(),
        // The Redis error is in the log; the answer is fixed.
        Some(Err(_)) | None => cache_clear_incomplete(),
    }
}

/// The 503 for a `DELETE /v1/cache` that emptied this replica's cache but not
/// the shared one.
fn cache_clear_incomplete() -> axum::response::Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [("retry-after", "1")],
        Json(serde_json::json!({ "error": {
            "message": "Only this replica's cache was emptied. The shared cache in Redis could not be cleared, so the \
                        other replicas keep their answers. Retry once Redis answers.",
            "type": "cache_clear_incomplete",
            "code": "cache_clear_incomplete"
        } })),
    )
        .into_response()
}

// ─── OpenAPI Specification ──────────────────────────────────────────────────

/// GET /openapi.json — Serve the OpenAPI specification.
pub async fn openapi_spec() -> impl IntoResponse {
    use utoipa::OpenApi;
    Json(crate::api::openapi::ApiDoc::openapi())
}

#[cfg(test)]
mod health_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;
    use crate::db::sqlite::SqliteDatabase;
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use crate::proxy::storage::LocalStore;
    use crate::proxy::materializer::{Materializer, MaterializeError, TempStorage};
    use crate::api::middleware::rate_limit::RateLimiter;
    use bytes::Bytes;

    struct NoopStorage;
    #[async_trait::async_trait]
    impl TempStorage for NoopStorage {
        async fn put(&self, key: &str, _bytes: Bytes, _ct: &str) -> Result<String, MaterializeError> {
            Ok(format!("local://{}", key))
        }
        async fn delete(&self, _key: &str) -> Result<(), MaterializeError> { Ok(()) }
    }

    async fn build_state_with_real_db() -> Arc<AppState> {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let registry = Arc::new(ProviderRegistry::new());
        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(LocalStore);
        let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));
        let materializer = Arc::new(Materializer::new(Arc::new(NoopStorage), reqwest::Client::new()));
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop(); p.push("models");
        let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("models"));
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

    fn build_health_router(state: Arc<AppState>) -> axum::Router {
        use axum::routing::get;
        axum::Router::new()
            .route("/health/live", get(liveness))
            .route("/health/ready", get(readiness))
            .with_state(state)
    }

    #[tokio::test]
    async fn live_always_returns_200() {
        let state = build_state_with_real_db().await;
        let app = build_health_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/health/live")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "/health/live must always return 200");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body.get("status").is_some(), "should have 'status' field");
    }

    #[tokio::test]
    async fn ready_returns_200_when_db_ok_even_with_no_global_providers() {
        // BYO model: providers are resolved per-request (global OR org-scoped), so
        // an empty global-provider list must NOT make the instance "not_ready" as
        // long as the DB is reachable.
        let state = build_state_with_real_db().await;
        let app = build_health_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/health/ready")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "/health/ready should be 200 when DB is up, even with no global providers"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["status"], "ready");
        assert_eq!(body["checks"]["db"], true, "db should be true when sqlite is up");
        assert_eq!(body["checks"]["providers"], serde_json::json!([]), "no global providers configured");
    }

    /// P1 (code review 2026-11-11): readiness answers from the database alone.
    /// An anonymous probe asked every networked vendor, one after another,
    /// with the operator's keys: it spent quota, took the sum of their
    /// latencies, and a short probe timeout failed a replica whose database
    /// was fine whenever a vendor was slow.
    #[tokio::test]
    async fn readiness_asks_no_vendor() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let vendor = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "object": "list", "data": [] })))
            .mount(&vendor)
            .await;
        let state = build_state_with_real_db().await;
        let cfg = crate::providers::ProviderInstanceConfig {
            api_key: "operator-key".into(),
            credentials: crate::providers::ProviderCredentials { api_key: Some("operator-key".into()), ..Default::default() },
            api_base: Some(format!("{}/v1", vendor.uri())),
            ..Default::default()
        };
        assert!(state.router.registry.configure_provider("openai", cfg).await);
        let req = Request::builder().method("GET").uri("/health/ready").body(Body::empty()).unwrap();
        let resp = build_health_router(state).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["checks"]["db"], true);
        let seen = vendor.received_requests().await.unwrap_or_default();
        let paths: Vec<String> = seen.iter().map(|r| r.url.path().to_string()).collect();
        assert!(seen.is_empty(), "an anonymous readiness probe asked a vendor {} time(s) with the operator's key: {paths:?}", seen.len());
        assert_eq!(body["checks"]["providers"], serde_json::json!(["openai"]), "each provider configured with the gateway's keys, once");
    }

    #[tokio::test]
    async fn ready_returns_200_when_db_ok_and_mock_provider_healthy() {
        use crate::providers::image::mock::MockProvider;
        use crate::providers::{ImageProvider, ProviderInstanceConfig};
        use std::collections::HashMap;

        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let provider_registry = Arc::new(ProviderRegistry::new());

        // Register mock provider (always healthy)
        let mut mp = MockProvider::new();
        mp.configure(ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: String::new(), api_keys: vec![], api_base: None,
            model_mapping: HashMap::new(), extra_headers: HashMap::new(), options: None,
        });
        provider_registry.register_mock_image(Arc::new(mp)).await;

        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(LocalStore);
        let router = Arc::new(ProxyRouter::new(provider_registry, cache, config, image_store));
        let materializer = Arc::new(Materializer::new(Arc::new(NoopStorage), reqwest::Client::new()));
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop(); p.push("models");
        let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("models"));

        let state = Arc::new(AppState {
            router, db, master_key: None, registry: cap_registry, materializer,
            rate_limiter: Arc::new(RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),

            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        });

        let app = build_health_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/health/ready")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "/health/ready should return 200 when DB ok + mock provider healthy"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["status"], "ready");
        assert_eq!(body["checks"]["db"], true);
    }

    /// An image provider whose vendor answers its health check unhealthy.
    struct Unhealthy;

    #[async_trait::async_trait]
    impl crate::providers::ImageProvider for Unhealthy {
        fn name(&self) -> &str {
            "unhealthy"
        }
        fn configure(&mut self, _config: crate::providers::ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
        async fn generate(
            &self,
            _m: &crate::capabilities::ModelSchema,
            _b: &crate::types::BaseGenerationRequest,
            _e: &crate::providers::ImageExtras,
            _r: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<crate::providers::GenerationOutput, crate::providers::ProviderError> {
            Err(crate::providers::ProviderError::RequestFailed { message: "down".into(), status_code: None, provider_error: None, retryable: false })
        }
        async fn estimate_cost(&self, model: &crate::capabilities::ModelSchema, _r: &crate::types::ImageGenerationRequest) -> Result<crate::types::CostEstimate, crate::providers::ProviderError> {
            Ok(crate::providers::build_cost_estimate(model.pricing.base_cost_usd, 0.0, crate::types::CostSource::Estimated, None))
        }
        async fn health_check(&self) -> crate::providers::HealthCheckResult {
            crate::providers::HealthCheckResult { healthy: false, message: "the vendor refused the key".into(), latency_ms: None }
        }
    }

    /// Round 3 (the 11-14 triage's item 14): `GET /health` answers what the
    /// OpenAPI document says, bodies included: the report with 200 while every
    /// provider is healthy (or none is set up), the same report with 503 once
    /// one isn't, and 403 to a caller who doesn't read the deployment. It
    /// documented no 503.
    #[tokio::test]
    async fn health_answers_what_the_document_says() {
        use axum::routing::get;
        let doc = serde_json::to_value(<crate::api::openapi::ApiDoc as utoipa::OpenApi>::openapi()).expect("the document");
        let documented = doc["paths"]["/health"]["get"]["responses"].as_object().cloned().unwrap_or_default();
        let ask = |app: axum::Router| async move {
            let resp = app.oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap()).await.unwrap();
            let status = resp.status().as_u16().to_string();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default())
        };
        let mut answers = Vec::new();
        let state = build_state_with_real_db().await;
        answers.push(ask(axum::Router::new().route("/health", get(health_check)).with_state(state.clone())).await);
        state.router.registry.register_image_provider_named("unhealthy", Arc::new(Unhealthy)).await;
        answers.push(ask(axum::Router::new().route("/health", get(health_check)).with_state(state.clone())).await);
        let guarded = axum::Router::new()
            .route("/health", get(health_check))
            .route_layer(axum::middleware::from_fn_with_state(state.mode, crate::api::middleware::require_deployment_reader))
            .with_state(state);
        answers.push(ask(guarded).await);

        let statuses: Vec<&str> = answers.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(statuses, ["200", "503", "403"], "{answers:?}");
        assert_eq!(answers[1].1["status"], "degraded", "{}", answers[1].1);
        let mut answered: Vec<&str> = statuses.clone();
        answered.sort_unstable();
        assert_eq!(documented.keys().map(String::as_str).collect::<Vec<_>>(), answered, "documented: {documented:?}");
        for (status, body) in &answers {
            let schema = documented[status]["content"]["application/json"]["schema"]["$ref"].as_str().unwrap_or_default();
            let reads = match schema.trim_start_matches("#/components/schemas/") {
                "HealthResponse" => serde_json::from_value::<HealthResponse>(body.clone()).is_ok(),
                "ErrorResponse" => serde_json::from_value::<ErrorResponse>(body.clone()).is_ok(),
                other => panic!("{status} documents {other:?}"),
            };
            assert!(reads, "{status}'s body is not the documented {schema}: {body}");
        }
    }
}
