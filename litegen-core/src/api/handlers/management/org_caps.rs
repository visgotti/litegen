//! What the gateway's operator lets an organization use: limits beside the ones
//! its Owner sets (`limits.rs`), which its people can read (`GET /v1/limits`)
//! and only the gateway's admin can change. Its budget counts what the
//! organization runs on the gateway's own vendor keys, which is what it costs
//! the operator; its other limits hold for every request
//! (`management::enforce`).

use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use axum::Extension;
use chrono::Utc;
use serde::Deserialize;

use super::limits::{do_delete, do_get, do_put, do_reset, org_exists};
use super::{ctx_of, internal, require_gateway_admin, store, DeletedResponse};
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::middleware::{AppState, KeyContext};
use crate::api::narrow::said;
use crate::api::pagination::{clamp_page, clamp_per_page, page_of, MAX_PER_PAGE};
use crate::management::enforce::in_force;
use crate::management::runtime;
use crate::management::store::ManagementStore;
use crate::management::types::*;
use crate::types::ErrorResponse;

const T: EntityType = EntityType::OrgCap;

/// The gateway's admin. The default that another replica saved holds here from
/// now on: what they are shown and what they change goes by it.
async fn operator(state: &AppState, ctx: Option<Extension<KeyContext>>) -> Result<(KeyContext, &dyn ManagementStore), Response> {
    let ctx = ctx_of(ctx)?;
    require_gateway_admin(state, &ctx)?;
    let store = store(state)?;
    runtime::catch_up(state).await;
    Ok((ctx, store))
}

/// The gateway's admin, asking about an organization that is there.
async fn admin_for<'a>(state: &'a AppState, ctx: Option<Extension<KeyContext>>, org_id: &str) -> Result<(KeyContext, &'a dyn ManagementStore), Response> {
    let gate = operator(state, ctx).await?;
    org_exists(state, org_id).await?;
    Ok(gate)
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListOrgCapsQuery {
    /// Only organizations with this in their name, or whose id begins with it, in any case
    pub q: Option<String>,
    /// Page number (default 1).
    pub page: Option<u32>,
    /// Organizations on a page: 500 unless you say otherwise, and at most.
    #[param(minimum = 1, maximum = 500)]
    pub per_page: Option<u32>,
}

/// GET /v1/admin/orgs/limits — Every organization, newest first, a page at a
/// time, with what the gateway lets it use: limits of its own, the gateway's
/// default (`follows_default`), or null when nothing holds it. And whether it
/// is suspended. `q` finds one by its name or by the beginning of its id.
#[utoipa::path(
    operation_id = "admin_list_org_limits",
    get,
    path = "/v1/admin/orgs/limits",
    params(ListOrgCapsQuery),
    responses(
        (status = 200, description = "A page of organizations with their limits", body = OrgCapListResponse),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn list_org_caps(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiQuery(q): ApiQuery<ListOrgCapsQuery>) -> Response {
    let (_, store) = match operator(&state, ctx).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (page, per_page) = (clamp_page(q.page.unwrap_or(1)), clamp_per_page(q.per_page.unwrap_or(MAX_PER_PAGE)));
    // Every database has an organization for a single-tenant deployment to run
    // on. Where nobody belongs to it, limits of its would hold nobody.
    let nobodys = (state.mode == crate::config::Mode::Hosted).then_some(crate::api::middleware::DEFAULT_ORG_ID);
    let (orgs, total) = match store.list_organizations(said(&q.q), nobodys, page, per_page).await {
        Ok(o) => o,
        Err(e) => return internal(e),
    };
    let ids: Vec<String> = orgs.iter().map(|(id, _)| id.clone()).collect();
    let rows = match store.limits_of(T, &ids).await {
        Ok(l) => l,
        Err(e) => return internal(e),
    };
    let mut rows: std::collections::HashMap<String, EntityLimits> = rows.into_iter().map(|l| (l.entity_id.clone(), l)).collect();
    let mut suspended = match state.db.suspensions_of(&ids).await {
        Ok(s) => s,
        Err(e) => return internal(e),
    };
    let now = Utc::now();
    let views = orgs.into_iter().map(|(org_id, name)| {
        let limits = in_force(&state, (T, &org_id, Some(&org_id)), rows.remove(&org_id), now);
        OrgCapView { suspended: suspended.remove(&org_id), org_id, name: name.row, limits, left_out: name.left_out }
    });
    page_of(views, total, page, per_page)
}

/// GET /v1/admin/orgs/{id}/limits — What the gateway lets an organization use:
/// the limits set for it here, or the gateway's default (`follows_default`).
#[utoipa::path(
    operation_id = "admin_get_org_limits",
    get,
    path = "/v1/admin/orgs/{id}/limits",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "The operator's limits for the organization", body = EntityLimits),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
        (status = 404, description = "`org_not_found`. `limits_not_found`: nothing holds it, no default either", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn get_org_cap(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    let (_, store) = match admin_for(&state, ctx, &id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    do_get(&state, store, (T, &id, Some(&id))).await
}

/// PUT /v1/admin/orgs/{id}/limits — Set what the gateway lets an organization
/// use. Its people can read it and not change it. `max_budget_usd` counts only
/// what runs on the gateway's own vendor keys, so 0 leaves the organization
/// the models it has vendor keys of its own for; the other limits hold for
/// every request it makes. These limits take the place of the gateway's
/// default, budget and all. So while there is a default, a request says what of
/// the budget: `max_budget_usd` is a number, or `null` for no budget at all.
/// Left out, it is refused.
#[utoipa::path(
    operation_id = "admin_put_org_limits",
    put,
    path = "/v1/admin/orgs/{id}/limits",
    params(("id" = String, Path, description = "Organization id")),
    request_body = LimitsInput,
    responses(
        (status = 200, description = "The limits as they are now", body = EntityLimits),
        (status = 400, description = "`invalid_limits`, for a request without `max_budget_usd` too while the gateway has a default budget for organizations. `unknown_model` in `allowed_models`", body = ErrorResponse),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
        (status = 404, description = "`org_not_found`", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn put_org_cap(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(input): ApiJson<LimitsInput>,
) -> Response {
    let (ctx, store) = match admin_for(&state, ctx, &id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    do_put(&state, &ctx, store, T, &id, Some(id.clone()), input).await
}

/// DELETE /v1/admin/orgs/{id}/limits — Take the limits set for an organization
/// away. The gateway's default, if there is one, then holds it, with nothing
/// spent.
#[utoipa::path(
    operation_id = "admin_delete_org_limits",
    delete,
    path = "/v1/admin/orgs/{id}/limits",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "Limits removed", body = DeletedResponse),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
        (status = 404, description = "`org_not_found`. `limits_not_found`: none were set for it", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn delete_org_cap(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    let (ctx, store) = match admin_for(&state, ctx, &id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    do_delete(&state, &ctx, store, T, &id, Some(&id)).await
}

/// POST /v1/admin/orgs/{id}/limits/reset — Count what an organization uses on
/// the gateway's own vendor keys from zero again, in a window that starts now.
#[utoipa::path(
    operation_id = "admin_reset_org_limits",
    post,
    path = "/v1/admin/orgs/{id}/limits/reset",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "The limits with nothing spent", body = EntityLimits),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
        (status = 404, description = "`org_not_found`. `limits_not_found`: nothing holds it, no default either", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn reset_org_cap(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    let (ctx, store) = match admin_for(&state, ctx, &id).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    do_reset(&state, &ctx, store, T, &id, Some(&id)).await
}
