//! `GET /v1/auth/key`: who a key is, asked with the key itself.

use std::sync::Arc;

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use uuid::Uuid;

use super::management::require_gateway_admin;
use crate::api::errors::{error, internal};
use crate::api::middleware::{permissions_of_key, AppState, KeyContext};
use crate::api::names::Names;
use crate::db::Named;

/// An organization or an application, and what it is called.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WhereItActs {
    pub id: String,
    /// Null when it was deleted a moment ago.
    #[schema(required = true)]
    pub name: Option<String>,
}

/// Who a key is, and what it may do.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct KeyIdentity {
    /// Null for the master key, which is no issued key.
    #[schema(required = true)]
    pub id: Option<Uuid>,
    #[schema(required = true)]
    pub name: Option<String>,
    /// What it holds of `generate`, `read` and `admin`: what it was given, as far
    /// as the role of whoever it belongs to lets it.
    pub scopes: Vec<String>,
    /// The organization it acts in. Null for a hosted gateway's master key,
    /// which acts in none.
    #[schema(required = true)]
    pub org: Option<WhereItActs>,
    /// The application it acts in.
    #[schema(required = true)]
    pub app: Option<WhereItActs>,
    /// What it may do, in the words `GET /v1/auth/me` has for a person: `org:read`
    /// for the logs, the spend and the limits, `generation:create`,
    /// `key:write:any`… Without `generation:read:any` it finds only the requests
    /// and generations of whoever it belongs to. What only a signed-in person may
    /// do isn't among them.
    pub permissions: Vec<String>,
    /// Whether it runs the gateway (`/v1/admin/…`): the master key does, and in
    /// single-tenant mode a key of the deployment's organization with `admin`.
    pub operator: bool,
}

/// GET /v1/auth/key — Who the key is that asks: its name, its scopes, where it
/// acts and what it may do there. Any key may ask, about itself.
#[utoipa::path(
    get,
    path = "/v1/auth/key",
    responses(
        (status = 200, description = "The key that asked", body = KeyIdentity),
        (status = 401, description = "`authentication_error`: no key, or none that works", body = crate::types::ErrorResponse),
        (status = 403, description = "`key_required`: a signed-in person asked, whom `GET /v1/auth/me` answers", body = crate::types::ErrorResponse),
    ),
    tag = "Auth"
)]
pub async fn who_am_i(State(state): State<Arc<AppState>>, Extension(ctx): Extension<KeyContext>) -> Response {
    if ctx.user.is_some() {
        return error(StatusCode::FORBIDDEN, "key_required", "You are signed in as a person, and this answers an API key: GET /v1/auth/me says who you are");
    }
    let id = ctx.key_id.map(|id| id.to_string());
    let names = Names::told(&*state.db, Some(&ctx), ctx.org_id.as_deref());
    let found = async {
        let name = async |what: Named, id: &Option<String>| Ok::<_, sqlx::Error>(names.of(what, [id.as_deref()]).await?.into_values().next());
        Ok::<_, sqlx::Error>((name(Named::Key, &id).await?, name(Named::Org, &ctx.org_id).await?, name(Named::App, &ctx.app_id).await?))
    };
    let (name, org, app) = match found.await {
        Ok(names) => names,
        Err(e) => return internal(&e),
    };
    let at = |id: Option<String>, name| id.map(|id| WhereItActs { id, name });
    let who = KeyIdentity {
        id: ctx.key_id,
        name,
        scopes: ctx.scopes.iter().map(|scope| scope.as_str().to_string()).collect(),
        permissions: permissions_of_key(state.mode, &ctx).into_iter().map(|p| p.as_str().to_string()).collect(),
        operator: require_gateway_admin(&state, &ctx).is_ok(),
        org: at(ctx.org_id, org),
        app: at(ctx.app_id, app),
    };
    (StatusCode::OK, Json(who)).into_response()
}
