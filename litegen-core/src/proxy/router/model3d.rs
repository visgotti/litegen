use super::dispatch::VendorCall;
use super::plan::Reading;
use super::*;
use crate::providers::{Failure, KeyTrouble, Made, Model3dProvider};
use crate::proxy::delivery_lease::{in_time, Delivery, DeliveryClaim, Observer, OutOfTime};

/// A 3D request, which goes to its model's own provider: routes don't apply.
struct Model3dCall<'a> {
    schema: &'a ModelSchema,
    base: &'a BaseGenerationRequest,
    extras: &'a Model3dExtras,
    materialized: &'a MaterializedRequest,
}

#[async_trait::async_trait]
impl VendorCall for Model3dCall<'_> {
    const MAKES: &'static str = "3D model";
    type Adapter = dyn Model3dProvider;
    type Request = ();
    type Ready = ();
    type Answer = Model3dGenerationHandle;

    async fn adapter(registry: &ProviderRegistry, provider: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn Model3dProvider>> {
        registry.model3d_provider_for_request(provider, creds).await
    }

    fn settings_fault(adapter: &dyn Model3dProvider) -> Option<String> {
        adapter.settings_fault()
    }

    async fn make_ready(&self, _reading: &Reading<()>) -> Result<(), NotReady> {
        Ok(())
    }

    async fn send(&self, adapter: &dyn Model3dProvider, _own: Option<&(&Reading<()>, ())>) -> Result<Model3dGenerationHandle, ProviderError> {
        adapter.generate(self.schema, self.base, self.extras, self.materialized).await
    }

    /// The key the source's own task is on, or what the preflight uploaded.
    fn bound_key(&self) -> Option<JobKey> {
        self.extras.source.as_ref().map(|s| s.vendor_key.clone()).filter(|key| key.fingerprint().is_some())
    }
}

/// What one poll of a 3D job found ([`ProxyRouter::get_model3d_status_claimed`]).
pub struct Polled3d {
    pub resp: Model3dGenerationResponse,
    /// The URLs of the files this poll stored.
    pub stored: Vec<String>,
    /// This poll's claim on the delivery, when it delivered the job.
    pub claim: Option<DeliveryClaim>,
    /// Why there is no mesh, for a job that ended without one: what
    /// `resp.error` says, and whose word that is.
    pub failure: Option<Failure>,
}

impl ProxyRouter {
    // ─── 3D Model Generation ────────────────────────────────────────────

    /// The vendor's free preflight for a 3D request (3D doc §3B), run before
    /// the billed submit and on the key that will go out on
    /// ([`SourceInput::vendor_key`](crate::providers::SourceInput::vendor_key)).
    /// Bounded by the vendor timeout: a check that cannot finish refuses
    /// nothing and bills nothing, so the caller retries. A vendor whose circuit
    /// breaker is open isn't asked. A key that is turned down is let go of for
    /// the next, as a submit's is, unless the source is on its account.
    pub async fn preflight_model3d(
        &self,
        schema: &ModelSchema,
        extras: &Model3dExtras,
        creds: &OrgCredentials,
    ) -> Result<crate::providers::Preflight, ProxyError> {
        if let Some(left) = self.let_be(&schema.provider, &schema.id, !creds.has(&schema.provider)).await {
            let mut attempts = Attempts::default();
            attempts.passed_over(&schema.provider, Skip::Open(left));
            return Err(attempts.into_error(&schema.id));
        }
        let key = extras.source.as_ref().map(|s| s.vendor_key.clone()).unwrap_or_default();
        let bound = key.fingerprint().is_some().then(|| key.clone());
        let mut ring = self.ring_of(&schema.provider, &schema.id, creds, bound).await;
        let found = self.registry.model3d_provider_for_request(&schema.provider, creds.get(&schema.provider)).await;
        let provider = self.served(&schema.provider, found).await?;
        let limit = self.settings().vendor_timeout;
        loop {
            // The submit goes out on the key that this leaves.
            ring.choose(&key);
            // Most vendors have nothing to ask here, so an answer isn't one of
            // the vendor's; a failure is.
            let (e, why) = match tokio::time::timeout(limit, key.scope(provider.preflight(schema, extras))).await {
                Ok(Ok(p)) => return Ok(p),
                Ok(Err(e)) => {
                    let why = e.to_string();
                    (e, why)
                }
                Err(_) => (ProviderError::Timeout { timeout_ms: limit.as_millis() as u64 }, format!("it did not finish within {}s", limit.as_secs())),
            };
            let Some(trouble) = KeyTrouble::of(&schema.provider, &e) else {
                self.record_failed(&schema.provider, &schema.id, &e).await;
                return Err(ProxyError::PreflightFailed { provider: schema.provider.clone(), error: why, retryable: e.is_retryable() });
            };
            warn!(provider = %schema.provider, model = %schema.id, key = ring.name_of(&key), trouble = trouble.as_str(), error = %why, "a vendor turned the check of a 3D request down");
            if !self.turned_down(&mut ring, &key, trouble, e).await {
                let on = ring.on(&key);
                let (error, on) = ring.told().map_or((None, on), |told| (Some(told.error), told.on));
                return Err(failure(&schema.id, &schema.provider, error, None, false).on(on));
            }
        }
    }

    /// Test only: [`generate_model3d_keeping`](Self::generate_model3d_keeping),
    /// keeping the outputs.
    #[cfg(test)]
    pub(crate) async fn generate_model3d(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
        app_creds: Option<ProviderCredentials>,
    ) -> Result<Model3dGenerationResponse, ProxyError> {
        self.generate_model3d_keeping(schema, base, extras, materialized, &OrgCredentials::of(&schema.provider, app_creds), true).await
    }

    /// Submit a 3D generation, to keep its outputs or, with `keep` false, to
    /// hand out the vendor's own files (`keep_outputs`). Always async: the
    /// response is `pending`, and the poller (or `get_model3d_status`) drives
    /// it to a terminal state.
    // `creds` is in `skip` because it is NOT loggable: it holds a tenant's
    // decrypted BYO `api_key`/`key_secret`, and an instrumented argument is
    // recorded as a span attribute on every span AND inherited by every event
    // inside it — so with the JSON/pretty fmt layer or an OTLP exporter the
    // plaintext secret would land in the log sink, were its `Debug` ever
    // derived. Same reason for `generate_image`/`generate_video`. Never remove
    // one from this list.
    #[tracing::instrument(
        skip(self, schema, base, extras, materialized, creds),
        fields(model = %schema.id, provider = %schema.provider)
    )]
    pub async fn generate_model3d_keeping(
        &self,
        schema: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
        creds: &OrgCredentials,
        keep: bool,
    ) -> Result<Model3dGenerationResponse, ProxyError> {
        let plan = self.direct(schema, unit_price(schema, base, extras));
        let served = self.dispatch(&Model3dCall { schema, base, extras, materialized }, schema, &plan, creds).await?;
        // One submitted job makes one mesh, and is billed for one.
        let usage_info = Some(self.usage(plan.price_usd));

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
                    handle: served.answer,
                    usage: usage_info.clone(),
                    delivery: crate::proxy::model3d_deliver::DeliveryPlan {
                        keep_nothing: !keep,
                        ..crate::proxy::model3d_deliver::DeliveryPlan::for_request(
                            schema,
                            &Model3dExtras { output_formats: requested_formats.clone(), ..extras.clone() },
                        )
                    },
                    provider: served.adapter,
                    key: served.key,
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
            files_kept_until: None,
            files_deleted_at: None,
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
        self.get_model3d_status_claimed(Delivery { db, id, org_id: None }, app_store, app_prefix).await.map(|polled| polled.resp)
    }

    /// [`get_model3d_status`](Self::get_model3d_status), also handing back what
    /// this call stored and its delivery claim, when it delivered the job. The
    /// caller holds the claim until it has written the outcome to the row, so
    /// no other observer delivers the job again in between. The poll runs in a span named
    /// `get_model3d_status` with the job's `id` (payloads review #8).
    #[tracing::instrument(name = "get_model3d_status", skip(self, job, app_store), fields(id = %job.id))]
    pub async fn get_model3d_status_claimed(
        &self,
        job: Delivery<'_>,
        app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
        app_prefix: Option<&str>,
    ) -> Result<Polled3d, ProxyError> {
        let id = job.id;
        let tracked = self.model3d_jobs.read().await.get(id).cloned();
        // The instance that submitted the job — see `Model3dJob`.
        let Model3dJob { handle, usage, delivery, provider, key, created } =
            tracked.ok_or_else(|| ProxyError::NotFound(format!("3d job '{}' not found", id)))?;

        let asking = crate::proxy::poller::Asking::by_client();
        let asked = key.scope(poll_model3d_claimed(&provider, &handle, delivery.keep_nothing, job, Observer::CLIENT, &asking)).await;
        let ClaimedPoll { mut poll, claim, .. } = asked.map_err(|(e, _claim)| ProxyError::ProviderError {
            provider: handle.provider.clone(),
            error: e.to_string(),
            retryable: e.is_retryable(),
            made: Made::Maybe,
        })?;
        let not_stored = |why: String| ProxyError::ProviderError { provider: handle.provider.clone(), error: format!("failed to store 3d assets: {why}"), retryable: true, made: Made::Maybe };
        let late = |late: OutOfTime| not_stored(late.to_string());

        // Normalise, measure and fill in the promised containers BEFORE
        // rehost, so a delivered file is stored and served like a native one:
        // the step the poller runs too, so whichever observer wins the race
        // produces the same assets.
        let keep = !delivery.keep_nothing;
        let hold = claim.as_ref().map(DeliveryClaim::hold);
        in_time(claim.as_ref(), crate::proxy::model3d_deliver::deliver_poll(&mut poll, delivery, id, self.config.mesh.draco.options(), hold)).await.map_err(late)?;
        // Keeping nothing: the vendor's own files are the answer, or there is none.
        let handed_out = if !keep && poll.status == GenerationStatus::Completed {
            match keep_nothing_model3d_assets(&poll.files) {
                Ok(a) => Some(a),
                Err(why) => {
                    poll.status = GenerationStatus::Failed;
                    poll.error = Some(why.into());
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
        let kept_here = handed_out.is_none();
        let assets = if let Some(a) = handed_out {
            a
        } else if poll.status == GenerationStatus::Completed && !files.is_empty() {
            let names = self.file_names(id, crate::store::MODEL3D_PATH_PREFIX, app_prefix);
            let storing = rehost_model3d_files(app_store.as_ref().unwrap_or(&self.model3d_store), &names, files);
            in_time(claim.as_ref(), storing).await.map_err(late)?.map_err(|e| not_stored(e.to_string()))?
        } else {
            Vec::new()
        };

        if is_terminal {
            self.model3d_jobs.write().await.remove(id);
        }

        let resp = Model3dGenerationResponse {
            id: id.to_string(),
            status: poll.status,
            model: handle.model.clone(),
            provider: handle.provider.clone(),
            assets,
            progress: poll.progress,
            error: poll.error.clone().map(String::from),
            // The triple quoted at submit, not `None` — see `get_video_status`.
            usage,
            created,
            files_kept_until: None,
            files_deleted_at: None,
            metadata: None,
        };
        let stored = if kept_here { resp.assets.iter().map(|a| a.url.clone()).collect() } else { Vec::new() };
        Ok(Polled3d { resp, stored, claim, failure: poll.error })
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

    /// What a 3D request costs ([`Self::quote`]), by the `extras` its
    /// generation would be charged by.
    #[tracing::instrument(skip(self, schema, base, extras, creds), fields(model = %schema.id))]
    pub async fn quote_model3d(&self, schema: &ModelSchema, base: &BaseGenerationRequest, extras: &Model3dExtras, creds: &OrgCredentials) -> Result<CostEstimate, ProxyError> {
        let plan = self.direct(schema, unit_price(schema, base, extras));
        self.quote::<Model3dCall<'_>>(schema, &(), &plan, creds).await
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
    names: &crate::store::FileNames,
    files: Vec<crate::providers::Model3dFile>,
) -> Result<Vec<Model3dAsset>, crate::proxy::storage::ImageStoreError> {
    use crate::proxy::storage::{model3d_content_type, sanitize_model3d_format};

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

        let key = names.key(&name, &ext);
        // Measured first: the bytes then move into the store, never copied.
        let size = f.bytes.len();
        let sha256 = crate::util::blocking::cpu_heavy(size, || sha256_hex(&f.bytes));
        let url = store
            .put(&key, &bytes::Bytes::from(f.bytes), model3d_content_type(&ext, &f.content_type))
            .await?;

        assets.push(Model3dAsset {
            expires_at: None,
            kind: f.kind,
            url,
            format,
            size_bytes: Some(size as u64),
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
