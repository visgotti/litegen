//! End users (LiteLLM "customers"): the callers of a tenant's own product,
//! named per request with the `x-litegen-end-user` header. Scoped to the
//! caller's active organization.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::Utc;
use serde::Deserialize;

use super::limits::{do_delete, do_get, do_put, do_reset, none_set, shown, validate_input};
use super::{active_org, audit, bad_request, ctx_of, internal, not_found, require_org, store, Access, DeletedResponse};
use crate::api::audit::Change;
use crate::api::extract::{ApiChange, ApiJson, ApiPath, ApiQuery};
use crate::api::middleware::{AppState, KeyContext};
use crate::api::pagination::{clamp_page, clamp_per_page, page_of, MAX_PER_PAGE};
use crate::auth::permissions::Permission;
use crate::management::enforce::{in_force, is_end_user_id, BAD_END_USER_ID};
use crate::management::runtime;
use crate::management::store::ManagementStore;
use crate::management::types::*;
use crate::types::ErrorResponse;

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OrgQuery {
    /// Platform admin only: act on another org.
    pub org_id: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListEndUsersQuery {
    /// Platform admin only: act on another org.
    pub org_id: Option<String>,
    /// Page number (default 1).
    pub page: Option<u32>,
    /// End users on a page: 500 unless you say otherwise, and at most.
    #[param(minimum = 1, maximum = 500)]
    pub per_page: Option<u32>,
}

/// Resolve the org and check access, returning (ctx, store, org).
async fn scope<'a>(
    state: &'a AppState,
    ctx: Option<Extension<KeyContext>>,
    explicit_org: Option<&str>,
    access: Access,
) -> Result<(KeyContext, &'a dyn ManagementStore, String), Response> {
    let ctx = ctx_of(ctx)?;
    let store = store(state)?;
    let org = active_org(&ctx, explicit_org)?;
    let perm = if access == Access::Write { Permission::OrgWrite } else { Permission::OrgRead };
    require_org(state, &ctx, &org, access, perm).await?;
    Ok((ctx, store, org))
}

async fn view(state: &AppState, store: &dyn ManagementStore, user: EndUser) -> Result<EndUserView, sqlx::Error> {
    let limits = shown(state, store, (EntityType::EndUser, &end_user_entity_id(&user.org_id, &user.id), Some(&user.org_id))).await?;
    Ok(EndUserView { end_user: user, limits })
}

fn no_such_end_user(id: &str) -> Response {
    not_found("end_user_not_found", &format!("end user '{id}' not found"))
}

/// The end user as it stands, which a change is about to replace, with its
/// limits: `None` for one nobody has seen.
async fn audited_end_user(state: &AppState, store: &dyn ManagementStore, org: &str, id: &str) -> Option<serde_json::Value> {
    let user = store.get_end_user(org, id).await.ok()??;
    serde_json::to_value(view(state, store, user).await.ok()?).ok()
}

/// Refuse for an end user the org doesn't know: the gateway's default would
/// hold it from its first request on, but there is nobody to show it for.
async fn known(store: &dyn ManagementStore, org: &str, id: &str) -> Result<(), Response> {
    match store.get_end_user(org, id).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(none_set(EntityType::EndUser)),
        Err(e) => Err(internal(e)),
    }
}

/// An end user nobody has seen yet.
fn unseen(org: &str, id: &str) -> EndUser {
    let now = Utc::now();
    EndUser {
        id: id.to_string(),
        org_id: org.to_string(),
        alias: None,
        blocked: false,
        metadata: None,
        created_at: now,
        updated_at: now,
        last_seen_at: None,
        left_out: Vec::new(),
    }
}

/// GET /v1/end-users — End users seen in, or created for, the organization,
/// newest first, a page at a time, each with its limits.
#[utoipa::path(
    get,
    path = "/v1/end-users",
    params(ListEndUsersQuery),
    responses((status = 200, description = "A page of end users", body = EndUserListResponse)),
    tag = "End Users"
)]
pub async fn list_end_users(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiQuery(q): ApiQuery<ListEndUsersQuery>) -> Response {
    let (_ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Read).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (page, per_page) = (clamp_page(q.page.unwrap_or(1)), clamp_per_page(q.per_page.unwrap_or(MAX_PER_PAGE)));
    let (users, total) = match store.list_end_users(&org, page, per_page).await {
        Ok(u) => u,
        Err(e) => return internal(e),
    };
    let ids: Vec<String> = users.iter().map(|u| end_user_entity_id(&org, &u.id)).collect();
    let rows = match store.limits_of(EntityType::EndUser, &ids).await {
        Ok(l) => l,
        Err(e) => return internal(e),
    };
    let now = Utc::now();
    let mut limits: std::collections::HashMap<String, EntityLimits> = rows.into_iter().map(|l| (l.entity_id.clone(), l)).collect();
    let mut held = |id: &str| in_force(&state, (EntityType::EndUser, id, Some(&org)), limits.remove(id), now);
    page_of(users.into_iter().zip(&ids).map(|(end_user, id)| EndUserView { end_user, limits: held(id) }), total, page, per_page)
}

/// POST /v1/end-users — Register an end user ahead of its first request,
/// optionally with limits. Without them the gateway's default budget for end
/// users holds it, if there is one. Limits take the default's place, so while
/// there is one they say what of the budget: `max_budget_usd` is a number, or
/// `null` for no budget at all. Left out, the request is refused.
#[utoipa::path(
    post,
    path = "/v1/end-users",
    params(OrgQuery),
    request_body = CreateEndUserRequest,
    responses(
        (status = 201, description = "End user created", body = EndUserView),
        (status = 400, description = "`invalid_end_user`. `invalid_limits`, for `limits` without `max_budget_usd` too while the gateway has a default budget for end users. `unknown_model` in `allowed_models`", body = ErrorResponse),
        (status = 409, description = "Already exists", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn create_end_user(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiQuery(q): ApiQuery<OrgQuery>,
    ApiJson(body): ApiJson<CreateEndUserRequest>,
) -> Response {
    let (ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let id = body.id.trim().to_string();
    if !is_end_user_id(&id) {
        return bad_request("invalid_end_user", BAD_END_USER_ID);
    }
    if body.metadata.as_ref().is_some_and(|m| !m.is_object()) {
        return bad_request("invalid_end_user", "metadata must be a JSON object");
    }
    if let Some(limits) = &body.limits {
        if let Err(r) = validate(&state, &org, limits, "limits.").await {
            return r;
        }
    }
    let user = EndUser { alias: body.alias, blocked: body.blocked, metadata: body.metadata.as_ref().map(Into::into), ..unseen(&org, &id) };
    match store.insert_end_user(&user).await {
        Ok(true) => {}
        Ok(false) => return super::err(StatusCode::CONFLICT, "end_user_exists", &format!("end user '{id}' already exists")),
        Err(e) => return internal(e),
    }
    if let Some(input) = &body.limits {
        if let Err(e) = super::limits::save(store, EntityType::EndUser, &end_user_entity_id(&org, &id), Some(&org), input, None).await {
            return internal(e);
        }
    }
    audit(&state, &ctx, Some(&org), "end_user.create", "end_user", &id, serde_json::to_value(&user).ok());
    match view(&state, store, user).await {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

/// GET /v1/end-users/{end_user_id} — One end user: whether it is blocked, when
/// it was last seen, and its limits.
#[utoipa::path(
    get,
    path = "/v1/end-users/{end_user_id}",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses(
        (status = 200, description = "End user", body = EndUserView),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn get_end_user(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    let (_ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Read).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let user = match store.get_end_user(&org, &id).await {
        Ok(Some(u)) => u,
        Ok(None) => return no_such_end_user(&id),
        Err(e) => return internal(e),
    };
    match view(&state, store, user).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

/// PATCH /v1/end-users/{end_user_id} — Change alias, blocked or metadata. A
/// field left out stays as it is, `null` clears the alias or the metadata, and
/// a `metadata` you send replaces the old one whole.
#[utoipa::path(
    patch,
    path = "/v1/end-users/{end_user_id}",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    request_body = UpdateEndUserRequest,
    responses(
        (status = 200, description = "Updated end user", body = EndUserView),
        (status = 400, description = "`invalid_end_user`: `metadata` is no JSON object. `unknown_field`: a field that isn't set here, or, in an answer that is sent back whole, one that isn't as it is now, such as `limits`, which `PUT /v1/end-users/{end_user_id}/limits` sets", body = ErrorResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn update_end_user(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
    ApiChange(body, sent_back): ApiChange<UpdateEndUserRequest>,
) -> Response {
    let (ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if body.metadata.as_ref().and_then(Option::as_ref).is_some_and(|m| !m.is_object()) {
        return bad_request("invalid_end_user", "metadata must be a JSON object, or null for none");
    }
    let before = audited_end_user(&state, store, &org, &id).await;
    if let Some(now) = &before {
        if let Err(r) = sent_back.still(serde_json::json!({ "id": now["id"], "org_id": now["org_id"], "limits": now["limits"] })) {
            return r;
        }
    }
    let user = match store.update_end_user(&org, &id, &body, Utc::now()).await {
        Ok(Some(u)) => u,
        Ok(None) => return no_such_end_user(&id),
        Err(e) => return internal(e),
    };
    let after = serde_json::to_value(&user).ok();
    audit(&state, &ctx, Some(&org), "end_user.update", "end_user", &id, Change { before, after });
    match view(&state, store, user).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

/// DELETE /v1/end-users/{end_user_id} — Remove the end user and its limits.
/// Its spend history stays in the request logs.
#[utoipa::path(
    delete,
    path = "/v1/end-users/{end_user_id}",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses(
        (status = 200, description = "Deleted", body = DeletedResponse),
        (status = 404, description = "Not found", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn delete_end_user(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    let (ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let before = audited_end_user(&state, store, &org, &id).await;
    // The limits first: left behind, they would bind the next end user with this id.
    if let Err(e) = store.delete_limits(EntityType::EndUser, &end_user_entity_id(&org, &id), None).await {
        return internal(e);
    }
    match store.delete_end_user(&org, &id).await {
        Ok(true) => {
            audit(&state, &ctx, Some(&org), "end_user.delete", "end_user", &id, Change { before, after: None });
            (StatusCode::OK, Json(DeletedResponse { deleted: true })).into_response()
        }
        Ok(false) => no_such_end_user(&id),
        Err(e) => internal(e),
    }
}

async fn set_blocked(state: &AppState, ctx: Option<Extension<KeyContext>>, id: String, org: Option<String>, blocked: bool) -> Response {
    let (ctx, store, org) = match scope(state, ctx, org.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if !is_end_user_id(&id) {
        return bad_request("invalid_end_user", BAD_END_USER_ID);
    }
    let before = audited_end_user(state, store, &org, &id).await;
    let user = match store.set_end_user_blocked(&org, &id, blocked, Utc::now()).await {
        Ok(u) => u,
        Err(e) => return internal(e),
    };
    let after = serde_json::to_value(&user).ok();
    audit(state, &ctx, Some(&org), if blocked { "end_user.block" } else { "end_user.unblock" }, "end_user", &id, Change { before, after });
    match view(state, store, user).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

/// POST /v1/end-users/{end_user_id}/block — Refuse this end user's requests (403 `end_user_blocked`).
#[utoipa::path(
    post,
    path = "/v1/end-users/{end_user_id}/block",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses((status = 200, description = "Blocked", body = EndUserView)),
    tag = "End Users"
)]
pub async fn block_end_user(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    set_blocked(&state, ctx, id, q.org_id, true).await
}

/// POST /v1/end-users/{end_user_id}/unblock — Let a blocked end user's requests
/// through again.
#[utoipa::path(
    post,
    path = "/v1/end-users/{end_user_id}/unblock",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses((status = 200, description = "Unblocked", body = EndUserView)),
    tag = "End Users"
)]
pub async fn unblock_end_user(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    set_blocked(&state, ctx, id, q.org_id, false).await
}

/// GET /v1/end-users/{end_user_id}/limits — The limits that hold an end user, its
/// own or the gateway's default (`follows_default`), and what it has spent of
/// its budget.
#[utoipa::path(
    get,
    path = "/v1/end-users/{end_user_id}/limits",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses(
        (status = 200, description = "End-user limits", body = EntityLimits),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn get_end_user_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    let (_ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Read).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if let Err(r) = known(store, &org, &id).await {
        return r;
    }
    do_get(&state, store, (EntityType::EndUser, &end_user_entity_id(&org, &id), Some(&org))).await
}

/// [`validate_input`] for an end user's limits. Where they say nothing of the
/// budget, the default that another replica saved just now counts too.
async fn validate(state: &AppState, org: &str, input: &LimitsInput, at: &str) -> Result<(), Response> {
    if input.max_budget_usd.is_none() {
        runtime::catch_up_with_settings(state).await;
    }
    validate_input(state, EntityType::EndUser, Some(org), input, at)
}

/// PUT /v1/end-users/{end_user_id}/limits — An end user's budget and caps.
/// Registers the end user if it was never seen. These limits take the place of
/// the gateway's default budget for end users. So while there is one, a request
/// says what of the budget: `max_budget_usd` is a number, or `null` for no budget
/// at all. Left out, it is refused.
#[utoipa::path(
    put,
    path = "/v1/end-users/{end_user_id}/limits",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    request_body = LimitsInput,
    responses(
        (status = 200, description = "Updated limits", body = EntityLimits),
        (status = 400, description = "`invalid_limits`, for a request without `max_budget_usd` too while the gateway has a default budget for end users. `unknown_model` in `allowed_models`. `invalid_end_user`", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn put_end_user_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
    ApiJson(input): ApiJson<LimitsInput>,
) -> Response {
    let (ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if !is_end_user_id(&id) {
        return bad_request("invalid_end_user", BAD_END_USER_ID);
    }
    // Limits that are refused register nobody.
    if let Err(r) = validate(&state, &org, &input, "").await {
        return r;
    }
    if let Err(e) = store.insert_end_user(&unseen(&org, &id)).await {
        return internal(e);
    }
    do_put(&state, &ctx, store, EntityType::EndUser, &end_user_entity_id(&org, &id), Some(org.clone()), input).await
}

/// DELETE /v1/end-users/{end_user_id}/limits — Take the limits set for an end
/// user off. The gateway's default budget, if there is one, then holds it, with
/// nothing spent.
#[utoipa::path(
    delete,
    path = "/v1/end-users/{end_user_id}/limits",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses(
        (status = 200, description = "Limits removed", body = DeletedResponse),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn delete_end_user_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    let (ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    do_delete(&state, &ctx, store, EntityType::EndUser, &end_user_entity_id(&org, &id), Some(&org)).await
}

/// POST /v1/end-users/{end_user_id}/limits/reset — Count what an end user spends
/// from 0 again, in a window that starts now. Its limits stay.
#[utoipa::path(
    post,
    path = "/v1/end-users/{end_user_id}/limits/reset",
    params(("end_user_id" = String, Path, description = "End user id"), OrgQuery),
    responses(
        (status = 200, description = "Limits with spend reset", body = EntityLimits),
        (status = 404, description = "No limits set", body = ErrorResponse),
    ),
    tag = "End Users"
)]
pub async fn reset_end_user_limits(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<OrgQuery>,
) -> Response {
    let (ctx, store, org) = match scope(&state, ctx, q.org_id.as_deref(), Access::Write).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if let Err(r) = known(store, &org, &id).await {
        return r;
    }
    do_reset(&state, &ctx, store, EntityType::EndUser, &end_user_entity_id(&org, &id), Some(&org)).await
}
