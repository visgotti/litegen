use super::dispatch::VendorCall;
use super::plan::{MakeReady, Plan, Reading};
use super::*;
use crate::api::middleware::validator::video_extras;
use crate::providers::{Failure, Made, VideoProvider};
use crate::proxy::delivery_lease::{in_time, Delivery, DeliveryClaim, Observer};

/// A video request on its way to a vendor, as the row that was asked for reads
/// it.
pub struct VideoCall<'a> {
    pub schema: &'a ModelSchema,
    pub base: &'a BaseGenerationRequest,
    pub extras: &'a VideoExtras,
    pub materialized: &'a MaterializedRequest,
    pub plan: &'a Plan<VideoGenerationRequest>,
    /// For a deployment that runs a row of its own.
    pub ready: &'a dyn MakeReady<VideoGenerationRequest, ReadyVideo>,
}

/// What a video adapter is handed of a request, beside its row.
pub struct ReadyVideo {
    pub extras: VideoExtras,
    pub materialized: MaterializedRequest,
}

/// What one poll of a video job found ([`ProxyRouter::get_video_status_claimed`]).
pub struct PolledVideo {
    pub resp: VideoGenerationResponse,
    /// What the generation's row records of the video kept (`metadata.assets`).
    pub assets: Option<serde_json::Value>,
    /// This poll's claim on the delivery, when it kept the video.
    pub claim: Option<DeliveryClaim>,
    /// Why there is none, for a job that ended without one: what `resp.error`
    /// says, and whose word that is.
    pub failure: Option<Failure>,
}

/// The roles of the images `request` sends.
fn sent_roles(request: &VideoGenerationRequest) -> Vec<&str> {
    request.base.reference_images.iter().filter_map(|r| r.role.as_deref()).collect()
}

#[async_trait::async_trait]
impl VendorCall for VideoCall<'_> {
    const MAKES: &'static str = "video";
    type Adapter = dyn VideoProvider;
    type Request = VideoGenerationRequest;
    type Ready = ReadyVideo;
    type Answer = VideoGenerationHandle;

    async fn adapter(registry: &ProviderRegistry, provider: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn VideoProvider>> {
        registry.video_provider_for_request(provider, creds).await
    }

    fn settings_fault(adapter: &dyn VideoProvider) -> Option<String> {
        adapter.settings_fault()
    }

    async fn preflight(registry: &ProviderRegistry, provider: &str, row: &ModelSchema, request: &VideoGenerationRequest) -> Result<(), ProviderError> {
        let roles = sent_roles(request);
        let extras = video_extras(row, request, None);
        match registry.video_provider_for(provider).await {
            Some(p) => p.preflight(row, &request.base, &extras, &roles),
            None => {
                crate::proxy::registry::build_video_provider(provider, &Default::default()).map_or(Ok(()), |p| p.preflight(row, &request.base, &extras, &roles))
            }
        }
    }

    fn refusal(&self, adapter: &dyn VideoProvider, own: Option<&Reading<VideoGenerationRequest>>) -> Result<(), ProviderError> {
        match own {
            None => adapter.preflight(self.schema, self.base, self.extras, &self.materialized.roles()),
            Some(Reading { schema, request, .. }) => adapter.preflight(schema, &request.base, &video_extras(schema, request, None), &sent_roles(request)),
        }
    }

    async fn make_ready(&self, reading: &Reading<VideoGenerationRequest>) -> Result<ReadyVideo, NotReady> {
        self.ready.make_ready(reading).await
    }

    async fn send(
        &self,
        adapter: &dyn VideoProvider,
        own: Option<&(&Reading<VideoGenerationRequest>, ReadyVideo)>,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        match own {
            None => adapter.generate(self.schema, self.base, self.extras, self.materialized).await,
            Some((reading, ready)) => adapter.generate(&reading.schema, &reading.request.base, &ready.extras, &ready.materialized).await,
        }
    }
}

impl ProxyRouter {
    // ─── Video Generation ───────────────────────────────────────────────

    /// Submit a video generation, and keep the job in memory for its polls.
    /// One request makes one video (its single `video_url`), so it is billed
    /// for one.
    #[tracing::instrument(
        // `creds` carries decrypted BYO provider secrets — see the note on
        // `generate_model3d_keeping`; an instrumented argument becomes a span attribute.
        name = "generate_video",
        skip(self, call, creds),
        fields(model = %call.schema.id, provider = %call.schema.provider)
    )]
    pub async fn submit_video(&self, call: VideoCall<'_>, creds: &OrgCredentials) -> Result<VideoGenerationResponse, ProxyError> {
        let VideoCall { schema, plan, .. } = call;
        let served = self.dispatch(&call, schema, plan, creds).await?;
        let usage = Some(self.usage(plan.chosen_usd()));

        let local_id = format!("litegen-vid-{}", uuid::Uuid::new_v4());
        {
            let mut jobs = self.video_jobs.write().await;
            // As for 3D jobs: a client's GET on this replica, a cancel, or
            // this replica's poller ending the job lets it go; one ended
            // elsewhere (another replica, a webhook-only caller's job polled
            // by another replica's poller) would stay here, provider instance
            // and all, until a restart. Past the reap age no observer needs it.
            let max_age = std::time::Duration::from_secs(JOB_MAX_AGE_SECS as u64);
            jobs.retain(|_, j| j.submitted.elapsed() < max_age);
            let job = VideoJob {
                handle: served.answer,
                model: schema.id.clone(),
                usage: usage.clone(),
                provider: served.adapter,
                key: served.key,
                submitted: tokio::time::Instant::now(),
            };
            jobs.insert(local_id.clone(), job);
        }

        Ok(VideoGenerationResponse {
            video_url_expires_at: None,
            id: local_id,
            status: GenerationStatus::Pending,
            model: schema.id.clone(),
            provider: served.deployment.provider.clone(),
            video_url: None,
            progress: 0,
            error: None,
            usage,
            created: chrono::Utc::now().timestamp(),
            media: None,
            segments: None,
            files_kept_until: None,
            files_deleted_at: None,
            metadata: None,
        })
    }

    /// Test only: [`Self::submit_video`] over a route whose deployments all run
    /// the row asked for.
    #[cfg(test)]
    pub(crate) async fn generate_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        creds: OrgCredentials,
    ) -> Result<VideoGenerationResponse, ProxyError> {
        let plan = self.plan(schema, unit_price(schema, base, extras), |_| None).await;
        self.submit_video(VideoCall { schema, base, extras, materialized, plan: &plan, ready: &super::image::NoRowsOfTheirOwn }, &creds).await
    }

    /// Poll an in-flight video by local id. A finished video is re-hosted in
    /// the same call (`rehost_video`), into the app's own bucket when it has
    /// one, so the answer names litegen's copy; the second value is what its
    /// generation row records (`metadata.assets`). Until the copy is stored the
    /// job stays tracked and the call answers a retryable error.
    pub async fn get_video_status(
        &self,
        id: &str,
        app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
        app_prefix: Option<&str>,
        keep: bool,
        db: &Arc<dyn crate::db::DatabaseStore>,
    ) -> Result<(VideoGenerationResponse, Option<serde_json::Value>), ProxyError> {
        // Nothing here writes the outcome, so the claim goes at once.
        let job = Delivery { db, id, org_id: None };
        self.get_video_status_claimed(job, app_store, app_prefix, keep).await.map(|polled| (polled.resp, polled.assets))
    }

    /// [`get_video_status`](Self::get_video_status), also handing back the
    /// claim when this call kept the finished video. The caller holds it until
    /// it has written the outcome to the row, so no other observer keeps the
    /// video again in between. Without the claim, a finished video is
    /// reported still processing and nothing is downloaded or kept. The poll
    /// runs in a span named `get_video_status` with the job's `id`, as the
    /// handler's polls did before the claim was handed back.
    #[tracing::instrument(name = "get_video_status", skip(self, job, app_store), fields(id = %job.id))]
    pub async fn get_video_status_claimed(
        &self,
        job: Delivery<'_>,
        app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
        app_prefix: Option<&str>,
        keep: bool,
    ) -> Result<PolledVideo, ProxyError> {
        let id = job.id;
        let tracked = self.video_jobs.read().await.get(id).cloned();
        let VideoJob { handle, model, usage, provider, key, .. } = tracked.ok_or_else(|| ProxyError::NotFound(format!("video job '{}' not found", id)))?;

        let asking = crate::proxy::poller::Asking::by_client();
        let ClaimedPoll { mut poll, claim, .. } =
            key.scope(poll_video_claimed(&provider, &handle, keep, job, Observer::CLIENT, &asking)).await.map_err(|(e, _claim)| ProxyError::ProviderError {
                provider: handle.provider.clone(),
                error: e.to_string(),
                retryable: e.is_retryable(),
                made: Made::Maybe,
            })?;

        let (video_url, assets) = if poll.status == GenerationStatus::Completed {
            // The clip moves on, wherever its adapter put it.
            let data = poll.video_data.take();
            let names = self.file_names(id, crate::store::VIDEO_PATH_PREFIX, app_prefix);
            let keeping = rehost_video(
                app_store.as_ref().unwrap_or(&self.model3d_store),
                &names,
                data,
                poll.video_url.as_deref(),
                poll.content_type.as_deref(),
                keep,
                !self.config.storage_access.unchecked_vendor_hosts,
            );
            match in_time(claim.as_ref(), keeping).await.unwrap_or_else(|late| Err(late.into())) {
                Ok(stored) => (Some(stored.url), Some(serde_json::json!({ "assets": [stored.asset] }))),
                // Nothing to keep: the generation has failed, decided now.
                Err(RehostError::Permanent(why)) => {
                    poll.status = GenerationStatus::Failed;
                    poll.error = Some(format!("the video finished but could not be kept: {why}").into());
                    (None, None)
                }
                Err(RehostError::Transient(why)) => {
                    return Err(ProxyError::ProviderError {
                        provider: handle.provider.clone(),
                        error: format!("the video finished but could not be kept yet: {why}"),
                        retryable: true,
                        made: Made::Maybe,
                    });
                }
            }
        } else {
            (poll.video_url.clone(), None)
        };
        let media = assets.as_ref().and_then(crate::types::VideoMedia::from_assets);

        if matches!(poll.status, GenerationStatus::Completed | GenerationStatus::Failed | GenerationStatus::Cancelled) {
            self.video_jobs.write().await.remove(id);
        }

        Ok(PolledVideo {
            resp: VideoGenerationResponse {
                video_url_expires_at: None,
                id: id.to_string(),
                status: poll.status,
                model,
                provider: handle.provider.clone(),
                video_url,
                progress: poll.progress,
                error: poll.error.clone().map(String::from),
                // The triple quoted at submit, not `None`: the consumer's cost path
                // reads `usage` off the poll response it actually waits for.
                usage,
                created: chrono::Utc::now().timestamp(),
                media,
                segments: None,
                files_kept_until: None,
                files_deleted_at: None,
                metadata: None,
            },
            assets,
            claim,
            failure: poll.error,
        })
    }

    /// Video's counterpart to [`forget_model3d_job`](Self::forget_model3d_job).
    pub async fn forget_video_job(&self, id: &str) -> bool {
        self.video_jobs.write().await.remove(id).is_some()
    }

    /// [`forget_video_job`](Self::forget_video_job), handing back the job's
    /// handle and the instance that submitted it, as `forget_model3d_job`
    /// does: a deleted org's job is stopped through it (SEC-INMEM).
    pub async fn take_video_job(&self, id: &str) -> Option<(VideoGenerationHandle, Arc<dyn crate::providers::VideoProvider>)> {
        self.video_jobs.write().await.remove(id).map(|j| (j.handle, j.provider))
    }

    /// What a video request costs ([`Self::quote`]).
    pub async fn quote_video(
        &self,
        schema: &ModelSchema,
        request: &VideoGenerationRequest,
        plan: &Plan<VideoGenerationRequest>,
        creds: &OrgCredentials,
    ) -> Result<CostEstimate, ProxyError> {
        self.quote::<VideoCall<'_>>(schema, request, plan, creds).await
    }

    /// Whether every vendor a video request for `schema` may go to hands out a
    /// link to the finished video (`VideoProvider::hands_out_links`), which
    /// keeping nothing needs: each of `plan`'s deployments, with the org's
    /// credential for its own provider or the gateway's (FU-ROUTE). One that
    /// can't be served, on a key that is closed to it say, or can't run the
    /// request, takes no job, so it isn't asked.
    pub async fn video_hands_out_links(&self, schema: &ModelSchema, plan: &Plan<VideoGenerationRequest>, creds: &OrgCredentials) -> bool {
        for d in &plan.deployments {
            let Some(row) = d.runs(schema).filter(|_| !creds.closed_to(&d.provider)) else { continue };
            if let Ok(p) = self.adapter_on::<VideoCall<'_>>(&d.provider, row, creds.get(&d.provider)).await {
                if !p.hands_out_links(row) {
                    return false;
                }
            }
        }
        true
    }

    /// Whether a vendor that a video request for `schema` may go to is sent its
    /// clip inside a JSON (`VideoProvider::inlines_source`).
    pub async fn video_inlines_source(&self, schema: &ModelSchema, plan: &Plan<VideoGenerationRequest>, creds: &OrgCredentials) -> bool {
        for d in &plan.deployments {
            let Some(row) = d.runs(schema).filter(|_| !creds.closed_to(&d.provider)) else { continue };
            if self.adapter_on::<VideoCall<'_>>(&d.provider, row, creds.get(&d.provider)).await.is_ok_and(|p| p.inlines_source()) {
                return true;
            }
        }
        false
    }

    /// The adapters' own refusals of a video request ([`Self::preflight`]).
    pub async fn video_preflight(
        &self,
        schema: &ModelSchema,
        request: &VideoGenerationRequest,
        plan: &Plan<VideoGenerationRequest>,
    ) -> Result<(), ProviderError> {
        self.preflight::<VideoCall<'_>>(schema, request, plan).await
    }
}
