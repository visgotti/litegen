//! Dashboard-facing CRUD for Organizations, Applications, Members, and BYO
//! provider credentials. Every handler is session-authenticated and authorized
//! against the caller's MEMBERSHIP role in the org named in the request PATH
//! (not the active-org header), so a header active-org can never be used to act
//! on a different organization.

use axum::{
    extract::{Extension, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

use crate::api::audit::{audit, email_of, entry, record, transfer, Actor, Change};
use crate::api::errors::{error, forbidden, internal, missing_permission, retry_later};
use crate::api::middleware::rate_limit::{unverifiable_response, LimitRefusal};
use crate::api::middleware::{granted_org, is_platform_admin, person_or_master_key_required, person_required, within_grant, AppState, KeyContext, DEFAULT_APP_ID, DEFAULT_ORG_ID};
use crate::auth::permissions::{role_has, Permission};
use crate::auth::tokens::generate_session_token;
use crate::config::Mode;
use crate::db::DatabaseStore;
use crate::types::{
    Application, AppModelAccess, Invitation, Organization, OrganizationMember,
    OrgAllowedModels, ProviderCredentialInfo, Role, SetAppModelAccessRequest,
    SetOrgAllowedModelsRequest, Suspension,
};
use crate::management::runtime::{self, key_hint};
use crate::management::slug;
use crate::proxy::registry::Unusable;
use crate::api::extract::{ApiChange, ApiJson, ApiPath, ApiQuery};
use crate::api::pagination::{rows_of, RowsQuery};

/// Whether `ctx` may act, in `org_id`, on someone whose role there is, or would be, each of `theirs`: the master key on
/// anyone, and a person where their own role there allows it (`auth::permissions::may_act_on`). So nobody demotes a peer
/// to reach them, raises someone to their own level, or removes someone they could not demote. Acting on oneself
/// (leaving) is for the caller to allow.
pub(crate) async fn may_act_on(state: &AppState, ctx: &KeyContext, org_id: &str, theirs: &[Role]) -> Result<bool, Response> {
    if is_platform_admin(ctx) {
        return Ok(true);
    }
    let Some(caller) = ctx.user.as_ref() else { return Ok(false) };
    match state.db.get_membership(org_id, &caller.user_id).await {
        Ok(mine) => Ok(mine.is_some_and(|mine| theirs.iter().all(|role| crate::auth::permissions::may_act_on(mine, *role)))),
        Err(e) => Err(internal(&e)),
    }
}

/// How often a change to a member or an account is judged, when somebody else's change to them keeps getting in between.
pub(crate) const JUDGED_AT_MOST: usize = 3;

/// The answer when it did every time.
pub(crate) fn changed_meanwhile() -> Response {
    error(StatusCode::CONFLICT, "changed_meanwhile", "Somebody else keeps changing this person's role. Look at it again, then try again.")
}

/// Who revoked invitations, for their `invitation.revoke` entries.
#[derive(Clone, Copy)]
pub(crate) enum Revoker<'a> {
    /// The request's principal.
    Principal(&'a KeyContext),
    /// A confirmed reset link, which no principal sends: the entries name
    /// the account it reset.
    ResetLink { account_id: &'a str, account_email: &'a str },
}

/// Audit each of `revoked` as `invitation.revoke`, filed under its own org,
/// with `reason` when the revoke came with a change: every revoke, by hand or
/// with a removal, a role change, a deactivation or a reset, goes through
/// here. It waits for the entries, so they are in before the answer goes out.
pub(crate) async fn audit_revoked_invitations(state: &AppState, by: Revoker<'_>, revoked: &[Invitation], reason: Option<&str>) {
    if revoked.is_empty() {
        return;
    }
    let actor = match by {
        Revoker::Principal(ctx) => Actor::of(ctx),
        Revoker::ResetLink { account_id, account_email } => Actor::account(account_id, account_email),
    };
    let entries = revoked
        .iter()
        .map(|inv| {
            let mut after = json!({ "email": inv.email, "role": inv.role.as_str() });
            if let Some(reason) = reason {
                after["reason"] = json!(reason);
            }
            entry(actor.clone(), Some(inv.org_id.clone()), "invitation.revoke", "invitation", &inv.id, Some(after))
        })
        .collect();
    if let Err(e) = record(state.db.clone(), entries).await {
        tracing::warn!(error = %e, count = revoked.len(), "the task auditing revoked invitations failed");
    }
}

// ─── Authorization helper ──────────────────────────────────────────────────────

/// What `org_id` is called, for an entry of the audit log.
async fn named_org(state: &AppState, org_id: &str) -> Option<serde_json::Value> {
    state.db.get_organization(org_id).await.ok().flatten().map(|org| json!({ "name": org.name }))
}

fn org_not_found() -> Response {
    error(StatusCode::NOT_FOUND, "org_not_found", "Organization not found")
}

/// The 403 for an app connected through OAuth that reaches for an organization its sign-in wasn't approved for.
fn outside_the_grant() -> Response {
    forbidden("this app was approved for another organization")
}

/// Lets through a member of `org_id` whose role has `perm`, and the master
/// key for an org there is; otherwise the `Response` to send (403, 404, 500).
/// Bearer API keys (no session user) can never manage orgs.
async fn require_member_perm(
    state: &AppState,
    ctx: &KeyContext,
    org_id: &str,
    perm: Permission,
) -> Result<(), Response> {
    // Platform admin (master key) is bound to no tenant and may act on any org.
    // Mirrors authorize_global_user_admin, which gates the global user routes to
    // the master key. This is the BYO-key admin path: hosted ops can set/list/
    // delete any org's provider credentials without a browser session. No
    // membership shows it that the org is there, so it is told when it isn't.
    if is_platform_admin(ctx) {
        return match state.db.get_organization(org_id).await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(org_not_found()),
            Err(e) => Err(internal(&e)),
        };
    }
    let user = ctx.user.as_ref().ok_or_else(person_or_master_key_required)?;
    if !within_grant(ctx, org_id) {
        return Err(outside_the_grant());
    }
    match state.db.get_membership(org_id, &user.user_id).await {
        Ok(Some(role)) if role_has(role, perm) => Ok(()),
        Ok(Some(_)) => Err(missing_permission(perm.as_str())),
        Ok(None) => Err(forbidden("not a member of this organization")),
        Err(e) => Err(internal(&e)),
    }
}

/// Resolve the app's owning org id, or an error Response (404/500).
async fn org_for_app(state: &AppState, app_id: &str) -> Result<(Application, String), Response> {
    match state.db.get_application(app_id).await {
        Ok(Some(app)) => {
            let org_id = app.org_id.clone();
            Ok((app, org_id))
        }
        Ok(None) => Err(error(StatusCode::NOT_FOUND, "app_not_found", "Application not found")),
        Err(e) => Err(internal(&e)),
    }
}

// ─── Views / request bodies ─────────────────────────────────────────────────────

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OrgView {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub plan: String,
    /// `active`, or `suspended`.
    pub status: String,
    /// Null unless the gateway's operator suspended it: then it reads what it
    /// has, and makes and changes nothing (403 `org_suspended`).
    pub suspended: Option<Suspension>,
}

impl OrgView {
    pub fn of(o: Organization, suspended: Option<Suspension>) -> Self {
        Self { id: o.id, name: o.name, slug: o.slug, plan: o.plan, status: o.status, suspended }
    }
}

/// An organization that is new, which nobody has suspended.
impl From<Organization> for OrgView {
    fn from(o: Organization) -> Self {
        Self::of(o, None)
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OrgSummary {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub role: String,
    /// Null unless the gateway's operator suspended it (`GET /v1/orgs/{id}`).
    pub suspended: Option<Suspension>,
    /// `name` or `slug`, where it has more than 256 characters: it is cut here,
    /// and `GET /v1/orgs/{id}` has it whole. Absent when neither is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

impl OrgSummary {
    pub fn of((org, role): (crate::db::Listed<Organization>, Role), suspended: &mut std::collections::HashMap<String, Suspension>) -> Self {
        let Organization { id, name, slug, .. } = org.row;
        Self { suspended: suspended.remove(&id), id, name, slug, role: role.as_str().to_string(), left_out: org.left_out }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MemberView {
    pub org_id: String,
    pub user_id: String,
    pub email: String,
    pub role: String,
    pub created_at: String,
    /// `email`, when it has more than 256 characters and is cut here. Absent
    /// otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

impl From<crate::db::Listed<OrganizationMember>> for MemberView {
    fn from(m: crate::db::Listed<OrganizationMember>) -> Self {
        let OrganizationMember { org_id, user_id, email, role, created_at } = m.row;
        Self { org_id, user_id, email, role: role.as_str().to_string(), created_at: created_at.to_rfc3339(), left_out: m.left_out }
    }
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateOrgRequest {
    #[schema(max_length = 256)]
    pub name: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateOrgRequest {
    /// The organization's new name.
    #[schema(max_length = 256)]
    pub name: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateAppRequest {
    /// The app's name.
    #[schema(max_length = 256)]
    pub name: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateAppRequest {
    /// The app's new name.
    #[schema(max_length = 256)]
    pub name: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct AddMemberRequest {
    /// Whom to invite, by e-mail address.
    #[schema(max_length = 256)]
    pub email: String,
    /// Their role in the organization, which must be below your own.
    pub role: Role,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateMemberRequest {
    /// Their new role, which must be below your own.
    pub role: Role,
}

/// Renamed in the OpenAPI schema to `OrgTransferOwnerRequest` to avoid a
/// component name collision with `users::TransferOwnerRequest`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[schema(as = OrgTransferOwnerRequest)]
pub struct TransferOwnerRequest {
    /// The account that takes over. (`new_owner_id`, as `POST
    /// /v1/users/transfer-owner` calls it, works too.)
    #[serde(alias = "new_owner_id")]
    #[schema(max_length = 256)]
    pub new_owner_user_id: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateProviderCredentialRequest {
    /// A provider's name as `GET /v1/providers` has it, in lower case.
    #[schema(max_length = 256)]
    pub provider: String,
    #[schema(schema_with = crate::types::free_json::credentials)]
    pub credentials: serde_json::Value,
}

// ─── POST /v1/orgs ───────────────────────────────────────────────────────────

/// POST /v1/orgs — Create an organization owned by the caller: any signed-in person, and in single-tenant mode one who manages the deployment.
#[utoipa::path(
    post,
    path = "/v1/orgs",
    request_body = CreateOrgRequest,
    responses(
        (status = 200, description = "Organization created. On a hosted gateway whose operator gives organizations a default budget on its vendor keys, only the one that a sign-up makes has it: this one starts with a budget of 0 there, and runs on vendor keys of its own until the operator gives it another.", body = OrgView),
        (status = 400, description = "`invalid_name`: the name is empty", body = crate::types::ErrorResponse),
        (status = 401, description = "Not authenticated", body = crate::types::ErrorResponse),
        (status = 403, description = "`session_required`: an API key asked. In single-tenant mode, only the deployment's Owner or an Admin makes organizations", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn create_org(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiJson(body): ApiJson<CreateOrgRequest>,
) -> Response {
    let Some(user) = ctx.user.as_ref() else { return person_required(&state, &ctx) };
    if ctx.oauth_grant_id.is_some() {
        return forbidden("an app connected through OAuth acts only in the organization it was approved for");
    }
    // Single-tenant: a new org is the deployment's to make. Its maker owns
    // it, keys and apps included, so a viewer or member making one would
    // hold more than their role in the deployment gives them.
    if state.mode == Mode::SingleTenant {
        if let Err(resp) = crate::api::handlers::management::require_gateway_admin(&state, &ctx) {
            return resp;
        }
    }

    let name = body.name.trim().to_string();
    if name.is_empty() {
        return error(StatusCode::BAD_REQUEST, "invalid_name", "Organization name is required");
    }

    // The gateway's default budget is for whoever signs up, once: with another for each organization that they make, it would
    // bound nobody. So one made here starts with limits of its own, a budget of 0, until the operator sets others or takes them
    // away. That goes for a default that was set through another replica just now.
    if state.mode == Mode::Hosted {
        crate::management::runtime::catch_up_with_settings(&state).await;
    }
    let by_default = state.router.default_budget(crate::management::types::EntityType::OrgCap);
    let cap_usd = (state.mode == Mode::Hosted && by_default.is_some()).then_some(0.0);
    let org = match slug::new_org(state.db.as_ref(), &name, crate::db::OrgOwner::Existing(&user.user_id), cap_usd).await {
        Ok(org) => org,
        Err(e) => return internal(&e),
    };
    audit(&state, &ctx, Some(&org.id), "org.create", "organization", &org.id, Some(json!({ "name": org.name })));

    (StatusCode::OK, Json(OrgView::from(org))).into_response()
}

// ─── GET /v1/orgs ──────────────────────────────────────────────────────────────

/// GET /v1/orgs — List the orgs the caller belongs to (any session user).
#[utoipa::path(
    get,
    path = "/v1/orgs",
    params(RowsQuery),
    responses(
        (status = 200, description = "Organizations the caller belongs to, the oldest first", body = Vec<OrgSummary>),
        (status = 401, description = "Not authenticated", body = crate::types::ErrorResponse),
        (status = 403, description = "`session_required`: an API key asked, and this answers a signed-in person", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn list_orgs(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiQuery(rows): ApiQuery<RowsQuery>,
) -> Response {
    let Some(user) = ctx.user.as_ref() else { return person_required(&state, &ctx) };
    let (page, most) = rows.page();
    // An app connected through OAuth sees only the org it was approved for.
    match state.db.list_orgs_for_user(&user.user_id, granted_org(&ctx), page, most).await {
        Ok((orgs, total)) => {
            let ids: Vec<String> = orgs.iter().map(|(org, _)| org.row.id.clone()).collect();
            let mut suspended = match state.db.suspensions_of(&ids).await {
                Ok(suspended) => suspended,
                Err(e) => return internal(&e),
            };
            rows_of(orgs.into_iter().map(|org| OrgSummary::of(org, &mut suspended)), total, (page, most))
        }
        Err(e) => internal(&e),
    }
}

// ─── GET /v1/orgs/{id} ───────────────────────────────────────────────────────

/// GET /v1/orgs/{id} — Get an organization (requires org:read membership).
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}",
    params(("id" = String, Path, description = "Organization ID")),
    responses(
        (status = 200, description = "Organization", body = OrgView),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn get_org(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::OrgRead).await {
        return resp;
    }
    match state.db.get_organization(&id).await {
        Ok(Some(org)) => shown(&state, org).await,
        Ok(None) => org_not_found(),
        Err(e) => internal(&e),
    }
}

/// `org` as it is answered with, and whether it is suspended.
async fn view_of(state: &AppState, org: Organization) -> Result<OrgView, sqlx::Error> {
    let mut found = state.db.suspensions_of(std::slice::from_ref(&org.id)).await?;
    let suspended = found.remove(&org.id);
    Ok(OrgView::of(org, suspended))
}

/// The answer that shows `org`.
pub(super) async fn shown(state: &AppState, org: Organization) -> Response {
    match view_of(state, org).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(e) => internal(&e),
    }
}

// ─── PATCH /v1/orgs/{id} ─────────────────────────────────────────────────────

/// PATCH /v1/orgs/{id} — Rename an organization (requires org:write membership).
#[utoipa::path(
    patch,
    path = "/v1/orgs/{id}",
    params(("id" = String, Path, description = "Organization ID")),
    request_body = UpdateOrgRequest,
    responses(
        (status = 200, description = "Updated organization", body = OrgView),
        (status = 400, description = "`invalid_name`: the name is empty", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn patch_org(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiChange(body, sent_back): ApiChange<UpdateOrgRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::OrgWrite).await {
        return resp;
    }
    let was = match state.db.get_organization(&id).await {
        Ok(Some(org)) => view_of(&state, org).await,
        Ok(None) => return org_not_found(),
        Err(e) => Err(e),
    };
    let mut was = match was {
        Ok(view) => json!(view),
        Err(e) => return internal(&e),
    };
    // A row of somebody's organizations has their own role there too.
    if let (Some(_), Some(user)) = (sent_back.get("role"), &ctx.user) {
        match state.db.get_membership(&id, &user.user_id).await {
            Ok(role) => was["role"] = role.map(|role| role.as_str()).into(),
            Err(e) => return internal(&e),
        }
    }
    let named = json!({ "name": was["name"] });
    if let Err(resp) = sent_back.still(was) {
        return resp;
    }
    let name = body.name.trim();
    if name.is_empty() {
        return error(StatusCode::BAD_REQUEST, "invalid_name", "Organization name is required");
    }
    match state.db.update_organization(&id, Some(name)).await {
        Ok(Some(org)) => {
            audit(&state, &ctx, Some(&id), "org.update", "organization", &id, Change { before: Some(named), after: Some(json!({ "name": org.name })) });
            shown(&state, org).await
        }
        Ok(None) => org_not_found(),
        Err(e) => internal(&e),
    }
}

// ─── DELETE /v1/orgs/{id} ────────────────────────────────────────────────────

/// DELETE /v1/orgs/{id} — Delete an organization (requires org:delete membership).
#[utoipa::path(
    delete,
    path = "/v1/orgs/{id}",
    params(("id" = String, Path, description = "Organization ID")),
    responses(
        (status = 204, description = "Deleted, with its applications, keys, members, budgets, logs, generations and their files. What its requests cost stays in the reports of whoever runs the gateway, added up by day, model, provider, medium and status: nothing of who asked for what"),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
        (status = 409, description = "`cannot_delete_default_org`: in single-tenant mode, the organization the deployment runs on", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn delete_org(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::OrgDelete).await {
        return resp;
    }
    if state.mode == Mode::SingleTenant && id == DEFAULT_ORG_ID {
        return error(StatusCode::CONFLICT, "cannot_delete_default_org", "This is the organization the deployment runs on, so it can't be deleted");
    }
    // Read before the rows go: its running jobs are stopped (SEC-INMEM), on
    // the credentials the delete also takes.
    let running = crate::api::handlers::jobs_left_running(&state, &id, None).await;
    let was = Change { before: named_org(&state, &id).await, after: None };
    // On a task the request waits for: a caller (or a proxy) that hangs up
    // while a large org is deleted can't roll the delete back, and what
    // follows it still runs.
    let deleted = {
        let (state, id) = (state.clone(), id.clone());
        // Who deleted it, for the log that outlives the org's own.
        let filed_under = crate::api::audit::audit_org(state.mode, None);
        let entry = crate::api::audit::entry(crate::api::audit::Actor::of(&ctx), filed_under, "org.delete", "organization", &id, was);
        crate::shutdown::spawn_tracked(async move {
            let deleted = state.db.delete_organization(&id, Some(&entry)).await;
            if let Ok(true) = deleted {
                crate::api::handlers::stop_jobs_left_running(&state, running, &[]).await;
                // The delete recorded the files its apps kept in litegen's own
                // store (migration 031): deleted from now on, until they're gone.
                // Files in an app's own bucket are the customer's and stay.
                crate::proxy::tenant_files::start_deleting(crate::access::present::Presenting::of(&state), "org", &id);
            }
            deleted
        })
    };
    match deleted.await {
        Ok(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(false)) => org_not_found(),
        Ok(Err(e)) => internal(&e),
        Err(e) => internal(&e),
    }
}

// ─── GET /v1/orgs/{id}/members ──────────────────────────────────────────────

/// GET /v1/orgs/{id}/members — List org members (requires member:read membership).
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}/members",
    params(("id" = String, Path, description = "Organization ID"), RowsQuery),
    responses(
        (status = 200, description = "Members, the newest last", body = Vec<MemberView>),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn list_members(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(rows): ApiQuery<RowsQuery>,
) -> Response {
    let (page, most) = rows.page();
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::MemberRead).await {
        return resp;
    }
    match state.db.list_org_members(&id, page, most).await {
        Ok((members, total)) => rows_of(members.into_iter().map(MemberView::from), total, (page, most)),
        Err(e) => internal(&e),
    }
}

// ─── POST /v1/orgs/{id}/members ─────────────────────────────────────────────

/// POST /v1/orgs/{id}/members — Invite a member to this org (requires member:invite).
#[utoipa::path(
    post,
    path = "/v1/orgs/{id}/members",
    params(("id" = String, Path, description = "Organization ID")),
    request_body = AddMemberRequest,
    responses(
        (status = 200, description = "Invitation created", body = crate::api::handlers::users::InviteResponse),
        (status = 400, description = "Bad request (`cannot_invite_owner`, `invalid_email`)", body = crate::types::ErrorResponse),
        (status = 401, description = "Not authenticated, or `sign_in_ended`: your sign-in ended while this request ran (a reset, a deactivation or another password change committed), and no invitation was stored.", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden: the invited role must be below your own in the organization (an Admin invites Members and Viewers, an Owner Admins too).", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn invite_member(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<AddMemberRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::MemberInvite).await {
        return resp;
    }
    if body.role == Role::Owner {
        return error(
            StatusCode::BAD_REQUEST,
            "cannot_invite_owner",
            "Cannot invite an Owner directly. Use transfer-owner.",
        );
    }
    // The invited role must be below the inviter's own here, as a role change
    // needs (review round 3b, S4): removing a Member and inviting them back
    // as an Admin promoted past the rule. The master key, any but Owner.
    match may_act_on(&state, &ctx, &id, &[body.role]).await {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::FORBIDDEN, "forbidden_permission", "You may invite only to a role below your own"),
        Err(resp) => return resp,
    }

    let email = match crate::auth::email::account_email(&body.email) {
        Ok(email) => email,
        Err(why) => return error(StatusCode::BAD_REQUEST, "invalid_email", why),
    };
    let inv = Invitation {
        id: uuid::Uuid::new_v4().to_string(),
        email,
        role: body.role,
        token: generate_session_token(),
        invited_by: ctx.user.as_ref().map(|u| u.user_id.clone()),
        org_id: id.clone(),
        expires_at: chrono::Utc::now() + chrono::Duration::days(7),
        used_at: None,
        created_at: chrono::Utc::now(),
    };
    // Stored only while the sender's sign-in is live (review round 6,
    // finding 2): a reset or a deactivation that committed while this ran
    // leaves nothing behind it.
    let Some(from) = crate::api::middleware::sign_in_of(&ctx) else {
        return crate::api::handlers::account::sign_in_ended();
    };
    match state.db.create_invitation_from(&inv, from).await {
        Ok(true) => {}
        Ok(false) => return crate::api::handlers::account::sign_in_ended(),
        Err(e) => return internal(&e),
    }
    // As `POST /v1/users` records it.
    audit(
        &state,
        &ctx,
        Some(&id),
        "invitation.create",
        "invitation",
        &inv.id,
        Some(json!({ "email": inv.email, "role": inv.role.as_str() })),
    );
    crate::api::handlers::users::invitation_created(&state, &inv)
}

// ─── GET /v1/orgs/{id}/invitations ──────────────────────────────────────────

/// An invitation not yet accepted or expired. Its token is shown only when
/// it is made: to send a lost link again, revoke the invitation and invite
/// anew.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PendingInvitation {
    pub id: String,
    pub email: String,
    pub role: String,
    pub org_id: String,
    /// The account that sent it; null when the master key did.
    #[schema(required = true)]
    pub invited_by: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    /// `email`, when it has more than 256 characters and is cut here. Absent
    /// otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

impl From<crate::db::Listed<Invitation>> for PendingInvitation {
    fn from(crate::db::Listed { row: i, left_out }: crate::db::Listed<Invitation>) -> Self {
        Self {
            left_out,
            id: i.id,
            email: i.email,
            role: i.role.as_str().to_string(),
            org_id: i.org_id,
            invited_by: i.invited_by,
            created_at: i.created_at.to_rfc3339(),
            expires_at: i.expires_at.to_rfc3339(),
        }
    }
}

/// GET /v1/orgs/{id}/invitations — List an org's pending invitations (requires member:invite).
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}/invitations",
    params(("id" = String, Path, description = "Organization ID"), RowsQuery),
    responses(
        (status = 200, description = "The org's invitations not yet accepted or expired, newest first, without their tokens", body = Vec<PendingInvitation>),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn list_invitations(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(rows): ApiQuery<RowsQuery>,
) -> Response {
    let (page, most) = rows.page();
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::MemberInvite).await {
        return resp;
    }
    // Expiry on this process's clock, as accepting judges it.
    match state.db.list_unused_invitations(&id, chrono::Utc::now(), page, most).await {
        Ok((invitations, total)) => rows_of(invitations.into_iter().map(PendingInvitation::from), total, (page, most)),
        Err(e) => internal(&e),
    }
}

// ─── DELETE /v1/orgs/{id}/invitations/{invitation_id} ───────────────────────

/// DELETE /v1/orgs/{id}/invitations/{invitation_id} — Revoke an invitation (requires invitation:revoke).
#[utoipa::path(
    delete,
    path = "/v1/orgs/{id}/invitations/{invitation_id}",
    params(
        ("id" = String, Path, description = "Organization ID"),
        ("invitation_id" = String, Path, description = "Invitation ID"),
    ),
    responses(
        (status = 204, description = "Revoked: its token no longer accepts"),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "No invitation with this id in this org.", body = crate::types::ErrorResponse),
        (status = 409, description = "`invitation_accepted`: the invitation was already accepted; remove the member instead.", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn revoke_invitation(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath((id, invitation_id)): ApiPath<(String, String)>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::InvitationRevoke).await {
        return resp;
    }
    match state.db.revoke_invitation(&id, &invitation_id).await {
        Ok(Some(inv)) => {
            audit_revoked_invitations(&state, Revoker::Principal(&ctx), std::slice::from_ref(&inv), None).await;
            StatusCode::NO_CONTENT.into_response()
        }
        // Nothing revoked: the delete takes only an unaccepted one, so it is
        // atomic against accepting (review A6). Accepted is final; tell it
        // apart from one the org doesn't have.
        Ok(None) => match state.db.invitation_accepted(&id, &invitation_id).await {
            Ok(true) => error(StatusCode::CONFLICT, "invitation_accepted", "The invitation was already accepted; remove the member instead"),
            Ok(false) => error(StatusCode::NOT_FOUND, "invitation_not_found", "No invitation with this id in this org"),
            Err(e) => internal(&e),
        },
        Err(e) => internal(&e),
    }
}

// ─── PATCH /v1/orgs/{id}/members/{user_id} ──────────────────────────────────

/// A member's role was changed.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MemberChanged {
    pub ok: bool,
}

/// PATCH /v1/orgs/{id}/members/{user_id} — Change a member's role (requires member:write).
#[utoipa::path(
    patch,
    path = "/v1/orgs/{id}/members/{user_id}",
    params(
        ("id" = String, Path, description = "Organization ID"),
        ("user_id" = String, Path, description = "Member user ID"),
    ),
    request_body = UpdateMemberRequest,
    responses(
        (status = 200, description = "Updated", body = MemberChanged),
        (status = 400, description = "Cannot change owner via this endpoint", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden: you must outrank the member's current role, and may not grant a role at or above your own.", body = crate::types::ErrorResponse),
        (status = 404, description = "Member not found", body = crate::types::ErrorResponse),
        (status = 409, description = "`changed_meanwhile`: somebody else keeps changing the member at the same moment", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn patch_member(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath((id, user_id)): ApiPath<(String, String)>,
    ApiChange(body, sent_back): ApiChange<UpdateMemberRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::MemberWrite).await {
        return resp;
    }
    // Cannot promote-to or demote-from Owner here; use transfer-owner instead.
    if body.role == Role::Owner {
        return error(
            StatusCode::BAD_REQUEST,
            "cannot_set_owner",
            "Cannot assign the Owner role here. Use transfer-owner.",
        );
    }
    for _ in 0..JUDGED_AT_MOST {
        let current = match state.db.get_membership(&id, &user_id).await {
            Ok(Some(Role::Owner)) => {
                return error(StatusCode::BAD_REQUEST, "cannot_demote_owner", "Cannot change the Owner's role. Use transfer-owner.");
            }
            Ok(Some(role)) => role,
            Ok(None) => return error(StatusCode::NOT_FOUND, "member_not_found", "Member not found"),
            Err(e) => return internal(&e),
        };
        // Now that they are known to be a member: whose address somebody else's is, is nobody's to try out here.
        let mut now = json!({ "org_id": id, "user_id": user_id });
        if sent_back.get("email").is_some() {
            match state.db.get_user_by_id(&user_id).await {
                Ok(account) => now["email"] = account.map(|account| account.email).into(),
                Err(e) => return internal(&e),
            }
        }
        if let Err(resp) = sent_back.still(now) {
            return resp;
        }
        match may_act_on(&state, &ctx, &id, &[current, body.role]).await {
            Ok(true) => {}
            Ok(false) => {
                return error(
                    StatusCode::FORBIDDEN,
                    "forbidden_permission",
                    "You must outrank the member's current role, and may not grant a role at or above your own",
                );
            }
            Err(resp) => return resp,
        }
        // Single-tenant, the deployment's org: the account's own role moves
        // with the membership, as `PATCH /v1/users/{id}` moves it. The Users
        // page, `/v1/auth/me` and hooks report it.
        let changed = if state.mode == Mode::SingleTenant && id == DEFAULT_ORG_ID {
            match state.db.update_user_with_revoked(&user_id, Some(body.role), None, None, Some((&id, Some(current)))).await {
                Err(sqlx::Error::RowNotFound) => Ok(None),
                done => done.map(|done| done.map(|(_, revoked)| revoked)),
            }
        } else {
            state.db.change_member_role(&id, &user_id, current, body.role).await
        };
        let revoked = match changed {
            Ok(Some(revoked)) => revoked,
            Ok(None) => continue,
            Err(e) => return internal(&e),
        };
        audit_revoked_invitations(&state, Revoker::Principal(&ctx), &revoked, Some("inviter_role_changed")).await;
        let after = json!({ "role": body.role.as_str(), "previous_role": current.as_str() });
        audit(&state, &ctx, Some(&id), "org.member.update", "membership", &user_id, Some(after));
        return (StatusCode::OK, Json(MemberChanged { ok: true })).into_response();
    }
    changed_meanwhile()
}

// ─── DELETE /v1/orgs/{id}/members/{user_id} ─────────────────────────────────

/// DELETE /v1/orgs/{id}/members/{user_id} — Remove a member (requires member:remove), or leave, by naming yourself.
#[utoipa::path(
    delete,
    path = "/v1/orgs/{id}/members/{user_id}",
    params(
        ("id" = String, Path, description = "Organization ID"),
        ("user_id" = String, Path, description = "Member user ID"),
    ),
    responses(
        (status = 204, description = "Removed"),
        (status = 400, description = "Cannot remove owner", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden: removing someone else takes `member:remove` and a role above theirs. Anyone but the Owner may remove themselves (leave).", body = crate::types::ErrorResponse),
        (status = 404, description = "Member not found", body = crate::types::ErrorResponse),
        (status = 409, description = "`changed_meanwhile`: somebody else keeps changing the member at the same moment", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn remove_member(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath((id, user_id)): ApiPath<(String, String)>,
) -> Response {
    let leaving = ctx.user.as_ref().is_some_and(|u| u.user_id == user_id);
    if leaving {
        if !within_grant(&ctx, &id) {
            return outside_the_grant();
        }
    } else if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::MemberRemove).await {
        return resp;
    }
    for _ in 0..JUDGED_AT_MOST {
        let theirs = match state.db.get_membership(&id, &user_id).await {
            Ok(Some(Role::Owner)) => {
                return error(StatusCode::BAD_REQUEST, "cannot_remove_owner", "Cannot remove the Owner. Transfer ownership first.");
            }
            Ok(Some(role)) => role,
            Ok(None) => return error(StatusCode::NOT_FOUND, "member_not_found", "Member not found"),
            Err(e) => return internal(&e),
        };
        if !leaving {
            match may_act_on(&state, &ctx, &id, &[theirs]).await {
                Ok(true) => {}
                Ok(false) => {
                    return error(
                        StatusCode::FORBIDDEN,
                        "forbidden_permission",
                        "You must outrank the member to remove them (removing yourself, to leave, is allowed)",
                    );
                }
                Err(resp) => return resp,
            }
        }
        let revoked = match state.db.remove_org_member(&id, &user_id, theirs).await {
            Ok(Some(revoked)) => revoked,
            Ok(None) => continue,
            Err(e) => return internal(&e),
        };
        audit_revoked_invitations(&state, Revoker::Principal(&ctx), &revoked, Some("member_removed")).await;
        let who = json!({ "email": email_of(&state, &user_id).await, "role": theirs.as_str() });
        audit(&state, &ctx, Some(&id), "org.member.remove", "membership", &user_id, Change::of(who));
        // Single-tenant: an account with no membership left holds nothing, so
        // its sessions end now rather than idling until they expire.
        // (Generating also needs an org: `check_generation_principal`.)
        if state.mode == Mode::SingleTenant {
            match state.db.memberships_of(&user_id, 1).await {
                Ok(orgs) if orgs.is_empty() => {
                    if let Err(e) = state.db.delete_user_sessions(&user_id, None).await {
                        tracing::warn!(user_id = %user_id, error = %e, "removed member's sessions could not be ended");
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(user_id = %user_id, error = %e, "could not tell whether a removed member has another membership"),
            }
        }
        return StatusCode::NO_CONTENT.into_response();
    }
    changed_meanwhile()
}

// ─── POST /v1/orgs/{id}/transfer-owner ──────────────────────────────────────

/// POST /v1/orgs/{id}/transfer-owner — Transfer ownership (requires org:transfer_owner).
#[utoipa::path(
    post,
    path = "/v1/orgs/{id}/transfer-owner",
    operation_id = "transfer_org_owner",
    params(("id" = String, Path, description = "Organization ID")),
    request_body = TransferOwnerRequest,
    responses(
        (status = 204, description = "Ownership transferred"),
        (status = 400, description = "`user_inactive`: the new Owner's account is deactivated", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Target not a member", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn transfer_owner(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<TransferOwnerRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::OrgTransferOwner).await {
        return resp;
    }
    // Single-tenant: the default org's Owner is the deployment's, which the
    // account role records too (`/v1/users/transfer-owner`); both move together.
    let change = transfer(&state, &ctx, &id, &body.new_owner_user_id).await;
    let moved = if state.mode == Mode::SingleTenant && id == DEFAULT_ORG_ID {
        state.db.transfer_deployment_owner(&id, &body.new_owner_user_id).await
    } else {
        state.db.transfer_org_owner(&id, &body.new_owner_user_id).await
    };
    match moved {
        Ok(true) => {
            audit(&state, &ctx, Some(&id), "org.transfer_owner", "organization", &body.new_owner_user_id, change);
            StatusCode::NO_CONTENT.into_response()
        }
        // An Owner no one can sign in as would leave the org without one.
        Ok(false) => error(StatusCode::BAD_REQUEST, "user_inactive", "Cannot transfer ownership to an inactive user"),
        Err(sqlx::Error::RowNotFound) => error(StatusCode::NOT_FOUND, "not_a_member", "Target user is not a member of this organization"),
        Err(e) => internal(&e),
    }
}

// ─── GET /v1/orgs/{id}/apps ─────────────────────────────────────────────────

/// GET /v1/orgs/{id}/apps — List applications in an org (requires app:read).
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}/apps",
    params(("id" = String, Path, description = "Organization ID"), RowsQuery),
    responses(
        (status = 200, description = "Applications, the oldest first", body = Vec<crate::types::ListedApplication>),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn list_apps(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(rows): ApiQuery<RowsQuery>,
) -> Response {
    let (page, most) = rows.page();
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::AppRead).await {
        return resp;
    }
    match state.db.list_apps_for_org(&id, page, most).await {
        Ok((apps, total)) => rows_of(apps.into_iter().map(crate::types::ListedApplication::from), total, (page, most)),
        Err(e) => internal(&e),
    }
}

// ─── POST /v1/orgs/{id}/apps ────────────────────────────────────────────────

/// POST /v1/orgs/{id}/apps — Create an application (requires app:write).
#[utoipa::path(
    post,
    path = "/v1/orgs/{id}/apps",
    params(("id" = String, Path, description = "Organization ID")),
    request_body = CreateAppRequest,
    responses(
        (status = 200, description = "Application created", body = crate::types::Application),
        (status = 400, description = "`invalid_name`: the name is empty", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn create_app(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<CreateAppRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &id, Permission::AppWrite).await {
        return resp;
    }
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return error(StatusCode::BAD_REQUEST, "invalid_name", "Application name is required");
    }
    let app = match slug::new_app(state.db.as_ref(), &id, &name).await {
        Ok(app) => app,
        Err(e) => return internal(&e),
    };
    audit(&state, &ctx, Some(&id), "org.app.create", "application", &app.id, Some(json!({ "name": app.name })));
    (StatusCode::OK, Json(app)).into_response()
}

// ─── GET /v1/apps/{app_id} ───────────────────────────────────────────────────

/// GET /v1/apps/{app_id} — Get an application; authorizes via its org (app:read).
#[utoipa::path(
    get,
    path = "/v1/apps/{app_id}",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 200, description = "Application", body = crate::types::Application),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn get_app(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (app, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::AppRead).await {
        return resp;
    }
    (StatusCode::OK, Json(app)).into_response()
}

// ─── PATCH /v1/apps/{app_id} ─────────────────────────────────────────────────

/// PATCH /v1/apps/{app_id} — Rename an application (app:write via its org).
#[utoipa::path(
    patch,
    path = "/v1/apps/{app_id}",
    params(("app_id" = String, Path, description = "Application ID")),
    request_body = UpdateAppRequest,
    responses(
        (status = 200, description = "Updated application", body = crate::types::Application),
        (status = 400, description = "`invalid_name`: the name is empty", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn patch_app(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
    ApiChange(body, sent_back): ApiChange<UpdateAppRequest>,
) -> Response {
    let (was, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::AppWrite).await {
        return resp;
    }
    if let Err(resp) = sent_back.still(json!({ "id": was.id, "org_id": was.org_id, "slug": was.slug, "status": was.status })) {
        return resp;
    }
    let name = body.name.trim();
    if name.is_empty() {
        return error(StatusCode::BAD_REQUEST, "invalid_name", "Application name is required");
    }
    match state.db.update_application(&app_id, Some(name)).await {
        Ok(Some(app)) => {
            audit(&state, &ctx, Some(&org_id), "org.app.update", "application", &app_id, Change { before: Some(json!({ "name": was.name })), after: Some(json!({ "name": app.name })) });
            (StatusCode::OK, Json(app)).into_response()
        }
        Ok(None) => error(StatusCode::NOT_FOUND, "app_not_found", "Application not found"),
        Err(e) => internal(&e),
    }
}

// ─── DELETE /v1/apps/{app_id} ────────────────────────────────────────────────

/// DELETE /v1/apps/{app_id} — Delete an application (app:delete via its org).
#[utoipa::path(
    delete,
    path = "/v1/apps/{app_id}",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 204, description = "Deleted, with its keys, budgets, logs, generations and their files. Its running jobs are cancelled, and give back what they were charged. What its requests cost stays in the organization's spend reports, added up by day, model, provider, medium and status: nothing of who asked for what"),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
        (status = 409, description = "`cannot_delete_default_app`: in single-tenant mode, the application the deployment runs on", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn delete_app(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (app, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::AppDelete).await {
        return resp;
    }
    if state.mode == Mode::SingleTenant && app_id == DEFAULT_APP_ID {
        return error(StatusCode::CONFLICT, "cannot_delete_default_app", "This is the application the deployment runs on, so it can't be deleted");
    }
    // Read before the rows go: its running jobs are stopped (SEC-INMEM).
    let running = crate::api::handlers::jobs_left_running(&state, &org_id, Some(&app_id)).await;
    // On a task the request waits for, as an org's delete is.
    let deleted = {
        let (state, app_id) = (state.clone(), app_id.clone());
        crate::shutdown::spawn_tracked(async move {
            let deleted = state.db.delete_application(&app_id).await;
            if let Ok(Some(cancelled)) = &deleted {
                crate::api::handlers::stop_jobs_left_running(&state, running, cancelled).await;
                // The delete recorded the files it kept in litegen's own store
                // (migration 031), as an org's delete does.
                crate::proxy::tenant_files::start_deleting(crate::access::present::Presenting::of(&state), "app", &app_id);
                audit(&state, &ctx, Some(&org_id), "org.app.delete", "application", &app_id, Change::of(json!({ "name": app.name })));
            }
            deleted
        })
    };
    match deleted.await {
        Ok(Ok(Some(_))) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(None)) => error(StatusCode::NOT_FOUND, "app_not_found", "Application not found"),
        Ok(Err(e)) => internal(&e),
        Err(e) => internal(&e),
    }
}

/// Credentials in the shape `provider` takes, as its catalog entry describes
/// them: `{"credential_sets":[{"key_id":"…","key_secret":"…"}]}`.
fn credentials_for(provider: &str) -> serde_json::Value {
    let Some(entry) = crate::proxy::registry::provider_catalog().into_iter().find(|p| p.name == provider) else { return json!({}) };
    let set: serde_json::Map<String, serde_json::Value> = entry.fields.into_iter().filter(|f| !f.optional).map(|f| (f.key, json!("…"))).collect();
    json!({ (entry.pool_field): [set] })
}

/// What `credentials` says beside the keys, of what `provider`'s catalog entry asks for: a region, a workspace. Whatever else
/// somebody put there stays sealed, since nobody knows what it is.
fn settings_in(provider: &str, credentials: &serde_json::Value) -> std::collections::BTreeMap<String, String> {
    let asked = crate::proxy::registry::provider_catalog().into_iter().find(|p| p.name == provider).map(|p| p.settings).unwrap_or_default();
    asked.into_iter().filter(|f| !f.secret).filter_map(|f| credentials[&f.key].as_str().map(|v| v.to_string()).map(|v| (f.key, v))).collect()
}

/// [`settings_in`] the credential `org_id` has stored for `provider`. One that can't be opened, because the deployment's
/// secrets key changed, has none to show: it serves no generation either, until it is stored again.
async fn stored_settings(state: &AppState, org_id: &str, provider: &str) -> Result<std::collections::BTreeMap<String, String>, sqlx::Error> {
    let Some(key) = state.secrets_key else { return Ok(Default::default()) };
    let Some((sealed, nonce)) = state.db.get_org_provider_credential(org_id, provider).await? else { return Ok(Default::default()) };
    let opened = crate::auth::secrets::decrypt(&key, &sealed, &nonce).ok().and_then(|text| serde_json::from_slice(&text).ok());
    Ok(opened.map(|credentials| settings_in(provider, &credentials)).unwrap_or_default())
}

/// The orgs' own vendor keys kept under a name no provider has, `(org, name)`: no generation finds them, so those orgs run
/// on the gateway's keys, or on none. Saving one is refused now; the ones from before are named at startup.
pub async fn keys_of_unknown_providers(db: &dyn DatabaseStore) -> Result<Vec<(String, String)>, sqlx::Error> {
    let mut kept = db.every_org_provider_credential().await?;
    kept.retain(|key| !runtime::known_provider(&key.provider));
    Ok(kept.into_iter().map(|key| (key.org_id, key.provider)).collect())
}

/// What a start says of the orgs' own vendor keys that it can't open, without a secrets key or with another than they were
/// stored with. What those orgs ask for there is refused (`submit::own_credential_of`), and nobody would know before the first
/// of them writes in.
pub async fn keys_that_cannot_be_opened(db: &dyn DatabaseStore, config: &crate::config::AppConfig) -> Result<Option<String>, sqlx::Error> {
    use crate::util::words::listed;
    let secrets_key = config.secrets_key.as_deref().and_then(crate::access::signing::decode_key);
    let mut kept = db.every_org_provider_credential().await?;
    kept.retain(|key| secrets_key.is_none_or(|secrets| crate::auth::secrets::decrypt(&secrets, &key.ciphertext, &key.nonce).is_err()));
    if kept.is_empty() {
        return Ok(None);
    }
    let orgs: std::collections::BTreeSet<&str> = kept.iter().map(|key| key.org_id.as_str()).collect();
    let providers: std::collections::BTreeSet<&str> = kept.iter().map(|key| key.provider.as_str()).collect();
    let whose = if orgs.len() == 1 { "1 organization".to_string() } else { format!("{} organizations", orgs.len()) };
    let why = if secrets_key.is_some() { "with the LITEGEN__SECRETS_KEY that is set" } else { "without the LITEGEN__SECRETS_KEY they were stored with" };
    Ok(Some(format!(
        "vendor keys that {whose} stored (for {}) can't be opened {why}: whatever is asked for on them is refused, and never made on the gateway's own. Set the \
         key they were stored with (docs/RUNBOOK.md, \"LITEGEN__SECRETS_KEY is lost\")",
        listed(providers, "and"),
    )))
}

/// Derive a safe, non-secret display hint from a credential blob. Shows the last
/// four characters of the first key and, for pools, how many more there are —
/// e.g. `…1234`, `…1234 (+2 more)`. Handles bearer (`api_key`/`api_keys`) and
/// signing (`key_id`/`credential_sets`) shapes. Returns `None` when nothing
/// suitable is present.
fn derive_display_hint(creds: &serde_json::Value) -> Option<String> {
    let with_count = |hint: String, n: usize| {
        if n > 1 { format!("{hint} (+{} more)", n - 1) } else { hint }
    };
    let first_str = |arr: &[serde_json::Value], field: &str| -> Option<String> {
        arr.iter()
            .filter_map(|e| e.get(field).and_then(|v| v.as_str()))
            .find(|s| !s.is_empty())
            .map(str::to_string)
    };

    // Weighted pools first (these are what the dashboard submits).
    if let Some(arr) = creds.get("api_keys").and_then(|v| v.as_array()) {
        if let Some(first) = first_str(arr, "key") {
            return key_hint(&first).map(|h| with_count(h, arr.len()));
        }
    }
    if let Some(arr) = creds.get("credential_sets").and_then(|v| v.as_array()) {
        if let Some(first) = first_str(arr, "key_id") {
            return key_hint(&first).map(|h| with_count(h, arr.len()));
        }
    }
    // Single-credential fallbacks.
    creds
        .get("api_key")
        .or_else(|| creds.get("key_id"))
        .and_then(|v| v.as_str())
        .and_then(key_hint)
}

// ─── GET /v1/orgs/{org_id}/provider-credentials ──────────────────────────────

/// GET /v1/orgs/{org_id}/provider-credentials — List BYO credentials for an org (provider_cred:read).
/// Never returns plaintext — only `ProviderCredentialInfo`.
#[utoipa::path(
    get,
    path = "/v1/orgs/{org_id}/provider-credentials",
    params(("org_id" = String, Path, description = "Organization ID")),
    responses(
        (status = 200, description = "Stored credentials (no plaintext)", body = Vec<crate::types::ProviderCredentialInfo>),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn list_org_provider_credentials(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(org_id): ApiPath<String>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::ProviderCredRead).await {
        return resp;
    }
    let mut stored = match state.db.list_org_provider_credentials(&org_id).await {
        Ok(stored) => stored,
        Err(e) => return internal(&e),
    };
    for one in &mut stored {
        match stored_settings(&state, &org_id, &one.provider).await {
            Ok(settings) => one.settings = settings,
            Err(e) => return internal(&e),
        }
    }
    (StatusCode::OK, Json(stored)).into_response()
}

// ─── POST /v1/orgs/{org_id}/provider-credentials ────────────────────────────

/// POST /v1/orgs/{org_id}/provider-credentials — Store a BYO credential for an org (provider_cred:write).
/// Encrypts the credential JSON; returns `ProviderCredentialInfo` (no plaintext). It replaces what was stored for the
/// provider, `settings` included.
#[utoipa::path(
    post,
    path = "/v1/orgs/{org_id}/provider-credentials",
    params(("org_id" = String, Path, description = "Organization ID")),
    request_body = CreateProviderCredentialRequest,
    responses(
        (status = 200, description = "Credential stored (no plaintext)", body = crate::types::ProviderCredentialInfo),
        (status = 400, description = "`secrets_key_missing`: the deployment has no secrets key to encrypt it with. `credentials_incomplete`: the provider can't be called with these; the message shows the shape it takes, or says what stands beside the key that can't work (a region, a workspace, a bucket). `invalid_provider`: no provider named", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`provider_not_found`: litegen has no provider by this name; the message lists the ones it has. `org_not_found`", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn create_org_provider_credential(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(org_id): ApiPath<String>,
    ApiJson(body): ApiJson<CreateProviderCredentialRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::ProviderCredWrite).await {
        return resp;
    }
    let secrets_key = match state.secrets_key {
        Some(k) => k,
        None => return error(StatusCode::BAD_REQUEST, "secrets_key_missing", &state.router.config.no_secrets_key("saving a vendor key")),
    };
    let provider = body.provider.trim().to_string();
    if provider.is_empty() {
        return error(StatusCode::BAD_REQUEST, "invalid_provider", "provider is required");
    }
    // Kept under a name no model has, the key would never be used, and the
    // org's generations would go on running on the gateway's with nothing to
    // say so. In a shape the adapter can't read, each of them would fail.
    if !runtime::known_provider(&provider) {
        let known = runtime::all_provider_names().join(", ");
        return error(StatusCode::NOT_FOUND, "provider_not_found", &format!("litegen has no provider '{provider}'. It has: {known}"));
    }
    let own = crate::providers::ProviderCredentials::from_json(&body.credentials);
    if let Err(why) = state.router.registry.usable(&provider, own).await {
        let why = match why {
            Unusable::NoKey => format!("{provider} can't be called with these credentials. Send them as {}", credentials_for(&provider)),
            Unusable::Settings(why) => why,
        };
        return error(StatusCode::BAD_REQUEST, "credentials_incomplete", &why);
    }
    let display_hint = derive_display_hint(&body.credentials);
    let plaintext = match serde_json::to_vec(&body.credentials) {
        Ok(v) => v,
        Err(e) => return internal(&e),
    };
    let (ciphertext, nonce) = match crate::auth::secrets::encrypt(&secrets_key, &plaintext) {
        Ok(v) => v,
        Err(e) => return internal(&e),
    };
    if let Err(e) = state.db
        .upsert_org_provider_credential(&org_id, &provider, &ciphertext, &nonce, display_hint.as_deref())
        .await
    {
        return internal(&e);
    }
    audit(&state, &ctx, Some(&org_id), "org.provider_credential.upsert", "provider_credential", &provider, None);
    let settings = settings_in(&provider, &body.credentials);
    let info = ProviderCredentialInfo { provider, display_hint, created_at: chrono::Utc::now(), settings };
    (StatusCode::OK, Json(info)).into_response()
}

// ─── POST /v1/orgs/{org_id}/provider-credentials/{provider}/check ───────────

/// How many questions about its keys an organization may ask vendors in a
/// minute, and how many keys of a pool one is about at the most: each key is a
/// call from the gateway's own address, which a vendor may shut out.
const KEY_CHECKS_A_MINUTE: u32 = 10;
const KEYS_A_CHECK: usize = 20;

/// POST /v1/orgs/{org_id}/provider-credentials/{provider}/check — Ask a vendor whether it takes the organization's own key
/// (provider_cred:write), with a request that costs nothing. Of a pool each key is asked about, the first 20 at the most.
/// Nothing changes, whatever the vendor answers.
#[utoipa::path(
    post,
    path = "/v1/orgs/{org_id}/provider-credentials/{provider}/check",
    params(
        ("org_id" = String, Path, description = "Organization ID"),
        ("provider" = String, Path, description = "Provider name"),
    ),
    responses(
        (status = 200, description = "What the vendor said: `accepted`, `refused`, or `unknown` when nothing was learned about the key (no connection, no free way to ask)", body = crate::management::types::StoredKeyCheck),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`credential_not_found`: the organization has no key of its own for this provider. `org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
        (status = 429, description = "`rate_limit_exceeded`: an organization asks 10 times a minute; `Retry-After` says when to ask again", body = crate::types::ErrorResponse),
        (status = 503, description = "`rate_limit_unverifiable`: Redis, which counts the questions, didn't answer; ask again", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn check_org_provider_credential(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath((org_id, provider)): ApiPath<(String, String)>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::ProviderCredWrite).await {
        return resp;
    }
    let own = match super::submit::own_credential_of(&state, &org_id, &provider).await {
        Ok(own) => own,
        Err(resp) => return resp,
    };
    let none = || error(StatusCode::NOT_FOUND, "credential_not_found", &format!("this organization has no key of its own for '{provider}'"));
    let Some(own) = own else { return none() };
    match state.rate_limiter.try_take(key_checks_of(&org_id), KEY_CHECKS_A_MINUTE).await {
        Ok(_) => {}
        Err(LimitRefusal::Unverifiable) => return unverifiable_response(),
        Err(LimitRefusal::Exceeded { retry_after_secs }) => {
            let message = format!("vendors were asked about this organization's keys {KEY_CHECKS_A_MINUTE} times within a minute: ask again in {retry_after_secs} seconds");
            return retry_later(StatusCode::TOO_MANY_REQUESTS, "rate_limit_exceeded", &message, retry_after_secs);
        }
    }
    match state.router.registry.check_org_keys(&provider, own, KEYS_A_CHECK).await {
        Some(check) => (StatusCode::OK, Json(crate::management::types::StoredKeyCheck { vendor: check.into() })).into_response(),
        None => none(),
    }
}

/// What the questions about `org_id`'s vendor keys count against: a bucket of their own beside those of its API keys.
fn key_checks_of(org_id: &str) -> uuid::Uuid {
    crate::util::uuid_of(&format!("questions about vendor keys\n{org_id}"))
}

// ─── DELETE /v1/orgs/{org_id}/provider-credentials/{provider} ───────────────

/// DELETE /v1/orgs/{org_id}/provider-credentials/{provider} — Delete a credential for an org (provider_cred:delete).
#[utoipa::path(
    delete,
    path = "/v1/orgs/{org_id}/provider-credentials/{provider}",
    params(
        ("org_id" = String, Path, description = "Organization ID"),
        ("provider" = String, Path, description = "Provider name"),
    ),
    responses(
        (status = 204, description = "Deleted"),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn delete_org_provider_credential(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath((org_id, provider)): ApiPath<(String, String)>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::ProviderCredDelete).await {
        return resp;
    }
    match state.db.delete_org_provider_credential(&org_id, &provider).await {
        Ok(true) => {
            audit(&state, &ctx, Some(&org_id), "org.provider_credential.delete", "provider_credential", &provider, None);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => error(StatusCode::NOT_FOUND, "credential_not_found", "Credential not found"),
        Err(e) => internal(&e),
    }
}

// ─── Per-app BYO storage config ──────────────────────────────────────────────

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PutAppStorageRequest {
    /// `s3`, the default and the only one: any store that speaks S3 (R2,
    /// MinIO, Spaces) goes by its `endpoint_url`.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub backend: Option<String>,
    /// The bucket's name.
    #[schema(max_length = 256)]
    pub bucket_name: String,
    /// The bucket's region. Left out, `us-east-1`.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub region: Option<String>,
    /// The store's S3 address, when it isn't AWS's own.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub endpoint_url: Option<String>,
    /// An address that serves the bucket to the public, such as
    /// `https://cdn.example.com`: the files' links begin with it.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub custom_public_url: Option<String>,
    /// A folder of the bucket to keep the files in.
    #[serde(default)]
    #[schema(max_length = 256)]
    pub path_prefix: Option<String>,
    /// Write-only. Provide WITH `secret_access_key` to set/rotate; omit BOTH to keep existing.
    #[serde(default)]
    #[schema(max_length = 1024)]
    pub access_key_id: Option<String>,
    /// Write-only.
    #[serde(default)]
    #[schema(max_length = 1024)]
    pub secret_access_key: Option<String>,
    /// `access_key` (default: the key pair above) or `assume_role` (a
    /// cross-account IAM role, `role_arn`, trusting litegen with the app's
    /// `external_id`).
    #[serde(default)]
    #[schema(max_length = 256)]
    pub credential_mode: Option<String>,
    /// `arn:aws:iam::{account}:role/{name}`, with `credential_mode: assume_role`.
    #[serde(default)]
    #[schema(max_length = 2048)]
    pub role_arn: Option<String>,
    /// Whether litegen's own store keeps the app's files while its bucket
    /// can't be reached (default true). With false, they wait for the bucket.
    #[serde(default)]
    pub fallback_to_litegen_store: Option<bool>,
}

fn app_storage_info_from_row(row: crate::types::AppStorageRow) -> crate::types::AppStorageInfo {
    let role = row.credential_mode.as_deref() == Some("assume_role");
    crate::types::AppStorageInfo {
        configured: true,
        backend: Some(row.backend),
        bucket_name: Some(row.bucket_name),
        region: Some(row.region),
        endpoint_url: row.endpoint_url,
        custom_public_url: row.custom_public_url,
        path_prefix: row.path_prefix,
        access_key_id_hint: row.access_key_id_hint,
        updated_at: Some(row.updated_at),
        credential_mode: Some(if role { "assume_role" } else { "access_key" }.into()),
        role_arn: row.role_arn,
        external_id: None,
        litegen_principal_arn: None,
        fallback_to_litegen_store: Some(row.fallback_to_litegen_store.unwrap_or(true)),
    }
}

/// The role details every storage answer carries: the app's external ID (its
/// role's trust policy must require it) and litegen's own principal.
async fn with_role_details(state: &AppState, app_id: &str, mut info: crate::types::AppStorageInfo) -> crate::types::AppStorageInfo {
    info.external_id = state.secrets_key.map(|k| crate::proxy::aws_sts::external_id(&k, app_id));
    let aws = &state.router.config.aws;
    info.litegen_principal_arn = match aws.principal_arn.clone() {
        Some(arn) => Some(arn),
        // Only an identity the operator configured is asked: never whatever
        // credentials happen to be on the machine.
        None if aws.access_key_id.is_some() || aws.sts_endpoint.is_some() => {
            tokio::time::timeout(std::time::Duration::from_secs(5), crate::proxy::aws_sts::caller_arn(aws))
                .await
                .ok()
                .and_then(Result::ok)
        }
        None => None,
    };
    info
}

/// GET /v1/apps/{app_id}/storage — read BYO storage config (storage_cred:read). No secret.
#[utoipa::path(
    get,
    path = "/v1/apps/{app_id}/storage",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 200, description = "Storage config (no secret)", body = crate::types::AppStorageInfo),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`app_not_found`", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn get_app_storage(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::StorageCredRead).await {
        return resp;
    }
    let info = match state.db.get_app_storage(&app_id).await {
        Ok(Some(row)) => app_storage_info_from_row(row),
        Ok(None) => crate::types::AppStorageInfo {
            configured: false,
            backend: None,
            bucket_name: None,
            region: None,
            endpoint_url: None,
            custom_public_url: None,
            path_prefix: None,
            access_key_id_hint: None,
            updated_at: None,
            credential_mode: None,
            role_arn: None,
            external_id: None,
            litegen_principal_arn: None,
            fallback_to_litegen_store: None,
        },
        Err(e) => return internal(&e),
    };
    (StatusCode::OK, Json(with_role_details(&state, &app_id, info).await)).into_response()
}

/// The app's stored-file access settings, as `GET` and `PUT` answer them.
async fn app_access_view(state: &AppState, app_id: &str) -> Result<crate::access::AppAccessSettings, Response> {
    let row = state.db.get_app_file_access(app_id).await.map_err(|e| internal(&e))?;
    let effective = crate::access::effective(&state.router.config.storage_access, &state.router.overrides().gateway, row.as_ref());
    // No generation is named "", so this is the gateway's and the app's.
    let links_revoked_at = state.db.links_revoked_at(Some(app_id), "").await.map_err(|e| internal(&e))?;
    Ok(crate::access::AppAccessSettings {
        app_id: app_id.to_string(),
        overrides: crate::access::AppAccessOverrides::of(row.as_ref()),
        effective: crate::access::AccessSettings::of(effective, &state.router.config.image_storage),
        updated_at: row.map(|r| r.updated_at),
        links_revoked_at,
    })
}

/// POST /v1/apps/{app_id}/access/revoke-links — end every litegen link to the app's files.
#[utoipa::path(
    post,
    path = "/v1/apps/{app_id}/access/revoke-links",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 200, description = "litegen's links to the app's files issued before `revoked_at` no longer work. A bucket's own presigned links work until they expire.", body = crate::access::LinksRevoked),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "No such app", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn revoke_app_links(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::StorageCredWrite).await {
        return resp;
    }
    let revoked = match crate::access::revoke_links(&*state.db, "app", &app_id).await {
        Ok(revoked) => revoked,
        Err(e) => return internal(&e),
    };
    audit(&state, &ctx, Some(&org_id), "app.access.revoke_links", "application", &app_id, None);
    (StatusCode::OK, Json(revoked)).into_response()
}

/// GET /v1/apps/{app_id}/access — who may open the app's stored files
/// (`docs/storage-access.md`): its own settings and the ones in force.
#[utoipa::path(
    get,
    path = "/v1/apps/{app_id}/access",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 200, description = "The app's own settings and the ones its files follow", body = crate::access::AppAccessSettings),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "No such app", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn get_app_access(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::StorageCredRead).await {
        return resp;
    }
    match app_access_view(&state, &app_id).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(resp) => resp,
    }
}

/// PUT /v1/apps/{app_id}/access — replace the app's stored-file access
/// settings. An omitted or `null` field uses the gateway's value.
#[utoipa::path(
    put,
    path = "/v1/apps/{app_id}/access",
    params(("app_id" = String, Path, description = "Application ID")),
    request_body = crate::access::PutAppAccessRequest,
    responses(
        (status = 200, description = "Stored; the app's own settings and the ones its files now follow", body = crate::access::AppAccessSettings),
        (status = 400, description = "`invalid_mode`, `invalid_owner_scope`, `invalid_ttl` (outside 60 seconds to 7 days), `invalid_keep_outputs`, `invalid_retention` or `invalid_signed_links`: the message says what the field takes", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "No such app", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn put_app_access(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
    ApiJson(body): ApiJson<crate::access::PutAppAccessRequest>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::StorageCredWrite).await {
        return resp;
    }
    if let Some(Err(e)) = body.mode.as_deref().map(str::parse::<crate::access::AccessMode>) {
        return error(StatusCode::BAD_REQUEST, "invalid_mode", &e);
    }
    if let Some(Err(e)) = body.owner_scope.as_deref().map(str::parse::<crate::access::OwnerScope>) {
        return error(StatusCode::BAD_REQUEST, "invalid_owner_scope", &e);
    }
    if body.signed_url_ttl_seconds.is_some_and(|t| !crate::access::ttl_in_range(t)) {
        let msg = format!(
            "signed_url_ttl_seconds must be between {} and {} seconds",
            crate::access::MIN_SIGNED_URL_TTL_SECONDS,
            crate::access::MAX_SIGNED_URL_TTL_SECONDS,
        );
        return error(StatusCode::BAD_REQUEST, "invalid_ttl", &msg);
    }
    let keep_outputs = match body.keep_outputs {
        None => None,
        Some(serde_json::Value::Bool(b)) => Some(b),
        Some(other) => {
            return error(StatusCode::BAD_REQUEST, "invalid_keep_outputs", &format!("keep_outputs must be true or false, not {other}"));
        }
    };
    if body.retention_days.is_some_and(|d| !crate::access::retention_in_range(d)) {
        let msg = format!("retention_days must be between 0 and {} days; 0 keeps files until they are deleted", crate::access::MAX_RETENTION_DAYS);
        return error(StatusCode::BAD_REQUEST, "invalid_retention", &msg);
    }
    if let Some(Err(e)) = body.signed_links.as_deref().map(str::parse::<crate::access::SignedLinks>) {
        return error(StatusCode::BAD_REQUEST, "invalid_signed_links", &e);
    }
    let nothing_set = body.mode.is_none()
        && body.owner_scope.is_none()
        && body.signed_url_ttl_seconds.is_none()
        && keep_outputs.is_none()
        && body.retention_days.is_none()
        && body.signed_links.is_none();
    let written = if nothing_set {
        state.db.delete_app_file_access(&app_id).await.map(|_| ())
    } else {
        state
            .db
            .put_app_file_access(&crate::types::AppFileAccessUpsert {
                app_id: app_id.clone(),
                mode: body.mode,
                owner_scope: body.owner_scope,
                signed_url_ttl_seconds: body.signed_url_ttl_seconds,
                keep_outputs,
                retention_days: body.retention_days,
                signed_links: body.signed_links,
            })
            .await
    };
    if let Err(e) = written {
        return internal(&e);
    }
    audit(&state, &ctx, Some(&org_id), "app.access.update", "application", &app_id, None);
    match app_access_view(&state, &app_id).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(resp) => resp,
    }
}

/// PUT /v1/apps/{app_id}/storage — upsert BYO storage config (storage_cred:write).
#[utoipa::path(
    put,
    path = "/v1/apps/{app_id}/storage",
    params(("app_id" = String, Path, description = "Application ID")),
    request_body = PutAppStorageRequest,
    responses(
        (status = 200, description = "Stored (no secret)", body = crate::types::AppStorageInfo),
        (status = 400, description = "`secrets_key_missing`: the deployment has no secrets key to encrypt the credentials with. `invalid_backend`, `invalid_bucket`, `invalid_region`, `invalid_storage_endpoint`, `invalid_public_url`, `invalid_credential_mode`, `invalid_role_arn`. `credentials_required`, `credentials_incomplete`: the key pair, or half of it, is missing. `assume_role_failed`: litegen could not assume the role; the message says why", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`app_not_found`", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn put_app_storage(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
    ApiChange(body, sent_back): ApiChange<PutAppStorageRequest>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::StorageCredWrite).await {
        return resp;
    }

    let secrets_key = match state.secrets_key {
        Some(k) => k,
        None => {
            return error(
                StatusCode::BAD_REQUEST,
                "secrets_key_missing",
                &state.router.config.no_secrets_key("saving a bucket's credentials"),
            );
        }
    };
    // Which external ID a role's policy has to name is litegen's to say.
    if let Err(resp) = sent_back.still(json!({ "external_id": crate::proxy::aws_sts::external_id(&secrets_key, &app_id) })) {
        return resp;
    }

    let bucket_name = body.bucket_name.trim().to_string();
    if bucket_name.is_empty() {
        return error(StatusCode::BAD_REQUEST, "invalid_bucket", "bucket_name is required");
    }
    // The one kind of store litegen writes an app's files to; R2, MinIO and
    // the others speak it too, at their own `endpoint_url`.
    let backend = match body.backend.as_deref().map(str::trim) {
        None | Some("") | Some("s3") => "s3".to_string(),
        Some(other) => {
            return error(StatusCode::BAD_REQUEST, "invalid_backend", &format!("backend must be s3, not {other:?}: another store goes by its S3 endpoint, in endpoint_url"));
        }
    };
    let region = body
        .region
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("us-east-1")
        .to_string();

    // Hosted mode: a tenant names this bucket, and litegen sends it signed
    // requests from inside the deployment, so they must go to a public
    // address and no field may steer them elsewhere (SSRF). `app_bucket`
    // checks again at every use; a single-tenant operator may use an
    // internal store, as with webhooks.
    if super::tenant_bucket_of(&state).checks_hosts() {
        use crate::proxy::storage::TenantBucketError;
        let endpoint = body.endpoint_url.as_deref().map(str::trim).filter(|s| !s.is_empty());
        match crate::proxy::storage::check_tenant_bucket(&bucket_name, &region, endpoint).await {
            // A host that doesn't resolve yet isn't refused: every use checks it.
            Ok(()) | Err(TenantBucketError::Lookup(_)) => {}
            Err(TenantBucketError::Bucket(why)) => return error(StatusCode::BAD_REQUEST, "invalid_bucket", &why),
            Err(TenantBucketError::Region(why)) => return error(StatusCode::BAD_REQUEST, "invalid_region", &why),
            Err(TenantBucketError::Endpoint(why)) => {
                return error(StatusCode::BAD_REQUEST, "invalid_storage_endpoint", &format!("the storage endpoint is not allowed: {why}"));
            }
        }
    }

    // Every file's address starts with it, so it must be one that opens.
    let public_url = body.custom_public_url.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if public_url.is_some_and(|url| !reqwest::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))) {
        return error(StatusCode::BAD_REQUEST, "invalid_public_url", "custom_public_url must be an http or https address, such as https://cdn.example.com");
    }

    let role_mode = match body.credential_mode.as_deref().map(str::trim) {
        None | Some("") | Some("access_key") => false,
        Some("assume_role") => true,
        Some(other) => {
            return error(StatusCode::BAD_REQUEST, "invalid_credential_mode", &format!("credential_mode must be access_key or assume_role, not {other:?}"));
        }
    };
    let role_arn = if role_mode {
        let arn = body.role_arn.as_deref().map(str::trim).unwrap_or("");
        if !crate::proxy::aws_sts::is_role_arn(arn) {
            return error(StatusCode::BAD_REQUEST, "invalid_role_arn", "role_arn must name an IAM role: arn:aws:iam::{12-digit account}:role/{name}");
        }
        // Proven before it is saved: litegen assumes the role once, with the
        // app's external ID, so a trust policy that refuses shows up now.
        let external = crate::proxy::aws_sts::external_id(&secrets_key, &app_id);
        if let Err(e) = crate::proxy::aws_sts::assumed_credentials(&state.router.config.aws, arn, &external, &crate::proxy::aws_sts::session_name(&app_id)).await {
            return error(StatusCode::BAD_REQUEST, "assume_role_failed", &format!("litegen could not assume {arn} with the app's external ID {external}: {e}"));
        }
        Some(arn.to_string())
    } else {
        None
    };

    let ak = body.access_key_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let sk = body.secret_access_key.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (secret_ciphertext, secret_nonce, access_key_id_hint) = if role_mode {
        // A role needs no secret; the column holds an empty one.
        match crate::auth::secrets::encrypt(&secrets_key, b"{}") {
            Ok((ct, nonce)) => (ct, nonce, None),
            Err(e) => return internal(&e),
        }
    } else {
        match (ak, sk) {
        (Some(ak), Some(sk)) => {
            let plaintext = match serde_json::to_vec(
                &serde_json::json!({ "access_key_id": ak, "secret_access_key": sk }),
            ) {
                Ok(v) => v,
                Err(e) => return internal(&e),
            };
            let (ct, nonce) = match crate::auth::secrets::encrypt(&secrets_key, &plaintext) {
                Ok(v) => v,
                Err(e) => return internal(&e),
            };
            (ct, nonce, key_hint(ak))
        }
        (None, None) => match state.db.get_app_storage(&app_id).await {
            // A role's empty secret is no key pair to keep.
            Ok(Some(existing)) if existing.credential_mode.as_deref() != Some("assume_role") => {
                (existing.secret_ciphertext, existing.secret_nonce, existing.access_key_id_hint)
            }
            Ok(Some(_)) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "credentials_required",
                    "access_key_id and secret_access_key are required to leave a role for a key pair",
                );
            }
            Ok(None) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "credentials_required",
                    "access_key_id and secret_access_key are required for a new storage config",
                );
            }
            Err(e) => return internal(&e),
        },
        _ => {
            return error(
                StatusCode::BAD_REQUEST,
                "credentials_incomplete",
                "provide both access_key_id and secret_access_key, or neither",
            );
        }
        }
    };

    let input = crate::types::AppStorageUpsert {
        app_id: app_id.clone(),
        backend,
        bucket_name,
        region,
        endpoint_url: body.endpoint_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        custom_public_url: public_url.map(str::to_string),
        path_prefix: body.path_prefix.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        access_key_id_hint,
        secret_ciphertext,
        secret_nonce,
        credential_mode: role_mode.then(|| "assume_role".to_string()),
        role_arn,
        fallback_to_litegen_store: body.fallback_to_litegen_store,
    };
    if let Err(e) = state.db.upsert_app_storage(&input).await {
        return internal(&e);
    }
    // Where the app's files go from now on, and never what signs for them.
    let after = json!({
        "backend": input.backend,
        "bucket_name": input.bucket_name,
        "region": input.region,
        "endpoint_url": input.endpoint_url,
        "custom_public_url": input.custom_public_url,
        "path_prefix": input.path_prefix,
        "role_arn": input.role_arn,
    });
    audit(&state, &ctx, Some(&org_id), "app.storage.update", "application", &app_id, Some(after));

    match state.db.get_app_storage(&app_id).await {
        Ok(Some(row)) => (StatusCode::OK, Json(with_role_details(&state, &app_id, app_storage_info_from_row(row)).await)).into_response(),
        Ok(None) => internal("storage config vanished after write"),
        Err(e) => internal(&e),
    }
}

/// DELETE /v1/apps/{app_id}/storage — remove BYO storage config (storage_cred:delete).
#[utoipa::path(
    delete,
    path = "/v1/apps/{app_id}/storage",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "Not found", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn delete_app_storage(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::StorageCredDelete).await
    {
        return resp;
    }
    match state.db.delete_app_storage(&app_id).await {
        Ok(true) => {
            audit(&state, &ctx, Some(&org_id), "app.storage.delete", "application", &app_id, None);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => error(StatusCode::NOT_FOUND, "storage_not_found", "Storage config not found"),
        Err(e) => internal(&e),
    }
}

// ─── GET /v1/orgs/{id}/allowed-models ──────────────────────────────────────

/// GET /v1/orgs/{id}/allowed-models — The org's model pool (org read).
#[utoipa::path(
    get,
    path = "/v1/orgs/{id}/allowed-models",
    params(("id" = String, Path, description = "Organization ID")),
    responses(
        (status = 200, description = "Org allowed-models pool", body = crate::types::OrgAllowedModels),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`: with the master key; anyone else is told `not a member` (403)", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn get_org_allowed_models(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(org_id): ApiPath<String>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::OrgRead).await {
        return resp;
    }
    match state.db.org_model_pool(&org_id).await {
        Ok(pool) => (StatusCode::OK, Json(pool)).into_response(),
        Err(e) => internal(&e),
    }
}

// ─── PUT /v1/orgs/{id}/allowed-models ──────────────────────────────────────

/// Refuse a model in `asked` that litegen doesn't have: a slip in one id would leave an org with no model it can use. One
/// of `stored` may stay, so that a list naming a model that has gone since can still be edited.
fn refuse_new_unknown_models(state: &AppState, asked: &[String], stored: &[String]) -> Result<(), Response> {
    let unknown = asked.iter().find(|id| !stored.contains(id) && !crate::api::handlers::management::limits::known_model(state, id));
    match unknown {
        Some(id) => Err(error(StatusCode::BAD_REQUEST, "unknown_model", &crate::api::near::no_model(state, id))),
        None => Ok(()),
    }
}

/// PUT /v1/orgs/{id}/allowed-models — Replace the org's model pool (org write).
#[utoipa::path(
    put,
    path = "/v1/orgs/{id}/allowed-models",
    params(("id" = String, Path, description = "Organization ID")),
    request_body = SetOrgAllowedModelsRequest,
    responses(
        (status = 200, description = "Updated org allowed-models pool", body = crate::types::OrgAllowedModels),
        (status = 400, description = "`invalid_mode`: `mode` is neither `all` nor `select`; `models_required`: no `models`, where only `mode: all` goes without; `unknown_model`: an id litegen has no model by, unless the pool holds it already", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "`org_not_found`", body = crate::types::ErrorResponse),
    ),
    tag = "Organizations"
)]
pub async fn put_org_allowed_models(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(org_id): ApiPath<String>,
    ApiJson(body): ApiJson<SetOrgAllowedModelsRequest>,
) -> Response {
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::OrgWrite).await {
        return resp;
    }
    let pool = match (body.mode.as_deref(), body.models) {
        (Some("all"), _) => OrgAllowedModels::default(),
        (Some("select") | None, None) => return error(StatusCode::BAD_REQUEST, "models_required", "name the models to allow, or set mode to 'all'"),
        (Some("select"), Some(models)) => OrgAllowedModels { mode: "select".into(), models },
        (None, Some(models)) if models.is_empty() => OrgAllowedModels::default(),
        (None, Some(models)) => OrgAllowedModels { mode: "select".into(), models },
        (Some(_), _) => return error(StatusCode::BAD_REQUEST, "invalid_mode", "mode must be 'all' or 'select'"),
    };
    let stored = match state.db.org_model_pool(&org_id).await {
        Ok(pool) => pool.models,
        Err(e) => return internal(&e),
    };
    if let Err(resp) = refuse_new_unknown_models(&state, &pool.models, &stored) {
        return resp;
    }
    if let Err(e) = state.db.set_org_model_pool(&org_id, &pool).await {
        return internal(&e);
    }
    audit(&state, &ctx, Some(&org_id), "org.allowed_models.update", "organization", &org_id, Some(json!(pool)));
    // As it is stored: in order, each model once.
    match state.db.org_model_pool(&org_id).await {
        Ok(pool) => (StatusCode::OK, Json(pool)).into_response(),
        Err(e) => internal(&e),
    }
}

// ─── GET /v1/apps/{app_id}/allowed-models ──────────────────────────────────

/// GET /v1/apps/{app_id}/allowed-models — Which org models this app's keys may call (app read).
#[utoipa::path(
    get,
    path = "/v1/apps/{app_id}/allowed-models",
    params(("app_id" = String, Path, description = "Application ID")),
    responses(
        (status = 200, description = "App model access", body = crate::types::AppModelAccess),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "App not found", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn get_app_allowed_models(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::AppRead).await {
        return resp;
    }
    match state.db.app_model_access(&app_id).await {
        Ok(access) => (StatusCode::OK, Json(access)).into_response(),
        Err(e) => internal(&e),
    }
}

// ─── PUT /v1/apps/{app_id}/allowed-models ──────────────────────────────────

/// PUT /v1/apps/{app_id}/allowed-models — Set this app's model access (app write).
#[utoipa::path(
    put,
    path = "/v1/apps/{app_id}/allowed-models",
    params(("app_id" = String, Path, description = "Application ID")),
    request_body = SetAppModelAccessRequest,
    responses(
        (status = 200, description = "Updated app model access", body = crate::types::AppModelAccess),
        (status = 400, description = "`invalid_mode`: `mode` is neither `all` nor `select`; `model_not_in_org_pool`: a model the organization doesn't allow; `unknown_model`: an id litegen has no model by, unless the app lists it already", body = crate::types::ErrorResponse),
        (status = 403, description = "Forbidden", body = crate::types::ErrorResponse),
        (status = 404, description = "App not found", body = crate::types::ErrorResponse),
    ),
    tag = "Applications"
)]
pub async fn put_app_allowed_models(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(app_id): ApiPath<String>,
    ApiJson(body): ApiJson<SetAppModelAccessRequest>,
) -> Response {
    let (_, org_id) = match org_for_app(&state, &app_id).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_member_perm(&state, &ctx, &org_id, Permission::AppWrite).await {
        return resp;
    }
    if body.mode != "all" && body.mode != "select" {
        return error(StatusCode::BAD_REQUEST, "invalid_mode", "mode must be 'all' or 'select'");
    }
    // An app picks from what its org allows, each model once.
    let models = if body.mode == "all" { vec![] } else { crate::api::handlers::management::limits::each_once(body.models) };
    if !models.is_empty() {
        let (pool, stored) = match state.db.models_allowed(Some(&org_id), Some(&app_id)).await {
            Ok(found) => found,
            Err(e) => return internal(&e),
        };
        if let Err(resp) = refuse_new_unknown_models(&state, &models, &stored.models) {
            return resp;
        }
        if let Some(model_id) = models.iter().find(|m| !pool.allows(m)) {
            let message = format!("model '{model_id}' is not in the org's allowed pool");
            return error(StatusCode::BAD_REQUEST, "model_not_in_org_pool", &message);
        }
    }
    let access = AppModelAccess { mode: body.mode, models };
    if let Err(e) = state.db.set_app_model_access(&app_id, &access.mode, &access.models).await {
        return internal(&e);
    }
    audit(&state, &ctx, Some(&org_id), "app.allowed_models.update", "application", &app_id, Some(json!(access)));
    (StatusCode::OK, Json(access)).into_response()
}

#[cfg(test)]
mod tests;
