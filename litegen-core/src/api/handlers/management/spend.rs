//! Spend reporting (LiteLLM `/spend/logs`, `/global/spend/report`): spend
//! grouped by any attribution dimension, and the attributed request log.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;

use super::{bad_request, ctx_of, forbidden, internal, require_org, store, Access};
use crate::api::date_range::parse_range;
use crate::api::extract::ApiQuery;
use crate::api::handlers::listed_makers;
use crate::api::middleware::{is_platform_admin, AppState, KeyContext};
use crate::api::names::Names;
use crate::api::narrow::{self, said};
use crate::api::pagination::{page_of, PageQuery};
use crate::auth::permissions::Permission;
use crate::management::types::*;
use crate::types::ErrorResponse;

/// What narrows a spend report and the spend log.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SpendQuery {
    /// Inclusive lower bound: RFC 3339 timestamp or `YYYY-MM-DD`.
    pub from: Option<String>,
    /// Inclusive upper bound: RFC 3339 timestamp or `YYYY-MM-DD` (the whole day).
    pub to: Option<String>,
    /// Platform admin only: another org. Omit for the caller's org (or every org, for a hosted platform admin).
    pub org_id: Option<String>,
    /// Only this application's requests.
    pub app_id: Option<String>,
    /// Only what was asked for with this API key, by the key's id.
    pub key_id: Option<String>,
    /// Only what this person asked for, signed in or with a key that was theirs, by the account's id.
    pub user_id: Option<String>,
    /// Only what was asked for this end user (`X-Litegen-End-User`).
    pub end_user: Option<String>,
    /// Only this model's requests.
    pub model: Option<String>,
    /// Only this provider's requests.
    pub provider: Option<String>,
    /// Only what carries this tag (`X-Litegen-Tags`).
    pub tag: Option<String>,
    /// Only requests of this status.
    #[param(value_type = narrow::LoggedStatus, inline, required = false)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SpendReportQuery {
    /// What a row stands for: a `day`, unless you say otherwise.
    #[param(value_type = SpendGroupBy, inline, required = false)]
    pub group_by: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SpendLogsQuery {
    /// One request, by its id: a generation's id is its request's.
    pub id: Option<String>,
}

/// Turn the query into a filter the caller is allowed to run.
async fn build_filter(state: &AppState, ctx: &KeyContext, q: &SpendQuery) -> Result<SpendFilter, Response> {
    let explicit = said(&q.org_id);
    let org_id = if is_platform_admin(ctx) {
        explicit.map(str::to_string).or_else(|| ctx.org_id.clone())
    } else {
        let org = super::active_org(ctx, explicit)?;
        require_org(state, ctx, &org, Access::Read, Permission::OrgRead).await?;
        Some(org)
    };
    // An app-bound API key only ever sees its own app.
    let mut app_id = said(&q.app_id).map(str::to_string);
    if ctx.user.is_none() && ctx.key_id.is_some() {
        if let Some(bound) = &ctx.app_id {
            if app_id.as_ref().is_some_and(|a| a != bound) {
                return Err(forbidden("this API key can only report on its own application"));
            }
            app_id = Some(bound.clone());
        }
    }
    let (from, to) = parse_range(q.from.as_deref(), q.to.as_deref())?;
    let status = narrow::status(said(&q.status), &narrow::LOGGED)?;
    let (key_id, user_id) = (narrow::key_id(said(&q.key_id))?, narrow::user_id(said(&q.user_id))?);
    let provider = said(&q.provider).map(str::to_ascii_lowercase);
    narrow::asked_for(state, org_id.as_deref(), provider.as_deref(), said(&q.model)).await?;
    let clean = |v: &Option<String>| said(v).map(str::to_string);
    Ok(SpendFilter {
        id: None,
        org_id,
        app_id,
        from,
        to,
        key_id,
        user_id,
        end_user: clean(&q.end_user),
        model: clean(&q.model),
        provider,
        tag: clean(&q.tag),
        status,
    })
}

/// GET /v1/spend/report — Spend and request counts grouped by one dimension:
/// the 1,000 groups that cost most, or the latest 1,000 hours or days. Keys,
/// people, applications and organizations come with their names. The totals
/// count every request, and `truncated` says that groups were left out.
#[utoipa::path(
    get,
    path = "/v1/spend/report",
    params(SpendReportQuery, SpendQuery),
    responses(
        (status = 200, description = "Grouped spend", body = SpendReportResponse),
        (status = 400, description = "`invalid_group_by`, `invalid_date`, `invalid_status`: the value can't be used, and the message says which can. `unknown_provider`, `unknown_model`: litegen has none by that name, and no request was for it. `invalid_key_id`, `invalid_user_id`: it is a public id or an e-mail address, and not the id", body = ErrorResponse),
        (status = 403, description = "`no_active_org`: the caller acts in no organization. `forbidden`: `org_id` names another organization than the caller's, or `app_id` another application than the key's own", body = ErrorResponse),
    ),
    tag = "Spend"
)]
pub async fn spend_report(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiQuery(by): ApiQuery<SpendReportQuery>,
    ApiQuery(q): ApiQuery<SpendQuery>,
) -> Response {
    let ctx = match ctx_of(ctx) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let store = match store(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let group_by = match said(&by.group_by) {
        None => SpendGroupBy::Day,
        Some(s) => match SpendGroupBy::parse(s) {
            Some(g) => g,
            None => {
                return bad_request("invalid_group_by", "group_by must be hour, day, model, provider, media_type, status, org, app, key, user, end_user or tag")
            }
        },
    };
    let filter = match build_filter(&state, &ctx, &q).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    let (mut data, truncated) = match store.spend_report(&filter, group_by).await {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    if let Err(e) = Names::told(&*state.db, Some(&ctx), filter.org_id.as_deref()).of_groups(group_by, &mut data).await {
        return internal(e);
    }
    // The rows add up to the total, unless some are left out, or a request is
    // in the group of each of its tags (and in none without one).
    let totals = if truncated || group_by == SpendGroupBy::Tag {
        store.spend_totals(&filter).await
    } else {
        Ok(data.iter().fold((0, 0.0), |(n, c), r| (n + r.requests, c + r.cost_usd)))
    };
    let (total_requests, total_cost_usd) = match totals {
        Ok(t) => t,
        Err(e) => return internal(e),
    };
    let report = SpendReportResponse { group_by, from: filter.from, to: filter.to, total_requests, total_cost_usd, truncated, data };
    (StatusCode::OK, Json(report)).into_response()
}

/// GET /v1/spend/logs — Attributed request log (key, user, end user, tags), newest first, with why a request failed.
#[utoipa::path(
    get,
    path = "/v1/spend/logs",
    params(SpendLogsQuery, SpendQuery, PageQuery),
    responses(
        (status = 200, description = "Spend log page", body = SpendLogsResponse),
        (status = 400, description = "`invalid_date`, `invalid_status`: the value can't be used, and the message says which can. `unknown_provider`, `unknown_model`: litegen has none by that name, and no request was for it. `invalid_key_id`, `invalid_user_id`: it is a public id or an e-mail address, and not the id", body = ErrorResponse),
        (status = 403, description = "`no_active_org`: the caller acts in no organization. `forbidden`: `org_id` names another organization than the caller's, or `app_id` another application than the key's own", body = ErrorResponse),
    ),
    tag = "Spend"
)]
pub async fn spend_logs(
    State(state): State<Arc<AppState>>,
    ctx: Option<Extension<KeyContext>>,
    ApiQuery(one): ApiQuery<SpendLogsQuery>,
    ApiQuery(q): ApiQuery<SpendQuery>,
    ApiQuery(page): ApiQuery<PageQuery>,
) -> Response {
    let ctx = match ctx_of(ctx) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let store = match store(&state) {
        Ok(s) => s,
        Err(r) => return r,
    };
    let filter = match build_filter(&state, &ctx, &q).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    let filter = SpendFilter { id: said(&one.id).map(str::to_string), ..filter };
    // Everybody in the organization reads what was spent. Why a request failed can repeat words of it, so that goes to
    // whoever finds the request in `GET /v1/logs`.
    let errors_of = match listed_makers(Some(&ctx), Permission::KeyReadAny, Permission::KeyReadOwn) {
        Ok(user) => user,
        Err(r) => return r,
    };
    let (page, per_page) = page.page();
    let found = async {
        let (mut data, total) = store.spend_logs(&filter, errors_of, page, per_page).await?;
        Names::told(&*state.db, Some(&ctx), filter.org_id.as_deref()).of_spend(&mut data).await?;
        Ok::<_, sqlx::Error>((data, total))
    };
    match found.await {
        Ok((data, total)) => page_of(data, total, page, per_page),
        Err(e) => internal(e),
    }
}
