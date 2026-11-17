use super::*;
mod cancel;
pub use cancel::*;

/// A presenter for `owner`'s files as the caller may use them
/// (`docs/storage-access.md`).
pub(super) async fn presenter_for(state: &AppState, key_ctx: Option<&KeyContext>, owner: &FileOwner) -> crate::access::present::Presenter {
    crate::access::present::Presenting::of(state).presenter(owner, crate::access::present::Viewer::Caller(key_ctx)).await
}

/// Generation rows, their files' URLs as the caller may use them.
pub(super) async fn present_rows(state: &AppState, key_ctx: Option<&KeyContext>, rows: &mut [crate::types::Generation]) {
    let presenting = crate::access::present::Presenting::of(state);
    // Each app's policy and stores are resolved once for the whole page.
    let mut cache = crate::access::present::PresenterCache::default();
    for gen in rows.iter_mut() {
        presenting
            .presenter_cached(&FileOwner::of(gen), crate::access::present::Viewer::Caller(key_ctx), &mut cache)
            .await
            .present_row(gen)
            .await;
    }
}

/// GET /v1/generations/{id} — Poll DB-backed generation status.
/// Live: `curl https://app.litegen.ai/api/v1/generations/litegen-vid-... -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/generations/{id}",
    params(("id" = String, Path, description = "Generation ID (litegen-vid-...)")),
    responses(
        (status = 200, description = "Generation detail", body = crate::types::Generation),
        (status = 403, description = "Forbidden", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn get_generation(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> impl IntoResponse {
    // Tenant scope: require an active org; never reveal another org's row (→ 404).
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    match state.db.get_generation(&id).await {
        Ok(Some(gen)) if gen.org_id.as_deref() == Some(ctx_org) => {
            // Enforce the same read:own boundary as list_generations so a member
            // can't fetch another member's generation (result_url/metadata) by id.
            if let Err(resp) = authorize_generation_for_session(
                &state, key_ctx.as_ref(), &gen,
                crate::auth::permissions::Permission::GenerationReadAny,
                crate::auth::permissions::Permission::GenerationReadOwn,
                "generation:read:own",
            ).await {
                return resp;
            }
            let mut gen = gen;
            present_rows(&state, key_ctx.as_ref(), std::slice::from_mut(&mut gen)).await;
            (StatusCode::OK, Json(serde_json::to_value(&gen).unwrap())).into_response()
        }
        Ok(_) => (StatusCode::NOT_FOUND, Json(error_response("Generation not found", 404))).into_response(),
        Err(e) => {
            internal_error_response("Failed to get generation", &e)
        }
    }
}

/// A generation the caller may read — the same checks as
/// `GET /v1/generations/{id}` — or the answer to send instead.
async fn readable_generation(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    id: &str,
) -> Result<crate::types::Generation, axum::response::Response> {
    let Some(ctx_org) = key_ctx.and_then(|c| c.org_id.as_deref()) else {
        return Err(forbidden_no_org());
    };
    match state.db.get_generation(id).await {
        Ok(Some(gen)) if gen.org_id.as_deref() == Some(ctx_org) => {
            authorize_generation_for_session(
                state, key_ctx, &gen,
                crate::auth::permissions::Permission::GenerationReadAny,
                crate::auth::permissions::Permission::GenerationReadOwn,
                "generation:read:own",
            ).await?;
            Ok(gen)
        }
        Ok(_) => Err((StatusCode::NOT_FOUND, Json(error_response("Generation not found", 404))).into_response()),
        Err(e) => {
            Err(internal_error_response("Failed to get generation", &e))
        }
    }
}

/// A generation whose stored file the caller may feed into a new job: one
/// [`readable_generation`] gives and, where the app keeps files to their
/// owners (`signed`, `private`), inside its owner scope, as the file route
/// (`get_generation_asset`) holds it. Under `public` the stored URL is open
/// to any reader of the generation anyway.
pub(super) async fn chainable_generation(
    state: &Arc<AppState>,
    key_ctx: Option<&crate::api::middleware::KeyContext>,
    id: &str,
) -> Option<crate::types::Generation> {
    let gen = readable_generation(state, key_ctx, id).await.ok()?;
    let policy = crate::access::policy_for(state, gen.app_id.as_deref()).await;
    let kept_to_owners = policy.mode != crate::access::AccessMode::Public;
    if kept_to_owners && !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx, &FileOwner::of(&gen)) {
        return None;
    }
    Some(gen)
}

/// GET /v1/generations/{id}/assets — Every file litegen kept for a generation.
#[utoipa::path(
    get,
    path = "/v1/generations/{id}/assets",
    params(("id" = String, Path, description = "Generation ID")),
    responses(
        (status = 200, description = "The generation's stored files, in order. Kept for at least 7 days.", body = GenerationAssetList),
        (status = 403, description = "Forbidden", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn list_generation_assets(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match readable_generation(&state, key_ctx.as_ref(), &id).await {
        Ok(gen) => {
            let mut data = generation_assets(&gen);
            presenter_for(&state, key_ctx.as_ref(), &FileOwner::of(&gen)).await.present_assets(&mut data).await;
            let list = crate::types::GenerationAssetList { generation_id: gen.id.clone(), data };
            (StatusCode::OK, Json(serde_json::to_value(list).unwrap())).into_response()
        }
        Err(resp) => resp,
    }
}

/// GET /v1/generations/{id}/assets/{index} — The bytes of one stored file.
#[utoipa::path(
    get,
    path = "/v1/generations/{id}/assets/{index}",
    params(
        ("id" = String, Path, description = "Generation ID"),
        ("index" = u32, Path, description = "The asset's `index` in `GET /v1/generations/{id}/assets`"),
    ),
    responses(
        (status = 200, description = "The file, with its content type. A file litegen keeps carries `Accept-Ranges: bytes`"),
        (status = 206, description = "The bytes one `Range: bytes=…` header asked for, with `Content-Range`; several ranges, or an `If-Range`, get the whole file (200)"),
        (status = 307, description = "The file is held by storage litegen does not read back (an S3 image store); follow `Location`"),
        (status = 403, description = "`forbidden_scope`: the key or sign-in holds neither the `generate` nor the `read` scope; `forbidden`: no active organization, or no permission to read the generation; `not_file_owner`: the file belongs to a key, app or org outside the app's owner scope; `refused_by_hook`: an operator's hook refused (403 unless the hook names another status from 400 to 599)", body = ErrorResponse),
        (status = 404, description = "No such generation or asset, or the file is no longer in its store", body = ErrorResponse),
        (status = 410, description = "`files_deleted`: the generation's files were deleted, on request or after its app's retention (`files_deleted_at`); `vendor_file_gone`: the vendor no longer has a file litegen didn't keep (`keep_outputs: false`)", body = ErrorResponse),
        (status = 416, description = "`range_not_satisfiable`: the range starts past the end of the file; `Content-Range: bytes */<length>` when the length is known", body = ErrorResponse),
        (status = 500, description = "The generation could not be read; retry shortly", body = ErrorResponse),
        (status = 502, description = "litegen could not read the file from its store or the app's bucket, or a store answered a range outside the file (`provider_error`); `vendor_file_unreachable`: a file litegen didn't keep could not be fetched from the vendor (not a public address, a network error, a status other than 200, 403, 404 or 410, or over 1 GiB)", body = ErrorResponse),
        (status = 503, description = "`hook_failed`: an operator's hook on this route (its `file_access`, or a `pre_call` or `post_call` whose `routes` name `files`) failed, and its `on_error` is `refuse`", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn get_generation_asset(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path((id, index)): Path<(String, usize)>,
    hooks: Option<Extension<Arc<crate::hooks::HookSet>>>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let gen = match readable_generation(&state, key_ctx.as_ref(), &id).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    // Reading a generation is org-wide; opening its files follows the app's
    // owner scope (`docs/storage-access.md`), in every access mode.
    let owner = FileOwner::of(&gen);
    let policy = crate::access::policy_for(&state, gen.app_id.as_deref()).await;
    if !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx.as_ref(), &owner) {
        let whose = match policy.owner_scope {
            crate::access::OwnerScope::Key => "another key",
            crate::access::OwnerScope::App => "another app",
            crate::access::OwnerScope::Org => "another org",
        };
        let body = serde_json::json!({ "error": {
            "type": "forbidden",
            "code": "not_file_owner",
            "message": format!("this file belongs to {whose}; the app's owner scope is {}", policy.owner_scope.as_str()),
        }});
        return (StatusCode::FORBIDDEN, Json(body)).into_response();
    }
    let Some(asset) = generation_assets(&gen).into_iter().nth(index) else {
        return (StatusCode::NOT_FOUND, Json(error_response("Asset not found", 404))).into_response();
    };
    // Then the operator's own rule, which can only narrow what passed.
    if let Some(Extension(hooks)) = hooks.as_ref() {
        let file = file_view(&gen, index, &asset);
        if let Err(response) = crate::hooks::file_access(hooks, &axum::http::Method::GET, &uri, &headers, key_ctx.as_ref(), file).await {
            return response;
        }
    }
    serve_generation_file(&state, &gen, asset, requested_range(&headers)).await
}

/// GET /v1/generations/{id}/assets/{index}/signed — One file, through a link litegen signed.
#[utoipa::path(
    get,
    path = "/v1/generations/{id}/assets/{index}/signed",
    params(
        ("id" = String, Path, description = "Generation ID"),
        ("index" = u32, Path, description = "The asset's `index` in `GET /v1/generations/{id}/assets`"),
        ("expires" = i64, Query, description = "When the link stops working (unix seconds)"),
        ("issued" = i64, Query, description = "When litegen issued the link (unix seconds)"),
        ("signature" = String, Query, description = "litegen's signature over the file, `issued` and `expires`"),
    ),
    responses(
        (status = 200, description = "The file, with its content type. No credentials: the signature is the permission. A file litegen keeps carries `Accept-Ranges: bytes`"),
        (status = 206, description = "The bytes one `Range: bytes=…` header asked for, with `Content-Range`; several ranges, or an `If-Range`, get the whole file (200)"),
        (status = 307, description = "The file is held by storage litegen does not read back (an S3 image store); follow `Location`"),
        (status = 403, description = "`invalid_link`, `link_expired` or `link_revoked`", body = ErrorResponse),
        (status = 404, description = "No such generation or asset, the app's files are `private` (the file route only), or the file is no longer in its store", body = ErrorResponse),
        (status = 410, description = "`files_deleted`: the generation's files were deleted, on request or after its app's retention (`files_deleted_at`); `vendor_file_gone`: the vendor no longer has a file litegen didn't keep (`keep_outputs: false`)", body = ErrorResponse),
        (status = 416, description = "`range_not_satisfiable`: the range starts past the end of the file; `Content-Range: bytes */<length>` when the length is known", body = ErrorResponse),
        (status = 500, description = "The generation, or whether its links were revoked, could not be read; retry shortly", body = ErrorResponse),
        (status = 502, description = "litegen could not read the file from its store or the app's bucket, or a store answered a range outside the file (`provider_error`); `vendor_file_unreachable`: a file litegen didn't keep could not be fetched from the vendor (not a public address, a network error, a status other than 200, 403, 404 or 410, or over 1 GiB)", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn get_signed_generation_asset(
    State(state): State<Arc<AppState>>,
    Path((id, index)): Path<(String, usize)>,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let refuse = |code: &str, message: &str| {
        let body = serde_json::json!({ "error": { "type": "forbidden", "code": code, "message": message } });
        (StatusCode::FORBIDDEN, Json(body)).into_response()
    };
    let number = |k: &str| query.get(k).and_then(|v| v.parse::<i64>().ok());
    let (Some(expires), Some(issued), Some(signature)) = (number("expires"), number("issued"), query.get("signature")) else {
        return refuse("invalid_link", "this link is not one litegen signed: it needs expires, issued and signature");
    };
    if !state.router.link_signer.verify_file_route(&id, index, issued, expires, signature) {
        return refuse("invalid_link", "this link is not one litegen signed for this file");
    }
    if expires < chrono::Utc::now().timestamp() {
        return refuse("link_expired", "this link has expired; read the generation again for a fresh one");
    }
    let gen = match state.db.get_generation(&id).await {
        Ok(Some(g)) => g,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(error_response("Not found", 404))).into_response(),
        Err(e) => {
            error!(generation_id = %id, error = %e, "could not read the generation of a signed link");
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("the generation could not be read; retry shortly", 500))).into_response();
        }
    };
    if let Err(resp) = revocation_check(&state, gen.app_id.as_deref(), &gen.id, Some(issued)).await {
        return resp;
    }
    // Private means the file route only: a link signed while the app was
    // `signed` closes with it, as the local store's do.
    if crate::access::policy_for(&state, gen.app_id.as_deref()).await.mode == crate::access::AccessMode::Private {
        return (StatusCode::NOT_FOUND, Json(error_response("Not found", 404))).into_response();
    }
    let Some(asset) = generation_assets(&gen).into_iter().nth(index) else {
        return (StatusCode::NOT_FOUND, Json(error_response("Asset not found", 404))).into_response();
    };
    serve_generation_file(&state, &gen, asset, requested_range(&headers)).await
}

/// 403 `link_revoked` when a revocation covering `generation_id` (its own, its
/// app's or the gateway's) came after the link was issued.
pub(super) async fn revocation_check(state: &AppState, app_id: Option<&str>, generation_id: &str, issued: Option<i64>) -> Result<(), axum::response::Response> {
    match state.db.links_revoked_at(app_id, generation_id).await {
        Ok(at) if crate::access::link_is_revoked(issued, at) => {
            let body = serde_json::json!({ "error": {
                "type": "forbidden",
                "code": "link_revoked",
                "message": "this link was revoked; read the generation again for a fresh one",
            }});
            Err((StatusCode::FORBIDDEN, Json(body)).into_response())
        }
        Ok(_) => Ok(()),
        Err(e) => {
            error!(generation_id = %generation_id, error = %e, "could not check a link's revocation");
            Err((StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("could not check whether this link was revoked; retry shortly", 500))).into_response())
        }
    }
}

/// How a caller changes a generation.
#[derive(Clone, Copy)]
enum GenerationChange {
    /// Revoking its links or deleting its files.
    Files,
    /// Cancelling it (SEC-CANCEL: a change, not a read).
    Cancel,
}

/// May the caller change `gen` the way `change` says? A dashboard session
/// needs the change's `:any` permission, or `:own` for its own; an API key
/// must pass the app's owner scope, as opening its files does.
async fn authorize_generation_change(
    state: &AppState,
    key_ctx: Option<&KeyContext>,
    gen: &crate::types::Generation,
    change: GenerationChange,
) -> Result<(), axum::response::Response> {
    use crate::auth::permissions::Permission;
    let (any, own, any_label) = match change {
        GenerationChange::Files => (Permission::GenerationDeleteAny, Permission::GenerationDeleteOwn, "generation:delete:own"),
        GenerationChange::Cancel => (Permission::GenerationCancelAny, Permission::GenerationCancelOwn, "generation:cancel:own"),
    };
    authorize_generation_for_session(state, key_ctx, gen, any, own, any_label).await?;
    let policy = crate::access::policy_for(state, gen.app_id.as_deref()).await;
    if key_ctx.is_some_and(|c| c.user.is_none()) && !crate::access::present::in_owner_scope(policy.owner_scope, key_ctx, &FileOwner::of(gen)) {
        let body = serde_json::json!({ "error": {
            "type": "forbidden",
            "code": "not_file_owner",
            "message": format!("this generation belongs to another key than the app's owner scope ({}) allows", policy.owner_scope.as_str()),
        }});
        return Err((StatusCode::FORBIDDEN, Json(body)).into_response());
    }
    Ok(())
}

/// POST /v1/generations/{id}/revoke-links — end every litegen link to one generation's files.
#[utoipa::path(
    post,
    path = "/v1/generations/{id}/revoke-links",
    params(("id" = String, Path, description = "Generation ID")),
    responses(
        (status = 200, description = "litegen's links to this generation's files issued before `revoked_at` no longer work. A bucket's own presigned links work until they expire.", body = crate::access::LinksRevoked),
        (status = 403, description = "Forbidden", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn revoke_generation_links(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> axum::response::Response {
    let gen = match readable_generation(&state, key_ctx.as_ref(), &id).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    if let Err(resp) = authorize_generation_change(&state, key_ctx.as_ref(), &gen, GenerationChange::Files).await {
        return resp;
    }
    let at = crate::access::revocation_time();
    if let Err(e) = state.db.revoke_links("generation", &gen.id, at).await {
        error!(generation_id = %id, error = %e, "could not revoke a generation's links");
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("the links could not be revoked; retry shortly", 500))).into_response();
    }
    log_audit(state.db.clone(), key_ctx.as_ref(), "generation.revoke_links", "generation", &id, None, Some(serde_json::json!({ "revoked_at": at })));
    (StatusCode::OK, Json(crate::access::LinksRevoked { revoked_at: at })).into_response()
}

/// DELETE /v1/generations/{id} — delete a finished generation's files and request.
#[utoipa::path(
    delete,
    path = "/v1/generations/{id}",
    params(("id" = String, Path, description = "Generation ID")),
    responses(
        (status = 200, description = "The generation as it now stands: its kept files deleted (`files_deleted_at`), its request (prompt and params) removed from it and from the request log, including the artifacts of the cache hits it answered, which carry the same request. The billing records stay, the hits' too. Files in an app's own bucket are deleted too; a vendor's own files (`kept: false`) are the vendor's.", body = Generation),
        (status = 403, description = "Forbidden", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
        (status = 409, description = "`generation_running`: cancel it first", body = ErrorResponse),
        (status = 502, description = "`files_delete_failed`: a file could not be deleted; nothing was marked, so try again", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn delete_generation(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<String>,
) -> axum::response::Response {
    let gen = match readable_generation(&state, key_ctx.as_ref(), &id).await {
        Ok(g) => g,
        Err(resp) => return resp,
    };
    if let Err(resp) = authorize_generation_change(&state, key_ctx.as_ref(), &gen, GenerationChange::Files).await {
        return resp;
    }
    if !gen.status.is_terminal() {
        let body = serde_json::json!({ "error": {
            "type": "invalid_request_error",
            "code": "generation_running",
            "message": format!("generation {id} is still running; cancel it first (PATCH /v1/generations/{id})"),
        }});
        return (StatusCode::CONFLICT, Json(body)).into_response();
    }
    if gen.files_deleted_at.is_none() {
        let stores = crate::proxy::retention::stores_for(&crate::access::present::Presenting::of(&state), gen.app_id.as_deref()).await;
        if let Err(e) = crate::proxy::retention::delete_generation_files(&stores, &gen).await {
            let body = serde_json::json!({ "error": {
                "type": "provider_error",
                "code": "files_delete_failed",
                "message": format!("the files could not all be deleted, so nothing was marked; try again ({e}). If the app's own bucket stays unusable, fix its settings or remove them (`DELETE /v1/apps/{{app_id}}/storage`) first."),
            }});
            return (StatusCode::BAD_GATEWAY, Json(body)).into_response();
        }
        if let Err(e) = state.db.mark_files_deleted(&id, chrono::Utc::now(), "deleted").await {
            error!(generation_id = %id, error = %e, "files deleted, but the row could not be marked");
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("the files are deleted, but the generation could not be updated; try again", 500))).into_response();
        }
    }
    if let Err(e) = state.db.redact_generation_request(&id).await {
        error!(generation_id = %id, error = %e, "could not remove a deleted generation's request");
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("the files are deleted, but the request could not be removed; try again", 500))).into_response();
    }
    log_audit(state.db.clone(), key_ctx.as_ref(), "generation.delete", "generation", &id, None, None);
    let mut gen = match state.db.get_generation(&id).await {
        Ok(Some(g)) => g,
        _ => gen,
    };
    presenter_for(&state, key_ctx.as_ref(), &FileOwner::of(&gen)).await.present_row(&mut gen).await;
    (StatusCode::OK, Json(serde_json::to_value(&gen).unwrap())).into_response()
}

/// GET /v1/generations — Paginated list of generations.
/// Live: `curl https://app.litegen.ai/api/v1/generations?page=1&per_page=50 -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/generations",
    params(
        ("page" = Option<u32>, Query, description = "Page number (default 1)"),
        ("per_page" = Option<u32>, Query, description = "Items per page (default 50)"),
    ),
    responses(
        (status = 200, description = "Paginated generations", body = PaginatedResponse<crate::types::Generation>),
        (status = 403, description = "Forbidden", body = ErrorResponse),
    ),
    tag = "Generations"
)]
pub async fn list_generations(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    Query(query): Query<PaginationParams>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;

    // Clamp caller-supplied paging so per_page can't drive an unbounded SQL LIMIT
    // / in-memory buffer and the offset can't overflow u32. See api::pagination.
    let page = crate::api::pagination::clamp_page(query.page);
    let per_page = crate::api::pagination::clamp_per_page(query.per_page);

    // Tenant scope: require an active org; results are scoped to org (+ app when set).
    let org_id = match ctx.org_id.as_deref() {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let app_id = ctx.app_id.as_deref();

    // Session-auth members without any generation:read permission are denied.
    // Members with read:own (but not read:any) additionally see only their own keys.
    let owned_filter: Option<Vec<uuid::Uuid>> = if ctx.user.is_some() {
        if ctx.permissions.contains(&Permission::GenerationReadAny) {
            None
        } else if ctx.permissions.contains(&Permission::GenerationReadOwn) {
            let user_id = ctx.user.as_ref().map(|u| u.user_id.as_str()).unwrap_or("");
            let owned_keys = state.db.list_api_keys_for_owner(user_id).await.unwrap_or_default();
            Some(owned_keys.iter().map(|k| k.id).collect())
        } else {
            return (StatusCode::FORBIDDEN, Json(error_response("generation:read:own permission required", 403))).into_response();
        }
    } else {
        None
    };

    if let Some(owned_key_ids) = owned_filter {
        // Read-own member: filter to the caller's owned keys AND paginate/count
        // at the DB, so their complete history is visible (not just whichever
        // rows fall inside a truncated in-memory window).
        let (paged, total) = match state.db
            .list_generations_for_owner(org_id, app_id, &owned_key_ids, page, per_page)
            .await
        {
            Ok(pair) => pair,
            Err(e) => {
                return internal_error_response("Failed to list generations", &e);
            }
        };
        let total_pages = crate::api::pagination::total_pages(total, per_page);
        let mut paged = paged;
        present_rows(&state, Some(&ctx), &mut paged).await;
        let response = PaginatedResponse {
            data: paged,
            total,
            page,
            per_page,
            total_pages,
        };
        return (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response();
    }

    let (total, gens) = match tokio::try_join!(
        state.db.count_generations_for_tenant(org_id, app_id),
        state.db.list_generations_for_tenant(org_id, app_id, page, per_page),
    ) {
        Ok(pair) => pair,
        Err(e) => {
            return internal_error_response("Failed to list generations", &e);
        }
    };

    let total_pages = crate::api::pagination::total_pages(total as u64, per_page);
    let mut gens = gens;
    present_rows(&state, Some(&ctx), &mut gens).await;
    let response = PaginatedResponse {
        data: gens,
        total: total as u64,
        page,
        per_page,
        total_pages,
    };
    (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response()
}

/// Enforce a generation-scoped permission boundary for SESSION users on a single
/// generation. `read:own`/`cancel:own` is satisfied only when the generation's
/// key is owned by the caller (mirrors `list_generations`). Bearer/master
/// principals are not gated here.
pub(super) async fn authorize_generation_for_session(
    state: &AppState,
    key_ctx: Option<&KeyContext>,
    gen: &crate::types::Generation,
    any_perm: crate::auth::permissions::Permission,
    own_perm: crate::auth::permissions::Permission,
    any_label: &str,
) -> Result<(), axum::response::Response> {
    let Some(ctx) = key_ctx else { return Ok(()) };
    let Some(user) = ctx.user.as_ref() else { return Ok(()) };
    if ctx.permissions.contains(&any_perm) {
        return Ok(());
    }
    if ctx.permissions.contains(&own_perm) {
        // Ownership model: API keys have owners, dashboard sessions don't. A
        // generation with no owning key (`key_id == None`) was created via a
        // session and belongs to the org as a whole — the org-scope check the
        // caller already passed is its boundary, so any session member with
        // `:own` may access it. A key-created generation must be owned by one of
        // the caller's keys.
        let owns = match gen.key_id {
            None => true,
            Some(kid) => match state.db.list_api_keys_for_owner(&user.user_id).await {
                Ok(owned) => owned.iter().any(|k| k.id == kid),
                // Don't fail-open, but don't masquerade a DB outage as a
                // permission denial either — surface a 500 so it's retryable and
                // diagnosable rather than a misleading 403 on an owned resource.
                Err(e) => {
                    return Err(internal_error_response("ownership check failed: list_api_keys_for_owner", &e));
                }
            },
        };
        if owns {
            return Ok(());
        }
    }
    Err(forbidden_perm_resp(any_label))
}
