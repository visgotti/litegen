use super::*;

impl ProxyRouter {
    // ─── 3D Model Generation ────────────────────────────────────────────

    /// The vendor's free preflight for a 3D request (3D doc §3B), run before
    /// the billed submit. Bounded by the vendor timeout: a check that cannot
    /// finish refuses nothing and bills nothing, so the caller retries.
    pub async fn preflight_model3d(
        &self,
        schema: &ModelSchema,
        extras: &Model3dExtras,
        app_creds: Option<ProviderCredentials>,
    ) -> Result<crate::providers::Preflight, ProxyError> {
        let provider = self
            .registry
            .model3d_provider_for_request(&schema.provider, app_creds)
            .await
            .ok_or_else(|| ProxyError::not_configured(&schema.provider))?;
        let limit = self.settings().vendor_timeout;
        match tokio::time::timeout(limit, provider.preflight(schema, extras)).await {
            Ok(Ok(p)) => Ok(p),
            Ok(Err(e)) => Err(ProxyError::PreflightFailed {
                provider: schema.provider.clone(),
                error: e.to_string(),
                retryable: e.is_retryable(),
            }),
            Err(_) => Err(ProxyError::PreflightFailed {
                provider: schema.provider.clone(),
                error: format!("it did not finish within {}s", limit.as_secs()),
                retryable: true,
            }),
        }
    }

    /// Submit a 3D generation. Always async: the response is `pending` and the
    /// poller (or `get_model3d_status`) drives it to a terminal state.
    // `app_creds` is in `skip` because it is NOT loggable: its derived `Debug`
    // prints a tenant's decrypted BYO `api_key`/`key_secret` verbatim, and an
    // instrumented argument is recorded as a span attribute on every span AND
    // inherited by every event inside it — so with the JSON/pretty fmt layer or
    // an OTLP exporter the plaintext secret lands in the log sink. Same reason
    // for `generate_image`/`generate_video`. Never remove one from this list.
    #[tracing::instrument(
        skip(self, schema, base, extras, materialized, app_creds),
        fields(model = %schema.id, provider = %schema.provider)
    )]
    pub async fn generate_model3d(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
        app_creds: Option<ProviderCredentials>,
    ) -> Result<Model3dGenerationResponse, ProxyError> {
        self.generate_model3d_keeping(schema, base, extras, materialized, app_creds, true).await
    }

    /// [`generate_model3d`](Self::generate_model3d), keeping the outputs or,
    /// with `keep` false, handing out the vendor's own files (`keep_outputs`).
    pub async fn generate_model3d_keeping(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
        app_creds: Option<ProviderCredentials>,
        keep: bool,
    ) -> Result<Model3dGenerationResponse, ProxyError> {
        let provider = self
            .registry
            .model3d_provider_for_request(&schema.provider, app_creds)
            .await
            .ok_or_else(|| ProxyError::not_configured(&schema.provider))?;

        let max_retries = self.settings().retries.max_retries;
        let mut last_error: Option<ProviderError> = None;
        let mut handle: Option<Model3dGenerationHandle> = None;

        for attempt in 0..=max_retries {
            if attempt > 0 {
                info!(provider = %schema.provider, attempt, "Retrying 3D generation");
            }
            let attempt_start = Instant::now();
            let limit = self.settings().vendor_timeout;
            match tokio::time::timeout(
                limit,
                provider.generate(schema, base, extras, materialized),
            )
            .await
            {
                Ok(Ok(h)) => {
                    self.record_latency(&schema.provider, attempt_start.elapsed().as_millis() as u64).await;
                    handle = Some(h);
                    break;
                }
                Ok(Err(e)) => {
                    // Never after the adapter's own timeout either (`may_resend`):
                    // the vendor may have queued the job.
                    let again = self.wait_to_retry(attempt, max_retries, &e, false).await;
                    last_error = Some(e);
                    if !again { break; }
                }
                Err(_) => {
                    // A queue submit is not idempotent: dropping the future does
                    // not withdraw a job the vendor may already have accepted,
                    // so re-POSTing here can queue (and bill) a second and a
                    // third job that nothing ever tracks or cancels.
                    last_error = Some(ProviderError::Timeout { timeout_ms: limit.as_millis() as u64 });
                    break;
                }
            }
        }

        let handle = handle.ok_or_else(|| failure(&schema.id, &schema.provider, last_error, None))?;

        // One submitted job produces one mesh: one unit at this request's
        // price — `n` is meaningless here, exactly as it is for video.
        let base_cost = unit_price(schema, base, extras);
        let (_, total) = apply_markup(base_cost, self.cost_markup_percent());
        let usage_info = Some(UsageInfo {
            cost_usd: total,
            tokens: crate::providers::usd_to_tokens(total, USD_PER_TOKEN),
            cost_source: CostSource::Estimated,
        });

        // An empty set would silently disable the completion guard, so it is
        // floored at GLB rather than trusted. The handler always resolves a
        // non-empty list; this catches extras assembled by some other caller.
        let requested_formats = if extras.output_formats.is_empty() {
            vec![crate::types::DEFAULT_MODEL3D_FORMAT.to_string()]
        } else {
            extras.output_formats.clone()
        };

        let local_id = format!("litegen-3d-{}", uuid::Uuid::new_v4());
        let created = chrono::Utc::now().timestamp();
        {
            let mut jobs = self.model3d_jobs.write().await;
            // A client GET that itself observes completion, a cancel, or this
            // replica's poller ending the job removes it; one ended on another
            // replica would otherwise stay here, provider instance and all,
            // until a restart. Past the poller's 2 h reap age no observer can
            // need it.
            jobs.retain(|_, j| created - j.created < JOB_MAX_AGE_SECS);
            jobs.insert(
                local_id.clone(),
                Model3dJob {
                    handle,
                    usage: usage_info.clone(),
                    delivery: crate::proxy::model3d_deliver::DeliveryPlan {
                        keep_nothing: !keep,
                        ..crate::proxy::model3d_deliver::DeliveryPlan::for_request(
                            schema,
                            &Model3dExtras { output_formats: requested_formats.clone(), ..extras.clone() },
                        )
                    },
                    provider,
                    created,
                },
            );
        }

        Ok(Model3dGenerationResponse {
            id: local_id,
            status: GenerationStatus::Pending,
            model: schema.id.clone(),
            provider: schema.provider.clone(),
            assets: Vec::new(),
            progress: 0,
            error: None,
            usage: usage_info,
            created,
            metadata: None,
        })
    }

    /// Poll an in-flight 3D generation by local ID, re-hosting its files if the
    /// provider reports completion on this call.
    ///
    /// `app_store`/`app_prefix` are the calling app's BYO bucket, resolved by
    /// the handler exactly as `generate_image` takes `app_store`. They are NOT
    /// optional in spirit: this call and the poller are the two paths that can
    /// observe completion, and the poller already re-hosts into the app's
    /// bucket. Passing `None` here when the app has one would put that tenant's
    /// mesh in the operator's bucket depending only on which observer won.
    pub async fn get_model3d_status(
        &self,
        id: &str,
        app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
        app_prefix: Option<&str>,
        db: &Arc<dyn crate::db::DatabaseStore>,
    ) -> Result<Model3dGenerationResponse, ProxyError> {
        // Nothing here writes the outcome, so the claim goes at once.
        self.get_model3d_status_claimed(id, app_store, app_prefix, db).await.map(|(resp, _claim)| resp)
    }

    /// [`get_model3d_status`](Self::get_model3d_status), also handing back the
    /// delivery claim when this call delivered the job. The caller holds it
    /// until it has written the outcome to the row, so no other observer
    /// delivers the job again in between. The poll runs in a span named
    /// `get_model3d_status` with the job's `id` (payloads review #8).
    #[tracing::instrument(name = "get_model3d_status", skip(self, app_store, db), fields(id = %id))]
    pub async fn get_model3d_status_claimed(
        &self,
        id: &str,
        app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
        app_prefix: Option<&str>,
        db: &Arc<dyn crate::db::DatabaseStore>,
    ) -> Result<(Model3dGenerationResponse, Option<crate::proxy::delivery_lease::DeliveryClaim>), ProxyError> {
        let job = {
            let jobs = self.model3d_jobs.read().await;
            jobs.get(id).cloned()
        };
        let Model3dJob { mut handle, usage, delivery, provider, created } =
            job.ok_or_else(|| ProxyError::NotFound(format!("3d job '{}' not found", id)))?;
        let requested_formats = delivery.requested_formats.clone();

        // The instance that submitted the job — see `Model3dJob`. An adapter
        // that downloads a finished job's files asks the gate first, so only
        // the observer that delivers the job downloads them. A job that keeps
        // nothing hands out the vendor's links, so its adapter only checks them.
        let gate = crate::proxy::delivery_lease::DeliveryGate::new(db, id, crate::proxy::delivery_lease::Observer::Client)
            .links_only(delivery.keep_nothing);
        let mut poll = provider.poll_status_gated(&handle, &gate).await.map_err(|e| ProxyError::ProviderError {
            provider: handle.provider.clone(),
            error: e.to_string(),
            retryable: e.is_retryable(),
        })?;

        // A vendor flow's next billed stage, or its new continuation state:
        // the same bookkeeping the poller applies, so whichever observer sees
        // a stage boundary first handles it — once.
        let before = handle.stage_context.clone();
        crate::proxy::model3d_stages::advance(db, &provider, id, &mut handle, &mut poll, "client").await;
        if handle.stage_context != before {
            if let Some(job) = self.model3d_jobs.write().await.get_mut(id) {
                job.handle.stage_context = handle.stage_context.clone();
            }
        }

        // A finished job is delivered by one observer: this one only if it
        // claims the delivery. Otherwise it reports the job still processing,
        // and the holder's terminal write answers the next poll. The adapter
        // asked the gate before downloading; one that never asks (it
        // downloads nothing) is claimed for here, after the poll.
        let claim = match gate.into_outcome() {
            crate::proxy::delivery_lease::GateState::Claimed(claim) => Some(claim),
            crate::proxy::delivery_lease::GateState::Refused => {
                crate::proxy::model3d_deliver::stand_aside(&mut poll);
                None
            }
            crate::proxy::delivery_lease::GateState::NotAsked if crate::proxy::model3d_deliver::needs_delivery(&poll) => {
                let claim = crate::proxy::delivery_lease::claim_delivery(db, id, crate::proxy::delivery_lease::Observer::Client).await;
                if claim.is_none() {
                    crate::proxy::model3d_deliver::stand_aside(&mut poll);
                }
                claim
            }
            crate::proxy::delivery_lease::GateState::NotAsked => None,
        };

        // Normalise, measure and fill in the promised containers BEFORE
        // rehost, so a delivered file is stored and served like a native one:
        // the step the poller runs too, so whichever observer wins the race
        // produces the same assets.
        let keep = !delivery.keep_nothing;
        crate::proxy::model3d_deliver::deliver_poll(&mut poll, delivery, id, self.config.mesh.draco.options()).await;
        // Keeping nothing: the vendor's own files are the answer, or there is none.
        let handed_out = if !keep && poll.status == GenerationStatus::Completed {
            match keep_nothing_model3d_assets(&poll.files) {
                Ok(a) => Some(a),
                Err(why) => {
                    poll.status = GenerationStatus::Failed;
                    poll.error = Some(why);
                    None
                }
            }
        } else {
            None
        };
        let is_terminal = matches!(
            poll.status,
            GenerationStatus::Completed | GenerationStatus::Failed | GenerationStatus::Cancelled
        );
        // The files move on to the store: no copy of what may be 128 MiB each.
        let files = std::mem::take(&mut poll.files);

        // Re-host in the same call that saw completion — provider URLs expire.
        let assets = if let Some(a) = handed_out {
            a
        } else if poll.status == GenerationStatus::Completed && !files.is_empty() {
            rehost_model3d_files(
                app_store.as_ref().unwrap_or(&self.model3d_store),
                app_prefix,
                id,
                files,
            )
                .await
                .map_err(|e| ProxyError::ProviderError {
                    provider: handle.provider.clone(),
                    error: format!("failed to store 3d assets: {e}"),
                    retryable: true,
                })?
        } else {
            Vec::new()
        };

        if is_terminal {
            self.model3d_jobs.write().await.remove(id);
        }

        let mut resp = Model3dGenerationResponse {
            id: id.to_string(),
            status: poll.status,
            model: handle.model.clone(),
            provider: handle.provider.clone(),
            assets,
            progress: poll.progress,
            error: poll.error,
            // The triple quoted at submit, not `None` — see `get_video_status`.
            usage,
            created,
            metadata: None,
        };
        enforce_requested_formats(&mut resp, &requested_formats);
        Ok((resp, claim))
    }

    /// Drop an in-flight 3D job WITHOUT polling it, handing back what is needed
    /// to stop it at the vendor.
    ///
    /// Called when the generation is cancelled. The persisted row is terminal at
    /// that point, but the router still held the job, so the next
    /// `GET /v1/models3d/{id}` polled the provider anyway, saw `Completed`,
    /// re-hosted the assets and wrote `completed` over the cancelled row —
    /// i.e. cancellation did not stop the job, it just delayed it by one poll.
    /// `None` for an already-terminal or poller-owned generation, which is not
    /// an error.
    pub async fn forget_model3d_job(
        &self,
        id: &str,
    ) -> Option<(Model3dGenerationHandle, Arc<dyn crate::providers::Model3dProvider>)> {
        self.model3d_jobs.write().await.remove(id).map(|j| (j.handle, j.provider))
    }

    /// Provider job id for a submitted 3D generation (for the DB row).
    pub async fn get_model3d_provider_job_id(&self, local_id: &str) -> Option<String> {
        self.model3d_jobs.read().await.get(local_id).map(|j| j.handle.provider_job_id.clone())
    }

    /// The provider's opaque continuation state for a submitted 3D generation.
    ///
    /// Persisted onto the row alongside `provider_job_id`, because the poller
    /// rebuilds the handle from the row and cannot see this map — a restart, or
    /// simply the poller winning the race, would otherwise hand the adapter a
    /// handle missing whatever it needs to poll with. `poller.rs` has always
    /// read `metadata.stage_context`; until now nothing wrote it.
    pub async fn get_model3d_stage_context(&self, local_id: &str) -> Option<serde_json::Value> {
        self.model3d_jobs.read().await.get(local_id).and_then(|j| j.handle.stage_context.clone())
    }

    pub async fn has_model3d_provider(&self, name: &str) -> bool {
        self.registry.model3d_provider_for(name).await.is_some()
    }

    /// Estimate the cost of a 3D generation without dispatching it.
    ///
    /// Mirrors [`estimate_video_cost`](Self::estimate_video_cost) in both
    /// respects that matter to a consumer calling `/v1/models3d/cost` before
    /// every generation:
    ///
    /// * `app_creds` resolves the provider the same way `generate_model3d`
    ///   does, so a single-tenant install whose 3D vendor key is stored as an
    ///   ORG credential (no platform default) gets an estimate instead of a
    ///   `provider_not_configured` for a model it can generate with.
    /// * the configured markup is applied, so the estimate matches what the
    ///   generation actually bills.
    #[tracing::instrument(skip(self, schema, request, app_creds), fields(model = %schema.id))]
    pub async fn estimate_model3d_cost(
        &self,
        schema: &ModelSchema,
        request: &Model3dGenerationRequest,
        app_creds: Option<ProviderCredentials>,
    ) -> Result<CostEstimate, ProxyError> {
        let provider = self
            .registry
            .model3d_provider_for_request(&schema.provider, app_creds)
            .await
            .ok_or_else(|| ProxyError::not_configured(&schema.provider))?;
        let mut est = provider.estimate_cost(schema, request).await.map_err(|e| {
            ProxyError::ProviderError {
                provider: schema.provider.clone(),
                error: e.to_string(),
                retryable: e.is_retryable(),
            }
        })?;

        price_estimate(&mut est, schema, &request.base, request, self.cost_markup_percent());
        Ok(est)
    }
}

/// Upload every file a 3D provider returned to litegen storage and describe them
/// as `Model3dAsset`s.
///
/// Called from BOTH the router (when a provider completes inline) and the poller
/// (the usual case), which is why it is a free function. It must run in the same
/// tick that observed completion: several vendors expire their download URLs
/// within minutes of task success, and re-hosting is also what makes an app's
/// BYO bucket apply to meshes exactly as it does to images.
///
/// The mesh is always keyed `model.<ext>`, so a client can construct the primary
/// URL without parsing the asset list. Keys are uniqued per `(stem, format)`,
/// not per stem: a generation that was asked for glb AND fbx returns two meshes
/// whose extensions already distinguish them, and suffixing the second to
/// `model_1.fbx` would break the documented `model.<ext>` promise for every
/// container but the first one the adapter happened to push.
/// A generation that keeps nothing hands out the vendor's own files: each one's
/// `source_url`, unconverted, as a `kept: false` asset, with the size its link
/// check found. A file with no http(s) link (bytes alone) has nothing to hand
/// out, so the generation fails.
pub fn keep_nothing_model3d_assets(files: &[crate::providers::Model3dFile]) -> Result<Vec<Model3dAsset>, String> {
    files
        .iter()
        .map(|f| {
            let url = f
                .source_url
                .as_deref()
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                .ok_or_else(|| {
                    let what = match f.kind {
                        Model3dAssetKind::Mesh => "mesh",
                        Model3dAssetKind::Texture => "texture",
                        Model3dAssetKind::Preview => "preview",
                        Model3dAssetKind::Original => "original file",
                        Model3dAssetKind::Package => "package",
                    };
                    format!("this generation keeps nothing (keep_outputs: false), and the vendor's {what} came without an http(s) link to hand out")
                })?;
            Ok(Model3dAsset {
                expires_at: None,
                kind: f.kind,
                url: url.to_string(),
                format: crate::proxy::storage::sanitize_model3d_format(&f.format),
                size_bytes: f.size_bytes,
                polycount: f.polycount,
                width: f.width,
                height: f.height,
                sha256: None,
                scene: None,
                kept: false,
            })
        })
        .collect()
}

pub async fn rehost_model3d_files(
    store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    path_prefix: Option<&str>,
    generation_id: &str,
    files: Vec<crate::providers::Model3dFile>,
) -> Result<Vec<Model3dAsset>, crate::proxy::storage::ImageStoreError> {
    use crate::proxy::storage::{model3d_asset_key, model3d_content_type, sanitize_model3d_format};

    let mut seen: HashMap<(String, String), u32> = HashMap::new();
    let mut assets = Vec::with_capacity(files.len());

    for f in files {
        // The vendor's spelling reaches a storage key and a public URL, so it is
        // normalised here rather than trusted.
        let format = sanitize_model3d_format(&f.format);
        // The stored file's name and extension.
        let (stem, ext): (String, String) = match f.kind {
            Model3dAssetKind::Mesh => ("model".into(), format.clone()),
            Model3dAssetKind::Texture => ("texture".into(), format.clone()),
            Model3dAssetKind::Preview => ("preview".into(), format.clone()),
            Model3dAssetKind::Original => ("original".into(), format.clone()),
            // A zip of the container and its sidecars: `package_obj.zip`.
            Model3dAssetKind::Package => (format!("package_{format}"), "zip".into()),
        };
        let n = seen.entry((stem.clone(), ext.clone())).or_insert(0);
        let name = if *n == 0 { stem } else { format!("{stem}_{n}") };
        *n += 1;

        let key = model3d_asset_key(path_prefix, generation_id, &name, &ext);
        // Measured first: the bytes then move into the store, never copied.
        let (size, sha256) = (f.bytes.len() as u64, sha256_hex(&f.bytes));
        let url = store
            .put(&key, &bytes::Bytes::from(f.bytes), model3d_content_type(&ext, &f.content_type))
            .await?;

        assets.push(Model3dAsset {
            expires_at: None,
            kind: f.kind,
            url,
            format,
            size_bytes: Some(size),
            polycount: f.polycount,
            width: f.width,
            height: f.height,
            sha256: Some(sha256),
            scene: f.manifest,
            kept: true,
        });
    }
    Ok(assets)
}
