//! What litegen notes of every request, whatever becomes of it: the id it goes
//! by, the span that its lines in the log and its trace are in, a line when it
//! was refused, and its place among the metrics.
//!
//! One layer does it, around all the others ([`noted`]), so an answer that no
//! handler made (a page of the dashboard, a preflight, a 404) is noted too.

use std::sync::Arc;
use std::time::Instant;

use axum::body::{to_bytes, Body, HttpBody as _};
use axum::extract::{MatchedPath, Request};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use tracing::field::{display, Empty};
use tracing::{info, info_span, Instrument as _, Span};
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

use super::middleware::{KeyContext, DEFAULT_ORG_ID};

/// What a request goes by: on its answer, on every line the log has of it, and
/// on its trace. It is its caller's own, if it came with one.
pub const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// The longest id taken from a caller.
const LONGEST_ID: usize = 128;

/// The longest answer that is read for its error's code: one says no more than
/// a few thousand characters.
const LONGEST_ERROR: usize = 64 << 10;

/// Whose spans go into no trace ([`crate::observability`]).
pub(crate) const PROBES: &str = "litegen::probes";

/// `router`, with what is noted of a request around all it does. The metrics
/// are at `metrics_path`.
pub fn noted(router: Router, metrics_path: &str) -> Router {
    // A balancer and Prometheus ask these every few seconds. A trace of each
    // would bury the others, and nobody looks for one.
    let probes: Arc<[String]> = ["/health/live", "/health/ready", metrics_path].map(String::from).into();
    router.layer(axum::middleware::from_fn(move |request: Request, next: Next| note(probes.clone(), request, next)))
}

/// The route `request` matched, as it is declared: `/v1/auth/invitations/{token}`.
pub fn route_of(request: &Request) -> &str {
    request.extensions().get::<MatchedPath>().map_or("none", |route| route.as_str())
}

async fn note(probes: Arc<[String]>, request: Request, next: Next) -> Response {
    let id = id_of(request.headers());
    let route = route_of(&request);
    let (served, probe) = (route != "none", probes.iter().any(|probe| probe == route));
    let span = span_of(&request, &id, probe);
    let (route, method) = (route.to_string(), request.method().clone());
    let mut open = Open { span: span.clone(), served, route, method, begun: Instant::now(), answered: None };
    let (mut answer, code) = code_of(AT_HAND.scope(id.clone(), next.run(request)).instrument(span).await).await;
    open.ended(answer.status(), code);
    answer.headers_mut().insert(REQUEST_ID, id);
    answer
}

/// The id of a request with these headers: its caller's own if that is 1 to 128 visible ASCII characters, which can stand
/// in a header, a log and a trace as they are, else a new one.
fn id_of(headers: &HeaderMap) -> HeaderValue {
    let theirs = headers.get(REQUEST_ID).filter(|id| (1..=LONGEST_ID).contains(&id.len()) && id.as_bytes().iter().all(u8::is_ascii_graphic));
    theirs.cloned().unwrap_or_else(|| {
        let new = format!("req-{}", uuid::Uuid::new_v4());
        HeaderValue::from_str(&new).expect("a UUID is ASCII")
    })
}

tokio::task_local! {
    /// The id of the request that this task is for.
    static AT_HAND: HeaderValue;
}

/// The id of the request at hand, where something is to say it that isn't a line of its log.
pub(crate) fn id() -> Option<String> {
    AT_HAND.try_with(|id| id.to_str().ok().map(str::to_string)).ok().flatten()
}

/// What the request at hand goes by, to be taken along to a task of its own that its work goes on in. Nothing, where there is no
/// request.
#[derive(Debug, Clone, Default)]
pub(crate) struct Name(Option<HeaderValue>);

impl Name {
    pub(crate) fn at_hand() -> Self {
        Self(AT_HAND.try_with(HeaderValue::clone).ok())
    }

    /// `work` of that request.
    pub(crate) async fn over<F: std::future::Future>(self, work: F) -> F::Output {
        match self.0 {
            Some(id) => AT_HAND.scope(id, work).await,
            None => work.await,
        }
    }
}

/// The span a request is handled in: its id, its method and the route it matched. Never its URL, which can hold a
/// credential: a signed link, an OAuth code, an invitation's token. What isn't known yet is put on it when it is.
fn span_of(request: &Request, id: &HeaderValue, probe: bool) -> Span {
    let (id, method, route) = (id.to_str().unwrap_or_default(), request.method(), route_of(request));
    macro_rules! span {
        ($target:expr) => {
            info_span!(
                target: $target, "request", request_id = %id, %method, %route,
                org_id = Empty, key_id = Empty, user_id = Empty, generation_id = Empty, status = Empty
            )
        };
    }
    let span = if probe { span!(PROBES) } else { span!(module_path!()) };
    // Its trace goes on from its caller's (W3C Trace Context), if that came along.
    if request.headers().contains_key("traceparent") {
        span.set_parent(opentelemetry::global::get_text_map_propagator(|theirs| theirs.extract(&Sent(request.headers()))));
    }
    span
}

struct Sent<'a>(&'a HeaderMap);

impl opentelemetry::propagation::Extractor for Sent<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

/// Whose the request is, on its span, now that its credentials are known. There is no word of the organization where the
/// deployment has only the one.
pub(crate) fn made_by(ctx: &KeyContext) {
    let span = Span::current();
    if let Some(org) = ctx.org_id.as_deref().filter(|org| *org != DEFAULT_ORG_ID) {
        span.record("org_id", display(org));
    }
    if let Some(key) = &ctx.key_id {
        span.record("key_id", display(key));
    }
    if let Some(user) = &ctx.user {
        span.record("user_id", display(&user.user_id));
    }
}

/// Say, once, that the links litegen hands out lead nowhere: somebody who is signed in reached it with these headers at
/// another computer's name, and it builds links to files, and the address for MCP, from one that is each reader's own
/// computer. (Anybody else may send whatever `Host` they like, and it would stand in the log as advice.)
pub(crate) fn came_to(config: &crate::config::AppConfig, headers: &HeaderMap) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if SAID.is_completed() {
        return;
    }
    let own = config.server.public_base_url();
    let is_own_computer = |url: &str| reqwest::Url::parse(url).is_ok_and(|url| crate::config::is_local(&url));
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let scheme = if text("x-forwarded-proto") == Some("https") { "https" } else { "http" };
    let Some(theirs) = text("host").and_then(|host| reqwest::Url::parse(&format!("{scheme}://{host}/")).ok()) else { return };
    // An address and nothing more, as a browser writes it.
    let named = theirs.path() == "/" && theirs.query().is_none() && theirs.fragment().is_none() && theirs.username().is_empty();
    if named && !crate::config::is_local(&theirs) && is_own_computer(&own) {
        let theirs = theirs.as_str().trim_end_matches('/');
        SAID.call_once(|| {
            tracing::warn!(
                "people reach litegen at {theirs}, but the links it hands out, to files and for MCP, begin with {own}, which is their own computer for each of \
                 them: set LITEGEN__SERVER__PUBLIC_BASE_URL={theirs}"
            )
        });
    }
}

/// The generation the request at hand made, or failed at, on its span.
pub(crate) fn made(generation_id: &str) {
    Span::current().record("generation_id", display(generation_id));
}

/// A request that has no answer yet.
struct Open {
    span: Span,
    /// litegen has the address it asked for. Whoever tries addresses for holes gets no line for each.
    served: bool,
    route: String,
    method: Method,
    begun: Instant,
    answered: Option<StatusCode>,
}

impl Open {
    fn ms(&self) -> u64 {
        self.begun.elapsed().as_millis() as u64
    }

    fn ended(&mut self, status: StatusCode, code: Option<String>) {
        self.answered = Some(status);
        if self.served && (status.is_client_error() || status.is_server_error()) {
            let code = code.as_deref().unwrap_or("-");
            self.span.in_scope(|| info!(status = status.as_u16(), %code, ms = self.ms(), "a request was refused, or failed"));
        }
        self.span.record("status", status.as_u16());
        if status.is_server_error() {
            self.span.set_status(opentelemetry::trace::Status::error(""));
        }
    }
}

impl Drop for Open {
    /// It is counted however it ended. With no answer, its caller hung up, and the server let go of it where it stood.
    fn drop(&mut self) {
        crate::measures::request(&self.route, &self.method, self.answered, self.begun.elapsed());
        if self.answered.is_none() {
            self.span.in_scope(|| info!(ms = self.ms(), "a caller hung up before the answer"));
        }
    }
}

/// `answer`, and the code of the error it is. Such an answer is short, and lies in memory whole.
async fn code_of(answer: Response) -> (Response, Option<String>) {
    let failed = answer.status().is_client_error() || answer.status().is_server_error();
    let is_json = answer.headers().get(header::CONTENT_TYPE).is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    if !failed || !is_json || answer.body().size_hint().exact().is_none_or(|len| len > LONGEST_ERROR as u64) {
        return (answer, None);
    }
    let (parts, body) = answer.into_parts();
    let body = to_bytes(body, LONGEST_ERROR).await.unwrap_or_default();
    // An app that signs in gets OAuth's form of one: `{"error": "invalid_grant"}`.
    let said: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
    let code = said.and_then(|said| said["error"]["code"].as_str().or(said["error"].as_str()).map(String::from));
    (Response::from_parts(parts, Body::from(body)), code)
}
