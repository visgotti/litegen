use super::*;

/// POST /v1/videos/generations — Start video generation.
#[utoipa::path(
    post,
    path = "/v1/videos/generations",
    request_body = VideoGenerationRequest,
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key."),
        ("X-Litegen-Keep-Outputs" = Option<String>, Header, description = "`false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). A request can keep less than its app does, never more; any other value is a 400 `invalid_keep_outputs_header`."),
    ),
    responses(
        (status = 200, description = "Video generation started", body = VideoGenerationResponse,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
            )),
        (status = 400, description = "Bad request", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 422, description = "A `source_video` or reference generation litegen can't use: unreadable, too large, or a format the model doesn't take.", body = ErrorResponse),
        (status = 502, description = "Provider error. `vendor_error`: the vendor failed (its 5xx, or no answer at all); the body's `provider_error` holds the vendor's own status, code and message, `vendor_job_id` the job it had taken, and `retryable` says whether the same request may work later (never once the vendor took the job). `provider_error`: on a model route, no deployment's vendor was called, since some were skipped (a circuit breaker open, a provider not configured) and the rest refused the request; the message names why each did not serve it, and `retryable` is true.", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent, since the vendor may still run and bill the job; `vendor_job_id` names it when the vendor had accepted one.", body = ErrorResponse),
        (status = 500, description = "`generation_record_failed`: the vendor accepted the job but litegen could not record it, so it has no id to poll; `vendor_job_id` names the vendor's job. A retry with the same `Idempotency-Key` gets this answer, not a second job.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set). `circuit_open`: on a model route, every deployment's circuit breaker is open, so no vendor was called; retry once the first one closes (`Retry-After` says when).", body = ErrorResponse),
    ),
    tag = "Videos"
)]
pub async fn generate_video(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    validated: ValidatedVideo,
) -> impl IntoResponse {
    // A stored generation named as an input is read only if the operator's
    // `file_access` hook allows it, as on the file route (SEC-FILEHOOK).
    let gate = FileGate::of(&chain, &headers);
    // The in-flight slot was acquired in the Validated* extractor (before the
    // body was buffered) and is held for this request via `validated._permit`.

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

    let refs = match resolve_generation_refs(&state, key_ctx.as_ref(), &validated.request.base.reference_images, &gate).await {
        Ok(r) => r,
        Err(ChainRefusal::Source(e)) => return reference_error_response(&e, &validated.schema.id),
        Err(ChainRefusal::Hook(refused)) => return refused,
    };
    let materialized = match state.materializer.materialize(
        &validated.schema,
        refs,
        &validated.ctx,
    ).await {
        Ok(m) => m,
        Err(e) => return validation_rejection_response(&e.to_string(), 400, &validated.schema.id),
    };

    // Resolve the calling app's BYO credential for this model's provider (see
    // `generate_image`). Server-side failures early-return a 500.
    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // A model route's deployments get the org's credential for their own
    // providers, looked up the same way (BYO-ROUTE).
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema, app_creds.clone()).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // No vendor would be reached: refused before anything is reserved, as
    // for images (FU-ROUTE).
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }
    // Keeping nothing hands out the vendor's own link: a model whose vendor
    // returns only bytes (or a link only it can read) has none, so the
    // request is refused now, before the vendor runs and bills it. On a
    // model route, every deployment that may take the job is asked.
    if !keep && !state.router.video_hands_out_links(&validated.schema, &org_creds).await {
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
    let source = match resolve_source_video(&state, key_ctx.as_ref(), &validated, app_creds.is_some(), &gate).await {
        Ok(source) => source,
        Err(resp) => return resp,
    };
    // As the preflight read them, with the source read above.
    let extras = crate::api::middleware::validator::video_extras(&validated.schema, &validated.request, source);

    // Reserve the estimated cost against the key's quota BEFORE dispatch, then
    // settle to the actual cost on success / release on failure.
    let charge_key = key_ctx.as_ref().and_then(|c| c.key_id);
    // This request's own price (3D doc §3G): what the quote said and the
    // charge will take.
    let price = charged_price(&state, crate::capabilities::pricing::request_price_usd(
        &validated.schema,
        &validated.request.base,
        &serde_json::to_value(&extras).unwrap_or_default(),
    ));
    let reserved = match reserve_quota(&state, charge_key, price).await {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    // Org/app/member/end-user/key limits (budgets, model allowlists, rpm and
    // parallel caps). Settled alongside the key quota below.
    let mut limits = match crate::management::enforce::begin(
        &state, key_ctx.as_ref(), &attribution, &validated.schema.id, price,
    ).await {
        Ok(g) => g,
        Err(resp) => {
            settle_quota(&state, reserved, 0.0).await;
            return resp;
        }
    };
    let attributed = limits.attribution();

    let segments = plan_segments(&validated.schema, &extras);
    // A job the router can't record is cancelled with the credential of the
    // provider that took it (a route's deployment may be another vendor).
    let cancel_creds_by_provider = org_creds.clone();
    match state.router.generate_video(&validated.schema, &validated.request.base, &extras, &materialized, org_creds).await {
        Ok(mut response) => {
            response.segments = segments.clone();
            response.metadata = validated.request.base.metadata_map();
            let latency = start.elapsed().as_millis() as i64;
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);

            // Who it was charged against goes on the row, for a refund if the
            // job fails (L18). The reservation is settled with the row below.
            let charged_to = limits.charged_to();

            // Build video artifact
            let video_artifact = {
                let req_id = response.id.clone();
                let prompt = validated.request.base.prompt.clone();
                let neg = validated.request.base.negative_prompt.clone();
                let params = serde_json::to_value(&extras).ok();
                let refs_meta = build_refs_meta(&validated.request.base.reference_images);
                let (output_kind, output_value) = if let Some(ref url) = response.video_url {
                    ("url".to_string(), Some(url.clone()))
                } else {
                    ("url".to_string(), None) // async — URL not yet known
                };
                RequestArtifact {
                    request_id: req_id,
                    media_type: "video".to_string(),
                    prompt: Some(prompt),
                    negative_prompt: neg,
                    params_json: params,
                    refs_meta_json: refs_meta,
                    output_kind,
                    output_value,
                    output_mime: None,
                    output_truncated: false,
                    error_message: None,
                    created_at: chrono::Utc::now(),
                    org_id: key_ctx.as_ref().and_then(|c| c.org_id.clone()),
                    app_id: key_ctx.as_ref().and_then(|c| c.app_id.clone()),
                }
            };

            let db = state.db.clone();
            let id = response.id.clone();
            let model = response.model.clone();
            let provider = response.provider.clone();
            // Extract provider_job_id from the router's in-flight jobs map via response id.
            let provider_job_id_for_insert = state.router.get_provider_job_id(&id).await;
            let key_id_for_insert = key_ctx.as_ref().and_then(|c| c.key_id);
            let org_id = key_ctx.as_ref().and_then(|c| c.org_id.clone());
            let app_id = key_ctx.as_ref().and_then(|c| c.app_id.clone());
            let request = request_record(&validated.request.base, serde_json::to_value(&extras).ok(), &validated.ctx);
            let log_metadata = validated.request.base.metadata.clone();

            // The row is written BEFORE the response (L2): the caller learns the
            // id only from it and polls `GET /v1/generations/{id}` at once, and
            // after a restart. Run in a task the handler awaits, so a client that
            // disconnects now cannot cancel the writes for a job the vendor took.
            let vendor_job = provider_job_id_for_insert.clone();
            let (cancel_provider, cancel_model) = (provider.clone(), model.clone());
            let cancel_creds = cancel_creds_by_provider.get(&provider);
            // The account the job ran on is that of the credential the
            // deployment that took it used (BYO-ROUTE: the org's key for that
            // deployment's own provider, else the gateway's), not the model
            // provider's: a chained operation hands the vendor this job's id
            // only when it runs on the same account.
            let vendor_account = match (cancel_creds.is_some(), key_ctx.as_ref().and_then(|c| c.org_id.as_deref())) {
                (true, Some(org)) => format!("org:{org}"),
                _ => "platform".to_string(),
            };
            let writes = {
                let state = state.clone();
                let db = db.clone();
                let id = id.clone();
                // Tracked, so a stop lets the settlement and the rows finish
                // (src/shutdown.rs).
                crate::shutdown::spawn_tracked(async move {
                    if let Err(e) = db
                        .log_request(&id, &model, &provider, "pending", "video", cost, latency, None, log_metadata.as_ref(), org_id.as_deref(), app_id.as_deref())
                        .await
                    {
                        tracing::warn!(generation_id = %id, error = %e, "failed to log the video request");
                    }
                    crate::management::enforce::attribute(&db, &id, &attributed).await;
                    let inserted = db.insert_generation(
                        &id,
                        key_id_for_insert.as_ref(),
                        &model,
                        &provider,
                        "video",
                        provider_job_id_for_insert.as_deref(),
                        cost,
                        org_id.as_deref(),
                        app_id.as_deref(),
                    ).await;
                    // Settled to the actual cost once the job has its row; the
                    // caller of a job litegen could not record is told it
                    // failed, so it is charged nothing and its log says so.
                    let charge = if inserted.is_ok() { cost } else { 0.0 };
                    settle_quota(&state, reserved, charge).await;
                    limits.settle(&state, charge).await;
                    if let Err(e) = inserted {
                        if let Err(e) = db.update_request_log_status(&id, "failed", Some("generation_record_failed")).await {
                            tracing::warn!(generation_id = %id, error = %e, "failed to mark the unrecorded video request failed");
                        }
                        return Err(e);
                    }
                    // `end_user`: who it was made for, which `file_access` hooks compare.
                    let mut recorded = serde_json::json!({ "request": request, "billing": { "limits": charged_to }, "vendor_account": vendor_account, "end_user": attributed.end_user });
                    if !keep {
                        recorded["keep_outputs"] = false.into();
                    }
                    if let Some(segments) = &segments {
                        recorded["segments"] = serde_json::json!(segments);
                    }
                    if let Err(e) = db.merge_generation_metadata_if_active(&id, &recorded).await {
                        tracing::warn!(generation_id = %id, error = %e, "failed to record the video request on its row");
                    }
                    Ok::<(), sqlx::Error>(())
                })
            };
            // The request log's artifact, written alongside the writes above
            // and awaited with them: no observer of completion reads it, but a
            // process that stops or dies once it has answered keeps it.
            let artifact_written = crate::shutdown::spawn_tracked(async move {
                if let Err(e) = db.insert_request_artifact(&video_artifact).await {
                    tracing::warn!(error = %e, request_id = %video_artifact.request_id, "Failed to store video artifact");
                }
            });
            let failure = match writes.await {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(format!("{e}")),
                Err(e) => Some(format!("{e}")),
            };
            if let Err(e) = artifact_written.await {
                tracing::warn!(generation_id = %id, error = %e, "the video request's artifact write did not finish");
            }
            // Its org or app deleted while the job was submitted: the rows it
            // wrote go too, and a job nothing can poll fails as an unrecorded
            // one does.
            let vanished = crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &id, Some(&id), &[]).await;
            let failure = match failure {
                None if vanished => Some("its org or app was deleted while the job was submitted".to_string()),
                failure => failure,
            };
            if let Some(err) = failure {
                tracing::error!(generation_id = %id, error = %err, "video row could not be written; failing the submit");
                // Nothing will ever poll this job: let it go here, and stop it
                // at the vendor (best effort), as the 3D path does.
                state.router.forget_video_job(&id).await;
                if let Some(job) = vendor_job.clone() {
                    let state = state.clone();
                    tokio::spawn(async move {
                        let Some(vendor) = state.router.registry.video_provider_for_request(&cancel_provider, cancel_creds).await else { return };
                        let handle = crate::providers::VideoGenerationHandle { provider_job_id: job, provider: cancel_provider, model: cancel_model };
                        if let Err(e) = vendor.cancel(&handle).await {
                            tracing::warn!(error = %e, "could not cancel an unrecorded video job at the vendor");
                        }
                    });
                }
                return generation_record_failed_response(&id, vendor_job.as_deref());
            }
            let mut resp = (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            if let Some((k, v)) = dropped_header(&validated.dropped) {
                resp.headers_mut().insert(k, v);
            }
            resp
        }
        Err(e) => {
            // Nothing was delivered — release the reservation.
            settle_quota(&state, reserved, 0.0).await;
            limits.settle(&state, 0.0).await;
            error!(error = %e, "Video generation failed");
            log_failed_generation(&state, key_ctx.as_ref(), FailedGeneration {
                id_prefix: "litegen-vid",
                media_type: "video",
                schema: &validated.schema,
                latency_ms: start.elapsed().as_millis() as i64,
                error: &e,
                prompt: &validated.request.base.prompt,
                metadata: validated.request.base.metadata.as_ref(),
                attributed: &attributed,
            })
            .await;
            generation_error_response(&e)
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
        (status = 403, description = "Forbidden (no active org, or read:own boundary)", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "Videos"
)]
pub async fn get_video_status(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> impl IntoResponse {
    // Tenant scope: require an active org, and the job's row must belong to
    // it (→ 404 otherwise). A job with no row answers 404 too (SEC-INMEM).
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    // Read once: a row that cannot be read is an error, never a pass to the
    // router's in-flight job, which may be another tenant's.
    let row = match state.db.get_generation(&id).await {
        Ok(row) => row,
        Err(e) => {
            error!(generation_id = %id, error = %e, "could not read the video row");
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("the generation could not be read; retry shortly", 500))).into_response();
        }
    };
    // No row, no tenant to check: the job is no one's (SEC-INMEM). Both
    // submits write the row before they answer (L2) and forget a job whose
    // row they couldn't write, so a tracked job without one belongs to a
    // deleted org or app. It answers as another org's does, and is let go.
    let Some(gen) = row.as_ref() else {
        state.router.forget_video_job(&id).await;
        return (StatusCode::NOT_FOUND, Json(error_response("Not found", 404))).into_response();
    };
    if gen.org_id.as_deref() != Some(ctx_org) {
        return (StatusCode::NOT_FOUND, Json(error_response("Not found", 404))).into_response();
    }
    // Read:own boundary (same as get_generation).
    if let Err(resp) = authorize_generation_for_session(
        &state, key_ctx.as_ref(), gen,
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
    // A finished video is kept by one observer: the claim, when this poll has
    // it, is held until the outcome below is written.
    match state.router.get_video_status_claimed(&id, app_store, app_prefix.as_deref(), keep, &state.db).await {
        Ok((mut resp, assets, _claim)) => {
            // `created` is when the job was submitted, on every read: the row's;
            // an operation's segments are its plan, recorded at submit.
            resp.created = gen.created_at.timestamp();
            resp.segments = gen.metadata.as_ref().and_then(|m| serde_json::from_value(m.get("segments")?.clone()).ok());
            resp.metadata = gen.request_metadata();
            // A terminal answer is persisted here as well as by the poller, so
            // it reads the same however often it is read: the router has let
            // go of the job, and the row is what answers from now on (L3).
            if resp.status.is_terminal() {
                let written = state.db.update_generation_if_active(
                    &id, &resp.status.to_string(), resp.progress as i32,
                    resp.video_url.as_deref(), resp.error.as_deref(), Some(chrono::Utc::now()),
                    assets.as_ref(),
                ).await;
                match written {
                    Ok(crate::db::GenerationWrite::Written) => {
                        let refunded = crate::proxy::poller::settle_terminal(&state.db, &id, &resp.status.to_string(), resp.error.as_deref()).await;
                        if refunded > 0.0 {
                            resp.usage = Some(usage_from_row_cost(0.0));
                        }
                        let finished = crate::types::Generation {
                            status: resp.status,
                            progress: resp.progress as i32,
                            result_url: resp.video_url.clone(),
                            error_message: resp.error.clone(),
                            completed_at: Some(chrono::Utc::now()),
                            metadata: assets.clone().or_else(|| gen.metadata.clone()),
                            ..gen.clone()
                        };
                        crate::proxy::poller::dispatch_terminal_webhook(
                            &state.db, &crate::proxy::webhook::webhook_client(state.mode), state.mode, finished,
                            Some(crate::access::present::Presenting::of(&state)),
                        ).await;
                    }
                    Ok(crate::db::GenerationWrite::AlreadyTerminal) => {
                        // Another observer decided first: that is the answer.
                        if let Ok(Some(gen)) = state.db.get_generation(&id).await {
                            return answer_video(&state, key_ctx.as_ref(), &gen).await;
                        }
                    }
                    // The row this poll read is gone: its org or app was
                    // deleted while the video was kept (migration 031).
                    Ok(crate::db::GenerationWrite::Missing) => {
                        crate::proxy::tenant_files::record_files_of_a_vanished_generation(
                            &*state.db, &id, gen.org_id.as_deref(), gen.app_id.as_deref(), resp.video_url.as_deref(), assets.as_ref(),
                        )
                        .await;
                    }
                    Err(e) => tracing::warn!(generation_id = %id, error = %e, "failed to persist the video outcome"),
                }
            }
            if resp.video_url.is_some() {
                let owner = FileOwner::of(gen);
                let kept: Vec<crate::types::GenerationAsset> = assets.as_ref()
                    .and_then(|m| m.get("assets"))
                    .and_then(|a| serde_json::from_value(a.clone()).ok())
                    .unwrap_or_default();
                presenter_for(&state, key_ctx.as_ref(), &owner).await.present_video(&mut resp, &kept).await;
            }
            (StatusCode::OK, Json(serde_json::to_value(resp).unwrap())).into_response()
        }
        Err(e) => {
            if gen.media_type == "video" {
                return answer_video(&state, key_ctx.as_ref(), gen).await;
            }
            generation_error_response(&e)
        }
    }
}

/// A video generation answered from its row, its URL as the caller may use it.
async fn answer_video(state: &AppState, key_ctx: Option<&KeyContext>, gen: &crate::types::Generation) -> axum::response::Response {
    let mut resp = video_response_from_row(gen);
    if resp.video_url.is_some() {
        presenter_for(state, key_ctx, &FileOwner::of(gen)).await.present_video(&mut resp, &generation_assets(gen)).await;
    }
    (StatusCode::OK, Json(serde_json::to_value(resp).unwrap())).into_response()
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

/// Read a video operation's `source_video` (3D doc §5), if the request has
/// one: a generation after the same access check `GET /v1/generations/{id}`
/// makes, a URL fetched as a public one, or base64; then measured, and refused
/// before billing when the model cannot take it — another account's clip where
/// only the vendor's own chain (`source_not_chainable`), a clip litegen cannot
/// read or of a length the model doesn't take, or a `time_range` past its end.
/// Where the price follows the clip, its length is measured as strictly as a
/// price needs (`video_probe::measure`), and the bytes measured are the ones
/// the adapter sends: never the caller's URL, which could answer differently
/// the next time. `own_key` is whether the job runs on the org's own vendor
/// account.
async fn resolve_source_video(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    validated: &ValidatedVideo,
    own_key: bool,
    gate: &FileGate<'_>,
) -> Result<Option<crate::providers::VideoSource>, axum::response::Response> {
    use crate::proxy::model3d_source::SourceError;
    use crate::types::SourceKind;
    let Some(src) = validated.request.source_video.as_ref() else { return Ok(None) };
    let (schema, time_range) = (&*validated.schema, validated.request.time_range);
    // Which vendor account the job runs on: a vendor that extends only its
    // own generations takes only those made on this account.
    let vendor_account = match key_ctx.and_then(|c| c.org_id.as_deref()) {
        Some(org) if own_key => format!("org:{org}"),
        _ => "platform".to_string(),
    };
    let refuse = |e: SourceError| {
        let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
        (status, Json(crate::api::middleware::validator::err_body(e.code(), &e.message(), Some("source_video"), &schema.id))).into_response()
    };
    let spec = match schema.params.get("source_video") {
        Some(crate::capabilities::ParamSpec::SourceVideo(s)) => s,
        _ => return Err(refuse(SourceError::FormatUnsupported("this model takes no source_video".into()))),
    };
    let not_chainable = |msg: String| {
        (StatusCode::BAD_REQUEST, Json(crate::api::middleware::validator::err_body("source_not_chainable", &msg, Some("source_video"), &schema.id))).into_response()
    };
    // A vendor that works only on its own earlier generations takes no URL
    // or upload: refused before anything is fetched.
    if spec.own_generations_only && src.kind != SourceKind::Generation {
        return Err(not_chainable(format!("'{}' works only on its own vendor's generations, made on this account: send one's generation id", schema.id)));
    }
    let (bytes, content_type, vendor_job_id) = match src.kind {
        SourceKind::Generation => {
            let gen = chainable_generation(state, key_ctx, &src.value)
                .await
                .ok_or_else(|| refuse(SourceError::NotFound(format!("generation {} is not one you can read", src.value))))?;
            if gen.media_type != "video" {
                return Err(refuse(SourceError::NotFound(format!("generation {} is not a video", gen.id))));
            }
            if gen.status != GenerationStatus::Completed {
                return Err(refuse(SourceError::NotReady(format!("generation {} has not finished", gen.id))));
            }
            // The account that made it: rows from before it was recorded ran
            // on the platform's.
            let made_on = gen.metadata.as_ref().and_then(|m| m.get("vendor_account")).and_then(|v| v.as_str()).unwrap_or("platform");
            let own = gen.provider == schema.provider && made_on == vendor_account;
            if spec.own_generations_only && !own {
                return Err(not_chainable(format!(
                    "'{}' works only on its own vendor's generations, made on this account; {} was made by {} on another",
                    schema.id, gen.id, gen.provider
                )));
            }
            let asset = generation_assets(&gen)
                .into_iter()
                .find(|a| a.kind == "video")
                .ok_or_else(|| refuse(SourceError::NotFound(format!("generation {} has no stored video", gen.id))))?;
            gate.allows(key_ctx, &gen, &asset).await?;
            let mut stores = vec![state.router.model3d_store.clone()];
            if let Some(app) = gen.app_id.as_deref() {
                if let Some((store, _)) = resolve_app_model3d_store(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(state), app).await {
                    stores.insert(0, store);
                }
            }
            let mut found = None;
            for store in &stores {
                if let Some(key) = store.key_of(&asset.url) {
                    found = store.get(&key).await.ok().flatten();
                    break;
                }
            }
            let (bytes, ct) = found.ok_or_else(|| refuse(SourceError::NotFound(format!("generation {}'s video is no longer stored", gen.id))))?;
            let vendor_job = own.then(|| gen.provider_job_id.clone()).flatten();
            (bytes, ct, vendor_job)
        }
        SourceKind::Upload => {
            let bytes = super::uploads::read(state, key_ctx, &src.value).await.map_err(refuse)?;
            (bytes, video_content_type(src.format.as_deref()), None)
        }
        SourceKind::Base64 => {
            use base64::Engine;
            let b64 = src.value.split_once(";base64,").map(|(_, b)| b).unwrap_or(&src.value);
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| refuse(SourceError::FormatUnsupported(format!("source_video is not base64: {e}"))))?;
            (bytes::Bytes::from(bytes), video_content_type(src.format.as_deref()), None)
        }
        SourceKind::Url => {
            crate::util::ssrf::validate_public_url(&src.value).await.map_err(|e| refuse(SourceError::Fetch(e)))?;
            let client = crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(120), std::time::Duration::from_secs(30));
            let (bytes, _) = crate::util::ssrf::download_capped(&client, &src.value, crate::proxy::model3d_source::MAX_SOURCE_BYTES)
                .await
                .map_err(|e| refuse(crate::proxy::model3d_source::fetch_error(e)))?;
            (bytes::Bytes::from(bytes), video_content_type(src.format.as_deref()), None)
        }
    };
    // A request names a url's, an upload's or a base64 clip's container, and
    // the validator holds it to the model's; a generation's is what was stored.
    if let Some(container) = video_container(&content_type).filter(|c| src.kind == SourceKind::Generation && !spec.formats.iter().any(|f| f == c)) {
        let why = format!("generation {} is a {container}; this model takes {}", src.value, spec.formats.join(" or "));
        return Err(refuse(SourceError::FormatUnsupported(why)));
    }
    let media = if crate::capabilities::pricing::priced_by_source(schema) {
        crate::proxy::video_probe::measure(&bytes).map_err(|why| refuse(SourceError::FormatUnsupported(why)))?
    } else {
        crate::proxy::video_probe::probe(&bytes)
    };
    let duration_s = media
        .duration_s
        .filter(|d| *d > 0.0)
        .ok_or_else(|| refuse(SourceError::FormatUnsupported("litegen cannot read the source clip's length".into())))?;
    if let Some(min) = spec.min_duration_s.filter(|min| duration_s < *min - 1e-6) {
        return Err(refuse(SourceError::FormatUnsupported(format!("the source is {duration_s} s; this model takes at least {min} s"))));
    }
    if let Some(max) = spec.max_duration_s.filter(|max| duration_s > *max + GRACE_S + 1e-6) {
        return Err(refuse(SourceError::FormatUnsupported(format!("the source is {duration_s} s; this model takes at most {max} s"))));
    }
    if let Some(r) = time_range.filter(|r| r.end_s > duration_s + 1e-6) {
        let msg = format!("time_range ends at {} s; the source is {duration_s} s long", r.end_s);
        return Err((StatusCode::BAD_REQUEST, Json(crate::api::middleware::validator::err_body("param_out_of_range", &msg, Some("time_range"), &schema.id))).into_response());
    }
    Ok(Some(crate::providers::VideoSource { bytes, content_type, duration_s, fps: media.fps, width: media.width, height: media.height, vendor_job_id }))
}

/// How far past a model's longest source a clip may run: one made to last 8 s
/// often holds a frame more. (Kling's own page has "3-30s" as "Max duration:
/// 30.05s".)
const GRACE_S: f64 = 0.05;

/// The container a stored video's content type names, of those a model lists.
fn video_container(content_type: &str) -> Option<&'static str> {
    match content_type.split(';').next().unwrap_or_default().trim() {
        "video/mp4" => Some("mp4"),
        "video/quicktime" => Some("mov"),
        "video/webm" => Some("webm"),
        "image/gif" => Some("gif"),
        _ => None,
    }
}

/// A video container's content type from its format name.
fn video_content_type(format: Option<&str>) -> String {
    match format.map(str::to_ascii_lowercase).as_deref() {
        Some("gif") => "image/gif",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        _ => "video/mp4",
    }
    .to_string()
}

/// POST /v1/videos/cost — Estimate cost for video generation.
///
/// Runs the same validation as the matching generation route and calls no
/// vendor: a body this refuses, the generation refuses too. A model whose
/// price follows its `source_video` (its rules read `source_seconds`) is
/// quoted by the clip itself, read as the generation reads it.
#[utoipa::path(
    post,
    path = "/v1/videos/cost",
    request_body = VideoGenerationRequest,
    responses(
        (status = 200, description = "Cost estimate", body = CostEstimate,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Bad request (validation failed)", body = ErrorResponse),
        (status = 404, description = "`source_not_found`: the `source_video` this price follows isn't one the caller can read.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 409, description = "`source_not_ready`: the `source_video` this price follows is a generation that hasn't finished.", body = ErrorResponse),
        (status = 422, description = "`source_format_unsupported`: the `source_video` this price follows can't be measured, or is of a length the model doesn't take.", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Videos"
)]
pub async fn estimate_video_cost(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    validated: ValidatedVideo,
) -> impl IntoResponse {
    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let own_key = app_creds.is_some();
    // Served exactly where the generation is (FU-ROUTE).
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema, app_creds).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }
    // The clip is read only where the price needs it.
    let source = if crate::capabilities::pricing::priced_by_source(&validated.schema) {
        match resolve_source_video(&state, key_ctx.as_ref(), &validated, own_key, &FileGate::of(&chain, &headers)).await {
            Ok(source) => source,
            Err(resp) => return resp,
        }
    } else {
        None
    };
    let extras = crate::api::middleware::validator::video_extras(&validated.schema, &validated.request, source);
    match state.router.estimate_video_cost(&validated.schema, &validated.request, &extras, &org_creds).await {
        Ok(estimate) => with_dropped((StatusCode::OK, Json(serde_json::to_value(estimate).unwrap())).into_response(), &validated.dropped),
        Err(e) => {
            generation_error_response(&e)
        }
    }
}
