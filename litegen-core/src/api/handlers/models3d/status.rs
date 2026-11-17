use super::*;

/// GET /v1/models3d/{id} — Poll the status of an in-flight 3D generation.
#[utoipa::path(
    get,
    path = "/v1/models3d/{id}",
    params(("id" = String, Path, description = "3D generation ID")),
    responses(
        (status = 200, description = "Current status", body = Model3dGenerationResponse),
        (status = 403, description = "Forbidden", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "Models3D"
)]
pub async fn get_3d_status(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> impl IntoResponse {
    // Same tenant scoping as get_video_status: the job's row must belong to
    // the caller's org, and a job with no row answers 404 (SEC-INMEM).
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    // Read the row ONCE, and treat a DB error as an error. The old
    // `if let Ok(Some(gen))` skipped the tenant check on a transient `Err` and
    // the fallback at the bottom then returned the row unchecked, so a caller in
    // org B holding an org-A generation id could read A's mesh URLs.
    let row = match state.db.get_generation(&id).await {
        Ok(r) => r,
        Err(e) => {
            error!(generation_id = %id, error = %e, "failed to load 3d generation row");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(error_response("Failed to load generation", 500)),
            ).into_response();
        }
    };
    // No row: the job is no one's, as in get_video_status (SEC-INMEM).
    let Some(gen) = row.as_ref() else {
        state.router.forget_model3d_job(&id).await;
        return (StatusCode::NOT_FOUND, Json(error_response("Not found", 404))).into_response();
    };
    // A video id is not a 3D generation: answered from its row it would
    // read as a 3D job that "completed without a mesh", i.e. `failed`.
    if gen.org_id.as_deref() != Some(ctx_org) || gen.media_type != "model3d" {
        return (StatusCode::NOT_FOUND, Json(error_response("Not found", 404))).into_response();
    }
    if let Err(resp) = authorize_generation_for_session(
        &state, key_ctx.as_ref(), gen,
        crate::auth::permissions::Permission::GenerationReadAny,
        crate::auth::permissions::Permission::GenerationReadOwn,
        "generation:read:own",
    ).await {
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

    match state.router.get_model3d_status_claimed(&id, app_store, app_prefix.as_deref(), &state.db).await {
        // The delivery claim, when this poll delivered the job, is held until
        // the outcome below is written: no other observer delivers it again
        // in between. It drops (and releases) at the end of this arm.
        Ok((mut resp, _delivery_claim)) => {
            // `created` is when the job was submitted, on every read: the row's.
            resp.created = gen.created_at.timestamp();
            resp.metadata = gen.request_metadata();
            // Persist the terminal result so `GET /v1/generations/{id}`, the
            // gallery, and any webhook see the same assets the poller would have
            // written — whichever path observed completion first.
            if resp.status == GenerationStatus::Completed {
                if resp.mesh().is_some() {
                    // Same source the poller reads, so both observers persist the
                    // same promise. `get_model3d_status` has already enforced it
                    // against the router's copy; this carries it onto the row.
                    let requested = row_requested_formats(gen);
                    if persist_model3d_result(&state, &resp, &requested, gen).await {
                        dispatch_3d_webhook(&state, gen, &resp).await;
                    } else {
                        resp = decided_or(&state, &id, resp).await;
                    }
                } else {
                    // Contract: a completed 3D generation ALWAYS carries a mesh
                    // asset (one per promised container, which the router has
                    // already enforced). A provider that reports success without
                    // any has produced a generation the caller paid for and
                    // cannot use, so this is a failure, not a degraded success —
                    // the caller refunds on `failed`, and would not on
                    // `completed`. The poller applies the identical rule when it
                    // is the path that observes completion first.
                    let err = "provider reported success without a mesh asset";
                    tracing::warn!(generation_id = %id, "3d completed without a mesh asset, failing");
                    resp.status = GenerationStatus::Failed;
                    resp.error = Some(err.to_string());
                    resp.assets.clear();
                    if let Some(refunded) = fail_model3d_row(&state, &id, resp.progress as i32, err).await {
                        if refunded > 0.0 {
                            resp.usage = Some(usage_from_row_cost(0.0));
                        }
                        dispatch_3d_webhook(&state, gen, &resp).await;
                    } else {
                        resp = decided_or(&state, &id, resp).await;
                    }
                }
            } else if resp.status == GenerationStatus::Failed {
                let err = resp.error.clone().unwrap_or_else(|| "3d generation failed".to_string());
                if let Some(refunded) = fail_model3d_row(&state, &id, resp.progress as i32, &err).await {
                    if refunded > 0.0 {
                        resp.usage = Some(usage_from_row_cost(0.0));
                    }
                    dispatch_3d_webhook(&state, gen, &resp).await;
                } else {
                    resp = decided_or(&state, &id, resp).await;
                }
            }
            answer_3d(&state, key_ctx.as_ref(), FileOwner::of(gen), resp).await
        }
        // Fall through to the row we ALREADY tenant-checked above — never a
        // second, unchecked read. Once the poller has terminalised a job the
        // router no longer tracks it, which is the common way to get here.
        Err(_) => answer_3d(&state, key_ctx.as_ref(), FileOwner::of(gen), model3d_response_from_row(gen)).await,
    }
}

/// The answer after this observer's guarded terminal write did NOT take: if
/// another observer (a cancel, the poller, a reap) already decided the row,
/// that decision is the answer, because clients stop on the first terminal
/// status they see and every later read returns the row. On anything else (a
/// DB error, no row yet) the router's own verdict stands.
async fn decided_or(state: &AppState, id: &str, resp: Model3dGenerationResponse) -> Model3dGenerationResponse {
    match state.db.get_generation(id).await {
        Ok(Some(gen)) if gen.status.is_terminal() => model3d_response_from_row(&gen),
        _ => resp,
    }
}

/// Terminalise a 3D row as `failed`, guarded, and settle it. `Some` with the
/// amount refunded when THIS call wrote it (so the caller dispatches the
/// webhook and reports the refund); `None` when another observer decided first.
async fn fail_model3d_row(state: &AppState, id: &str, progress: i32, error: &str) -> Option<f64> {
    match state.db.update_generation_if_active(
        id, "failed", progress, None, Some(error), Some(chrono::Utc::now()), None,
    ).await {
        Ok(w) if w.owns_outcome() => {}
        Ok(_) => return None, // the poller (or a cancel) got there first
        Err(e) => {
            tracing::warn!(generation_id = %id, error = %e, "failed to persist the 3d failure");
            return None;
        }
    }
    Some(crate::proxy::poller::settle_terminal(&state.db, id, "failed", Some(error)).await)
}

/// Fire the terminal webhook for a 3D generation this handler terminalised.
///
/// The poller is normally the only dispatch site, but it only ever sees rows
/// that are still `pending`/`processing`: when the client's GET terminalises
/// first (the SDK polls every 2s, the poller ticks every 5s) the row never
/// appears in its window again and the caller got NO delivery at all. Called
/// only when the guarded UPDATE reported this observer as the writer, so the
/// webhook still fires at most once per generation.
async fn dispatch_3d_webhook(
    state: &AppState,
    row: &crate::types::Generation,
    resp: &Model3dGenerationResponse,
) {
    // A job made with no key has no webhook_url to look up.
    if row.key_id.is_none() {
        return;
    }
    let gen = crate::types::Generation {
        status: resp.status,
        progress: resp.progress as i32,
        result_url: resp.mesh().map(|m| m.url.clone()),
        error_message: resp.error.clone(),
        completed_at: Some(chrono::Utc::now()),
        metadata: if resp.assets.is_empty() {
            row.metadata.clone()
        } else {
            Some(serde_json::json!({ "assets": resp.assets }))
        },
        ..row.clone()
    };
    crate::proxy::poller::dispatch_terminal_webhook(
        &state.db,
        &crate::proxy::webhook::webhook_client(state.mode),
        state.mode,
        gen,
        Some(crate::access::present::Presenting::of(state)),
    ).await;
}

/// Write a completed 3D result to its generation row: `result_url` is the
/// primary mesh (so every existing cross-modal consumer keeps working), and the
/// full asset list rides `metadata.assets`.
/// Returns whether THIS call terminalised the row. `false` means the row was
/// already terminal (the poller, or a cancel, got there first) or the write
/// failed — in both cases the caller must not dispatch a webhook. `row` is
/// the generation as this poll read it: a row gone since went with its org
/// or app, and what the delivery stored is recorded for deletion.
pub(crate) async fn persist_model3d_result(
    state: &AppState,
    resp: &Model3dGenerationResponse,
    requested_formats: &[String],
    row: &crate::types::Generation,
) -> bool {
    let mesh_url = resp.mesh().map(|m| m.url.clone());
    // The terminal write MERGES into `metadata` (`db::merge_metadata`), so what
    // submit recorded survives it. The requested formats are re-stated anyway:
    // a row whose submit-time write was lost then still carries them, instead
    // of `model3d_response_from_row` falling back to the GLB floor.
    let meta = serde_json::json!({
        "assets": resp.assets,
        "requested_formats": requested_formats,
    });
    // ONE guarded, atomic UPDATE. Split across two statements, a transient
    // failure of the second left the row permanently `completed` with metadata
    // NULL — out of the poller's window, with the router job dropped — so every
    // later read reported `completed` with no assets: the state Ruling R21
    // forbids, where the consumer refunds and litegen billed.
    match state.db.update_generation_if_active(
        &resp.id, "completed", resp.progress as i32,
        mesh_url.as_deref(), None, Some(chrono::Utc::now()), Some(&meta),
    ).await {
        Ok(crate::db::GenerationWrite::Missing) => {
            crate::proxy::tenant_files::record_files_of_a_vanished_generation(
                &*state.db, &resp.id, row.org_id.as_deref(), row.app_id.as_deref(), mesh_url.as_deref(), Some(&meta),
            )
            .await;
        }
        Ok(w) if w.owns_outcome() => {}
        Ok(_) => {
            tracing::info!(generation_id = %resp.id, "3d row was already terminal, leaving it untouched");
            return false;
        }
        Err(e) => {
            tracing::warn!(generation_id = %resp.id, error = %e, "failed to persist 3d status");
            return false;
        }
    }
    // The submit handler logged the request `pending` under this same id.
    if let Err(e) = state.db.update_request_log_status(&resp.id, "completed", None).await {
        tracing::warn!(generation_id = %resp.id, error = %e, "failed to mark the 3d request log completed");
    }
    true
}

#[cfg(test)]
mod model3d_completion_contract_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::middleware;
    use tower::ServiceExt;
    use bytes::Bytes;
    use crate::api::middleware::auth_middleware;
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::db::sqlite::SqliteDatabase;
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::materializer::{MaterializeError, Materializer, MaterializedRequest, TempStorage};
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use crate::proxy::storage::LocalStore;
    use crate::providers::{
        HealthCheckResult, Model3dExtras, Model3dGenerationHandle, Model3dGenerationPollResult,
        Model3dProvider, ProviderError, ProviderInstanceConfig,
    };

    struct NoopStorage;

    #[async_trait::async_trait]
    impl TempStorage for NoopStorage {
        async fn put(&self, key: &str, _bytes: Bytes, _ct: &str) -> Result<String, MaterializeError> {
            Ok(format!("local://{}", key))
        }
        async fn delete(&self, _key: &str) -> Result<(), MaterializeError> { Ok(()) }
    }

    /// Always reports `Completed` with zero files — the exact contract
    /// violation `get_3d_status` must convert to `failed`.
    struct NoMeshModel3dProvider;

    #[async_trait::async_trait]
    impl Model3dProvider for NoMeshModel3dProvider {
        fn name(&self) -> &str { "mock" }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool { true }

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

        async fn poll_status(
            &self,
            _handle: &Model3dGenerationHandle,
        ) -> Result<Model3dGenerationPollResult, ProviderError> {
            Ok(Model3dGenerationPollResult {
                stage_context: None,
                next_stage: None,
                status: GenerationStatus::Completed,
                progress: 100,
                files: vec![], // contract violation under test
                error: None,
                metadata: Default::default(),
            })
        }

        async fn estimate_cost(
            &self,
            model: &crate::capabilities::ModelSchema,
            _request: &Model3dGenerationRequest,
        ) -> Result<CostEstimate, ProviderError> {
            Ok(crate::providers::build_cost_estimate(
                model.pricing.base_cost_usd, 0.0, CostSource::Estimated, None,
            ))
        }

        async fn health_check(&self) -> HealthCheckResult {
            HealthCheckResult { healthy: true, message: "ok".into(), latency_ms: Some(0) }
        }
    }

    async fn build_state_with_no_mesh_provider() -> Arc<AppState> {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let provider_registry = Arc::new(ProviderRegistry::new());
        provider_registry.register_mock_model3d(Arc::new(NoMeshModel3dProvider)).await;

        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(LocalStore);
        let router = Arc::new(ProxyRouter::new(provider_registry, cache, config, image_store));
        let materializer = Arc::new(Materializer::new(Arc::new(NoopStorage), reqwest::Client::new()));

        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop(); p.push("models");
        let cap_registry = Arc::new(CapabilityRegistry::from_dir(&p).expect("load shipped models"));

        Arc::new(AppState {
            router, db, master_key: None, registry: cap_registry, materializer,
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

        let resp = app.clone().oneshot(
            Request::post("/v1/models3d/generations")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"mock/mesh-3d","prompt":"a fox"}"#))
                .unwrap(),
        ).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let submitted: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = submitted["id"].as_str().unwrap().to_string();

        let resp = app.oneshot(
            Request::get(format!("/v1/models3d/{id}")).body(Body::empty()).unwrap(),
        ).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let polled: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        assert_eq!(polled["status"], "failed", "completed-without-mesh must be reported as failed: {polled}");
        assert!(
            polled["error"].as_str().is_some_and(|e| !e.is_empty()),
            "failed response must carry a non-empty error: {polled}"
        );
        assert!(polled.get("assets").is_none(), "a failed generation carries no assets: {polled}");
    }

    #[tokio::test]
    async fn completed_without_mesh_marks_the_request_log_failed() {
        let state = build_state_with_no_mesh_provider().await;
        let db = state.db.clone();
        let app = build_3d_router(state);

        let resp = app.clone().oneshot(
            Request::post("/v1/models3d/generations")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"mock/mesh-3d","prompt":"a fox"}"#))
                .unwrap(),
        ).await.unwrap();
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

        let resp = app.oneshot(
            Request::get(format!("/v1/models3d/{id}")).body(Body::empty()).unwrap(),
        ).await.unwrap();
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
            files_deleted_at: None,
            files_deleted_reason: None,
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
    use axum::{middleware, routing::{get, post}};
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
            Arc::new(crate::proxy::storage::LocalStore),
        ));
        struct NoTemp;
        #[async_trait::async_trait]
        impl crate::proxy::materializer::TempStorage for NoTemp {
            async fn put(&self, k: &str, _b: bytes::Bytes, _c: &str) -> Result<String, crate::proxy::materializer::MaterializeError> {
                Ok(format!("local://{k}"))
            }
            async fn delete(&self, _k: &str) -> Result<(), crate::proxy::materializer::MaterializeError> { Ok(()) }
        }
        let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        models.pop();
        models.push("models");
        Arc::new(AppState {
            router,
            db,
            // Without a master key, single-tenant mode treats every bearer
            // token as anonymous (a dev bypass) and no job has a key to look a
            // webhook up on. A configured master key makes keys real.
            master_key: Some(MASTER.into()),
            registry: Arc::new(crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new(Arc::new(NoTemp), reqwest::Client::new())),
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

        let key = call(&app, Request::post("/v1/keys")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {MASTER}"))
            .body(Body::from(serde_json::json!({
                "name": "wh", "scopes": "generate,read", "webhook_url": format!("{}/wh", receiver.uri()),
            }).to_string()))
            .unwrap()).await;
        let bearer = format!("Bearer {}", key["key"].as_str().expect("secret"));

        let submitted = call(&app, Request::post("/v1/models3d/generations")
            .header("content-type", "application/json")
            .header("authorization", &bearer)
            .body(Body::from(r#"{"model":"mock/mesh-3d","prompt":"a fox"}"#))
            .unwrap()).await;
        let id = submitted["id"].as_str().unwrap().to_string();

        let mut last = serde_json::Value::Null;
        for _ in 0..10 {
            last = call(&app, Request::get(format!("/v1/models3d/{id}")).header("authorization", &bearer).body(Body::empty()).unwrap()).await;
            if last["status"] == "completed" { break; }
        }
        assert_eq!(last["status"], "completed", "{last}");
        // The poller's next tick must not deliver it a second time.
        crate::proxy::poller::poll_once(
            &state.db, &state.router.registry, None, crate::config::Mode::SingleTenant, &state.router.model3d_store,
        ).await;

        // Deliveries are spawned off the response path; give the first one
        // time to land, then a little more for a duplicate to show up.
        for _ in 0..50 {
            if !receiver.received_requests().await.unwrap().is_empty() { break; }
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
