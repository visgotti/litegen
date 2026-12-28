use super::*;
use crate::management::enforce::{admit, may_use, Asked, Charge};
use crate::proxy::cache::{AnswerToCache, CacheOutcome, CachePolicy};
use crate::proxy::router::Dearest;
mod late;
use late::*;
mod keep;
use keep::*;
mod edit;
use edit::*;
mod status;
pub use status::*;

/// POST /v1/images/generations — Generate images (OpenAI-compatible).
#[utoipa::path(
    post,
    path = "/v1/images/generations",
    request_body = ImageGenerationRequest,
    params(
        ("X-Litegen-End-User" = Option<String>, Header, description = "Your own customer the request is for: 1 to 256 characters, in UTF-8. Its block, budget and file rules apply, and its spend is reported (docs/management-api.md)."),
        ("X-Litegen-Tags" = Option<String>, Header, description = "Comma-separated tags for spend reports: at most 20, each at most 64 characters, in UTF-8."),
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key, and neither does a failure that may pass and of which the vendor made nothing (`retryable` is true): send that again with the same key."),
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
        (status = 402, description = "`quota_exceeded` / `budget_exceeded`: the key's quota, or a budget the request counts against, doesn't cover it.", body = ErrorResponse),
        (status = 403, description = "`model_not_allowed`: the org, the app or a limit doesn't allow the model. `end_user_blocked`: the end user is blocked. Both before anything the request names is read.", body = ErrorResponse),
        (status = 429, description = "`rate_limit_exceeded`: a requests-per-minute limit (`Retry-After` is set). `parallel_limit_exceeded`: as many requests in flight as a limit allows. Or the vendor's own rate limit, retryable.", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor. `files_deleted`: a request with this `Idempotency-Key` was answered with a picture that has been deleted since (`generation_id` names it). Nothing ran; a new key has another made.", body = ErrorResponse),
        (status = 422, description = "`region_too_small`: an edit region smaller than the vendor takes. A reference that names a generation litegen can't use (`reference_images`: unreadable, too large, a format the model doesn't take). Or the files the request names are together more than litegen holds for one request (`source_too_large`; docs/gateway-settings.md).", body = ErrorResponse),
        (status = 502, description = "Provider error", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 202, description = "The vendor has the job and litegen delivers its image later (`Prefer: respond-async`, or a `wait` it outlasted): poll `GET /v1/generations/{id}` or wait for the key's webhook.", body = ImageGenerationAccepted,
            headers(
                ("Location" = String, description = "`../generations/{id}`: the generation, relative to this request's own URL."),
                ("Preference-Applied" = String, description = "The preference honoured: `respond-async`, `wait=N`, or both."),
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 504, description = "`vendor_timeout`: the vendor did not answer in time. Never re-sent, since the vendor may still run and bill the job; `vendor_job_id` names it when the vendor had accepted one. Nor is it to be sent again: `retryable` is false, and so is the header `x-should-retry`, which OpenAI's SDKs obey. When that job can still be delivered, `generation_id` names the generation it goes to and `status` is `processing`.", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
        (status = 503, description = "`source_unavailable`: a file the request names, a generation's or an upload, can't be read from its storage just now, or an image can't be stored for a vendor that takes only links; try again (`Retry-After` is set). `server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies, and files that requests name, as it may; retry shortly (`Retry-After` is set). `circuit_open`: the model keeps failing at every vendor the request may go to, so none was called; retry once the first one's circuit breaker closes (`Retry-After` says when). `route_rate_limited`: every deployment of the model's route has been sent as many requests as it may this minute (`rpm_limit`); `Retry-After` says when to retry.", body = ErrorResponse),
    ),
    tag = "Images"
)]
pub async fn generate_image(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    mut validated: ValidatedImage,
) -> impl IntoResponse {
    // A stored generation named as an input is read only if the operator's
    // `file_access` hook allows it, as on the file route (SEC-FILEHOOK).
    let gate = FileGate::of(&chain, &headers);
    let start = std::time::Instant::now();
    // Refused before anything runs, references included.
    let keep_header = match crate::access::keep_header(&headers) {
        Ok(h) => h,
        Err(e) => return keep_header_rejection(&e),
    };
    // As the preflight read them (`image_extras`).
    let mut extras = crate::api::middleware::validator::image_extras(&validated.schema, &validated.request);
    // The org's own credentials (BYO), for its model's provider and for a
    // model route's deployments. A server-side failure (bad secrets key,
    // corrupt credential) early-returns a 500. First of all, since whose keys
    // it may run on decides whether what the gateway lets the org use holds it.
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema.provider, &validated.plan).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    // `Cache-Control: no-cache` / `no-store` opt this request out of the cache.
    let cache_policy = CachePolicy::from_headers(&headers);
    // What its limits refuse is refused before anything it names is read. Only a
    // cached answer that is free is known by what it names, and asks nothing of
    // a budget.
    let keys = state.router.keys_over(&mut validated.plan, &validated.schema, &org_creds).await;
    let costs = costs_something(&validated.schema, validated.plan.dearest().of_all());
    let costs = (!state.router.may_be_free(&validated.plan, cache_policy)).then_some(costs);
    let asked = Asked { model_id: &validated.schema.id, costs, keys };
    let admitted = match admit(&state, key_ctx.as_ref(), &attribution, asked).await {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let org_creds = if admitted.own_keys_only() { state.router.own_keys_alone(&mut validated.plan, &validated.schema, org_creds).await } else { org_creds };
    // No vendor would be reached: refused before anything it names is
    // read. A model route in effect decides by its deployments; otherwise the
    // model's own provider needs the org's credential or the gateway's
    // (FU-ROUTE).
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }

    let sent = &validated.request.base.reference_images;
    let reading = ready_references(&state, key_ctx.as_ref(), &validated.schema, sent, &validated.ctx, &gate);
    let mut materialized = match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), reading).await {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    // A partial edit is checked against its init image and turned into the
    // model's own form here, before anything is reserved or billed.
    let editing = async {
        let edit = apply_image_edit(
            &validated.schema,
            &validated.request,
            &mut materialized,
            state.materializer.publisher(),
            &validated.ctx.room,
            validated.ctx.marks,
        )
        .await;
        edit.map_err(|refused| refused.answer(&state, &validated.schema.id).into_response())
    };
    extras.edit = match fetched((&validated.place, &validated.ctx.room), key_ctx.as_ref(), editing).await {
        Ok(e) => e,
        Err(resp) => return resp,
    };

    // Keeping nothing (docs/storage-access.md): the image comes back inline,
    // and no store, cache or history copy sees it.
    let app_id = key_ctx.as_ref().and_then(|c| c.app_id.clone());
    let policy = crate::access::policy_for(&state, app_id.as_deref()).await;
    let keep = crate::access::keeps_outputs(&policy, keep_header);
    let cache_policy = if keep { cache_policy } else { CachePolicy::bypass() };
    // Tenant scope for the (process-global) cache. Composed so distinct
    // principals can NEVER share a bucket: org+app keeps an app-scoped request
    // separate from a sibling app and from the org scope, and when no tenant is
    // resolved we fall back to the calling principal (key/user/master) instead
    // of a shared global bucket. See `cache_scope`.
    let cache_scope = key_ctx.as_ref().map(|ctx| cache_scope_for(ctx, policy));
    // A hit is served only while its generation has its files; the row read
    // to check is the one a hit answers from.
    let hit_check = KeptGeneration::new(state.db.clone());
    let asked = || AnswerToCache::new(cache_scope.as_deref(), &validated.schema.id, &validated.request.base, &extras, &materialized, &validated.ctx.blob_parts);
    let looked = state.router.look_in_cache(&validated.plan, cache_policy, asked, Some(&hit_check)).await;
    // A hit costs the cached answer's price, or nothing with
    // `cache.charge_hits: false` (docs/gateway-settings.md).
    let free = looked.is_hit() && !state.router.settings().cache.charge_hits;

    // This request's own price (3D doc §3G): what the quote said and the
    // charge will take, or on a model route the most any of the deployments it
    // may go to costs. Held on the key's quota and on every budget before a
    // vendor is called; settled to the actual cost, or given back when nothing
    // came of it. A free hit has none.
    let dearest = validated.plan.dearest().each(|usd| charged_price(&state, usd));
    let held = if free { Ok(admitted.free()) } else { admitted.reserve(&state, dearest).await };
    let mut limits = match held {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let org_creds = if limits.own_keys_only() { state.router.own_keys_alone(&mut validated.plan, &validated.schema, org_creds).await } else { org_creds };
    let attributed = limits.attribution();
    // Where its images go is known before they are made: a database that goes
    // away meanwhile doesn't keep them from being kept.
    let home = if keep && !looked.is_hit() { home_of(&state, app_id.as_deref()).await } else { Ok(None) };

    let log_metadata = validated.request.base.metadata.clone();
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
        Some(p) if deliverable && late_wherever_taken(&state, &validated, &org_creds).await => Some(p),
        _ => None,
    };
    let another = ForAnotherRow {
        state: &state,
        key_ctx: key_ctx.as_ref(),
        gate: &gate,
        sent: &validated.request.base.reference_images,
        ctx: &validated.ctx,
        place: &validated.place,
    };
    let call = crate::proxy::router::ImageCall {
        schema: &validated.schema,
        base: &validated.request.base,
        extras: &extras,
        materialized: &materialized,
        plan: &validated.plan,
        ready: &another,
    };
    let call = state.router.generate_image_cached(call, &org_creds, looked);
    let outcome = match prefer.as_ref() {
        Some((wait, _)) => crate::providers::with_wait(*wait, call).await,
        None => call.await,
    };
    match outcome {
        Ok(crate::proxy::router::ImageAnswer { mut response, cache: cache_outcome, images, to_cache }) => {
            let latency = start.elapsed().as_millis() as i64;
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);
            let hit = cache_outcome == CacheOutcome::Hit;
            let charged = if free { 0.0 } else { cost };
            if charged != cost {
                // Its answer says what it was charged.
                response.usage = Some(usage_from_row_cost(charged));
            }

            // Settle the reservation to the actual cost.
            limits.settle(&state, Charge::of(charged, !hit && !org_creds.has(&response.provider))).await;
            crate::measures::generation(crate::measures::Ended {
                media: "image",
                provider: &response.provider,
                model: &response.model,
                status: if hit { "cached" } else { "completed" },
                took: start.elapsed(),
                charged_usd: charged,
            });
            crate::api::requests::made(&response.id);

            // A cache hit answers with the earlier generation (its id and
            // files), but it is a request of its own, at what it was charged:
            // its log row (which says `cache_hit`) and artifact have an id of
            // their own.
            let log_id = match cache_outcome {
                CacheOutcome::Hit => format!("litegen-img-{}", Uuid::new_v4()),
                _ => response.id.clone(),
            };

            // The request log's row, written while the images are kept below,
            // and awaited before the answer: a process that stops or dies once
            // it has answered keeps the record of what it billed. On a tracked
            // task, so a caller who hangs up can't cut the writes, and a stop
            // waits for them.
            let logged = {
                let db = state.db.clone();
                let (id, model, provider) = (log_id.clone(), response.model.clone(), response.provider.clone());
                let (key_ctx, attributed) = (key_ctx.clone(), attributed.clone());
                let (tried, logged) = tokio::sync::oneshot::channel();
                crate::shutdown::spawn_tracked(async move {
                    let request = crate::db::LoggedRequest {
                        id: &id,
                        model: &model,
                        provider: &provider,
                        status: "completed",
                        media_type: "image",
                        cost_usd: charged,
                        latency_ms: latency,
                        error: None,
                        metadata: log_metadata.as_ref(),
                        org_id: key_ctx.as_ref().and_then(|c| c.org_id.as_deref()),
                        app_id: key_ctx.as_ref().and_then(|c| c.app_id.as_deref()),
                        attributed: Some(&attributed),
                        cache_hit: hit,
                    };
                    log_what_was_made(&*db, key_ctx.as_ref(), &request, tried).await;
                });
                logged
            };

            // Keep the images and give the result a row (L3): a client can
            // then read it back by id, chain it as a reference, and download it
            // while it is kept with a litegen key. Awaited, so the row exists when the
            // response does; but the caller already holds the image, so one that
            // can't be written just now fails nothing: it follows.
            // A cached answer is the earlier generation's: its row and files
            // are kept already, and its links come from them. The row is the
            // one the cache's check read; a hit never writes one of its own.
            let earlier = if hit { hit_check.take_row() } else { None };
            let KeptImages { files: kept, recorded } = match earlier.as_ref() {
                Some(row) => KeptImages { files: generation_assets(row), recorded: true },
                None if hit => KeptImages { files: Vec::new(), recorded: true },
                None => {
                    // Its vendor has answered, and nothing runs any more. The bucket
                    // may be anybody's, and slow, so another request has the
                    // place, where there is room for the images meanwhile.
                    let held = images.iter().map(|image| image.len() as u64).sum();
                    let keeping = keep_image_result(&state, key_ctx.as_ref(), &mut response, images, &validated, cost, &attributed, home);
                    match validated.ctx.room.copy(held) {
                        Ok(()) => validated.place.free_while(keeping).await,
                        Err(_) => keeping.await,
                    }
                }
            };
            // Only now, with its row written, does a fresh answer enter the
            // cache: an identical request finds it with its row behind it,
            // never without (review 2026-11-15 round 3, finding 4).
            if let Some(answer) = to_cache {
                state.router.cache_answer(answer, &response).await;
            }
            // What the log keeps of the request itself, written the same way: on
            // a tracked task, awaited before the answer.
            let artifact = {
                let req_id = log_id.clone();
                let prompt = validated.request.base.prompt.clone();
                let neg = validated.request.base.negative_prompt.clone();
                let params = serde_json::to_value(&extras).ok();
                let refs_meta = build_refs_meta(&validated.request.base.reference_images);
                let first = response.data.first();
                let file = kept.iter().find(|file| file.index == 0).map(|file| file.url.clone());
                let (output_kind, output_value, output_mime, output_truncated) = match first {
                    // Keeping nothing covers the request log too.
                    Some(img) if !keep => ("not_kept".to_string(), None, Some(img.content_type.clone()), false),
                    // A hit's answer is the earlier generation's, which holds
                    // the image: its artifact names that generation and copies
                    // nothing, so deleting the generation leaves no copy here.
                    Some(img) if hit => ("generation".to_string(), Some(response.id.clone()), Some(img.content_type.clone()), false),
                    // The file that was kept of it: a copy here would be as large
                    // again, in the database, with every request.
                    Some(img) if file.is_some() => ("url".to_string(), file, Some(img.content_type.clone()), false),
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
            let described = describe_what_was_made(state.db.clone(), artifact);
            response.metadata = validated.request.base.metadata_map();
            // A hit's files are the earlier generation's, and as old as that. A fresh image's row is a moment younger than its answer.
            let files: Vec<_> = kept.iter().filter(|file| file.kept).map(|file| crate::store::KeptFile { url: file.url.clone(), place: None }).collect();
            let made = earlier.as_ref().map(|row| row.created_at).or_else(|| chrono::DateTime::from_timestamp(response.created, 0)).unwrap_or_default();
            let (keeping, own) = (policy.keeping(&state.router.config.image_storage), &*state.router.model3d_store);
            response.files_kept_until = crate::proxy::retention::kept_until(keeping, own, &response.id, made, &files).await;
            // An image returned by URL goes out as the app's access mode says;
            // inline images are the caller's already.
            if response.data.iter().any(|d| d.url.is_some()) {
                let owner = earlier.as_ref().map_or_else(|| FileOwner::made_by(&response.id, key_ctx.as_ref()), FileOwner::of);
                let mut known = crate::access::present::PresenterCache::knowing(app_id.clone(), policy);
                let presenting = crate::access::present::Presenting::of(&state);
                let presenter = presenting.presenter_cached(&owner, crate::access::present::Viewer::Caller(key_ctx.as_ref()), &mut known).await;
                for (i, image) in response.data.iter_mut().enumerate() {
                    let Some(stored) = image.url.clone() else { continue };
                    // The file route's index: its position among what was kept.
                    let index = kept.iter().position(|a| a.index as usize == i);
                    let (url, expires) = presenter.url(index, &stored).await;
                    image.url = Some(url);
                    image.expires_at = expires;
                }
            }

            _ = tokio::join!(logged, described);
            // An app (or org) deleted while this ran: what it wrote since is
            // removed, and the files it kept recorded for deletion.
            {
                let made = (!hit).then_some(response.id.as_str());
                let urls: Vec<String> = if made.is_some() { kept.iter().filter(|a| a.kept).map(|a| a.url.clone()).collect() } else { Vec::new() };
                crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &log_id, made, &urls).await;
            }
            // What its key records of it, where it has one: the files, by the
            // generation that names them. Until that has its row, the whole answer.
            let in_files =
                (recorded && headers.contains_key("idempotency-key")).then(|| crate::api::middleware::recorded::InFiles::of(&mut response, &kept)).flatten();
            let mut resp = (StatusCode::OK, Json(response)).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            if let Some(in_files) = in_files {
                resp.extensions_mut().insert(in_files);
            }
            resp.headers_mut().insert("x-litegen-cache", axum::http::HeaderValue::from_static(cache_outcome.as_str()));
            if let Some((k, v)) = dropped_header(&validated.plan.dropped(&validated.dropped)) {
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
                let own_row = validated.plan.chosen_row();
                if deliverable && resumable_at(&state, provider, &org_creds, own_row.unwrap_or(&validated.schema)).await {
                    let vendor_account = vendor_account(key_ctx.as_ref(), org_creds.has(provider));
                    let late = LateImage {
                        job,
                        provider: provider.clone(),
                        vendor_model: own_row.map(|row| row.id.clone()),
                        vendor_account,
                        vendor_key: extras.vendor_job.vendor_key(),
                        resume: extras.vendor_job.resume(),
                        response_format: extras.response_format.clone(),
                        price: charged_price(&state, validated.plan.chosen_usd()),
                        prefer,
                    };
                    return accept_late_image(&state, key_ctx.as_ref(), &validated, &extras, late, limits, start).await;
                }
            }
            // Nothing was delivered — release the reservation so a failed
            // request is never billed.
            let price = charged_price(&state, validated.plan.chosen_usd());
            limits.settle(&state, charge_of_failure(&e, &org_creds, validated.plan.chosen_provider().unwrap_or(&validated.schema.provider), price)).await;
            failed_generation(
                &state,
                key_ctx.as_ref(),
                FailedGeneration {
                    what: "Image generation",
                    id_prefix: "litegen-img",
                    media_type: "image",
                    schema: &validated.schema,
                    latency_ms: start.elapsed().as_millis() as i64,
                    error: &e,
                    prompt: Some(&validated.request.base.prompt),
                    metadata: log_metadata.as_ref(),
                    attributed: &attributed,
                },
            )
            .await
        }
    }
}

/// OpenAI's form for an edit. litegen's other image fields may stand beside these, each by its own name.
// The document's alone: `middleware::openai_edit` reads the form.
#[allow(dead_code)]
#[derive(utoipa::ToSchema)]
pub struct ImageEditForm {
    /// The model, by its id: one that edits a picture (`GET /v1/models?supports=image_to_image`).
    model: String,
    /// What to make of the picture.
    prompt: String,
    #[schema(schema_with = pictures)]
    image: Vec<Vec<u8>>,
    #[schema(schema_with = mask, required = false)]
    mask: Option<Vec<u8>>,
    /// Width and height in pixels, as `1024x1024`. `auto`, or none, leaves it to the model.
    size: Option<String>,
    /// How much work goes into the picture: one of the model's `params.quality`, or `auto`.
    quality: Option<String>,
    /// `transparent`, `opaque`, or `auto`.
    background: Option<String>,
    /// `png`, `webp` or `jpeg`, by the model.
    output_format: Option<String>,
    /// What the answer holds of the picture: `url` or `b64_json`.
    response_format: Option<String>,
    /// 1: litegen makes one picture a request.
    n: Option<u32>,
    /// Your own customer, as OpenAI has it. litegen keeps to budgets and blocks by the header `X-Litegen-End-User`.
    user: Option<String>,
}

/// A file in a form.
fn file() -> utoipa::openapi::schema::ObjectBuilder {
    use utoipa::openapi::schema::{KnownFormat, ObjectBuilder, SchemaFormat, Type};
    ObjectBuilder::new().schema_type(Type::String).format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
}

fn mask() -> utoipa::openapi::schema::ObjectBuilder {
    file().description(Some(
        "Which part of the first picture to edit: a PNG of the same size that is transparent there. One in black and white, as `POST /v1/images/generations` takes it, is refused.",
    ))
}

fn pictures() -> utoipa::openapi::schema::ArrayBuilder {
    utoipa::openapi::schema::ArrayBuilder::new().items(file()).description(Some(
        "The picture to edit: a PNG, a JPEG or a WebP. Several go as `image[]` each: the first is edited, and the model looks at the others.",
    ))
}

/// POST /v1/images/edits — Edit a picture, asked for as OpenAI's API has it, so that its SDKs' `images.edit` works here.
///
/// It is the request that `POST /v1/images/generations` takes with the picture as its `init` reference, and is checked, billed, kept
/// and answered as that. Pictures by URL go as JSON: `{"model": …, "prompt": …, "images": [{"image_url": "https://…"}]}`, and a
/// `mask` the same way; `file_id` instead names an upload (`POST /v1/uploads`). See docs/openai-sdk.md.
#[utoipa::path(
    post,
    path = "/v1/images/edits",
    request_body(content = ImageEditForm, content_type = "multipart/form-data"),
    responses((status = 200, description = "The edited picture", body = ImageGenerationResponse)),
    tag = "Images"
)]
pub async fn edit_image(
    state: State<Arc<AppState>>,
    key_ctx: OptionalKeyContext,
    attribution: crate::management::enforce::RequestAttribution,
    chain: ChainRequest,
    headers: axum::http::HeaderMap,
    validated: ValidatedImage,
) -> impl IntoResponse {
    generate_image(state, key_ctx, attribution, chain, headers, validated).await
}

// ─── Image Segmentation (PixelGenie L7) ──────────────────────────────────────

/// POST /v1/images/segmentations — Masks for what point, box or text prompts
/// select in an image, answered at once.
#[utoipa::path(
    post,
    path = "/v1/images/segmentations",
    request_body = ImageSegmentationRequest,
    params(
        ("X-Litegen-End-User" = Option<String>, Header, description = "Your own customer the request is for: 1 to 256 characters, in UTF-8. Its block, budget and file rules apply, and its spend is reported (docs/management-api.md)."),
        ("X-Litegen-Tags" = Option<String>, Header, description = "Comma-separated tags for spend reports: at most 20, each at most 64 characters, in UTF-8."),
        ("Idempotency-Key" = Option<String>, Header, description = "1–255 visible ASCII characters. The same key and the same request within 24 hours replay the first response (`Idempotent-Replayed: true`) and bill nothing; the same key with a different request is a 409. A request refused before any vendor was called does not spend the key, and neither does a failure that may pass and of which the vendor made nothing (`retryable` is true): send that again with the same key."),
    ),
    responses(
        (status = 200, description = "What the prompts selected: one mask per object, best first, billed once per request at the row's price", body = ImageSegmentationResponse,
            headers(
                ("Idempotent-Replayed" = String, description = "`true` when this is the stored response of an earlier request with the same `Idempotency-Key`; nothing ran and nothing was billed. Absent otherwise."),
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Refused before anything is billed. `param_unsupported`: a field the request has no such name for (`prompt` for `prompts`, say), when `strict` is true (the default). `param_required`: no prompts, or an empty text prompt. `param_too_long`: a text prompt over 4,000 characters. `capability_unsupported`: a prompt type the model does not take (its `segmentation_prompts`). `param_out_of_range`: more prompts than the model takes, more than one text prompt, a point label other than 0 or 1, or a box with no area. `param_conflict`: a text prompt mixed with point or box prompts, or only label-0 points. `prompt_out_of_bounds`: a point or box outside the image. `image_unreadable`: not base64 of a PNG, JPEG, WebP or GIF. `model_task_mismatch`: not a segmentation model. `model_media_type_mismatch`: not an image model.", body = ErrorResponse),
        (status = 404, description = "`model_not_found`", body = ErrorResponse),
        (status = 410, description = "`model_retired`: the model is past its retirement; `replaced_by` names its successor", body = ErrorResponse),
        (status = 409, description = "`idempotency_key_reused`: the Idempotency-Key was used for a different request. `idempotency_request_in_progress`: a request with this key is still running (`Retry-After` is set).", body = ErrorResponse),
        (status = 402, description = "`quota_exceeded` / `budget_exceeded`: the key's quota or a budget it counts against is spent.", body = ErrorResponse),
        (status = 429, description = "`rate_limit_exceeded`: the key's requests per minute (`Retry-After` is set); or the vendor's own rate limit, retryable.", body = ErrorResponse),
        (status = 503, description = "litegen is at capacity (`server_at_capacity`: as many requests running as `backpressure.max_in_flight` allows, or as many request bodies held as it may; `Retry-After` is set). `circuit_open`: the model keeps failing at every vendor the request may go to, so none was called; retry once the first one's circuit breaker closes (`Retry-After` says when).", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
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
    let price = charged_price(&state, crate::capabilities::pricing::row_price_usd(schema));
    let org_creds = match org_credentials_at(&state, &key_ctx, &schema.provider).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let keys = state.router.keys_for(schema, &org_creds).await;
    let asked = Asked { model_id: &schema.id, costs: Some(costs_something(schema, price)), keys };
    let admitted = match admit(&state, key_ctx.as_ref(), &attribution, asked).await {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, schema, &org_creds).await {
        return resp;
    }
    // Reserved at the row's price before the vendor is called; settled to the
    // charge, or released when nothing came back (as generate_image does).
    let mut limits = match admitted.reserve(&state, Dearest::on(keys, price)).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    let attributed = limits.attribution();
    let result = state.router.segment_image(schema, &validated.input, &org_creds).await;
    let latency = start.elapsed().as_millis() as i64;
    match result {
        Ok(mut response) => {
            let (db, log_metadata, whose) = (state.db.clone(), validated.metadata.clone(), key_ctx.clone());
            response.metadata = log_metadata.clone().and_then(|m| serde_json::from_value(m).ok());
            let cost = response.usage.as_ref().map(|u| u.cost_usd).unwrap_or(0.0);
            // The request log's row, written while the charge is settled and
            // awaited before the answer, as an image's is.
            let (id, model, provider) = (response.id.clone(), response.model.clone(), response.provider.clone());
            let (tried, logged) = tokio::sync::oneshot::channel();
            crate::shutdown::spawn_tracked(async move {
                let request = crate::db::LoggedRequest {
                    id: &id,
                    model: &model,
                    provider: &provider,
                    status: "completed",
                    media_type: "image",
                    cost_usd: cost,
                    latency_ms: latency,
                    error: None,
                    metadata: log_metadata.as_ref(),
                    org_id: whose.as_ref().and_then(|c| c.org_id.as_deref()),
                    app_id: whose.as_ref().and_then(|c| c.app_id.as_deref()),
                    attributed: Some(&attributed),
                    cache_hit: false,
                };
                log_what_was_made(&*db, whose.as_ref(), &request, tried).await;
            });
            limits.settle(&state, Charge::of(cost, !org_creds.has(&schema.provider))).await;
            crate::measures::generation(crate::measures::Ended {
                media: "image",
                provider: &response.provider,
                model: &response.model,
                status: "completed",
                took: start.elapsed(),
                charged_usd: cost,
            });
            if let Err(e) = logged.await {
                tracing::warn!(request_id = %response.id, error = %e, "the segmentation's log writes did not finish");
            }
            // Its org or app deleted while it ran: its rows go too.
            crate::proxy::tenant_files::forget_a_request_of_a_vanished_tenant(&*state.db, key_ctx.as_ref(), &response.id, None, &[]).await;
            let mut resp = (StatusCode::OK, Json(response)).into_response();
            resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
            if let Some((k, v)) = dropped_header(&validated.dropped) {
                resp.headers_mut().insert(k, v);
            }
            resp
        }
        Err(e) => {
            limits.settle(&state, charge_of_failure(&e, &org_creds, &schema.provider, price)).await;
            failed_generation(
                &state,
                key_ctx.as_ref(),
                FailedGeneration {
                    what: "Image segmentation",
                    id_prefix: "litegen-seg",
                    media_type: "image",
                    schema,
                    latency_ms: latency,
                    error: &e,
                    prompt: None,
                    metadata: validated.metadata.as_ref(),
                    attributed: &attributed,
                },
            )
            .await
        }
    }
}

/// POST /v1/images/cost — Estimate cost for image generation.
///
/// Runs the same validation as the matching generation route and calls no
/// vendor: a body this refuses, the generation refuses too, and so it does a
/// model the caller may not use. It asks for no budget and no quota: anybody
/// may ask what something costs.
#[utoipa::path(
    post,
    path = "/v1/images/cost",
    request_body = ImageGenerationRequest,
    responses(
        (status = 200, description = "Cost estimate. On a model route, the price of the deployment a request would go to first: `breakdown.model` is the model that one runs, and a fallback costs what its own does.", body = CostEstimate,
            headers(
                ("X-Litegen-Dropped-Params" = String, description = "Comma-separated names of the fields and params this request sent that the route or model does not take, dropped instead of refused because `strict` was false; a field inside an object is named by its path (`reference_images[0].weight`). At most 32 names: any further name, and any name that is not 1–64 visible ASCII characters without a comma, is counted in a last `+N more`. Absent when nothing was dropped."),
            )),
        (status = 400, description = "Bad request (validation failed)", body = ErrorResponse),
        (status = 408, description = "`body_timeout`: the request body did not arrive within `server.request_body_timeout_secs` (default 300 s).", body = ErrorResponse),
        (status = 413, description = "`body_too_large`: the request body is over 25 MiB, as declared or as sent. `too_many_values`: its JSON holds more than 50,000 values.", body = ErrorResponse),
        (status = 503, description = "`server_at_capacity`: litegen is running as many requests as it may (`backpressure.max_in_flight`), or holds as many request bodies as it may; retry shortly (`Retry-After` is set).", body = ErrorResponse),
    ),
    tag = "Images"
)]
pub async fn estimate_image_cost(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    mut validated: ValidatedImage,
) -> impl IntoResponse {
    if let Err(resp) = may_use(&state, key_ctx.as_ref(), None, &validated.schema.id).await {
        return resp;
    }
    // Served exactly where the generation is (FU-ROUTE).
    let org_creds = match org_credentials_for(&state, &key_ctx, &validated.schema.provider, &validated.plan).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    if let Err(resp) = refuse_unserved(&state, &validated.schema, &org_creds).await {
        return resp;
    }
    let org_creds = match keys_to_quote(&state, key_ctx.as_ref(), &mut validated.plan, &validated.schema, org_creds).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match state.router.quote_image(&validated.schema, &validated.request, &validated.plan, &org_creds).await {
        Ok(estimate) => with_dropped((StatusCode::OK, Json(estimate)).into_response(), &validated.plan.dropped(&validated.dropped)),
        Err(e) => generation_error_response(state.mode, &e, None),
    }
}
