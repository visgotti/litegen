//! What a server without a master key turns away. It asks nobody who they are: whoever reaches it is taken for somebody at its own
//! computer (`middleware::dev_bypass_context`). But a browser there reaches it for every page that is open in it, wherever that is
//! from:
//!
//! - **A page may send a request it can't read the answer of.** The picture is made and paid for all the same. A browser says which
//!   page sends it (`Origin`, `Sec-Fetch-Site`), so what another site's page sends is refused.
//! - **A page may give its own name this computer's address**, from one moment to the next (DNS rebinding). To the browser litegen is
//!   then that page's own server: it reads every answer, and could sign up as the Owner. The request comes to that name (`Host`), so
//!   what comes to a name that isn't litegen's is refused.
//!
//! Where there is a master key, a page has none to send, and nothing here applies. Programs send no `Origin`, and what is on this
//! computer or in its own network goes on calling litegen by any name it has there.

use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::uri::Authority;
use axum::http::{header, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;

use super::errors::error;
use super::middleware::{asks_for_no_key, AppState};
use crate::mcp::auth::OriginPolicy;

/// Which pages may call a server without a key, and by which names it is called.
pub(crate) struct Keyless {
    pages: OriginPolicy,
    /// Those beside the names that only its own network has. None: any.
    names: Option<Vec<String>>,
}

impl Keyless {
    /// For the server of `state`, if it is one.
    pub(crate) fn of(state: &AppState) -> Option<Arc<Self>> {
        let config = &state.router.config;
        asks_for_no_key(state).then(|| Arc::new(Self { pages: OriginPolicy::new(crate::mcp::callers(config)), names: crate::mcp::hosts(config) }))
    }

    fn goes_by(&self, at: &Authority) -> bool {
        let name = at.host().trim_end_matches('.');
        let known = |own: &String| own.eq_ignore_ascii_case(name) || own.eq_ignore_ascii_case(at.as_str());
        only_near_has(name) || self.names.as_ref().is_none_or(|names| names.iter().any(known))
    }

    /// Whether a page of `origin` may send a request to `at`.
    fn lets(&self, origin: &str, at: Option<&Authority>) -> bool {
        if self.pages.allows(origin) {
            return true;
        }
        // A page that litegen serves, or a program of this computer's own on another port.
        let page = origin.parse::<Uri>().ok().and_then(|page| page.into_parts().authority);
        page.is_some_and(|page| Some(&page) == at || is_this_computer(page.host()))
    }
}

/// Around everything that a server without a key serves.
pub(crate) async fn from_here_alone(State(keyless): State<Arc<Keyless>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let said = |name| headers.get(name).map(|value| value.to_str().unwrap_or("?").trim());
    let at = match said(header::HOST) {
        Some(host) => match host.parse::<Authority>().ok().filter(|at| keyless.goes_by(at)) {
            Some(at) => Some(at),
            None => return not_its_name(host),
        },
        // A client of HTTP/1.0, or a tool's call that MCP sends on.
        None => None,
    };
    let origin = said(header::ORIGIN);
    let refused = match origin {
        Some(origin) => !crate::mcp::oauth::is_public_path(request.uri().path()) && !keyless.lets(origin, at.as_ref()),
        // Somebody who follows a link sends no origin, and looks at what is theirs.
        None => !request.method().is_safe() && headers.get("sec-fetch-site").is_some_and(|site| site == "cross-site"),
    };
    if refused {
        return another_sites_page(origin);
    }
    next.run(request).await
}

fn another_sites_page(origin: Option<&str>) -> Response {
    let page = match origin {
        Some(origin) if origin != "null" => format!("a page of {origin}"),
        _ => "a page of another site".to_string(),
    };
    let message = format!(
        "{page} sent this, and this litegen has no master key: it would do what any page asks that is open in a browser here. If that one may \
         call it, name it in cors.allowed_origins (LITEGEN__CORS__ALLOWED_ORIGINS), or set LITEGEN__MASTER_KEY, with which every request brings a key"
    );
    error(StatusCode::FORBIDDEN, "forbidden_origin", &message)
}

fn not_its_name(name: &str) -> Response {
    let message = format!(
        "this request came to '{name}', and this litegen, which has no master key, isn't known by that name: a web page may have given itself \
         this computer's address. If it is litegen's, set LITEGEN__SERVER__PUBLIC_BASE_URL to the address people use, or LITEGEN__MASTER_KEY, with \
         which every request brings a key"
    );
    error(StatusCode::FORBIDDEN, "forbidden_host", &message)
}

fn address(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[').trim_end_matches(']').parse().ok()
}

/// Whether `host` is one of these words, or a name below one.
fn is_of(host: &str, words: &[&str]) -> bool {
    let host = host.to_ascii_lowercase();
    words.iter().any(|word| host.strip_suffix(word).is_some_and(|before| before.is_empty() || before.ends_with('.')))
}

/// Whether `host` is the computer that asks. A browser takes every name below `localhost` for it.
fn is_this_computer(host: &str) -> bool {
    is_of(host, &["localhost"]) || address(host).is_some_and(|ip| ip.is_loopback())
}

/// Whether nobody beyond this computer's own network can have a page under `host`: an address, which no name server hands out; a
/// name of one word, such as a container's; or one below a word that is kept for private use. Containers call the computer they
/// run on `host.docker.internal`.
///
/// @see <https://www.iana.org/assignments/special-use-domain-names/special-use-domain-names.xhtml> (`localhost`, `local`, `test`, `home.arpa`)
fn only_near_has(host: &str) -> bool {
    address(host).is_some() || !host.contains('.') || is_of(host, &["localhost", "local", "internal", "test", "home.arpa"])
}
