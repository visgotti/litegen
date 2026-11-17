use super::*;

/// An `rpm_limit` must be at least 1, a key's as a budget's (sweep of
/// 2026-11-16): a key limited to 0 requests a minute answered every request
/// 429, forever, and many APIs read 0 as "no limit". To stop a key, block it.
/// The one check behind the key routes and the limits API.
pub(crate) fn refuse_zero_rpm_limit(rpm_limit: Option<u32>) -> Result<(), axum::response::Response> {
    if rpm_limit == Some(0) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": {
                    "code": "invalid_limits",
                    "message": "rpm_limit must be at least 1 (0 would refuse every request; to stop a key, block it)",
                    "type": "invalid_request_error"
                }
            })),
        )
            .into_response());
    }
    Ok(())
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct CreateApiKeyRequest {
    pub name: String,
    /// USD budget cap; None = unlimited.
    #[serde(default)]
    pub token_quota: Option<f64>,
    /// Requests-per-minute cap, at least 1 (`400 invalid_limits` for 0: to
    /// stop a key, block it); None = unlimited.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub rpm_limit: Option<u32>,
    /// CSV of scopes (default: "generate,read"). `generate`: create generations,
    /// quote costs, and read the model catalog and the key's generations, so a
    /// `generate` key is an AI-only key. `read`: read the catalog, generations,
    /// request logs, stats, spend, limits and end users. `admin`: manage keys,
    /// budgets, end users and settings. A key gets only scopes its creator may
    /// grant.
    #[serde(default = "default_key_scopes")]
    pub scopes: String,
    /// Webhook URL for async callbacks; `""` or none sets no webhook.
    #[serde(default)]
    pub webhook_url: Option<String>,
    /// Optional expiry; after this instant the key is rejected at auth. None =
    /// never expires. Enforced in auth_middleware and honoured on PATCH too.
    #[serde(default)]
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

fn default_key_scopes() -> String { "generate,read".to_string() }

/// SSRF guard for a key's webhook URL, which the server POSTs to (poller +
/// test-webhook). A URL on a private, loopback or link-local address (e.g.
/// the cloud metadata endpoint) is allowed only for a key that may reach the
/// deployment's network (`may_reach_inside`, SEC-STWEBHOOK): in hosted mode
/// none; in single-tenant mode a key with no owner, or one whose owner is an
/// active Owner or Admin of the deployment's org, or every key when
/// `webhooks.internal_targets` is `everyone`. `owner` is the key's owner, or
/// the person a new key will belong to. `Ok(true)`: the key may reach inside,
/// so any URL passes; `Ok(false)`: it may not, and the URL is public (or
/// empty). `Err` is the response to send instead: a 400 for a URL the key may
/// not use, a 500 when the owner can't be looked up.
pub(super) async fn validate_tenant_webhook_url(state: &AppState, url: &str, owner: Option<&str>) -> Result<bool, axum::response::Response> {
    // Whether this key's webhook may reach the deployment's own network
    // (SEC-STWEBHOOK); every other key's is held to public addresses.
    let inside = match crate::proxy::webhook::may_reach_inside(&*state.db, state.mode, state.router.config.webhooks.internal_targets, owner).await {
        Ok(inside) => inside,
        Err(e) => {
            error!(error = %e, "could not look up a webhook key's owner");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("could not check where this webhook may point; retry shortly", 500))).into_response());
        }
    };
    if inside || url.is_empty() {
        return Ok(inside);
    }
    if let Err(reason) = crate::util::ssrf::validate_public_url(url).await {
        let whose = match state.mode {
            crate::config::Mode::Hosted => "",
            crate::config::Mode::SingleTenant => {
                "; only the deployment's own keys and keys of its Owners and Admins may reach its network (webhooks.internal_targets)"
            }
        };
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": {
                    "code": "invalid_webhook_url",
                    "message": format!("webhook_url is not allowed: {reason}{whose}"),
                    "type": "invalid_request_error"
                }
            })),
        )
            .into_response());
    }
    Ok(false)
}

/// POST /v1/keys — Create a new API key.
#[utoipa::path(
    post,
    path = "/v1/keys",
    request_body = CreateApiKeyRequest,
    responses(
        (status = 201, description = "API key created", body = ApiKeyCreatedResponse),
        (status = 400, description = "An unknown scope; `invalid_limits` for an `rpm_limit` of 0 (to stop a key, block it); or `invalid_webhook_url`: a `webhook_url` this key may not use. It must be a public address unless, in single-tenant mode, the key is the deployment's own (made with the master key, or by an Owner or Admin of its org; `webhooks.internal_targets`)", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn create_api_key(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Json(request): Json<CreateApiKeyRequest>,
) -> impl IntoResponse {
    // Session-auth users need KeyWriteOwn or KeyWriteAny; Bearer/master key passes through
    if let Some(ref ctx) = key_ctx {
        if ctx.user.is_some() {
            use crate::auth::permissions::Permission;
            if !ctx.permissions.contains(&Permission::KeyWriteOwn)
                && !ctx.permissions.contains(&Permission::KeyWriteAny)
            {
                return (
                    StatusCode::FORBIDDEN,
                    Json(error_response("key:write:own permission required", 403)),
                ).into_response();
            }
        }
    }

    // Tenant scope: a key is always issued into a specific org + app. A hosted
    // master/platform context (org_id None) cannot mint tenant keys → 403.
    let org_id = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let app_id = match key_ctx.as_ref().and_then(|c| c.app_id.as_deref()) {
        Some(a) => a,
        None => return forbidden_no_org(),
    };

    // The key belongs to the person who makes it, and a key made by a key to
    // that key's maker, so it ends with them (the middleware's
    // `resolve_db_key`). Keys made with the master key, or by a key that has
    // no owner, belong to the org.
    let owner_user_id = match acting_person(&state, key_ctx.as_ref()).await {
        Ok(owner) => owner,
        Err(resp) => return resp,
    };

    // SSRF guard: a webhook may reach the deployment's own network only for
    // a key of the deployment's (SEC-STWEBHOOK), and never in hosted mode.
    if let Some(wh) = request.webhook_url.as_deref() {
        if let Err(resp) = validate_tenant_webhook_url(&state, wh, owner_user_id.as_deref()).await {
            return resp;
        }
    }

    // Privilege check: a key must never be granted more authority than its
    // creator holds. In particular the `admin` scope bypasses permission gates
    // on the Bearer path, so a Member (or a non-admin key) must not be able to
    // mint an admin-scope key. Reject unknown scope tokens too, so a typo is a
    // 400 rather than a silently dropped (and thus missing) scope.
    if let Some(ref ctx) = key_ctx {
        if let Err(resp) = crate::api::middleware::validate_grant(ctx, &request.scopes) {
            return resp;
        }
    }

    if let Err(resp) = refuse_zero_rpm_limit(request.rpm_limit) {
        return resp;
    }

    // Mint a pk_live_/sk_live_ id+secret pair. The secret_hash is what auth looks up.
    let kp = crate::auth::secrets::generate_key_pair();

    match state.db.create_api_key_scoped(
        org_id, app_id, &kp.public_id, &request.name,
        &kp.secret_hash, &kp.prefix,
        request.token_quota, request.rpm_limit,
        &request.scopes, request.webhook_url.as_deref(),
        request.expires_at,
    ).await {
        Ok(key) => {
            if let Some(ref uid) = owner_user_id {
                if let Err(e) = state.db.set_api_key_owner(&key.id, uid).await {
                    // Without its owner the key would belong to the org and
                    // outlive its maker. Its secret never leaves this call, so
                    // revoking it is only tidying up.
                    error!(error = %e, "Failed to record an API key's owner");
                    let _ = state.db.revoke_api_key(&key.id).await;
                    return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("could not record the key's owner", 500))).into_response();
                }
            }
            log_audit(
                state.db.clone(),
                key_ctx.as_ref(),
                "key.create",
                "api_key",
                &key.id.to_string(),
                None,
                serde_json::to_value(serde_json::json!({
                    "name": key.name,
                    "scopes": key.scopes,
                    "token_quota": key.token_quota,
                    "rpm_limit": key.rpm_limit,
                })).ok(),
            );
            (
                StatusCode::CREATED,
                Json(ApiKeyCreatedResponse {
                    id: key.id,
                    public_id: kp.public_id,
                    key: kp.secret,
                    prefix: kp.prefix,
                    name: key.name,
                    created_at: key.created_at,
                    token_quota: key.token_quota,
                    rpm_limit: key.rpm_limit,
                    scopes: key.scopes,
                }),
            )
                .into_response()
        }
        Err(e) => {
            internal_error_response("Failed to create API key", &e)
        }
    }
}

/// The person a key made or rotated by `ctx` acts for, so that it ends with
/// them: the signed-in person (a dashboard session or an OAuth grant), or the
/// owner of the calling key. `None` for the master key, the dev bypass and a
/// calling key that belongs to the org. A calling key whose row is gone (its
/// org or app was deleted mid-request) is refused, since what it made would
/// belong to nobody and outlive everyone.
async fn acting_person(state: &AppState, ctx: Option<&KeyContext>) -> Result<Option<String>, axum::response::Response> {
    let Some(ctx) = ctx else { return Ok(None) };
    if let Some(user) = &ctx.user {
        return Ok(Some(user.user_id.clone()));
    }
    let Some(key_id) = ctx.key_id else { return Ok(None) };
    match state.db.get_api_key(&key_id).await {
        Ok(Some(key)) => Ok(key.owner_user_id),
        Ok(None) => Err((StatusCode::UNAUTHORIZED, Json(error_response("the calling API key no longer exists", 401))).into_response()),
        Err(e) => {
            error!(error = %e, "Failed to look up the calling key");
            Err((StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("could not look up the calling key", 500))).into_response())
        }
    }
}

/// GET /v1/keys — List API keys.
#[utoipa::path(
    get,
    path = "/v1/keys",
    responses(
        (status = 200, description = "API keys", body = ApiKeyListResponse),
    ),
    tag = "Admin"
)]
pub async fn list_api_keys(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;

    // Tenant scope: keys are listed within the active application. A hosted
    // master/platform context (app_id None) has no tenant → 403.
    let app_id = match key_ctx.as_ref().and_then(|c| c.app_id.as_deref()) {
        Some(a) => a,
        None => return forbidden_no_org(),
    };

    // Determine what the caller can see, scoped to the active app.
    let keys_result = if let Some(ref ctx) = key_ctx {
        if let Some(ref user) = ctx.user {
            // Session auth: admins see the whole app; members only their own keys.
            if ctx.permissions.contains(&Permission::KeyReadAny) {
                state.db.list_api_keys_for_app(app_id).await
            } else if ctx.permissions.contains(&Permission::KeyReadOwn) {
                state.db.list_api_keys_for_app(app_id).await.map(|keys| {
                    keys.into_iter()
                        .filter(|k| k.owner_user_id.as_deref() == Some(user.user_id.as_str()))
                        .collect()
                })
            } else {
                return (StatusCode::FORBIDDEN, Json(error_response("key:read:own permission required", 403))).into_response();
            }
        } else {
            // Bearer/master key path: all keys in the active app.
            state.db.list_api_keys_for_app(app_id).await
        }
    } else {
        // No auth context (dev mode) — keys in the active app.
        state.db.list_api_keys_for_app(app_id).await
    };

    match keys_result {
        Ok(keys) => {
            let data: Vec<ApiKeyInfo> = keys
                .into_iter()
                .map(|k| ApiKeyInfo {
                    id: k.id,
                    name: k.name,
                    prefix: k.key_prefix,
                    created_at: k.created_at,
                    expires_at: k.expires_at,
                    is_active: k.is_active,
                    token_quota: k.token_quota,
                    tokens_used: k.tokens_used,
                    rpm_limit: k.rpm_limit,
                    scopes: k.scopes,
                    webhook_url: k.webhook_url,
                    public_id: k.public_id,
                    app_id: k.app_id,
                })
                .collect();
            Json(ApiKeyListResponse { data }).into_response()
        }
        Err(e) => {
            internal_error_response("Failed to list API keys", &e)
        }
    }
}

/// DELETE /v1/keys/:id — Revoke an API key.
#[utoipa::path(
    delete,
    path = "/v1/keys/{id}",
    params(("id" = Uuid, Path, description = "API key ID")),
    responses(
        (status = 200, description = "Key revoked", body = RevokeKeyResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn revoke_api_key(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Tenant scope: require an org and only operate on keys in that org. A key
    // belonging to another org (or absent) is indistinguishable → 404.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => {}
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => return internal_error_response("Failed to revoke API key", &e),
    }
    // Check ownership for session-authed users
    if let Some(ref ctx) = key_ctx {
        if let Some(ref user) = ctx.user {
            if !ctx.permissions.contains(&Permission::KeyDeleteAny) {
                // Need KeyDeleteOwn + must own the key
                if ctx.permissions.contains(&Permission::KeyDeleteOwn) {
                    match state.db.get_api_key(&id).await {
                        Ok(Some(k)) if k.owner_user_id.as_deref() != Some(&user.user_id) => {
                            return (StatusCode::FORBIDDEN, Json(error_response("Forbidden", 403))).into_response();
                        }
                        Ok(None) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
                        Err(e) => return internal_error_response("Failed to revoke API key", &e),
                        _ => {}
                    }
                } else {
                    return (StatusCode::FORBIDDEN, Json(error_response("key:delete:own permission required", 403))).into_response();
                }
            }
        }
    }
    match state.db.revoke_api_key(&id).await {
        Ok(true) => {
            log_audit(state.db.clone(), key_ctx.as_ref(), "key.revoke", "api_key", &id.to_string(), None, None);
            (StatusCode::OK, Json(RevokeKeyResponse { revoked: true })).into_response()
        }
        Ok(false) => (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => {
            internal_error_response("Failed to revoke API key", &e)
        }
    }
}

/// GET /v1/keys/:id — Get a single API key by ID.
/// Live: `curl https://app.litegen.ai/api/v1/keys/{id} -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/keys/{id}",
    params(("id" = Uuid, Path, description = "API key ID")),
    responses(
        (status = 200, description = "API key detail", body = ApiKeyDetail),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn get_api_key_handler(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Tenant scope: require an org; never reveal another org's key (→ 404).
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    match state.db.get_api_key(&id).await {
        Ok(Some(key)) if key.org_id.as_deref() == Some(ctx_org) => {
            // Ownership check for session-authed users
            if let Some(ref ctx) = key_ctx {
                if let Some(ref user) = ctx.user {
                    if !ctx.permissions.contains(&Permission::KeyReadAny) {
                        if ctx.permissions.contains(&Permission::KeyReadOwn) {
                            if key.owner_user_id.as_deref() != Some(&user.user_id) {
                                return (StatusCode::FORBIDDEN, Json(error_response("Forbidden", 403))).into_response();
                            }
                        } else {
                            return (StatusCode::FORBIDDEN, Json(error_response("key:read:own permission required", 403))).into_response();
                        }
                    }
                }
            }
            let detail = ApiKeyDetail {
                id: key.id,
                name: key.name,
                key_prefix: key.key_prefix,
                created_at: key.created_at,
                expires_at: key.expires_at,
                is_active: key.is_active,
                token_quota: key.token_quota,
                tokens_used: key.tokens_used,
                rpm_limit: key.rpm_limit,
                scopes: key.scopes,
                webhook_url: key.webhook_url,
            };
            (StatusCode::OK, Json(serde_json::to_value(detail).unwrap())).into_response()
        }
        // None, or a key belonging to another org → 404 (don't reveal other orgs).
        Ok(_) => (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => internal_error_response("Failed to get API key", &e),
    }
}

/// PATCH /v1/keys/:id — Update an API key's quota/rpm/scopes/etc.
/// Live: `curl -X PATCH https://app.litegen.ai/api/v1/keys/{id} -H "Authorization: Bearer sk_live_..." -d '{"rpm_limit":120}'`
#[utoipa::path(
    patch,
    path = "/v1/keys/{id}",
    params(("id" = Uuid, Path, description = "API key ID")),
    request_body = UpdateApiKeyRequest,
    responses(
        (status = 200, description = "Updated API key", body = ApiKeyDetail),
        (status = 400, description = "An unknown scope; `invalid_limits` for an `rpm_limit` of 0 (to stop a key, block it); or `invalid_webhook_url`: a `webhook_url` the key may not use (a public address unless, in single-tenant mode, the key's owner is an Owner or Admin of the deployment's org, or it has none)", body = ErrorResponse),
        (status = 403, description = "`forbidden`: the caller may not edit this key, or grant a scope it lists; or the key's owner can't hold one (`admin` unless their role can grant it, `generate` for a Viewer), since a key acts for its owner. The key is unchanged.", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn patch_api_key_handler(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateApiKeyRequest>,
) -> impl IntoResponse {
    use crate::auth::permissions::Permission;
    // Tenant scope: require an org; a key in another org (or absent) → 404.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };
    let existing = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => return internal_error_response("Failed to update API key", &e),
    };
    // Ownership check for session-authed users
    if let Some(ref ctx) = key_ctx {
        if let Some(ref user) = ctx.user {
            if !ctx.permissions.contains(&Permission::KeyWriteAny) {
                if ctx.permissions.contains(&Permission::KeyWriteOwn) {
                    match state.db.get_api_key(&id).await {
                        Ok(Some(k)) if k.owner_user_id.as_deref() != Some(&user.user_id) => {
                            return (StatusCode::FORBIDDEN, Json(error_response("Forbidden", 403))).into_response();
                        }
                        Ok(None) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
                        Err(e) => return internal_error_response("Failed to update API key", &e),
                        _ => {}
                    }
                } else {
                    return (StatusCode::FORBIDDEN, Json(error_response("key:write:own permission required", 403))).into_response();
                }
            }
        }
    }
    // The same privilege check as creation: without it a Member could create a
    // `generate,read` key and then edit it to `admin`.
    if let (Some(ctx), Some(scopes)) = (key_ctx.as_ref(), req.scopes.as_deref()) {
        if let Err(resp) = crate::api::middleware::validate_grant(ctx, scopes) {
            return resp;
        }
    }
    // And the key's own owner must be able to hold what it's given: a key acts
    // for its owner, so `admin` on a Member's key, or `generate` on a
    // Viewer's, would be dropped at every request, an edit that answers 200
    // and does nothing.
    if let Some(scopes) = req.scopes.as_deref() {
        if let Err(resp) = crate::api::middleware::validate_owner_can_hold(&state, &existing, scopes).await {
            return resp;
        }
    }
    // SSRF guard: the rule follows the key's owner, whoever edits it
    // (SEC-STWEBHOOK), and holds every key to public addresses when hosted.
    if let Some(Some(wh)) = req.webhook_url.as_ref() {
        if let Err(resp) = validate_tenant_webhook_url(&state, wh, existing.owner_user_id.as_deref()).await {
            return resp;
        }
    }
    if let Err(resp) = refuse_zero_rpm_limit(req.rpm_limit.flatten()) {
        return resp;
    }
    match state.db.update_api_key(&id, &req).await {
        Ok(Some(key)) => {
            let detail = ApiKeyDetail {
                id: key.id,
                name: key.name,
                key_prefix: key.key_prefix,
                created_at: key.created_at,
                expires_at: key.expires_at,
                is_active: key.is_active,
                token_quota: key.token_quota,
                tokens_used: key.tokens_used,
                rpm_limit: key.rpm_limit,
                scopes: key.scopes,
                webhook_url: key.webhook_url,
            };
            log_audit(
                state.db.clone(),
                key_ctx.as_ref(),
                "key.update",
                "api_key",
                &id.to_string(),
                None,
                serde_json::to_value(&detail).ok(),
            );
            (StatusCode::OK, Json(serde_json::to_value(detail).unwrap())).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => internal_error_response("Failed to update API key", &e),
    }
}

/// POST /v1/keys/{id}/rotate — Issue a new secret for an existing key in place.
/// Keeps the same row id and all settings; the new `sk_live_` secret is returned once.
/// Live: `curl -X POST https://app.litegen.ai/api/v1/keys/{id}/rotate -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/rotate",
    params(("id" = Uuid, Path, description = "API key ID")),
    responses(
        (status = 200, description = "Rotated key with the new one-time secret", body = crate::types::RotatedKeyResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn rotate_api_key(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Path(id): Path<Uuid>,
) -> impl IntoResponse {
    // Tenant scope: require an org; a key in another org (or absent) → 404.
    let ctx_org = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return forbidden_no_org(),
    };

    // 1. Fetch the existing key and verify it belongs to the caller's org.
    let existing = match state.db.get_api_key(&id).await {
        Ok(Some(k)) if k.org_id.as_deref() == Some(ctx_org) => k,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => {
            return internal_error_response("Failed to fetch key for rotate", &e);
        }
    };

    // Rotation mints a new working secret — gate it like patch/revoke: session
    // users need key:write:any, or key:write:own on a key they own. (Without
    // this, any session — including a read-only Viewer — could rotate any key
    // in the org, since all sessions carry the Admin scope.)
    use crate::auth::permissions::Permission;
    if let Err(resp) = authorize_key_for_session(
        key_ctx.as_ref(), &existing,
        Permission::KeyWriteAny, Permission::KeyWriteOwn, "key:write:own",
    ) {
        return resp;
    }

    // Whoever receives the new secret holds the only one that works, so the
    // key acts for them from now on and ends when they leave, as a key they
    // made would (`resolve_db_key`). The master key, the dev bypass and a key
    // that belongs to the org act for the deployment: the key keeps its owner.
    let new_owner = match acting_person(&state, key_ctx.as_ref()).await {
        Ok(owner) => owner,
        Err(resp) => return resp,
    };

    // 2. Mint a fresh id/secret pair and update the same row in place.
    let kp = crate::auth::secrets::generate_key_pair();
    let rotated = match state.db.rotate_api_key(&id, &kp.public_id, &kp.secret_hash, &kp.prefix, new_owner.as_deref()).await {
        Ok(Some(k)) => k,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(error_response("Key not found", 404))).into_response(),
        Err(e) => {
            return internal_error_response("Failed to rotate key", &e);
        }
    };

    log_audit(
        state.db.clone(),
        key_ctx.as_ref(),
        "key.rotate",
        "api_key",
        &id.to_string(),
        None,
        serde_json::to_value(serde_json::json!({ "public_id": kp.public_id })).ok(),
    );

    // 3. Return the new secret (only time it's visible).
    let body = crate::types::RotatedKeyResponse {
        id: rotated.id,
        public_id: kp.public_id,
        key: kp.secret,
        prefix: rotated.key_prefix,
        name: rotated.name,
        scopes: rotated.scopes,
        token_quota: rotated.token_quota,
        rpm_limit: rotated.rpm_limit,
        webhook_url: rotated.webhook_url,
        expires_at: rotated.expires_at,
    };
    (StatusCode::OK, Json(serde_json::to_value(body).unwrap())).into_response()
}

/// Enforce a key-scoped permission boundary for SESSION (cookie) users on a
/// single key. Bearer/master principals (`ctx.user` is None) are not
/// permission-gated here — they are scope+org gated upstream — matching the
/// pattern in `patch_api_key_handler`/`revoke_api_key`. `any_label` is the
/// permission string used in the 403 message.
pub(super) fn authorize_key_for_session(
    key_ctx: Option<&KeyContext>,
    key: &crate::types::ApiKey,
    any_perm: crate::auth::permissions::Permission,
    own_perm: crate::auth::permissions::Permission,
    any_label: &str,
) -> Result<(), axum::response::Response> {
    let Some(ctx) = key_ctx else { return Ok(()) };
    let Some(user) = ctx.user.as_ref() else { return Ok(()) };
    if ctx.permissions.contains(&any_perm) {
        return Ok(());
    }
    if ctx.permissions.contains(&own_perm)
        && key.owner_user_id.as_deref() == Some(user.user_id.as_str())
    {
        return Ok(());
    }
    Err(forbidden_perm_resp(any_label))
}

#[cfg(test)]
mod key_endpoint_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;
    use crate::db::sqlite::SqliteDatabase;
    use crate::capabilities::CapabilityRegistry;
    use crate::config::{AppConfig, CacheGlobalConfig};
    use crate::proxy::cache::GenerationCache;
    use crate::proxy::registry::ProviderRegistry;
    use crate::proxy::router::ProxyRouter;
    use crate::proxy::storage::LocalStore;
    use crate::proxy::materializer::{Materializer, MaterializeError, TempStorage};
    use crate::api::middleware::rate_limit::RateLimiter;
    use bytes::Bytes;

    struct NoopStorage;

    #[async_trait::async_trait]
    impl TempStorage for NoopStorage {
        async fn put(&self, key: &str, _bytes: Bytes, _ct: &str) -> Result<String, MaterializeError> {
            Ok(format!("local://{}", key))
        }
        async fn delete(&self, _key: &str) -> Result<(), MaterializeError> { Ok(()) }
    }

    async fn build_test_state() -> Arc<AppState> {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let registry = Arc::new(ProviderRegistry::new());
        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let image_store = Arc::new(LocalStore);
        let router = Arc::new(ProxyRouter::new(registry, cache, config, image_store));
        let materializer = Arc::new(Materializer::new(
            Arc::new(NoopStorage), reqwest::Client::new(),
        ));
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop(); p.push("models");
        let cap_registry = Arc::new(
            CapabilityRegistry::from_dir(&p).expect("load shipped models")
        );
        Arc::new(AppState {
            router, db, master_key: None, registry: cap_registry, materializer,
            rate_limiter: Arc::new(RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(64)),

            oauth: crate::auth::oauth::OAuthConfig::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: crate::config::DevFlags::default(),
            allow_password: true,
        })
    }

    /// Build a minimal admin-only test router. Applies auth_middleware so the
    /// single-tenant default org/app is set in the KeyContext (required by the
    /// tenant-scoped key endpoints); master_key = None → all scopes allowed.
    fn build_keys_router(state: Arc<AppState>) -> axum::Router {
        use axum::routing::{delete, get, patch, post};
        use axum::middleware;
        use crate::api::middleware::auth_middleware;
        let auth_state = state.clone();
        axum::Router::new()
            .route("/v1/keys", post(create_api_key))
            .route("/v1/keys", get(list_api_keys))
            .route("/v1/keys/{id}", delete(revoke_api_key))
            .route("/v1/keys/{id}", get(get_api_key_handler))
            .route("/v1/keys/{id}", patch(patch_api_key_handler))
            .layer(middleware::from_fn(move |req: axum::extract::Request, next: middleware::Next| {
                let s = auth_state.clone();
                async move {
                    let headers = req.headers().clone();
                    auth_middleware(headers, s, req, next).await
                }
            }))
            .with_state(state)
    }

    #[tokio::test]
    async fn create_with_quota_and_get_by_id_roundtrip() {
        let state = build_test_state().await;
        let app = build_keys_router(state);

        // POST /v1/keys with quota fields
        let body = serde_json::to_vec(&serde_json::json!({
            "name": "test-key",
            "token_quota": 5.0,
            "rpm_limit": 10,
            "scopes": "generate"
        })).unwrap();

        let req = Request::builder()
            .method("POST").uri("/v1/keys")
            .header("content-type", "application/json")
            .body(Body::from(body)).unwrap();

        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED, "POST /v1/keys should return 201");

        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(created["token_quota"], 5.0, "token_quota should be 5.0");
        assert_eq!(created["rpm_limit"], 10, "rpm_limit should be 10");
        assert_eq!(created["scopes"], "generate", "scopes should be 'generate'");

        // GET /v1/keys to extract the ID
        let req = Request::builder()
            .method("GET").uri("/v1/keys")
            .body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let list: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = list["data"][0]["id"].as_str().unwrap().to_string();

        // GET /v1/keys/{id}
        let req = Request::builder()
            .method("GET").uri(format!("/v1/keys/{}", id))
            .body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "GET /v1/keys/{{id}} should return 200");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let detail: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(detail["token_quota"], 5.0, "get-by-id should return token_quota");
        assert_eq!(detail["scopes"], "generate", "get-by-id should return scopes");
    }

    #[tokio::test]
    async fn patch_quota_updates_value() {
        let state = build_test_state().await;
        let app = build_keys_router(state);

        // Create key
        let body = serde_json::to_vec(&serde_json::json!({"name": "patch-test"})).unwrap();
        let req = Request::builder().method("POST").uri("/v1/keys")
            .header("content-type", "application/json").body(Body::from(body)).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);

        // Get the ID
        let req = Request::builder().method("GET").uri("/v1/keys").body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let list: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = list["data"][0]["id"].as_str().unwrap().to_string();

        // PATCH quota
        let patch_body = serde_json::to_vec(&serde_json::json!({"token_quota": 20.0})).unwrap();
        let req = Request::builder().method("PATCH").uri(format!("/v1/keys/{}", id))
            .header("content-type", "application/json").body(Body::from(patch_body)).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "PATCH should return 200");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let patched: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(patched["token_quota"], 20.0, "token_quota should be updated to 20.0");
    }

    #[tokio::test]
    async fn get_nonexistent_key_returns_404() {
        let state = build_test_state().await;
        let app = build_keys_router(state);

        let req = Request::builder()
            .method("GET")
            .uri("/v1/keys/00000000-0000-0000-0000-000000000000")
            .body(Body::empty()).unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "GET nonexistent key should return 404");
    }
}
