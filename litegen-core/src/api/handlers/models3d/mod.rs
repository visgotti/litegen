use super::*;
mod status;
pub use status::*;

/// A 3D answer, its files' URLs as the caller may use them.
async fn answer_3d(state: &AppState, key_ctx: Option<&KeyContext>, owner: FileOwner, mut resp: Model3dGenerationResponse) -> axum::response::Response {
    if !resp.assets.is_empty() {
        presenter_for(state, key_ctx, &owner).await.present_3d(&mut resp).await;
    }
    (StatusCode::OK, Json(serde_json::to_value(resp).unwrap())).into_response()
}

/// POST /v1/models3d/generations — Start a 3D (mesh) generation.
#[utoipa::path(
    post,
    path = "/v1/models3d/generations",
    request_body = Model3dGenerationRequest,
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key."),
        ("X-Litegen-Keep-Outputs" = Option<String>, Header, description = "`false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). A request can keep less than its app does, never more; any other value is a 400 `invalid_keep_outputs_header`."),
    ),
    responses(
        (status = 200, description = "3D generation started", body = Model3dGenerationResponse,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
            )),
        (status = 400, description = "Bad request: a request that fails validation (`param_*`, with `param`), or one that keeps nothing (`X-Litegen-Keep-Outputs: false`) yet asks litegen for something it makes from a file it keeps: a container it converts (`format_needs_keeping`) or an output option it applies (`option_needs_keeping`, naming the option in `param`, e.g. `output_packages`, `ktx2_textures`, `dae_morphs`, `usdz_root`, `usd_clips`)", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 422, description = "A `source_model` litegen can't use (unreadable, too large, too many triangles, no skin to animate), or the vendor's free preflight refused it (its own code).", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent, since the vendor may still run and bill the job; `vendor_job_id` names it when the vendor had accepted one.", body = ErrorResponse),
        (status = 500, description = "`generation_record_failed`: the vendor accepted the job but litegen could not record it, so it has no id to poll; `vendor_job_id` names the vendor's job. A retry with the same `Idempotency-Key` gets this answer, not a second job.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Models3D"
)]
pub async fn generate_3d(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    validated: ValidatedModel3d,
) -> impl IntoResponse {
    // A stored generation named as an input is read only if the operator's
    // `file_access` hook allows it, as on the file route (SEC-FILEHOOK).
    let gate = FileGate::of(&chain, &headers);
    let start = std::time::Instant::now();
    // Refused before anything runs. The decision is taken now and saved in
    // the row's delivery plan, so whichever observer delivers honours it.
    let keep_header = match crate::access::keep_header(&headers) {
        Ok(h) => h,
        Err(e) => return keep_header_rejection(&e),
    };
    let keep = crate::access::keeps_outputs(
        &crate::access::policy_for(&state, key_ctx.as_ref().and_then(|c| c.app_id.as_deref())).await,
        keep_header,
    );
    // `ktx2_textures` is an option litegen applies on delivery to any model's
    // mesh; a word it does not take is refused before anything is reserved.
    let ktx2_textures = match validated.request.ktx2_textures.as_deref() {
        None => None,
        Some(v) => match crate::types::Model3dKtx2Textures::parse(v) {
            Some(option) => Some(option),
            None => {
                return param_rejection("param_invalid", "ktx2_textures", &format!("`ktx2_textures` is {v:?}; it takes png or keep"), &validated.schema.id)
            }
        },
    };
    // Converting writes a file, so keeping nothing can promise only the
    // containers the vendor's job returns itself (the rule is the catalog's:
    // `ModelSchema::keep_nothing_refusal`).
    if !keep {
        let requested = validated.schema.resolve_output_formats(validated.request.output_formats.as_deref());
        if let Some(message) = validated.schema.keep_nothing_refusal(&requested, validated.request.format_source) {
            let body = serde_json::json!({ "error": { "message": message, "type": "invalid_request_error", "code": "format_needs_keeping" } });
            return (StatusCode::BAD_REQUEST, Json(body)).into_response();
        }
        // An output option is applied to the file litegen keeps; keeping
        // nothing, the vendor's files go out as they came, so it couldn't
        // apply. Refused, never silently dropped.
        if validated.request.output_packages == Some(true) {
            return option_needs_keeping("output_packages", "zips each container with its sidecars", &validated.schema.id);
        }
        if ktx2_textures == Some(crate::types::Model3dKtx2Textures::Keep) {
            return option_needs_keeping("ktx2_textures", "writes the KTX2 textures into a glb or gltf", &validated.schema.id);
        }
        if validated.request.dae_morphs == Some(crate::types::Model3dDaeMorphs::Keep) {
            return option_needs_keeping("dae_morphs", "writes a Collada file's morph targets as morph controllers", &validated.schema.id);
        }
        if validated.request.usdz_root == Some(crate::types::Model3dUsdzRoot::Usdc) {
            return option_needs_keeping("usdz_root", "roots the USDZ it writes in a crate", &validated.schema.id);
        }
        if validated.request.usd_clips == Some(crate::types::Model3dUsdClips::All) {
            return option_needs_keeping("usd_clips", "writes every animation clip into the USD files it makes", &validated.schema.id);
        }
    }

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

    let mut extras = Model3dExtras {
        output_formats: validated.schema.resolve_output_formats(
            validated.request.output_formats.as_deref(),
        ),
        texture: validated.request.texture,
        pbr: validated.request.pbr,
        target_polycount: validated.request.target_polycount,
        symmetry: validated.request.symmetry.clone(),
        topology: validated.request.topology.clone(),
        rig: validated.request.rig,
        skeleton: validated.request.skeleton.clone(),
        joint_naming: validated.request.joint_naming.clone(),
        height_m: validated.request.height_m,
        texture_resolution: validated.request.texture_resolution,
        keep_uvs: validated.request.keep_uvs,
        ground: validated.request.ground,
        center: validated.request.center,
        animations: match (validated.request.animations.as_deref(), validated.schema.params.get("animations")) {
            (Some(clips), Some(crate::capabilities::ParamSpec::AnimationList(spec))) => {
                crate::providers::AnimationClip::resolve(clips, spec)
            }
            _ => Vec::new(),
        },
        fps: validated.request.fps,
        fbx_color_space: validated.request.fbx_color_space,
        fbx_light_units: validated.request.fbx_light_units,
        usd_light_units: validated.request.usd_light_units,
        dae_morphs: validated.request.dae_morphs,
        usdz_root: validated.request.usdz_root,
        usd_clips: validated.request.usd_clips,
        format_source: validated.request.format_source,
        output_packages: validated.request.output_packages,
        ktx2_textures,
        extra: validated.request.base.extra.clone(),
        source: None,
        preflight: None,
    };

    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if app_creds.is_none() && !state.router.has_model3d_provider(&validated.schema.provider).await {
        return provider_not_configured_response(&validated.schema.provider);
    }
    // Which vendor account this job runs on: a vendor's task ids are only good
    // on the account that made them, so chaining by task id needs it to match.
    let vendor_account = match (&app_creds, key_ctx.as_ref().and_then(|c| c.org_id.as_deref())) {
        (Some(_), Some(org)) => format!("org:{org}"),
        _ => "platform".to_string(),
    };

    // An operation's source (3D doc §3A): read, checked and converted before
    // anything is reserved or billed (§2 rule 6).
    let mut lineage: Option<serde_json::Value> = None;
    if let (Some(src), Some(crate::capabilities::ParamSpec::SourceModel(spec))) =
        (&validated.request.source_model, validated.schema.params.get("source_model"))
    {
        match resolve_source_model(&state, key_ctx.as_ref(), spec, src, &validated.schema.provider, &vendor_account, &gate).await {
            Ok((input, record)) => {
                extras.source = Some(input);
                lineage = Some(record);
            }
            Err(ChainRefusal::Hook(refused)) => return refused,
            Err(ChainRefusal::Source(e)) => {
                let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY);
                return (status, Json(crate::api::middleware::validator::err_body(e.code(), &e.message(), Some("source_model"), &validated.schema.id))).into_response();
            }
        }
    }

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

    // The vendor's free preflight (3D doc §3B), once the caller may run this
    // model at all: a mesh the vendor says it cannot rig is refused here,
    // and nothing reserved above is charged.
    let preflight = state.router.preflight_model3d(&validated.schema, &extras, app_creds.clone()).await;
    match preflight {
        Ok(crate::providers::Preflight::Proceed { context }) => extras.preflight = context,
        Ok(crate::providers::Preflight::Refuse { code, message }) => {
            settle_quota(&state, reserved, 0.0).await;
            limits.settle(&state, 0.0).await;
            let param = validated.request.source_model.is_some().then_some("source_model");
            return (StatusCode::UNPROCESSABLE_ENTITY, Json(crate::api::middleware::validator::err_body(code, &message, param, &validated.schema.id))).into_response();
        }
        Err(e) => {
            settle_quota(&state, reserved, 0.0).await;
            limits.settle(&state, 0.0).await;
            error!(error = %e, "3D preflight failed");
            log_failed_generation(&state, key_ctx.as_ref(), FailedGeneration {
                id_prefix: "litegen-3d",
                media_type: "model3d",
                schema: &validated.schema,
                latency_ms: start.elapsed().as_millis() as i64,
                error: &e,
                prompt: &validated.request.base.prompt,
                metadata: validated.request.base.metadata.as_ref(),
                attributed: &attributed,
            })
            .await;
            return generation_error_response(&e);
        }
    }

    match state.router.generate_model3d_keeping(
        &validated.schema, &validated.request.base, &extras, &materialized, app_creds, keep,
    ).await {
        Ok(mut response) => {
            response.metadata = validated.request.base.metadata_map();
            let latency = start.elapsed().as_millis() as i64;
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);

            let artifact = RequestArtifact {
                request_id: response.id.clone(),
                media_type: "model3d".to_string(),
                prompt: Some(validated.request.base.prompt.clone()),
                negative_prompt: validated.request.base.negative_prompt.clone(),
                params_json: serde_json::to_value(&extras).ok(),
                refs_meta_json: build_refs_meta(&validated.request.base.reference_images),
                output_kind: "url".to_string(),
                output_value: None, // async — the mesh URL is not known yet
                output_mime: None,
                output_truncated: false,
                error_message: None,
                created_at: chrono::Utc::now(),
                org_id: key_ctx.as_ref().and_then(|c| c.org_id.clone()),
                app_id: key_ctx.as_ref().and_then(|c| c.app_id.clone()),
            };

            let db = state.db.clone();
            let id = response.id.clone();
            let model = response.model.clone();
            let provider = response.provider.clone();
            let key_id = key_ctx.as_ref().and_then(|c| c.key_id);
            let org_id = key_ctx.as_ref().and_then(|c| c.org_id.clone());
            let app_id = key_ctx.as_ref().and_then(|c| c.app_id.clone());
            let requested_formats = extras.output_formats.clone();
            // The plan the router's job holds too, so the poller delivers
            // exactly what the client's poll would.
            let delivery = crate::proxy::model3d_deliver::DeliveryPlan {
                keep_nothing: !keep,
                ..crate::proxy::model3d_deliver::DeliveryPlan::for_request(&validated.schema, &extras)
            };
            let request = request_record(&validated.request.base, serde_json::to_value(&extras).ok(), &validated.ctx);
            let log_metadata = validated.request.base.metadata.clone();
            // Who the job is charged against, for a refund if it fails (L18).
            let charged_to = limits.charged_to();
            let source_record = lineage.clone();
            let source_delivery = extras.source.as_ref().and_then(|s| s.delivery()).map(|d| d.as_str());
            let vendor_account = vendor_account.clone();

            // Everything below runs in a task the handler awaits, not on the
            // request future itself: the vendor has accepted (and will bill)
            // the job, so a client that disconnects now must not cancel the
            // settlement or the rows that let the poller drive it. Awaited, so
            // the writes still land before the response, as below explains.
            let writes = {
                let state = state.clone();
                let db = db.clone();
                let id = id.clone();
                // Tracked, so a stop lets the settlement and the rows finish
                // (src/shutdown.rs).
                crate::shutdown::spawn_tracked(async move {
                    let provider_job_id = state.router.get_model3d_provider_job_id(&id).await;
                    let stage_context = state.router.get_model3d_stage_context(&id).await;

                    // The row is written BEFORE the response, not spawned after it. The
                    // caller learns the id only from this response, so nothing can poll
                    // the job until these writes have landed. Spawned, a client polling
                    // fast enough terminalised a job whose row did not exist yet: the
                    // guarded terminal write found nothing to update, the GET path could
                    // not dispatch the webhook (it reads the key off the row), and the
                    // generation sat `pending` until the poller healed it. Three small
                    // writes cost nothing beside the vendor round-trip that preceded
                    // them. The log goes first so the generation can never be terminal
                    // while its log row is still to come — that order is what keeps a
                    // terminal `update_request_log_status` from being overwritten by a
                    // late `pending` insert.
                    if let Err(e) = db.log_request(&id, &model, &provider, "pending", "model3d", cost, latency, None, log_metadata.as_ref(), org_id.as_deref(), app_id.as_deref()).await {
                        tracing::warn!(generation_id = %id, error = %e, "failed to log the 3d request");
                    }
                    crate::management::enforce::attribute(&db, &id, &attributed).await;
                    // A job with no row cannot be polled, resumed or reaped, so
                    // the submit fails rather than answer with its id (L2) — and
                    // a submit that failed is charged nothing and logged failed.
                    let inserted = db.insert_generation(
                        &id, key_id.as_ref(), &model, &provider, "model3d",
                        provider_job_id.as_deref(), cost, org_id.as_deref(), app_id.as_deref(),
                    ).await;
                    let charge = if inserted.is_ok() { cost } else { 0.0 };
                    settle_quota(&state, reserved, charge).await;
                    limits.settle(&state, charge).await;
                    if inserted.is_err() {
                        if let Err(e) = db.update_request_log_status(&id, "failed", Some("generation_record_failed")).await {
                            tracing::warn!(generation_id = %id, error = %e, "failed to mark the unrecorded 3d request failed");
                        }
                    }
                    inserted.map_err(|e| (e, provider_job_id.clone()))?;
                    // The containers promised to this caller, recorded on the row so
                    // the poller and the row-answered path can enforce them — neither
                    // can reach the router's in-memory job map, and the row outlives
                    // it anyway. `insert_generation` takes no metadata, so this is a
                    // second statement; a lost write degrades to the GLB floor in
                    // `row_requested_formats`, never to "no guard at all". Guarded all
                    // the same: the background poller can reach the row between the
                    // insert and this write, and an unguarded write landing after a
                    // terminal one would replace its assets.
                    let mut meta = serde_json::json!({
                        "requested_formats": requested_formats,
                        "delivery": delivery,
                        "request": request,
                        "vendor_account": vendor_account,
                        "billing": { "limits": charged_to },
                        // Who it was made for, which `file_access` hooks compare.
                        "end_user": attributed.end_user,
                    });
                    if !keep {
                        meta["keep_outputs"] = false.into();
                    }
                    // Lineage (3D doc §3D): the source's generation and hash,
                    // and how it reached the vendor.
                    if let Some(mut record) = source_record {
                        record["delivery"] = serde_json::json!(source_delivery);
                        meta["source"] = record;
                    }
                    // The adapter's own continuation state — fal's status_url and
                    // response_url, Meshy's preview task id. The poller rebuilds the
                    // handle from this row and cannot reach the router's in-memory
                    // job map, so an adapter that needs more than a job id to poll
                    // with only works if this is written here.
                    if let Some(ctx) = stage_context {
                        meta["stage_context"] = ctx;
                    }
                    if let Err(e) = db.merge_generation_metadata_if_active(&id, &meta).await {
                        tracing::warn!(generation_id = %id, error = %e, "failed to record requested 3d formats");
                    }
                    Ok::<(), (sqlx::Error, Option<String>)>(())
                })
            };
            // The request log's artifact, written alongside the writes above
            // and awaited with them: no observer of completion reads it, but a
            // process that stops or dies once it has answered keeps it.
            let artifact_written = crate::shutdown::spawn_tracked(async move {
                if let Err(e) = db.insert_request_artifact(&artifact).await {
                    tracing::warn!(error = %e, request_id = %artifact.request_id, "Failed to store 3d artifact");
                }
            });
            let failure = match writes.await {
                Ok(Ok(())) => None,
                Ok(Err((e, vendor_job))) => Some((e.to_string(), vendor_job)),
                Err(e) => Some((e.to_string(), state.router.get_model3d_provider_job_id(&id).await)),
            };
            if let Err(e) = artifact_written.await {
                tracing::warn!(generation_id = %id, error = %e, "the 3d request's artifact write did not finish");
            }
            // Its org or app deleted while the job was submitted: the rows it
            // wrote go too, and a job nothing can poll fails as an unrecorded
            // one does.
            let vanished = crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &id, Some(&id), &[]).await;
            let failure = match failure {
                None if vanished => Some(("its org or app was deleted while the job was submitted".to_string(), state.router.get_model3d_provider_job_id(&id).await)),
                failure => failure,
            };
            if let Some((err, vendor_job)) = failure {
                tracing::error!(generation_id = %id, error = %err, "3d row could not be written; failing the submit");
                // Nothing will ever poll this job: stop it at the vendor (best effort).
                if let Some(job) = state.router.forget_model3d_job(&id).await {
                    let (handle, provider) = job;
                    tokio::spawn(async move {
                        if let Err(e) = provider.cancel(&handle).await {
                            tracing::warn!(error = %e, "could not cancel an unrecorded 3d job at the vendor");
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
            settle_quota(&state, reserved, 0.0).await;
            limits.settle(&state, 0.0).await;
            error!(error = %e, "3D generation failed");
            log_failed_generation(&state, key_ctx.as_ref(), FailedGeneration {
                id_prefix: "litegen-3d",
                media_type: "model3d",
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

/// POST /v1/models3d/cost — Estimate cost for a 3D generation.
///
/// Runs the same validation as the matching generation route and calls no
/// vendor: a body this refuses, the generation refuses too.
#[utoipa::path(
    post,
    path = "/v1/models3d/cost",
    request_body = Model3dGenerationRequest,
    responses(
        (status = 200, description = "Cost estimate", body = CostEstimate,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Bad request", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Models3D"
)]
pub async fn estimate_3d_cost(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    validated: ValidatedModel3d,
) -> impl IntoResponse {
    // Same credential resolution as `generate_3d` (and `estimate_video_cost`).
    // A single-tenant install commonly stores its 3D vendor key as an ORG
    // credential with no platform default: generations worked while this
    // endpoint answered 424 for the very same model, and aipix calls it before
    // every non-mock generation.
    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if app_creds.is_none() && !state.router.has_model3d_provider(&validated.schema.provider).await {
        return provider_not_configured_response(&validated.schema.provider);
    }
    match state.router.estimate_model3d_cost(&validated.schema, &validated.request, app_creds).await {
        Ok(est) => with_dropped((StatusCode::OK, Json(serde_json::to_value(est).unwrap())).into_response(), &validated.dropped),
        Err(e) => {
            generation_error_response(&e)
        }
    }
}

/// Read an operation's `source_model` and get it ready for the vendor (3D doc
/// §3A): a generation is read back from storage after the same access check
/// `GET /v1/generations/{id}` makes, a URL is fetched, base64 is decoded; then
/// litegen's own reader refuses what the vendor would refuse and converts the
/// rest to a container the model takes. Returns the adapter's input and the
/// lineage its row records.
async fn resolve_source_model(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    spec: &crate::capabilities::ParamSpecSourceModel,
    src: &crate::types::SourceRef,
    provider: &str,
    vendor_account: &str,
    gate: &FileGate<'_>,
) -> Result<(crate::providers::SourceInput, serde_json::Value), ChainRefusal> {
    use crate::proxy::model3d_source::{decode_base64_source, fetch_url_source, pick_source_mesh, prepare, read_source_mesh, SourceError};
    let (bytes, format, origin) = match src.kind {
        crate::types::SourceKind::Generation => {
            let gen = chainable_generation(state, key_ctx, &src.value)
                .await
                .ok_or_else(|| SourceError::NotFound(format!("generation {} is not one you can read", src.value)))?;
            // The engine picks the mesh; the operator's hook is asked about
            // that one before it is read.
            let pick = pick_source_mesh(&gen, spec)?;
            gate.allows(key_ctx, &gen, &pick).await.map_err(ChainRefusal::Hook)?;
            let mut stores = vec![state.router.model3d_store.clone()];
            if let Some(app) = gen.app_id.as_deref() {
                if let Some((store, _)) = resolve_app_model3d_store(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(state), app).await {
                    stores.insert(0, store);
                }
            }
            let (bytes, format) = read_source_mesh(&stores, &gen, &pick).await?;
            (bytes, format, Some(gen))
        }
        crate::types::SourceKind::Url => {
            (fetch_url_source(&src.value, spec).await?, src.format.clone().unwrap_or_default(), None)
        }
        crate::types::SourceKind::Base64 => {
            (decode_base64_source(&src.value)?, src.format.clone().unwrap_or_default(), None)
        }
        crate::types::SourceKind::Upload => {
            let bytes = crate::api::handlers::uploads::read(state, key_ctx, &src.value).await?;
            (bytes.to_vec(), src.format.clone().unwrap_or_default(), None)
        }
    };
    let format = format.to_ascii_lowercase();
    let spec_owned = spec.clone();
    // The caller's bytes, read under the server's `mesh.draco` settings, as
    // the converter and delivery read theirs.
    let draco = state.router.config.mesh.draco.options();
    let prepared = tokio::task::spawn_blocking(move || prepare(bytes, &format, &spec_owned, draco))
        .await
        .map_err(|e| SourceError::FormatUnsupported(format!("reading the source failed: {e}")))??;
    // The vendor's own task id, when it made the source on this same account.
    // An animation's own task is no rig: one chained from an animation (or a
    // chain of them) gets the rig it came from, its recorded source, which is
    // what Tripo and Meshy animate.
    let mut chain_from = origin.clone();
    for _ in 0..8 {
        let Some(g) = chain_from.as_ref() else { break };
        let animation = state
            .registry
            .resolve(&g.model)
            .or_else(|| state.registry.retired(&g.model))
            .is_some_and(|m| m.task == crate::capabilities::ModelTask::Animate);
        if !animation {
            break;
        }
        let up = g.metadata.as_ref().and_then(|m| m["source"]["generation_id"].as_str()).map(str::to_string);
        chain_from = match up {
            Some(id) => state.db.get_generation(&id).await.ok().flatten(),
            None => None,
        };
    }
    let vendor_task_id = chain_from
        .as_ref()
        .filter(|g| g.provider == provider)
        .filter(|g| g.metadata.as_ref().and_then(|m| m.get("vendor_account")).and_then(|v| v.as_str()) == Some(vendor_account))
        .and_then(|g| g.provider_job_id.clone());
    // And the joint naming that rig was delivered in (3D doc §3B), from the
    // plan its row recorded, whichever provider made it: the vendor
    // animates the rig as it stored it, in its own names, so an animation
    // of it is delivered in this naming (`DeliveryPlan::for_request`). A
    // row whose plan is missing or does not read names none.
    let joint_naming = chain_from
        .as_ref()
        .and_then(|g| g.metadata.as_ref()?["delivery"]["joint_naming"].as_str().map(str::to_string));
    // Where the source's delivered mesh faces, by its own manifest: an
    // operation that keeps its source's axes faces there too.
    let front = origin.as_ref().and_then(|g| {
        g.metadata.as_ref()?["assets"]
            .as_array()?
            .iter()
            .find(|a| a["kind"] == "mesh")?["scene"]["front"]
            .as_str()
            .map(str::to_string)
    });
    let mut record = serde_json::json!({
        "generation_id": origin.as_ref().map(|g| g.id.clone()),
        "sha256": prepared.sha256,
        "format": prepared.format,
        "received_format": prepared.received_format,
        "facts": prepared.facts,
        "front": front,
    });
    if let Some(naming) = &joint_naming {
        record["joint_naming"] = serde_json::json!(naming);
    }
    let input = crate::providers::SourceInput {
        bytes: prepared.bytes,
        format: prepared.format,
        sha256: prepared.sha256,
        facts: prepared.facts,
        vendor_task_id,
        front,
        joint_naming,
        delivered: Default::default(),
    };
    Ok((input, record))
}
