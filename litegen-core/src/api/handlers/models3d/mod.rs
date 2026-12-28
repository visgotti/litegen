use super::*;
use crate::management::enforce::{admit, may_use, Asked, Charge};
use crate::proxy::router::Dearest;
mod status;
pub use status::*;

/// A 3D answer, its files' URLs as the caller may use them.
async fn answer_3d(state: &AppState, key_ctx: Option<&KeyContext>, owner: FileOwner, mut resp: Model3dGenerationResponse) -> axum::response::Response {
    if !resp.assets.is_empty() {
        presenter_for(state, key_ctx, &owner).await.present_3d(&mut resp).await;
    }
    (StatusCode::OK, Json(resp)).into_response()
}

/// POST /v1/models3d/generations — Start a 3D (mesh) generation.
#[utoipa::path(
    post,
    path = "/v1/models3d/generations",
    request_body = Model3dGenerationRequest,
    params(
        ("X-Litegen-End-User" = Option<String>, Header, description = "Your own customer the request is for: 1 to 256 characters, in UTF-8. Its block, budget and file rules apply, and its spend is reported (docs/management-api.md)."),
        ("X-Litegen-Tags" = Option<String>, Header, description = "Comma-separated tags for spend reports: at most 20, each at most 64 characters, in UTF-8."),
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key, and neither does a failure that may pass and of which the vendor made nothing (`retryable` is true): send that again with the same key."),
        ("X-Litegen-Keep-Outputs" = Option<String>, Header, description = "`false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). A request can keep less than its app does, never more; any other value is a 400 `invalid_keep_outputs_header`."),
    ),
    responses(
        (status = 200, description = "3D generation started", body = Model3dGenerationResponse,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
            )),
        (status = 400, description = "Bad request: a request that fails validation (`param_*`, with `param`), or one that keeps nothing (`X-Litegen-Keep-Outputs: false`) yet asks litegen for something it makes from a file it keeps: a container it converts (`format_needs_keeping`) or an output option it applies (`option_needs_keeping`, naming the option in `param`, e.g. `output_packages`, `ktx2_textures`, `fbx_encoding`, `dae_morphs`, `usdz_root`, `usd_clips`)", body = ErrorResponse),
        (status = 402, description = "`quota_exceeded` / `budget_exceeded`: the key's quota, or a budget the request counts against, doesn't cover it.", body = ErrorResponse),
        (status = 403, description = "`model_not_allowed`: the org, the app or a limit doesn't allow the model. `end_user_blocked`: the end user is blocked. Both before anything the request names is read.", body = ErrorResponse),
        (status = 429, description = "`rate_limit_exceeded`: a requests-per-minute limit (`Retry-After` is set). `parallel_limit_exceeded`: as many requests in flight as a limit allows. Or the vendor's own rate limit, retryable.", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 422, description = "A `source_model` litegen can't use (unreadable, too large, too many triangles, no skin to animate), or the vendor's free preflight refused it (its own code). Or the files the request names are together more than litegen holds for one request (`source_too_large`; docs/gateway-settings.md).", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent, since the vendor may still run and bill the job; `vendor_job_id` names it when the vendor had accepted one. Nor is it to be sent again: `retryable` is false, and so is the header `x-should-retry`, which OpenAI's SDKs obey.", body = ErrorResponse),
        (status = 500, description = "`generation_record_failed`: the vendor accepted the job but litegen could not record it, so it has no id to poll; `vendor_job_id` names the vendor's job. With `status: processing` litegen can't record it just now and does as soon as it can: the job runs on, and `generation_id` names the generation that has it then. A retry with the same `Idempotency-Key` gets this answer, not a second job.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
        (status = 503, description = "`source_unavailable`: a file the request names, a generation's or an upload, can't be read from its storage just now, or an image can't be stored for a vendor that takes only links; try again (`Retry-After` is set). `server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), holds as many request bodies, and files that requests name, as it may, or is reading as many source meshes as it can at once (one per core, 2 to 8, and fewer where there is little memory); retry shortly (`Retry-After` is set). `circuit_open`: the model keeps failing at every vendor the request may go to, so none was called; retry once the first one's circuit breaker closes (`Retry-After` says when).", body = ErrorResponse),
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
    let keep = crate::access::keeps_outputs(&crate::access::policy_for(&state, key_ctx.as_ref().and_then(|c| c.app_id.as_deref())).await, keep_header);
    // A word it doesn't take was refused with the rest of the request.
    let ktx2_textures = validated.request.ktx2_textures.as_deref().and_then(crate::types::Model3dKtx2Textures::parse);
    // Converting writes a file, so keeping nothing can promise only the
    // containers the vendor's job returns itself (the rule is the catalog's:
    // `ModelSchema::keep_nothing_refusal`).
    if !keep {
        let requested = validated.schema.resolve_output_formats(validated.request.output_formats.as_deref());
        if let Some(message) = validated.schema.keep_nothing_refusal(&requested, validated.request.format_source) {
            return crate::api::errors::error(StatusCode::BAD_REQUEST, "format_needs_keeping", &message);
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
        if validated.request.fbx_encoding == Some(crate::types::Model3dFbxEncoding::Ascii) {
            return option_needs_keeping("fbx_encoding", "writes the FBX as text", &validated.schema.id);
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

    // As the quote reads them; the source is read below.
    let mut extras = crate::api::middleware::validator::model3d_extras(&validated.schema, &validated.request);
    let priced = |extras: &Model3dExtras| {
        let params = serde_json::to_value(extras).unwrap_or_default();
        crate::capabilities::pricing::request_price_usd(&validated.schema, &validated.request.base, &params)
    };
    // The org's own credential (BYO), first as for an image.
    let org_creds = match org_credentials_at(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // What its limits refuse is refused before anything it names is read.
    let keys = state.router.keys_for(&validated.schema, &org_creds).await;
    let asked = Asked { model_id: &validated.schema.id, costs: Some(costs_something(&validated.schema, priced(&extras))), keys };
    let admitted = match admit(&state, key_ctx.as_ref(), &attribution, asked).await {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }

    let sent = &validated.request.base.reference_images;
    let reading = ready_references(&state, key_ctx.as_ref(), &validated.schema, sent, &validated.ctx, &gate);
    let materialized = match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), reading).await {
        Ok(m) => m,
        Err(resp) => return resp,
    };

    // Which vendor account this job runs on: a vendor's task ids are only good
    // on the account that made them, so chaining by task id needs it to match.
    let vendor_account = vendor_account(key_ctx.as_ref(), org_creds.has(&validated.schema.provider));

    // An operation's source (3D doc §3A): read, checked and converted before
    // anything is reserved or billed (§2 rule 6).
    let mut lineage: Option<serde_json::Value> = None;
    if let (Some(src), Some(crate::capabilities::ParamSpec::SourceModel(spec))) = (&validated.request.source_model, validated.schema.params.get("source_model"))
    {
        let reading = async {
            let source = resolve_source_model(&state, key_ctx.as_ref(), &validated, spec, src, &vendor_account, &gate).await;
            source.map_err(|refused| match refused {
                ChainRefusal::Hook(answer) => answer,
                ChainRefusal::Source(e) => source_refusal(&e, "source_model", &validated.schema.id).into_response(),
            })
        };
        match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), reading).await {
            Ok((input, record)) => {
                // Its vendor has the one it made itself.
                let sent = input.vendor_task_id.is_none();
                let adapter = state.router.registry.model3d_provider_for_request(&validated.schema.provider, org_creds.get(&validated.schema.provider)).await;
                if sent && adapter.is_some_and(|p| p.inlines_source()) && validated.ctx.room.in_json(input.bytes.len()).is_err() {
                    return source_refusal(&crate::proxy::model3d_source::SourceError::Busy, "source_model", &validated.schema.id).into_response();
                }
                extras.source = Some(input);
                lineage = Some(record);
            }
            Err(resp) => return resp,
        }
    }

    // This request's own price (3D doc §3G): what the quote said and the
    // charge will take. Held on the key's quota and on every budget before the
    // vendor is called; settled to the actual cost, or given back when nothing
    // came of it.
    let price = charged_price(&state, priced(&extras));
    let mut limits = match admitted.reserve(&state, Dearest::on(keys, price)).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let attributed = limits.attribution();

    // The vendor's free preflight (3D doc §3B), once the caller may run this
    // model at all: a mesh the vendor says it cannot rig is refused here,
    // and nothing reserved above is charged.
    let preflight = state.router.preflight_model3d(&validated.schema, &extras, &org_creds).await;
    match preflight {
        Ok(crate::providers::Preflight::Proceed { context }) => extras.preflight = context,
        Ok(crate::providers::Preflight::Refuse { code, message }) => {
            limits.settle(&state, Charge::NOTHING).await;
            let (status, param) = preflight_refusal(code, validated.request.source_model.is_some());
            return (status, Json(crate::api::middleware::validator::err_body(code, &message, param, &validated.schema.id))).into_response();
        }
        Err(e) => {
            limits.settle(&state, Charge::NOTHING).await;
            return failed_generation(
                &state,
                key_ctx.as_ref(),
                FailedGeneration {
                    what: "3D preflight",
                    id_prefix: "litegen-3d",
                    media_type: "model3d",
                    schema: &validated.schema,
                    latency_ms: start.elapsed().as_millis() as i64,
                    error: &e,
                    prompt: Some(&validated.request.base.prompt),
                    metadata: validated.request.base.metadata.as_ref(),
                    attributed: &attributed,
                },
            )
            .await;
        }
    }

    match state.router.generate_model3d_keeping(&validated.schema, &validated.request.base, &extras, &materialized, &org_creds, keep).await {
        Ok(mut response) => {
            response.metadata = validated.request.base.metadata_map();
            let latency = start.elapsed().as_millis() as i64;
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);

            let id = response.id.clone();
            let vendor_job = state.router.get_model3d_provider_job_id(&id).await;
            let vendor_key = state.router.get_vendor_key(&id).await;
            // The containers promised to this caller, and the plan the router's
            // job holds too, so the poller delivers exactly what the client's
            // poll would: neither the poller nor an answer from the row can
            // reach the router's own map of jobs.
            let delivery = crate::proxy::model3d_deliver::DeliveryPlan {
                keep_nothing: !keep,
                ..crate::proxy::model3d_deliver::DeliveryPlan::for_request(&validated.schema, &extras)
            };
            let mut metadata = serde_json::json!({
                "requested_formats": extras.output_formats,
                "delivery": delivery,
            });
            if !keep {
                metadata["keep_outputs"] = false.into();
            }
            // Lineage (3D doc §3D): the source's generation and hash, and how it
            // reached the vendor.
            if let Some(mut record) = lineage {
                record["delivery"] = serde_json::json!(extras.source.as_ref().and_then(|s| s.delivery()).map(|d| d.as_str()));
                metadata["source"] = record;
            }
            // The adapter's own continuation state — fal's status_url and
            // response_url, Meshy's preview task id: an adapter that needs more
            // than a job id to poll with has it only from here.
            if let Some(ctx) = state.router.get_model3d_stage_context(&id).await {
                metadata["stage_context"] = ctx;
            }
            let job = SubmittedJob {
                id: &id,
                media_type: "model3d",
                model: &response.model,
                provider: &response.provider,
                vendor_model: None,
                vendor_job: vendor_job.as_deref(),
                vendor_account: &vendor_account,
                vendor_key: vendor_key.as_deref(),
                cost,
                latency_ms: latency,
                base: &validated.request.base,
                ctx: &validated.ctx,
                params: serde_json::to_value(&extras).ok(),
                metadata,
            };
            // Nothing would ever poll it: stop it at the vendor (best effort).
            let let_go = {
                let (router, id, key) = (state.router.clone(), id.clone(), crate::providers::JobKey::recorded(vendor_key.as_deref()));
                async move {
                    let Some((handle, provider)) = router.forget_model3d_job(&id).await else { return };
                    if let Err(e) = key.scope(provider.cancel(&handle)).await {
                        tracing::warn!(generation_id = %id, error = %e, "could not cancel an unrecorded 3d job at the vendor");
                    }
                }
            };
            if let Err(why) = record_submitted(&state, key_ctx.as_ref(), job, limits, let_go).await {
                return generation_record_failed_response(why, &id, vendor_job.as_deref());
            }

            let mut resp = (StatusCode::OK, Json(response)).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            if let Some((k, v)) = dropped_header(&validated.dropped) {
                resp.headers_mut().insert(k, v);
            }
            resp
        }
        Err(e) => {
            limits.settle(&state, charge_of_failure(&e, &org_creds, &validated.schema.provider, price)).await;
            failed_generation(
                &state,
                key_ctx.as_ref(),
                FailedGeneration {
                    what: "3D generation",
                    id_prefix: "litegen-3d",
                    media_type: "model3d",
                    schema: &validated.schema,
                    latency_ms: start.elapsed().as_millis() as i64,
                    error: &e,
                    prompt: Some(&validated.request.base.prompt),
                    metadata: validated.request.base.metadata.as_ref(),
                    attributed: &attributed,
                },
            )
            .await
        }
    }
}

/// POST /v1/models3d/cost — Estimate cost for a 3D generation.
///
/// Runs the same validation as the matching generation route and calls no
/// vendor: a body this refuses, the generation refuses too, and so it does a
/// model the caller may not use. It asks for no budget and no quota: anybody
/// may ask what something costs.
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
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Models3D"
)]
pub async fn estimate_3d_cost(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    validated: ValidatedModel3d,
) -> impl IntoResponse {
    if let Err(resp) = may_use(&state, key_ctx.as_ref(), None, &validated.schema.id).await {
        return resp;
    }
    // Same credential resolution as `generate_3d` (and `estimate_video_cost`).
    // A single-tenant install commonly stores its 3D vendor key as an ORG
    // credential with no platform default: generations worked while this
    // endpoint answered 424 for the very same model, and aipix calls it before
    // every non-mock generation.
    let org_creds = match org_credentials_at(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }
    let extras = crate::api::middleware::validator::model3d_extras(&validated.schema, &validated.request);
    match state.router.quote_model3d(&validated.schema, &validated.request.base, &extras, &org_creds).await {
        Ok(est) => with_dropped((StatusCode::OK, Json(est)).into_response(), &validated.dropped),
        Err(e) => generation_error_response(state.mode, &e, None),
    }
}

/// The status of an adapter's free refusal, and the field it is about: 400 for parameters that can't go together, as the
/// validator answers them, and 422 for a source it can't work on.
fn preflight_refusal(code: &str, has_source: bool) -> (StatusCode, Option<&'static str>) {
    if code.starts_with("param_") {
        return (StatusCode::BAD_REQUEST, None);
    }
    (StatusCode::UNPROCESSABLE_ENTITY, has_source.then_some("source_model"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adapters_refusal_of_parameters_is_a_400_and_of_a_source_a_422() {
        assert_eq!(preflight_refusal("param_conflict", true), (StatusCode::BAD_REQUEST, None));
        assert_eq!(preflight_refusal("not_riggable", true), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_model")));
    }
}
