//! Who is calling an MCP endpoint. Credentials resolve exactly as the HTTP
//! API's own: an API key (or the master key) as a Bearer token, or nothing in
//! dev mode. Session cookies are never read here: a web page could otherwise
//! drive a signed-in browser's session through MCP.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use axum::body::HttpBody as _;
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rmcp::model::JsonRpcError;
use rmcp::ErrorData;
use tracing::Instrument;

use super::dispatch::Rooms;
use super::oauth::discovery;
use super::oauth::principal::{resolve_access_token, AccessError};
use super::oauth::token::ACCESS_PREFIX;
use super::{McpShared, Surface};
use crate::api::cors::as_sent;
use crate::api::errors::error;
use crate::api::extract::unknown_name;
use crate::api::middleware::body::{survey, BodyCharged, BodyError, UnreadableBody};
use crate::api::middleware::{dev_bypass_context, missing_credentials_response, resolve_api_key, AppState, KeyContext, OneCall};
use crate::api::openapi::QueryNames;
use crate::api::paced;
use crate::util::blocking::cpu_heavy;

/// How the caller authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallerKind {
    /// A DB-backed API key.
    ApiKey,
    /// The deployment's master key.
    MasterKey,
    /// Dev mode: single-tenant with no master key, so no credentials at all.
    Dev,
    /// An OAuth access token: the person who approved the app, as their role
    /// lets them, within the grant's org and scopes.
    OAuth,
}

/// The authenticated caller of one MCP request, put into the request's
/// extensions for the handler.
#[derive(Debug, Clone)]
pub struct Caller {
    pub ctx: KeyContext,
    pub kind: CallerKind,
    /// The caller's `Authorization` header, replayed on every tool call.
    pub authorization: Option<HeaderValue>,
    pub surface: Surface,
    /// The `?toolsets=` the client asked for; `None` means all.
    pub toolsets: Option<Vec<String>>,
    /// Room for the files the call names and for what it is answered with,
    /// beside its own body in MCP's budget ([`McpShared::body`]), held until
    /// the answer has been read.
    pub rooms: Rooms,
    /// What the requests it makes are counted as ([`Caller::for_one_call`]).
    pub(crate) call: OneCall,
    /// What this request goes by. Its tools run in a task of the MCP library's.
    pub(crate) request: crate::api::requests::Name,
}

impl Caller {
    /// The caller, for one more call that counts against their key's requests a
    /// minute: of a tool, or of the many questions that waiting for a job asks.
    pub fn for_one_call(&self) -> Caller {
        Caller { call: OneCall::default(), ..self.clone() }
    }
}

/// Which browser origins may call MCP.
#[derive(Debug, Clone)]
pub struct OriginPolicy {
    pub any: bool,
    pub allowed: Vec<String>,
}

impl OriginPolicy {
    pub fn new(origins: impl IntoIterator<Item = String>) -> Self {
        let allowed: Vec<String> = origins.into_iter().map(|o| as_sent(&o)).collect();
        OriginPolicy { any: allowed.iter().any(|o| o == "*"), allowed }
    }

    pub fn allows(&self, origin: &str) -> bool {
        self.any || self.allowed.iter().any(|o| *o == as_sent(origin))
    }
}

/// The `toolsets` query parameter, checked against the endpoint's toolsets;
/// the error is the message for a 400.
fn requested_toolsets(req: &Request, surface: Surface) -> Result<Option<Vec<String>>, String> {
    let query = Query::<HashMap<String, String>>::try_from_uri(req.uri()).map(|q| q.0).unwrap_or_default();
    let Some(raw) = query.get("toolsets") else { return Ok(None) };
    let names: Vec<String> = raw.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if names.is_empty() {
        return Ok(None);
    }
    if let Some(unknown) = names.iter().find(|n| !surface.toolsets().contains(&n.as_str())) {
        return Err(format!("unknown toolset '{unknown}'; valid toolsets: {}", surface.toolsets().join(", ")));
    }
    Ok(Some(names))
}

/// 401 that tells an MCP client on `path` how to authenticate (see
/// [`discovery::challenge_header`]), with the API's JSON error. `error` names
/// why a token was refused.
pub fn challenge(state: &AppState, path: &str, body: Option<Response>, error: Option<&str>) -> Response {
    let mut resp = body.unwrap_or_else(missing_credentials_response);
    *resp.status_mut() = StatusCode::UNAUTHORIZED;
    if let Ok(value) = HeaderValue::from_str(&discovery::challenge_header(state, path, error)) {
        resp.headers_mut().insert(header::WWW_AUTHENTICATE, value);
    }
    resp
}

/// Authenticate an MCP request: Origin, then `?toolsets=`, then credentials.
pub async fn mcp_auth(State(shared): State<Arc<McpShared>>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let Some(surface) = Surface::from_path(&path) else {
        return next.run(req).await;
    };

    if let Some(origin) = req.headers().get(header::ORIGIN) {
        let allowed = origin.to_str().map(|o| shared.origins.allows(o)).unwrap_or(false);
        if !allowed {
            return error(StatusCode::FORBIDDEN, "forbidden_origin", "Origin not allowed");
        }
    }

    // A misspelt `toolsets` would give an agent every tool, where it was meant to have a few.
    if let Some(refused) = unknown_name(req.uri(), &QueryNames::only(&["toolsets"])) {
        return refused;
    }
    let toolsets = match requested_toolsets(&req, surface) {
        Ok(t) => t,
        Err(message) => return error(StatusCode::BAD_REQUEST, "unknown_toolset", &message),
    };

    // The API accepts the token with or without the `Bearer ` prefix.
    let authorization = req.headers().get(header::AUTHORIZATION).cloned();
    let token =
        authorization.as_ref().and_then(|v| v.to_str().ok()).map(|v| v.strip_prefix("Bearer ").unwrap_or(v).trim().to_string()).filter(|t| !t.is_empty());

    let (ctx, kind) = match token {
        Some(token) if token.starts_with(ACCESS_PREFIX) => match crate::db::in_time(resolve_access_token(&shared.state, &token, surface)).await {
            Ok(ctx) => (ctx, CallerKind::OAuth),
            Err(AccessError::Invalid(reason)) => {
                let body = error(StatusCode::UNAUTHORIZED, "invalid_token", reason);
                return challenge(&shared.state, &path, Some(body), Some("invalid_token"));
            }
            Err(AccessError::Store(e)) => return crate::api::errors::not_looked_up(&e),
        },
        Some(token) => match resolve_api_key(&shared.state, &token).await {
            Ok(ctx) => {
                let kind = if ctx.key_id.is_some() {
                    CallerKind::ApiKey
                } else if shared.state.master_key.is_some() {
                    CallerKind::MasterKey
                } else {
                    CallerKind::Dev
                };
                (ctx, kind)
            }
            Err(resp) if resp.status() == StatusCode::UNAUTHORIZED => return challenge(&shared.state, &path, Some(resp), None),
            Err(resp) => return resp,
        },
        None => match dev_bypass_context(&shared.state) {
            Some(ctx) => (ctx, CallerKind::Dev),
            None => return challenge(&shared.state, &path, None, None),
        },
    };

    crate::api::requests::made_by(&ctx);

    // Tool calls replay the API key; an OAuth caller's resolved principal
    // travels as a request extension instead (see `dispatch::authorized`).
    let authorization = match kind {
        CallerKind::Dev | CallerKind::OAuth => None,
        _ => authorization,
    };

    // Read the body once to name the JSON-RPC method for metrics and tracing,
    // then hand it on unchanged. It is read as the API's bodies are, charged
    // as it arrives and within the request body deadline
    // (`api::middleware::body`), but to MCP's own budget: this charge is held
    // until the call's answer has been read, and the request its tool replays
    // through the API is charged to the API's.
    let (mut parts, body) = match shared.body.read_request(req, super::MAX_BODY_BYTES).await {
        Ok(read) => read,
        // The over-limit answer keeps MCP's own code and text.
        Err(e @ BodyError::TooLarge { .. }) => return error(e.status(), "payload_too_large", "The request is over MCP's 16 MiB limit"),
        Err(e) => return e.into_response(),
    };
    // rmcp builds the whole message, so its values are counted first, as those
    // of every other JSON body are. What it builds takes far more memory than
    // the text, and lives as long as the call, which may wait for minutes.
    let (method, parsed) = match cpu_heavy(body.bytes.len(), || survey(&body.bytes).map(|found| (rpc_method(&body.bytes), found.parsed()))) {
        Ok(read) => read,
        Err(refused) => return invalid_request(&refused),
    };
    if body.hold_parsed(parsed).is_err() {
        return BodyError::Busy.into_response();
    }
    metrics::counter!("litegen_mcp_requests_total", "surface" => surface.as_str(), "method" => method).increment(1);
    let span = tracing::info_span!("mcp.request", %method, surface = %surface.as_str(), caller = ?kind);
    parts.extensions.insert(Caller {
        ctx,
        kind,
        authorization,
        surface,
        toolsets,
        rooms: Rooms { files: body.room(), own: body.own_room() },
        call: OneCall::default(),
        request: crate::api::requests::Name::at_hand(),
    });
    let held = body.charged();
    let answer = next.run(body.into_request(parts)).instrument(span).await;
    until_it_is_read(answer, held)
}

/// `answer`, which keeps the room its call `held` until its reader has taken
/// it, and has a time to. A file handed over is megabytes of it, in one piece:
/// whoever asked for many and read none had them all lie in memory.
fn until_it_is_read(answer: Response, held: BodyCharged) -> Response {
    let (mut parts, body) = answer.into_parts();
    let len = body.size_hint().exact();
    if len.is_some_and(|len| len <= paced::CHUNK as u64) {
        return Response::from_parts(parts, body);
    }
    if let Some(len) = len {
        parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    }
    Response::from_parts(parts, paced::as_it_comes(body, held))
}

/// A message that was not read, refused as JSON-RPC does it: an error that
/// names no request, since none was read, with the API's own code beside it.
fn invalid_request(refused: &UnreadableBody) -> Response {
    let error = ErrorData::invalid_request(refused.message(), Some(serde_json::json!({ "code": refused.code() })));
    (refused.status(), Json(JsonRpcError::new(None, error))).into_response()
}

/// The JSON-RPC method a request names, from a fixed list (a client must not
/// be able to mint metric labels). Nothing else of the message is kept.
fn rpc_method(body: &[u8]) -> &'static str {
    const KNOWN: [&str; 14] = [
        "initialize",
        "notifications/initialized",
        "server/discover",
        "ping",
        "tools/list",
        "tools/call",
        "notifications/cancelled",
        "resources/list",
        "resources/templates/list",
        "resources/read",
        "prompts/list",
        "prompts/get",
        "completion/complete",
        "subscriptions/listen",
    ];
    #[derive(serde::Deserialize)]
    struct Message<'a> {
        #[serde(borrow, default)]
        method: Cow<'a, str>,
    }
    if body.trim_ascii_start().starts_with(b"[") {
        return "batch";
    }
    let Ok(Message { method }) = serde_json::from_slice(body) else { return "invalid" };
    KNOWN.iter().find(|known| **known == method).copied().unwrap_or("other")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_messages_method_is_one_of_a_fixed_list() {
        for (body, method) in [
            (r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"arguments":{"method":"ping"}}}"#, "tools/call"),
            (r#"{"method":"tools\/list"}"#, "tools/list"),
            (r#"{"method":"made/up"}"#, "other"),
            (r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, "other"),
            (r#" [{"method":"ping"}]"#, "batch"),
            ("not json", "invalid"),
        ] {
            assert_eq!(rpc_method(body.as_bytes()), method, "{body}");
        }
    }
}
