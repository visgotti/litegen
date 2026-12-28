use super::*;
use crate::api::audit::audit;
use crate::api::errors::{error, field_error};
use crate::providers::{CancelOutcome, Failure, JobKey, Made, ProviderError};

#[derive(Deserialize, utoipa::ToSchema)]
pub struct CancelGenerationBody {
    /// The status to give it. Only `"cancelled"` can be set: any other value is
    /// a 400 `invalid_status`.
    #[schema(max_length = 256)]
    pub status: String,
}

/// PATCH /v1/generations/{id} — Cancel a generation, and give back what it was charged.
/// Live: `curl -X PATCH http://localhost:4000/v1/generations/{id} -H "Authorization: Bearer sk_live_..." -H "Content-Type: application/json" -d '{"status":"cancelled"}'`
#[utoipa::path(
    patch,
    path = "/v1/generations/{id}",
    params(("id" = String, Path, description = "Generation ID (litegen-vid-...)")),
    request_body = CancelGenerationBody,
    responses(
        (status = 200, description = "Cancelled generation, and whether its vendor took the cancel", body = crate::types::CancelledGeneration),
        (status = 400, description = "`invalid_status`: `status` is not `cancelled`", body = ErrorResponse),
        (status = 403, description = "`forbidden_permission`: somebody else made it, and the caller may change only their own (a Member, a Viewer, a key that acts for one). `no_active_org`: the caller acts in no organization. `not_file_owner`: a key outside the app's owner scope", body = ErrorResponse),
        (status = 404, description = "`generation_not_found`: the caller has none by that id. An API key has its application's alone, unless another one's owner scope is `org`", body = ErrorResponse),
        (status = 409, description = "`generation_finishing`: its vendor is done and litegen is storing the result, so read the generation again in a moment. `generation_finished`: it had ended already.", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn cancel_generation(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<CancelGenerationBody>,
) -> impl IntoResponse {
    if body.status != "cancelled" {
        let message = format!("status can only be set to 'cancelled', not '{}'", body.status);
        return field_error(StatusCode::BAD_REQUEST, "invalid_status", &message, Some("status"));
    }
    // Cancelling changes the job (row, refund, vendor cancel, webhook), so it
    // is checked as a change (SEC-CANCEL): the route wants `generate`, a person
    // generation:cancel:any (or :own for their own), and an API key the app's
    // owner scope, as deleting it does. What was asked for is in the answer,
    // which has the row as it is by then.
    let gen = match generation_for(&state, Some(&ctx), &id, GenerationUse::Cancel).await {
        Ok(gen) => gen,
        Err(resp) => return resp,
    };

    // From here on it runs to its end, whatever the caller does: the vendor is
    // asked, and the audit row written, for a caller who hung up too.
    match crate::shutdown::spawn_tracked(cancel_job(state, ctx, gen)).await {
        Ok(answer) => answer,
        Err(e) => internal_error_response("Failed to cancel generation", &e),
    }
}

/// Cancel `gen`, which the caller may cancel: end it, refunded, unless its
/// vendor is done and its files are being stored; then ask its vendor to stop.
async fn cancel_job(state: Arc<AppState>, ctx: KeyContext, gen: crate::types::Generation) -> axum::response::Response {
    use crate::db::JobEnded;
    use crate::proxy::poller::{finish_generation, Ending, Notify};
    let id = gen.id.clone();
    let (wh_client, presenting) = (crate::proxy::webhook::webhook_client(state.mode), crate::access::present::Presenting::of(&state));
    let notify = Notify { wh_client: &wh_client, mode: state.mode, presenting: Some(&presenting) };
    let cancelled = Ending { yields: true, ..Ending::without_result(GenerationStatus::Cancelled, None) };
    let (row, refunded_usd) = match finish_generation(&state.db, &notify, &gen, cancelled).await {
        Ok(JobEnded::Here { row, refunded_usd }) => (row, refunded_usd),
        Ok(JobEnded::Busy) => {
            return error(
                StatusCode::CONFLICT,
                "generation_finishing",
                &format!("generation {id} is finishing: its vendor is done and litegen is storing the result; read it again in a moment"),
            );
        }
        Ok(JobEnded::Before(_)) => {
            return error(StatusCode::CONFLICT, "generation_finished", "Generation cannot be cancelled: not in pending or processing state");
        }
        Ok(JobEnded::Missing) => return generation_not_found(),
        Err(e) => return internal_error_response("Failed to cancel generation", &e),
    };
    // This replica lets go of the job: a poll it is still making would see the
    // vendor's work finish, for nobody.
    let tracked = state.router.forget_model3d_job(&id).await;
    state.router.forget_video_job(&id).await;
    // And its vendor is asked to stop: it would work on, and bill, for a result
    // nobody will collect (L18). The answer says whether the vendor took it, so
    // it waits briefly; a slow vendor is still asked, and reads as not cancelled.
    let asked = crate::shutdown::spawn_tracked({
        let state = state.clone();
        async move {
            let (db, id, billed_to) = (state.db.clone(), gen.id.clone(), gen.metadata.clone());
            let outcome = match gen.media_type.as_str() {
                "model3d" => cancel_model3d_at_vendor(state, gen, tracked).await,
                "video" => cancel_video_at_vendor(state, gen).await,
                _ => None,
            };
            counts_unless_nothing_was_made(&*db, &id, billed_to.as_ref(), refunded_usd, outcome).await;
            outcome.map(|(outcome, _)| outcome)
        }
    });
    let answered = tokio::time::timeout(VENDOR_CANCEL_WAIT, asked).await;
    let vendor_cancelled = matches!(answered, Ok(Ok(Some(outcome))) if outcome.accepted());
    // What became of it, and nothing of what was asked for: a deletion takes that out of everywhere else.
    let left = serde_json::json!({ "status": row.status, "cost_usd": row.cost_usd, "vendor_cancelled": vendor_cancelled });
    audit(&state, &ctx, None, "generation.cancel", "generation", &id, Some(left));
    let answer = crate::types::CancelledGeneration { generation: *row, vendor_cancelled };
    (StatusCode::OK, Json(answer)).into_response()
}

/// Whether job `id`, which was cancelled and gave its price back, `usd`, goes on
/// counting against what the gateway's operator lets its org use (`billed_to` is
/// its row's metadata). Its vendor says what it made of the job, if it said
/// anything (`outcome`): what the row says of it is as old as the poller's last
/// look, and it may have begun, or ended, since.
async fn counts_unless_nothing_was_made(
    db: &dyn crate::db::DatabaseStore,
    id: &str,
    billed_to: Option<&serde_json::Value>,
    usd: f64,
    outcome: Option<(CancelOutcome, Made)>,
) {
    use crate::management::enforce::{let_go_by_its_vendor, say_undelivered_job};
    match outcome {
        Some((_, Made::Nothing)) => let_go_by_its_vendor(db, billed_to, usd).await,
        _ => say_undelivered_job(id, billed_to, usd),
    }
}

/// How long `PATCH /v1/generations/{id}` waits on the vendor's cancel before
/// answering `vendor_cancelled: false`.
const VENDOR_CANCEL_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The vendor's answer to `cancel`, and what it made of the job by then. When it
/// says that the job is over, or it has no way to stop one, the job may have
/// failed since the poller last looked. So it is asked how the job stands,
/// `look`, which gives the failure of one that did, and that says what it cost.
async fn stopped(
    cancel: impl std::future::Future<Output = Result<CancelOutcome, ProviderError>>,
    look: impl std::future::Future<Output = Result<Option<Failure>, ProviderError>>,
) -> Result<(CancelOutcome, Made), ProviderError> {
    let outcome = cancel.await?;
    let made = match outcome {
        CancelOutcome::AlreadyFinished | CancelOutcome::Unsupported => look.await.ok().flatten().map_or(outcome.made(), |failure| failure.made()),
        CancelOutcome::NeverRan | CancelOutcome::Requested | CancelOutcome::NotFound => outcome.made(),
    };
    Ok((outcome, made))
}

/// Looks at a cancelled job whose result nobody takes: nothing is downloaded.
struct NobodyTakesIt;

#[async_trait::async_trait]
impl crate::providers::FetchGate for NobodyTakesIt {
    async fn ask(&self) -> crate::providers::Fetch {
        crate::providers::Fetch::StandAside
    }
}

/// Ask a cancelled video generation's vendor to stop working on it, rebuilt
/// from its row as the poller rebuilds it, on the key of the vendor account
/// the job ran on (`resolve_job_credential`). `None` when the vendor could
/// not be asked.
async fn cancel_video_at_vendor(state: Arc<AppState>, gen: crate::types::Generation) -> Option<(CancelOutcome, Made)> {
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
) -> Option<(CancelOutcome, Made)> {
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
            let Some(provider) = state.router.registry.video_provider_for_job(&gen.provider, creds).await else {
                tracing::warn!(generation_id = %gen.id, provider = %gen.provider, "video cancel: provider not configured, the vendor job is left running");
                return None;
            };
            (crate::providers::VideoGenerationHandle { provider_job_id, provider: gen.provider.clone(), model: gen.vendor_model().to_string() }, provider)
        }
    };
    let look = async {
        let poll = provider.poll_status_gated(&handle, &NobodyTakesIt).await?;
        Ok(poll.error.filter(|_| poll.status == GenerationStatus::Failed))
    };
    match JobKey::of_row(&gen).scope(stopped(provider.cancel(&handle), look)).await {
        Ok((outcome, made)) => {
            tracing::info!(generation_id = %gen.id, ?outcome, ?made, "video cancel: vendor answered");
            Some((outcome, made))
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
) -> Option<(CancelOutcome, Made)> {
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
) -> Option<(CancelOutcome, Made)> {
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
            let Some(provider) = state.router.registry.model3d_provider_for_job(&gen.provider, creds).await else {
                tracing::warn!(generation_id = %gen.id, provider = %gen.provider, "3d cancel: provider not configured, the vendor job is left running");
                return None;
            };
            let handle = crate::providers::Model3dGenerationHandle {
                provider_job_id,
                provider: gen.provider.clone(),
                model: gen.vendor_model().to_string(),
                stage_context: gen.metadata.as_ref().and_then(|m| m.get("stage_context").cloned()),
            };
            (handle, provider)
        }
    };
    let look = async {
        let poll = provider.poll_status_gated(&handle, &NobodyTakesIt).await?;
        Ok(poll.error.filter(|_| poll.status == GenerationStatus::Failed))
    };
    match JobKey::of_row(&gen).scope(stopped(provider.cancel(&handle), look)).await {
        Ok((outcome, made)) => {
            tracing::info!(generation_id = %gen.id, ?outcome, ?made, "3d cancel: vendor answered");
            Some((outcome, made))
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
///
/// Those that an app's delete `cancelled`, by their ids, still count against what
/// the gateway's operator lets the app's org use, as any cancelled job does
/// unless its vendor says that it made nothing.
pub(crate) async fn stop_jobs_left_running(state: &Arc<AppState>, jobs: JobsLeftRunning, cancelled: &[String]) {
    let mut videos = Vec::new();
    let mut meshes = Vec::new();
    for (gen, creds) in jobs.0 {
        let counts = cancelled.contains(&gen.id).then(|| Counts { id: gen.id.clone(), billed_to: gen.metadata.clone(), usd: gen.cost_usd.max(0.0) });
        match gen.media_type.as_str() {
            "video" => videos.push((state.router.take_video_job(&gen.id).await, gen, creds, counts)),
            "model3d" => meshes.push((state.router.forget_model3d_job(&gen.id).await, gen, creds, counts)),
            // Nobody asks the vendor of an image to stop.
            _ => settle(state, counts, None).await,
        }
    }
    if videos.is_empty() && meshes.is_empty() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        for (tracked, gen, creds, counts) in videos {
            settle(&state, counts, cancel_video_on(state.clone(), gen, tracked, creds).await).await;
        }
        for (tracked, gen, creds, counts) in meshes {
            settle(&state, counts, cancel_model3d_on(state.clone(), gen, tracked, creds).await).await;
        }
    });

    /// A job whose price still counts: the row that says so is gone.
    struct Counts {
        id: String,
        billed_to: Option<serde_json::Value>,
        usd: f64,
    }

    async fn settle(state: &AppState, counts: Option<Counts>, outcome: Option<(CancelOutcome, Made)>) {
        if let Some(Counts { id, billed_to, usd }) = counts {
            counts_unless_nothing_was_made(&*state.db, &id, billed_to.as_ref(), usd, outcome).await;
        }
    }
}

#[cfg(test)]
mod model3d_vendor_cancel_tests {
    //! A cancelled 3D generation is stopped at the vendor, not only relabelled
    //! here: a queued fal job nobody cancels still runs, and bills.
    use super::*;
    use crate::db::testing::TestStore;
    use crate::providers::{KeyCheck, Model3dExtras, Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, ProviderInstanceConfig};
    use std::sync::Mutex;

    /// Records every handle it is asked to cancel.
    #[derive(Default)]
    struct RecordingProvider {
        cancelled: Mutex<Vec<Model3dGenerationHandle>>,
    }

    #[async_trait::async_trait]
    impl Model3dProvider for RecordingProvider {
        fn name(&self) -> &str {
            "mock"
        }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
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
        async fn check_key(&self) -> KeyCheck {
            KeyCheck::accepted("ok")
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
        ));
        Arc::new(AppState {
            router,
            db,
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::shipped()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new()),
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
        let handle =
            Model3dGenerationHandle { provider_job_id: "vendor-job-9".into(), provider: "mock".into(), model: "mock/mesh-3d".into(), stage_context: None };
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
        fn name(&self) -> &str {
            "mock"
        }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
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
        async fn check_key(&self) -> KeyCheck {
            KeyCheck::accepted("ok")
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

    /// Its cancel finds the job over, and its poll hands over the clip itself, so
    /// it asks first who takes that.
    #[derive(Default)]
    struct OverAtItsVendor {
        told: Mutex<Vec<crate::providers::Fetch>>,
    }

    #[async_trait::async_trait]
    impl crate::providers::VideoProvider for OverAtItsVendor {
        fn name(&self) -> &str {
            "mock"
        }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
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
            unreachable!("it would download the clip")
        }
        async fn poll_status_gated(
            &self,
            _h: &crate::providers::VideoGenerationHandle,
            gate: &dyn crate::providers::FetchGate,
        ) -> Result<crate::providers::VideoGenerationPollResult, ProviderError> {
            let told = gate.ask().await;
            self.told.lock().unwrap().push(told);
            Ok(crate::providers::video::standing_aside())
        }
        async fn check_key(&self) -> KeyCheck {
            KeyCheck::accepted("ok")
        }
        async fn cancel(&self, _handle: &crate::providers::VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
            Ok(CancelOutcome::AlreadyFinished)
        }
    }

    /// A job that was over when its cancel came is looked at once, to hear what
    /// it cost. The clip of one that is done may be 2 GB, and nobody takes it, so
    /// the adapter is told to leave it.
    #[tokio::test]
    async fn the_look_after_a_cancel_downloads_nothing() {
        let vendor = Arc::new(OverAtItsVendor::default());
        let state = state_with(Arc::new(RecordingProvider::default())).await;
        let handle = crate::providers::VideoGenerationHandle { provider_job_id: "job".into(), provider: "mock".into(), model: "mock/video-gen".into() };
        let answer = cancel_video_on(state, row_on("video", "platform"), Some((handle, vendor.clone())), crate::proxy::poller::JobCredential::Platform).await;
        assert_eq!(answer, Some((CancelOutcome::AlreadyFinished, Made::Maybe)), "it is done, and billed");
        assert_eq!(*vendor.told.lock().unwrap(), [crate::providers::Fetch::StandAside]);
    }

    /// A vendor that takes a cancel and never answers it.
    #[derive(Default)]
    struct SilentVendor {
        asked: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl crate::providers::VideoProvider for SilentVendor {
        fn name(&self) -> &str {
            "mock"
        }
        fn configure(&mut self, _config: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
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
        async fn check_key(&self) -> KeyCheck {
            KeyCheck::accepted("ok")
        }
        async fn cancel(&self, _handle: &crate::providers::VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::future::pending().await
        }
    }

    /// A client that hangs up while litegen waits for the vendor's
    /// answer still gets its money back. The refund came after that wait, in
    /// the request's own future, which the server drops with the connection:
    /// the row read `cancelled`, and the key stayed charged for good.
    #[tokio::test]
    async fn a_cancel_whose_client_leaves_is_refunded_all_the_same() {
        let vendor = Arc::new(SilentVendor::default());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        registry.register_mock_video(vendor.clone()).await;
        let state = state_on(registry, None).await;
        let key = state.db.create_api_key("left", "left-hash", "lg-x", Some(5.0), None, "generate", None).await.unwrap();
        state.db.atomic_charge_tokens(&key.id, 0.5).await.unwrap();
        state.db.log_request("litegen-vid-left", "mock/video-gen", "mock", "pending", "video", 0.5, 5, None, None, None, None).await.unwrap();
        state.db.insert_generation("litegen-vid-left", Some(&key.id), "mock/video-gen", "mock", "video", Some("job"), 0.5, None, None).await.unwrap();

        // The master key's context, in single-tenant mode.
        let ctx = KeyContext {
            key_id: None,
            scopes: vec![crate::api::middleware::Scope::Generate],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: vec![],
            session_id: None,
            org_id: Some(crate::api::middleware::DEFAULT_ORG_ID.into()),
            app_id: Some(crate::api::middleware::DEFAULT_APP_ID.into()),
            oauth_grant_id: None,
            owner: None,
        };
        let body = ApiJson(CancelGenerationBody { status: "cancelled".into() });
        let call = cancel_generation(State(state.clone()), Extension(ctx), ApiPath("litegen-vid-left".into()), body);
        // The connection closes once the vendor has been asked.
        tokio::select! {
            _ = call => panic!("the vendor never answers, so the call was still waiting"),
            _ = async { while vendor.asked.load(std::sync::atomic::Ordering::SeqCst) == 0 { tokio::time::sleep(std::time::Duration::from_millis(5)).await } } => {}
        }
        let row = state.db.get_generation("litegen-vid-left").await.unwrap().unwrap();
        assert_eq!(row.status, GenerationStatus::Cancelled);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let used = async || state.db.get_api_key(&key.id).await.unwrap().unwrap().tokens_used;
        while used().await != 0.0 && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(used().await, 0.0, "the key stays charged for a cancelled job");
        assert_eq!(state.db.get_generation("litegen-vid-left").await.unwrap().unwrap().cost_usd, 0.0);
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
