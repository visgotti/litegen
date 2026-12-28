use super::*;
use crate::api::errors::retry_later;
use crate::management::stored_keys;

/// GET /health — Health check for all providers.
///
/// Asks each vendor about each of the gateway's own keys, side by side, with a
/// request that costs nothing, and reports what it answered. In single-tenant
/// mode those that the deployment's own org saved under Providers count as the
/// gateway's: its requests run on them, so they have an entry of their own
/// (`whose`: `organization`). No other org's are asked about. Many a vendor
/// takes a key that it is only asked about and makes nothing on it: so what it
/// said to a request in the last minutes counts too, that it refuses the key or
/// that the account has no credit. `circuits` is what kept failing and is
/// left alone now, and each provider's `recent` how many of the last 15 minutes'
/// requests failed. It reads the deployment's own state, so it takes the master
/// key, or, in single-tenant mode, the `read` scope in the deployment's org.
#[utoipa::path(
    get,
    path = "/health",
    responses(
        (status = 200, description = "Every provider answered healthy and nothing is left alone, or none is configured with the gateway's own keys: one entry per provider and modality, each checked with the gateway's own keys, and in single-tenant mode another for the keys that the deployment's own org saved there (`whose`)", body = HealthResponse),
        (status = 403, description = "Provider health covers the gateway's own vendor keys, so it is the deployment's: the master key, or, in single-tenant mode, the `read` scope in the deployment's org", body = ErrorResponse),
        (status = 503, description = "`status: degraded`: at a provider no key of the gateway's can be used (it is refused, its account has no credit, or the vendor couldn't be asked), or something kept failing and is left alone (`circuits`). The same report as the 200, with what each vendor answered", body = HealthResponse),
    ),
    tag = "System"
)]
pub async fn health_check(
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    let router = &state.router;
    let recent = tokio::time::timeout(PING_WAIT, state.db.recent_requests(RECENT_MINUTES));
    let asked = async {
        let saved = tokio::time::timeout(PING_WAIT, stored_keys::of_the_operator(&state)).await.unwrap_or(Err(sqlx::Error::PoolTimedOut));
        router.health(saved.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the vendor keys saved under Providers could not be read for the health report");
            Vec::new()
        })).await
    };
    let (mut providers, circuits, recent) = tokio::join!(asked, router.open_circuits(), recent);
    let recent = recent.unwrap_or(Err(sqlx::Error::PoolTimedOut)).map_err(|e| tracing::warn!(error = %e, "the request log could not be read for the health report")).ok();
    for provider in &mut providers {
        provider.recent = recent.as_ref().map(|recent| {
            let its_own = recent.iter().find(|of| of.provider == provider.provider && of.media_type == provider.modality.as_str());
            let count = |count: i64| u64::try_from(count).unwrap_or_default();
            RecentRequests { minutes: RECENT_MINUTES, requests: its_own.map_or(0, |of| count(of.requests)), failed: its_own.map_or(0, |of| count(of.failed)) }
        });
    }
    let healthy = circuits.is_empty() && providers.iter().all(|provider| provider.healthy);
    let body = HealthResponse {
        status: if healthy { "healthy" } else { "degraded" }.to_string(),
        providers,
        circuits,
        version: VersionInfo { version: crate::version::VERSION.to_string(), commit: crate::version::COMMIT.to_string() },
        cache: CacheStatus {
            enabled: router.settings().cache.enabled,
            entries: router.cache.entry_count().await,
        },
    };
    (if healthy { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE }, Json(body))
}

/// How far back the health report counts requests.
const RECENT_MINUTES: u32 = 15;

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

/// How long the health routes wait for the database.
const PING_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// GET /health/ready — Readiness probe.
/// Returns 200 when the DB answers and, as far as one question to it tells,
/// takes writes: nearly every request changes something, if only a budget.
/// Provider availability is resolved per-request — globally configured creds OR
/// org-scoped BYO credentials — so it does NOT gate readiness. No vendor is
/// called: the body lists the providers configured with the gateway's own
/// keys, by name, and `GET /health` checks them.
/// Returns 503 only when the DB doesn't answer within 5 s, or says that it
/// takes no writes. No auth required.
/// Live: `curl http://localhost:4000/health/ready`
#[utoipa::path(
    get,
    path = "/health/ready",
    responses(
        (status = 200, description = "Service is ready: the database answered. No vendor is asked, so a slow vendor never fails readiness", body = ReadinessResponse),
        (status = 503, description = "Send requests elsewhere: the database didn't answer or, a Postgres, takes no writes (`not_ready`), or this replica was told to stop (`stopping`) and still serves for `server.drain_delay_secs`", body = ReadinessResponse),
    ),
    tag = "System"
)]
pub async fn readiness(
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    // A probe waits some seconds, and the pool half a minute: whoever is told
    // nothing in time doesn't know that it is the database.
    let db_ok = tokio::time::timeout(PING_WAIT, state.db.ping()).await.is_ok_and(|answer| answer.is_ok());

    // Readiness gates on the DB only: provider availability is resolved
    // per-request (global config OR org-scoped BYO credentials), so an empty
    // global-provider list must not mark a BYO deployment "not_ready" — it serves
    // fine. Nor does it ask a vendor (P1, code review 2026-11-11): an
    // anonymous probe would spend the operator's keys, and a slow vendor
    // would fail a probe with a short timeout.
    let status = match (crate::shutdown::announced(), db_ok) {
        (true, _) => "stopping",
        (false, true) => "ready",
        (false, false) => "not_ready",
    };
    let body = ReadinessResponse {
        status: status.to_string(),
        checks: ReadinessChecks {
            db: db_ok,
            providers: state.router.registry.configured_provider_names().await,
        },
    };

    let status_code = if status == "ready" {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (status_code, Json(body))
}

/// Whether `ctx` may empty the response cache. It is one cache for every
/// tenant, so in hosted mode only the platform admin may (a tenant, whether a
/// person or a key, must not wipe the others' answers); in single-tenant mode
/// the deployment's own people and keys. MCP asks this too, so it offers
/// `clear_cache` to exactly those the route lets through.
pub(crate) fn may_clear_cache(ctx: &crate::api::middleware::KeyContext, mode: crate::config::Mode) -> bool {
    use crate::api::middleware::{acts_in_default_org, is_platform_admin, person_holds};
    if ctx.user.is_some() {
        // A person holds cache:clear as `person_holds` judges it, which
        // `GET /v1/auth/me` serves: from the single-tenant deployment's
        // own org, never in hosted mode.
        return person_holds(mode, ctx, crate::auth::permissions::Permission::CacheClear);
    }
    is_platform_admin(ctx) || (mode == crate::config::Mode::SingleTenant && acts_in_default_org(ctx))
}

/// DELETE /v1/cache — Clear the generation cache.
#[utoipa::path(
    delete,
    path = "/v1/cache",
    responses(
        (status = 200, description = "Cache cleared", body = CacheClearedResponse),
        (status = 403, description = "`forbidden`, `forbidden_permission`: the cache is every organization's, so this is for whoever runs the gateway", body = ErrorResponse),
        (status = 503, description = "`cache_clear_incomplete`: this replica's cache was emptied, but the shared cache in Redis could not be cleared, so the other replicas keep their answers; retry once Redis answers (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn clear_cache(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
) -> impl IntoResponse {
    if key_ctx.as_ref().is_some_and(|ctx| !may_clear_cache(ctx, state.mode)) {
        return crate::api::handlers::management::not_the_operator(state.mode, crate::auth::permissions::Permission::CacheClear);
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
    let message = "Only this replica's cache was emptied. The shared cache in Redis could not be cleared, so the \
                   other replicas keep their answers. Retry once Redis answers.";
    retry_later(StatusCode::SERVICE_UNAVAILABLE, "cache_clear_incomplete", message, 1)
}

// ─── OpenAPI Specification ──────────────────────────────────────────────────

/// GET /openapi.json — Serve the OpenAPI specification. Its megabyte of text
/// is made once: anybody may ask for it, as often as they like.
pub async fn openapi_spec(headers: axum::http::HeaderMap) -> impl IntoResponse {
    use crate::api::packed::Kept;
    use utoipa::OpenApi;
    static TEXT: std::sync::OnceLock<Kept> = std::sync::OnceLock::new();
    let text = TEXT.get_or_init(|| Kept::new(crate::api::openapi::ApiDoc::openapi().to_json().expect("the OpenAPI document serialises"), "application/json"));
    text.answer(&headers, "no-cache")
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
    use crate::proxy::materializer::Materializer;
    use crate::api::middleware::rate_limit::RateLimiter;

    async fn build_state_with_real_db() -> Arc<AppState> {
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
        assert!(state.router.registry.set_provider("openai", cfg, true).await);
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
        let router = Arc::new(ProxyRouter::new(provider_registry, cache, config));
        let materializer = Arc::new(Materializer::new());
        let cap_registry = Arc::new(CapabilityRegistry::shipped());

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
        async fn check_key(&self) -> crate::providers::KeyCheck {
            crate::providers::KeyCheck::refused("the vendor refused the key")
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
        // The 400 is the query's, the 401 the sign-in's and the 429 that of a key at its limit, all before the handler:
        // tests/api/route_inventory_api.rs and access_api.rs ask every operation for them.
        let its_own: Vec<&str> = documented.keys().map(String::as_str).filter(|status| !["400", "401", "429"].contains(status)).collect();
        assert_eq!(its_own, answered, "documented: {documented:?}");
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
