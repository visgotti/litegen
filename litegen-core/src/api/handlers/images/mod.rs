use super::*;
mod late;
use late::*;
mod keep;
use keep::*;
mod edit;
use edit::*;

/// POST /v1/images/generations — Generate images (OpenAI-compatible).
#[utoipa::path(
    post,
    path = "/v1/images/generations",
    request_body = ImageGenerationRequest,
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key."),
        ("X-Litegen-Keep-Outputs" = Option<String>, Header, description = "`false` keeps nothing for this request: no copy of the output is stored anywhere, and the answer carries the image itself or the vendor's own link (docs/storage-access.md). A request can keep less than its app does, never more; any other value is a 400 `invalid_keep_outputs_header`."),
        ("Prefer" = Option<String>, Header, description = "RFC 7240. `respond-async` answers 202 as soon as the vendor has the job; `wait=N` waits up to N seconds (at most the vendor timeout; on a model route, the deployment's `timeout_seconds`) and answers 202 if the job is still running then. Honoured only for a model whose vendor runs jobs (on a model route, every deployment's vendor), a request that keeps its output and isn't an edit litegen finishes itself; otherwise the call is synchronous (`Preference-Applied` absent). See docs/async-images.md."),
    ),
    responses(
        (status = 200, description = "Image generated successfully", body = ImageGenerationResponse,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
                ("X-Litegen-Cache" = String, description = "What the cache did: `hit` (answered from it), `miss` (looked up, not found) or `bypass` (off for this model, or the request sent `Cache-Control: no-cache`). See docs/gateway-settings.md."),
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
            )),
        (status = 400, description = "Bad request", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 422, description = "`region_too_small`: an edit region smaller than the vendor takes. A reference that names a generation litegen can't use (`reference_images`: unreadable, too large, a format the model doesn't take).", body = ErrorResponse),
        (status = 502, description = "Provider error", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 202, description = "The vendor has the job and litegen delivers its image later (`Prefer: respond-async`, or a `wait` it outlasted): poll `GET /v1/generations/{id}` or wait for the key's webhook.", body = ImageGenerationAccepted,
            headers(
                ("Location" = String, description = "`/v1/generations/{id}`."),
                ("Preference-Applied" = String, description = "The preference honoured: `respond-async`, `wait=N`, or both."),
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent, since the vendor may still run and bill the job; `vendor_job_id` names it when the vendor had accepted one. When that job can still be delivered, `generation_id` names the generation it goes to and `status` is `processing`.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set). `circuit_open`: on a model route, every deployment's circuit breaker is open, so no vendor was called; retry once the first one closes (`Retry-After` says when).", body = ErrorResponse),
    ),
    tag = "Images"
)]
pub async fn generate_image(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    validated: ValidatedImage,
) -> impl IntoResponse {
    // A stored generation named as an input is read only if the operator's
    // `file_access` hook allows it, as on the file route (SEC-FILEHOOK).
    let gate = FileGate::of(&chain, &headers);
    // The in-flight slot was acquired in the Validated* extractor (before the
    // body was buffered) and is held for this request via `validated._permit`.

    let start = std::time::Instant::now();
    // Refused before anything runs, references included.
    let keep_header = match crate::access::keep_header(&headers) {
        Ok(h) => h,
        Err(e) => return keep_header_rejection(&e),
    };

    let refs = match resolve_generation_refs(&state, key_ctx.as_ref(), &validated.request.base.reference_images, &gate).await {
        Ok(r) => r,
        Err(ChainRefusal::Source(e)) => return reference_error_response(&e, &validated.schema.id),
        Err(ChainRefusal::Hook(refused)) => return refused,
    };
    let mut materialized = match state.materializer.materialize(
        &validated.schema,
        refs,
        &validated.ctx,
    ).await {
        Ok(m) => m,
        Err(e) => return validation_rejection_response(&e.to_string(), 400, &validated.schema.id),
    };
    // A partial edit is checked against its init image and turned into the
    // model's own form here, before anything is reserved or billed.
    let edit = match apply_image_edit(&validated.schema, &validated.request, &mut materialized, state.materializer.publisher()).await {
        Ok(e) => e,
        Err(resp) => return resp,
    };

    // As the preflight read them (`image_extras`), with the edit made above.
    let extras = ImageExtras { edit, ..crate::api::middleware::validator::image_extras(&validated.schema, &validated.request) };

    // Resolve the calling app's BYO credential for this model's provider. A
    // server-side failure (bad secrets key / corrupt cred) early-returns a 500.
    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // A model route's deployments get the org's credential for their own
    // providers, looked up the same way (BYO-ROUTE).
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema, app_creds).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // No vendor would be reached: refused before anything is reserved. A
    // model route in effect decides by its deployments; otherwise the
    // model's own provider needs the org's credential or the gateway's
    // (FU-ROUTE).
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }

    // Keeping nothing (docs/storage-access.md): the image comes back inline,
    // and no store, cache or history copy sees it.
    let keep = crate::access::keeps_outputs(
        &crate::access::policy_for(&state, key_ctx.as_ref().and_then(|c| c.app_id.as_deref())).await,
        keep_header,
    );
    // Resolve the calling app's BYO image store (None → global store fallback).
    let app_store = if keep {
        resolve_app_image_store(&state, &key_ctx).await
    } else {
        Some(Arc::new(crate::proxy::storage::LocalStore) as Arc<dyn crate::proxy::storage::ImageStore>)
    };

    // Tenant scope for the (process-global) cache. Composed so distinct
    // principals can NEVER share a bucket: org+app keeps an app-scoped request
    // separate from a sibling app and from the org scope, and when no tenant is
    // resolved we fall back to the calling principal (key/user/master) instead
    // of a shared global bucket. See `cache_scope`.
    let cache_scope = match key_ctx.as_ref() {
        Some(ctx) => Some(cache_scope_for(ctx, crate::access::policy_for(&state, ctx.app_id.as_deref()).await)),
        None => None,
    };

    // Reserve the estimated cost against the key's quota BEFORE dispatch (the
    // real spend cap; see reserve_quota). Settled to the actual cost on success
    // and released on failure so a failed request is never billed.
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

    let log_metadata = validated.request.base.metadata.clone();
    // `Cache-Control: no-cache` / `no-store` opt this request out of the cache.
    let cache_policy = if keep {
        crate::proxy::cache::CachePolicy::from_headers(&headers)
    } else {
        crate::proxy::cache::CachePolicy::bypass()
    };
    // A job the vendor takes can be delivered late (docs/async-images.md)
    // when the adapter of the provider that takes it (on a model route, a
    // deployment's) can ask about it again, the result is kept, and no edit
    // is left for litegen to finish. `Prefer: respond-async` / `wait=N` (RFC
    // 7240) shortens the wait only when that holds whichever provider takes
    // the job; otherwise the call is synchronous, as the RFC lets a server
    // choose.
    let preserve = extras.edit.as_ref().is_some_and(|x| x.preserve.is_some());
    let deliverable = keep && !preserve;
    // Asked only for a caller who asked not to wait: asking builds an adapter
    // per deployment.
    let prefer = match image_wait_preference(&headers) {
        Some(p) if deliverable && late_wherever_taken(&state, &validated.schema, &org_creds).await => Some(p),
        _ => None,
    };
    // The org's own credentials, by provider, for a job that turns late: the
    // provider that took it is asked on the same credential whether it can
    // be asked about the job again, and its row records which account ran it.
    let late_creds = org_creds.clone();
    // A hit is served only while its generation has its files; the row read
    // to check is the one a hit answers from.
    let hit_check = KeptGeneration::new(state.db.clone());
    let call = state.router.generate_image_cached(&validated.schema, &validated.request.base, &extras, &materialized, org_creds, app_store, cache_scope.as_deref(), cache_policy, Some(&hit_check));
    let outcome = match prefer.as_ref() {
        Some((wait, _)) => crate::providers::with_wait(*wait, call).await,
        None => call.await,
    };
    match outcome {
        Ok((mut response, cache_outcome, to_cache)) => {
            response.metadata = validated.request.base.metadata_map();
            let latency = start.elapsed().as_millis() as i64;
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);
            // A cache hit costs the cached answer's price, or nothing with
            // `cache.charge_hits: false` (docs/gateway-settings.md).
            let hit = matches!(cache_outcome, crate::proxy::cache::CacheOutcome::Hit);
            let charged = if hit && !state.router.settings().cache.charge_hits { 0.0 } else { cost };
            if charged != cost {
                // Its answer says what it was charged.
                response.usage = Some(usage_from_row_cost(charged));
            }

            // Settle the reservation to the actual cost.
            settle_quota(&state, reserved, charged).await;
            limits.settle(&state, charged).await;

            // A cache hit answers with the earlier generation (its id and
            // files), but it is a request of its own, at what it was charged:
            // its log row (which says `cache_hit`) and artifact have an id of
            // their own.
            let log_id = match cache_outcome {
                crate::proxy::cache::CacheOutcome::Hit => format!("litegen-img-{}", Uuid::new_v4()),
                _ => response.id.clone(),
            };

            // Build artifact for drill-down storage
            let artifact = {
                let req_id = log_id.clone();
                let prompt = validated.request.base.prompt.clone();
                let neg = validated.request.base.negative_prompt.clone();
                let params = serde_json::to_value(&extras).ok();
                let refs_meta = build_refs_meta(&validated.request.base.reference_images);
                let first = response.data.first();
                let (output_kind, output_value, output_mime, output_truncated) = match first {
                    // Keeping nothing covers the request log too.
                    Some(img) if !keep => ("not_kept".to_string(), None, Some(img.content_type.clone()), false),
                    // A hit's answer is the earlier generation's, which holds
                    // the image: its artifact names that generation and copies
                    // nothing, so deleting the generation leaves no copy here.
                    Some(img) if hit => ("generation".to_string(), Some(response.id.clone()), Some(img.content_type.clone()), false),
                    Some(img) => {
                        if let Some(ref b64) = img.b64_json {
                            const CAP: usize = 2 * 1024 * 1024;
                            let truncated = b64.len() > CAP;
                            let value = if truncated { b64[..CAP].to_string() } else { b64.clone() };
                            ("b64".to_string(), Some(value), Some(img.content_type.clone()), truncated)
                        } else if let Some(ref url) = img.url {
                            ("url".to_string(), Some(url.clone()), Some(img.content_type.clone()), false)
                        } else {
                            ("error".to_string(), None, None, false)
                        }
                    }
                    None => ("error".to_string(), None, None, false),
                };
                RequestArtifact {
                    request_id: req_id,
                    media_type: "image".to_string(),
                    prompt: Some(prompt),
                    negative_prompt: neg,
                    params_json: params,
                    refs_meta_json: refs_meta,
                    output_kind,
                    output_value,
                    output_mime,
                    output_truncated,
                    error_message: None,
                    created_at: chrono::Utc::now(),
                    org_id: key_ctx.as_ref().and_then(|c| c.org_id.clone()),
                    app_id: key_ctx.as_ref().and_then(|c| c.app_id.clone()),
                }
            };

            // The request log's row and artifact, written while the images
            // are kept below, and awaited before the answer: a process that
            // stops or dies once it has answered keeps the record of what it
            // billed. On a tracked task, so a caller who hangs up can't cut
            // the writes, and a stop waits for them.
            let logged = {
                let db = state.db.clone();
                let (id, model, provider) = (log_id.clone(), response.model.clone(), response.provider.clone());
                let org_id = key_ctx.as_ref().and_then(|c| c.org_id.clone());
                let app_id = key_ctx.as_ref().and_then(|c| c.app_id.clone());
                let attributed = attributed.clone();
                crate::shutdown::spawn_tracked(async move {
                    let _ = db
                        .log_request(&id, &model, &provider, "completed", "image", charged, latency, None, log_metadata.as_ref(), org_id.as_deref(), app_id.as_deref())
                        .await;
                    if hit {
                        if let Err(e) = db.mark_cache_hit(&id).await {
                            tracing::warn!(request_id = %id, error = %e, "could not mark a cache hit's log row");
                        }
                    }
                    crate::management::enforce::attribute(&db, &id, &attributed).await;
                    if let Err(e) = db.insert_request_artifact(&artifact).await {
                        tracing::warn!(error = %e, request_id = %artifact.request_id, "Failed to store request artifact");
                    }
                })
            };

            // Keep the images and give the result a row (L3): a client can
            // then read it back by id, chain it as a reference, and download it
            // for 7 days with a litegen key. Awaited, so the row exists when the
            // response does; but the caller already holds the image, so a
            // failed write is logged rather than failing the request.
            // A cached answer is the earlier generation's: its row and files
            // are kept already, and its links come from them. The row is the
            // one the cache's check read; a hit never writes one of its own.
            let earlier = if hit { hit_check.take_row() } else { None };
            let kept = match earlier.as_ref() {
                Some(row) => generation_assets(row),
                None if hit => Vec::new(),
                None => keep_image_result(&state, key_ctx.as_ref(), &response, &validated, cost, attributed.end_user.as_deref(), keep).await,
            };
            // Only now, with its row written, does a fresh answer enter the
            // cache: an identical request finds it with its row behind it,
            // never without (review 2026-11-15 round 3, finding 4).
            if let Some(answer) = to_cache {
                state.router.cache_answer(answer).await;
            }
            // An image returned by URL (an S3 image store) goes out as the
            // app's access mode says; inline images are the caller's already.
            if response.data.iter().any(|d| d.url.is_some()) {
                let owner = earlier.as_ref().map_or_else(|| FileOwner::made_by(&response.id, key_ctx.as_ref()), FileOwner::of);
                let presenter = presenter_for(&state, key_ctx.as_ref(), &owner).await;
                for (i, image) in response.data.iter_mut().enumerate() {
                    let Some(stored) = image.url.clone() else { continue };
                    // The file route's index: its position among what was kept.
                    let index = kept.iter().position(|a| a.index as usize == i);
                    let (url, expires) = presenter.url(index, &stored).await;
                    image.url = Some(url);
                    image.expires_at = expires;
                }
            }

            if let Err(e) = logged.await {
                tracing::warn!(request_id = %response.id, error = %e, "the image request's log writes did not finish");
            }
            // An app (or org) deleted while this ran: what it wrote since is
            // removed, and the files it kept recorded for deletion.
            {
                let made = (!hit).then_some(response.id.as_str());
                let urls: Vec<String> = if made.is_some() { kept.iter().filter(|a| a.kept).map(|a| a.url.clone()).collect() } else { Vec::new() };
                crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &log_id, made, &urls).await;
            }
            let mut resp = (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            resp.headers_mut().insert("x-litegen-cache", axum::http::HeaderValue::from_static(cache_outcome.as_str()));
            if let Some((k, v)) = dropped_header(&validated.dropped) {
                resp.headers_mut().insert(k, v);
            }
            resp
        }
        Err(e) => {
            // A job the vendor took and is still running is delivered later,
            // never lost to litegen's deadline: it gets a row the poller
            // finishes, when the provider that took it (on a model route, the
            // deployment's, not the model's own) can be asked about it again.
            if let (crate::proxy::router::ProxyError::VendorTimeout { provider, .. }, Some(job)) = (&e, extras.vendor_job.get()) {
                if deliverable && resumable_at(&state, provider, &late_creds, &validated.schema).await {
                    let vendor_account = match (late_creds.has(provider), key_ctx.as_ref().and_then(|c| c.org_id.as_deref())) {
                        (true, Some(org)) => format!("org:{org}"),
                        _ => "platform".to_string(),
                    };
                    let late = LateImage { job, provider: provider.clone(), vendor_account, resume: extras.vendor_job.resume(), response_format: extras.response_format.clone(), price, prefer };
                    return accept_late_image(&state, key_ctx.as_ref(), &validated, &extras, late, reserved, limits, attributed, start).await;
                }
            }
            // Nothing was delivered — release the reservation so a failed
            // request is never billed.
            settle_quota(&state, reserved, 0.0).await;
            limits.settle(&state, 0.0).await;
            error!(error = %e, "Image generation failed");
            log_failed_generation(&state, key_ctx.as_ref(), FailedGeneration {
                id_prefix: "litegen-img",
                media_type: "image",
                schema: &validated.schema,
                latency_ms: start.elapsed().as_millis() as i64,
                error: &e,
                prompt: &validated.request.base.prompt,
                metadata: log_metadata.as_ref(),
                attributed: &attributed,
            })
            .await;
            generation_error_response(&e)
        }
    }
}

// ─── Image Segmentation (PixelGenie L7) ──────────────────────────────────────

/// POST /v1/images/segmentations — Masks for what point, box or text prompts
/// select in an image, answered at once.
#[utoipa::path(
    post,
    path = "/v1/images/segmentations",
    request_body = ImageSegmentationRequest,
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key."),
    ),
    responses(
        (status = 200, description = "What the prompts selected: one mask per object, best first, billed once per request at the row's price", body = ImageSegmentationResponse,
            headers(
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Refused before anything is billed. `param_unsupported`: a field the request has no such name for (`prompt` for `prompts`, say), when `strict` is true (the default). `param_required`: no prompts, or an empty text prompt. `capability_unsupported`: a prompt type the model does not take (its `segmentation_prompts`). `param_out_of_range`: more prompts than the model takes, more than one text prompt, a point label other than 0 or 1, or a box with no area. `param_conflict`: a text prompt mixed with point or box prompts, or only label-0 points. `prompt_out_of_bounds`: a point or box outside the image. `image_unreadable`: not base64 of a PNG, JPEG, WebP or GIF. `model_task_mismatch`: not a segmentation model. `model_media_type_mismatch`: not an image model.", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 402, description = "`quota_exceeded` / `budget_exceeded`: the key's quota or a budget it counts against is spent.", body = ErrorResponse),
        (status = 429, description = "`rate_limit_exceeded`: the key's requests per minute (`Retry-After` is set); or the vendor's own rate limit, retryable.", body = ErrorResponse),
        (status = 503, description = "litegen is at capacity (`server_at_capacity`: as many requests running as `backpressure.max_in_flight` allows, or as many request bodies held as it may; `Retry-After` is set), or the app's bucket can't be reached; retry shortly.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 502, description = "Provider error", body = ErrorResponse),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent.", body = ErrorResponse),
    ),
    tag = "Images"
)]
pub async fn segment_image(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    validated: crate::api::middleware::validator::ValidatedSegmentation,
) -> impl IntoResponse {
    let start = std::time::Instant::now();
    let schema = &validated.schema;
    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if app_creds.is_none() && !state.router.has_image_provider(&schema.provider).await {
        return provider_not_configured_response(&schema.provider);
    }
    // Reserved at the row's price before the vendor is called; settled to the
    // charge, or released when nothing came back (as generate_image does).
    let charge_key = key_ctx.as_ref().and_then(|c| c.key_id);
    let price = charged_price(&state, crate::capabilities::pricing::row_price_usd(schema));
    let reserved = match reserve_quota(&state, charge_key, price).await {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let mut limits = match crate::management::enforce::begin(&state, key_ctx.as_ref(), &attribution, &schema.id, price).await {
        Ok(g) => g,
        Err(resp) => {
            settle_quota(&state, reserved, 0.0).await;
            return resp;
        }
    };
    let attributed = limits.attribution();
    let result = state.router.segment_image(schema, &validated.input, app_creds).await;
    let latency = start.elapsed().as_millis() as i64;
    let (org_id, app_id) = (key_ctx.as_ref().and_then(|c| c.org_id.clone()), key_ctx.as_ref().and_then(|c| c.app_id.clone()));
    let db = state.db.clone();
    let log_metadata = validated.metadata.clone();
    match result {
        Ok(mut response) => {
            response.metadata = log_metadata.clone().and_then(|m| serde_json::from_value(m).ok());
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);
            // The request log's row, written while the charge is settled and
            // awaited before the answer, as an image's is.
            let (id, model, provider) = (response.id.clone(), response.model.clone(), response.provider.clone());
            let logged = crate::shutdown::spawn_tracked(async move {
                let _ = db
                    .log_request(&id, &model, &provider, "completed", "image", cost, latency, None, log_metadata.as_ref(), org_id.as_deref(), app_id.as_deref())
                    .await;
                crate::management::enforce::attribute(&db, &id, &attributed).await;
            });
            settle_quota(&state, reserved, cost).await;
            limits.settle(&state, cost).await;
            if let Err(e) = logged.await {
                tracing::warn!(request_id = %response.id, error = %e, "the segmentation's log writes did not finish");
            }
            // Its org or app deleted while it ran: its rows go too.
            crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &response.id, None, &[]).await;
            let mut resp = (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            if let Some((k, v)) = dropped_header(&validated.dropped) {
                resp.headers_mut().insert(k, v);
            }
            resp
        }
        Err(e) => {
            error!(error = %e, "Image segmentation failed");
            // The row is tenant-readable: never a panic's text (review #7).
            let (model, provider, err_msg) = (schema.id.clone(), schema.provider.clone(), e.logged_message());
            // Its log row, as a success's: written while the reservation is
            // released, and awaited before the answer.
            let id = format!("litegen-seg-{}", Uuid::new_v4());
            let request_id = id.clone();
            let logged = crate::shutdown::spawn_tracked(async move {
                let _ = db
                    .log_request(&id, &model, &provider, "failed", "image", 0.0, latency, Some(&err_msg), log_metadata.as_ref(), org_id.as_deref(), app_id.as_deref())
                    .await;
                crate::management::enforce::attribute(&db, &id, &attributed).await;
            });
            settle_quota(&state, reserved, 0.0).await;
            limits.settle(&state, 0.0).await;
            if let Err(join) = logged.await {
                tracing::warn!(error = %join, "the failed segmentation's log writes did not finish");
            }
            // Its org or app deleted while it ran: its rows go too.
            crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &request_id, None, &[]).await;
            generation_error_response(&e)
        }
    }
}

/// POST /v1/images/cost — Estimate cost for image generation.
///
/// Runs the same validation as the matching generation route and calls no
/// vendor: a body this refuses, the generation refuses too.
#[utoipa::path(
    post,
    path = "/v1/images/cost",
    request_body = ImageGenerationRequest,
    responses(
        (status = 200, description = "Cost estimate", body = CostEstimate,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Bad request (validation failed)", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Images"
)]
pub async fn estimate_image_cost(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    validated: ValidatedImage,
) -> impl IntoResponse {
    let app_creds = match resolve_org_provider_credential(&state, &key_ctx, &validated.schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // Served exactly where the generation is (FU-ROUTE).
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema, app_creds).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }
    match state.router.estimate_image_cost(&validated.schema, &validated.request, &org_creds).await {
        Ok(estimate) => with_dropped((StatusCode::OK, Json(serde_json::to_value(estimate).unwrap())).into_response(), &validated.dropped),
        Err(e) => {
            generation_error_response(&e)
        }
    }
}
