pub mod auth_password;
pub mod oauth;
pub mod users;
pub mod account;
pub mod orgs;
pub mod convert;
pub mod management;

pub use auth_password::{
    auth_config, csrf_token, login, logout, me, password_reset_confirm, password_reset_request,
    signup,
};
pub use oauth::{github_callback, github_start, google_callback, google_start, oauth_redirect};
pub use users::{
    accept_invitation, delete_user, get_invitation, invite_user, list_users, patch_user,
    transfer_owner,
};
pub use account::{
    get_account, list_sessions, patch_account, revoke_session,
};

mod extract;
pub use extract::*;
mod respond;
use respond::*;
#[cfg(test)]
mod tests;
mod catalog;
pub use catalog::*;
mod system;
pub use system::*;
mod logs;
pub use logs::*;
mod keys;
pub use keys::*;
mod webhooks;
pub use webhooks::*;
mod buckets;
pub(crate) use buckets::*;
mod files;
pub use files::*;
mod generations;
pub use generations::*;
mod submit;
pub use submit::*;
mod videos;
pub use videos::*;
mod models3d;
pub use models3d::*;

use crate::access::present::FileOwner;
use axum::{
    extract::{Extension, Json, Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::error;
use uuid::Uuid;

// CSV helpers

use crate::types::UpdateApiKeyRequest;
// Pure reads of a generation row, now in types (engine boundary, D4); kept at
// these paths for the handlers and their callers.
pub(crate) use crate::types::generation::{generation_assets, model3d_response_from_row, row_requested_formats, usage_from_row_cost};

use crate::providers::{ImageExtras, Model3dExtras, VideoExtras};
use crate::types::*;

use super::middleware::{AppState, KeyContext};
use super::middleware::validator::{ValidatedImage, ValidatedModel3d, ValidatedVideo, dropped_header};

// ─── Key context extractor ───────────────────────────────────────────────────

// ─── Image Generation ───────────────────────────────────────────────────────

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

// ─── Video Generation ───────────────────────────────────────────────────────

// ─── 3D Model Generation ────────────────────────────────────────────────────

// ─── Models ─────────────────────────────────────────────────────────────────

// ─── Health ─────────────────────────────────────────────────────────────────

// ─── Stats / Dashboard ──────────────────────────────────────────────────────

// ─── API Key Management ─────────────────────────────────────────────────────

// ─── Generation List & Cancel ───────────────────────────────────────────────

// ─── Key Rotate ──────────────────────────────────────────────────────────────

// ─── Key Test-Webhook ────────────────────────────────────────────────────────

// ─── Logs with Filters ───────────────────────────────────────────────────────

// ─── Webhook Delivery Log ────────────────────────────────────────────────────

// ─── Audit Log ─────────────────────────────────────────────────────────────

// ─── Cache Management ───────────────────────────────────────────────────────

// ─── Router Setup ───────────────────────────────────────────────────────────

pub fn create_router(state: Arc<AppState>) -> axum::Router {
    create_router_with_hooks(state, None)
}

/// The router with generation call hooks (`docs/hooks.md`) around the
/// `Generate` routes: `pre_call` before authentication, on the raw request,
/// and `post_call` on the finished response.
/// With `None` the routes are exactly as [`create_router`] makes them.
pub fn create_router_with_hooks(state: Arc<AppState>, hooks: Option<Arc<crate::hooks::HookSet>>) -> axum::Router {
    use axum::routing::{delete, get, patch, post};
    use axum::middleware;
    use super::metrics::metrics_handler;
    use super::middleware::{auth_middleware, check_any_scope, check_generation_principal, check_scope, csrf_middleware, Scope};

    // The request fields the validator knows (E2) come from the OpenAPI
    // document: build them now, so no request waits for the document and a
    // router that builds has read every request schema.
    for name in crate::api::openapi::REQUEST_SCHEMAS {
        crate::api::openapi::request_fields(name);
    }

    let auth_state = state.clone();
    let csrf_state = state.clone();

    // Generate routes — require Scope::Generate
    // Every billed POST honours an `Idempotency-Key`. Layered per route, so it
    // runs inside authentication and sees whose key it is.
    let idempotent = || middleware::from_fn_with_state(state.clone(), super::middleware::idempotency::idempotency_middleware);
    // In the route groups a hook entry's `routes:` names (docs/hooks.md): each
    // group gets hook layers of its own below, which run only the hooks whose
    // `routes:` name it. A route added here joins one of the groups.
    let generation_routes = axum::Router::new()
        .route("/v1/images/generations", post(generate_image).route_layer(idempotent()))
        .route("/v1/images/segmentations", post(segment_image).route_layer(idempotent()))
        .route("/v1/videos/generations", post(generate_video).route_layer(idempotent()))
        .route("/v1/models3d/generations", post(generate_3d).route_layer(idempotent()));
    let cost_routes = axum::Router::new()
        .route("/v1/images/cost", post(estimate_image_cost))
        .route("/v1/videos/cost", post(estimate_video_cost))
        .route("/v1/models3d/cost", post(estimate_3d_cost));
    let status_routes = axum::Router::new()
        .route("/v1/videos/{id}", get(get_video_status))
        // axum/matchit gives the literal segments of `/v1/models3d/generations`
        // and `/v1/models3d/cost` precedence over this capture, wherever they
        // are registered. The only theoretical collision is a generation id
        // literally equal to "assets" — unreachable, since ids are minted
        // `litegen-3d-{uuid}`.
        .route("/v1/models3d/{id}", get(get_3d_status));
    // Standalone conversion: no provider, no generation row, no billing.
    // Behind Generate rather than Read because it is CPU work on
    // caller-supplied bytes, not a lookup.
    let convert_routes = axum::Router::new().route("/v1/utils/models3d/convert", post(convert::convert_model3d));
    // What each of those groups carries inside its hook and auth layers.
    let generate_layers = |routes: axum::Router<Arc<AppState>>| {
        routes
            // An org to act in (a person's; in hosted mode every caller's) and a
            // person's `generation:create` (runs after the scope check).
            .layer(middleware::from_fn_with_state(state.mode, check_generation_principal))
            .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
                check_scope(Scope::Generate, req, next).await
            }))
            // CSRF: no-ops for safe methods and Bearer/API-key auth; only enforces
            // on mutating cookie-session requests. Same layer as auth_required_routes.
            .layer(middleware::from_fn_with_state(
                csrf_state.clone(),
                csrf_middleware,
            ))
    };

    // AI read routes — the model catalog and the caller's generations. Open to
    // `generate` as well as `read`, so a `generate` key is a complete AI-only
    // key (LiteLLM's `llm_api` key type) and `read` stays the scope for the
    // management reads below.
    let ai_read_routes = axum::Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/models/{*id}", get(get_model_schema))
        .route("/v1/providers", get(list_providers))
        .route("/v1/utils/models3d/formats", get(convert::list_model3d_convert_formats))
        .route("/v1/generations", get(list_generations))
        .route("/v1/generations/{id}", get(get_generation))
        .route("/v1/generations/{id}/assets", get(list_generation_assets))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_any_scope(&[Scope::Generate, Scope::Read], req, next).await
        }))
        // CSRF: no-ops for safe methods and Bearer/API-key auth; only enforces
        // on mutating cookie-session requests.
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Changing a generation: cancelling it, or its files or links
    // (docs/storage-access.md). What a key that can make generations may do
    // to the ones its app's owner scope lets it change.
    let generation_change_routes = axum::Router::new()
        .route("/v1/generations/{id}/revoke-links", post(revoke_generation_links))
        .route("/v1/generations/{id}", delete(delete_generation).patch(cancel_generation))
        .layer(middleware::from_fn_with_state(state.mode, check_generation_principal))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_scope(Scope::Generate, req, next).await
        }))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Read routes — require Scope::Read
    let read_routes = axum::Router::new()
        // The gateway's own vendor keys, checked: the deployment's to read
        // (P1, code review 2026-11-11). `route_layer`, so it wraps this route only.
        .merge(
            axum::Router::new()
                .route("/health", get(health_check))
                .route_layer(middleware::from_fn_with_state(state.mode, super::middleware::require_deployment_reader)),
        )
        .route("/v1/stats", get(get_stats))
        .route("/v1/logs", get(get_logs_filtered))
        .route("/v1/logs/{id}/artifact", get(get_log_artifact))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_scope(Scope::Read, req, next).await
        }))
        // CSRF: no-ops for safe methods and Bearer/API-key auth; same layer as
        // the other route groups.
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Admin routes — require Scope::Admin
    let admin_routes = axum::Router::new()
        .route("/v1/keys", post(create_api_key))
        .route("/v1/keys", get(list_api_keys))
        .route("/v1/keys/{id}", delete(revoke_api_key))
        .route("/v1/keys/{id}", get(get_api_key_handler))
        .route("/v1/keys/{id}", patch(patch_api_key_handler))
        .route("/v1/keys/{id}/rotate", post(rotate_api_key))
        .route("/v1/keys/{id}/test-webhook", post(test_webhook))
        .route("/v1/keys/{id}/webhook-deliveries", get(list_webhook_deliveries))
        .route("/v1/keys/{id}/webhook-deliveries/{delivery_id}/redeliver", post(redeliver_webhook_delivery))
        .route("/v1/cache", delete(clear_cache))
        .route("/v1/audit", get(list_audit))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_scope(Scope::Admin, req, next).await
        }))
        // CSRF: no-ops for safe methods and Bearer/API-key auth; only enforces
        // on mutating cookie-session requests (POST/DELETE/PATCH /v1/keys,
        // DELETE /v1/cache, etc.). Same layer as auth_required_routes.
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Auth-required routes (auth middleware inserts KeyContext)
    let auth_required_routes = axum::Router::new()
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/me", get(me))
        .route("/v1/auth/csrf", get(csrf_token))
        // User management. The GLOBAL (non-org-scoped) endpoints — list_users,
        // patch_user, delete_user, transfer_owner — are restricted to the
        // platform admin (master key) in hosted mode (see
        // authorize_global_user_admin); tenants manage members via
        // /v1/orgs/{id}/members. invite_user is org-scoped (uses ctx.org_id).
        .route("/v1/users", get(list_users).post(invite_user))
        .route("/v1/users/transfer-owner", post(transfer_owner))
        .route("/v1/users/{id}", patch(patch_user).delete(delete_user))
        .route("/v1/users/{id}/password-reset", post(users::issue_password_reset))
        // Account self-service
        .route("/v1/account", get(get_account).patch(patch_account))
        .route("/v1/account/sessions", get(list_sessions))
        .route("/v1/account/sessions/{id}", delete(revoke_session))
        // ─── Organizations / Applications / Members / Provider credentials ──
        // Session-authed; each handler authorizes against the PATH org via the
        // caller's membership role (not the active-org header).
        .route("/v1/orgs", get(orgs::list_orgs).post(orgs::create_org))
        .route("/v1/orgs/{id}", get(orgs::get_org).patch(orgs::patch_org).delete(orgs::delete_org))
        .route("/v1/orgs/{id}/members", get(orgs::list_members).post(orgs::invite_member))
        .route("/v1/orgs/{id}/members/{user_id}", patch(orgs::patch_member).delete(orgs::remove_member))
        .route("/v1/orgs/{id}/invitations", get(orgs::list_invitations))
        .route("/v1/orgs/{id}/invitations/{invitation_id}", delete(orgs::revoke_invitation))
        .route("/v1/orgs/{id}/transfer-owner", post(orgs::transfer_owner))
        .route("/v1/orgs/{id}/apps", get(orgs::list_apps).post(orgs::create_app))
        .route("/v1/apps/{app_id}", get(orgs::get_app).patch(orgs::patch_app).delete(orgs::delete_app))
        .route(
            "/v1/orgs/{org_id}/provider-credentials",
            get(orgs::list_org_provider_credentials).post(orgs::create_org_provider_credential),
        )
        .route(
            "/v1/orgs/{org_id}/provider-credentials/{provider}",
            delete(orgs::delete_org_provider_credential),
        )
        .route(
            "/v1/apps/{app_id}/storage",
            get(orgs::get_app_storage)
                .put(orgs::put_app_storage)
                .delete(orgs::delete_app_storage),
        )
        .route("/v1/apps/{app_id}/access", get(orgs::get_app_access).put(orgs::put_app_access))
        .route("/v1/apps/{app_id}/access/revoke-links", post(orgs::revoke_app_links))
        .route(
            "/v1/orgs/{id}/allowed-models",
            get(orgs::get_org_allowed_models).put(orgs::put_org_allowed_models),
        )
        .route(
            "/v1/apps/{app_id}/allowed-models",
            get(orgs::get_app_allowed_models).put(orgs::put_app_allowed_models),
        )
        // MCP OAuth consent: the dashboard's consent page reads a sign-in
        // request and records the signed-in person's decision.
        .route("/v1/oauth/requests/{id}", get(crate::mcp::oauth::authorize::get_request))
        .route("/v1/oauth/requests/{id}/approve", post(crate::mcp::oauth::authorize::approve_request))
        .route("/v1/oauth/requests/{id}/deny", post(crate::mcp::oauth::authorize::deny_request))
        // The apps a person has connected through OAuth.
        .route("/v1/oauth/grants", get(crate::mcp::oauth::grants::list_grants))
        .route("/v1/oauth/grants/{id}", delete(crate::mcp::oauth::grants::revoke_grant))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Unauthenticated auth routes
    let unauth_routes = axum::Router::new()
        .route("/v1/auth/config", get(auth_config))
        .route("/v1/auth/signup", post(signup))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/password-reset/request", post(password_reset_request))
        .route("/v1/auth/password-reset/confirm", post(password_reset_confirm))
        // Invitation lookup + accept (no auth needed)
        .route("/v1/auth/invitations/{token}", get(get_invitation))
        .route("/v1/auth/invitations/{token}/accept", post(accept_invitation))
        // OAuth routes — no auth middleware, no CSRF
        .route("/v1/auth/oauth/github/start", get(github_start))
        .route("/v1/auth/oauth/github/callback", get(github_callback))
        .route("/v1/auth/oauth/google/start", get(google_start))
        .route("/v1/auth/oauth/google/callback", get(google_callback))
        // Unified callback for both providers (single deployed redirect URI).
        // nginx strips `/api`, so `…/api/auth/redirect` arrives here as `/auth/redirect`.
        .route("/auth/redirect", get(oauth_redirect));

    // Auth middleware only wraps routes that need authentication/authorization context.
    // Unauthenticated routes (signup, login, invitations, oauth, health probes) are kept separate.
    let auth_layer = middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
        let s = auth_state.clone();
        async move {
            let headers = req.headers().clone();
            auth_middleware(headers, s, req, next).await
        }
    });

    // litegen's file route (`docs/storage-access.md`): open to `generate` and
    // `read` like the other AI reads (a generate-only key fetches its own
    // outputs), and hooked like the generation routes, so custom auth
    // reaches a file and `file_access` can narrow who opens it.
    let file_routes = axum::Router::new()
        .route("/v1/generations/{id}/assets/{index}", get(get_generation_asset))
        .layer(middleware::from_fn(|req: axum::extract::Request, next: middleware::Next| async {
            check_any_scope(&[Scope::Generate, Scope::Read], req, next).await
        }))
        .layer(middleware::from_fn_with_state(
            csrf_state.clone(),
            csrf_middleware,
        ));

    // Each group of hooked routes carries its own auth layer so hooks can sit
    // around it: `pre_call` outside, on the request before authentication;
    // `post_call` inside, where the authenticated caller is known. Both run
    // only the hooks whose `routes:` name the group.
    let hooked = |group: crate::hooks::RouteGroup, routes: axum::Router<Arc<AppState>>| match hooks.clone() {
        // The hooks themselves too: the file route asks `file_access`, and so
        // does a request that names a stored generation as an input
        // (SEC-FILEHOOK), whatever the hooks' `routes:`.
        Some(hooks) => routes
            .layer(Extension(hooks.clone()))
            .layer(middleware::from_fn_with_state((hooks.clone(), group), crate::hooks::post_call_layer))
            .layer(auth_layer.clone())
            .layer(middleware::from_fn_with_state((hooks, group), crate::hooks::pre_call_layer)),
        None => routes.layer(auth_layer.clone()),
    };
    let file_routes = hooked(crate::hooks::RouteGroup::Files, file_routes);
    let generate_routes = axum::Router::new()
        .merge(hooked(crate::hooks::RouteGroup::Generations, generate_layers(generation_routes)))
        .merge(hooked(crate::hooks::RouteGroup::Cost, generate_layers(cost_routes)))
        .merge(hooked(crate::hooks::RouteGroup::Status, generate_layers(status_routes)))
        .merge(hooked(crate::hooks::RouteGroup::Convert, generate_layers(convert_routes)));

    // The groups that authorize people by role carry no scope layer of their
    // own (a browser session holds every scope); an OAuth principal still
    // needs its grant's scope for each call there.
    let grant_scope = || middleware::from_fn(super::middleware::check_grant_scope);

    // The process's metrics (docs/mcp/self-hosting.md): where the config puts
    // them, or nowhere; behind a credential that may read the deployment
    // when `metrics_require_auth` asks for one. `route_layer`, not `layer`:
    // a layer would also wrap this router's fallback, which `api` takes over
    // from the last router merged into it, putting every path litegen
    // doesn't serve behind the same credential.
    let observability = &state.router.config.observability;
    let metrics_routes = if !observability.metrics_enabled {
        axum::Router::new()
    } else if observability.metrics_require_auth {
        axum::Router::new()
            .route(&observability.metrics_path, get(metrics_handler))
            .route_layer(middleware::from_fn_with_state(state.mode, super::middleware::require_deployment_reader))
            .route_layer(auth_layer.clone())
    } else {
        axum::Router::new().route(&observability.metrics_path, get(metrics_handler))
    };

    let authenticated_routes = axum::Router::new()
        .merge(ai_read_routes)
        .merge(read_routes)
        .merge(generation_change_routes)
        .merge(admin_routes)
        .merge(auth_required_routes.layer(grant_scope()))
        .merge(management::routes(csrf_state.clone()).layer(grant_scope()))
        .layer(auth_layer);

    let api = axum::Router::new()
        .merge(generate_routes)
        .merge(file_routes)
        .merge(authenticated_routes)
        // Unauth routes — no auth middleware needed, no CSRF
        .merge(unauth_routes)
        .merge(metrics_routes)
        // Health probes, openapi, and mock video bytes don't require auth
        .route("/health/live", get(liveness))
        .route("/health/ready", get(readiness))
        .route("/openapi.json", get(openapi_spec))
        .route("/mock/video/{id}", get(get_mock_video_bytes))
        // Wildcard capture: 3D asset keys contain slashes (litegen/3d/{gen}/{name}.ext).
        // `/v1/models3d/generations`, `/v1/models3d/cost`, and `/v1/models3d/{id}`
        // (see `generate_routes` above) are merged into this same route table;
        // axum/matchit gives the static "assets" segment precedence over the
        // single-segment `{id}` capture, so these don't collide (the only
        // theoretical collision — a generation id literally equal to "assets" —
        // is unreachable, since ids are minted `litegen-3d-{uuid}`).
        .route("/v1/models3d/assets/{*key}", get(get_model3d_asset_bytes))
        // A link litegen signed is its own permission, so no auth layer.
        .route("/v1/generations/{id}/assets/{index}/signed", get(get_signed_generation_asset))
        .route("/v1/refs/{token}", get(get_published_ref))
        .with_state(state.clone());

    // MCP (`/mcp`, `/admin/mcp`) replays every tool call through `api`, the
    // router above, so it gets the HTTP API's own checks.
    if state.router.config.mcp.enabled {
        let mcp = crate::mcp::router(state, api.clone());
        api.merge(mcp)
    } else {
        api
    }
}

// ─── Artifact endpoint ──────────────────────────────────────────────────────

// ─── Mock video bytes route ──────────────────────────────────────────────────

// ─── Helpers ────────────────────────────────────────────────────────────────

// ─── Audit log helper ────────────────────────────────────────────────────────

/// The image handler's [`crate::proxy::cache::HitCheck`]: a cached answer is
/// served only while the generation it came from has its row and its files.
/// Once they are deleted (`DELETE /v1/generations/{id}`, retention) the
/// cache drops the answer and the vendor answers afresh. The row it read is
/// kept for the handler, which answers a hit from it.
struct KeptGeneration {
    db: Arc<dyn crate::db::DatabaseStore>,
    row: std::sync::Mutex<Option<crate::types::Generation>>,
}

impl KeptGeneration {
    fn new(db: Arc<dyn crate::db::DatabaseStore>) -> Self {
        Self { db, row: std::sync::Mutex::new(None) }
    }

    /// The row of the generation the check let be served, if it let one.
    fn take_row(&self) -> Option<crate::types::Generation> {
        self.row.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

#[async_trait::async_trait]
impl crate::proxy::cache::HitCheck for KeptGeneration {
    async fn servable(&self, answer: &ImageGenerationResponse) -> bool {
        match self.db.get_generation(&answer.id).await {
            Ok(Some(row)) if row.files_deleted_at.is_none() => {
                *self.row.lock().unwrap_or_else(|p| p.into_inner()) = Some(row);
                true
            }
            Ok(_) => false,
            // Unknown, so not served (and dropped): a miss costs a vendor
            // call, a deleted image served can't be taken back.
            Err(e) => {
                tracing::warn!(generation_id = %answer.id, error = %e, "could not read a cached answer's generation; answering afresh");
                false
            }
        }
    }
}

/// [`cache_scope`], narrowed to whoever may read a hit. A cache hit hands back
/// the earlier generation's image, bytes included, and its id, with no read
/// check of its own. So:
/// - a key gets its own scope where the app keeps files to the key that made
///   them (`signed` or `private`, `owner_scope: key`): two keys sharing an
///   entry would let one have the other's image, which the file route
///   refuses it;
/// - a person (a session or OAuth grant) without `generation:read:any`
///   (Member, Viewer) gets their own scope: they may read only their own
///   generations.
fn cache_scope_for(ctx: &KeyContext, policy: crate::access::AccessPolicy) -> String {
    let scope = cache_scope(ctx);
    let kept_to_the_key = policy.mode != crate::access::AccessMode::Public && policy.owner_scope == crate::access::OwnerScope::Key;
    match (ctx.key_id, ctx.user.as_ref()) {
        (Some(kid), None) if kept_to_the_key => format!("{scope}/k:{kid}"),
        (_, Some(user)) if !ctx.permissions.contains(&crate::auth::permissions::Permission::GenerationReadAny) => {
            format!("{scope}/u:{}", user.user_id)
        }
        _ => scope,
    }
}

/// Cache scope for the process-global generation cache. Distinct principals must
/// never collide: prefer org+app, fall back to org, and when no tenant context
/// is resolved scope to the principal itself rather than a shared global bucket
/// — otherwise one caller could receive another's cached image for an identical
/// request. (The generation routes refuse a person with no org, and in hosted
/// mode every caller with none, so only a single-tenant key with no org could
/// come here without one: none is made today.)
fn cache_scope(ctx: &KeyContext) -> String {
    match (ctx.org_id.as_deref(), ctx.app_id.as_deref()) {
        (Some(org), Some(app)) => format!("o:{org}/a:{app}"),
        (Some(org), None) => format!("o:{org}"),
        (None, _) => {
            if let Some(kid) = ctx.key_id {
                format!("k:{kid}")
            } else if let Some(u) = ctx.user.as_ref() {
                format!("u:{}", u.user_id)
            } else {
                "master".to_string()
            }
        }
    }
}

#[cfg(test)]
mod cache_scope_tests {
    use super::*;
    use crate::api::middleware::UserContext;
    use crate::types::Role;

    fn ctx(key_id: Option<uuid::Uuid>, user: Option<&str>, org: Option<&str>, app: Option<&str>) -> KeyContext {
        KeyContext {
            key_id,
            scopes: vec![],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: user.map(|u| UserContext { user_id: u.to_string(), email: "e@example.com".into(), role: Role::Member }),
            permissions: vec![],
            session_id: None,
            org_id: org.map(String::from),
            app_id: app.map(String::from),
            oauth_grant_id: None,
        }
    }

    /// Security fix 5 (2026-11-05, and its review). A cache hit hands back an
    /// earlier generation's image with no read check, so a caller who couldn't
    /// read that generation must not share its bucket:
    /// - a key, where the app keeps files to the key that made them;
    /// - a session or OAuth grant holding only `generation:read:own`.
    #[test]
    fn cache_scope_for_follows_who_may_read_the_hit() {
        use crate::access::{AccessMode, AccessPolicy, OwnerScope, SignedLinks};
        use crate::auth::permissions::Permission;
        let policy = |mode, owner_scope| AccessPolicy {
            mode,
            owner_scope,
            ttl: std::time::Duration::from_secs(3600),
            keep_outputs: true,
            retention_days: 0,
            signed_links: SignedLinks::default(),
        };
        let kid = uuid::Uuid::new_v4();
        let key = ctx(Some(kid), None, Some("orgA"), Some("app1"));
        let app_scope = cache_scope(&key);
        let with_perms = |perms: Vec<Permission>| KeyContext { permissions: perms, ..ctx(None, Some("u1"), Some("orgA"), Some("app1")) };
        let member = with_perms(vec![Permission::GenerationCreate, Permission::GenerationReadOwn]);
        let admin = with_perms(vec![Permission::GenerationCreate, Permission::GenerationReadAny]);

        for mode in [AccessMode::Signed, AccessMode::Private] {
            assert_eq!(cache_scope_for(&key, policy(mode, OwnerScope::Key)), format!("{app_scope}/k:{kid}"), "{mode:?}");
            assert_eq!(cache_scope_for(&key, policy(mode, OwnerScope::App)), app_scope, "{mode:?}: app scope shares");
        }
        assert_eq!(cache_scope_for(&key, policy(AccessMode::Public, OwnerScope::Key)), app_scope, "public shares");
        for mode in [AccessMode::Public, AccessMode::Signed, AccessMode::Private] {
            let p = policy(mode, OwnerScope::Key);
            assert_eq!(cache_scope_for(&member, p), format!("{}/u:u1", cache_scope(&member)), "{mode:?}: read:own reads only its own");
            assert_eq!(cache_scope_for(&admin, p), cache_scope(&admin), "{mode:?}: read:any may read any hit");
        }
    }

    #[test]
    fn distinct_principals_never_share_a_bucket() {
        let kid = uuid::Uuid::new_v4();
        let scopes = [
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), Some("app1"))),
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), None)),       // org-scoped ≠ app-scoped
            cache_scope(&ctx(None, Some("u2"), Some("orgB"), Some("app1"))), // different org
            cache_scope(&ctx(Some(kid), None, None, None)),                // bearer key, no tenant
            cache_scope(&ctx(None, Some("u3"), None, None)),               // session, no org
            cache_scope(&ctx(None, None, None, None)),                     // master key
        ];
        let unique: std::collections::HashSet<_> = scopes.iter().collect();
        assert_eq!(unique.len(), scopes.len(), "cache scopes collided: {scopes:?}");
    }

    #[test]
    fn same_tenant_is_stable_and_distinct_from_global() {
        // Two members of the same org+app share a bucket (cache hits per tenant)...
        assert_eq!(
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), Some("app1"))),
            cache_scope(&ctx(None, Some("u2"), Some("orgA"), Some("app1"))),
        );
        // ...but a real tenant never collides with the master/global bucket.
        assert_ne!(
            cache_scope(&ctx(None, Some("u1"), Some("orgA"), None)),
            cache_scope(&ctx(None, None, None, None)),
        );
    }
}

/// What a caller's `Prefer` header (RFC 7240) asks of an image call: how
/// long to wait for a vendor's job before answering 202 that it runs on,
/// and the `Preference-Applied` value that says so. `respond-async` waits
/// for nothing (or for its `wait`); `wait=N` alone waits N seconds. Other
/// preferences, and a malformed `wait`, are ignored, as the RFC allows.
fn image_wait_preference(headers: &axum::http::HeaderMap) -> Option<(std::time::Duration, String)> {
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
async fn resumable_at(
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
async fn late_wherever_taken(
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
struct LateImage {
    job: String,
    /// The provider that took the job: on a model route, the deployment's,
    /// which need not be the model's own. The poller asks it about the job.
    provider: String,
    /// The account the job runs on, as video records it: `org:{org_id}` when
    /// the org's own credential for `provider` took it, else `platform`. The
    /// poller asks about the job with that account's key.
    vendor_account: String,
    resume: Option<serde_json::Value>,
    response_format: String,
    price: f64,
    prefer: Option<(std::time::Duration, String)>,
}

/// Give a still-running image job its row, billed like a video submit (the
/// charge taken now, refunded if the vendor fails it later), for the poller
/// to finish (docs/async-images.md). A caller that asked for async hears
/// 202 with the generation; a sync caller hears the 504 it always did, now
/// naming the generation that will hold the image.
#[allow(clippy::too_many_arguments)]
async fn accept_late_image(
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

/// Store an image response's images and record it as a `completed` generation
/// (PixelGenie L3). Inline (`b64_json`) images are written to litegen's asset
/// store, the app's own bucket when it has one; an image already returned by
/// URL (an S3 image store) is recorded by that URL. Best-effort: the caller
/// already has the images. Returns what it recorded, in order (each entry's
/// `index` is its image's in the response); nothing when no row was written.
/// With `keep` false the row is written with no assets and nothing is stored.
async fn keep_image_result(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    response: &ImageGenerationResponse,
    validated: &ValidatedImage,
    cost: f64,
    end_user: Option<&str>,
    keep: bool,
) -> Vec<crate::types::GenerationAsset> {
    use base64::Engine;
    let app_id = key_ctx.and_then(|c| c.app_id.clone());
    let org_id = key_ctx.and_then(|c| c.org_id.clone());
    let target = match app_id.as_deref().filter(|_| keep) {
        Some(app) => match app_store_for_writing(&state.db, state.secrets_key, &state.router.config.aws, tenant_bucket_of(state), app).await {
            Ok(found) => Some(found.unwrap_or_else(|| (state.router.model3d_store.clone(), None))),
            // Its bucket is down and litegen's store may not stand in: the
            // caller has the images, and the row records none.
            Err(reason) => {
                tracing::warn!(generation_id = %response.id, reason = %reason, "an image result was not kept: the app's bucket can't be reached");
                None
            }
        },
        None => Some((state.router.model3d_store.clone(), None)),
    };
    let write = keep && target.is_some();
    let (store, prefix) = target.unwrap_or_else(|| (state.router.model3d_store.clone(), None));
    let mut assets: Vec<crate::types::GenerationAsset> = Vec::new();
    for (i, img) in response.data.iter().enumerate().filter(|_| write) {
        let format = crate::proxy::storage::image_format(&img.content_type);
        let asset = if let Some(b64) = img.b64_json.as_deref() {
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else { continue };
            let key = format!(
                "{}/{}/image_{i}.{format}",
                prefix.as_deref().unwrap_or(crate::proxy::storage::IMAGE_RESULT_PATH_PREFIX).trim_matches('/'),
                response.id
            );
            match store.put(&key, &bytes::Bytes::from(bytes.clone()), &img.content_type).await {
                Ok(url) => crate::types::GenerationAsset {
                    expires_at: None,
                    index: i as u32,
                    kind: "image".into(),
                    format: format.into(),
                    url,
                    size_bytes: Some(bytes.len() as u64),
                    sha256: Some(crate::proxy::router::sha256_hex(&bytes)),
                    width: None,
                    height: None,
                    duration_s: None,
                    fps: None,
                    has_audio: None,
                    kept: true,
                },
                Err(e) => {
                    tracing::warn!(generation_id = %response.id, error = %e, "could not keep an image result");
                    continue;
                }
            }
        } else if let Some(url) = img.url.as_deref() {
            crate::types::GenerationAsset {
                expires_at: None,
                index: i as u32,
                kind: "image".into(),
                format: format.into(),
                url: url.to_string(),
                size_bytes: None,
                sha256: None,
                width: None,
                height: None,
                duration_s: None,
                fps: None,
                has_audio: None,
                kept: true,
            }
        } else {
            continue;
        };
        assets.push(asset);
    }
    let key_id = key_ctx.and_then(|c| c.key_id);
    if let Err(e) = state.db.insert_generation(
        &response.id, key_id.as_ref(), &response.model, &response.provider, "image", None, cost,
        org_id.as_deref(), app_id.as_deref(),
    ).await {
        tracing::warn!(generation_id = %response.id, error = %e, "could not record the image result");
        // An app (or org) deleted while the image was kept: Postgres refuses
        // the row, and what was kept is recorded for deletion.
        crate::proxy::tenant_files::record_files_of_a_vanished_generation(
            &*state.db, &response.id, org_id.as_deref(), app_id.as_deref(), None, Some(&serde_json::json!({ "assets": assets })),
        )
        .await;
        return Vec::new();
    }
    let request = request_record(&validated.request.base, None, &validated.ctx);
    let mut metadata = serde_json::json!({ "assets": assets, "request": request, "end_user": end_user });
    if !keep {
        metadata["keep_outputs"] = false.into();
    }
    if let Err(e) = state.db.update_generation_if_active(
        &response.id, "completed", 100, assets.first().map(|a| a.url.as_str()), None, Some(chrono::Utc::now()),
        Some(&metadata),
    ).await {
        tracing::warn!(generation_id = %response.id, error = %e, "could not complete the image result's row");
    }
    assets
}

/// The largest init or mask litegen downloads to check a partial edit.
const MAX_EDIT_IMAGE_BYTES: usize = 50 * 1024 * 1024;

/// One reference's bytes, whatever form the materializer gave it.
async fn materialized_bytes(form: &crate::proxy::materializer::MaterializedRefForm) -> Result<Vec<u8>, String> {
    use crate::proxy::materializer::MaterializedRefForm;
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|e| format!("not base64: {e}"));
    match form {
        MaterializedRefForm::Base64(s) => b64(s.rsplit_once(',').map_or(s.as_str(), |(_, d)| d)),
        MaterializedRefForm::MultipartField { bytes, .. } => Ok(bytes.to_vec()),
        MaterializedRefForm::Url(u) if u.starts_with("data:") => b64(u.split_once(',').map_or("", |(_, d)| d)),
        MaterializedRefForm::Url(u) => {
            use crate::util::ssrf::CappedDownloadError;
            crate::util::ssrf::check_public_url(u).await.map_err(|e| format!("the image URL was refused: {e}"))?;
            // A public host must not 3xx this fetch into a private one after
            // the check above, nor may its name resolve to one at connect.
            let client = crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(60), std::time::Duration::from_secs(30));
            match crate::util::ssrf::download_capped(&client, u, MAX_EDIT_IMAGE_BYTES as u64).await {
                Ok((bytes, _)) => Ok(bytes),
                Err(CappedDownloadError::Transport(why)) => Err(format!("the image could not be fetched: {why}")),
                Err(CappedDownloadError::Status(status)) => Err(format!("the image URL answered HTTP {status}")),
                Err(CappedDownloadError::TooLarge { .. }) => Err(format!("the image is over {MAX_EDIT_IMAGE_BYTES} bytes")),
            }
        }
    }
}

/// A partial edit (3D doc §4): the init image and mask read from the
/// materialized references, checked (`proxy::image_edit::prepare`), and the
/// mask replaced — or, for a region drawn as one, added — in the model's own
/// convention and form. The box and the vendor's growth travel in the
/// returned `ImageEdit`. An error is the caller's answer, before billing.
async fn apply_image_edit(
    schema: &crate::capabilities::ModelSchema,
    req: &ImageGenerationRequest,
    materialized: &mut crate::proxy::materializer::MaterializedRequest,
    publisher: Option<&Arc<crate::proxy::ref_publish::RefPublisher>>,
) -> Result<Option<crate::providers::ImageEdit>, axum::response::Response> {
    use crate::capabilities::{MaskConvention, ParamSpec, RefProviderFormat, RegionInput};
    use crate::proxy::image_edit::{prepare, EditError, EditRequest, EditTarget, RegionTarget};
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    let has_mask = materialized.refs.iter().any(|r| r.role == "mask");
    if req.region.is_none() && !has_mask {
        return Ok(None);
    }
    let refuse = |e: EditError| {
        let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_REQUEST);
        (status, Json(crate::api::middleware::validator::err_body(e.code(), &e.message(), Some(e.param()), &schema.id))).into_response()
    };
    let refs = schema.ref_inputs.as_ref();
    let mask_role = refs.and_then(|r| r.roles.get("mask"));
    let target = EditTarget {
        convention: mask_role.and_then(|r| r.convention).unwrap_or(MaskConvention::WhiteEdits),
        native_grow: mask_role.is_some_and(|r| r.native_grow),
        region: match schema.params.get("region") {
            Some(ParamSpec::Region(r)) if r.input == RegionInput::Box => Some(RegionTarget {
                min_window_px: r.min_window_px.unwrap_or(1),
                max_aspect: r.max_aspect.unwrap_or(f64::INFINITY),
                takes_mask: mask_role.is_some(),
            }),
            _ => None,
        },
    };
    // The init: the image whose role, resolved through `default_role` by the
    // materializer, is `init`, as the validator reads it (`is_init`), never
    // just any image of the default role.
    let Some(init_ref) = materialized.refs.iter().find(|r| r.role == "init") else {
        return Err(refuse(EditError::ImageUnreadable("a mask or region edits an init image; send one with role init".into())));
    };
    let init = materialized_bytes(&init_ref.form).await.map_err(|m| refuse(EditError::ImageUnreadable(format!("the init image could not be read: {m}"))))?;
    let mask = match materialized.refs.iter().find(|r| r.role == "mask") {
        Some(m) => Some(materialized_bytes(&m.form).await.map_err(|e| refuse(EditError::ImageUnreadable(format!("the mask could not be read: {e}"))))?),
        None => None,
    };
    let (region, grow_px) = (req.region, req.mask_grow_px.unwrap_or(0));
    let preserve_init = (req.preserve_unmasked == Some(true)).then(|| init.clone());
    let prepared = tokio::task::spawn_blocking(move || {
        prepare(&EditRequest { init: &init, mask: mask.as_deref(), region, grow_px }, &target)
    })
    .await
    .map_err(|e| refuse(EditError::ImageUnreadable(format!("the edit could not be prepared: {e}"))))?
    .map_err(refuse)?;
    if let Some(png) = prepared.mask_png {
        use base64::Engine;
        let form = match refs.map(|r| &r.provider_format) {
            Some(RefProviderFormat::Multipart(m)) => MaterializedRefForm::MultipartField {
                field_name: m.field_map.get("mask").cloned().unwrap_or_else(|| "mask".into()),
                bytes: bytes::Bytes::from(png),
                content_type: "image/png".into(),
            },
            // Inline where the vendor takes a `data:` URI, else published at
            // litegen's own URL, as an uploaded reference is (L4).
            Some(RefProviderFormat::Url) if refs.is_none_or(|r| r.data_uri) => {
                MaterializedRefForm::Url(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png)))
            }
            Some(RefProviderFormat::Url) => {
                let unpublishable = |m: String| validation_rejection_response(&m, 400, &schema.id);
                let publisher = publisher.ok_or_else(|| {
                    unpublishable("this model fetches its mask by URL and litegen cannot publish one here; send a public mask URL".into())
                })?;
                MaterializedRefForm::Url(publisher.publish(&png, "image/png").await.map_err(unpublishable)?)
            }
            _ => MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(&png)),
        };
        match materialized.refs.iter_mut().find(|r| r.role == "mask") {
            Some(r) => r.form = form,
            None => materialized.refs.push(MaterializedRef { role: "mask".into(), form, time_s: None }),
        }
    }
    // 3D doc §4: preservation pastes the init back, so the output must be the
    // init's size — a `size` asking for another is refused before billing.
    let preserve = match (preserve_init, prepared.area) {
        (Some(init), Some((width, height, area))) => {
            if let Some((w, h)) = req.size.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))) {
                if (w, h) != (width, height) {
                    let msg = format!("preserve_unmasked keeps the init's {width}x{height}; size {w}x{h} would not");
                    return Err((StatusCode::BAD_REQUEST, Json(crate::api::middleware::validator::err_body("param_conflict", &msg, Some("size"), &schema.id))).into_response());
                }
            }
            Some(crate::proxy::preserve::Preserve {
                init,
                width,
                height,
                area,
                feather_px: req.feather_px.unwrap_or(0),
                webp: req.output_format.as_deref() == Some("webp"),
            })
        }
        _ => None,
    };
    Ok(Some(crate::providers::ImageEdit { window: prepared.window, vendor_grow_px: prepared.vendor_grow_px, preserve }))
}

// ─── Key endpoint tests ───────────────────────────────────────────────────────

// ─── New endpoint tests ───────────────────────────────────────────────────────

// ─── Task 17 permission-scoping tests ────────────────────────────────────────

// ─── Task 9 tenant-scoping tests ──────────────────────────────────────────────

// ─── get_3d_status: completed-without-mesh must fail, never report success ──
//
// The consumer contract is absolute: a `completed` 3D generation ALWAYS
// carries exactly one mesh asset, because the downstream consumer refunds a
// slot on `failed` and would NOT on `completed`. A provider that reports
// success with no files is a contract violation the handler must convert to
// `failed`, not pass through. `MockModel3dProvider` never produces this state
// (it always returns files on success), so this needs a purpose-built fake
// provider — registered via `ProviderRegistry::register_mock_model3d`, which
// is `#[cfg(test)]`-gated and therefore only reachable from an in-crate unit
// test (an integration test under `tests/` links the lib WITHOUT `--cfg
// test` and cannot see it — see `litegen-core/tests/harness/mod.rs` for the
// `init_from_config` workaround used there, which only ever wires up the
// real `MockModel3dProvider`).

// ─── `usage` derived from the generation row ────────────────────────────────
//
// The HTTP tests in `litegen-core/tests/model3d_api.rs` can only assert that
// `usage` is PRESENT on a poll response: the mock 3D models are priced $0, so
// every cost they produce is 0.0. The value derivation is pinned here instead,
// against a row with a real cost.

#[cfg(test)]
mod edit_mask_tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm, MaterializedRequest};

    fn schema(data_uri: bool) -> crate::capabilities::ModelSchema {
        let yaml = format!(
            r#"
models:
  - id: t/url-mask
    provider: t
    media_type: image
    display_name: T
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_image: true }}
    prompt: {{ required: true }}
    ref_inputs:
      max_total: 2
      default_role: init
      provider_format: {{ form: url }}
      data_uri: {data_uri}
      roles:
        init: {{ required: true, min_count: 1, max_count: 1 }}
        mask: {{ required: false, min_count: 0, max_count: 1, convention: white_edits }}
"#
        );
        crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", &yaml)]).unwrap().get("t/url-mask").unwrap().clone()
    }

    fn png_uri(rgba: [u8; 4]) -> String {
        use base64::Engine;
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba(rgba));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
    }

    fn refs() -> MaterializedRequest {
        let r = |role: &str, uri: String| MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(uri), time_s: None };
        MaterializedRequest { refs: vec![r("init", png_uri([10, 20, 30, 255])), r("mask", png_uri([255, 255, 255, 255]))], cleanup: Cleanup::empty() }
    }

    fn mask_url(m: &MaterializedRequest) -> String {
        match &m.refs.iter().find(|r| r.role == "mask").unwrap().form {
            MaterializedRefForm::Url(u) => u.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// A vendor that takes no `data:` URI gets the prepared mask at
    /// litegen's own URL, as an uploaded reference is (L4).
    #[tokio::test]
    async fn a_prepared_mask_for_a_vendor_without_data_uris_is_published() {
        let base = "https://litegen.example.com";
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn crate::proxy::storage::ImageStorage> =
            Arc::new(crate::proxy::storage::LocalModel3dStorage::new(dir.path().to_path_buf(), base.into()));
        let publisher = Arc::new(crate::proxy::ref_publish::RefPublisher::new(store, base.into()));
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "t/url-mask", "prompt": "p" })).unwrap();

        let mut published = refs();
        apply_image_edit(&schema(false), &req, &mut published, Some(&publisher)).await.unwrap();
        assert!(mask_url(&published).starts_with(base), "{}", mask_url(&published));

        let mut inline = refs();
        apply_image_edit(&schema(true), &req, &mut inline, Some(&publisher)).await.unwrap();
        assert!(mask_url(&inline).starts_with("data:image/png;base64,"));
    }

    /// round 3: the edit applies to the image whose role, resolved through
    /// `default_role` by the materializer, is `init`, as the validator reads
    /// it: on a row whose default role is `style`, a style image sent first
    /// is not the image the region is checked against and drawn on.
    #[tokio::test]
    async fn the_edit_applies_to_the_init_image_not_one_of_the_default_role() {
        let yaml = r#"
models:
  - id: t/styled-edit
    provider: t
    media_type: image
    display_name: T
    pricing: { base_cost_usd: 0.01 }
    capabilities: { image_to_image: true, inpainting: true }
    prompt: { required: true }
    params:
      region: { kind: region, input: mask }
    ref_inputs:
      max_total: 3
      default_role: style
      provider_format: { form: url }
      roles:
        init: { required: false, min_count: 0, max_count: 1 }
        style: { required: false, min_count: 0, max_count: 1 }
        mask: { required: false, min_count: 0, max_count: 1, convention: white_edits }
"#;
        let schema = crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", yaml)]).unwrap().get("t/styled-edit").unwrap().clone();
        let png = |w: u32, h: u32| {
            use base64::Engine;
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
            format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
        };
        let r = |role: &str, uri: String| MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(uri), time_s: None };
        let mut refs = MaterializedRequest { refs: vec![r("style", png(8, 8)), r("init", png(64, 48))], cleanup: Cleanup::empty() };
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({
            "model": "t/styled-edit", "prompt": "p", "region": { "x": 20, "y": 10, "w": 30, "h": 20 },
        }))
        .unwrap();
        let edit = apply_image_edit(&schema, &req, &mut refs, None).await;
        assert!(edit.is_ok(), "the region lies inside the 64x48 init, not the 8x8 style image: {:?}", edit.err().map(|e| e.status()));
    }
}

#[cfg(test)]
mod cache_row_window_tests {
    //! A fresh answer becomes a hit only with its generation's row behind it
    //! (review 2026-11-15 round 3, finding 4). A hit is served only while its
    //! generation's row exists, so an answer cached before its row was
    //! written got dropped by an identical request arriving in between, and
    //! that request paid the vendor again.
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    /// The whole app over an in-memory database, with the mock vendor and the
    /// image cache on.
    async fn caching_app() -> (axum::Router, Arc<AppState>) {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let registry = Arc::new(crate::proxy::registry::ProviderRegistry::new());
        let mut mock = crate::providers::image::mock::MockProvider::new();
        crate::providers::ImageProvider::configure(&mut mock, Default::default());
        registry.register_mock_image(Arc::new(mock)).await;
        let mut config = crate::config::AppConfig::default();
        config.cache.enabled = true;
        let router = Arc::new(crate::proxy::router::ProxyRouter::new(
            registry,
            Arc::new(crate::proxy::cache::GenerationCache::new(&config.cache)),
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

    /// One `mock/image-gen` image for "a crane": its `X-Litegen-Cache` and id.
    async fn ask(app: &axum::Router) -> (String, String) {
        let body = serde_json::json!({ "model": "mock/image-gen", "prompt": "a crane" });
        let req = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cache = resp.headers().get("x-litegen-cache").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24).await.unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        (cache, answer["id"].as_str().unwrap_or_default().to_string())
    }

    /// The first request's answer is held right where it enters the cache.
    /// An identical request then is a hit on it: the answer entered with its
    /// row behind it, so it isn't dropped as a deleted generation's, and the
    /// vendor isn't paid again. A later request still hits the same answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_identical_request_as_an_answer_enters_the_cache_is_a_hit_on_it() {
        let (app, state) = caching_app().await;
        let pause = state.router.cache.pause_next_put();
        let first = tokio::spawn({
            let app = app.clone();
            async move { ask(&app).await }
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), pause.reached.notified()).await.expect("the first answer reached the cache");

        let (cache, second) = ask(&app).await;
        pause.resume.notify_one();
        let (first_cache, first) = first.await.unwrap();
        assert_eq!(first_cache, "miss");
        assert_eq!((cache.as_str(), second.as_str()), ("hit", first.as_str()), "the second request is served the first one's answer");
        let (cache, third) = ask(&app).await;
        assert_eq!((cache.as_str(), third.as_str()), ("hit", first.as_str()), "and the entry is still there");
    }
}
