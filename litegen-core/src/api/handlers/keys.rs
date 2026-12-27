use super::*;
use crate::api::audit::{audit, Change};
use crate::api::errors::{error, field_error, internal, missing_permission};
use crate::api::middleware::{is_platform_admin, no_active_org_response};
use crate::api::names::Names;
use crate::api::narrow::{self, said};
use crate::api::pagination::{rows_between, RowsQuery};
use crate::auth::permissions::Permission;
use crate::db::{ApiKeyFilter, KeySwitch, Named, NewApiKey};
use crate::management::types::{EntityType, LimitsInput};
use axum::response::Response;

/// An `rpm_limit` must be at least 1, a key's as a budget's (sweep of
/// 2026-11-16): a key limited to 0 requests a minute answered every request
/// 429, forever, and many APIs read 0 as "no limit". To stop a key, block it.
/// The one check behind the key routes and the limits API.
pub(crate) fn refuse_zero_rpm_limit(field: &str, rpm_limit: Option<u32>) -> Result<(), Response> {
    if rpm_limit == Some(0) {
        let message = format!("{field} must be at least 1 (0 would refuse every request; to stop a key, block it)");
        return Err(field_error(StatusCode::BAD_REQUEST, "invalid_limits", &message, Some(field)));
    }
    Ok(())
}

/// A spending cap, named `field`, is a number of dollars: 0 lets nothing be spent, and less than that, or no number at
/// all, says nothing. The one check behind the key routes and the limits API.
pub(crate) fn refuse_bad_amount(field: &str, usd: Option<f64>) -> Result<(), Response> {
    if usd.is_some_and(|usd| !usd.is_finite() || usd < 0.0) {
        return Err(field_error(StatusCode::BAD_REQUEST, "invalid_limits", &format!("{field} must be a number of dollars, 0 or more"), Some(field)));
    }
    Ok(())
}

/// A key whose expiry has passed never works: its first request would be
/// refused, with nothing to say that its maker mistyped the year.
fn refuse_past_expiry(expires_at: Option<chrono::DateTime<chrono::Utc>>) -> Result<(), Response> {
    if expires_at.is_some_and(|at| at <= chrono::Utc::now()) {
        let message = "expires_at has passed, so the key would not work: name a time to come, or null for none (to stop a key, block or revoke it)";
        return Err(field_error(StatusCode::BAD_REQUEST, "invalid_expires_at", message, Some("expires_at")));
    }
    Ok(())
}

/// What `key` is called, for an entry about something that was done to it.
pub(crate) fn named(key: &ApiKey) -> serde_json::Value {
    serde_json::json!({ "name": key.name, "public_id": key.public_id })
}

pub(super) fn key_not_found() -> Response {
    error(StatusCode::NOT_FOUND, "key_not_found", "API key not found")
}

/// The key `id`, when it is one of the caller's organization's. Another org's looks like one that doesn't exist.
async fn key_of_callers_org(state: &AppState, key_ctx: Option<&KeyContext>, id: &Uuid) -> Result<ApiKey, Response> {
    let org_id = key_ctx.and_then(|c| c.org_id.as_deref()).ok_or_else(no_active_org_response)?;
    match state.db.get_api_key(id).await {
        Ok(Some(key)) if key.org_id.as_deref() == Some(org_id) => Ok(key),
        Ok(_) => Err(key_not_found()),
        Err(e) => Err(internal(&e)),
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct CreateApiKeyRequest {
    /// A name to tell the key by.
    #[schema(max_length = 256)]
    pub name: String,
    /// USD budget cap; None = unlimited.
    #[serde(default)]
    pub token_quota: Option<f64>,
    /// Requests-per-minute cap, at least 1 (`400 invalid_limits` for 0: to
    /// stop a key, block it); None = unlimited.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub rpm_limit: Option<u32>,
    /// What the key may do ([`crate::types::key_scopes`]); [`DEFAULT_SCOPES`]
    /// when left out.
    #[serde(default, deserialize_with = "crate::types::key_scopes")]
    #[schema(schema_with = crate::types::new_key_scopes, required = false)]
    pub scopes: Option<String>,
    /// Webhook URL for async callbacks; `""` or none sets no webhook.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub webhook_url: Option<String>,
    /// When the key stops working. Left out, never.
    #[serde(default)]
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Limits the key has from its first request on, as `PUT
    /// /v1/keys/{id}/limits` takes them: a budget for a day or a month, the models
    /// it may use, how many requests at once. Limits that are refused make no key.
    #[serde(default)]
    pub limits: Option<LimitsInput>,
}

/// The scopes of a key whose maker names none.
const DEFAULT_SCOPES: &str = "generate,read";

/// Whether `url` is a whole `http` or `https` address, wherever that is.
fn is_on_the_web(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

/// SSRF guard for a key's webhook URL, which the server POSTs to (poller +
/// test-webhook). A URL on a private, loopback or link-local address (e.g.
/// the cloud metadata endpoint) is allowed only for a key that may reach the
/// deployment's network (`may_reach_inside`, SEC-STWEBHOOK): in hosted mode
/// none; in single-tenant mode a key with no owner, or one whose owner is an
/// active Owner or Admin of the deployment's org, or every key when
/// `webhooks.internal_targets` is `everyone`. `owner` is the key's owner, or
/// the person a new key will belong to. `Ok(true)`: the key may reach inside,
/// so any address passes; `Ok(false)`: it may not, and the URL is public (or
/// empty). `Err` is the response to send instead: a 400 for a URL that is no
/// address on the web, or one the key may not use, a 500 when the owner can't be
/// looked up.
pub(super) async fn validate_tenant_webhook_url(state: &AppState, url: &str, owner: Option<&str>) -> Result<bool, Response> {
    if !url.is_empty() && !is_on_the_web(url) {
        let message = "webhook_url must be a whole http or https address, such as https://example.com/hook";
        return Err(field_error(StatusCode::BAD_REQUEST, "invalid_webhook_url", message, Some("webhook_url")));
    }
    // Whether this key's webhook may reach the deployment's own network
    // (SEC-STWEBHOOK); every other key's is held to public addresses.
    let inside = crate::proxy::webhook::may_reach_inside(&*state.db, state.mode, state.router.config.webhooks.internal_targets, owner)
        .await
        .map_err(|e| internal(&e))?;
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
        return Err(error(StatusCode::BAD_REQUEST, "invalid_webhook_url", &format!("webhook_url is not allowed: {reason}{whose}")));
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
        (status = 400, description = "An unknown scope; `invalid_limits` for an `rpm_limit` of 0 (to stop a key, block it), a `token_quota` below 0, or `limits` that can't be; `unknown_model` in their `allowed_models`; `invalid_expires_at`: an `expires_at` that has passed; or `invalid_webhook_url`: a `webhook_url` that is no http or https address, or one this key may not use. It must be a public address unless, in single-tenant mode, the key is the deployment's own (made with the master key, or by an Owner or Admin of its org; `webhooks.internal_targets`)", body = ErrorResponse),
        (status = 403, description = "`forbidden`: a scope the caller may not grant. An Owner, an Admin, the master key and a key with the `admin` scope grant every scope; a Member, `generate` and `read`. `forbidden_permission`: a Viewer makes no keys. `no_active_org`: the caller acts in no organization", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn create_api_key(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiJson(request): ApiJson<CreateApiKeyRequest>,
) -> Response {
    // Session-auth users need KeyWriteOwn or KeyWriteAny; Bearer/master key passes through
    if key_ctx.as_ref().is_some_and(|c| c.user.is_some() && !c.permissions.contains(&Permission::KeyWriteOwn) && !c.permissions.contains(&Permission::KeyWriteAny)) {
        return missing_permission("key:write:own");
    }

    // Tenant scope: a key is always issued into a specific org + app. A hosted
    // master/platform context (org_id None) cannot mint tenant keys → 403.
    let tenant = key_ctx.as_ref().and_then(|c| c.org_id.as_deref().zip(c.app_id.as_deref()));
    let Some((org_id, app_id)) = tenant else { return no_active_org_response() };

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

    // Privilege check: a key never gets a scope whoever makes it may not
    // grant. In particular the `admin` scope bypasses permission gates on the
    // Bearer path, so a Member (or a key without it) must not be able to mint
    // an admin-scope key. Reject unknown scope tokens too, so a typo is a 400
    // rather than a silently dropped (and thus missing) scope.
    let scopes = request.scopes.as_deref().unwrap_or(DEFAULT_SCOPES);
    if let Some(ref ctx) = key_ctx {
        if let Err(resp) = crate::api::middleware::validate_grant(ctx, scopes) {
            return resp;
        }
    }

    let refused = refuse_zero_rpm_limit("rpm_limit", request.rpm_limit).and_then(|()| refuse_bad_amount("token_quota", request.token_quota));
    if let Err(resp) = refused.and_then(|()| refuse_past_expiry(request.expires_at)) {
        return resp;
    }
    let limits = match &request.limits {
        None => None,
        Some(sent) => {
            use super::management::{limits, store};
            if let Err(resp) = store(&state).and_then(|_| limits::validate_input(&state, EntityType::Key, Some(org_id), sent, "limits.")) {
                return resp;
            }
            Some(limits::starting(sent, chrono::Utc::now()))
        }
    };

    // Mint a pk_live_/sk_live_ id+secret pair. The secret_hash is what auth looks up.
    let kp = crate::auth::secrets::generate_key_pair();

    let new = NewApiKey {
        org_id,
        app_id,
        public_id: &kp.public_id,
        name: &request.name,
        key_hash: &kp.secret_hash,
        key_prefix: &kp.prefix,
        token_quota: request.token_quota,
        rpm_limit: request.rpm_limit,
        scopes,
        webhook_url: request.webhook_url.as_deref(),
        expires_at: request.expires_at,
        owner_user_id: owner_user_id.as_deref(),
        limits: limits.as_ref().map(|(limits, ends)| (limits, *ends)),
    };
    let key = match state.db.make_api_key(&new).await {
        Ok(key) => key,
        Err(e) => return internal(&e),
    };
    let mut after = serde_json::json!({ "name": key.name, "scopes": key.scopes, "token_quota": key.token_quota, "rpm_limit": key.rpm_limit });
    if let Some((limits, _)) = &limits {
        after["limits"] = serde_json::json!(limits);
    }
    audit(&state, key_ctx.as_ref(), None, "key.create", "api_key", &key.id.to_string(), Some(after));
    let made = ApiKeyCreatedResponse {
        id: key.id,
        public_id: kp.public_id,
        key: kp.secret,
        prefix: kp.prefix,
        name: key.name,
        created_at: key.created_at,
        token_quota: key.token_quota,
        rpm_limit: key.rpm_limit,
        scopes: key.scopes,
    };
    (StatusCode::CREATED, Json(made)).into_response()
}

/// The person a key made or rotated by `ctx` acts for, so that it ends with
/// them: the signed-in person (a dashboard session or an OAuth grant), or the
/// owner of the calling key. `None` for the master key, the dev bypass and a
/// calling key that belongs to the org. A calling key whose row is gone (its
/// org or app was deleted mid-request) is refused, since what it made would
/// belong to nobody and outlive everyone.
async fn acting_person(state: &AppState, ctx: Option<&KeyContext>) -> Result<Option<String>, Response> {
    let Some(ctx) = ctx else { return Ok(None) };
    if let Some(user) = &ctx.user {
        return Ok(Some(user.user_id.clone()));
    }
    let Some(key_id) = ctx.key_id else { return Ok(None) };
    match state.db.get_api_key(&key_id).await {
        Ok(Some(key)) => Ok(key.owner_user_id),
        Ok(None) => Err(error(StatusCode::UNAUTHORIZED, "authentication_error", "the calling API key no longer exists")),
        Err(e) => Err(internal(&e)),
    }
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct KeysQuery {
    /// Only keys with this in their name, their public id or what is shown of their secret (`prefix`), in any case
    pub q: Option<String>,
    /// Only keys of this status, of which the `active` ones work
    #[param(value_type = KeyStatus, inline, required = false)]
    pub status: Option<String>,
}

/// GET /v1/keys — List API keys: whose each is, and when it was last used.
#[utoipa::path(
    get,
    path = "/v1/keys",
    params(RowsQuery, KeysQuery),
    responses(
        (status = 200, description = "API keys, the newest first", body = ApiKeyListResponse),
        (status = 400, description = "`invalid_status`: no key has that status; the message lists them", body = ErrorResponse),
        (status = 403, description = "`forbidden_permission`: a role that reads no keys. `no_active_org`: the caller acts in no organization", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn list_api_keys(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiQuery(rows): ApiQuery<RowsQuery>,
    ApiQuery(query): ApiQuery<KeysQuery>,
) -> Response {
    // Tenant scope: keys are listed within the active application. A hosted
    // master/platform context (app_id None) has no tenant → 403.
    let Some(app_id) = key_ctx.as_ref().and_then(|c| c.app_id.as_deref()) else { return no_active_org_response() };

    // An API key and the master key see every key of the app, and so do people
    // who may read any; a Member sees their own.
    let only_of = match key_ctx.as_ref().and_then(|c| c.user.as_ref().map(|u| (c, u))) {
        Some((ctx, _)) if ctx.permissions.contains(&Permission::KeyReadAny) => None,
        Some((ctx, user)) if ctx.permissions.contains(&Permission::KeyReadOwn) => Some(user.user_id.as_str()),
        Some(_) => return missing_permission("key:read:own"),
        None => None,
    };
    let status = match narrow::key_status(said(&query.status)) {
        Ok(status) => status,
        Err(resp) => return resp,
    };
    let filter = ApiKeyFilter { owner: only_of, q: said(&query.q), status };
    let (page, most) = rows.page();
    let found = async {
        let (keys, total) = state.db.list_api_keys_for_app(app_id, &filter, page, most).await?;
        let names = Names::told(&*state.db, key_ctx.as_ref(), key_ctx.as_ref().and_then(|c| c.org_id.as_deref()));
        let owners = names.of(Named::Person, keys.iter().map(|key| key.owner_user_id.as_deref())).await?;
        Ok::<_, sqlx::Error>((keys, owners, total))
    };
    match found.await {
        // An `ApiKeyListResponse`.
        Ok((keys, owners, total)) => {
            let row = |key: ListedApiKey| {
                let owner = key.owner_user_id.clone().map(|user_id| ApiKeyOwner { email: owners.get(&user_id).cloned(), user_id });
                ApiKeyInfo::of(key, owner)
            };
            rows_between(r#"{"data":"#, keys.into_iter().map(row), "}", total, (page, most))
        }
        Err(e) => internal(&e),
    }
}

/// DELETE /v1/keys/:id — Revoke an API key for good. To stop one for a while, block it. The master key may revoke any
/// organization's key.
#[utoipa::path(
    delete,
    path = "/v1/keys/{id}",
    params(("id" = Uuid, Path, description = "API key ID")),
    responses(
        (status = 200, description = "Key revoked: it never works again, and nothing switches it back on (`409 key_revoked`)", body = RevokeKeyResponse),
        (status = 403, description = "`forbidden_permission`: not a key the caller may revoke", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn revoke_api_key(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Response {
    // Whoever runs the gateway ends a stolen key in any org, as they may block it there.
    let found = match key_ctx.as_ref() {
        Some(ctx) if is_platform_admin(ctx) => match state.db.get_api_key(&id).await {
            Ok(key) => key.ok_or_else(key_not_found),
            Err(e) => Err(internal(&e)),
        },
        ctx => key_of_callers_org(&state, ctx, &id).await,
    };
    let key = match found {
        Ok(key) => key,
        Err(resp) => return resp,
    };
    if let Err(resp) = authorize_key_for_session(key_ctx.as_ref(), &key, Permission::KeyDeleteAny, Permission::KeyDeleteOwn, "key:delete:own") {
        return resp;
    }
    match state.db.revoke_api_key(&id).await {
        Ok(true) => {
            audit(&state, key_ctx.as_ref(), key.org_id.as_deref(), "key.revoke", "api_key", &id.to_string(), Change::of(named(&key)));
            Json(RevokeKeyResponse { revoked: true }).into_response()
        }
        Ok(false) => key_not_found(),
        Err(e) => internal(&e),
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
        (status = 403, description = "`forbidden_permission`: not a key the caller may read", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn get_api_key_handler(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Response {
    let key = match key_of_callers_org(&state, key_ctx.as_ref(), &id).await {
        Ok(key) => key,
        Err(resp) => return resp,
    };
    if let Err(resp) = authorize_key_for_session(key_ctx.as_ref(), &key, Permission::KeyReadAny, Permission::KeyReadOwn, "key:read:own") {
        return resp;
    }
    Json(ApiKeyDetail::from(key)).into_response()
}

/// PATCH /v1/keys/:id — Update an API key's quota/rpm/scopes/etc.
/// Live: `curl -X PATCH https://app.litegen.ai/api/v1/keys/{id} -H "Authorization: Bearer sk_live_..." -H "Content-Type: application/json" -d '{"rpm_limit":120}'`
#[utoipa::path(
    patch,
    path = "/v1/keys/{id}",
    params(("id" = Uuid, Path, description = "API key ID")),
    request_body = UpdateApiKeyRequest,
    responses(
        (status = 200, description = "Updated API key", body = ApiKeyDetail),
        (status = 400, description = "An unknown scope; `invalid_limits` for an `rpm_limit` of 0 (to stop a key, block it) or a `token_quota` below 0; `invalid_expires_at`: a new `expires_at` that has passed; or `invalid_webhook_url`: a new `webhook_url` that is no http or https address, or one the key may not use (a public address unless, in single-tenant mode, the key's owner is an Owner or Admin of the deployment's org, or it has none)", body = ErrorResponse),
        (status = 403, description = "`forbidden_permission`: not a key the caller may edit; `forbidden`: they may not grant a scope it lists, or the key's owner can't hold one (`admin` unless their role can grant it, `generate` for a Viewer), since a key acts for its owner; `blocked_by_another`: `is_active: true` for a key of the caller's own that somebody else blocked, unless the caller is the organization's Owner. The key is unchanged.", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
        (status = 409, description = "`key_revoked`: `is_active: true` for a key that was revoked, which nothing undoes. The key is unchanged.", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn patch_api_key_handler(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UpdateApiKeyRequest>,
) -> Response {
    let existing = match key_of_callers_org(&state, key_ctx.as_ref(), &id).await {
        Ok(key) => key,
        Err(resp) => return resp,
    };
    if let Err(resp) = authorize_key_for_session(key_ctx.as_ref(), &existing, Permission::KeyWriteAny, Permission::KeyWriteOwn, "key:write:own") {
        return resp;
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
    // One from before that is no address at all reaches nothing, and may come
    // back with whatever else is changed.
    let as_it_was = |wh: &&Option<String>| **wh == existing.webhook_url && wh.as_deref().is_some_and(|wh| !is_on_the_web(wh));
    if let Some(Some(wh)) = req.webhook_url.as_ref().filter(|wh| !as_it_was(wh)) {
        if let Err(resp) = validate_tenant_webhook_url(&state, wh, existing.owner_user_id.as_deref()).await {
            return resp;
        }
    }
    let refused = refuse_zero_rpm_limit("rpm_limit", req.rpm_limit.flatten()).and_then(|()| refuse_bad_amount("token_quota", req.token_quota.flatten()));
    if let Err(resp) = refused.and_then(|()| refuse_past_expiry(req.expires_at.flatten().filter(|at| Some(*at) != existing.expires_at))) {
        return resp;
    }
    // On or off first: a refusal there leaves the rest as it was.
    if let Some(on) = req.is_active {
        if let Err(resp) = switch_key(&state, key_ctx.as_ref(), &id, on).await {
            return resp;
        }
    }
    match state.db.update_api_key(&id, &req).await {
        Ok(Some(key)) => {
            let (was, detail) = (ApiKeyDetail::from(existing), ApiKeyDetail::from(key));
            let change = Change { before: serde_json::to_value(&was).ok(), after: serde_json::to_value(&detail).ok() };
            audit(&state, key_ctx.as_ref(), None, "key.update", "api_key", &id.to_string(), change);
            Json(detail).into_response()
        }
        Ok(None) => key_not_found(),
        Err(e) => internal(&e),
    }
}

/// Switch the key `id` on or off for `ctx`, who may write it: what a PATCH's `is_active`, a block and an unblock all do.
/// A revoked key stays off, and a person can't lift a block somebody else made on their own key, unless they are its
/// organization's Owner.
pub(crate) async fn switch_key(state: &AppState, ctx: Option<&KeyContext>, id: &Uuid, on: bool) -> Result<(), Response> {
    // Whose block it is: a person's, whichever key or session they act through; a key's that belongs to its org; or
    // the master key's.
    let by = match acting_person(state, ctx).await? {
        Some(person) => person,
        None => ctx.and_then(|c| c.key_id).map_or_else(|| "master-key".to_string(), |id| id.to_string()),
    };
    // A block from before blocks were signed is anyone's to lift who may write every key of the org.
    let any = ctx.is_none_or(|c| c.user.is_none() || c.permissions.contains(&Permission::KeyWriteAny));
    match state.db.switch_api_key(id, on, &by, any).await {
        Ok(Some(KeySwitch::Done)) => Ok(()),
        Ok(Some(KeySwitch::Revoked)) => Err(key_revoked()),
        Ok(Some(KeySwitch::BlockedByAnother)) => {
            Err(error(StatusCode::FORBIDDEN, "blocked_by_another", "Somebody else blocked your key, so you can't unblock it yourself: ask the Owner or an Admin of its organization"))
        }
        Ok(None) => Err(key_not_found()),
        Err(e) => Err(internal(&e)),
    }
}

fn key_revoked() -> Response {
    error(StatusCode::CONFLICT, "key_revoked", "This key was revoked, which can't be undone: make a new one")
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
        (status = 403, description = "`forbidden_permission`: not a key the caller may rotate", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
        (status = 409, description = "`key_revoked`: the key was revoked, so it gets no new secret", body = ErrorResponse),
    ),
    tag = "Admin"
)]
pub async fn rotate_api_key(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Response {
    let existing = match key_of_callers_org(&state, key_ctx.as_ref(), &id).await {
        Ok(key) => key,
        Err(resp) => return resp,
    };

    // Rotation mints a new working secret — gate it like patch/revoke: session
    // users need key:write:any, or key:write:own on a key they own. (Without
    // this, any session — including a read-only Viewer — could rotate any key
    // in the org, since all sessions carry the Admin scope.)
    if let Err(resp) = authorize_key_for_session(key_ctx.as_ref(), &existing, Permission::KeyWriteAny, Permission::KeyWriteOwn, "key:write:own") {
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

    // Mint a fresh id/secret pair and update the same row in place.
    let kp = crate::auth::secrets::generate_key_pair();
    let rotated = match state.db.rotate_api_key(&id, &kp.public_id, &kp.secret_hash, &kp.prefix, new_owner.as_deref()).await {
        Ok(Some(k)) => k,
        // Nothing to write to: a revoked key takes no new secret, or it is gone.
        Ok(None) => {
            return match state.db.get_api_key(&id).await {
                Ok(Some(k)) if k.revoked_at.is_some() => key_revoked(),
                Ok(_) => key_not_found(),
                Err(e) => internal(&e),
            }
        }
        Err(e) => return internal(&e),
    };
    let change = Change { before: Some(named(&existing)), after: Some(serde_json::json!({ "public_id": kp.public_id })) };
    audit(&state, key_ctx.as_ref(), None, "key.rotate", "api_key", &id.to_string(), change);

    // The new secret, the only time it's visible.
    Json(crate::types::RotatedKeyResponse {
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
    })
    .into_response()
}

/// Enforce a key-scoped permission boundary for SESSION (cookie) users on a
/// single key: one they own with `own_perm`, any with `any_perm`. Bearer/master
/// principals (`ctx.user` is None) are not permission-gated here — they are
/// scope+org gated upstream. `any_label` is the permission named in the 403.
pub(super) fn authorize_key_for_session(
    key_ctx: Option<&KeyContext>,
    key: &crate::types::ApiKey,
    any_perm: Permission,
    own_perm: Permission,
    any_label: &str,
) -> Result<(), Response> {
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
    Err(missing_permission(any_label))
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
    use crate::proxy::materializer::Materializer;
    use crate::api::middleware::rate_limit::RateLimiter;

    async fn build_test_state() -> Arc<AppState> {
        let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.expect("in-memory db"));
        let registry = Arc::new(ProviderRegistry::new());
        let config = Arc::new(AppConfig::default());
        let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
        let router = Arc::new(ProxyRouter::new(registry, cache, config));
        let materializer = Arc::new(Materializer::new());
        let cap_registry = Arc::new(
            CapabilityRegistry::shipped()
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
