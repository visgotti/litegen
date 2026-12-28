//! The per-address limit on the two OAuth endpoints anyone may call without credentials that store or fetch something:
//! `/oauth/register` (a client) and `/oauth/authorize` (a pending request, and perhaps a fetch of the client's metadata
//! document). Each address may make `mcp.oauth.rate_limit_per_minute` such requests a minute
//! (`api::middleware::address_limit`). Tokens, revocation and discovery are not limited: a refresh never waits on a
//! busy network.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use super::OAuthShared;
use crate::api::middleware::address_limit::Visitor;
use crate::api::middleware::rate_limit::{unverifiable_response, LimitRefusal};

/// Refuse a request from an address that spent its allowance: 429 with
/// `Retry-After`, as a page for the browser that opened `/oauth/authorize`
/// and as an OAuth error for a client registering. With Redis and fail-closed
/// on, while Redis can't be reached, the answer is a 503 with
/// `Retry-After: 1` instead, since the allowance can't be checked: a page for
/// the browser, and the fixed `rate_limit_unverifiable` error otherwise.
pub async fn by_address(State(shared): State<Arc<OAuthShared>>, request: Request, next: Next) -> Response {
    let per_minute = shared.state.router.config.mcp.oauth.rate_limit_per_minute;
    let address = Visitor::of(request.extensions(), request.headers()).counted_as();
    let Some(address) = address.filter(|_| per_minute > 0) else { return next.run(request).await };
    let wait = match shared.limiter.try_take(address, per_minute, Instant::now()).await {
        Ok(()) => return next.run(request).await,
        Err(LimitRefusal::Unverifiable) if request.method() == Method::GET => {
            let mut page = super::authorize::unavailable_page();
            page.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(1u64));
            return page;
        }
        Err(LimitRefusal::Unverifiable) => return unverifiable_response(),
        Err(LimitRefusal::Exceeded { retry_after_secs: wait }) => wait,
    };
    tracing::info!(%address, path = request.uri().path(), "MCP OAuth request over the per-address limit");
    let mut response = if request.method() == Method::GET {
        super::authorize::busy_page(wait)
    } else {
        let description = format!("too many sign-in requests from this network; try again in {wait} seconds");
        (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "error": "temporarily_unavailable", "error_description": description })),
        )
            .into_response()
    };
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(wait));
    response
}
