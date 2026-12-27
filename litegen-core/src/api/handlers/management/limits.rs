//! Limits (budgets, model allowlists, rpm and parallel caps) for keys, orgs,
//! apps and org members, plus key block/unblock.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::Utc;
use serde::Deserialize;
use uuid::Uuid;

use super::{audit, bad_request, ctx_of, internal, missing_permission, missing_scope, not_found, require_org, store, Access, DeletedResponse};
use crate::api::audit::Change;
use crate::api::errors::field_error;
use crate::api::middleware::{is_platform_admin, AppState, KeyContext, Scope};
use crate::api::names::Names;
use crate::api::pagination::{clamp_page, clamp_per_page, page_of, MAX_PER_PAGE};
use crate::auth::permissions::Permission;
use crate::management::budget;
use crate::management::enforce::{as_of, default_budget, in_force, load_current, without_default, Whose};
use crate::management::store::ManagementStore;
use crate::management::types::*;
use crate::types::ErrorResponse;
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};

// ─── Shared limits logic ─────────────────────────────────────────────────────

/// Validate the limits a request sets for a principal of kind `t` in `org_id`,
/// which stand at `at` in its body (`limits.`, or nothing). Allowlisted models
/// must exist, and the budget must be named where the gateway has a default one.
pub(crate) fn validate_input(state: &AppState, t: EntityType, org_id: Option<&str>, input: &LimitsInput, at: &str) -> Result<(), Response> {
    let named = |field: &str| format!("{at}{field}");
    let refused = |code: &str, field: &str, message: &str| Err(field_error(StatusCode::BAD_REQUEST, code, message, Some(&named(field))));
    let must = |field: &str, what: &str| refused("invalid_limits", field, &format!("{} {what}", named(field)));
    crate::api::handlers::keys::refuse_bad_amount(&named("max_budget_usd"), input.max_budget_usd.flatten())?;
    crate::api::handlers::keys::refuse_bad_amount(&named("soft_budget_usd"), input.soft_budget_usd)?;
    if let (Some(soft), Some(Some(max))) = (input.soft_budget_usd, input.max_budget_usd) {
        if soft > max {
            return must("soft_budget_usd", "must not exceed max_budget_usd");
        }
    }
    if let Some(Err(why)) = input.budget_duration.as_deref().map(budget::parse_duration) {
        return refused("invalid_limits", "budget_duration", &why);
    }
    if input.max_parallel_requests == Some(0) {
        return must("max_parallel_requests", "must be at least 1");
    }
    crate::api::handlers::refuse_zero_rpm_limit(&named("rpm_limit"), input.rpm_limit)?;
    if input.metadata.as_ref().is_some_and(|notes| !notes.is_object()) {
        return must("metadata", "must be a JSON object");
    }
    if let Some(id) = input.allowed_models.iter().flatten().find(|id| !known_model(state, id)) {
        return refused("unknown_model", "allowed_models", &format!("{}: {}", named("allowed_models"), crate::api::near::no_model(state, id)));
    }
    names_the_budget(state, t, org_id, input, at)
}

/// Refuse limits that say nothing of the budget where the gateway has a default
/// one for such a principal. Its own limits take the default's place, budget and
/// all, so whoever only means to slow one down would lift what bounds its spend.
fn names_the_budget(state: &AppState, t: EntityType, org_id: Option<&str>, input: &LimitsInput, at: &str) -> Result<(), Response> {
    let Some(default) = default_budget(state, t, org_id).filter(|_| input.max_budget_usd.is_none()) else { return Ok(()) };
    let whom = match t {
        EntityType::EndUser => "this end user",
        _ => "this organization",
    };
    let every = default.duration.map(|window| format!(" every {window}")).unwrap_or_default();
    let field = format!("{at}max_budget_usd");
    let message = format!(
        "these limits take the place of the gateway's default budget (${}{every}), so say what holds {whom}: {field} as a number of USD, or null \
         for no budget at all",
        default.max_usd
    );
    Err(field_error(StatusCode::BAD_REQUEST, "invalid_limits", &message, Some(&field)))
}

/// Whether litegen has a model by this id, one it no longer serves included: what a list of allowed models may name.
pub(crate) fn known_model(state: &AppState, id: &str) -> bool {
    state.registry.resolve(id).is_some() || state.registry.is_catalog(id)
}

/// `models`, each once, in the order they were named.
pub(crate) fn each_once(mut models: Vec<String>) -> Vec<String> {
    let mut named = std::collections::HashSet::new();
    models.retain(|id| named.insert(id.clone()));
    models
}

/// `input`, which [`validate_input`] let through, as it is kept, and when the
/// window of its budget ends if it begins at `now`.
pub(crate) fn starting(input: &LimitsInput, now: chrono::DateTime<Utc>) -> (LimitsInput, Option<chrono::DateTime<Utc>>) {
    let kept = LimitsInput { allowed_models: input.allowed_models.clone().map(each_once), ..input.clone() };
    let ends = budget::initial_reset_at(kept.budget_duration.as_deref(), now).unwrap_or(None);
    (kept, ends)
}

/// Save `input`, which [`validate_input`] let through, as this entity's limits.
pub(crate) async fn save(store: &dyn ManagementStore, t: EntityType, id: &str, org_id: Option<&str>, input: &LimitsInput) -> Result<EntityLimits, sqlx::Error> {
    let now = Utc::now();
    let (input, reset_at) = starting(input, now);
    Ok(as_of(store.save_limits(t, id, org_id, &input, reset_at, now).await?, now))
}

/// `limits` as the people of its org are shown them, in a list and in the org's
/// audit log: what the gateway's operator noted beside its own (`metadata`) is
/// the operator's.
fn for_its_people(mut limits: EntityLimits) -> EntityLimits {
    if limits.entity_type == EntityType::OrgCap {
        limits.metadata = None;
    }
    limits
}

/// [`for_its_people`], for the audit log.
fn logged(limits: &EntityLimits) -> Option<serde_json::Value> {
    serde_json::to_value(for_its_people(limits.clone())).ok()
}

/// The 404 for an entity nobody set limits for.
pub(crate) fn none_set(t: EntityType) -> Response {
    let message = match t {
        EntityType::OrgCap => "the gateway sets no limits for this organization".to_string(),
        _ => format!("no limits set for this {}", t.as_str()),
    };
    not_found("limits_not_found", &message)
}

/// This entity's limits as they hold now, the gateway's default for whoever
/// has none of its own included. It only reads.
pub(crate) async fn shown(state: &AppState, store: &dyn ManagementStore, whose: Whose<'_>) -> Result<Option<EntityLimits>, sqlx::Error> {
    Ok(in_force(state, whose, store.get_limits(whose.0, whose.1).await?, Utc::now()))
}

pub(crate) async fn do_get(state: &AppState, store: &dyn ManagementStore, whose: Whose<'_>) -> Response {
    match shown(state, store, whose).await {
        Ok(Some(l)) => (StatusCode::OK, Json(l)).into_response(),
        Ok(None) => none_set(whose.0),
        Err(e) => internal(e),
    }
}

pub(crate) async fn do_put(
    state: &AppState,
    ctx: &KeyContext,
    store: &dyn ManagementStore,
    t: EntityType,
    id: &str,
    org_id: Option<String>,
    input: LimitsInput,
) -> Response {
    if let Err(r) = validate_input(state, t, org_id.as_deref(), &input, "") {
        return r;
    }
    // As they stand, on the row too: the save goes on from what the row counts.
    let before = load_current(state, store, (t, id, org_id.as_deref())).await.ok().flatten();
    let limits = match save(store, t, id, org_id.as_deref(), &input).await {
        Ok(l) => l,
        Err(e) => return internal(e),
    };
    let change = Change { before: before.as_ref().and_then(logged), after: logged(&limits) };
    audit(state, ctx, org_id.as_deref(), "limits.update", &format!("{}_limits", t.as_str()), id, change);
    (StatusCode::OK, Json(limits)).into_response()
}

/// Take away the limits somebody set. What is left holds from then on: the
/// gateway's default, with nothing spent, where there is one.
pub(crate) async fn do_delete(
    state: &AppState,
    ctx: &KeyContext,
    store: &dyn ManagementStore,
    t: EntityType,
    id: &str,
    org_id: Option<&str>,
) -> Response {
    let before = match store.get_limits(t, id).await {
        Ok(Some(row)) if row.follows_default => return not_found("limits_not_found", "nobody set these limits: they are the gateway's default"),
        Ok(row) => row.map(|l| as_of(l, Utc::now())),
        Err(e) => return internal(e),
    };
    match store.delete_limits(t, id).await {
        Ok(true) => {
            let change = Change { before: before.as_ref().and_then(logged), after: None };
            audit(state, ctx, org_id, "limits.delete", &format!("{}_limits", t.as_str()), id, change);
            (StatusCode::OK, Json(DeletedResponse { deleted: true })).into_response()
        }
        Ok(false) => none_set(t),
        Err(e) => internal(e),
    }
}

/// Zero spend and start a fresh window from now.
pub(crate) async fn do_reset(
    state: &AppState,
    ctx: &KeyContext,
    store: &dyn ManagementStore,
    t: EntityType,
    id: &str,
    org_id: Option<&str>,
) -> Response {
    let (before, limits) = loop {
        let before = match load_current(state, store, (t, id, org_id)).await {
            Ok(Some(l)) => l,
            Ok(None) => return none_set(t),
            Err(e) => return internal(e),
        };
        let duration = before.budget_duration.as_deref();
        let now = Utc::now();
        let reset_at = budget::initial_reset_at(duration, now).unwrap_or(None);
        match store.restart_limits(t, id, duration, reset_at, now).await {
            Ok(Some(l)) => break (before, l),
            // Deleted, or given another window, since it was read.
            Ok(None) => {}
            Err(e) => return internal(e),
        }
    };
    let change = Change { before: logged(&before), after: logged(&limits) };
    audit(state, ctx, org_id, "limits.reset_spend", &format!("{}_limits", t.as_str()), id, change);
    (StatusCode::OK, Json(limits)).into_response()
}

// ─── Listing ─────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListLimitsQuery {
    /// Only the limits of this kind: `key`, `org`, `org_cap` (what the gateway lets
    /// the organization use), `app`, `member` or `end_user`.
    pub entity_type: Option<String>,
    /// Platform admin only: list another org's limits.
    pub org_id: Option<String>,
    /// Page number (default 1).
    pub page: Option<u32>,
    /// Rows on a page: 500 unless you say otherwise, and at most.
    #[param(minimum = 1, maximum = 500)]
    pub per_page: Option<u32>,
}

/// GET /v1/limits — The limits rows in the caller's organization, newest
/// first, a page at a time, each with the name of whom it holds. A row whose budget window has ended shows the
/// window that runs now. The one with `entity_type` `org_cap` is what the
/// gateway's operator lets the organization use, which only they change.
#[utoipa::path(
    get,
    path = "/v1/limits",
    params(ListLimitsQuery),
    responses(
        (status = 200, description = "A page of limits rows", body = LimitsListResponse),
        (status = 400, description = "Bad entity_type", body = ErrorResponse),
        (status = 403, description = "Forbidden", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn list_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiQuery(q): ApiQuery<ListLimitsQuery>,
) -> Response {
    let ctx = match ctx_of(ctx) { Ok(c) => c, Err(r) => return r };
    let store = match store(&state) { Ok(s) => s, Err(r) => return r };
    let entity_type = match q.entity_type.as_deref().filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => match EntityType::parse(s) {
            Some(t) => Some(t),
            None => return bad_request("invalid_entity_type", "entity_type must be key, org, org_cap, app, member or end_user"),
        },
    };
    let org = match super::active_org(&ctx, q.org_id.as_deref()) { Ok(o) => o, Err(r) => return r };
    if let Err(r) = require_org(&state, &ctx, &org, Access::Read, Permission::OrgRead).await {
        return r;
    }
    // An org that follows the gateway's default has a row for it once it is
    // asked about, and so stands in the list before its first generation.
    if entity_type.is_none_or(|t| t == EntityType::OrgCap) {
        if let Err(e) = load_current(&state, store, (EntityType::OrgCap, &org, Some(&org))).await {
            return internal(e);
        }
    }
    let (page, per_page) = (clamp_page(q.page.unwrap_or(1)), clamp_per_page(q.per_page.unwrap_or(MAX_PER_PAGE)));
    match store.list_limits(Some(&org), entity_type, &without_default(&state, &org), page, per_page).await {
        Ok((rows, total)) => {
            let now = Utc::now();
            let in_force = |l: EntityLimits| {
                let id = l.entity_id.clone();
                in_force(&state, (l.entity_type, &id, Some(&org)), Some(l), now)
            };
            let mut rows: Vec<EntityLimits> = rows.into_iter().filter_map(in_force).map(for_its_people).collect();
            match Names::told(&*state.db, Some(&ctx), Some(&org)).of_limits(&mut rows).await {
                Ok(()) => page_of(rows, total, page, per_page),
                Err(e) => internal(e),
            }
        }
        Err(e) => internal(e),
    }
}

/// GET /v1/limits/me — The limits that apply to the calling key or session:
/// its key, org, app and member rows (LiteLLM's `/key/info` for the caller),
/// and what the gateway's operator lets its organization use (`org_cap`).
#[utoipa::path(
    get,
    path = "/v1/limits/me",
    responses(
        (status = 200, description = "Limits applying to the caller", body = LimitsListResponse),
    ),
    tag = "Budgets"
)]
pub async fn my_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>) -> Response {
    let ctx = match ctx_of(ctx) { Ok(c) => c, Err(r) => return r };
    let store = match store(&state) { Ok(s) => s, Err(r) => return r };
    let (_, wanted) = crate::management::enforce::principals(Some(&ctx), None);
    let rows = match store.limits_of_each(&wanted).await {
        Ok(rows) => rows,
        Err(e) => return internal(e),
    };
    let now = Utc::now();
    let data: Vec<EntityLimits> = wanted.iter().zip(rows).filter_map(|((t, id), row)| in_force(&state, (*t, id, ctx.org_id.as_deref()), row, now)).collect();
    let total = data.len() as u64;
    let mut rows: Vec<EntityLimits> = data.into_iter().map(for_its_people).collect();
    match Names::told(&*state.db, Some(&ctx), ctx.org_id.as_deref()).of_limits(&mut rows).await {
        Ok(()) => page_of(rows, total, 1, MAX_PER_PAGE),
        Err(e) => internal(e),
    }
}

// ─── Keys ────────────────────────────────────────────────────────────────────

/// Load a key and check the caller may manage it. Sessions need the any/own
/// key permission; API keys need the admin scope in the key's org.
async fn authorize_key(state: &AppState, ctx: &KeyContext, id: &str, access: Access) -> Result<crate::types::ApiKey, Response> {
    let uuid = Uuid::parse_str(id).map_err(|_| not_found("key_not_found", "API key not found"))?;
    let key = match state.db.get_api_key(&uuid).await {
        Ok(Some(k)) => k,
        Ok(None) => return Err(not_found("key_not_found", "API key not found")),
        Err(e) => return Err(internal(e)),
    };
    if is_platform_admin(ctx) {
        return Ok(key);
    }
    // Cross-org keys look absent, as on the other key endpoints.
    if key.org_id.is_some() && key.org_id != ctx.org_id {
        return Err(not_found("key_not_found", "API key not found"));
    }
    if let Some(user) = &ctx.user {
        let (any, own) = match access {
            Access::Read => (Permission::KeyReadAny, Permission::KeyReadOwn),
            Access::Write => (Permission::KeyWriteAny, Permission::KeyWriteOwn),
        };
        let owns = key.owner_user_id.as_deref() == Some(user.user_id.as_str());
        if ctx.permissions.contains(&any) || (owns && ctx.permissions.contains(&own)) {
            return Ok(key);
        }
        return Err(missing_permission(any.as_str()));
    }
    if ctx.scopes.contains(&Scope::Admin) {
        return Ok(key);
    }
    Err(missing_scope("admin"))
}

macro_rules! key_handler {
    ($state:ident, $ctx:ident, $id:ident, $access:expr, |$store:ident, $key:ident| $body:expr) => {{
        let $ctx = match ctx_of($ctx) { Ok(c) => c, Err(r) => return r };
        let $store = match store(&$state) { Ok(s) => s, Err(r) => return r };
        let $key = match authorize_key(&$state, &$ctx, &$id, $access).await { Ok(k) => k, Err(r) => return r };
        $body
    }};
}

/// GET /v1/keys/{id}/limits — The limits set for a key, and what it has spent
/// of its budget. What its app, its organization and its owner may do holds it
/// too (`GET /v1/limits`).
#[utoipa::path(
    get,
    path = "/v1/keys/{id}/limits",
    params(("id" = String, Path, description = "API key id")),
    responses(
        (status = 200, description = "Key limits", body = EntityLimits),
        (status = 404, description = "Key or limits not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn get_key_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    key_handler!(state, ctx, id, Access::Read, |store, key| do_get(&state, store, (EntityType::Key, &key.id.to_string(), key.org_id.as_deref())).await)
}

/// PUT /v1/keys/{id}/limits — Set the key's budget window, soft budget, model
/// allowlist, rpm and parallel caps. Independent of the key's lifetime
/// `token_quota`; both apply.
#[utoipa::path(
    put,
    path = "/v1/keys/{id}/limits",
    params(("id" = String, Path, description = "API key id")),
    request_body = LimitsInput,
    responses(
        (status = 200, description = "Updated key limits", body = EntityLimits),
        (status = 400, description = "Invalid limits", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn put_key_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(input): ApiJson<LimitsInput>,
) -> Response {
    key_handler!(state, ctx, id, Access::Write, |store, key| {
        do_put(&state, &ctx, store, EntityType::Key, &key.id.to_string(), key.org_id.clone(), input).await
    })
}

/// DELETE /v1/keys/{id}/limits — Take a key's limits off, its budget among
/// them. Those of its app, its organization and its owner still hold it.
#[utoipa::path(
    delete,
    path = "/v1/keys/{id}/limits",
    params(("id" = String, Path, description = "API key id")),
    responses(
        (status = 200, description = "Limits removed", body = DeletedResponse),
        (status = 404, description = "Key or limits not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn delete_key_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    key_handler!(state, ctx, id, Access::Write, |store, key| {
        do_delete(&state, &ctx, store, EntityType::Key, &key.id.to_string(), key.org_id.as_deref()).await
    })
}

/// POST /v1/keys/{id}/limits/reset — Count what a key spends from 0 again, in a
/// window that starts now. Its limits stay.
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/limits/reset",
    params(("id" = String, Path, description = "API key id")),
    responses(
        (status = 200, description = "Limits with spend reset", body = EntityLimits),
        (status = 404, description = "Key or limits not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn reset_key_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    key_handler!(state, ctx, id, Access::Write, |store, key| {
        do_reset(&state, &ctx, store, EntityType::Key, &key.id.to_string(), key.org_id.as_deref()).await
    })
}

async fn set_key_active(state: &AppState, ctx: &KeyContext, key: crate::types::ApiKey, active: bool) -> Response {
    if let Err(resp) = crate::api::handlers::keys::switch_key(state, Some(ctx), &key.id, active).await {
        return resp;
    }
    audit(state, ctx, key.org_id.as_deref(), if active { "key.unblock" } else { "key.block" }, "api_key", &key.id.to_string(), Change::of(crate::api::handlers::keys::named(&key)));
    // A revoked key can be blocked, and is off either way.
    (StatusCode::OK, Json(KeyActiveResponse { id: key.id, is_active: active })).into_response()
}

/// POST /v1/keys/{id}/block — Refuse every request made with this key until unblocked.
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/block",
    params(("id" = String, Path, description = "API key id")),
    responses(
        (status = 200, description = "Key blocked", body = KeyActiveResponse),
        (status = 403, description = "`forbidden_permission`: not a key the caller may write", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn block_key(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    key_handler!(state, ctx, id, Access::Write, |_store, key| set_key_active(&state, &ctx, key, false).await)
}

/// POST /v1/keys/{id}/unblock — Let a blocked key's requests through again.
#[utoipa::path(
    post,
    path = "/v1/keys/{id}/unblock",
    params(("id" = String, Path, description = "API key id")),
    responses(
        (status = 200, description = "Key unblocked", body = KeyActiveResponse),
        (status = 403, description = "`blocked_by_another`: the key is the caller's own and somebody else blocked it, so its organization's Owner or another Admin unblocks it. (The Owner unblocks their own, whoever blocked it.) `forbidden_permission`: not a key the caller may write", body = ErrorResponse),
        (status = 404, description = "Key not found", body = ErrorResponse),
        (status = 409, description = "`key_revoked`: the key was revoked, which nothing undoes: make a new one", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn unblock_key(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    key_handler!(state, ctx, id, Access::Write, |_store, key| set_key_active(&state, &ctx, key, true).await)
}

/// Response for key block/unblock.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct KeyActiveResponse {
    pub id: Uuid,
    pub is_active: bool,
}

// ─── Orgs, members, apps ─────────────────────────────────────────────────────

macro_rules! org_handler {
    ($state:ident, $ctx:ident, $org:expr, $access:expr, $perm:expr, |$store:ident| $body:expr) => {{
        let $ctx = match ctx_of($ctx) { Ok(c) => c, Err(r) => return r };
        let $store = match store(&$state) { Ok(s) => s, Err(r) => return r };
        if let Err(r) = require_org(&$state, &$ctx, $org, $access, $perm).await {
            return r;
        }
        $body
    }};
}

pub(super) async fn org_exists(state: &AppState, org_id: &str) -> Result<(), Response> {
    match state.db.get_organization(org_id).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(not_found("org_not_found", "Organization not found")),
        Err(e) => Err(internal(e)),
    }
}

/// GET /v1/orgs/{id}/limits — The limits the organization's Owner set for all of
/// it, and what it has spent of its budget.
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}/limits",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "Org limits", body = EntityLimits),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn get_org_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    org_handler!(state, ctx, &id, Access::Read, Permission::OrgRead, |store| do_get(&state, store, (EntityType::Org, &id, Some(&id))).await)
}

/// PUT /v1/orgs/{id}/limits — Budget and caps shared by everything in the org.
/// They are its Owner's to set. What the gateway's operator lets the org use
/// is apart (`entity_type` `org_cap` of `GET /v1/limits`).
#[utoipa::path(
    put,
    path = "/v1/orgs/{id}/limits",
    params(("id" = String, Path, description = "Organization id")),
    request_body = LimitsInput,
    responses(
        (status = 200, description = "Updated org limits", body = EntityLimits),
        (status = 400, description = "Invalid limits", body = ErrorResponse),
        (status = 404, description = "Org not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn put_org_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(input): ApiJson<LimitsInput>,
) -> Response {
    org_handler!(state, ctx, &id, Access::Write, Permission::OrgWrite, |store| {
        if let Err(r) = org_exists(&state, &id).await { return r; }
        do_put(&state, &ctx, store, EntityType::Org, &id, Some(id.clone()), input).await
    })
}

/// DELETE /v1/orgs/{id}/limits — Take the organization's own limits off, its
/// budget among them. What the gateway lets it use (`org_cap`) still holds it.
#[utoipa::path(
    delete,
    path = "/v1/orgs/{id}/limits",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "Limits removed", body = DeletedResponse),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn delete_org_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    org_handler!(state, ctx, &id, Access::Write, Permission::OrgWrite, |store| {
        do_delete(&state, &ctx, store, EntityType::Org, &id, Some(&id)).await
    })
}

/// POST /v1/orgs/{id}/limits/reset — Count what the organization spends from 0
/// again, in a window that starts now. Its limits stay.
#[utoipa::path(
    post,
    path = "/v1/orgs/{id}/limits/reset",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "Limits with spend reset", body = EntityLimits),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn reset_org_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    org_handler!(state, ctx, &id, Access::Write, Permission::OrgWrite, |store| {
        do_reset(&state, &ctx, store, EntityType::Org, &id, Some(&id)).await
    })
}

async fn member_exists(state: &AppState, org_id: &str, user_id: &str) -> Result<(), Response> {
    match state.db.get_membership(org_id, user_id).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(not_found("member_not_found", "Member not found")),
        Err(e) => Err(internal(e)),
    }
}

/// GET /v1/orgs/{id}/members/{user_id}/limits — The limits set for a member, and
/// what they have spent of their budget, signed in or with keys they own.
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}/members/{user_id}/limits",
    params(("id" = String, Path, description = "Organization id"), ("user_id" = String, Path, description = "Member user id")),
    responses(
        (status = 200, description = "Member limits", body = EntityLimits),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn get_member_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath((id, user_id)): ApiPath<(String, String)>,
) -> Response {
    org_handler!(state, ctx, &id, Access::Read, Permission::MemberRead, |store| {
        do_get(&state, store, (EntityType::Member, &member_entity_id(&id, &user_id), Some(&id))).await
    })
}

/// PUT /v1/orgs/{id}/members/{user_id}/limits — A member's budget inside the
/// org, covering their session generations and every key they own.
#[utoipa::path(
    put,
    path = "/v1/orgs/{id}/members/{user_id}/limits",
    params(("id" = String, Path, description = "Organization id"), ("user_id" = String, Path, description = "Member user id")),
    request_body = LimitsInput,
    responses(
        (status = 200, description = "Updated member limits", body = EntityLimits),
        (status = 400, description = "Invalid limits", body = ErrorResponse),
        (status = 404, description = "Member not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn put_member_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath((id, user_id)): ApiPath<(String, String)>,
    ApiJson(input): ApiJson<LimitsInput>,
) -> Response {
    org_handler!(state, ctx, &id, Access::Write, Permission::MemberWrite, |store| {
        if let Err(r) = member_exists(&state, &id, &user_id).await { return r; }
        do_put(&state, &ctx, store, EntityType::Member, &member_entity_id(&id, &user_id), Some(id.clone()), input).await
    })
}

/// DELETE /v1/orgs/{id}/members/{user_id}/limits — Take a member's limits off,
/// their budget among them. The organization's still hold them.
#[utoipa::path(
    delete,
    path = "/v1/orgs/{id}/members/{user_id}/limits",
    params(("id" = String, Path, description = "Organization id"), ("user_id" = String, Path, description = "Member user id")),
    responses(
        (status = 200, description = "Limits removed", body = DeletedResponse),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn delete_member_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath((id, user_id)): ApiPath<(String, String)>,
) -> Response {
    org_handler!(state, ctx, &id, Access::Write, Permission::MemberWrite, |store| {
        do_delete(&state, &ctx, store, EntityType::Member, &member_entity_id(&id, &user_id), Some(&id)).await
    })
}

/// POST /v1/orgs/{id}/members/{user_id}/limits/reset — Count what a member
/// spends from 0 again, in a window that starts now. Their limits stay.
#[utoipa::path(
    post,
    path = "/v1/orgs/{id}/members/{user_id}/limits/reset",
    params(("id" = String, Path, description = "Organization id"), ("user_id" = String, Path, description = "Member user id")),
    responses(
        (status = 200, description = "Limits with spend reset", body = EntityLimits),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn reset_member_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath((id, user_id)): ApiPath<(String, String)>,
) -> Response {
    org_handler!(state, ctx, &id, Access::Write, Permission::MemberWrite, |store| {
        do_reset(&state, &ctx, store, EntityType::Member, &member_entity_id(&id, &user_id), Some(&id)).await
    })
}

async fn app_org(state: &AppState, app_id: &str) -> Result<String, Response> {
    match state.db.get_application(app_id).await {
        Ok(Some(a)) => Ok(a.org_id),
        Ok(None) => Err(not_found("app_not_found", "Application not found")),
        Err(e) => Err(internal(e)),
    }
}

macro_rules! app_handler {
    ($state:ident, $ctx:ident, $app:ident, $access:expr, $perm:expr, |$store:ident, $org:ident| $body:expr) => {{
        let $org = match app_org(&$state, &$app).await { Ok(o) => o, Err(r) => return r };
        org_handler!($state, $ctx, &$org, $access, $perm, |$store| $body)
    }};
}

/// GET /v1/apps/{app_id}/limits — The limits set for an app, and what it has
/// spent of its budget.
#[utoipa::path(
    get,
    path = "/v1/apps/{app_id}/limits",
    params(("app_id" = String, Path, description = "Application id")),
    responses(
        (status = 200, description = "App limits", body = EntityLimits),
        (status = 404, description = "App or limits not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn get_app_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(app_id): ApiPath<String>) -> Response {
    app_handler!(state, ctx, app_id, Access::Read, Permission::AppRead, |store, org| do_get(&state, store, (EntityType::App, &app_id, Some(&org))).await)
}

/// PUT /v1/apps/{app_id}/limits — Budget and caps for one application (LiteLLM team budget).
#[utoipa::path(
    put,
    path = "/v1/apps/{app_id}/limits",
    params(("app_id" = String, Path, description = "Application id")),
    request_body = LimitsInput,
    responses(
        (status = 200, description = "Updated app limits", body = EntityLimits),
        (status = 400, description = "Invalid limits", body = ErrorResponse),
        (status = 404, description = "App not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn put_app_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(app_id): ApiPath<String>,
    ApiJson(input): ApiJson<LimitsInput>,
) -> Response {
    app_handler!(state, ctx, app_id, Access::Write, Permission::AppWrite, |store, org| {
        do_put(&state, &ctx, store, EntityType::App, &app_id, Some(org.clone()), input).await
    })
}

/// DELETE /v1/apps/{app_id}/limits — Take an app's limits off, its budget among
/// them. Its organization's still hold it.
#[utoipa::path(
    delete,
    path = "/v1/apps/{app_id}/limits",
    params(("app_id" = String, Path, description = "Application id")),
    responses(
        (status = 200, description = "Limits removed", body = DeletedResponse),
        (status = 404, description = "App or limits not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn delete_app_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(app_id): ApiPath<String>) -> Response {
    app_handler!(state, ctx, app_id, Access::Write, Permission::AppWrite, |store, org| {
        do_delete(&state, &ctx, store, EntityType::App, &app_id, Some(&org)).await
    })
}

/// POST /v1/apps/{app_id}/limits/reset — Count what an app spends from 0 again,
/// in a window that starts now. Its limits stay.
#[utoipa::path(
    post,
    path = "/v1/apps/{app_id}/limits/reset",
    params(("app_id" = String, Path, description = "Application id")),
    responses(
        (status = 200, description = "Limits with spend reset", body = EntityLimits),
        (status = 404, description = "App or limits not found", body = ErrorResponse),
    ),
    tag = "Budgets"
)]
pub async fn reset_app_limits(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(app_id): ApiPath<String>) -> Response {
    app_handler!(state, ctx, app_id, Access::Write, Permission::AppWrite, |store, org| {
        do_reset(&state, &ctx, store, EntityType::App, &app_id, Some(&org)).await
    })
}
