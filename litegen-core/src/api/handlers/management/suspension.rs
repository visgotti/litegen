//! Stopping an organization without deleting it: one that abuses the gateway,
//! doesn't pay, or had its keys stolen. Meanwhile it reads and downloads what
//! it has, and its running jobs finish. What it would make or change is refused
//! (`api::middleware`), on every replica from its next request on, since each
//! request reads it with the key or the sign-in it brings.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::Extension;
use serde::Deserialize;
use serde_json::json;
use utoipa::ToSchema;

use super::{audit, ctx_of, internal, not_found, require_gateway_admin};
use crate::api::audit::Change;
use crate::api::errors::error;
use crate::api::extract::{ApiJson, ApiPath};
use crate::api::handlers::orgs::{shown, OrgView};
use crate::api::middleware::{AppState, KeyContext, DEFAULT_ORG_ID};
use crate::types::ErrorResponse;

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct SuspendOrgRequest {
    /// Why. Its people read it wherever something is refused them, so write it
    /// to them.
    #[serde(default)]
    #[schema(max_length = 500)]
    pub reason: Option<String>,
}

/// The organization as it stands now, for the operator.
async fn view(state: &AppState, id: &str) -> Response {
    match state.db.get_organization(id).await {
        Ok(Some(org)) => shown(state, org).await,
        Ok(None) => not_found("org_not_found", "Organization not found"),
        Err(e) => internal(e),
    }
}

/// POST /v1/admin/orgs/{id}/suspend — Stop an organization without deleting it:
/// its keys and its people are refused whatever makes or changes something (403
/// `org_suspended`, with the reason). They go on reading and downloading what
/// it has, and its running jobs finish and are charged. Suspending it again
/// changes the reason.
#[utoipa::path(
    operation_id = "admin_suspend_org",
    post,
    path = "/v1/admin/orgs/{id}/suspend",
    params(("id" = String, Path, description = "Organization id")),
    request_body = Option<SuspendOrgRequest>,
    responses(
        (status = 200, description = "The organization, with its suspension", body = OrgView),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
        (status = 404, description = "`org_not_found`", body = ErrorResponse),
        (status = 409, description = "`cannot_suspend_default_org`: the organization the deployment runs on can't be suspended", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn suspend_org(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiPath(id): ApiPath<String>,
    body: Option<ApiJson<SuspendOrgRequest>>,
) -> Response {
    let ctx = match ctx_of(ctx) {
        Ok(ctx) => ctx,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_gateway_admin(&state, &ctx) {
        return resp;
    }
    if id == DEFAULT_ORG_ID {
        return error(StatusCode::CONFLICT, "cannot_suspend_default_org", "This is the organization the deployment runs on, so it can't be suspended");
    }
    let reason = body.and_then(|ApiJson(body)| body.reason).map(|why| why.trim().to_string()).filter(|why| !why.is_empty());
    let suspended = match state.db.suspend_organization(&id, reason.as_deref()).await {
        Ok(Some(suspended)) => suspended,
        Ok(None) => return not_found("org_not_found", "Organization not found"),
        Err(e) => return internal(e),
    };
    audit(&state, &ctx, Some(&id), "org.suspend", "organization", &id, Some(json!(suspended)));
    view(&state, &id).await
}

/// POST /v1/admin/orgs/{id}/resume — End an organization's suspension: its keys
/// and its people make and change things again.
#[utoipa::path(
    operation_id = "admin_resume_org",
    post,
    path = "/v1/admin/orgs/{id}/resume",
    params(("id" = String, Path, description = "Organization id")),
    responses(
        (status = 200, description = "The organization, no longer suspended (or it never was)", body = OrgView),
        (status = 403, description = "Gateway admin required", body = ErrorResponse),
        (status = 404, description = "`org_not_found`", body = ErrorResponse),
    ),
    tag = "Gateway"
)]
pub async fn resume_org(State(state): State<Arc<AppState>>, ctx: Option<Extension<KeyContext>>, ApiPath(id): ApiPath<String>) -> Response {
    let ctx = match ctx_of(ctx) {
        Ok(ctx) => ctx,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_gateway_admin(&state, &ctx) {
        return resp;
    }
    match state.db.resume_organization(&id).await {
        Ok(Some(was)) => audit(&state, &ctx, Some(&id), "org.resume", "organization", &id, Change { before: Some(json!(was)), after: None }),
        Ok(None) => {}
        Err(e) => return internal(e),
    }
    view(&state, &id).await
}
