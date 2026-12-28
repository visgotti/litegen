//! The axum layers that run hooks around the generation routes, and the
//! error answers they give: `refused_by_hook` (the hook's own status),
//! `hook_failed` (503) and `server_at_capacity` (503, as backpressure).

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::process::{HookCallError, HookFn, HookOutcome, Refusal};
use super::request::{apply_answer, arrive, check_answer, headers_view, merge_headers, readable, ArrivedRequest};
use super::{Hook, HookSet, OnError, RouteGroup};
use crate::api::handlers::FileAnswer;
use crate::api::middleware::backpressure::InFlightLimit;
use crate::api::middleware::body::BodyError;

/// What the layers around a group of routes know: the hooks, the group, and the
/// places for the requests that go on behind them.
pub(crate) type Around = (Arc<HookSet>, RouteGroup, Arc<InFlightLimit>);

/// Whether a request to `group` would find every place taken behind the hooks.
/// Only a generation and a quote need one.
fn behind_is_full(group: RouteGroup, places: &InFlightLimit) -> bool {
    matches!(group, RouteGroup::Generations | RouteGroup::Cost) && places.is_full()
}

/// The request as `pre_call` left it, for `post_call` to see without reading
/// the body again.
#[derive(Clone)]
pub(crate) struct PreCallView(pub Arc<Value>);

/// Who read the body of a request `post_call` is to see.
enum Read {
    ByPreCall(Request, Arc<Value>),
    Here(ArrivedRequest),
}

/// Headers a refusal may not set: litegen writes the body and its framing.
const NOT_FROM_A_REFUSAL: [&str; 9] =
    ["content-type", "content-length", "transfer-encoding", "connection", "keep-alive", "proxy-connection", "upgrade", "te", "trailer"];

/// Runs the `pre_call` of every hook that runs on `group` (its `routes:`) on
/// the raw request, before authentication. Each group of hooked routes has
/// layers of its own (`api::handlers::create_router_with_hooks`).
pub async fn pre_call_layer(State((hooks, group, places)): State<Around>, req: Request, next: Next) -> Response {
    if !hooks.defines_on(HookFn::PreCall, group) {
        return next.run(req).await;
    }
    let reads_body = readable(req.method(), group);
    // With every place behind it taken, or as many requests in the hooks,
    // refuse now rather than after the upload, as the routes without hooks do.
    if reads_body && (behind_is_full(group, &places) || hooks.buffering.available_permits() == 0) {
        return BodyError::Busy.into_response();
    }
    // The body first, charged to the hook layer's budget as it arrives and
    // within its deadline: a client still sending holds only what it sent.
    let arrived = match arrive(req, group, &hooks.body).await {
        Ok(arrived) => arrived,
        Err(response) => return response,
    };
    // Then a slot, for a request whose body this layer read: it bounds the
    // requests that are in the hooks, which have no place of litegen's yet;
    // past it, the same quick 503 that backpressure gives. A request with no
    // body read here (a status read, a file) never waits on it.
    let in_the_hooks = match reads_body.then(|| hooks.buffering.clone().try_acquire_owned()) {
        Some(Err(_)) => return BodyError::Busy.into_response(),
        held => held.and_then(Result::ok),
    };
    let hooked = match arrived.look().await {
        Ok(hooked) => hooked,
        Err(response) => return response,
    };
    let mut current = hooked.view();
    let mut changed = false;
    for hook in hooks.on(HookFn::PreCall, group) {
        match hook.process.call(HookFn::PreCall, &[&*current], hook.timeout).await {
            Ok(HookOutcome::Unchanged) => {}
            Ok(HookOutcome::Replaced(next_view)) => match check_answer(&hooked, &next_view) {
                Ok(()) => {
                    current = Arc::new(next_view);
                    changed = true;
                }
                Err(m) => {
                    if let Some(response) = failed(hook, HookFn::PreCall, &HookCallError::Malformed(m)) {
                        return response;
                    }
                }
            },
            Ok(HookOutcome::Refused(r)) => return refused(&hook.name, r),
            Err(e) => {
                if let Some(response) = failed(hook, HookFn::PreCall, &e) {
                    return response;
                }
            }
        }
    }
    // The view holds the whole body: it goes along only for a post_call to
    // read, rather than staying in memory for every request.
    let keep = hooks.defines_on(HookFn::PostCall, group).then(|| current.clone());
    match apply_answer(hooked, changed.then_some(&*current)) {
        Ok(mut req) => {
            if let Some(seen) = keep {
                req.extensions_mut().insert(PreCallView(seen));
            }
            // From here on litegen's own places count it, and it may leave its
            // own while it waits for a file.
            drop(in_the_hooks);
            next.run(req).await
        }
        Err(m) => unusable("pre_call", m),
    }
}

/// Runs the `post_call` of every hook that runs on `group` (its `routes:`) on
/// the response the handler produced, inside authentication, so the hooks
/// know the caller. Only a JSON body is read; any other body (the
/// converter's file) streams through untouched, and so does a stored file,
/// whatever type its store gives it.
pub async fn post_call_layer(State((hooks, group, places)): State<Around>, req: Request, next: Next) -> Response {
    if !hooks.defines_on(HookFn::PostCall, group) {
        return next.run(req).await;
    }
    let reads_body = readable(req.method(), group);
    let caller = caller_view(&req);
    // With every place taken, refuse before the upload (as in pre_call_layer).
    if reads_body && behind_is_full(group, &places) {
        return BodyError::Busy.into_response();
    }
    // The body first, when no pre_call read it already (as in pre_call_layer).
    let read = match req.extensions().get::<PreCallView>().map(|v| v.0.clone()) {
        Some(view) => Read::ByPreCall(req, view),
        None => match arrive(req, group, &hooks.body).await {
            Ok(arrived) => Read::Here(arrived),
            Err(response) => return response,
        },
    };
    let (req, request_view) = match read {
        Read::ByPreCall(req, view) => (req, view),
        Read::Here(arrived) => {
            let hooked = match arrived.look().await {
                Ok(hooked) => hooked,
                Err(response) => return response,
            };
            let view = hooked.view();
            match apply_answer(hooked, None) {
                Ok(req) => (req, view),
                Err(m) => return unusable("post_call", m),
            }
        }
    };

    let (mut parts, body) = next.run(req).await.into_parts();
    // It has no place of litegen's any more, and lies here several times over
    // while the hooks look at it. So they are shown as many answers at once as
    // there are places, and one more waits: a vendor may have been paid for it.
    let _shown = if reads_body { hooks.shown.clone().acquire_owned().await.ok() } else { None };
    let framing = parts.headers.get(header::CONTENT_LENGTH).cloned();
    let says_json = parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|ct| ct.starts_with("application/json"));
    let is_json = says_json && parts.extensions.get::<FileAnswer>().is_none();
    let (stream, bytes) = if is_json {
        match axum::body::to_bytes(body, usize::MAX).await {
            Ok(bytes) => (None, Some(bytes)),
            Err(e) => return unusable("post_call", format!("could not read litegen's response: {e}")),
        }
    } else {
        (Some(body), None)
    };
    let body_view = bytes.as_ref().map(|b| serde_json::from_slice::<Value>(b).unwrap_or(Value::Null)).unwrap_or(Value::Null);
    let original = json!({ "status": parts.status.as_u16(), "headers": headers_view(&parts.headers), "body": body_view });

    // What the hooks made of it so far; litegen's own until one changes it.
    let mut answered: Option<Value> = None;
    for hook in hooks.on(HookFn::PostCall, group) {
        let args = [&*request_view, answered.as_ref().unwrap_or(&original), &caller];
        match hook.process.call(HookFn::PostCall, &args, hook.timeout).await {
            Ok(HookOutcome::Unchanged) => {}
            Ok(HookOutcome::Replaced(next_view)) => match check_response(&next_view, is_json) {
                Ok(()) => answered = Some(next_view),
                Err(m) => {
                    if let Some(response) = failed(hook, HookFn::PostCall, &HookCallError::Malformed(m)) {
                        return response;
                    }
                }
            },
            Ok(HookOutcome::Refused(r)) => return refused(&hook.name, r),
            Err(e) => {
                if let Some(response) = failed(hook, HookFn::PostCall, &e) {
                    return response;
                }
            }
        }
    }

    if let Some(answered) = &answered {
        if let Some(status) = answered.get("status").and_then(Value::as_u64) {
            parts.status = StatusCode::from_u16(status as u16).unwrap_or(parts.status);
        }
        if let Some(headers) = answered.get("headers") {
            match merge_headers(&parts.headers, &original["headers"], headers) {
                Ok(merged) => parts.headers = merged,
                Err(m) => return unusable("post_call", m),
            }
        }
    }
    let body = match (stream, bytes) {
        // The hook saw no streamed body: the stream keeps its own framing.
        (Some(stream), _) => {
            crate::hooks::request::keep_framing(&mut parts.headers, framing);
            stream
        }
        (None, Some(bytes)) => {
            let changed = answered.as_ref().and_then(|a| a.get("body")).filter(|b| **b != original["body"]);
            let bytes = changed.and_then(|body| serde_json::to_vec(body).ok()).map_or(bytes, Bytes::from);
            parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
            Body::from(bytes)
        }
        (None, None) => Body::empty(),
    };
    Response::from_parts(parts, body)
}

/// Check a `post_call` answer: a status litegen can send, headers that map
/// names to strings, and a body changed only where litegen's was JSON.
fn check_response(answer: &Value, body_is_json: bool) -> Result<(), String> {
    let Some(obj) = answer.as_object() else {
        return Err("a hook returns the response object, a string, or nothing".into());
    };
    if let Some(status) = obj.get("status") {
        if !status.as_u64().is_some_and(|s| (100..=599).contains(&s)) {
            return Err(format!("status {status} isn't an HTTP status"));
        }
    }
    if let Some(headers) = obj.get("headers") {
        let Some(map) = headers.as_object() else {
            return Err("headers must map names to strings".into());
        };
        for (name, value) in map {
            let Some(value) = value.as_str() else {
                return Err(format!("header {name} must be a string, not {value}"));
            };
            HeaderName::from_bytes(name.to_ascii_lowercase().as_bytes()).map_err(|_| format!("{name:?} isn't a valid header name"))?;
            crate::util::header_value(value).map_err(|_| format!("header {name}'s value isn't valid"))?;
        }
    }
    if !body_is_json && obj.get("body").is_some_and(|b| !b.is_null()) {
        return Err("this response's body isn't JSON, so a hook can't change it".into());
    }
    Ok(())
}

/// Who litegen authenticated: what `post_call` gets as `caller`.
fn caller_view(req: &Request) -> Value {
    caller_of(req.extensions().get::<crate::api::middleware::KeyContext>(), req.headers())
}

/// Who litegen authenticated, as a hook sees them.
fn caller_of(ctx: Option<&crate::api::middleware::KeyContext>, headers: &axum::http::HeaderMap) -> Value {
    json!({
        "key_id": ctx.and_then(|c| c.key_id).map(|k| k.to_string()),
        "org_id": ctx.and_then(|c| c.org_id.clone()),
        "app_id": ctx.and_then(|c| c.app_id.clone()),
        "end_user": crate::management::enforce::RequestAttribution::from_headers(headers).ok().and_then(|a| a.end_user),
        "user": ctx.and_then(|c| c.user.as_ref()).map(|u| json!({ "id": u.user_id, "email": u.email, "role": u.role })),
    })
}

/// Ask every hook that defines `file_access` whether to serve a stored file,
/// in order; the first refusal is the answer. Runs after litegen's own owner
/// check, so a hook can only refuse what litegen would serve
/// (`docs/storage-access.md`): on the file route, and on a request that names
/// a stored generation as an input, whose `method` it is. `Err` is the
/// response to send instead.
pub async fn file_access(
    hooks: &HookSet,
    method: &axum::http::Method,
    uri: &axum::http::Uri,
    headers: &axum::http::HeaderMap,
    ctx: Option<&crate::api::middleware::KeyContext>,
    file: Value,
) -> Result<(), Response> {
    if !hooks.defines(HookFn::FileAccess) {
        return Ok(());
    }
    let request = json!({
        "method": method.as_str(),
        "path": uri.path(),
        "query": uri.query().unwrap_or(""),
        "headers": headers_view(headers),
        "body": Value::Null,
        "files": [],
    });
    let caller = caller_of(ctx, headers);
    for hook in hooks.with(HookFn::FileAccess) {
        let e = match hook.process.call(HookFn::FileAccess, &[&request, &file, &caller], hook.timeout).await {
            Ok(HookOutcome::Unchanged) => continue,
            Ok(HookOutcome::Refused(r)) => return Err(refused(&hook.name, r)),
            // The process maps every other answer of file_access to Malformed.
            Ok(HookOutcome::Replaced(v)) => HookCallError::Malformed(format!("returned {v}")),
            Err(e) => e,
        };
        if let Some(response) = failed(hook, HookFn::FileAccess, &e) {
            return Err(response);
        }
    }
    Ok(())
}

/// A hook that failed: its policy decides between answering 503 and carrying
/// on as if it had returned nothing.
fn failed(hook: &Hook, phase: HookFn, e: &HookCallError) -> Option<Response> {
    let policy = match phase {
        HookFn::PreCall => hook.pre_policy,
        HookFn::PostCall => hook.post_policy,
        HookFn::FileAccess => hook.file_policy,
    };
    tracing::warn!(target: "litegen::hooks", hook = %hook.name, phase = phase.name(), error = %e, policy = ?policy, "hook failed");
    match policy {
        OnError::Refuse => Some(hook_failed(&hook.name, e)),
        OnError::Allow => None,
    }
}

/// What `phase`'s hooks answered passed each check and still can't be used:
/// refused, whatever their policy, and logged.
fn unusable(phase: &str, why: String) -> Response {
    let e = HookCallError::Malformed(why);
    tracing::error!(target: "litegen::hooks", phase, error = %e, "a hook's answer could not be used");
    hook_failed(phase, &e)
}

/// The 503 for a hook that failed. `e` in full is in litegen's log.
fn hook_failed(hook: &str, e: &HookCallError) -> Response {
    let body = json!({ "error": {
        "type": "hook_error",
        "code": "hook_failed",
        "message": format!("hook {hook} {}", e.outcome()),
        "retryable": true,
        "hook": hook,
    }});
    (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response()
}

pub(crate) fn refused(hook: &str, r: Refusal) -> Response {
    let status = StatusCode::from_u16(r.status).unwrap_or(StatusCode::FORBIDDEN);
    let body = json!({ "error": {
        "type": "hook_error",
        "code": "refused_by_hook",
        "message": r.message,
        "hook": hook,
    }});
    let mut response = (status, Json(body)).into_response();
    for (name, value) in r.headers {
        let name = name.to_ascii_lowercase();
        if NOT_FROM_A_REFUSAL.contains(&name.as_str()) {
            continue;
        }
        if let (Ok(name), Ok(value)) = (HeaderName::from_bytes(name.as_bytes()), crate::util::header_value(&value)) {
            response.headers_mut().append(name, value);
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::HookConfig;
    use axum::routing::post;
    use tower::ServiceExt;

    /// `requests` at once, each with the largest body there is.
    fn limits(requests: usize) -> crate::hooks::HookLimits {
        crate::hooks::HookLimits { requests, bytes: (requests * crate::hooks::MAX_BODY_BYTES) as u64, body_timeout: std::time::Duration::from_secs(60) }
    }

    fn python() -> bool {
        std::process::Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success())
    }

    /// Whether the request reaching the handler (a generation route) still
    /// carries the view `pre_call` built, with these hook entries.
    async fn view_kept_with(entries: &[Value]) -> String {
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hooks");
        let configs: Vec<HookConfig> = entries.iter().map(|e| serde_json::from_value(e.clone()).unwrap()).collect();
        let hooks = HookSet::start(&configs, &fixtures, limits(4)).await.unwrap().unwrap();
        let probe = |req: Request| async move {
            if req.extensions().get::<PreCallView>().is_some() {
                "kept"
            } else {
                "dropped"
            }
        };
        let app = axum::Router::new()
            .route("/v1/images/generations", post(probe))
            .layer(axum::middleware::from_fn_with_state((hooks, RouteGroup::Generations, Arc::new(InFlightLimit::new(4))), pre_call_layer));
        let req = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(r#"{"prompt":"a fox"}"#)).unwrap();
        let resp = app.oneshot(req).await.unwrap();
        String::from_utf8(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
    }

    /// The view holds the whole body as JSON: carrying it to the handler costs
    /// a copy of every request, so it goes along only for a post_call to read.
    #[tokio::test]
    async fn the_request_view_is_kept_only_for_a_post_call_to_read() {
        if !python() {
            eprintln!("SKIPPED: python3 not installed");
            return;
        }
        assert_eq!(view_kept_with(&[json!({ "path": "pre_only.py" })]).await, "dropped");
        assert_eq!(view_kept_with(&[json!({ "path": "behaviour.py" })]).await, "kept");
        // Nor for a post_call that doesn't run on the route (its `routes:`).
        let elsewhere = [json!({ "path": "pre_only.py" }), json!({ "path": "behaviour.py", "routes": ["cost"] })];
        assert_eq!(view_kept_with(&elsewhere).await, "dropped");
    }

    /// The route group decides whether a hook reads a request's body, not the
    /// path: a POST's is read unless its group streams (`convert`, the upload;
    /// `files`, the file). The same POST to the same path, mounted in each
    /// group in turn: a streaming route added to a group needs no list of
    /// paths beside the group.
    #[tokio::test]
    async fn the_route_group_decides_whether_a_hook_reads_the_body() {
        if !python() {
            eprintln!("SKIPPED: python3 not installed");
            return;
        }
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hooks");
        let every_group = RouteGroup::ALL.map(RouteGroup::name);
        let configs = vec![serde_json::from_value::<HookConfig>(json!({ "path": "behaviour.py", "routes": every_group })).unwrap()];
        let hooks = HookSet::start(&configs, &fixtures, limits(4)).await.unwrap().unwrap();
        let mut seen = Vec::new();
        for group in RouteGroup::ALL {
            let app = axum::Router::new()
                .route("/v1/probe", post(|| async { "handled" }))
                .layer(axum::middleware::from_fn_with_state((hooks.clone(), group, Arc::new(InFlightLimit::new(4))), pre_call_layer));
            let req = Request::post("/v1/probe")
                .header("content-type", "application/json")
                .header("x-test-action", "report")
                .body(Body::from(r#"{"probe":1}"#))
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let answer: Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
            assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {answer}", group.name());
            let view: Value = serde_json::from_str(answer["error"]["message"].as_str().unwrap_or("null")).unwrap();
            seen.push((group.name(), view["body"].clone()));
        }
        let read = json!({ "probe": 1 });
        assert_eq!(
            seen,
            vec![
                ("generations", read.clone()),
                ("cost", read.clone()),
                ("status", read.clone()),
                ("convert", Value::Null),
                ("files", Value::Null),
                ("jobs", read)
            ]
        );
    }

    /// A hook layer counts the requests its hooks look at, and none that go on
    /// behind it: those have litegen's places, and leave them while they wait
    /// for a file. It kept each to its end, so with any hook at all that wait
    /// turned everybody else's request away.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_hook_layer_counts_no_request_that_goes_on_behind_it() {
        if !python() {
            eprintln!("SKIPPED: python3 not installed");
            return;
        }
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hooks");
        let configs = vec![serde_json::from_value::<HookConfig>(json!({ "path": "behaviour.py" })).unwrap()];
        for layer in ["pre_call", "post_call"] {
            let hooks = HookSet::start(&configs, &fixtures, limits(1)).await.unwrap().unwrap();
            let (entered, gate) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Semaphore::new(0)));
            let handler = {
                let (entered, gate) = (entered.clone(), gate.clone());
                move || async move {
                    entered.notify_one();
                    let _open = gate.acquire().await;
                    "done"
                }
            };
            let routes = axum::Router::new().route("/v1/images/generations", post(handler));
            let state = (hooks, RouteGroup::Generations, Arc::new(InFlightLimit::new(1)));
            let app = match layer {
                "pre_call" => routes.layer(axum::middleware::from_fn_with_state(state, pre_call_layer)),
                _ => routes.layer(axum::middleware::from_fn_with_state(state, post_call_layer)),
            };
            let ask = || {
                let request =
                    Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(r#"{"prompt":"a fox"}"#)).unwrap();
                tokio::spawn(app.clone().oneshot(request))
            };
            let mut both = Vec::new();
            for which in ["the first", "the second"] {
                both.push(ask());
                let there = tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified()).await;
                assert!(there.is_ok(), "{layer}: {which} doesn't come to the handler, which keeps each until it is told");
            }
            gate.add_permits(2);
            for one in both {
                assert_eq!(one.await.unwrap().unwrap().status(), StatusCode::OK, "{layer}");
            }
        }
    }

    /// With every place taken behind a hook layer, a request with a body is refused
    /// at once, before a byte of its upload is read, as backpressure refuses
    /// on the routes without hooks. Both layers: `post_call` alone reads the
    /// body when no `pre_call` did.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn at_capacity_a_hook_layer_refuses_before_reading_the_body() {
        use futures::StreamExt as _;
        use std::sync::atomic::{AtomicBool, Ordering};
        if !python() {
            eprintln!("SKIPPED: python3 not installed");
            return;
        }
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hooks");
        let configs = vec![serde_json::from_value::<HookConfig>(json!({ "path": "behaviour.py" })).unwrap()];
        let mut outcomes = Vec::new();
        for layer in ["pre_call", "post_call"] {
            let hooks = HookSet::start(&configs, &fixtures, limits(1)).await.unwrap().unwrap();
            let places = Arc::new(InFlightLimit::new(1));
            let taken = places.place().expect("the only one");
            let routes = axum::Router::new().route("/v1/images/generations", post(|| async { "done" }));
            let state = (hooks, RouteGroup::Generations, places);
            let app = match layer {
                "pre_call" => routes.layer(axum::middleware::from_fn_with_state(state, pre_call_layer)),
                _ => routes.layer(axum::middleware::from_fn_with_state(state, post_call_layer)),
            };

            // A request whose upload has begun and will never end.
            let polled = Arc::new(AtomicBool::new(false));
            let started = {
                let polled = polled.clone();
                futures::stream::once(async move {
                    polled.store(true, Ordering::SeqCst);
                    Ok::<_, std::io::Error>(Bytes::from_static(b"{\"prompt\":"))
                })
            };
            let uploading = Request::post("/v1/images/generations")
                .header("content-type", "application/json")
                .body(Body::from_stream(started.chain(futures::stream::pending())))
                .unwrap();
            let answered = tokio::time::timeout(std::time::Duration::from_secs(2), app.clone().oneshot(uploading)).await;
            drop(taken);

            let outcome = match answered {
                Ok(Ok(refused)) => {
                    let status = refused.status().as_u16();
                    let retry_after = refused.headers().get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()).unwrap_or("-").to_string();
                    let body: Value = serde_json::from_slice(&axum::body::to_bytes(refused.into_body(), usize::MAX).await.unwrap()).unwrap();
                    let read = if polled.load(Ordering::SeqCst) { "its body read" } else { "its body unread" };
                    format!("{status} {}, Retry-After {retry_after}, {read}", body["error"]["code"].as_str().unwrap_or("-"))
                }
                Ok(Err(never)) => match never {},
                Err(_) => "no answer within 2 s: the layer was reading the upload".to_string(),
            };
            outcomes.push((layer, outcome));
        }
        let at_once = "503 server_at_capacity, Retry-After 1, its body unread".to_string();
        assert_eq!(
            outcomes,
            vec![("pre_call", at_once.clone()), ("post_call", at_once)],
            "with the only place taken, each layer refuses a request at once, before reading its upload"
        );
    }
}
