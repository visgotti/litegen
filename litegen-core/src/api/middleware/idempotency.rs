//! `Idempotency-Key` on every billed POST (PixelGenie L1, 3D doc §3G).
//!
//! A client that crashed after litegen accepted a job, but before it recorded
//! the job's id, retries the same request: without a key that retry is a
//! second billed job. With one, the same key and the same request within 24
//! hours replay the first response byte for byte, and bill nothing:
//!
//! - same key, same request, finished → the stored response, with
//!   `Idempotent-Replayed: true`. A picture in it that litegen keeps is read
//!   from its file ([`InFiles`]), and one that was deleted since answers 410;
//! - same key, same request, still running → 409 `idempotency_request_in_progress`;
//! - same key, another request → 409 `idempotency_key_reused`.
//!
//! A request refused before any vendor was called (validation, auth, quota,
//! an unconfigured provider) does not spend its key, so a corrected request
//! may reuse it. Nor does a failure that may pass and of which the vendor made
//! nothing (a 429, a 5xx): the retry is what the key is for. Handlers say that
//! an answer is to be kept by putting [`VendorAttempted`] in the response's
//! extensions.
//!
//! Keys belong to their owner: the org, app and API key (or session user) the
//! request authenticated as. Another owner's key of the same spelling is a
//! different key.
//!
//! Every billed POST, key or no key, runs to its end in a task of its own: a
//! client that hangs up mid-call does not cancel the vendor call, and the
//! request's reservations are settled exactly as if it had stayed.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

use super::body::{read_json, Multipart, UnreadableBody};
use super::recorded::InFiles;
use super::{AppState, KeyContext};
use crate::api::errors::{error_with, retry_later, SHOULD_RETRY};
use crate::db::{IdempotencyBegin, StoredResponse};

/// Marks a response that a vendor had a part in, and that is the last word on
/// its request (`ProxyError::is_the_last_word`): what an `Idempotency-Key`
/// records and replays.
#[derive(Debug, Clone, Copy)]
pub struct VendorAttempted;

/// The header of an answer that is sent again.
pub(crate) const REPLAYED: HeaderName = HeaderName::from_static("idempotent-replayed");

/// Longest key accepted, as Stripe and the IETF draft suggest.
const MAX_KEY_LEN: usize = 255;

/// The largest request body hashed: the generation routes' own limit, which
/// `GET /v1/models` serves as `capabilities.max_request_bytes`, so a keyed
/// request may be as large as the listing says (dashboard-server review #1).
const MAX_BODY: usize = super::body::MAX_GENERATION_BODY;

/// The largest response stored for replay as it is: that of a request that
/// kept nothing carries its images inline.
const MAX_STORED_RESPONSE: usize = 64 * 1024 * 1024;

fn refusal(status: StatusCode, code: &str, message: &str) -> Response {
    let still_running = code == "idempotency_request_in_progress";
    let mut resp = error_with(status, code, message, serde_json::json!({ "param": "Idempotency-Key", "retryable": still_running }));
    if still_running {
        resp.headers_mut().insert("retry-after", HeaderValue::from_static("1"));
    }
    resp
}

/// Whose key this is: one owner's keys never collide with another's.
pub(crate) fn scope_of(ctx: Option<&KeyContext>) -> String {
    let Some(ctx) = ctx else { return "anonymous".to_string() };
    let principal = match (&ctx.key_id, &ctx.user) {
        (Some(k), _) => format!("key:{k}"),
        (None, Some(u)) => format!("user:{}", u.user_id),
        (None, None) => "master".to_string(),
    };
    format!(
        "org:{}|app:{}|{principal}",
        ctx.org_id.as_deref().unwrap_or("-"),
        ctx.app_id.as_deref().unwrap_or("-"),
    )
}

/// The request's identity: method, path and body. A form's boundary is chosen
/// per send, so it is taken out first; a JSON body is canonicalised, so key
/// order and whitespace do not make one request two. `Err` is why its route
/// would not read it.
///
/// A key is good for 24 hours, whichever version answered it first, so what a
/// body hashes to must stay as it is.
pub(crate) fn request_hash(method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> Result<String, UnreadableBody> {
    // Up to 25 MiB parsed, re-serialised and hashed: off the async workers (P15).
    crate::util::blocking::cpu_heavy(body.len(), || hash_request(method, path, content_type, body))
}

fn hash_request(method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> Result<String, UnreadableBody> {
    let mut h = Sha256::new();
    h.update(method.as_bytes());
    h.update(b" ");
    h.update(path.as_bytes());
    h.update(b"\n");
    match content_type.filter(|ct| Multipart::is(ct)) {
        // Byte for byte: a file part needn't be UTF-8, and a lossy read would
        // make two different uploads one request.
        Some(ct) => {
            let boundary = Multipart::boundary(ct)?;
            let mut hashed = 0;
            for at in memchr::memmem::find_iter(body, &boundary) {
                h.update(&body[hashed..at]);
                h.update(b"litegen-boundary");
                hashed = at + boundary.len();
            }
            h.update(&body[hashed..]);
        }
        None => h.update(read_json(body)?.to_string().as_bytes()),
    }
    Ok(hex::encode(h.finalize()))
}

/// Headers worth replaying: those that belong to the answer (its body's type,
/// where the job it started is, the preference it honoured, whether and when to
/// retry) and litegen's own.
fn replayable_header(name: &str) -> bool {
    matches!(name, "content-type" | "location" | "preference-applied" | "retry-after") || name == SHOULD_RETRY.as_str() || name.starts_with("x-litegen-")
}

/// The answer `stored` is.
fn rebuild(stored: StoredResponse) -> Response {
    let len = stored.body.len();
    let mut resp = Response::new(Body::from(stored.body));
    resp.headers_mut().insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    *resp.status_mut() = StatusCode::from_u16(stored.status).unwrap_or(StatusCode::OK);
    for (k, v) in &stored.headers {
        if let (Ok(k), Ok(v)) = (axum::http::HeaderName::try_from(k.as_str()), HeaderValue::from_str(v)) {
            resp.headers_mut().insert(k, v);
        }
    }
    resp
}

/// The middleware. Layered on each billed POST route, inside authentication.
pub async fn idempotency_middleware(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let Some(raw) = req.headers().get("idempotency-key") else {
        return run_to_completion(next.run(req)).await;
    };
    let key = match raw.to_str() {
        Ok(k) if !k.is_empty() && k.len() <= MAX_KEY_LEN && k.bytes().all(|b| b.is_ascii_graphic()) => k.to_string(),
        _ => {
            return refusal(
                StatusCode::BAD_REQUEST,
                "idempotency_key_invalid",
                "Idempotency-Key must be 1 to 255 visible ASCII characters",
            )
        }
    };
    let scope = scope_of(req.extensions().get::<KeyContext>());
    // Read through the same body budget and deadline as the routes behind
    // (`body.rs`): a keyed body is charged as it arrives, and handed on with
    // its charge, so the route reads it from memory without charging again.
    let (parts, body) = match state.in_flight.body().read_request(req, MAX_BODY).await {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let content_type = parts.headers.get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    // What its route would refuse unread is refused here, as it would refuse
    // it: a request that can't run has nothing to look up or record.
    let hash = match request_hash(parts.method.as_str(), parts.uri.path(), content_type.as_deref(), &body.bytes) {
        Ok(hash) => hash,
        Err(why) => return why.into_response(),
    };

    // The record this request makes is held with a lease, renewed while the
    // request runs (migration 030): if its process dies, the key is free for
    // the retry once the lease lapses, not 15 minutes on.
    let held_by = format!("idem-{}", uuid::Uuid::new_v4());
    match state.db.idempotency_begin_held(&scope, &key, &hash, &held_by, crate::management::reservations::LEASE).await {
        Err(e) => {
            // Without its record the request cannot be made safe to retry,
            // and running it unguarded is exactly the double bill the key is
            // there to stop.
            tracing::error!(error = %e, "idempotency record unavailable");
            if crate::db::may_have_landed(&e) {
                let_go_when_it_can(state.db.clone(), (scope, key, held_by));
            }
            return retry_later(StatusCode::SERVICE_UNAVAILABLE, "idempotency_unavailable", "the Idempotency-Key record could not be read; retry shortly", 1);
        }
        Ok(IdempotencyBegin::Replay(mut stored)) => {
            if stored.in_files {
                // They are what litegen answers with, not files that somebody names: as many as there were once are read again.
                stored.body = match InFiles::read(&stored.body, &state, &body.own_room()).await {
                    Ok(answer) => answer,
                    Err(mut why) => {
                        // Gone for good is this key's answer from now on.
                        if why.status() == StatusCode::GONE {
                            why.headers_mut().insert(REPLAYED, HeaderValue::from_static("true"));
                        }
                        return why;
                    }
                };
            }
            let mut resp = rebuild(stored);
            resp.headers_mut().insert(REPLAYED, HeaderValue::from_static("true"));
            return resp;
        }
        Ok(IdempotencyBegin::Conflict) => {
            return refusal(
                StatusCode::CONFLICT,
                "idempotency_key_reused",
                "this Idempotency-Key was used for a different request; send a new key",
            )
        }
        Ok(IdempotencyBegin::InProgress) => {
            return refusal(
                StatusCode::CONFLICT,
                "idempotency_request_in_progress",
                "a request with this Idempotency-Key is still running; retry shortly",
            )
        }
        Ok(IdempotencyBegin::Started) => {}
    }

    // Run and record in a task of its own (see `run_to_completion`): the
    // outcome is stored even when the client hung up, so its retry replays it
    // instead of waiting out a stale "in progress" record and running (and
    // billing) again. The key's lease is renewed until it is recorded, and
    // left to lapse if the request is cut.
    let held = Held { _renewed: crate::management::reservations::Live::idempotency(&scope, &key, &held_by), scope, key, by: held_by };
    run_to_completion(async move {
        let resp = next.run(body.into_request(parts)).await;
        settle(&state.db, held, resp).await
    })
    .await
}

/// A key this request holds, its lease renewed for as long as this lives.
struct Held {
    scope: String,
    key: String,
    by: String,
    _renewed: crate::management::reservations::Live,
}

/// Run a billed request to its end in a task of its own. A client that hangs
/// up mid-call drops this future, not the request: the vendor call still
/// finishes, and its reservations are settled exactly as if the client had
/// stayed (released when nothing was made, charged when something was). Run
/// inline, the handler was dropped at its vendor `.await` and its key quota
/// and limit reservations stayed held for good (E12). The task keeps the
/// request's span, so its vendor calls carry the request's `traceparent`.
///
/// A graceful stop cuts a request still running when its grace ends
/// (`crate::shutdown`): dropped while the runtime still runs, it gives back
/// what it reserved before litegen exits. Dropped with the runtime, the
/// releases its guards spawned never ran.
async fn run_to_completion(fut: impl std::future::Future<Output = Response> + Send + 'static) -> Response {
    use tracing::Instrument;
    match tokio::spawn(crate::shutdown::cut_at_stop(crate::api::requests::Name::at_hand().over(fut).instrument(tracing::Span::current()))).await {
        Ok(Some(resp)) => resp,
        // Its connection was closed when the grace ended; this answers a
        // caller still waiting in-process, if any.
        Ok(None) => retry_later(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", "litegen stopped before this request finished; retry it", 1),
        Err(e) => {
            // The panic's text stays in the log; the caller gets the JSON
            // `internal_error` every other 500 has (handlers review #9).
            crate::api::errors::internal(format!("a billed request's task failed: {e}"))
        }
    }
}

/// Record `resp` under its key — or free the key when no vendor was called —
/// and hand it back. Only while the key is still `held` by this request: once
/// its lease lapsed, a retry may hold it, and keeps its own record.
async fn settle(db: &Arc<dyn crate::db::DatabaseStore>, held: Held, resp: Response) -> Response {
    if resp.extensions().get::<VendorAttempted>().is_none() {
        if let Err(e) = db.idempotency_release_held(&held.scope, &held.key, &held.by).await {
            tracing::warn!(error = %e, "failed to release an unspent idempotency key; it is let go as soon as it can be");
            let_go_when_it_can(db.clone(), (held.scope, held.key, held.by));
        }
        return resp;
    }

    let (mut rparts, rbody) = resp.into_parts();
    let in_files = rparts.extensions.remove::<InFiles>().and_then(|recorded| serde_json::to_vec(&recorded).ok());
    let (body, rbody, in_files) = match in_files {
        // What is recorded of it is here, and small. The answer goes out as it is.
        Some(recorded) => (recorded, rbody, true),
        None => match axum::body::to_bytes(rbody, MAX_STORED_RESPONSE).await {
            Ok(b) => (b.to_vec(), Body::from(b), false),
            Err(e) => {
                tracing::error!(error = %e, "response too large to record for its Idempotency-Key");
                // The JSON `internal_error` every other 500 has (FU-IDEM).
                return crate::api::errors::error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "response too large to record");
            }
        },
    };
    let stored = StoredResponse {
        status: rparts.status.as_u16(),
        headers: rparts
            .headers
            .iter()
            .filter(|(k, _)| replayable_header(k.as_str()))
            .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().to_string(), v.to_string())))
            .collect(),
        body,
        in_files,
    };
    if let Err(e) = db.idempotency_complete_held(&held.scope, &held.key, &held.by, &stored).await {
        // The vendor was called and this response is the only record of it:
        // the caller has it now, and the record follows.
        tracing::warn!(error = %e, "failed to record a response under its Idempotency-Key; trying again while the key stays held");
        record_when_it_can(db.clone(), held, stored);
    }
    Response::from_parts(rparts, rbody)
}

/// Let go of a key that nothing was done under, `(scope, key, held by)`, as soon as that can be written. Until then whoever sends their
/// request again is told that it still runs, which would go on until its lease lapses.
fn let_go_when_it_can(db: Arc<dyn crate::db::DatabaseStore>, (scope, key, by): (String, String, String)) {
    crate::shutdown::spawn_tracked(async move {
        let not_yet = |e: &sqlx::Error| tracing::warn!(error = %e, "an unspent idempotency key can't be released just now");
        let release = || db.idempotency_release_held(&scope, &key, &by);
        _ = crate::db::until_it_stands(std::time::Duration::ZERO, |_| {}, not_yet, release).await;
    });
}

/// Try again to record `response` under the key `held`, on a tracked task, by
/// a settlement's schedule: after each of [`SETTLE_RETRY_DELAYS`], then every
/// last delay, until it lands or the process stops. The key stays held
/// meanwhile, so a client that retries is told the request is still running,
/// and then gets this answer: were the key let go, its retry would run, and be
/// billed, again.
///
/// [`SETTLE_RETRY_DELAYS`]: crate::management::reservations::SETTLE_RETRY_DELAYS
fn record_when_it_can(db: Arc<dyn crate::db::DatabaseStore>, held: Held, response: StoredResponse) {
    use crate::management::reservations::{again_after, SETTLE_RETRY_DELAYS};
    crate::shutdown::spawn_tracked(async move {
        for delay in again_after(&SETTLE_RETRY_DELAYS) {
            tokio::time::sleep(delay).await;
            match db.idempotency_complete_held(&held.scope, &held.key, &held.by, &response).await {
                Ok(()) => return,
                Err(e) => tracing::warn!(error = %e, "a response still can't be recorded under its Idempotency-Key"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hash of a body its route reads.
    fn hash(path: &str, content_type: &str, body: &[u8]) -> String {
        request_hash("POST", path, Some(content_type), body).expect("a body its route reads")
    }

    #[test]
    fn a_json_body_hashes_the_same_whatever_its_layout() {
        let a = hash("/v1/models3d/generations", "application/json", br#"{"model":"m","prompt":"p"}"#);
        let b = hash("/v1/models3d/generations", "application/json", b"{ \"prompt\": \"p\",\n \"model\": \"m\" }");
        assert_eq!(a, b);
        let c = hash("/v1/models3d/generations", "application/json", br#"{"model":"m","prompt":"q"}"#);
        assert_ne!(a, c);
        let other_path = hash("/v1/videos/generations", "application/json", br#"{"model":"m","prompt":"p"}"#);
        assert_ne!(a, other_path);
    }

    /// A form as a client writes it with `boundary`, twice in a file's bytes too.
    fn form(boundary: &str) -> Vec<u8> {
        let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{{}}\r\n--{boundary}\r\n").into_bytes();
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"image\"\r\n\r\n\x89\xff\xfe");
        body.extend_from_slice(format!("{boundary}{boundary}\r\n--{boundary}--\r\n").as_bytes());
        body
    }

    #[test]
    fn a_multipart_body_hashes_the_same_whatever_its_boundary() {
        let a = hash("/x", "multipart/form-data; boundary=aaa111", &form("aaa111"));
        for (given, boundary) in [("zzz999", "zzz999"), ("\"a b\"", "a b"), ("===17===", "===17==="), ("aaaa", "aaaa")] {
            assert_eq!(hash("/x", &format!("multipart/form-data; boundary={given}"), &form(boundary)), a, "{given}");
        }
    }

    /// A key answered by the version before an upgrade is found
    /// after it, so these are the lines whose SHA-256 a request has been known
    /// by since keys were first taken.
    #[test]
    fn a_requests_hash_is_the_one_earlier_versions_recorded() {
        let of = |lines: &[u8]| hex::encode(Sha256::digest(lines));
        let json = br#"{ "prompt": "caf\u00e9", "n": 1, "model": "m", "strength": 0.350, "seed": 12345678901234567890, "extra": { "b": [1e-7, null], "a": true } }"#;
        let canonical = "POST /v1/images/generations\n{\"extra\":{\"a\":true,\"b\":[1e-7,null]},\"model\":\"m\",\"n\":1,\"prompt\":\"caf\u{e9}\",\"seed\":12345678901234567890,\"strength\":0.35}";
        assert_eq!(hash("/v1/images/generations", "application/json", json), of(canonical.as_bytes()));
        let line = [b"POST /v1/images/generations\n".as_slice(), &form("litegen-boundary")].concat();
        assert_eq!(hash("/v1/images/generations", "multipart/form-data; boundary=----WebKitFormBoundaryAaB03x", &form("----WebKitFormBoundaryAaB03x")), of(&line));
    }

    /// What no route reads has no hash, and nothing is built of it
    /// to find out.
    #[test]
    fn a_body_its_route_would_not_read_has_no_hash() {
        let refusal = |content_type: &str, body: &[u8]| request_hash("POST", "/x", Some(content_type), body).map_err(|why| why.code());
        assert_eq!(refusal("application/json", format!("[{}0]", "0,".repeat(60_000)).as_bytes()), Err("too_many_values"));
        assert_eq!(refusal("application/json", br#"{"prompt":"a\u0000"}"#), Err("nul_character"));
        assert_eq!(refusal("application/json", b"{"), Err("malformed_request"));
        assert_eq!(refusal("multipart/form-data; boundary=", b"--"), Err("malformed_multipart"));
    }

    #[test]
    fn two_uploads_that_differ_only_in_binary_bytes_are_two_requests() {
        // Image bytes aren't UTF-8; read lossily, both files became U+FFFD.
        let body = |file: &[u8]| {
            let mut b = b"--bnd\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.png\"\r\n\r\n".to_vec();
            b.extend_from_slice(file);
            b.extend_from_slice(b"\r\n--bnd--\r\n");
            b
        };
        let ct = "multipart/form-data; boundary=bnd";
        assert_ne!(hash("/x", ct, &body(&[0x89, 0xff, 0xfe])), hash("/x", ct, &body(&[0x89, 0xfd, 0xfc])));
    }

    /// E12: the task a billed request runs in keeps the request's span, so its
    /// vendor calls still carry its `traceparent` (`inject_trace_headers`
    /// reads `Span::current()`) and its lines in the log stay in the request's trace.
    #[tokio::test]
    async fn a_billed_request_keeps_its_span_in_its_own_task() {
        use tracing::Instrument;
        let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry());
        let resp = run_to_completion(async {
            let name = tracing::Span::current().metadata().map_or("none", |m| m.name());
            let mut r = StatusCode::OK.into_response();
            r.headers_mut().insert("x-span", HeaderValue::from_static(name));
            r
        })
        .instrument(tracing::info_span!("billed-request"))
        .await;
        assert_eq!(resp.headers()["x-span"], "billed-request", "the handler ran outside the request's span");
    }

    /// A billed handler that panics.
    async fn a_handler_that_panics() -> Response {
        panic!("a handler bug at src/api/handlers/x.rs:12")
    }

    /// Handlers review #9: a billed request whose task panicked answers the
    /// JSON `internal_error` body every other 500 has, naming nothing of the
    /// panic. It answered `text/plain` "the request failed", which a client
    /// that reads `error.code` can't parse; since E12 that is every billed
    /// POST, keyed or not.
    #[tokio::test]
    async fn a_billed_request_that_panics_answers_the_json_internal_error() {
        let resp = run_to_completion(a_handler_that_panics()).await;
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        assert_eq!(
            (content_type.as_str(), body["error"]["code"].as_str(), body["error"]["type"].as_str()),
            ("application/json", Some("internal_error"), Some("internal_error")),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        assert_eq!(body["error"]["message"], "internal server error", "{body}");
    }

    /// FU-IDEM (follow-ups 2026-11-13): a vendor's answer too large to record
    /// under its Idempotency-Key answers the JSON `internal_error` body every
    /// other 500 has. It answered `text/plain` "response too large to
    /// record", which a client that reads `error.code` can't parse. The body
    /// is a MiB over the limit, sent a MiB at a time from one static buffer,
    /// so the test copies none of it.
    #[tokio::test]
    async fn a_response_too_large_to_record_answers_the_json_internal_error() {
        static MIB: [u8; 1 << 20] = [0; 1 << 20];
        let chunks = MAX_STORED_RESPONSE / MIB.len() + 1;
        let body = Body::from_stream(futures::stream::iter(
            (0..chunks).map(|_| Ok::<_, std::convert::Infallible>(bytes::Bytes::from_static(&MIB))),
        ));
        let mut resp = Response::new(body);
        resp.extensions_mut().insert(VendorAttempted);
        let db: Arc<dyn crate::db::DatabaseStore> = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let (scope, key, by) = ("org:-|app:-|master", "too-large", "idem-test");
        let held = Held { scope: scope.into(), key: key.into(), by: by.into(), _renewed: crate::management::reservations::Live::idempotency(scope, key, by) };

        let resp = settle(&db, held, resp).await;
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 16).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        assert_eq!(
            (content_type.as_str(), body["error"]["code"].as_str(), body["error"]["type"].as_str()),
            ("application/json", Some("internal_error"), Some("internal_error")),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        assert_eq!(body["error"]["message"], "response too large to record", "{body}");
    }

    /// P15 (timing; run alone): hashing a maximum-size body holds no async
    /// worker. On today's one-worker runtime, a task queued behind the hash
    /// waited as long as the hash took (over a second in a debug build).
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn hashing_a_large_body_leaves_the_runtime_free() {
        let pad = "A".repeat(25 * 1024 * 1024 - 1024);
        let body = format!(r#"{{"model":"m","prompt":"p","reference_images":[{{"type":"base64","value":"{pad}"}}]}}"#).into_bytes();
        let started = std::time::Instant::now();
        let inline = request_hash("POST", "/v1/images/generations", Some("application/json"), &body);
        let alone = started.elapsed();
        assert!(alone >= std::time::Duration::from_millis(200), "too light to show a stall: {alone:?}");
        let (hash, stall) =
            crate::util::blocking::longest_stall_while(async move { request_hash("POST", "/v1/images/generations", Some("application/json"), &body) }).await;
        assert_eq!(hash, inline, "the same hash, wherever it ran");
        assert!(stall < alone / 4, "the runtime stalled {stall:?} while hashing (the hash alone takes {alone:?})");
    }

    #[test]
    fn keys_belong_to_their_owner() {
        let ctx = |org: &str, key: Option<uuid::Uuid>| KeyContext {
            key_id: key,
            scopes: vec![],
            rpm_limit: None,
            quota_remaining: None,
            webhook_url: None,
            user: None,
            permissions: vec![],
            session_id: None,
            org_id: Some(org.to_string()),
            app_id: Some("app".to_string()),
            oauth_grant_id: None,
            owner: None,
        };
        let k = uuid::Uuid::new_v4();
        assert_ne!(scope_of(Some(&ctx("org-a", Some(k)))), scope_of(Some(&ctx("org-b", Some(k)))));
        assert_ne!(scope_of(Some(&ctx("org-a", Some(k)))), scope_of(Some(&ctx("org-a", None))));
        assert_eq!(scope_of(Some(&ctx("org-a", Some(k)))), scope_of(Some(&ctx("org-a", Some(k)))));
    }
}
