use super::*;

impl ProxyRouter {
    // ─── Video Generation ───────────────────────────────────────────────

    /// Start a video generation through the proxy.
    /// If a model route is configured, dispatches through route strategy.
    /// Otherwise falls back to single-provider direct dispatch using schema.provider.
    #[tracing::instrument(
        // `app_creds` carries decrypted BYO provider secrets — see the note on
        // `generate_model3d`; an instrumented argument becomes a span attribute.
        skip(self, schema, base, extras, materialized, app_creds),
        fields(model = %schema.id, provider = %schema.provider)
    )]
    pub async fn generate_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        app_creds: OrgCredentials,
    ) -> Result<VideoGenerationResponse, ProxyError> {
        // Find route or use direct dispatch
        let (provider_name, handle, provider) = if let Some(route) = self.find_model_route(&schema.id) {
            self.execute_route_video(schema, base, extras, materialized, &route, app_creds).await?
        } else {
            // Direct dispatch
            let provider = self.registry
                .video_provider_for_request(&schema.provider, app_creds.get(&schema.provider))
                .await
                .ok_or_else(|| ProxyError::not_configured(&schema.provider))?;

            let max_retries = self.settings().retries.max_retries;
            let mut last_error: Option<ProviderError> = None;
            let mut handle: Option<VideoGenerationHandle> = None;

            for attempt in 0..=max_retries {
                if attempt > 0 {
                    info!(
                        provider = %schema.provider,
                        attempt = attempt,
                        "Retrying video generation"
                    );
                }
                let attempt_start = Instant::now();
                match tokio::time::timeout(
                    self.settings().vendor_timeout,
                    provider.generate(schema, base, extras, materialized),
                ).await {
                    Ok(Ok(h)) => {
                        self.record_latency(&schema.provider, attempt_start.elapsed().as_millis() as u64).await;
                        handle = Some(h);
                        break;
                    }
                    // A submit that timed out may have been accepted: a second
                    // one would queue (and bill) a job nothing tracks.
                    Ok(Err(ProviderError::Timeout { .. })) | Err(_) => {
                        return Err(ProxyError::VendorTimeout {
                            model: schema.id.clone(),
                            provider: schema.provider.clone(),
                            vendor_job_id: None,
                        });
                    }
                    Ok(Err(e)) => {
                        let again = self.wait_to_retry(attempt, max_retries, &e, false).await;
                        last_error = Some(e);
                        if !again { break; }
                    }
                }
            }

            let h = handle.ok_or_else(|| failure(&schema.id, &schema.provider, last_error, None))?;
            (schema.provider.clone(), h, provider)
        };

        // Build cost from schema pricing. This path submits exactly one
        // provider job and returns exactly one video (a single video_url), so
        // billing must reflect the one video delivered — NOT the requested `n`,
        // which is meaningless for video and unbounded on the wire. (Same
        // reasoning as the image path above, which bills per delivered image.)
        let produced = 1.0;
        let base_cost = unit_price(schema, base, extras) * produced;
        let (_, total) = apply_markup(base_cost, self.cost_markup_percent());
        let usage_info = Some(UsageInfo {
            cost_usd: total,
            tokens: crate::providers::usd_to_tokens(total, USD_PER_TOKEN),
            cost_source: CostSource::Estimated,
        });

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
            jobs.insert(
                local_id.clone(),
                VideoJob { handle, usage: usage_info.clone(), provider, submitted: tokio::time::Instant::now() },
            );
        }

        Ok(VideoGenerationResponse {
            video_url_expires_at: None,
            id: local_id,
            status: GenerationStatus::Pending,
            model: schema.id.clone(),
            provider: provider_name,
            video_url: None,
            progress: 0,
            error: None,
            usage: usage_info,
            created: chrono::Utc::now().timestamp(),
            media: None,
            segments: None,
            metadata: None,
        })
    }

    /// Look up an in-flight video generation by local ID and poll its provider.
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
        self.get_video_status_claimed(id, app_store, app_prefix, keep, db).await.map(|(resp, assets, _claim)| (resp, assets))
    }

    /// [`get_video_status`](Self::get_video_status), also handing back the
    /// claim when this call kept the finished video. The caller holds it until
    /// it has written the outcome to the row, so no other observer keeps the
    /// video again in between. Without the claim, a finished video is
    /// reported still processing and nothing is downloaded or kept. The poll
    /// runs in a span named `get_video_status` with the job's `id`, as the
    /// handler's polls did before the claim was handed back.
    #[allow(clippy::type_complexity)]
    #[tracing::instrument(name = "get_video_status", skip(self, app_store, db), fields(id = %id))]
    pub async fn get_video_status_claimed(
        &self,
        id: &str,
        app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
        app_prefix: Option<&str>,
        keep: bool,
        db: &Arc<dyn crate::db::DatabaseStore>,
    ) -> Result<(VideoGenerationResponse, Option<serde_json::Value>, Option<crate::proxy::delivery_lease::DeliveryClaim>), ProxyError> {
        let job = {
            let jobs = self.video_jobs.read().await;
            jobs.get(id).cloned()
        };
        let VideoJob { handle, usage, provider, .. } =
            job.ok_or_else(|| ProxyError::NotFound(format!("video job '{}' not found", id)))?;

        let (mut poll, claim) = poll_video_claimed(&provider, &handle, keep, db, id, crate::proxy::delivery_lease::Observer::Client, None)
            .await
            .map_err(|e| ProxyError::ProviderError {
                provider: handle.provider.clone(),
                error: e.to_string(),
                retryable: e.is_retryable(),
            })?;

        let (video_url, assets) = if poll.status == GenerationStatus::Completed {
            // The bytes move on: no copy of a video that may be 1 GiB.
            let data = poll.video_data.take();
            let keeping = rehost_video(
                app_store.as_ref().unwrap_or(&self.model3d_store),
                app_prefix,
                id,
                data,
                poll.video_url.as_deref(),
                poll.content_type.as_deref(),
                keep,
                !self.config.storage_access.unchecked_vendor_hosts,
            );
            let stored = match claim.as_ref() {
                Some(claim) => claim.renewing_while(keeping).await,
                None => keeping.await,
            };
            match stored {
                Ok(stored) => (Some(stored.url), Some(serde_json::json!({ "assets": [stored.asset] }))),
                // Nothing to keep: the generation has failed, decided now.
                Err(RehostError::Permanent(why)) => {
                    poll.status = GenerationStatus::Failed;
                    poll.error = Some(format!("the video finished but could not be kept: {why}"));
                    (None, None)
                }
                Err(RehostError::Transient(why)) => {
                    return Err(ProxyError::ProviderError {
                        provider: handle.provider.clone(),
                        error: format!("the video finished but could not be kept yet: {why}"),
                        retryable: true,
                    });
                }
            }
        } else {
            (poll.video_url.clone(), None)
        };
        let media = assets.as_ref().and_then(crate::types::VideoMedia::from_assets);

        if matches!(
            poll.status,
            GenerationStatus::Completed | GenerationStatus::Failed | GenerationStatus::Cancelled
        ) {
            self.video_jobs.write().await.remove(id);
        }

        Ok((
            VideoGenerationResponse {
                video_url_expires_at: None,
                id: id.to_string(),
                status: poll.status,
                model: handle.model.clone(),
                provider: handle.provider.clone(),
                video_url,
                progress: poll.progress,
                error: poll.error,
                // The triple quoted at submit, not `None`: the consumer's cost path
                // reads `usage` off the poll response it actually waits for.
                usage,
                created: chrono::Utc::now().timestamp(),
                media,
                segments: None,
                metadata: None,
            },
            assets,
            claim,
        ))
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

    /// Dispatch a video request through a configured model route.
    async fn execute_route_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        route: &ModelRoute,
        app_creds: OrgCredentials,
    ) -> Result<SubmittedVideo, ProxyError> {
        match route.strategy {
            RoutingStrategy::Fallback => {
                self.fallback_video(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
            RoutingStrategy::WeightedRoundRobin => {
                self.weighted_video(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
            RoutingStrategy::LowestCost => {
                self.lowest_cost_video(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
            RoutingStrategy::LowestLatency => {
                self.lowest_latency_video(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
        }
    }

    /// Try video deployments in order, falling back on retryable errors.
    async fn fallback_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<SubmittedVideo, ProxyError> {
        let mut attempts = Attempts::default();

        for deployment in deployments {
            // ── Circuit breaker: skip provider if breaker is open ──
            if let Some(left) = self.circuit_breaker.open_remaining(&deployment.provider).await {
                warn!(
                    provider = %deployment.provider,
                    "Circuit breaker open — skipping video deployment"
                );
                attempts.skipped_open(&deployment.provider, left);
                continue;
            }

            // This deployment's own provider's credential only (BYO-ROUTE),
            // and the breaker judged by it (E9): see `fallback_image`.
            let creds = app_creds.get(&deployment.provider);
            let platform_credential = creds.is_none();
            let provider = match self.registry.video_provider_for_request(&deployment.provider, creds).await {
                Some(p) => p,
                None => {
                    warn!(provider = %deployment.provider, "Video provider not configured, skipping deployment");
                    attempts.skipped_unconfigured(&deployment.provider);
                    continue;
                }
            };

            for attempt in 0..=deployment.max_retries {
                if attempt > 0 {
                    info!(
                        provider = %deployment.provider,
                        attempt = attempt,
                        "Retrying video generation"
                    );
                }
                let attempt_start = Instant::now();
                match tokio::time::timeout(
                    std::time::Duration::from_secs(deployment.timeout_seconds),
                    provider.generate(schema, base, extras, materialized),
                ).await {
                    Ok(Ok(handle)) => {
                        self.record_latency(&deployment.provider, attempt_start.elapsed().as_millis() as u64).await;
                        self.circuit_breaker.record_success(&deployment.provider).await;
                        return Ok((deployment.provider.clone(), handle, provider));
                    }
                    // A submit that timed out may have been accepted: neither
                    // this deployment nor the next is sent it again.
                    Ok(Err(ProviderError::Timeout { .. })) | Err(_) => {
                        self.circuit_breaker.record_failure(&deployment.provider).await;
                        return Err(ProxyError::VendorTimeout {
                            model: schema.id.clone(),
                            provider: deployment.provider.clone(),
                            vendor_job_id: None,
                        });
                    }
                    Ok(Err(e)) => {
                        warn!(
                            provider = %deployment.provider,
                            error = %e,
                            "Video provider error"
                        );
                        if e.says_the_deployment_is_unhealthy(platform_credential) {
                            self.circuit_breaker.record_failure(&deployment.provider).await;
                        }
                        let again = self.wait_to_retry(attempt, deployment.max_retries, &e, false).await;
                        attempts.failed(&deployment.provider, e);
                        if !again {
                            break;
                        }
                    }
                }
            }
        }

        Err(attempts.into_error(&schema.id))
    }

    /// Weighted round-robin for video deployments.
    async fn weighted_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<SubmittedVideo, ProxyError> {
        if deployments.is_empty() {
            return Err(ProxyError::NoDeployments { model: schema.id.clone() });
        }

        let mut schedule: Vec<usize> = Vec::new();
        for (i, d) in deployments.iter().enumerate() {
            for _ in 0..d.weight.max(1) {
                schedule.push(i);
            }
        }

        let slot = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            base.prompt.hash(&mut hasher);
            schema.id.hash(&mut hasher);
            hasher.finish() as usize
        };
        let primary_idx = schedule[slot % schedule.len()];

        let mut ordered: Vec<&Deployment> = Vec::with_capacity(deployments.len());
        ordered.push(&deployments[primary_idx]);
        for (i, d) in deployments.iter().enumerate() {
            if i != primary_idx {
                ordered.push(d);
            }
        }
        let ordered_owned: Vec<Deployment> = ordered.into_iter().cloned().collect();
        self.fallback_video(schema, base, extras, materialized, &ordered_owned, app_creds).await
    }

    /// Sort video deployments by estimated cost (ascending) then fall back in that order.
    async fn lowest_cost_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<SubmittedVideo, ProxyError> {
        let dummy_req = VideoGenerationRequest {
            base: base.clone(),
            duration_seconds: Some(extras.duration_seconds),
            aspect_ratio: extras.aspect_ratio.clone(),
            resolution: extras.resolution.clone(),
            fps: extras.fps,
            camera: None, audio: None, r#loop: None,
            source_video: None, direction: None, time_range: None, replace: None,
        };
        let mut cost_sorted: Vec<(f64, &Deployment)> = Vec::new();
        for d in deployments {
            let cost = if let Some(p) = self.registry.video_provider_for_request(&d.provider, app_creds.get(&d.provider)).await {
                p.estimate_cost(schema, &dummy_req)
                    .await
                    .map(|c| c.total_cost_usd)
                    .unwrap_or(f64::MAX)
            } else {
                f64::MAX
            };
            cost_sorted.push((cost, d));
        }
        cost_sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let sorted: Vec<Deployment> = cost_sorted.into_iter().map(|(_, d)| d.clone()).collect();
        self.fallback_video(schema, base, extras, materialized, &sorted, app_creds).await
    }

    /// Sort video deployments by average measured latency (ascending), fall back in that order.
    async fn lowest_latency_video(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<SubmittedVideo, ProxyError> {
        let mut lat_sorted: Vec<(u64, &Deployment)> = Vec::new();
        for d in deployments {
            let avg = self.avg_latency(&d.provider).await;
            lat_sorted.push((avg, d));
        }
        lat_sorted.sort_by_key(|(avg, _)| *avg);
        let sorted: Vec<Deployment> = lat_sorted.into_iter().map(|(_, d)| d.clone()).collect();
        self.fallback_video(schema, base, extras, materialized, &sorted, app_creds).await
    }

    /// Estimate cost for a video generation request, through the adapter
    /// [`Self::estimate_image_cost`] would pick, priced by the `extras` the
    /// generation would be charged by.
    pub async fn estimate_video_cost(
        &self,
        schema: &ModelSchema,
        request: &VideoGenerationRequest,
        extras: &VideoExtras,
        org: &OrgCredentials,
    ) -> Result<CostEstimate, ProxyError> {
        let mut quoting = None;
        for name in self.quoting_providers(schema) {
            if let Some(p) = self.registry.video_provider_for_request(&name, org.get(&name)).await {
                quoting = Some((name, p));
                break;
            }
        }
        let (name, provider) = quoting.ok_or_else(|| ProxyError::not_configured(&schema.provider))?;

        let mut est = provider
            .estimate_cost(schema, request)
            .await
            .map_err(|e| ProxyError::ProviderError {
                provider: name,
                error: e.to_string(),
                retryable: false,
            })?;

        price_estimate(&mut est, schema, &request.base, extras, self.cost_markup_percent());
        Ok(est)
    }

    /// Whether every vendor a video request for `schema` may reach hands out
    /// a link to the finished video (`VideoProvider::hands_out_links`), which
    /// keeping nothing needs: with a model route in effect, each of its
    /// deployments that can be served, each with the org's credential for its
    /// own provider or the gateway's (FU-ROUTE); otherwise the model's own
    /// provider. One that can't be served takes no job, so it isn't asked.
    pub async fn video_hands_out_links(&self, schema: &ModelSchema, org: &OrgCredentials) -> bool {
        let reached = self.dispatch_route(schema).unwrap_or_else(|| vec![schema.provider.clone()]);
        for name in reached {
            if let Some(p) = self.registry.video_provider_for_request(&name, org.get(&name)).await {
                if !p.hands_out_links(schema) {
                    return false;
                }
            }
        }
        true
    }

    /// The adapters' own refusals (`VideoProvider::preflight`) of a video
    /// request for `schema` whose images have `roles`, asked before anything
    /// is quoted or reserved: the model's own adapter, or with a model route
    /// in effect each of its deployments'. Refused only when every one would
    /// refuse it, in the first one's words, since a route sends a refused
    /// request on to its next deployment. An adapter the gateway holds no
    /// instance of (an org's own credential serves it) is asked unconfigured:
    /// a preflight reads only the request.
    pub async fn video_preflight(&self, schema: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let reached = self.dispatch_route(schema).unwrap_or_else(|| vec![schema.provider.clone()]);
        let mut refusal = None;
        for name in reached {
            let answer = match self.registry.video_provider_for(&name).await {
                Some(p) => p.preflight(schema, base, extras, roles),
                None => match crate::proxy::registry::build_video_provider(&name, &Default::default()) {
                    Some(p) => p.preflight(schema, base, extras, roles),
                    None => Ok(()),
                },
            };
            match answer {
                Ok(()) => return Ok(()),
                Err(e) => {
                    refusal.get_or_insert(e);
                }
            }
        }
        refusal.map_or(Ok(()), Err)
    }
}
