use super::*;
use crate::api::errors::error;
use crate::management::enforce::{admit, may_use, slots_of, Asked};
use crate::proxy::router::{MakeReady, NotReady, Reading, ReadyVideo};

#[async_trait::async_trait]
impl MakeReady<VideoGenerationRequest, ReadyVideo> for ForAnotherRow<'_> {
    async fn make_ready(&self, reading: &Reading<VideoGenerationRequest>) -> Result<ReadyVideo, NotReady> {
        let (schema, request) = (&*reading.schema, &reading.request);
        let materialized = self.fetched(self.references(schema, &request.base.reference_images, &reading.references)).await?;
        Ok(ReadyVideo { extras: crate::api::middleware::validator::video_extras(schema, request, None), materialized })
    }
}

/// POST /v1/videos/generations — Start video generation.
#[utoipa::path(
    post,
    path = "/v1/videos/generations",
    request_body = VideoGenerationRequest,
    params(
        ("X-Litegen-End-User" = Option<String>, Header, description = "Your own customer the request is for: 1 to 256 characters, in UTF-8. Its block, budget and file rules apply, and its spend is reported (docs/management-api.md)."),
        ("X-Litegen-Tags" = Option<String>, Header, description = "Comma-separated tags for spend reports: at most 20, each at most 64 characters, in UTF-8."),
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key, and neither does a failure that may pass and of which the vendor made nothing (`retryable` is true): send that again with the same key."),
        ("X-Litegen-Keep-Outputs" = Option<String>, Header, description = "`false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). A request can keep less than its app does, never more; any other value is a 400 `invalid_keep_outputs_header`."),
    ),
    responses(
        (status = 200, description = "Video generation started", body = VideoGenerationResponse,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
            )),
        (status = 400, description = "Bad request", body = ErrorResponse),
        (status = 402, description = "`quota_exceeded` / `budget_exceeded`: the key's quota, or a budget the request counts against, doesn't cover it.", body = ErrorResponse),
        (status = 403, description = "`model_not_allowed`: the org, the app or a limit doesn't allow the model. `end_user_blocked`: the end user is blocked. Both before anything the request names is read.", body = ErrorResponse),
        (status = 429, description = "`rate_limit_exceeded`: a requests-per-minute limit (`Retry-After` is set). `parallel_limit_exceeded`: as many requests in flight as a limit allows. Or the vendor's own rate limit, retryable.", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 422, description = "A `source_video` or reference generation litegen can't use: unreadable, too large, or a format the model doesn't take. Or the files the request names are together more than litegen holds for one request (`source_too_large`; docs/gateway-settings.md).", body = ErrorResponse),
        (status = 502, description = "Provider error", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent, since the vendor may still run and bill the job; `vendor_job_id` names it when the vendor had accepted one. Nor is it to be sent again: `retryable` is false, and so is the header `x-should-retry`, which OpenAI's SDKs obey.", body = ErrorResponse),
        (status = 500, description = "`generation_record_failed`: the vendor accepted the job but litegen could not record it, so it has no id to poll; `vendor_job_id` names the vendor's job. A retry with the same `Idempotency-Key` gets this answer, not a second job.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
        (status = 503, description = "`source_unavailable`: a file the request names, a generation's or an upload, can't be read from its storage just now, or an image can't be stored for a vendor that takes only links; try again (`Retry-After` is set). `server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies, and files that requests name, as it may; retry shortly (`Retry-After` is set). `circuit_open`: the model keeps failing at every vendor the request may go to, so none was called; retry once the first one's circuit breaker closes (`Retry-After` says when). `route_rate_limited`: every deployment of the model's route has been sent as many requests as it may this minute (`rpm_limit`); `Retry-After` says when to retry.", body = ErrorResponse),
    ),
    tag = "Videos"
)]
pub async fn generate_video(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    mut validated: ValidatedVideo,
) -> impl IntoResponse {
    // A stored generation named as an input is read only if the operator's
    // `file_access` hook allows it, as on the file route (SEC-FILEHOOK).
    let gate = FileGate::of(&chain, &headers);
    let start = std::time::Instant::now();
    // Refused before anything runs. The decision is taken now and saved on
    // the row, so whichever observer sees the video finish honours it.
    let keep_header = match crate::access::keep_header(&headers) {
        Ok(h) => h,
        Err(e) => return keep_header_rejection(&e),
    };
    let keep = crate::access::keeps_outputs(
        &crate::access::policy_for(&state, key_ctx.as_ref().and_then(|c| c.app_id.as_deref())).await,
        keep_header,
    );

    // The org's own credentials (BYO), first as for an image.
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema.provider, &validated.plan).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // What its limits refuse is refused before anything it names is read.
    let keys = state.router.keys_over(&mut validated.plan, &validated.schema, &org_creds).await;
    let asked = Asked { model_id: &validated.schema.id, costs: costs_something(&validated.schema, validated.plan.dearest().of_all()), keys };
    let admitted = match admit(&state, key_ctx.as_ref(), &attribution, asked).await {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let org_creds = if admitted.own_keys_only() { state.router.own_keys_alone(&mut validated.plan, &validated.schema, org_creds).await } else { org_creds };
    // No vendor would be reached: refused before anything it names is
    // read, as for images (FU-ROUTE).
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }

    let sent = &validated.request.base.reference_images;
    let reading = ready_references(&state, key_ctx.as_ref(), &validated.schema, sent, &validated.ctx, &gate);
    let materialized = match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), reading).await {
        Ok(m) => m,
        Err(resp) => return resp,
    };

    // Keeping nothing hands out the vendor's own link: a model whose vendor
    // returns only bytes (or a link only it can read) has none, so the
    // request is refused now, before the vendor runs and bills it. On a
    // model route, every deployment that may take the job is asked.
    if !keep && !state.router.video_hands_out_links(&validated.schema, &validated.plan, &org_creds).await {
        return validation_rejection_with_code(
            "keep_outputs_unsupported",
            &format!(
                "'{}' returns its video as bytes, with no link litegen could hand out: keeping nothing needs a model that hands out the vendor's link",
                validated.schema.id
            ),
            &validated.schema.id,
        );
    }
    // 3D doc §5: a video operation's source, read and measured before
    // anything is reserved.
    let reading = resolve_source_video(&state, key_ctx.as_ref(), &validated, org_creds.has(&validated.schema.provider), &gate);
    let source = match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), reading).await {
        Ok(source) => source,
        Err(resp) => return resp,
    };
    if let Some(clip) = &source {
        let room = &validated.ctx.room;
        if state.router.video_inlines_source(&validated.schema, &validated.plan, &org_creds).await && room.in_json(clip.bytes.len()).is_err() {
            return source_refusal(&crate::proxy::model3d_source::SourceError::Busy, "source_video", &validated.schema.id).into_response();
        }
    }
    // Built with it: an edit runs as long as the clip it is given, and is
    // priced so.
    let extras = crate::api::middleware::validator::video_extras(&validated.schema, &validated.request, source);
    validated.plan.price_with(&validated.schema, &validated.request.base, &extras);

    // This request's own price (3D doc §3G): what the quote said and the
    // charge will take, or on a model route the most any of the deployments it
    // may go to costs. Held on the key's quota and on every budget before a
    // vendor is called; settled to the actual cost, or given back when nothing
    // came of it.
    let dearest = validated.plan.dearest().each(|usd| charged_price(&state, usd));
    let mut limits = match admitted.reserve(&state, dearest).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let org_creds = if limits.own_keys_only() { state.router.own_keys_alone(&mut validated.plan, &validated.schema, org_creds).await } else { org_creds };
    let attributed = limits.attribution();

    let segments = plan_segments(&validated.schema, &extras);
    let another = ForAnotherRow { state: &state, key_ctx: key_ctx.as_ref(), gate: &gate, sent: &validated.request.base.reference_images, ctx: &validated.ctx, place: &validated.place };
    let call = crate::proxy::router::VideoCall {
        schema: &validated.schema,
        base: &validated.request.base,
        extras: &extras,
        materialized: &materialized,
        plan: &validated.plan,
        ready: &another,
    };
    match state.router.submit_video(call, &org_creds).await {
        Ok(mut response) => {
            response.segments = segments.clone();
            response.metadata = validated.request.base.metadata_map();
            let latency = start.elapsed().as_millis() as i64;
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);

            let id = response.id.clone();
            let vendor_job = state.router.get_provider_job_id(&id).await;
            let vendor_key = state.router.get_vendor_key(&id).await;
            let mut metadata = serde_json::json!({});
            if !keep {
                metadata["keep_outputs"] = false.into();
            }
            if let Some(segments) = &segments {
                metadata["segments"] = serde_json::json!(segments);
            }
            let job = SubmittedJob {
                id: &id,
                media_type: "video",
                model: &response.model,
                provider: &response.provider,
                vendor_model: validated.plan.chosen_row().map(|row| row.id.as_str()),
                vendor_job: vendor_job.as_deref(),
                // That of the credential the deployment that took it used
                // (BYO-ROUTE: the org's key for that deployment's own provider,
                // else the gateway's), not the model provider's: a chained
                // operation hands the vendor this job's id only when it runs
                // on the same account.
                vendor_account: &vendor_account(key_ctx.as_ref(), org_creds.has(&response.provider)),
                vendor_key: vendor_key.as_deref(),
                cost,
                latency_ms: latency,
                base: &validated.request.base,
                ctx: &validated.ctx,
                params: serde_json::to_value(&extras).ok(),
                metadata,
            };
            if let Err(err) = record_submitted(&state, key_ctx.as_ref(), job, limits).await {
                tracing::error!(generation_id = %id, error = %err, "video row could not be written; failing the submit");
                // Nothing will ever poll this job: let it go here, and stop it
                // at the vendor (best effort), as the 3D path does.
                if let Some((handle, vendor)) = state.router.take_video_job(&id).await {
                    let key = crate::providers::JobKey::recorded(vendor_key.as_deref());
                    tokio::spawn(async move {
                        if let Err(e) = key.scope(vendor.cancel(&handle)).await {
                            tracing::warn!(error = %e, "could not cancel an unrecorded video job at the vendor");
                        }
                    });
                }
                return generation_record_failed_response(&id, vendor_job.as_deref());
            }
            let mut resp = (StatusCode::OK, Json(response)).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            if let Some((k, v)) = dropped_header(&validated.plan.dropped(&validated.dropped)) {
                resp.headers_mut().insert(k, v);
            }
            resp
        }
        Err(e) => {
            // Nothing was delivered — release the reservation.
            let price = charged_price(&state, validated.plan.chosen_usd());
            limits.settle(&state, charge_of_failure(&e, &org_creds, validated.plan.chosen_provider().unwrap_or(&validated.schema.provider), price)).await;
            failed_generation(&state, key_ctx.as_ref(), FailedGeneration {
                what: "Video generation",
                id_prefix: "litegen-vid",
                media_type: "video",
                schema: &validated.schema,
                latency_ms: start.elapsed().as_millis() as i64,
                error: &e,
                prompt: Some(&validated.request.base.prompt),
                metadata: validated.request.base.metadata.as_ref(),
                attributed: &attributed,
            })
            .await
        }
    }
}

/// GET /v1/videos/{id} — Poll the status of an in-flight video generation.
#[utoipa::path(
    get,
    path = "/v1/videos/{id}",
    params(("id" = String, Path, description = "Video generation ID")),
    responses(
        (status = 200, description = "Current status", body = VideoGenerationResponse),
        (status = 400, description = "`provider_not_configured`: the provider this job runs on has no key here any more", body = ErrorResponse),
        (status = 403, description = "Forbidden (no active org, or read:own boundary)", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "Videos"
)]
pub async fn get_video_status(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<String>,
) -> impl IntoResponse {
    // Tenant scope: require an active org, and the job's row must belong to
    // it (→ 404 otherwise). A job with no row answers 404 too (SEC-INMEM).
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return no_active_org_response(),
    };
    // Read once: a row that cannot be read is an error, never a pass to the
    // router's in-flight job, which may be another tenant's.
    let row = match state.db.get_generation(&id).await {
        Ok(row) => row.map(crate::types::Generation::while_it_is_asked_about),
        Err(e) => {
            error!(generation_id = %id, error = %e, "could not read the video row");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "the generation could not be read; retry shortly");
        }
    };
    // No row, no tenant to check: the job is no one's (SEC-INMEM). Both
    // submits write the row before they answer (L2) and forget a job whose
    // row they couldn't write, so a tracked job without one belongs to a
    // deleted org or app. It answers as another org's does, and is let go.
    let Some(gen) = row.as_ref() else {
        state.router.forget_video_job(&id).await;
        return error(StatusCode::NOT_FOUND, "generation_not_found", "Generation not found");
    };
    if gen.org_id.as_deref() != Some(ctx_org) {
        return error(StatusCode::NOT_FOUND, "generation_not_found", "Generation not found");
    }
    // Read:own boundary (same as get_generation).
    if let Err(resp) = authorize_generation_for_session(
        &state, key_ctx.as_ref(), &id,
        crate::auth::permissions::Permission::GenerationReadAny,
        crate::auth::permissions::Permission::GenerationReadOwn,
        "generation:read:own",
    ).await {
        return resp;
    }
    // A terminal row is the decided outcome: answer from it. A cancel drops
    // the router's job, so without this every poll after a cancel answered
    // 404 "video job not found" for a generation that exists and is
    // `cancelled`. Release the router entry too, as the 3D path does.
    if gen.media_type == "video" && gen.status.is_terminal() {
        state.router.forget_video_job(&id).await;
        return answer_video(&state, key_ctx.as_ref(), gen).await;
    }
    // Kept or not as the request decided at submit (`metadata.keep_outputs`).
    let keep = crate::access::row_keeps_outputs(gen.metadata.as_ref());
    // Keep a finished video in the tenant's own bucket, as the poller does.
    let (app_store, app_prefix) = match gen.app_id.as_deref().filter(|_| keep) {
        Some(app_id) => match app_store_for_writing(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(&state), app_id).await {
            Ok(found) => found.map_or((None, None), |(s, p)| (Some(s), p)),
            // Its bucket is down and litegen's store may not stand in: the
            // video waits, as the row says.
            Err(reason) => {
                tracing::warn!(generation_id = %id, reason = %reason, "a finished video has nowhere to be kept yet");
                return answer_video(&state, key_ctx.as_ref(), gen).await;
            }
        },
        None => (None, None),
    };
    let polling = poll_video_job(state.clone(), gen.clone(), app_store, app_prefix, keep);
    match crate::proxy::delivery_lease::client_poll(polling).await {
        Some(Ok(VideoPoll::Seen { mut resp, kept })) => {
            if resp.video_url.is_some() {
                presenter_for(&state, key_ctx.as_ref(), &FileOwner::of(gen)).await.present_video(&mut resp, &kept).await;
            }
            (StatusCode::OK, Json(*resp)).into_response()
        }
        Some(Ok(VideoPoll::Ended(row))) => answer_video(&state, key_ctx.as_ref(), &row).await,
        Some(Err(e)) if gen.media_type != "video" => generation_error_response(state.mode, &e, None),
        // The vendor could not be asked, or a stop cut the poll: the row stands.
        _ => answer_video(&state, key_ctx.as_ref(), gen).await,
    }
}

/// What a client's poll of a video job found.
enum VideoPoll {
    /// The job as its vendor reports it, with the files this poll kept.
    Seen { resp: Box<VideoGenerationResponse>, kept: Vec<crate::types::GenerationAsset> },
    /// Another observer had ended it: its row, which is the answer.
    Ended(Box<crate::types::Generation>),
}

/// Ask `gen`'s vendor about its job for a client. The first poll to see it end
/// keeps the video when `keep` says so, in `app_store` when its app has a store
/// of its own, and writes its end.
async fn poll_video_job(
    state: Arc<AppState>,
    gen: crate::types::Generation,
    app_store: Option<Arc<dyn crate::proxy::storage::ImageStorage>>,
    app_prefix: Option<String>,
    keep: bool,
) -> Result<VideoPoll, crate::proxy::router::ProxyError> {
    use crate::db::JobEnded;
    use crate::proxy::poller::{finish_generation, Ending, Notify, Stored};
    let store = app_store.clone().unwrap_or_else(|| state.router.model3d_store.clone());
    let job = crate::proxy::delivery_lease::Delivery { db: &state.db, id: &gen.id, org_id: gen.org_id.as_deref() };
    // The claim, when this poll kept a finished video, is held until its end is
    // written: no other observer keeps it again in between.
    let crate::proxy::router::PolledVideo { mut resp, assets, claim, failure } = state.router.get_video_status_claimed(job, app_store, app_prefix.as_deref(), keep).await?;
    // `created` is when the job was submitted, on every read: the row's; an
    // operation's segments are its plan, recorded at submit.
    resp.created = gen.created_at.timestamp();
    resp.segments = gen.metadata.as_ref().and_then(|m| serde_json::from_value(m.get("segments")?.clone()).ok());
    resp.metadata = gen.request_metadata();
    // This poll ends the job when it is the first to see it end, as the poller
    // would: the row is what answers from now on (L3).
    if resp.status.is_terminal() {
        let (wh_client, presenting) = (crate::proxy::webhook::webhook_client(state.mode), crate::access::present::Presenting::of(&state));
        let notify = Notify { wh_client: &wh_client, mode: state.mode, presenting: Some(&presenting) };
        let ending = Ending {
            status: resp.status,
            progress: Some(resp.progress as i32),
            result_url: resp.video_url.clone(),
            failure,
            metadata: assets.clone(),
            stored: assets.as_ref().filter(|_| keep).map(|_| Stored { store, urls: resp.video_url.iter().cloned().collect() }),
            claim,
            yields: false,
        };
        match finish_generation(&state.db, &notify, &gen, ending).await {
            Ok(JobEnded::Here { refunded_usd, .. }) if refunded_usd > 0.0 => resp.usage = Some(usage_from_row_cost(0.0)),
            // Another observer decided first: that is the answer.
            Ok(JobEnded::Before(row)) => return Ok(VideoPoll::Ended(row)),
            Ok(_) => {}
            Err(e) => tracing::warn!(generation_id = %gen.id, error = %e, "failed to persist the video outcome"),
        }
    }
    let kept = assets.as_ref().and_then(|m| m.get("assets")).and_then(|a| serde_json::from_value(a.clone()).ok()).unwrap_or_default();
    Ok(VideoPoll::Seen { resp: Box::new(resp), kept })
}

/// A video generation answered from its row, its URL as the caller may use it.
async fn answer_video(state: &AppState, key_ctx: Option<&KeyContext>, gen: &crate::types::Generation) -> axum::response::Response {
    let mut resp = video_response_from_row(gen);
    if resp.video_url.is_some() {
        presenter_for(state, key_ctx, &FileOwner::of(gen)).await.present_video(&mut resp, &generation_assets(gen)).await;
    }
    (StatusCode::OK, Json(resp)).into_response()
}

/// A video generation answered from its row: the decided outcome, once the
/// router has let go of the job.
fn video_response_from_row(gen: &crate::types::Generation) -> VideoGenerationResponse {
    VideoGenerationResponse {
        video_url_expires_at: None,
        id: gen.id.clone(),
        status: gen.status,
        model: gen.model.clone(),
        provider: gen.provider.clone(),
        video_url: gen.result_url.clone(),
        progress: gen.progress.clamp(0, 100) as u8,
        error: gen.error_message.clone(),
        usage: Some(usage_from_row_cost(gen.cost_usd)),
        created: gen.created_at.timestamp(),
        media: gen.metadata.as_ref().and_then(crate::types::VideoMedia::from_assets),
        segments: gen.metadata.as_ref().and_then(|m| serde_json::from_value(m.get("segments")?.clone()).ok()),
        metadata: gen.request_metadata(),
    }
}

/// What a video operation's finished clip will hold, stretch by stretch,
/// from the request and its source (3D doc §5): litegen splices nothing, so
/// this is what the model's documented behaviour makes.
fn plan_segments(schema: &crate::capabilities::ModelSchema, extras: &VideoExtras) -> Option<Vec<crate::types::VideoSegment>> {
    use crate::capabilities::{ExtendOutput, ModelTask, ParamSpec};
    use crate::types::{SegmentOrigin::*, VideoSegment};
    let source = extras.source.as_ref()?;
    let d = source.duration_s;
    let seg = |start_s: f64, end_s: f64, origin| VideoSegment { start_s, end_s, origin };
    let window = |r: crate::types::TimeRange| {
        [seg(0.0, r.start_s, Source), seg(r.start_s, r.end_s, Generated), seg(r.end_s, d, Source)]
            .into_iter()
            .filter(|s| s.end_s > s.start_s)
            .collect::<Vec<_>>()
    };
    match schema.task {
        ModelTask::Extend => {
            let add = extras.duration_seconds;
            let full = !matches!(schema.params.get("source_video"), Some(ParamSpec::SourceVideo(s)) if s.extend_output == Some(ExtendOutput::Added));
            Some(match (full, extras.direction.as_deref()) {
                (false, _) => vec![seg(0.0, add, Generated)],
                (true, Some("backward")) => vec![seg(0.0, add, Generated), seg(add, add + d, Source)],
                (true, _) => vec![seg(0.0, d, Source), seg(d, d + add, Generated)],
            })
        }
        ModelTask::Retake => extras.time_range.map(window),
        ModelTask::VideoEdit => Some(extras.time_range.map(window).unwrap_or_else(|| vec![seg(0.0, d, Generated)])),
        _ => None,
    }
}

/// POST /v1/videos/cost — Estimate cost for video generation.
///
/// Runs the same validation as the matching generation route and calls no
/// vendor: a body this refuses, the generation refuses too, and so it does a
/// model the caller may not use. It asks for no budget and no quota: anybody
/// may ask what something costs. A model whose price follows its
/// `source_video` (its rules read `source_seconds`) is quoted by the clip
/// itself, read as the generation reads it.
#[utoipa::path(
    post,
    path = "/v1/videos/cost",
    request_body = VideoGenerationRequest,
    responses(
        (status = 200, description = "Cost estimate. On a model route, the price of the deployment a request would go to first: `breakdown.model` is the model that one runs, and a fallback costs what its own does.", body = CostEstimate,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Bad request (validation failed)", body = ErrorResponse),
        (status = 404, description = "`source_not_found`: the `source_video` this price follows isn't one the caller can read.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 409, description = "`source_not_ready`: the `source_video` this price follows is a generation that hasn't finished.", body = ErrorResponse),
        (status = 422, description = "The `source_video` this price follows is no use to the model. `source_format_unsupported`: it can't be measured, or is of a length the model doesn't take. `source_too_large`: it is over the size the model takes. `source_unreachable`: nothing can be read from its URL.", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
        (status = 429, description = "`parallel_limit_exceeded`: as many requests as a limit allows are in flight, and a quote that reads its clip is one of them.", body = ErrorResponse),
        (status = 503, description = "`source_unavailable`: the `source_video` this price follows can't be read from its storage just now; try again (`Retry-After` is set). `server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies, and files that requests name, as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Videos"
)]
pub async fn estimate_video_cost(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    mut validated: ValidatedVideo,
) -> impl IntoResponse {
    let held_to = match may_use(&state, key_ctx.as_ref(), None, &validated.schema.id).await {
        Ok(held_to) => held_to,
        Err(resp) => return resp,
    };
    // Served exactly where the generation is (FU-ROUTE).
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema.provider, &validated.plan).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }
    // The clip is read only where the price needs it. Nobody pays for that, so
    // it is one of its caller's requests in flight, as a generation is.
    if crate::capabilities::pricing::priced_by_source(&validated.schema) {
        let _in_flight = match slots_of(&state, &held_to).await {
            Ok(slots) => slots,
            Err(resp) => return resp,
        };
        let (own_key, gate) = (org_creds.has(&validated.schema.provider), FileGate::of(&chain, &headers));
        let source = match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), resolve_source_video(&state, key_ctx.as_ref(), &validated, own_key, &gate)).await {
            Ok(source) => source,
            Err(resp) => return resp,
        };
        let extras = crate::api::middleware::validator::video_extras(&validated.schema, &validated.request, source);
        validated.plan.price_with(&validated.schema, &validated.request.base, &extras);
    }
    let org_creds = match keys_to_quote(&state, key_ctx.as_ref(), &mut validated.plan, &validated.schema, org_creds).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match state.router.quote_video(&validated.schema, &validated.request, &validated.plan, &org_creds).await {
        Ok(estimate) => with_dropped((StatusCode::OK, Json(estimate)).into_response(), &validated.plan.dropped(&validated.dropped)),
        Err(e) => {
            generation_error_response(state.mode, &e, None)
        }
    }
}
