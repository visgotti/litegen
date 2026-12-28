use super::*;
use crate::config::Mode;
use crate::db::{until_it_stands, SoFar};
use std::time::Duration;

/// The request as its generation row records it (PixelGenie L2): enough to
/// audit the job and run it again, with each reference image identified by
/// its SHA-256 and size, never by its bytes. A URL reference keeps its URL.
pub(crate) fn request_record(
    base: &crate::types::BaseGenerationRequest,
    params: Option<serde_json::Value>,
    ctx: &crate::proxy::materializer::MaterializeContext,
) -> serde_json::Value {
    use base64::Engine;
    use sha2::Digest;
    // Every inline reference decoded and hashed: off the async workers (P15).
    let ref_bytes: usize = base
        .reference_images
        .iter()
        .map(|r| match r.kind {
            crate::types::RefImageKind::Base64 => r.value.len(),
            crate::types::RefImageKind::Blob => ctx.blob_parts.get(&r.value).map_or(0, |(bytes, _)| bytes.len()),
            _ => 0,
        })
        .sum();
    let refs: Vec<serde_json::Value> = crate::util::blocking::cpu_heavy(ref_bytes, || {
        base.reference_images
            .iter()
            .map(|r| {
                let digest = |bytes: &[u8]| {
                    serde_json::json!({
                        "sha256": hex::encode(sha2::Sha256::digest(bytes)),
                        "bytes": bytes.len(),
                    })
                };
                let mut entry = match r.kind {
                    crate::types::RefImageKind::Url => serde_json::json!({ "url": r.value }),
                    crate::types::RefImageKind::Generation => serde_json::json!({ "generation_id": r.value }),
                    crate::types::RefImageKind::Upload => serde_json::json!({ "upload_id": r.value }),
                    crate::types::RefImageKind::Base64 => {
                        let raw = r.value.split_once(";base64,").map(|(_, b)| b).unwrap_or(&r.value);
                        match base64::engine::general_purpose::STANDARD.decode(raw.trim()) {
                            Ok(bytes) => digest(&bytes),
                            Err(_) => serde_json::json!({ "undecodable": true }),
                        }
                    }
                    crate::types::RefImageKind::Blob => match ctx.blob_parts.get(&r.value) {
                        Some((bytes, _)) => digest(bytes),
                        None => serde_json::json!({ "part": r.value }),
                    },
                };
                entry["role"] = serde_json::json!(r.role);
                entry["type"] = serde_json::to_value(r.kind).unwrap_or(serde_json::Value::Null);
                entry
            })
            .collect()
    });
    serde_json::json!({
        "model": base.model,
        "prompt": base.prompt,
        "negative_prompt": base.negative_prompt,
        "seed": base.seed,
        "n": base.n,
        "strict": base.strict,
        "params": params,
        "extra": base.extra,
        "reference_images": refs,
        "metadata": base.metadata,
    })
}

/// The vendor account a job runs on, as its row records it
/// (`metadata.vendor_account`): the org's (`org:{org_id}`) when it runs `on` the
/// org's own key, else the gateway's. A vendor knows a job on the account that
/// made it alone, so the poller asks about it with that account's key.
pub(in crate::api::handlers) fn vendor_account(key_ctx: Option<&KeyContext>, on_the_orgs_key: bool) -> String {
    match key_ctx.and_then(|c| c.org_id.as_deref()).filter(|_| on_the_orgs_key) {
        Some(org) => format!("org:{org}"),
        None => GATEWAYS_ACCOUNT.to_string(),
    }
}

/// [`vendor_account`] of a job on the gateway's own key.
const GATEWAYS_ACCOUNT: &str = "platform";

/// A job a vendor has taken, as its submit hands it to [`record_submitted`].
pub(in crate::api::handlers) struct SubmittedJob<'a> {
    pub(in crate::api::handlers) id: &'a str,
    pub(in crate::api::handlers) media_type: &'static str,
    pub(in crate::api::handlers) model: &'a str,
    /// The provider that took it: on a model route, the deployment's.
    pub(in crate::api::handlers) provider: &'a str,
    /// The row a route's deployment ran in place of `model`, if it runs one of
    /// its own: the poller asks the vendor about the job by that one's name
    /// ([`vendor_model`](crate::types::Generation::vendor_model)).
    pub(in crate::api::handlers) vendor_model: Option<&'a str>,
    /// The vendor's own id for it, which the poller asks about.
    pub(in crate::api::handlers) vendor_job: Option<&'a str>,
    /// The account it runs on ([`vendor_account`]).
    pub(in crate::api::handlers) vendor_account: &'a str,
    /// Which of the provider's keys took it ([`JobKey::fingerprint`]). The
    /// vendor knows the job on that one's account only, so whoever polls or
    /// cancels it later, on any replica, goes by what the row says.
    ///
    /// [`JobKey::fingerprint`]: crate::providers::JobKey::fingerprint
    pub(in crate::api::handlers) vendor_key: Option<&'a str>,
    pub(in crate::api::handlers) cost: f64,
    pub(in crate::api::handlers) latency_ms: i64,
    pub(in crate::api::handlers) base: &'a crate::types::BaseGenerationRequest,
    pub(in crate::api::handlers) ctx: &'a crate::proxy::materializer::MaterializeContext,
    pub(in crate::api::handlers) params: Option<serde_json::Value>,
    /// What its row records beside what every job's does.
    pub(in crate::api::handlers) metadata: serde_json::Value,
}

/// How long a submit waits for its job's row. A database that starts anew, or whose place another takes, is there again by then.
const A_SUBMIT_WAITS: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });

/// Why a job has no row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::api::handlers) enum Unrecorded {
    /// It can't be written just now. It will be as soon as it can, and the job then goes on as any other: nothing of it was undone.
    NotYet,
    /// It can't be written, as the log says. Its vendor was asked to stop it, and nobody is charged.
    Never,
}

/// Record a job a vendor has taken, and settle what its request reserved: the
/// one way a video, a 3D job and a late image are recorded.
///
/// - Its generation row and its request-log row are written whole, in one
///   transaction ([`DatabaseStore::record_job`]), before the caller learns the
///   id, which it may ask about at once.
/// - They may stand though the database says nothing of it, and while it can't
///   be written they will later: the vendor has the job, and bills it. So they
///   are tried until they stand ([`until_it_stands`]), which the caller waits
///   for a while, and nothing is undone meanwhile.
/// - The reservations are then settled to its cost. A job that can't be
///   recorded (its app was deleted) can't be followed, so its caller is told it
///   failed: it is charged nothing, its log row says `generation_record_failed`,
///   at $0, and `let_go` asks its vendor to stop it.
///
/// It runs to its end on a task a stop waits for, whether or not the caller is
/// still there.
///
/// [`DatabaseStore::record_job`]: crate::db::DatabaseStore::record_job
pub(in crate::api::handlers) async fn record_submitted(
    state: &Arc<AppState>,
    key_ctx: Option<&KeyContext>,
    job: SubmittedJob<'_>,
    mut limits: crate::management::enforce::LimitGuard,
    let_go: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<(), Unrecorded> {
    use crate::db::{JobStart, LoggedRequest, NewJob};
    use crate::management::enforce::Charge;
    let attributed = limits.attribution();
    let charge = Charge::of(job.cost, job.vendor_account == GATEWAYS_ACCOUNT);
    let (org_id, app_id) = (key_ctx.and_then(|c| c.org_id.clone()), key_ctx.and_then(|c| c.app_id.clone()));
    // Who it is charged against is what a refund gives back to (L18), and who
    // it was made for what a `file_access` hook compares. Nulls are left out.
    let every_job = crate::db::merge_metadata(
        None,
        &serde_json::json!({
            "request": request_record(job.base, job.params.clone(), job.ctx),
            "billing": limits.billing(charge),
            "end_user": attributed.end_user,
            "vendor_account": job.vendor_account,
            "vendor_model": job.vendor_model,
            (crate::providers::JobKey::RECORDED_AS): job.vendor_key,
        }),
    );
    let metadata = crate::db::merge_metadata(Some(&every_job), &job.metadata);
    let artifact = RequestArtifact {
        request_id: job.id.to_string(),
        media_type: job.media_type.to_string(),
        prompt: Some(job.base.prompt.clone()),
        negative_prompt: job.base.negative_prompt.clone(),
        params_json: job.params,
        refs_meta_json: build_refs_meta(&job.base.reference_images),
        // The result isn't there yet: it is the generation's.
        output_kind: "url".to_string(),
        output_value: None,
        output_mime: None,
        output_truncated: false,
        error_message: None,
        created_at: chrono::Utc::now(),
        org_id: org_id.clone(),
        app_id: app_id.clone(),
    };
    let (id, model, provider) = (job.id.to_string(), job.model.to_string(), job.provider.to_string());
    crate::api::requests::made(job.id);
    let (media_type, vendor_job, cost, latency_ms) = (job.media_type, job.vendor_job.map(str::to_string), job.cost, job.latency_ms);
    let callers = job.base.metadata.clone();
    let (told, so_far) = tokio::sync::oneshot::channel();
    let written = crate::shutdown::spawn_tracked({
        let (state, key_ctx) = (state.clone(), key_ctx.cloned());
        async move {
            let db = &state.db;
            let row = NewJob {
                id: &id,
                attributed: &attributed,
                model: &model,
                provider: &provider,
                media_type,
                provider_job_id: vendor_job.as_deref(),
                cost_usd: cost,
                org_id: org_id.as_deref(),
                app_id: app_id.as_deref(),
                metadata: &metadata,
                start: JobStart::Submitted { latency_ms, metadata: callers.as_ref() },
            };
            let tell = |so_far| {
                if so_far == SoFar::NotYet {
                    limits.give_up_its_slots();
                }
                // Nobody waits for it any more where the caller has gone.
                _ = told.send(so_far);
            };
            let not_yet = |e: &sqlx::Error| tracing::warn!(generation_id = %id, model, provider, vendor_job_id = vendor_job, cost_usd = cost, error = %e, "a vendor has taken a job that can't be recorded just now; it is tried again until it is");
            let recorded = until_it_stands(A_SUBMIT_WAITS, tell, not_yet, || db.record_job(&row)).await;
            limits.settle(&state, if recorded.is_ok() { charge } else { charge.undelivered() }).await;
            if recorded.is_err() {
                let took = Duration::from_millis(latency_ms.max(0) as u64);
                crate::measures::generation(crate::measures::Ended {
                    media: media_type,
                    provider: &provider,
                    model: &model,
                    status: "failed",
                    took,
                    charged_usd: 0.0,
                });
                let request = LoggedRequest {
                    id: &id,
                    model: &model,
                    provider: &provider,
                    status: "failed",
                    media_type,
                    cost_usd: 0.0,
                    latency_ms,
                    error: Some("generation_record_failed"),
                    metadata: callers.as_ref(),
                    org_id: org_id.as_deref(),
                    app_id: app_id.as_deref(),
                    attributed: Some(&attributed),
                    cache_hit: false,
                };
                if let Err(e) = db.log(&request).await {
                    tracing::warn!(generation_id = %id, error = %e, "failed to log a request whose job could not be recorded");
                }
            }
            _ = describe_what_was_made(db.clone(), artifact).await;
            // Its org or app deleted while the job was submitted: the rows it wrote go
            // too, and a job nothing can poll fails as an unrecorded one does.
            let vanished = crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&**db, key_ctx.as_ref(), &id, Some(&id), &[]).await;
            let why = match recorded {
                Err(e) => e.to_string(),
                Ok(()) if vanished => "its org or app was deleted while the job was submitted".to_string(),
                Ok(()) => return Ok(()),
            };
            tracing::error!(generation_id = %id, media_type, error = %why, "a job has no row: its submit fails, and the vendor is asked to stop it");
            tokio::spawn(let_go);
            Err(Unrecorded::Never)
        }
    });
    if so_far.await == Ok(SoFar::NotYet) {
        return Err(Unrecorded::NotYet);
    }
    written.await.unwrap_or_else(|e| {
        tracing::error!(error = %e, "recording a job stopped");
        Err(Unrecorded::Never)
    })
}

/// Log `request`, whose sender has what was made of it and pays for it, whatever the database says. It has to be there, since the
/// reports of what was spent are read from the log. `tried` is told once it was tried for the first time: the answer waits for
/// that, and no longer.
pub(in crate::api::handlers) async fn log_what_was_made(
    db: &dyn crate::db::DatabaseStore,
    key_ctx: Option<&KeyContext>,
    request: &crate::db::LoggedRequest<'_>,
    tried: tokio::sync::oneshot::Sender<()>,
) {
    let (id, cost_usd) = (request.id, request.cost_usd);
    let mut late = false;
    let tell = |so_far| {
        late = so_far == SoFar::NotYet;
        // Nobody waits for it any more where the caller has gone.
        _ = tried.send(());
    };
    let not_yet = |e: &sqlx::Error| tracing::warn!(request_id = %id, cost_usd, error = %e, "a request that was made can't be logged just now; it is tried again until it is");
    match until_it_stands(Duration::ZERO, tell, not_yet, || db.log(request)).await {
        // Its org or app may have been deleted since the request looked.
        Ok(()) if late => _ = crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(db, key_ctx, id, None, &[]).await,
        Ok(()) => {}
        Err(e) => tracing::error!(request_id = %id, cost_usd, error = %e, "a request that was made can't be logged: the reports of what was spent lack it"),
    }
}

/// Store `artifact`, what the log keeps of a request that something was made of, in the same way. What this gives back hears when it
/// was tried for the first time. An image that is nowhere but in it would stay in memory until it is stored, so that is tried once.
pub(in crate::api::handlers) fn describe_what_was_made(db: Arc<dyn crate::db::DatabaseStore>, artifact: RequestArtifact) -> tokio::sync::oneshot::Receiver<()> {
    let (tried, described) = tokio::sync::oneshot::channel();
    crate::shutdown::spawn_tracked(async move {
        let id = &artifact.request_id;
        let not_yet = |e: &sqlx::Error| tracing::warn!(request_id = %id, error = %e, "what the log keeps of a request can't be stored just now; it is tried again until it is");
        let store = || db.insert_request_artifact(&artifact);
        let stored = if artifact.output_kind == "b64" { store().await } else { until_it_stands(Duration::ZERO, |_| _ = tried.send(()), not_yet, store).await };
        if let Err(e) = stored {
            tracing::warn!(request_id = %id, error = %e, "what the log keeps of a request could not be stored");
        }
    });
    described
}

/// A generation that failed before anything was made (E7): what its
/// request-log row says.
pub(crate) struct FailedGeneration<'a> {
    /// What failed, as the server's log says it: `Image generation`.
    pub(crate) what: &'static str,
    /// `litegen-img`, `litegen-vid`, `litegen-3d` or `litegen-seg`: the row's id prefix.
    pub(crate) id_prefix: &'static str,
    pub(crate) media_type: &'static str,
    pub(crate) schema: &'a crate::capabilities::ModelSchema,
    pub(crate) latency_ms: i64,
    pub(crate) error: &'a crate::proxy::router::ProxyError,
    pub(crate) prompt: Option<&'a str>,
    pub(crate) metadata: Option<&'a serde_json::Value>,
    pub(crate) attributed: &'a crate::management::types::Attribution,
}

/// The answer to a generation that failed before anything was made, which names its row in the request log, once that is
/// written ([`log_failed_generation`]). A hosted gateway's customer isn't told what a vendor says of the gateway's own
/// account there; its operator is.
pub(in crate::api::handlers) async fn failed_generation(state: &AppState, key_ctx: Option<&KeyContext>, f: FailedGeneration<'_>) -> axum::response::Response {
    let error = f.error;
    let id = log_failed_generation(state, key_ctx, f).await;
    let operators = state.mode == Mode::SingleTenant || key_ctx.is_some_and(crate::api::middleware::is_platform_admin);
    let theirs = if operators { None } else { error.for_a_customer() };
    generation_error_response(state.mode, theirs.as_ref().unwrap_or(error), Some(&id))
}

/// Log a failed generation (E7), in the server's own log and in the request
/// log, whose id for it is what this gives back: a `failed` row at no cost naming the
/// provider that failed (on a model route, the deployment the error names;
/// otherwise the model's own), its attribution, and an error artifact for the
/// logs' drill-down, both with the error's [`logged_message`], as a customer
/// may read it where the gateway is hosted. Awaited, so the
/// row exists when the answer does (it counts in `/v1/stats` at once); a
/// write that fails is logged, never the request's error. Not for a job
/// litegen couldn't record: its own row says that. The writes run on a
/// tracked task the request waits for, so a request dropped mid-write (a
/// stop's cut) doesn't lose them, and a stop waits for them.
///
/// [`logged_message`]: crate::proxy::router::ProxyError::logged_message
pub(crate) async fn log_failed_generation(state: &AppState, key_ctx: Option<&KeyContext>, f: FailedGeneration<'_>) -> String {
    let id = format!("{}-{}", f.id_prefix, Uuid::new_v4());
    let org_id = key_ctx.and_then(|c| c.org_id.clone());
    let app_id = key_ctx.and_then(|c| c.app_id.clone());
    // Never a panic's text, nor a vendor's words about the gateway's account:
    // the row and its artifact are tenant-readable.
    let theirs = if state.mode == Mode::Hosted { f.error.for_a_customer() } else { None };
    let error = theirs.as_ref().unwrap_or(f.error).logged_message();
    // On a model route, the deployment that failed, as the error names it.
    let provider = f.error.provider().unwrap_or(&f.schema.provider).to_string();
    crate::util::say_at!(
        f.error.log_level(),
        generation_id = %id, model = %f.schema.id, provider = %provider, code = %f.error.code(), error = %f.error,
        "{} failed", f.what
    );
    crate::api::requests::made(&id);
    crate::measures::generation(crate::measures::Ended {
        media: f.media_type,
        provider: &provider,
        model: &f.schema.id,
        status: "failed",
        took: Duration::from_millis(f.latency_ms.max(0) as u64),
        charged_usd: 0.0,
    });
    let (db, model, media_type, latency_ms) = (state.db.clone(), f.schema.id.clone(), f.media_type, f.latency_ms);
    let (metadata, attributed, prompt) = (f.metadata.cloned(), f.attributed.clone(), f.prompt.map(str::to_string));
    let request_id = id.clone();
    let written = crate::shutdown::spawn_tracked(async move {
        let request = crate::db::LoggedRequest {
            id: &id,
            model: &model,
            provider: &provider,
            status: "failed",
            media_type,
            cost_usd: 0.0,
            latency_ms,
            error: Some(&error),
            metadata: metadata.as_ref(),
            org_id: org_id.as_deref(),
            app_id: app_id.as_deref(),
            attributed: Some(&attributed),
            cache_hit: false,
        };
        if let Err(e) = db.log(&request).await {
            tracing::warn!(error = %e, request_id = %id, "failed to log a failed generation");
        }
        let artifact = RequestArtifact {
            request_id: id,
            media_type: media_type.to_string(),
            prompt,
            negative_prompt: None,
            params_json: None,
            refs_meta_json: None,
            output_kind: "error".to_string(),
            output_value: None,
            output_mime: None,
            output_truncated: false,
            error_message: Some(error),
            created_at: chrono::Utc::now(),
            org_id,
            app_id,
        };
        if let Err(e) = db.insert_request_artifact(&artifact).await {
            tracing::warn!(error = %e, "Failed to store error artifact");
        }
    });
    if let Err(e) = written.await {
        tracing::warn!(error = %e, "a failed generation's log writes did not finish");
    }
    // Its org or app deleted while it ran: its rows go too.
    crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx, &request_id, None, &[]).await;
    request_id
}

/// 500 for a submit the vendor accepted but whose row litegen could not write
/// (L2): answering with an id nothing can poll would hand the caller a job it
/// can neither follow nor resume. Where the row will still be written, the
/// answer says so, and names the generation it is for. Marked as having reached
/// the vendor, so a retry with the same `Idempotency-Key` gets this answer back
/// instead of a second billed job.
pub(in crate::api::handlers) fn generation_record_failed_response(why: Unrecorded, id: &str, vendor_job_id: Option<&str>) -> axum::response::Response {
    // The cause (a database error) is in the server log, never the body.
    let mut fields = serde_json::json!({ "vendor_job_id": vendor_job_id, "retryable": false });
    let message = match why {
        Unrecorded::Never => format!("the vendor accepted the job, but litegen could not record generation {id}"),
        Unrecorded::NotYet => {
            fields["generation_id"] = id.into();
            fields["status"] = "processing".into();
            format!("the vendor accepted the job, and litegen can't record it just now: it does as soon as it can, and GET /v1/generations/{id} has it from then on")
        }
    };
    let mut resp = crate::api::errors::error_with(StatusCode::INTERNAL_SERVER_ERROR, "generation_record_failed", &message, fields);
    resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
    resp
}

#[cfg(test)]
mod request_record_tests {
    use super::*;

    /// P15 (timing; run alone): decoding and hashing a request's inline
    /// references holds no async worker. Today a task queued behind it
    /// waited as long as the digest took.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn digesting_a_large_reference_leaves_the_runtime_free() {
        use base64::Engine;
        use sha2::Digest;
        let raw = vec![7u8; 15 * 1024 * 1024];
        let reference = crate::types::ReferenceImage {
            kind: crate::types::RefImageKind::Base64,
            value: base64::engine::general_purpose::STANDARD.encode(&raw),
            role: Some("reference".into()),
            time_s: None,
        };
        let base = crate::types::BaseGenerationRequest {
            prompt: "p".into(),
            model: "m".into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![reference; 4],
            strict: true,
            extra: None,
            metadata: None,
        };
        let ctx = crate::proxy::materializer::MaterializeContext::default();
        let started = std::time::Instant::now();
        let inline = request_record(&base, None, &ctx);
        let alone = started.elapsed();
        assert!(alone >= std::time::Duration::from_millis(200), "too light to show a stall: {alone:?}");
        let (record, stall) = crate::util::blocking::longest_stall_while(async move { request_record(&base, None, &ctx) }).await;
        assert_eq!(record, inline, "the same record, wherever it was made");
        let first = &record["reference_images"][0];
        assert_eq!(first["sha256"], hex::encode(sha2::Sha256::digest(&raw)), "{first}");
        assert_eq!(first["bytes"], raw.len(), "{first}");
        assert!(stall < alone / 4, "the runtime stalled {stall:?} while digesting (the digest alone takes {alone:?})");
    }
}

#[cfg(test)]
mod failed_row_tests {
    use super::*;
    use crate::db::prelude::*;
    use crate::db::sqlite::SqliteDatabase;
    use crate::proxy::router::{ProxyError, VendorError};

    /// The one request-log row `e` leaves when an image of `mock/image-gen`
    /// fails, and its error artifact's text.
    async fn row_for(e: &ProxyError) -> (crate::types::RequestLog, Option<String>) {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let state = crate::api::handlers::tests::tenant_scoping_tests::build_state(db.clone(), crate::config::Mode::SingleTenant, None).await;
        let schema = state.registry.get("mock/image-gen").expect("the mock image model").clone();
        let attributed = crate::management::types::Attribution::default();
        log_failed_generation(
            &state,
            None,
            FailedGeneration {
                what: "Image generation",
                id_prefix: "litegen-img",
                media_type: "image",
                schema: &schema,
                latency_ms: 5,
                error: e,
                prompt: Some("a fox"),
                metadata: None,
                attributed: &attributed,
            },
        )
        .await;
        let (rows, _) = db.get_request_logs(1, 10).await.unwrap();
        assert_eq!(rows.len(), 1, "one failed row");
        let artifact = db.get_request_artifact(&rows[0].id).await.unwrap().and_then(|a| a.error_message);
        (rows[0].clone(), artifact)
    }

    /// Handlers review #7 (the SEC-DBERR class): a router's internal error
    /// carries a panic's text (file, line, the panic's message). The request
    /// log and its error artifact are tenant-readable (`/v1/logs`), so they
    /// keep a fixed text, as the response does; the detail is in the log.
    #[tokio::test]
    async fn a_failed_rows_text_names_no_internal_detail() {
        let e = ProxyError::Internal("mask normalisation stopped: task 7 panicked at src/proxy/x.rs:12".into());
        let (row, artifact) = row_for(&e).await;
        assert_eq!(
            (row.error.as_deref(), artifact.as_deref()),
            (Some("internal server error"), Some("internal server error")),
            "the request log keeps the panic's text"
        );
    }

    /// Handlers review #8: a routed request that failed on another
    /// deployment's vendor names that deployment's provider on its row, as
    /// its error does, not the model's own provider.
    #[tokio::test]
    async fn a_failed_row_names_the_deployment_that_failed() {
        let vendor = VendorError { status: Some(502), code: None, message: "upstream".into() };
        let e = ProxyError::VendorFailed {
            model: "mock/image-gen".into(),
            provider: "fal".into(),
            vendor,
            vendor_job_id: None,
            retryable: true,
            made: Default::default(),
            account: None,
            retry_after_secs: None,
        };
        let (row, _) = row_for(&e).await;
        assert_eq!(row.provider, "fal", "the row names the model's provider, not the deployment that failed");
        let (row, _) = row_for(&ProxyError::Internal("x".into())).await;
        assert_eq!(row.provider, "mock", "an error that names no deployment keeps the model's provider");
    }
}

#[cfg(test)]
mod made_while_the_database_was_away_tests {
    use super::*;
    use crate::db::prelude::*;
    use crate::db::sqlite::SqliteDatabase;
    use tower::ServiceExt as _;

    /// litegen with the mock vendor over a database whose disk is full.
    struct Full {
        app: axum::Router,
        db: Arc<SqliteDatabase>,
    }

    impl Full {
        async fn litegen() -> Self {
            let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
            let state = crate::api::handlers::tests::tenant_scoping_tests::build_state(db.clone(), crate::config::Mode::SingleTenant, None).await;
            let mut config = crate::config::AppConfig::default();
            config.providers.insert("mock".into(), serde_json::from_value(serde_json::json!({ "enabled": true })).unwrap());
            state.router.registry.init_from_config(&config).await;
            let full = Self { app: crate::api::create_router(state), db };
            let (pages,): (i64,) = sqlx::query_as("PRAGMA page_count").fetch_one(full.db.pool()).await.unwrap();
            full.room(pages).await;
            // What is left in the last pages of the log and of the generations is taken first.
            while full.db.log_request(&Uuid::new_v4().to_string(), "m", "p", "completed", "image", 0.0, 1, None, None, None, None).await.is_ok() {}
            while full.db.insert_generation(&Uuid::new_v4().to_string(), None, "m", "p", "image", None, 0.0, None, None).await.is_ok() {}
            full
        }

        async fn room(&self, pages: i64) {
            sqlx::query(&format!("PRAGMA max_page_count = {pages}")).execute(self.db.pool()).await.unwrap();
        }

        async fn ask(&self, method: &str, uri: &str, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
            let body = body.map_or_else(axum::body::Body::empty, |body| axum::body::Body::from(body.to_string()));
            let request = axum::http::Request::builder().method(method).uri(uri).header("content-type", "application/json").body(body).unwrap();
            let answer = self.app.clone().oneshot(request).await.unwrap();
            let status = answer.status();
            let said = axum::body::to_bytes(answer.into_body(), 16 << 20).await.unwrap();
            (status, serde_json::from_slice(&said).unwrap_or_default())
        }

        /// What the log has of requests for `model`.
        async fn logged(&self, model: &str) -> Vec<(String, f64)> {
            let rows = self.db.get_request_logs(1, 10_000).await.unwrap().0;
            rows.into_iter().filter(|row| row.model == model).map(|row| (row.status.to_string(), row.cost_usd)).collect()
        }

        /// What `found` finds, once it does.
        async fn once<T>(found: impl AsyncFn() -> Option<T>) -> T {
            for _ in 0..100 {
                if let Some(found) = found().await {
                    return found;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("it never came");
        }
    }

    /// A picture that is made while the disk is full is handed over all the same, and paid for. Its row in the log, which the
    /// reports of what was spent are read from, was tried once and then gone for good. It is there as soon as there is room. So
    /// is the picture's own, and with it the picture: that was deleted again, and its caller had nothing but what the answer held.
    #[tokio::test]
    async fn a_picture_made_meanwhile_is_kept_and_logged_as_soon_as_it_can_be() {
        let full = Full::litegen().await;
        let picture = serde_json::json!({ "model": "mock/priced-image", "prompt": "a fox", "response_format": "url" });
        let (status, answer) = full.ask("POST", "/v1/images/generations", Some(picture)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let id = answer["id"].as_str().unwrap();
        let shown = &answer["data"][0];
        assert!(shown["url"].is_string() && shown["b64_json"].is_string(), "the link it asked for, and the picture while that leads nowhere yet: {shown}");
        assert!(full.db.get_generation(id).await.unwrap().is_none() && full.logged("mock/priced-image").await.is_empty(), "there is no room");

        full.room(1 << 30).await;
        let row = Full::once(async || full.db.get_generation(id).await.unwrap()).await;
        assert_eq!((row.status, row.cost_usd), (crate::types::GenerationStatus::Completed, 0.1));
        let logged = Full::once(async || Some(full.logged("mock/priced-image").await).filter(|rows| !rows.is_empty())).await;
        assert_eq!(logged, [("completed".to_string(), 0.1)]);
        let (file, said) = full.ask("GET", &format!("/v1/generations/{id}/assets/0"), None).await;
        assert_eq!(file, StatusCode::OK, "{said}");
    }

    /// A clip's vendor has taken the job by the time that it is written down. While that couldn't be, the caller was told that it
    /// failed, and the vendor to stop. Now whoever asked waits a little, and has it.
    #[tokio::test]
    async fn a_job_is_written_down_as_soon_as_it_can_be() {
        let full = Full::litegen().await;
        let clip = serde_json::json!({ "model": "mock/held-video", "prompt": "a fox runs" });
        let there_is_room = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            full.room(1 << 30).await;
        };
        let ((status, answer), ()) = tokio::join!(full.ask("POST", "/v1/videos/generations", Some(clip)), there_is_room);
        assert_eq!(status, StatusCode::OK, "{answer}");
        let row = full.db.get_generation(answer["id"].as_str().unwrap()).await.unwrap().expect("its row, before anybody hears its id");
        assert_eq!((row.status, row.cost_usd), (crate::types::GenerationStatus::Pending, 0.25));
        assert_eq!(full.logged("mock/held-video").await, [("pending".to_string(), 0.25)]);
    }
}
