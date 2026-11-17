use super::*;

#[derive(Deserialize, utoipa::ToSchema)]
pub struct CancelGenerationBody {
    /// Target status; only `"cancelled"` is honored.
    pub status: String,
}

/// PATCH /v1/generations/{id} — Soft-cancel a generation.
/// Live: `curl -X PATCH https://app.litegen.ai/api/v1/generations/{id} -H "Authorization: Bearer sk_live_..." -d '{"status":"cancelled"}'`
#[utoipa::path(
    patch,
    path = "/v1/generations/{id}",
    params(("id" = String, Path, description = "Generation ID (litegen-vid-...)")),
    request_body = CancelGenerationBody,
    responses(
        (status = 200, description = "Cancelled generation, and whether its vendor took the cancel", body = crate::types::CancelledGeneration),
        (status = 403, description = "Forbidden", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
        (status = 409, description = "Not in a cancellable state", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn cancel_generation(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    Path(id): Path<String>,
    Json(_body): Json<CancelGenerationBody>,
) -> impl IntoResponse {
    // Tenant scope: require an active org; a row in another org (or absent) → 404.
    let ctx_org = match ctx.org_id.as_deref() {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    // First fetch the generation to verify it belongs to the caller's org.
    let gen = match state.db.get_generation(&id).await {
        Ok(Some(g)) if g.org_id.as_deref() == Some(ctx_org) => g,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Generation not found", 404))).into_response(),
        Err(e) => {
            return internal_error_response("Failed to get generation for cancel", &e);
        }
    };

    // Cancelling changes the job (row, refund, vendor cancel, webhook), so it
    // is checked as a change (SEC-CANCEL): the route wants `generate`, a
    // session generation:cancel:any (or :own for its own), and an API key the
    // app's owner scope, as deleting it does.
    if let Err(resp) = authorize_generation_change(&state, Some(&ctx), &gen, GenerationChange::Cancel).await {
        return resp;
    }

    // Attempt the cancel — returns None if status wasn't pending/processing.
    match state.db.cancel_generation(&id).await {
        Ok(Some(updated)) => {
            // Stop the job, don't just relabel the row. The router held the
            // in-flight handle, so the next GET /v1/models3d/{id} (or /videos/)
            // polled the provider anyway, saw `Completed`, re-hosted the assets
            // and persisted `completed` OVER this cancel. Dropping the handle
            // here is what makes cancellation actually stop an in-flight job;
            // `get_3d_status`'s terminal-row read-through covers the poller-owned
            // and racing-poll cases. Both are no-ops when nothing is tracked.
            let tracked = state.router.forget_model3d_job(&id).await;
            state.router.forget_video_job(&id).await;
            // ...and stop it at the VENDOR, which otherwise keeps working on a
            // job nobody will collect — and bills for it (L18). The answer says
            // whether the vendor took it, so it waits briefly; a slow vendor is
            // still asked, in the background, and reads as not cancelled.
            let asked = tokio::spawn({
                let (state, gen) = (state.clone(), gen.clone());
                async move {
                    match gen.media_type.as_str() {
                        "model3d" => cancel_model3d_at_vendor(state, gen, tracked).await,
                        "video" => cancel_video_at_vendor(state, gen).await,
                        _ => None,
                    }
                }
            });
            let vendor_cancelled = matches!(
                tokio::time::timeout(VENDOR_CANCEL_WAIT, asked).await,
                Ok(Ok(Some(crate::providers::CancelOutcome::Requested)))
            );
            // A cancelled job leaves the poller's active window, so this is its
            // only settlement: the `pending` request log (same id) takes the
            // outcome, and what the job was billed goes back.
            crate::proxy::poller::settle_terminal(&state.db, &id, "cancelled", None).await;
            // Every other way a job ends sends the terminal webhook; so does this.
            crate::proxy::poller::dispatch_terminal_webhook(
                &state.db, &crate::proxy::webhook::webhook_client(state.mode), state.mode, updated.clone(),
                Some(crate::access::present::Presenting::of(&state)),
            ).await;
            // The row as settled: a refunded job reads `cost_usd: 0`.
            let updated = match state.db.get_generation(&id).await {
                Ok(Some(row)) => row,
                _ => updated,
            };
            log_audit(
                state.db.clone(),
                Some(&ctx),
                "generation.cancel",
                "generation",
                &id,
                None,
                serde_json::to_value(&updated).ok(),
            );
            let answer = crate::types::CancelledGeneration { generation: updated, vendor_cancelled };
            (StatusCode::OK, Json(serde_json::to_value(&answer).unwrap())).into_response()
        }
        Ok(None) => (StatusCode::CONFLICT, Json(error_response(
            "Generation cannot be cancelled: not in pending or processing state", 409,
        ))).into_response(),
        Err(e) => {
            internal_error_response("Failed to cancel generation", &e)
        }
    }
}

/// How long `PATCH /v1/generations/{id}` waits on the vendor's cancel before
/// answering `vendor_cancelled: false`.
const VENDOR_CANCEL_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Ask a cancelled video generation's vendor to stop working on it, rebuilt
/// from its row as the poller rebuilds it, on the key of the vendor account
/// the job ran on (`resolve_job_credential`). `None` when the vendor could
/// not be asked.
async fn cancel_video_at_vendor(
    state: Arc<AppState>,
    gen: crate::types::Generation,
) -> Option<crate::providers::CancelOutcome> {
    let creds = crate::proxy::poller::resolve_job_credential(&state.db, state.secrets_key, &gen).await;
    cancel_video_on(state, gen, None, creds).await
}

/// [`cancel_video_at_vendor`] through `tracked`, the instance that submitted
/// the job, when this replica holds it; else through one built on `creds`,
/// the key of the account the job ran on, read beforehand. With no such key
/// to use now, the vendor job is left running: another account's key knows
/// no such job.
async fn cancel_video_on(
    state: Arc<AppState>,
    gen: crate::types::Generation,
    tracked: Option<(crate::providers::VideoGenerationHandle, Arc<dyn crate::providers::VideoProvider>)>,
    creds: crate::proxy::poller::JobCredential,
) -> Option<crate::providers::CancelOutcome> {
    let (handle, provider) = match tracked {
        Some(job) => job,
        None => {
            let provider_job_id = gen.provider_job_id.clone()?;
            let creds = match creds.into_request_credentials() {
                Ok(creds) => creds,
                Err(why) => {
                    tracing::warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "video cancel: no key of the account the job ran on, the vendor job is left running");
                    return None;
                }
            };
            let Some(provider) = state.router.registry.video_provider_for_request(&gen.provider, creds).await else {
                tracing::warn!(generation_id = %gen.id, provider = %gen.provider, "video cancel: provider not configured, the vendor job is left running");
                return None;
            };
            (crate::providers::VideoGenerationHandle { provider_job_id, provider: gen.provider.clone(), model: gen.model.clone() }, provider)
        }
    };
    match provider.cancel(&handle).await {
        Ok(outcome) => {
            tracing::info!(generation_id = %gen.id, ?outcome, "video cancel: vendor answered");
            Some(outcome)
        }
        Err(e) => {
            tracing::warn!(generation_id = %gen.id, error = %e, "video cancel: vendor call failed; the row stays cancelled");
            None
        }
    }
}

/// Ask a cancelled 3D generation's vendor to stop working on it. Best-effort:
/// the row is already `cancelled` whatever the vendor answers; the answer
/// only decides what `vendor_cancelled` reports.
///
/// A job this process is not tracking — the poller drove it, or it was
/// submitted before a restart — is rebuilt from its row exactly as the poller
/// rebuilds it, on the key of the vendor account the job ran on
/// (`resolve_job_credential`): the vendor knows the job only under the key
/// that submitted it.
async fn cancel_model3d_at_vendor(
    state: Arc<AppState>,
    gen: crate::types::Generation,
    tracked: Option<(crate::providers::Model3dGenerationHandle, Arc<dyn crate::providers::Model3dProvider>)>,
) -> Option<crate::providers::CancelOutcome> {
    let creds = match tracked {
        // The instance that submitted it cancels it: no key is read.
        Some(_) => crate::proxy::poller::JobCredential::Platform,
        None => crate::proxy::poller::resolve_job_credential(&state.db, state.secrets_key, &gen).await,
    };
    cancel_model3d_on(state, gen, tracked, creds).await
}

/// [`cancel_model3d_at_vendor`], with the key for an untracked job read
/// beforehand. With no key of the account the job ran on to use now, the
/// vendor job is left running.
async fn cancel_model3d_on(
    state: Arc<AppState>,
    gen: crate::types::Generation,
    tracked: Option<(crate::providers::Model3dGenerationHandle, Arc<dyn crate::providers::Model3dProvider>)>,
    creds: crate::proxy::poller::JobCredential,
) -> Option<crate::providers::CancelOutcome> {
    let (handle, provider) = match tracked {
        Some(job) => job,
        None => {
            let provider_job_id = gen.provider_job_id.clone()?;
            let creds = match creds.into_request_credentials() {
                Ok(creds) => creds,
                Err(why) => {
                    tracing::warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "3d cancel: no key of the account the job ran on, the vendor job is left running");
                    return None;
                }
            };
            let Some(provider) = state.router.registry.model3d_provider_for_request(&gen.provider, creds).await else {
                tracing::warn!(generation_id = %gen.id, provider = %gen.provider, "3d cancel: provider not configured, the vendor job is left running");
                return None;
            };
            let handle = crate::providers::Model3dGenerationHandle {
                provider_job_id,
                provider: gen.provider.clone(),
                model: gen.model.clone(),
                stage_context: gen.metadata.as_ref().and_then(|m| m.get("stage_context").cloned()),
            };
            (handle, provider)
        }
    };
    match provider.cancel(&handle).await {
        Ok(outcome) => {
            tracing::info!(generation_id = %gen.id, ?outcome, "3d cancel: vendor answered");
            Some(outcome)
        }
        Err(e) => {
            tracing::warn!(generation_id = %gen.id, error = %e, "3d cancel: vendor call failed; the row stays cancelled");
            None
        }
    }
}

/// The jobs a deleted org or app leaves running (SEC-INMEM): its generations
/// still `pending` or `processing`, each with the key of the vendor account
/// it ran on (`resolve_job_credential`). Read before the delete, which takes
/// the rows and the org's credentials with it.
pub(crate) struct JobsLeftRunning(Vec<(crate::types::Generation, crate::proxy::poller::JobCredential)>);

/// [`JobsLeftRunning`] of `org_id` (with `app_id`, of one app). A read that
/// fails is logged, and the delete goes ahead with their vendors left to
/// finish them.
pub(crate) async fn jobs_left_running(state: &AppState, org_id: &str, app_id: Option<&str>) -> JobsLeftRunning {
    let gens = state.db.list_active_generations_for_tenant(org_id, app_id).await.unwrap_or_else(|e| {
        tracing::warn!(org_id = %org_id, app_id = ?app_id, error = %e, "could not list the running jobs of a deleted org or app; their vendors finish them");
        Vec::new()
    });
    let mut jobs = Vec::with_capacity(gens.len());
    for gen in gens {
        let creds = crate::proxy::poller::resolve_job_credential(&state.db, state.secrets_key, &gen).await;
        jobs.push((gen, creds));
    }
    JobsLeftRunning(jobs)
}

/// Once the delete has committed: this replica lets go of the jobs (another
/// replica's next read finds no row and lets go too), and each vendor is asked
/// to stop its job in the background, best effort, on the credential the job
/// ran on, so it stops working and billing for a tenant that is gone.
pub(crate) async fn stop_jobs_left_running(state: &Arc<AppState>, jobs: JobsLeftRunning) {
    let mut videos = Vec::new();
    let mut meshes = Vec::new();
    for (gen, creds) in jobs.0 {
        match gen.media_type.as_str() {
            "video" => videos.push((state.router.take_video_job(&gen.id).await, gen, creds)),
            "model3d" => meshes.push((state.router.forget_model3d_job(&gen.id).await, gen, creds)),
            _ => {}
        }
    }
    if videos.is_empty() && meshes.is_empty() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        for (tracked, gen, creds) in videos {
            cancel_video_on(state.clone(), gen, tracked, creds).await;
        }
        for (tracked, gen, creds) in meshes {
            cancel_model3d_on(state.clone(), gen, tracked, creds).await;
        }
    });
}

#[cfg(test)]
mod model3d_vendor_cancel_tests {
    //! A cancelled 3D generation is stopped at the vendor, not only relabelled
    //! here: a queued fal job nobody cancels still runs, and bills.
    use super::*;
    use crate::providers::{
        CancelOutcome, HealthCheckResult, Model3dExtras, Model3dGenerationHandle,
        Model3dGenerationPollResult, Model3dProvider, ProviderError, ProviderInstanceConfig,
    };
    use std::sync::Mutex;

    /// Records every handle it is asked to cancel.
    #[derive(Default)]
    struct RecordingProvider {
        cancelled: Mutex<Vec<Model3dGenerationHandle>>,
    }

    #[async_trait::async_trait]
    impl Model3dProvider for RecordingProvider {
        fn name(&self) -> &str { "mock" }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool { true }
        async fn generate(
            &self,
            _m: &crate::capabilities::ModelSchema,
            _b: &BaseGenerationRequest,
            _e: &Model3dExtras,
            _r: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<Model3dGenerationHandle, ProviderError> {
            unreachable!("not submitted in these tests")
        }
        async fn poll_status(&self, _h: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
            unreachable!("a cancelled job is never polled")
        }
        async fn estimate_cost(
            &self,
            m: &crate::capabilities::ModelSchema,
            _r: &Model3dGenerationRequest,
        ) -> Result<CostEstimate, ProviderError> {
            Ok(crate::providers::build_cost_estimate(m.pricing.base_cost_usd, 0.0, CostSource::Estimated, None))
        }
        async fn health_check(&self) -> HealthCheckResult {
            HealthCheckResult { healthy: true, message: "ok".into(), latency_ms: None }
        }
        async fn cancel(&self, handle: &Model3dGenerationHandle) -> Result<CancelOutcome, ProviderError> {
            self.cancelled.lock().unwrap().push(handle.clone());
            Ok(CancelOutcome::Requested)
        }
    }

    async fn state_with(provider: Arc<RecordingProvider>) -> Arc<AppState> {
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.register_mock_model3d(provider).await;
        state_on(registry, None).await
    }

    /// An app over `registry`'s providers and an empty database, reading the
    /// orgs' stored keys with `secrets_key`.
    async fn state_on(registry: Arc<crate::proxy::registry::ProviderRegistry>, secrets_key: Option<[u8; 32]>) -> Arc<AppState> {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let config = Arc::new(crate::config::AppConfig::default());
        let router = Arc::new(crate::proxy::router::ProxyRouter::new(
            registry,
            Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default())),
            config,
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
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new(Arc::new(NoTemp), reqwest::Client::new())),
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(8)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    fn row(stage_context: Option<serde_json::Value>) -> crate::types::Generation {
        let now = chrono::Utc::now();
        serde_json::from_value(serde_json::json!({
            "id": "litegen-3d-cancel-1", "key_id": null, "model": "mock/mesh-3d", "provider": "mock",
            "media_type": "model3d", "status": "cancelled", "provider_job_id": "vendor-job-9",
            "result_url": null, "error_message": null, "progress": 0, "cost_usd": 0.0,
            "metadata": stage_context.map(|c| serde_json::json!({ "stage_context": c })),
            "created_at": now, "updated_at": now, "completed_at": now,
            "org_id": null, "app_id": null,
        }))
        .expect("a generation row")
    }

    #[tokio::test]
    async fn a_tracked_job_is_cancelled_through_the_instance_that_submitted_it() {
        let submitted_by = Arc::new(RecordingProvider::default());
        let registered = Arc::new(RecordingProvider::default());
        let state = state_with(registered.clone()).await;
        let handle = Model3dGenerationHandle {
            provider_job_id: "vendor-job-9".into(),
            provider: "mock".into(),
            model: "mock/mesh-3d".into(),
            stage_context: None,
        };
        cancel_model3d_at_vendor(state, row(None), Some((handle, submitted_by.clone()))).await;
        assert_eq!(submitted_by.cancelled.lock().unwrap().len(), 1, "the submitting instance cancels");
        assert!(registered.cancelled.lock().unwrap().is_empty(), "not a platform-default instance");
    }

    #[tokio::test]
    async fn an_untracked_job_is_rebuilt_from_its_row_and_cancelled() {
        // Poller-owned, or submitted before a restart: the router holds nothing,
        // so the handle comes off the row — stage_context included, which is
        // where fal's cancel URL lives.
        let registered = Arc::new(RecordingProvider::default());
        let state = state_with(registered.clone()).await;
        let ctx = serde_json::json!({ "endpoint": "fal-ai/trellis", "cancel_url": "https://queue.fal.run/x/cancel" });
        cancel_model3d_at_vendor(state, row(Some(ctx.clone())), None).await;
        let cancelled = registered.cancelled.lock().unwrap();
        assert_eq!(cancelled.len(), 1);
        assert_eq!(cancelled[0].provider_job_id, "vendor-job-9");
        assert_eq!(cancelled[0].model, "mock/mesh-3d");
        assert_eq!(cancelled[0].stage_context.as_ref(), Some(&ctx));
    }

    // ─── N2: a cancel goes out on the account the job ran on ─────────────────

    /// Records every video handle it is asked to cancel.
    #[derive(Default)]
    struct RecordingVideoProvider {
        cancelled: Mutex<Vec<crate::providers::VideoGenerationHandle>>,
    }

    #[async_trait::async_trait]
    impl crate::providers::VideoProvider for RecordingVideoProvider {
        fn name(&self) -> &str { "mock" }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool { true }
        async fn generate(
            &self,
            _m: &crate::capabilities::ModelSchema,
            _b: &BaseGenerationRequest,
            _e: &VideoExtras,
            _r: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<crate::providers::VideoGenerationHandle, ProviderError> {
            unreachable!("not submitted in these tests")
        }
        async fn poll_status(&self, _h: &crate::providers::VideoGenerationHandle) -> Result<crate::providers::VideoGenerationPollResult, ProviderError> {
            unreachable!("a cancelled job is never polled")
        }
        async fn estimate_cost(
            &self,
            m: &crate::capabilities::ModelSchema,
            _r: &VideoGenerationRequest,
        ) -> Result<CostEstimate, ProviderError> {
            Ok(crate::providers::build_cost_estimate(m.pricing.base_cost_usd, 0.0, CostSource::Estimated, None))
        }
        async fn health_check(&self) -> HealthCheckResult {
            HealthCheckResult { healthy: true, message: "ok".into(), latency_ms: None }
        }
        async fn cancel(&self, handle: &crate::providers::VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
            self.cancelled.lock().unwrap().push(handle.clone());
            Ok(CancelOutcome::Requested)
        }
    }

    /// [`row`] as a `media_type` job of the default org that ran on
    /// `vendor_account`, as the submit records it.
    fn row_on(media_type: &str, vendor_account: &str) -> crate::types::Generation {
        let mut gen = row(None);
        gen.media_type = media_type.into();
        gen.org_id = Some(crate::api::middleware::DEFAULT_ORG_ID.into());
        gen.metadata = Some(serde_json::json!({ "vendor_account": vendor_account }));
        gen
    }

    /// A job that ran on its org's key is never cancelled on the gateway's,
    /// which knows no such job: with no key of the org's that litegen can
    /// read (here no secrets key is configured), the vendor job is left
    /// running, as when its provider isn't configured.
    #[tokio::test]
    async fn an_untracked_3d_job_on_its_orgs_key_is_not_cancelled_on_the_platform_key_when_that_key_cannot_be_read() {
        let registered = Arc::new(RecordingProvider::default());
        let state = state_with(registered.clone()).await;
        let org = crate::api::middleware::DEFAULT_ORG_ID;
        let answer = cancel_model3d_at_vendor(state, row_on("model3d", &format!("org:{org}")), None).await;
        assert!(registered.cancelled.lock().unwrap().is_empty(), "cancelled on the gateway's key");
        assert!(answer.is_none(), "no vendor was asked, so none answered");
    }

    /// The same for a video job whose org removed its key.
    #[tokio::test]
    async fn an_untracked_video_job_on_its_orgs_key_is_not_cancelled_on_the_platform_key_once_the_org_removed_it() {
        let registered = Arc::new(RecordingVideoProvider::default());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.register_mock_video(registered.clone()).await;
        let state = state_on(registry, Some([7u8; 32])).await;
        let org = crate::api::middleware::DEFAULT_ORG_ID;
        let answer = cancel_video_at_vendor(state, row_on("video", &format!("org:{org}"))).await;
        assert!(registered.cancelled.lock().unwrap().is_empty(), "cancelled on the gateway's key");
        assert!(answer.is_none(), "no vendor was asked, so none answered");
    }

    /// A job that ran on the gateway's key is cancelled on it, not on the
    /// key its org stored since, which knows no such job.
    #[tokio::test]
    async fn an_untracked_3d_job_that_ran_on_the_platform_key_is_cancelled_on_it_after_its_org_stores_a_key() {
        let registered = Arc::new(RecordingProvider::default());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.register_mock_model3d(registered.clone()).await;
        let key = [7u8; 32];
        let state = state_on(registry, Some(key)).await;
        let (ct, nonce) = crate::auth::secrets::encrypt(&key, br#"{"api_key":"org-key"}"#).unwrap();
        state.db.upsert_org_provider_credential(crate::api::middleware::DEFAULT_ORG_ID, "mock", &ct, &nonce, None).await.unwrap();
        cancel_model3d_at_vendor(state, row_on("model3d", "platform"), None).await;
        assert_eq!(registered.cancelled.lock().unwrap().len(), 1, "not cancelled on the gateway's key");
    }
}
