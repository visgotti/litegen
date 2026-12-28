//! LiteGen as an MCP server. Two Streamable HTTP endpoints, on LiteLLM's
//! paths: `/mcp` serves the AI API (generate, quote, poll, models,
//! generations) and `/admin/mcp` the management API (keys, budgets, end users,
//! spend, logs, orgs, gateway). Every tool call is replayed as an internal HTTP
//! request through the real API router, so MCP runs with exactly the
//! permissions the HTTP API enforces.

pub mod auth;
pub mod catalog;
pub mod content;
pub mod dispatch;
pub mod gate;
pub mod oauth;
pub mod registry;
mod replace;
pub mod schema;
pub mod server;
#[cfg(test)]
mod tests;
pub mod wait;
mod words;

use std::sync::{Arc, OnceLock};

use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

use crate::api::middleware::body::BodyBudget;
use crate::api::middleware::AppState;
use auth::OriginPolicy;
use registry::Registry;

/// The largest MCP request body: room for a base64-encoded mesh upload.
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// The tool registry: built from the OpenAPI document once per process. A
/// tool whose schema cannot be built stops startup, naming the tool.
pub fn tool_registry() -> Arc<Registry> {
    static REGISTRY: OnceLock<Arc<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(|| {
            use utoipa::OpenApi;
            let doc = serde_json::to_value(crate::api::openapi::ApiDoc::openapi()).expect("OpenAPI document serializes");
            Arc::new(Registry::build(&doc).unwrap_or_else(|e| panic!("{e}")))
        })
        .clone()
}

/// Which of the two MCP endpoints a request came in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    /// `/mcp`: the AI API.
    Ai,
    /// `/admin/mcp`: the management API.
    Admin,
}

impl Surface {
    pub fn path(self) -> &'static str {
        match self {
            Surface::Ai => "/mcp",
            Surface::Admin => "/admin/mcp",
        }
    }

    /// The endpoint a request path names, with or without a trailing slash.
    pub fn from_path(path: &str) -> Option<Surface> {
        let path = path.strip_suffix('/').unwrap_or(path);
        [Surface::Ai, Surface::Admin].into_iter().find(|s| s.path() == path)
    }

    /// The endpoint's name in storage, metrics and the consent API.
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Ai => "ai",
            Surface::Admin => "admin",
        }
    }

    pub fn parse(s: &str) -> Option<Surface> {
        [Surface::Ai, Surface::Admin].into_iter().find(|surface| surface.as_str() == s)
    }

    /// The `?toolsets=` names a client may pick on this endpoint.
    pub fn toolsets(self) -> &'static [&'static str] {
        match self {
            Surface::Ai => &["images", "videos", "models3d", "catalog", "generations", "account"],
            Surface::Admin => &[
                "keys",
                "budgets",
                "end_users",
                "spend",
                "logs",
                "audit",
                "orgs",
                "members",
                "apps",
                "users",
                "gateway",
                "catalog",
                "system",
                "account",
                "oauth",
            ],
        }
    }

    /// The usage guide returned by `initialize` and `server/discover`.
    pub fn instructions(self) -> &'static str {
        match self {
            Surface::Ai => include_str!("instructions/ai.md"),
            Surface::Admin => include_str!("instructions/admin.md"),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Surface::Ai => "LiteGen",
            Surface::Admin => "LiteGen admin",
        }
    }
}

/// What every MCP request handler shares: the app state and the API router
/// tool calls are dispatched through.
pub struct McpShared {
    pub state: Arc<AppState>,
    pub api: axum::Router,
    pub registry: Arc<Registry>,
    pub origins: OriginPolicy,
    /// What MCP request bodies are read against (`auth::mcp_auth`): a budget
    /// of their own (`config::RequestMemory`). A
    /// call's body stays charged until its answer has been read, and so do the
    /// files it names (`Caller::rooms`). The request its tool sends on through `api` is
    /// charged there, to the API's budget; one shared budget would count every
    /// call twice.
    pub body: BodyBudget,
}

/// The browser origins that may call MCP, and a server without a key: those of
/// `cors.allowed_origins`, litegen's own public one and any the operator adds.
pub(crate) fn callers(config: &crate::config::AppConfig) -> Vec<String> {
    let mut origins = crate::api::cors::configured_origins(&config.cors, std::env::var("LITEGEN_CORS_ORIGINS").ok().as_deref());
    if let Some(url) = public_url(config) {
        origins.push(url.origin().ascii_serialization());
    }
    origins.extend(config.mcp.allowed_origins.iter().cloned());
    origins
}

/// The `Host`s that a request may come to, which guards a local server against
/// DNS rebinding: this computer's, a public deployment's own and those the
/// operator adds. `None`: any (`mcp.allowed_hosts: ["*"]`).
pub(crate) fn hosts(config: &crate::config::AppConfig) -> Option<Vec<String>> {
    if config.mcp.allowed_hosts.iter().any(|h| h == "*") {
        return None;
    }
    let mut hosts: Vec<String> = ["localhost", "127.0.0.1", "::1"].map(String::from).to_vec();
    if let Some(url) = public_url(config) {
        if let Some(host) = url.host_str() {
            hosts.push(host.to_string());
            hosts.extend(url.port().map(|port| format!("{host}:{port}")));
        }
    }
    hosts.extend(config.mcp.allowed_hosts.iter().cloned());
    Some(hosts)
}

fn public_url(config: &crate::config::AppConfig) -> Option<reqwest::Url> {
    reqwest::Url::parse(&config.server.public_base_url()).ok()
}

/// The `/mcp` and `/admin/mcp` routes, as the config enables them. `api` is the
/// HTTP API router without these routes: the router tool calls go through.
pub fn router(state: Arc<AppState>, api: axum::Router) -> axum::Router {
    let config = state.router.config.clone();
    let (origins, hosts) = (callers(&config), hosts(&config));

    let body = BodyBudget::of_bytes("MCP messages", crate::config::RequestMemory::of(&config).mcp, config.server.request_body_timeout())
        .with_files_of_its_own("files that MCP tools read");
    let shared = Arc::new(McpShared { state, api, registry: tool_registry(), origins: OriginPolicy::new(origins), body });

    let mut routes = axum::Router::new();
    if !config.mcp.enabled {
        return routes;
    }
    routes = mount(routes, Surface::Ai, service(Surface::Ai, shared.clone(), hosts.clone()));
    if config.mcp.admin_enabled {
        routes = mount(routes, Surface::Admin, service(Surface::Admin, shared.clone(), hosts));
    }
    let state = shared.state.clone();
    let routes = routes.layer(axum::middleware::from_fn_with_state(shared, auth::mcp_auth));
    if oauth::available(&state) {
        routes.merge(oauth::routes(state))
    } else {
        routes
    }
}

/// An endpoint at its path and with a trailing slash: people and clients
/// paste either, and one form must not 404 while the other works.
fn mount(routes: axum::Router, surface: Surface, svc: StreamableHttpService<server::LiteGenMcp, NeverSessionManager>) -> axum::Router {
    routes.route_service(surface.path(), svc.clone()).route_service(&format!("{}/", surface.path()), svc)
}

fn service(surface: Surface, shared: Arc<McpShared>, hosts: Option<Vec<String>>) -> StreamableHttpService<server::LiteGenMcp, NeverSessionManager> {
    // Stateless: no session ids, so any replica can serve any request, and
    // plain JSON responses unless a tool streams progress. Origin is checked by
    // `auth::mcp_auth`, so rmcp's own Origin check stays off.
    let config = StreamableHttpServerConfig::default().with_legacy_session_mode(false).with_json_response(true).with_max_request_body_bytes(MAX_BODY_BYTES);
    let config = match hosts {
        Some(hosts) => config.with_allowed_hosts(hosts),
        None => config.disable_allowed_hosts(),
    };
    StreamableHttpService::new(move || Ok(server::LiteGenMcp { surface, shared: shared.clone() }), Arc::new(NeverSessionManager::default()), config)
}
