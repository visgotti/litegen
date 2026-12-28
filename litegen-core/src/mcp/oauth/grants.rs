//! Connected apps: the OAuth grants a person has given, listed and revoked
//! from the dashboard, the API or the admin MCP endpoint. Revoking a grant
//! stops its access and refresh tokens at once.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::api::audit::{audit, email_of, Change};
use crate::api::errors::{error, forbidden, internal};
use crate::api::middleware::{granted_org, is_platform_admin, person_or_master_key_required, within_grant, AppState, KeyContext};
use crate::api::pagination::{rows_of, RowsQuery};
use crate::api::extract::{ApiPath, ApiQuery};

/// An app a person signed in to LiteGen with, and what it may do.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConnectedApp {
    /// The grant's id: revoke the app with it.
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    /// The endpoint it may use: `ai` (`/mcp`) or `admin` (`/admin/mcp`).
    pub surface: String,
    pub scopes: Vec<String>,
    pub org_id: String,
    pub app_id: Option<String>,
    pub created_at: DateTime<Utc>,
    /// When it last called LiteGen (recorded at most once a minute).
    pub last_used_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RevokedGrant {
    pub revoked: bool,
}

#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GrantsQuery {
    /// Platform admin only: whose connected apps to list.
    pub user_id: Option<String>,
    /// Page number, from 1.
    #[param(minimum = 1, default = 1)]
    pub page: Option<u32>,
    /// Rows on a page, at most 10,000. Left out, it is that many, so the first
    /// page is the whole list for nearly everybody. While there are later rows
    /// the answer says so, and how many there are in all: in the header
    /// `X-Litegen-Truncated: 10000 of 12345`, on MCP in a note.
    #[param(minimum = 1, maximum = 10000, default = 10000)]
    pub per_page: Option<u32>,
}

/// GET /v1/oauth/grants — The apps a person has connected through OAuth.
#[utoipa::path(
    get,
    path = "/v1/oauth/grants",
    params(GrantsQuery),
    responses(
        (status = 200, description = "The person's connected apps, newest first", body = [ConnectedApp]),
        (status = 400, description = "The platform admin named no `user_id`", body = crate::types::ErrorResponse),
        (status = 403, description = "`session_required`: an API key asked, and connected apps belong to people. `forbidden`: `user_id` from anyone but the platform admin", body = crate::types::ErrorResponse),
    ),
    tag = "OAuth"
)]
pub async fn list_grants(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiQuery(query): ApiQuery<GrantsQuery>,
) -> Result<Response, GrantsError> {
    let store = state.db.mcp_oauth().ok_or(GrantsError::Unavailable)?;
    let user_id = match (&ctx.user, is_platform_admin(&ctx)) {
        (Some(user), _) if query.user_id.as_deref().is_none_or(|u| u == user.user_id) => user.user_id.clone(),
        (Some(_), _) => return Err(GrantsError::NotYours),
        (None, true) => query.user_id.ok_or(GrantsError::UserIdRequired)?,
        (None, false) => return Err(GrantsError::NoPerson),
    };
    let (page, most) = RowsQuery { page: query.page, per_page: query.per_page }.page();
    // An app connected through OAuth sees only the grants of its own org.
    let (grants, total) = store.list_grants_for_user(&user_id, granted_org(&ctx), page, most).await?;
    let apps = grants.into_iter().map(|(grant, client_name)| ConnectedApp {
        client_name: client_name.unwrap_or_else(|| grant.client_id.clone()),
        id: grant.id,
        client_id: grant.client_id,
        surface: grant.surface.as_str().to_string(),
        scopes: grant.scopes,
        org_id: grant.org_id,
        app_id: grant.app_id,
        created_at: grant.created_at,
        last_used_at: grant.last_used_at,
    });
    Ok(rows_of(apps, total, (page, most)))
}

/// DELETE /v1/oauth/grants/{id} — Disconnect an app.
#[utoipa::path(
    delete,
    path = "/v1/oauth/grants/{id}",
    params(("id" = String, Path, description = "The connected app's grant id")),
    responses(
        (status = 200, description = "Revoked: its tokens stop working at once", body = RevokedGrant),
        (status = 404, description = "No such connected app of yours", body = crate::types::ErrorResponse),
    ),
    tag = "OAuth"
)]
pub async fn revoke_grant(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<KeyContext>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<RevokedGrant>, GrantsError> {
    let store = state.db.mcp_oauth().ok_or(GrantsError::Unavailable)?;
    if ctx.user.is_none() && !is_platform_admin(&ctx) {
        return Err(GrantsError::NoPerson);
    }
    let grant = store.get_grant(&id).await?.filter(|g| g.revoked_at.is_none()).ok_or(GrantsError::NotFound)?;
    let own = ctx.user.as_ref().is_some_and(|u| u.user_id == grant.user_id) && within_grant(&ctx, &grant.org_id);
    // Someone else's grant answers as if it did not exist.
    if !(own || is_platform_admin(&ctx)) {
        return Err(GrantsError::NotFound);
    }
    store.revoke_grant(&id, Utc::now()).await?;
    // The app's name, and whose sign-in to it that was: the master key ends other people's.
    let app = store.get_client(&grant.client_id).await.ok().flatten().map(|client| client.client_name);
    let what = serde_json::json!({ "app": app, "email": email_of(&state, &grant.user_id).await });
    audit(&state, &ctx, Some(&grant.org_id), "oauth.revoke", "oauth_client", &grant.client_id, Change::of(what));
    Ok(Json(RevokedGrant { revoked: true }))
}

/// Why the connected-apps API refused.
#[derive(Debug)]
pub enum GrantsError {
    /// An API key asked: connected apps belong to people.
    NoPerson,
    /// A person asked for somebody else's.
    NotYours,
    UserIdRequired,
    NotFound,
    Unavailable,
    Store(sqlx::Error),
}

impl From<sqlx::Error> for GrantsError {
    fn from(e: sqlx::Error) -> Self {
        GrantsError::Store(e)
    }
}

impl IntoResponse for GrantsError {
    fn into_response(self) -> Response {
        match self {
            Self::NoPerson => person_or_master_key_required(),
            Self::NotYours => forbidden("only the platform admin can list another person's connected apps"),
            Self::UserIdRequired => error(StatusCode::BAD_REQUEST, "user_id_required", "name the person whose connected apps to list: user_id"),
            Self::NotFound => error(StatusCode::NOT_FOUND, "not_found", "no such connected app"),
            Self::Unavailable => error(StatusCode::NOT_FOUND, "not_found", "OAuth is not available on this server"),
            Self::Store(e) => internal(e),
        }
    }
}
