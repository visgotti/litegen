use super::*;
use ::image;

impl ProxyRouter {
    // ─── Image Generation ───────────────────────────────────────────────

    /// Generate an image through the proxy using the typed schema + materialized refs.
    /// If a model route is configured, it dispatches through the route's strategy
    /// (fallback, weighted_round_robin, lowest_cost, lowest_latency). Otherwise,
    /// falls back to single-provider direct dispatch using schema.provider.
    #[allow(clippy::too_many_arguments)]
    pub async fn generate_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        app_creds: OrgCredentials,
        app_store: Option<Arc<dyn ImageStore>>,
        // Tenant scope for the cache key (app id, falling back to org id). The
        // cache is process-global, so this prevents cross-tenant cache hits.
        tenant: Option<&str>,
    ) -> Result<ImageGenerationResponse, ProxyError> {
        // A cached answer is served without asking about its generation, and
        // a fresh one, with no row to wait for, is kept at once.
        let (response, _, to_cache) = self
            .generate_image_cached(schema, base, extras, materialized, app_creds, app_store, tenant, CachePolicy::default(), None)
            .await?;
        if let Some(answer) = to_cache {
            self.cache_answer(answer).await;
        }
        Ok(response)
    }

    /// [`Self::generate_image`], as far as `policy` (the request's
    /// `Cache-Control`) lets the cache act, and what the cache did. A cached
    /// answer is served only when `hit_check` lets it (the image handler's:
    /// its generation still has its row and its files); one it refuses is
    /// dropped from the cache, and the vendor answers. A fresh answer the
    /// cache may keep is handed back, not stored: the caller hands it to
    /// [`Self::cache_answer`] once the generation's row exists, so a hit
    /// always has its row behind it.
    #[allow(clippy::too_many_arguments)]
    #[tracing::instrument(
        // `app_creds` carries decrypted BYO provider secrets — see the note on
        // `generate_model3d`; an instrumented argument becomes a span attribute.
        skip(self, schema, base, extras, materialized, app_creds, app_store, policy, hit_check),
        fields(model = %schema.id, provider = %schema.provider)
    )]
    pub async fn generate_image_cached(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        app_creds: OrgCredentials,
        app_store: Option<Arc<dyn ImageStore>>,
        tenant: Option<&str>,
        policy: CachePolicy,
        hit_check: Option<&dyn crate::proxy::cache::HitCheck>,
    ) -> Result<(ImageGenerationResponse, CacheOutcome, Option<AnswerToCache>), ProxyError> {
        let start = Instant::now();
        let route = self.find_model_route(&schema.id);

        // 1. Check cache: on for this model as its route says, else as the
        //    gateway's settings say (`docs/gateway-settings.md`).
        let (cache_on, _) = self.cache_for(route.as_ref());
        let mut outcome = CacheOutcome::Bypass;
        if cache_on && policy.lookup {
            if let Some(cached) = self.cache.get_servable_image(tenant, &schema.id, base, extras, materialized, hit_check).await {
                info!(model = %schema.id, "Cache hit for image generation");
                return Ok((cached, CacheOutcome::Hit, None));
            }
            outcome = CacheOutcome::Miss;
        }

        // 2. Find a route or use single-provider direct dispatch
        let (provider_name, output) = if let Some(route) = route {
            self.execute_route_image(schema, base, extras, materialized, &route, app_creds).await?
        } else {
            // Direct dispatch: use schema.provider
            let provider = self.registry
                .image_provider_for_request(&schema.provider, app_creds.get(&schema.provider))
                .await
                .ok_or_else(|| ProxyError::not_configured(&schema.provider))?;

            let max_retries = self.settings().retries.max_retries;
            let mut last_error: Option<ProviderError> = None;
            let mut output: Option<GenerationOutput> = None;

            for attempt in 0..=max_retries {
                if attempt > 0 {
                    info!(
                        provider = %schema.provider,
                        attempt = attempt,
                        "Retrying image generation"
                    );
                }
                extras.vendor_job.clear();
                let attempt_start = Instant::now();
                let limit = self.settings().vendor_timeout;
                // A caller that asked to wait less (`Prefer: wait`,
                // `respond-async`) hears back sooner; the job goes on. Only
                // when this provider can be asked about the job again, as on
                // a route (`fallback_image`): the handler checked the provider
                // it expected, and a route removed since can leave the call
                // here, on one whose job nothing could deliver later.
                let wait = crate::providers::call_wait().filter(|_| provider.resumable(schema));
                let deadline = attempt_start + wait.map_or(limit, |w| w.min(limit));
                match tokio::time::timeout(
                    limit,
                    crate::providers::with_deadline(deadline, provider.generate(schema, base, extras, materialized)),
                ).await {
                    Ok(Ok(o)) => {
                        self.record_latency(&schema.provider, attempt_start.elapsed().as_millis() as u64).await;
                        output = Some(o);
                        break;
                    }
                    Ok(Err(ProviderError::Timeout { .. })) | Err(_) => {
                        return Err(ProxyError::VendorTimeout {
                            model: schema.id.clone(),
                            provider: schema.provider.clone(),
                            vendor_job_id: extras.vendor_job.get(),
                        });
                    }
                    Ok(Err(e)) => {
                        let again = self.wait_to_retry(attempt, max_retries, &e, extras.vendor_job.get().is_some()).await;
                        last_error = Some(e);
                        if !again { break; }
                    }
                }
            }

            let o = output.ok_or_else(|| failure(&schema.id, &schema.provider, last_error, extras.vendor_job.get()))?;
            (schema.provider.clone(), o)
        };

        let latency_ms = start.elapsed().as_millis() as u64;

        // 3D doc §4: the init pasted back outside the edit area, before any
        // result is stored.
        let output = match extras.edit.as_ref().and_then(|e| e.preserve.clone()) {
            Some(p) => preserve_output(output, p, schema).await?,
            None => output,
        };

        // 3. Build the image results, then bill for the number actually
        //    produced. The proxy currently returns a single image per
        //    generation (GenerationOutput carries one image), so billing must
        //    reflect delivered images — NOT the requested `n`, or an n>1
        //    request would be over-charged for images it never receives.
        let data = build_image_results(
            &output,
            extras,
            app_store.as_ref().unwrap_or(&self.image_store),
        )
        .await;
        // A multiview model's views, and a directions request's facings
        // (PixelGenie L16), come from one billed vendor call.
        let one_call = schema.task == crate::capabilities::ModelTask::Multiview || extras.directions.is_some();
        let produced = if one_call { 1.0 } else { data.len().max(1) as f64 };
        let base_cost = unit_price(schema, base, extras) * produced;
        let (markup, total) = apply_markup(base_cost, self.cost_markup_percent());
        let _ = markup;
        let usage = Some(UsageInfo {
            cost_usd: total,
            tokens: crate::providers::usd_to_tokens(total, USD_PER_TOKEN),
            cost_source: CostSource::Estimated,
        });

        let response = ImageGenerationResponse {
            created: chrono::Utc::now().timestamp(),
            data,
            model: schema.id.clone(),
            provider: provider_name.clone(),
            usage,
            id: format!("litegen-img-{}", uuid::Uuid::new_v4()),
            metadata: None,
        };

        // 4. What the cache may keep, handed back rather than stored: the
        //    caller stores it once the generation's row exists
        //    ([`Self::cache_answer`]).
        let to_cache = (cache_on && policy.store).then(|| AnswerToCache::new(tenant, &schema.id, base, extras, materialized, &response));

        info!(
            model = %schema.id,
            provider = %provider_name,
            latency_ms = latency_ms,
            "Image generation completed"
        );

        Ok((response, outcome, to_cache))
    }

    /// Keep `answer` in the cache, if the cache is still on for its model:
    /// it may have been turned off (or the route changed) since the vendor
    /// answered, and an answer that comes back after a switch-off must not
    /// be kept, or a later switch-on would serve it. The time to live in
    /// force now applies.
    pub async fn cache_answer(&self, answer: AnswerToCache) {
        let (still_on, ttl) = self.cache_for(self.find_model_route(answer.model()).as_ref());
        if still_on {
            self.cache.put_answer(answer, ttl).await;
        }
    }

    /// Promptable segmentation (PixelGenie L7): the vendor's masks, each made
    /// a black-and-white PNG the image's size with its measured box, best
    /// first; billed once per call. Retried like an image generation.
    #[tracing::instrument(skip(self, schema, input, app_creds), fields(model = %schema.id, provider = %schema.provider))]
    pub async fn segment_image(
        &self,
        schema: &ModelSchema,
        input: &crate::providers::SegmentationInput,
        app_creds: Option<ProviderCredentials>,
    ) -> Result<crate::types::ImageSegmentationResponse, ProxyError> {
        let provider = self
            .registry
            .image_provider_for_request(&schema.provider, app_creds)
            .await
            .ok_or_else(|| ProxyError::not_configured(&schema.provider))?;
        let mut last_error: Option<ProviderError> = None;
        let mut vendor_masks = None;
        let max_retries = self.settings().retries.max_retries;
        for attempt in 0..=max_retries {
            if attempt > 0 {
                info!(provider = %schema.provider, attempt, "Retrying segmentation");
            }
            let attempt_start = Instant::now();
            match tokio::time::timeout(self.settings().vendor_timeout, provider.segment(schema, input)).await {
                Ok(Ok(m)) => {
                    self.record_latency(&schema.provider, attempt_start.elapsed().as_millis() as u64).await;
                    vendor_masks = Some(m);
                    break;
                }
                Ok(Err(ProviderError::Timeout { .. })) | Err(_) => {
                    return Err(ProxyError::VendorTimeout { model: schema.id.clone(), provider: schema.provider.clone(), vendor_job_id: None });
                }
                Ok(Err(e)) => {
                    let again = self.wait_to_retry(attempt, max_retries, &e, false).await;
                    last_error = Some(e);
                    if !again {
                        break;
                    }
                }
            }
        }
        let vendor_masks = vendor_masks.ok_or_else(|| failure(&schema.id, &schema.provider, last_error, None))?;
        let (width, height, max) = (input.width, input.height, input.max_masks);
        let masks = tokio::task::spawn_blocking(move || crate::proxy::segmentation::masks(vendor_masks, width, height, max))
            .await
            .map_err(|e| ProxyError::Internal(format!("mask normalisation stopped: {e}")))?
            .map_err(|e| {
                let unreadable = ProviderError::RequestFailed {
                    message: format!("returned a mask litegen cannot read: {e}"),
                    status_code: None,
                    provider_error: None,
                    retryable: false,
                };
                ProxyError::VendorFailed {
                    model: schema.id.clone(),
                    provider: schema.provider.clone(),
                    vendor: VendorError::from_provider(&unreadable),
                    vendor_job_id: None,
                    retryable: false,
                }
            })?;
        let (_, total) = apply_markup(crate::capabilities::pricing::row_price_usd(schema), self.cost_markup_percent());
        Ok(crate::types::ImageSegmentationResponse {
            id: format!("litegen-seg-{}", uuid::Uuid::new_v4()),
            created: chrono::Utc::now().timestamp(),
            model: schema.id.clone(),
            provider: schema.provider.clone(),
            masks,
            usage: Some(UsageInfo {
                cost_usd: total,
                tokens: crate::providers::usd_to_tokens(total, USD_PER_TOKEN),
                cost_source: CostSource::Estimated,
            }),
            metadata: None,
        })
    }

    /// Dispatch an image request through a configured model route.
    async fn execute_route_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        route: &ModelRoute,
        app_creds: OrgCredentials,
    ) -> Result<(String, GenerationOutput), ProxyError> {
        match route.strategy {
            RoutingStrategy::Fallback => {
                self.fallback_image(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
            RoutingStrategy::WeightedRoundRobin => {
                self.weighted_image(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
            RoutingStrategy::LowestCost => {
                self.lowest_cost_image(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
            RoutingStrategy::LowestLatency => {
                self.lowest_latency_image(schema, base, extras, materialized, &route.deployments, app_creds).await
            }
        }
    }

    /// Try deployments in order, falling back on retryable errors.
    async fn fallback_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<(String, GenerationOutput), ProxyError> {
        let mut attempts = Attempts::default();

        for deployment in deployments {
            // ── Circuit breaker: skip provider if breaker is open ──
            if let Some(left) = self.circuit_breaker.open_remaining(&deployment.provider).await {
                warn!(
                    provider = %deployment.provider,
                    "Circuit breaker open — skipping deployment"
                );
                attempts.skipped_open(&deployment.provider, left);
                continue;
            }

            // The org's credential for this deployment's own provider, never
            // another vendor's; none, and the platform's key, as a direct
            // request to that provider would (BYO-ROUTE). A 401, 402, 403 or
            // 429 says the deployment is unwell only to the platform's own
            // credential, never to a tenant's (E9).
            let creds = app_creds.get(&deployment.provider);
            let platform_credential = creds.is_none();
            let provider = match self.registry.image_provider_for_request(&deployment.provider, creds).await {
                Some(p) => p,
                None => {
                    warn!(provider = %deployment.provider, "Image provider not configured, skipping deployment");
                    attempts.skipped_unconfigured(&deployment.provider);
                    continue;
                }
            };

            for attempt in 0..=deployment.max_retries {
                if attempt > 0 {
                    info!(
                        provider = %deployment.provider,
                        attempt = attempt,
                        "Retrying image generation"
                    );
                }
                extras.vendor_job.clear();
                let attempt_start = Instant::now();
                let limit = std::time::Duration::from_secs(deployment.timeout_seconds);
                // A caller that asked to wait less (`Prefer: wait`,
                // `respond-async`) hears back sooner, as on the direct path,
                // from a deployment that can deliver the job later; the job
                // goes on there.
                let wait = crate::providers::call_wait().filter(|_| provider.resumable(schema));
                let deadline = attempt_start + wait.map_or(limit, |w| w.min(limit));
                match tokio::time::timeout(
                    limit,
                    crate::providers::with_deadline(deadline, provider.generate(schema, base, extras, materialized)),
                ).await {
                    Ok(Ok(output)) => {
                        self.record_latency(&deployment.provider, attempt_start.elapsed().as_millis() as u64).await;
                        self.circuit_breaker.record_success(&deployment.provider).await;
                        return Ok((deployment.provider.clone(), output));
                    }
                    Ok(Err(ProviderError::Timeout { .. })) | Err(_) => {
                        let job = extras.vendor_job.get();
                        // The caller's wait ran out, not this deployment's
                        // time, and the vendor has the job: it runs on, which
                        // says nothing against the vendor.
                        if job.is_some() && wait.is_some_and(|w| (w..limit).contains(&attempt_start.elapsed())) {
                            info!(provider = %deployment.provider, "The caller's wait ran out; the job runs on at the deployment");
                        } else {
                            warn!(
                                provider = %deployment.provider,
                                timeout_s = deployment.timeout_seconds,
                                "Image request timed out; not re-sent"
                            );
                            self.circuit_breaker.record_failure(&deployment.provider).await;
                        }
                        // Neither retried nor handed to the next deployment:
                        // this one may still run, and bill, the job.
                        return Err(ProxyError::VendorTimeout {
                            model: schema.id.clone(),
                            provider: deployment.provider.clone(),
                            vendor_job_id: job,
                        });
                    }
                    Ok(Err(e)) => {
                        warn!(
                            provider = %deployment.provider,
                            error = %e,
                            retryable = e.is_retryable(),
                            "Image provider error"
                        );
                        if e.says_the_deployment_is_unhealthy(platform_credential) {
                            self.circuit_breaker.record_failure(&deployment.provider).await;
                        }
                        if let Some(job) = extras.vendor_job.get() {
                            // The vendor took the job: no other deployment may
                            // be sent it too.
                            return Err(failure(&schema.id, &deployment.provider, Some(e), Some(job)));
                        }
                        let again = self.wait_to_retry(attempt, deployment.max_retries, &e, false).await;
                        attempts.failed(&deployment.provider, e);
                        if !again {
                            break; // Skip to next deployment
                        }
                    }
                }
            }
        }

        Err(attempts.into_error(&schema.id))
    }

    /// Weighted round-robin across deployments: pick a deployment by weight hash,
    /// then fall back to remaining deployments in order.
    async fn weighted_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<(String, GenerationOutput), ProxyError> {
        if deployments.is_empty() {
            return Err(ProxyError::NoDeployments { model: schema.id.clone() });
        }

        // Build weighted schedule
        let mut schedule: Vec<usize> = Vec::new();
        for (i, d) in deployments.iter().enumerate() {
            for _ in 0..d.weight.max(1) {
                schedule.push(i);
            }
        }

        // Pick a deterministic slot based on prompt hash
        let slot = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            base.prompt.hash(&mut hasher);
            schema.id.hash(&mut hasher);
            hasher.finish() as usize
        };
        let primary_idx = schedule[slot % schedule.len()];

        // Try primary first, then remaining in original order
        let mut ordered: Vec<&Deployment> = Vec::with_capacity(deployments.len());
        ordered.push(&deployments[primary_idx]);
        for (i, d) in deployments.iter().enumerate() {
            if i != primary_idx {
                ordered.push(d);
            }
        }
        let ordered_owned: Vec<Deployment> = ordered.into_iter().cloned().collect();
        self.fallback_image(schema, base, extras, materialized, &ordered_owned, app_creds).await
    }

    /// Sort deployments by estimated cost (ascending) then fall back in that order.
    async fn lowest_cost_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<(String, GenerationOutput), ProxyError> {
        let mut cost_sorted: Vec<(f64, &Deployment)> = Vec::new();
        // Build a minimal ImageGenerationRequest for cost estimation
        let dummy_req = ImageGenerationRequest {
            base: base.clone(),
            size: extras.size.clone(),
            resolution: None, aspect_ratio: extras.aspect_ratio.clone(),
            quality: extras.quality.clone(),
            style: extras.style.clone(),
            steps: extras.steps,
            guidance_scale: extras.guidance_scale,
            strength: extras.strength,
            response_format: extras.response_format.clone(),
            region: None, mask_grow_px: None, views: None,
            output_format: None, background: None,
            expand: extras.expand,
            layout: None, mask_prompt: None,
            preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        };
        for d in deployments {
            let cost = if let Some(p) = self.registry.image_provider_for_request(&d.provider, app_creds.get(&d.provider)).await {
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
        self.fallback_image(schema, base, extras, materialized, &sorted, app_creds).await
    }

    /// Sort deployments by average measured latency (ascending), fall back in that order.
    /// Providers with no history sort to the end (u64::MAX average).
    async fn lowest_latency_image(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        deployments: &[Deployment],
        app_creds: OrgCredentials,
    ) -> Result<(String, GenerationOutput), ProxyError> {
        let mut lat_sorted: Vec<(u64, &Deployment)> = Vec::new();
        for d in deployments {
            let avg = self.avg_latency(&d.provider).await;
            lat_sorted.push((avg, d));
        }
        lat_sorted.sort_by_key(|(avg, _)| *avg);
        let sorted: Vec<Deployment> = lat_sorted.into_iter().map(|(_, d)| d.clone()).collect();
        self.fallback_image(schema, base, extras, materialized, &sorted, app_creds).await
    }

    /// Estimate cost for an image generation request: the catalog row's price,
    /// through the adapter of the model's own provider when this caller can
    /// be served by it, else of the first deployment of its model route that
    /// can, in the route's order (FU-ROUTE): a quote answers wherever the
    /// generation would be served. Each adapter gets only the org's
    /// credential for its own provider (BYO-ROUTE).
    pub async fn estimate_image_cost(
        &self,
        schema: &ModelSchema,
        request: &ImageGenerationRequest,
        org: &OrgCredentials,
    ) -> Result<CostEstimate, ProxyError> {
        let mut quoting = None;
        for name in self.quoting_providers(schema) {
            if let Some(p) = self.registry.image_provider_for_request(&name, org.get(&name)).await {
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

        price_estimate(&mut est, schema, &request.base, request, self.cost_markup_percent());
        Ok(est)
    }

    /// [`Self::video_preflight`] for an image request
    /// (`ImageProvider::preflight`): the model's own adapter, or every
    /// deployment's on a model route, refused only when all would refuse.
    pub async fn image_preflight(&self, schema: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let reached = self.dispatch_route(schema).unwrap_or_else(|| vec![schema.provider.clone()]);
        let mut refusal = None;
        for name in reached {
            let answer = match self.registry.image_provider_for(&name).await {
                Some(p) => p.preflight(schema, base, extras, roles),
                None => match crate::proxy::registry::build_image_provider(&name, &Default::default()) {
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

async fn build_image_results(
    output: &GenerationOutput,
    extras: &ImageExtras,
    image_store: &Arc<dyn ImageStore>,
) -> Vec<ImageResult> {
    let revised_prompt = output
        .metadata
        .get("revised_prompt")
        .and_then(|v| v.as_str())
        .map(String::from);

    // The call's first image, then any more it made (a multiview model's
    // views), each stored and returned as its own result.
    let mut results = Vec::with_capacity(1 + output.more.len());
    for (index, image) in std::iter::once(output).chain(output.more.iter()).enumerate() {
        let generation_id = uuid::Uuid::new_v4().to_string();
        // The bytes say what they are; an adapter's label can be wrong (L9).
        let content_type = image_content_type(&image.data).map_or_else(|| image.content_type.clone(), str::to_string);
        // Try to upload to configured storage backend (S3, etc.)
        let stored_url = image_store.store(&image.data, &content_type, &generation_id).await.ok();
        let encode = || base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &image.data);
        let (url, b64_json) = match stored_url {
            // Image was uploaded to object storage — return URL
            Some(url) if extras.response_format == "b64_json" => (Some(url), Some(encode())),
            Some(url) => (Some(url), None),
            // No storage configured — return base64 inline
            None => (None, Some(encode())),
        };
        let view = image.metadata.get("view").and_then(|v| v.as_str()).map(String::from);
        let yaw_deg = image.metadata.get("yaw_deg").and_then(|v| v.as_f64());
        let direction = image.metadata.get("direction").and_then(|v| v.as_str()).map(String::from);
        // The size it came back at, from its header (3D doc §4: an expanded
        // canvas is reported as delivered).
        let size = image::ImageReader::new(std::io::Cursor::new(&image.data))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        results.push(ImageResult {
            expires_at: None,
            url,
            b64_json,
            revised_prompt: revised_prompt.clone(),
            view,
            yaw_deg,
            direction,
            content_type,
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
            index: index as u32,
        });
    }
    results
}

/// Every image of a call with the init pasted back outside the edit area (3D
/// doc §4); an image litegen cannot read fails the call as the vendor's.
async fn preserve_output(mut output: GenerationOutput, p: crate::proxy::preserve::Preserve, schema: &ModelSchema) -> Result<GenerationOutput, ProxyError> {
    let content_type = if p.webp { "image/webp" } else { "image/png" };
    let joined = tokio::task::spawn_blocking(move || -> Result<GenerationOutput, image::ImageError> {
        output.data = crate::proxy::preserve::composite(&output.data, &p)?;
        output.content_type = content_type.into();
        for more in &mut output.more {
            more.data = crate::proxy::preserve::composite(&more.data, &p)?;
            more.content_type = content_type.into();
        }
        Ok(output)
    })
    .await
    .map_err(|e| ProxyError::Internal(format!("preservation stopped: {e}")))?;
    joined.map_err(|e| {
        let unreadable = ProviderError::RequestFailed {
            message: format!("returned an image litegen cannot read to preserve: {e}"),
            status_code: None,
            provider_error: None,
            retryable: false,
        };
        ProxyError::VendorFailed { model: schema.id.clone(), provider: schema.provider.clone(), vendor: VendorError::from_provider(&unreadable), vendor_job_id: None, retryable: false }
    })
}
