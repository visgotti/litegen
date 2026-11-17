use super::*;

/// What a caller's `Prefer` header (RFC 7240) asks of an image call: how
/// long to wait for a vendor's job before answering 202 that it runs on,
/// and the `Preference-Applied` value that says so. `respond-async` waits
/// for nothing (or for its `wait`); `wait=N` alone waits N seconds. Other
/// preferences, and a malformed `wait`, are ignored, as the RFC allows.
pub(super) fn image_wait_preference(headers: &axum::http::HeaderMap) -> Option<(std::time::Duration, String)> {
    let mut async_asked = false;
    let mut wait: Option<u64> = None;
    for value in headers.get_all("prefer").iter().filter_map(|v| v.to_str().ok()) {
        for pref in value.split(',') {
            let token = pref.split(';').next().unwrap_or("").trim();
            let (name, arg) = match token.split_once('=') {
                Some((n, a)) => (n.trim(), Some(a.trim().trim_matches('"'))),
                None => (token, None),
            };
            if name.eq_ignore_ascii_case("respond-async") {
                async_asked = true;
            } else if name.eq_ignore_ascii_case("wait") {
                if let Some(n) = arg.and_then(|a| a.parse::<u64>().ok()) {
                    wait = Some(n);
                }
            }
        }
    }
    match (async_asked, wait) {
        (true, Some(n)) => Some((std::time::Duration::from_secs(n), format!("respond-async, wait={n}"))),
        (true, None) => Some((std::time::Duration::ZERO, "respond-async".to_string())),
        (false, Some(n)) => Some((std::time::Duration::from_secs(n), format!("wait={n}"))),
        (false, None) => None,
    }
}

/// Whether `provider` can ask about an image job of `schema` again once the
/// call that submitted it has answered ([`ImageProvider::resumable`]), on the
/// credential the router hands it: the org's own for that provider, else the
/// gateway's.
///
/// [`ImageProvider::resumable`]: crate::providers::ImageProvider::resumable
pub(super) async fn resumable_at(
    state: &AppState,
    provider: &str,
    org: &crate::proxy::router::OrgCredentials,
    schema: &crate::capabilities::ModelSchema,
) -> bool {
    state.router.registry.image_provider_for_request(provider, org.get(provider)).await.is_some_and(|p| p.resumable(schema))
}

/// Whether an image job of `schema` would be delivered late whichever
/// provider takes it, as which one does isn't known until the call runs: with
/// a model route in effect, every deployment that can be served (one that
/// can't takes no job) is [`resumable_at`]; otherwise the model's own provider
/// is. `Prefer` (RFC 7240) is honoured only then.
pub(super) async fn late_wherever_taken(
    state: &AppState,
    schema: &crate::capabilities::ModelSchema,
    org: &crate::proxy::router::OrgCredentials,
) -> bool {
    let Some(deployments) = state.router.dispatch_route(schema) else {
        return resumable_at(state, &schema.provider, org, schema).await;
    };
    let mut served = false;
    for provider in deployments {
        match state.router.registry.image_provider_for_request(&provider, org.get(&provider)).await {
            Some(p) if !p.resumable(schema) => return false,
            Some(_) => served = true,
            None => {}
        }
    }
    served
}

/// An image job the vendor took that litegen delivers later.
pub(super) struct LateImage {
    pub(super) job: String,
    /// The provider that took the job: on a model route, the deployment's,
    /// which need not be the model's own. The poller asks it about the job.
    pub(super) provider: String,
    /// The account the job runs on, as video records it: `org:{org_id}` when
    /// the org's own credential for `provider` took it, else `platform`. The
    /// poller asks about the job with that account's key.
    pub(super) vendor_account: String,
    pub(super) resume: Option<serde_json::Value>,
    pub(super) response_format: String,
    pub(super) price: f64,
    pub(super) prefer: Option<(std::time::Duration, String)>,
}

/// Give a still-running image job its row, billed like a video submit (the
/// charge taken now, refunded if the vendor fails it later), for the poller
/// to finish (docs/async-images.md). A caller that asked for async hears
/// 202 with the generation; a sync caller hears the 504 it always did, now
/// naming the generation that will hold the image.
#[allow(clippy::too_many_arguments)]
pub(super) async fn accept_late_image(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    validated: &ValidatedImage,
    extras: &ImageExtras,
    late: LateImage,
    reserved: QuotaHold,
    mut limits: crate::management::enforce::LimitGuard,
    attributed: crate::management::types::Attribution,
    start: std::time::Instant,
) -> axum::response::Response {
    let id = format!("litegen-img-{}", Uuid::new_v4());
    let model = validated.schema.id.clone();
    let provider = late.provider.clone();
    let org_id = key_ctx.and_then(|c| c.org_id.clone());
    let app_id = key_ctx.and_then(|c| c.app_id.clone());
    let latency = start.elapsed().as_millis() as i64;
    let db = state.db.clone();
    if let Err(e) = db
        .log_request(&id, &model, &provider, "pending", "image", late.price, latency, None, validated.request.base.metadata.as_ref(), org_id.as_deref(), app_id.as_deref())
        .await
    {
        tracing::warn!(generation_id = %id, error = %e, "failed to log the late image request");
    }
    // The request, for the Logs trace, as a video's submit keeps it: the
    // output is the generation's once the poller delivers it.
    let artifact = RequestArtifact {
        request_id: id.clone(),
        media_type: "image".to_string(),
        prompt: Some(validated.request.base.prompt.clone()),
        negative_prompt: validated.request.base.negative_prompt.clone(),
        params_json: serde_json::to_value(extras).ok(),
        refs_meta_json: build_refs_meta(&validated.request.base.reference_images),
        output_kind: "url".to_string(),
        output_value: None,
        output_mime: None,
        output_truncated: false,
        error_message: None,
        created_at: chrono::Utc::now(),
        org_id: org_id.clone(),
        app_id: app_id.clone(),
    };
    if let Err(e) = db.insert_request_artifact(&artifact).await {
        tracing::warn!(generation_id = %id, error = %e, "failed to store the late image's request artifact");
    }
    crate::management::enforce::attribute(&db, &id, &attributed).await;
    let inserted = db
        .insert_generation(&id, key_ctx.and_then(|c| c.key_id).as_ref(), &model, &provider, "image", Some(&late.job), late.price, org_id.as_deref(), app_id.as_deref())
        .await;
    // Charged now, as a video submit is; a job litegen could not record is
    // charged nothing, and its caller hears the timeout it would have.
    let charge = if inserted.is_ok() { late.price } else { 0.0 };
    settle_quota(state, reserved, charge).await;
    let charged_to = limits.charged_to();
    limits.settle(state, charge).await;
    if let Err(e) = inserted {
        tracing::error!(generation_id = %id, error = %e, "a late image's row could not be written");
        let _ = db.update_request_log_status(&id, "failed", Some("generation_record_failed")).await;
        // Its org or app deleted while it ran: the rows it did write go too.
        crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*db, key_ctx, &id, Some(&id), &[]).await;
        return generation_error_response(&crate::proxy::router::ProxyError::VendorTimeout { model, provider, vendor_job_id: Some(late.job) });
    }
    let request = request_record(&validated.request.base, serde_json::to_value(extras).ok(), &validated.ctx);
    let recorded = serde_json::json!({
        "request": request,
        "billing": { "limits": charged_to },
        "vendor_account": late.vendor_account,
        "end_user": attributed.end_user,
        "image_job": { "resume": late.resume, "response_format": late.response_format },
    });
    if let Err(e) = db.merge_generation_metadata_if_active(&id, &recorded).await {
        tracing::warn!(generation_id = %id, error = %e, "failed to record the late image request on its row");
    }
    // Its org or app deleted while it ran: its rows go too, and its caller
    // hears what that of a job litegen couldn't record does.
    if crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*db, key_ctx, &id, Some(&id), &[]).await {
        return generation_error_response(&crate::proxy::router::ProxyError::VendorTimeout { model, provider, vendor_job_id: Some(late.job) });
    }
    let mut resp = match late.prefer {
        Some((_, applied)) => {
            let body = crate::types::ImageGenerationAccepted {
                id: id.clone(),
                object: "image.generation".to_string(),
                status: "processing".to_string(),
                model: model.clone(),
                created: chrono::Utc::now().timestamp(),
            };
            let mut resp = (StatusCode::ACCEPTED, Json(body)).into_response();
            if let Ok(v) = axum::http::HeaderValue::from_str(&format!("/v1/generations/{id}")) {
                resp.headers_mut().insert(axum::http::header::LOCATION, v);
            }
            if let Ok(v) = axum::http::HeaderValue::from_str(&applied) {
                resp.headers_mut().insert("preference-applied", v);
            }
            // What the request dropped, as its 200 would say (N1).
            with_dropped(resp, &validated.dropped)
        }
        None => {
            let e = crate::proxy::router::ProxyError::VendorTimeout { model: model.clone(), provider: provider.clone(), vendor_job_id: Some(late.job.clone()) };
            let body = serde_json::json!({
                "error": {
                    "message": format!("{e}; litegen delivers it to GET /v1/generations/{id} when it finishes"),
                    "type": "vendor_timeout",
                    "code": "vendor_timeout",
                    "retryable": false,
                    "vendor_job_id": late.job,
                    "generation_id": id,
                    "status": "processing",
                }
            });
            (StatusCode::GATEWAY_TIMEOUT, Json(body)).into_response()
        }
    };
    resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
    resp
}

#[cfg(test)]
mod late_route_tests {
    //! Whether a job is delivered late is decided by the provider that took
    //! it (late-route, 2026-11-14): on a model route, the deployment's
    //! adapter, not the model's own. No shipped adapter takes a job it can't
    //! be asked about again for another vendor's model, so this uses a test
    //! vendor that does. tests/late_images_api.rs covers the shipped ones.
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    /// Takes the job and is still running it when litegen stops waiting, but
    /// can't be asked about it again (not `resumable`).
    struct TakesJobsItCannotResume;

    #[async_trait::async_trait]
    impl crate::providers::ImageProvider for TakesJobsItCannotResume {
        fn name(&self) -> &str {
            "held"
        }
        fn configure(&mut self, _config: crate::providers::ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
        async fn generate(
            &self,
            _model: &crate::capabilities::ModelSchema,
            _base: &BaseGenerationRequest,
            extras: &ImageExtras,
            _materialized: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<crate::providers::GenerationOutput, crate::providers::ProviderError> {
            extras.vendor_job.record("held-job-1");
            Err(crate::providers::ProviderError::Timeout { timeout_ms: 0 })
        }
        async fn estimate_cost(
            &self,
            model: &crate::capabilities::ModelSchema,
            _request: &ImageGenerationRequest,
        ) -> Result<CostEstimate, crate::providers::ProviderError> {
            Ok(crate::providers::build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, None))
        }
        async fn health_check(&self) -> crate::providers::HealthCheckResult {
            crate::providers::HealthCheckResult { healthy: true, message: "ok".into(), latency_ms: None }
        }
    }

    /// The app with the mock vendor, which runs jobs it can be asked about
    /// again, and a route sending its `mock/priced-image` to "held".
    async fn app_routed_to_held() -> (axum::Router, Arc<AppState>) {
        app_routed_to("held", Arc::new(TakesJobsItCannotResume)).await
    }

    /// The app with the mock vendor, which runs jobs it can be asked about
    /// again, and a route sending its `mock/priced-image` to `name`, served
    /// by `provider`.
    async fn app_routed_to(name: &str, provider: Arc<dyn crate::providers::ImageProvider>) -> (axum::Router, Arc<AppState>) {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        let mut mock = crate::providers::image::mock::MockProvider::new();
        crate::providers::ImageProvider::configure(&mut mock, Default::default());
        registry.register_mock_image(Arc::new(mock)).await;
        registry.register_image_provider_named(name, provider).await;
        let config = crate::config::AppConfig {
            model_routes: vec![crate::config::ModelRouteConfig {
                model: "mock/priced-image".into(),
                deployments: vec![crate::config::DeploymentConfig { provider: name.into(), weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 }],
                strategy: None,
                cache: None,
            }],
            ..crate::config::AppConfig::default()
        };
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
            async fn delete(&self, _k: &str) -> Result<(), crate::proxy::materializer::MaterializeError> {
                Ok(())
            }
        }
        let mut models = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        models.pop();
        models.push("models");
        let state = Arc::new(AppState {
            router,
            db,
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::from_dir(&models).unwrap()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new(Arc::new(NoTemp), reqwest::Client::new())),
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(8)),
            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        });
        (crate::api::create_router(state.clone()), state)
    }

    #[tokio::test]
    async fn a_routed_job_whose_deployment_cannot_resume_it_gets_no_late_row() {
        let (app, state) = app_routed_to_held().await;
        let req = Request::post("/v1/images/generations")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::json!({ "model": "mock/priced-image", "prompt": "a held lighthouse" }).to_string()))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        let status = resp.status();
        let body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{body}");
        assert_eq!(body["error"]["vendor_job_id"], "held-job-1", "{body}");
        assert!(body["error"]["generation_id"].is_null(), "nothing can ask the deployment about its job, so no generation is promised: {body}");
        assert!(state.db.list_active_generations(10).await.unwrap().is_empty(), "no row for the poller to ask the wrong vendor about");
    }

    /// The mock vendor, counting how often it is asked whether it could
    /// deliver a job late (`resumable`).
    struct CountsResumeAsks {
        inner: crate::providers::image::mock::MockProvider,
        asks: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl crate::providers::ImageProvider for CountsResumeAsks {
        fn name(&self) -> &str {
            "counted"
        }
        fn configure(&mut self, _config: crate::providers::ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool {
            true
        }
        async fn generate(
            &self,
            model: &crate::capabilities::ModelSchema,
            base: &BaseGenerationRequest,
            extras: &ImageExtras,
            materialized: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<crate::providers::GenerationOutput, crate::providers::ProviderError> {
            crate::providers::ImageProvider::generate(&self.inner, model, base, extras, materialized).await
        }
        async fn estimate_cost(
            &self,
            model: &crate::capabilities::ModelSchema,
            request: &ImageGenerationRequest,
        ) -> Result<CostEstimate, crate::providers::ProviderError> {
            crate::providers::ImageProvider::estimate_cost(&self.inner, model, request).await
        }
        async fn health_check(&self) -> crate::providers::HealthCheckResult {
            crate::providers::ImageProvider::health_check(&self.inner).await
        }
        fn resumable(&self, _model: &crate::capabilities::ModelSchema) -> bool {
            self.asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        }
    }

    /// litegen-47's review of 11-14: whether every deployment could deliver a
    /// job late matters only to a caller who asked not to wait (`Prefer`), and
    /// asking builds an adapter per deployment (one per org credential).
    #[tokio::test]
    async fn a_call_without_prefer_never_asks_a_deployment_whether_it_could_deliver_late() {
        let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut inner = crate::providers::image::mock::MockProvider::new();
        crate::providers::ImageProvider::configure(&mut inner, Default::default());
        let (app, _state) = app_routed_to("counted", Arc::new(CountsResumeAsks { inner, asks: asks.clone() })).await;
        let req = Request::post("/v1/images/generations")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::json!({ "model": "mock/priced-image", "prompt": "a counted lighthouse" }).to_string()))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(asks.load(std::sync::atomic::Ordering::SeqCst), 0, "no `Prefer` header, so no deployment needs asking");
    }
}
