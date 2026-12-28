use super::*;
use crate::proxy::poller::{finish_generation, Ending, Notify, Stored};

/// GET /v1/models3d/{id} — Poll the status of an in-flight 3D generation.
#[utoipa::path(
    get,
    path = "/v1/models3d/{id}",
    params(("id" = String, Path, description = "3D generation ID")),
    responses(
        (status = 200, description = "Current status", body = Model3dGenerationResponse),
        (status = 403, description = "`forbidden_permission`: somebody else made it, and the caller may read only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id. An API key has its application's alone, unless another one's owner scope is `org`", body = ErrorResponse),
    ),
    tag = "Models3D"
)]
pub async fn get_3d_status(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> impl IntoResponse {
    if key_ctx.as_ref().is_none_or(|c| c.org_id.is_none()) {
        return no_active_org_response();
    }
    // Read the row ONCE, and treat a DB error as an error. The old
    // `if let Ok(Some(gen))` skipped the tenant check on a transient `Err` and
    // the fallback at the bottom then returned the row unchecked, so a caller in
    // org B holding an org-A generation id could read A's mesh URLs.
    let row = match state.db.get_generation(&id).await {
        Ok(row) => row.map(crate::types::Generation::while_it_is_asked_about),
        Err(e) => {
            return internal_error_response(&format!("could not read the 3D generation {id}"), &e);
        }
    };
    // No row: the job is no one's, as in get_video_status (SEC-INMEM).
    let Some(gen) = row.as_ref() else {
        state.router.forget_model3d_job(&id).await;
        return generation_not_found();
    };
    // A video id is not a 3D generation: answered from its row it would
    // read as a 3D job that "completed without a mesh", i.e. `failed`.
    if gen.media_type != "model3d" {
        return generation_not_found();
    }
    if let Err(resp) = authorize_generation(&state, key_ctx.as_ref(), &FileOwner::of(gen), GenerationUse::Read).await {
        return resp;
    }
    // Read-through once the row is terminal: answer FROM the row and never
    // poll the provider again. A terminal row is the decided outcome — for
    // `cancelled` especially, polling on would see the provider job run to
    // `Completed`, re-host the assets and persist `completed` over the
    // cancel, i.e. cancellation would only ever delay a job by one poll.
    // (`forget_model3d_job` drops the in-memory job on cancel; this is the
    // other half, covering a row terminalised by the poller, by a restart,
    // or by a cancel that raced an in-flight poll.)
    if gen.status.is_terminal() {
        // Whoever terminalised the row (usually the poller) never touched
        // the router's in-memory job, so release it here.
        state.router.forget_model3d_job(&id).await;
        return answer_3d(&state, key_ctx.as_ref(), FileOwner::of(gen), model3d_response_from_row(gen)).await;
    }

    // Re-host into the tenant's OWN bucket (the row's app), exactly as the
    // poller does. Which of the two observers wins the race must not decide
    // whose bucket a mesh lands in.
    let keep = crate::access::row_keeps_outputs(gen.metadata.as_ref());
    let (app_store, app_prefix) = match gen.app_id.as_deref().filter(|_| keep) {
        Some(app_id) => match app_store_for_writing(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(&state), app_id).await {
            Ok(found) => found.map_or((None, None), |(s, p)| (Some(s), p)),
            // Its bucket is down and litegen's store may not stand in: the
            // mesh waits, as the row says.
            Err(reason) => {
                tracing::warn!(generation_id = %id, reason = %reason, "a finished 3d job has nowhere to be kept yet");
                return answer_3d(&state, key_ctx.as_ref(), FileOwner::of(gen), model3d_response_from_row(gen)).await;
            }
        },
        None => (None, None),
    };

    let polling = poll_model3d_job(state.clone(), gen.clone(), app_store, app_prefix);
    // Without an answer the row stands: the one we ALREADY tenant-checked
    // above, never a second, unchecked read. Once the poller has terminalised a
    // job the router no longer tracks it, which is the common way to get here.
    let resp = crate::proxy::delivery_lease::client_poll(polling).await.flatten().unwrap_or_else(|| model3d_response_from_row(gen));
    answer_3d(&state, key_ctx.as_ref(), FileOwner::of(gen), resp).await
}

/// Ask `gen`'s vendor about its job for a client. The first poll to see it end
/// delivers its files, to `app_store` when its app has a store of its own, and
/// writes its end. `None` when the vendor could not be asked, or its files not
/// delivered yet.
async fn poll_model3d_job(
    state: Arc<AppState>,
    gen: crate::types::Generation,
    app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
    app_prefix: Option<String>,
) -> Option<Model3dGenerationResponse> {
    let store = app_store.clone().unwrap_or_else(|| state.router.model3d_store.clone());
    let job = crate::proxy::delivery_lease::Delivery { db: &state.db, id: &gen.id, org_id: gen.org_id.as_deref() };
    // The delivery claim, when this poll delivered the job, is held until its
    // end is written: no other observer delivers it again in between.
    let polled = state.router.get_model3d_status_claimed(job, app_store, app_prefix.as_deref()).await.ok()?;
    let crate::proxy::router::Polled3d { mut resp, stored, claim, failure } = polled;
    // `created` is when the job was submitted, on every read: the row's.
    resp.created = gen.created_at.timestamp();
    resp.metadata = gen.request_metadata();
    // This poll ends the job when it is the first to see it end, with the
    // assets the poller would have written.
    if resp.status.is_terminal() {
        resp = end_model3d_job(&state, &gen, resp, failure, Stored { store, urls: stored }, claim).await;
    }
    Some(resp)
}

/// End the 3D job of `row` as `resp` says, on this poll's behalf, with its
/// `failure` when it has no mesh, and give the answer: `resp`, reading $0 when
/// the job was refunded; or the row, when another observer (a cancel, the
/// poller) had ended the job first, since clients stop on the first terminal
/// status they see and every later read returns the row. When the end can't be
/// written, `resp` stands, and the poller ends the job.
async fn end_model3d_job(
    state: &Arc<AppState>,
    row: &crate::types::Generation,
    mut resp: Model3dGenerationResponse,
    failure: Option<crate::providers::Failure>,
    stored: Stored,
    claim: Option<crate::proxy::delivery_lease::DeliveryClaim>,
) -> Model3dGenerationResponse {
    use crate::db::JobEnded;
    let (wh_client, presenting) = (crate::proxy::webhook::webhook_client(state.mode), crate::access::present::Presenting::of(state));
    let notify = Notify { wh_client: &wh_client, mode: state.mode, presenting: Some(&presenting) };
    let delivered = resp.status == GenerationStatus::Completed;
    let ending = Ending {
        status: resp.status,
        progress: Some(resp.progress as i32),
        // The primary mesh, so every cross-modal consumer keeps working.
        result_url: resp.mesh().map(|m| m.url.clone()),
        failure: failure.or_else(|| (!delivered).then(|| "3d generation failed".into())),
        // `requested_formats` is re-stated, so a row whose submit's record of
        // them was lost still carries them.
        metadata: delivered.then(|| serde_json::json!({ "assets": resp.assets, "requested_formats": row_requested_formats(row) })),
        stored: Some(stored),
        claim,
        yields: false,
    };
    match finish_generation(&state.db, &notify, row, ending).await {
        Ok(JobEnded::Here { refunded_usd, .. }) if refunded_usd > 0.0 => resp.usage = Some(usage_from_row_cost(0.0)),
        Ok(JobEnded::Before(row)) => return model3d_response_from_row(&row),
        Ok(_) => {}
        Err(e) => tracing::warn!(generation_id = %resp.id, error = %e, "failed to persist 3d status"),
    }
    resp
}

#[cfg(test)]
mod model3d_completion_contract_tests {
    use super::*;
    use crate::api::middleware::auth_middleware;
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::db::sqlite::SqliteDatabase;
    use crate::db::testing::TestStore;
    use crate::providers::{
        KeyCheck, Model3dExtras, Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, ProviderError, ProviderInstanceConfig,
    };
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::materializer::{MaterializedRequest, Materializer};
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::middleware;
    use tower::ServiceExt;

    /// Always reports `Completed` with zero files — the exact contract
    /// violation `get_3d_status` must convert to `failed`.
    struct NoMeshModel3dProvider;

    #[async_trait::async_trait]
    impl Model3dProvider for NoMeshModel3dProvider {
        fn name(&self) -> &str {
            "mock"
        }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }

        async fn generate(
            &self,
            _model: &crate::capabilities::ModelSchema,
            _base: &BaseGenerationRequest,
            _extras: &Model3dExtras,
            _materialized: &MaterializedRequest,
        ) -> Result<Model3dGenerationHandle, ProviderError> {
            Ok(Model3dGenerationHandle {
                provider_job_id: "no-mesh-job-1".to_string(),
                provider: "mock".to_string(),
                model: "mock/mesh-3d".to_string(),
                stage_context: None,
            })
        }

        async fn poll_status(&self, _handle: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
            Ok(Model3dGenerationPollResult {
                notes: Vec::new(),
                status: GenerationStatus::Completed,
                progress: 100,
                files: vec![], // contract violation under test
                error: None,
                metadata: Default::default(),
            })
        }

        async fn check_key(&self) -> KeyCheck {
            KeyCheck::accepted("ok")
        }
    }

    async fn build_state_with_no_mesh_provider() -> Arc<AppState> {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let provider_registry = Arc::new(ProviderRegistry::new());
        provider_registry.register_mock_model3d(Arc::new(NoMeshModel3dProvider)).await;

        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let router = Arc::new(ProxyRouter::new(provider_registry, cache, config));
        let materializer = Arc::new(Materializer::new());

        let cap_registry = Arc::new(CapabilityRegistry::shipped());

        Arc::new(AppState {
            router,
            db,
            master_key: None,
            registry: cap_registry,
            materializer,
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    fn build_3d_router(state: Arc<AppState>) -> axum::Router {
        use axum::routing::{get, post};
        let auth_state = state.clone();
        axum::Router::new()
            .route("/v1/models3d/generations", post(generate_3d))
            .route("/v1/models3d/{id}", get(get_3d_status))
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
    async fn completed_without_mesh_is_reported_as_failed_not_completed() {
        let state = build_state_with_no_mesh_provider().await;
        let app = build_3d_router(state);

        let resp = app
            .clone()
            .oneshot(
                Request::post("/v1/models3d/generations")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"model":"mock/mesh-3d","prompt":"a fox"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let submitted: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = submitted["id"].as_str().unwrap().to_string();

        let resp = app.oneshot(Request::get(format!("/v1/models3d/{id}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let polled: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        assert_eq!(polled["status"], "failed", "completed-without-mesh must be reported as failed: {polled}");
        assert!(polled["error"].as_str().is_some_and(|e| !e.is_empty()), "failed response must carry a non-empty error: {polled}");
        assert!(polled.get("assets").is_none(), "a failed generation carries no assets: {polled}");
    }

    /// Its vendor made it, and bills the gateway for it: what the operator lets
    /// the org use still counts it, while the org's own budget gets it back.
    #[tokio::test]
    async fn completed_without_mesh_counts_against_what_the_operator_lets_an_org_use() {
        use crate::api::middleware::DEFAULT_ORG_ID as ORG;
        use crate::management::types::{EntityType, LimitsInput};
        let state = build_state_with_no_mesh_provider().await;
        let store = state.db.management().unwrap();
        for t in [EntityType::Org, EntityType::OrgCap] {
            store.save_limits(t, ORG, Some(ORG), &LimitsInput::default(), None, chrono::Utc::now(), None).await.unwrap();
        }
        let app = build_3d_router(state.clone());
        let read = |resp: axum::response::Response| async {
            assert_eq!(resp.status(), StatusCode::OK);
            serde_json::from_slice::<serde_json::Value>(&axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap()).unwrap()
        };
        let submit = Request::post("/v1/models3d/generations")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"model":"mock/priced-3d","prompt":"a fox"}"#))
            .unwrap();
        let submitted = read(app.clone().oneshot(submit).await.unwrap()).await;
        let spent = async || {
            let of = async |t| store.get_limits(t, ORG).await.unwrap().unwrap().spend_usd;
            (of(EntityType::Org).await, of(EntityType::OrgCap).await)
        };
        assert_eq!(spent().await, (0.10, 0.10), "{submitted}");
        let polled =
            read(app.oneshot(Request::get(format!("/v1/models3d/{}", submitted["id"].as_str().unwrap())).body(Body::empty()).unwrap()).await.unwrap()).await;
        assert_eq!((polled["status"].as_str(), spent().await), (Some("failed"), (0.0, 0.10)), "{polled}");
    }

    #[tokio::test]
    async fn completed_without_mesh_marks_the_request_log_failed() {
        let state = build_state_with_no_mesh_provider().await;
        let db = state.db.clone();
        let app = build_3d_router(state);

        let resp = app
            .clone()
            .oneshot(
                Request::post("/v1/models3d/generations")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"model":"mock/mesh-3d","prompt":"a fox"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let submitted: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = submitted["id"].as_str().unwrap().to_string();

        // Both rows exist the moment submit returns — `generate_3d` writes them
        // before responding. They used to be written by a spawned task, and a
        // client polling first found no row for the guarded terminal write to
        // update, so the generation and its log both sat `pending`.
        let (logs, _) = db.get_request_logs(1, 100).await.unwrap();
        assert!(logs.iter().any(|l| l.id == id), "the pending log row is written before submit returns");
        assert!(db.get_generation(&id).await.unwrap().is_some(), "and so is the generation row");

        let resp = app.oneshot(Request::get(format!("/v1/models3d/{id}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let (logs, _) = db.get_request_logs(1, 100).await.unwrap();
        let log = logs.iter().find(|l| l.id == id).unwrap();
        assert_eq!(log.status, GenerationStatus::Failed);
        assert_eq!(log.error.as_deref(), Some("provider reported success without a mesh asset"));
    }
}

#[cfg(test)]
mod model3d_usage_derivation_tests {
    use super::*;
    use crate::types::{Generation, GenerationStatus};

    fn row(cost_usd: f64, status: GenerationStatus) -> Generation {
        let now = chrono::Utc::now();
        Generation {
            id: "litegen-3d-derivation".into(),
            key_id: None,
            model: "tripo/v2".into(),
            provider: "tripo".into(),
            media_type: "model3d".into(),
            status,
            progress: 100,
            provider_job_id: Some("provider-job-1".into()),
            result_url: None,
            error_message: None,
            cost_usd,
            created_at: now,
            completed_at: Some(now),
            metadata: None,
            org_id: None,
            app_id: None,
            files_kept_until: None,
            files_deleted_at: None,
            files_deleted_reason: None,
            files_left: None,
            left_out: Vec::new(),
        }
    }

    #[test]
    fn usage_is_the_row_cost_converted_at_a_thousand_tokens_per_dollar() {
        let usage = usage_from_row_cost(0.042);
        assert_eq!(usage.cost_usd, 0.042);
        assert_eq!(usage.tokens, 42, "1 token = $0.001, so $0.042 = 42 tokens");
        assert_eq!(usage.cost_source, CostSource::Estimated);
    }

    #[test]
    fn a_partial_token_rounds_up_so_a_charged_generation_is_never_free() {
        // `usd_to_tokens` ceils: $0.0005 is half a token, and billing zero for
        // a dispatched generation would be the wrong direction to round.
        assert_eq!(usage_from_row_cost(0.0005).tokens, 1);
        assert_eq!(usage_from_row_cost(0.0011).tokens, 2);
    }

    #[test]
    fn a_zero_cost_row_still_yields_a_present_usage_triple() {
        // The mock models (and any promo-priced model) cost $0. `usage` must
        // still be an object — the consumer distinguishes "free" from "unknown".
        let resp = model3d_response_from_row(&row(0.0, GenerationStatus::Completed));
        let usage = resp.usage.expect("usage is present even at $0");
        assert_eq!(usage.cost_usd, 0.0);
        assert_eq!(usage.tokens, 0);
        assert_eq!(usage.cost_source, CostSource::Estimated);
    }

    #[test]
    fn model3d_response_from_row_carries_the_rows_cost() {
        let resp = model3d_response_from_row(&row(0.25, GenerationStatus::Completed));
        let usage = resp.usage.expect("a row-answered poll carries usage");
        assert_eq!(usage.cost_usd, 0.25);
        assert_eq!(usage.tokens, 250);
    }

    #[test]
    fn a_cancelled_row_carries_usage_too() {
        // A cancelled generation was still dispatched and still charged, so the
        // consumer needs its cost to reconcile against.
        let resp = model3d_response_from_row(&row(0.25, GenerationStatus::Cancelled));
        assert_eq!(resp.status, GenerationStatus::Cancelled);
        assert_eq!(resp.usage.expect("usage on a cancelled row").cost_usd, 0.25);
    }

    #[test]
    fn only_pending_and_processing_are_non_terminal() {
        // `get_3d_status`'s read-through hangs off this: a status that wrongly
        // reported non-terminal would let a poll overwrite a decided outcome.
        for s in [GenerationStatus::Completed, GenerationStatus::Failed, GenerationStatus::Cancelled] {
            assert!(s.is_terminal(), "{s} must be terminal");
        }
        for s in [GenerationStatus::Pending, GenerationStatus::Processing] {
            assert!(!s.is_terminal(), "{s} must not be terminal");
        }
    }
}

#[cfg(test)]
mod model3d_webhook_observer_tests {
    //! A key's webhook fires when the CLIENT's poll terminalises a 3D job — and
    //! only once. The poller used to be the only dispatch site, but a row the
    //! client's GET terminalised first never re-entered the poller's window, so
    //! a caller watching webhooks instead of polling never heard about it.
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::{
        middleware,
        routing::{get, post},
    };
    use tower::ServiceExt;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn state() -> Arc<AppState> {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let mut config = crate::config::AppConfig::default();
        config.providers.insert("mock".into(), serde_json::from_value(serde_json::json!({ "enabled": true })).unwrap());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.init_from_config(&config).await;
        let router = Arc::new(crate::proxy::router::ProxyRouter::new(
            registry,
            Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
            Arc::new(config),
        ));
        Arc::new(AppState {
            router,
            db,
            // Without a master key, single-tenant mode treats every bearer
            // token as anonymous (a dev bypass) and no job has a key to look a
            // webhook up on. A configured master key makes keys real.
            master_key: Some(MASTER.into()),
            registry: Arc::new(crate::capabilities::CapabilityRegistry::shipped()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new()),
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(8)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    const MASTER: &str = "test-master-key";

    fn app(state: Arc<AppState>) -> axum::Router {
        let auth_state = state.clone();
        axum::Router::new()
            .route("/v1/keys", post(create_api_key))
            .route("/v1/models3d/generations", post(generate_3d))
            .route("/v1/models3d/{id}", get(get_3d_status))
            .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
                let s = auth_state.clone();
                async move {
                    let headers = req.headers().clone();
                    crate::api::middleware::auth_middleware(headers, s, req, next).await
                }
            }))
            .with_state(state)
    }

    async fn call(app: &axum::Router, req: Request<Body>) -> serde_json::Value {
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        assert!(status.is_success(), "{status}: {body}");
        body
    }

    #[tokio::test]
    async fn the_webhook_fires_once_when_the_clients_poll_terminalises_the_job() {
        let receiver = MockServer::start().await;
        Mock::given(method("POST")).and(path("/wh")).respond_with(ResponseTemplate::new(200)).mount(&receiver).await;

        let state = state().await;
        let app = app(state.clone());

        let key = call(
            &app,
            Request::post("/v1/keys")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {MASTER}"))
                .body(Body::from(
                    serde_json::json!({
                        "name": "wh", "scopes": "generate,read", "webhook_url": format!("{}/wh", receiver.uri()),
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await;
        let bearer = format!("Bearer {}", key["key"].as_str().expect("secret"));

        let submitted = call(
            &app,
            Request::post("/v1/models3d/generations")
                .header("content-type", "application/json")
                .header("authorization", &bearer)
                .body(Body::from(r#"{"model":"mock/mesh-3d","prompt":"a fox"}"#))
                .unwrap(),
        )
        .await;
        let id = submitted["id"].as_str().unwrap().to_string();

        let mut last = serde_json::Value::Null;
        for _ in 0..10 {
            last = call(&app, Request::get(format!("/v1/models3d/{id}")).header("authorization", &bearer).body(Body::empty()).unwrap()).await;
            if last["status"] == "completed" {
                break;
            }
        }
        assert_eq!(last["status"], "completed", "{last}");
        // The poller's next tick must not deliver it a second time.
        crate::proxy::poller::poll_once(&state.db, &state.router.registry, None, crate::config::Mode::SingleTenant, &state.router.model3d_store).await;

        // Deliveries are spawned off the response path; give the first one
        // time to land, then a little more for a duplicate to show up.
        for _ in 0..50 {
            if !receiver.received_requests().await.unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let deliveries = receiver.received_requests().await.unwrap();
        assert_eq!(deliveries.len(), 1, "exactly one webhook per terminal generation");
        let payload: serde_json::Value = serde_json::from_slice(&deliveries[0].body).unwrap();
        assert_eq!(payload["id"], id);
        assert_eq!(payload["status"], "completed");
        assert!(
            payload["metadata"]["assets"].as_array().is_some_and(|a| a.iter().any(|x| x["kind"] == "mesh")),
            "the webhook carries the assets the row has: {payload}"
        );
    }
}
