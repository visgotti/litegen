//! The one shape of an error answer: `{"error": {"message", "type", "code"}}`.
//!
//! `code` names what went wrong, for a client to match on. `type` is the family its status puts it in ([`family`]).
//! `message` is for a person to read. A missing permission is always `forbidden_permission`, and a failure of
//! litegen's own always `internal_error`, with what failed in the server's log and never in the answer.
//!
//! Whether the same request may be sent again stands in the header [`SHOULD_RETRY`] of every error, and in the body as
//! `retryable` where that is more than its status says: on a generation's errors, and on what was turned away for now.
//!
//! Five answers have a `type` of their own, for clients that know them by it: the validator's (`validation_error`), a
//! vendor's (`vendor_rejected`, `vendor_error`), a hook's (`hook_error`), a provider nobody has a key for
//! (`provider_not_configured`) and a limit Redis couldn't check (`rate_limit_unverifiable`).

use std::fmt::Display;

use axum::extract::Request;
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;

/// The family of errors that `status` and `code` belong to.
fn family(status: StatusCode, code: &str) -> &'static str {
    match status.as_u16() {
        // What the request signs in with is no good, so a client asks for a new sign-in. Any other 401 is about one
        // request (a password typed wrong) and ends no one's sign-in.
        401 if matches!(code, "authentication_error" | "sign_in_ended" | "invalid_token") => "authentication_error",
        402 => "quota_exceeded",
        // The dashboard fetches a fresh token and sends the request again.
        403 if code == "csrf_error" => "csrf_error",
        403 => "forbidden",
        404 | 410 => "not_found_error",
        409 => "conflict",
        424 => "provider_not_configured",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        502 => "provider_error",
        503 => "service_unavailable",
        504 => "vendor_timeout",
        _ => "internal_error",
    }
}

/// Whether the request that an error answers may be sent again as it is: `true` or `false`. OpenAI's SDKs, and every other
/// that Stainless makes, look for it here. Without it they send a 408, a 409, a 429 and any 5xx again by themselves, twice,
/// so that a picture which came late was made, and billed, three times.
/// @see <https://github.com/openai/openai-node/blob/master/src/client.ts> (`shouldRetry`, 2026-12-27)
pub const SHOULD_RETRY: HeaderName = HeaderName::from_static("x-should-retry");

/// Whether an answer of this status turned its request away for now, before anything was done with it. (One that failed when
/// it was under way says so: [`HalfWay`].)
fn turned_away_for_now(status: StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 503)
}

fn advise(answer: &mut Response, again: bool) {
    answer.headers_mut().insert(SHOULD_RETRY, HeaderValue::from_static(if again { "true" } else { "false" }));
}

/// Around every route: an error that doesn't say whether to send its request again says it by its status. What was turned
/// away for now, or never heard out, may be. After a failure on litegen's side nobody can say how far a request got, so
/// that only one whose method may be repeated is.
pub(crate) async fn say_whether_to_send_again(req: Request, next: Next) -> Response {
    let may_repeat = req.method().is_idempotent();
    let mut answer = next.run(req).await;
    let status = answer.status();
    if (status.is_client_error() || status.is_server_error()) && !answer.headers().contains_key(SHOULD_RETRY) {
        let failed = status.is_server_error() && status != StatusCode::NOT_IMPLEMENTED;
        let untouched = turned_away_for_now(status) && answer.extensions().get::<HalfWay>().is_none();
        advise(&mut answer, untouched || status == StatusCode::REQUEST_TIMEOUT || (may_repeat && failed));
    }
    answer
}

/// The most characters of a message: it may repeat what was sent, and that may be as long as a body.
const MOST_SAID: usize = 8_000;

/// `text` as an answer repeats it, at most so many characters of it.
pub(crate) fn repeated(text: &str, most: usize) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]).into(),
        None => text.into(),
    }
}

/// A message, as an answer has it.
pub(crate) fn said(message: &str) -> std::borrow::Cow<'_, str> {
    repeated(message, MOST_SAID)
}

/// The body of an error answered with `status`, for an answer that adds fields or headers to it.
pub fn error_body(status: StatusCode, code: &str, message: &str) -> serde_json::Value {
    let mut body = serde_json::json!({ "error": { "message": said(message), "type": family(status, code), "code": code } });
    if turned_away_for_now(status) {
        body["error"]["retryable"] = true.into();
    }
    body
}

/// An error answer.
pub fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(error_body(status, code, message))).into_response()
}

/// An error about one field of the request, whose path `param` gives where it is known (`routes[0].model`).
pub fn field_error(status: StatusCode, code: &str, message: &str, param: Option<&str>) -> Response {
    let mut body = error_body(status, code, message);
    if let Some(param) = param {
        body["error"]["param"] = param.into();
    }
    (status, Json(body)).into_response()
}

/// An error whose answer says more than what went wrong: `fields` stand beside its `code`, or are a `type` of its own.
/// What its `retryable` says, the header says too.
pub fn error_with(status: StatusCode, code: &str, message: &str, fields: serde_json::Value) -> Response {
    let mut body = error_body(status, code, message);
    if let (Some(error), serde_json::Value::Object(fields)) = (body["error"].as_object_mut(), fields) {
        error.extend(fields);
    }
    let again = body["error"]["retryable"].as_bool();
    let mut answer = (status, Json(body)).into_response();
    if let Some(again) = again {
        advise(&mut answer, again);
    }
    answer
}

/// The 403 for a caller whose role or key lacks `permission` (`member:write`, say).
pub fn missing_permission(permission: &str) -> Response {
    error(StatusCode::FORBIDDEN, "forbidden_permission", &format!("Permission '{permission}' required"))
}

/// The same for what somebody else made or has, to a caller who may do it with their own: `permission` is the one for
/// everybody's, since they have the other.
pub fn somebody_elses(permission: &str) -> Response {
    error(StatusCode::FORBIDDEN, "forbidden_permission", &format!("Permission '{permission}' required: this one is somebody else's"))
}

/// The 403 for a key, or an app somebody signed in to, that wasn't given `scope`.
pub fn missing_scope(scope: &str) -> Response {
    error(StatusCode::FORBIDDEN, "forbidden_scope", &format!("{scope} scope required"))
}

/// The 403 for a caller who has no business there at all, whatever their role: another organization's, say.
pub fn forbidden(message: &str) -> Response {
    error(StatusCode::FORBIDDEN, "forbidden", message)
}

/// Why a request failed inside litegen.
pub struct Cause {
    /// For the server's log: a database error's text names tables and constraints, and can repeat what the caller sent.
    said: String,
    /// The database is away, which passes.
    away: bool,
}

impl Cause {
    /// It, with `what` was being done.
    pub fn of(self, what: impl Display) -> Self {
        Self { said: format!("{what}: {}", self.said), ..self }
    }
}

/// For the server's log alone.
impl Display for Cause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

impl From<&sqlx::Error> for Cause {
    fn from(e: &sqlx::Error) -> Self {
        Self { said: e.to_string(), away: crate::db::is_away(e) }
    }
}

impl From<sqlx::Error> for Cause {
    fn from(e: sqlx::Error) -> Self {
        (&e).into()
    }
}

/// What is no database's error is a fault that stays one.
macro_rules! faults {
    ($($of:ty),+) => {
        $(impl From<$of> for Cause {
            fn from(e: $of) -> Self {
                Self { said: e.to_string(), away: false }
            }
        })+
    };
}
faults!(
    String,
    &String,
    &str,
    serde_json::Error,
    &serde_json::Error,
    tokio::task::JoinError,
    &tokio::task::JoinError,
    axum::Error,
    crate::auth::password::PasswordError
);

impl From<crate::db::KeyRefusal> for Cause {
    fn from(why: crate::db::KeyRefusal) -> Self {
        match why {
            crate::db::KeyRefusal::Db(e) => e.into(),
            why => why.to_string().into(),
        }
    }
}

/// The answer to a request that failed inside litegen for `cause`: a 500, or while the database is away a 503 that says when to
/// ask again.
#[track_caller]
pub fn internal(cause: impl Into<Cause>) -> Response {
    let cause = cause.into();
    let message = if cause.away { AWAY } else { "internal server error" };
    failed(message, cause)
}

/// [`internal`], with `message` for whoever sent the request, where they have to know how far it got.
#[track_caller]
pub fn failed(message: &str, cause: impl Into<Cause>) -> Response {
    let Cause { said, away } = cause.into();
    if !away {
        tracing::error!(error = %said, at = %std::panic::Location::caller(), "a request failed inside litegen");
        return error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", message);
    }
    say_it_is_away(&said);
    let (status, code) = (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    let mut body = error_body(status, code, message);
    if let Some(error) = body["error"].as_object_mut() {
        error.remove("retryable");
    }
    let mut answer = (status, [(header::RETRY_AFTER, ASK_AGAIN_SECS)], Json(body)).into_response();
    answer.extensions_mut().insert(HalfWay);
    answer
}

/// The answer to a request nothing was done for yet, since the database couldn't be asked whose it is, or on whose key it
/// runs. Where the database is away it may be sent again as it is, whatever it asks for. Any other error is a fault
/// ([`internal`]).
#[track_caller]
pub fn not_looked_up(e: &sqlx::Error) -> Response {
    if !crate::db::is_away(e) {
        return internal(e);
    }
    say_it_is_away(&e.to_string());
    retry_later(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", AWAY, ASK_AGAIN_SECS)
}

const AWAY: &str = "litegen can't use its database just now";

/// How long whoever needs the database is told to wait while it is away.
pub(crate) const ASK_AGAIN_SECS: u64 = 5;

/// On the answer to a request that failed when it was under way: nobody can say what was done of it by then.
#[derive(Debug, Clone, Copy)]
struct HalfWay;

fn say_it_is_away(said: &str) {
    // Each of those turned away has a line of its own already (`api::requests`).
    static SAID: crate::shared::Throttle = crate::shared::Throttle::new();
    if SAID.due(std::time::Instant::now()) {
        tracing::warn!(error = %said, "the database doesn't answer: whoever asks is turned away for now, with a 503");
    }
}

/// An error that may pass (429 or 503), with how many seconds to wait in `Retry-After`.
pub fn retry_later(status: StatusCode, code: &str, message: &str, after_secs: u64) -> Response {
    let mut response = error(status, code, message);
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(after_secs));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_error_names_its_family_its_code_and_no_cause() {
        let response = internal("no such table: users");
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body, serde_json::json!({ "error": { "message": "internal server error", "type": "internal_error", "code": "internal_error" } }));

        for (status, code, family) in [
            (StatusCode::BAD_REQUEST, "invalid_name", "invalid_request_error"),
            (StatusCode::FORBIDDEN, "forbidden_permission", "forbidden"),
            (StatusCode::CONFLICT, "key_revoked", "conflict"),
            (StatusCode::PAYLOAD_TOO_LARGE, "too_large", "invalid_request_error"),
        ] {
            assert_eq!(error_body(status, code, "m"), serde_json::json!({ "error": { "message": "m", "type": family, "code": code } }));
        }
        assert_eq!(retry_later(StatusCode::TOO_MANY_REQUESTS, "locked_out", "m", 42).headers()[header::RETRY_AFTER], "42");
    }

    /// What an error doesn't say about sending its request again, its status and the request's method do.
    #[tokio::test]
    async fn an_error_that_gives_no_advice_gets_it_from_its_status() {
        use axum::body::Body;
        use tower::ServiceExt as _;
        let answers = |status: u16| axum::routing::any(move || async move { StatusCode::from_u16(status).unwrap() });
        let refusal = || async { error_with(StatusCode::BAD_GATEWAY, "vendor_error", "m", serde_json::json!({ "retryable": false })) };
        let mut app = axum::Router::new().route("/said", axum::routing::any(refusal));
        for status in [200, 400, 404, 408, 409, 429, 500, 501, 502, 503] {
            app = app.route(&format!("/{status}"), answers(status));
        }
        // The database went away: before anybody was let in, and in the middle of something.
        app = app.route("/untouched", axum::routing::any(|| async { not_looked_up(&sqlx::Error::PoolTimedOut) }));
        app = app.route("/half-way", axum::routing::any(|| async { internal(sqlx::Error::PoolTimedOut) }));
        let app = app.layer(axum::middleware::from_fn(say_whether_to_send_again));
        let of_any = ["408", "429", "503", "untouched"].as_slice();
        let of_one_that_may_be_repeated = ["408", "429", "500", "502", "503", "untouched", "half-way"].as_slice();
        for (method, again) in [("GET", of_one_that_may_be_repeated), ("DELETE", of_one_that_may_be_repeated), ("POST", of_any)] {
            for status in ["200", "400", "404", "408", "409", "429", "500", "501", "502", "503", "said", "untouched", "half-way"] {
                let req = Request::builder().method(method).uri(format!("/{status}")).body(Body::empty()).unwrap();
                let answer = app.clone().oneshot(req).await.unwrap();
                let said = answer.headers().get(SHOULD_RETRY).map(|v| v.to_str().unwrap() == "true");
                assert_eq!(said, (status != "200").then_some(again.contains(&status)), "{method} {status}");
            }
        }
        for (status, says) in [(StatusCode::TOO_MANY_REQUESTS, Some(true)), (StatusCode::SERVICE_UNAVAILABLE, Some(true)), (StatusCode::CONFLICT, None)] {
            assert_eq!(error_body(status, "code", "m")["error"]["retryable"].as_bool(), says, "{status}");
        }
    }

    /// A database that is away is no fault of the request's, nor for long. One that answers with an error is a fault.
    #[tokio::test]
    async fn a_failure_passes_while_the_database_is_away() {
        let away = || sqlx::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionReset));
        let lent = away();
        for (answer, message, retryable) in [
            (internal(away()), "litegen can't use its database just now", None),
            (internal(&lent), "litegen can't use its database just now", None),
            (internal(Cause::from(away()).of("the thing could not be read")), "litegen can't use its database just now", None),
            (failed("it is done by half", away()), "it is done by half", None),
            (not_looked_up(&away()), "litegen can't use its database just now", Some(true)),
        ] {
            assert_eq!((answer.status(), &answer.headers()[header::RETRY_AFTER]), (StatusCode::SERVICE_UNAVAILABLE, &HeaderValue::from(5)));
            let body = axum::body::to_bytes(answer.into_body(), 4096).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!((&body["error"]["code"], &body["error"]["message"]), (&"service_unavailable".into(), &message.into()));
            assert_eq!(body["error"]["retryable"].as_bool(), retryable, "{body}");
        }
        for answer in [internal(sqlx::Error::RowNotFound), failed("internal server error", "a panic"), not_looked_up(&sqlx::Error::RowNotFound)] {
            assert_eq!((answer.status(), answer.headers().get(header::RETRY_AFTER)), (StatusCode::INTERNAL_SERVER_ERROR, None));
        }
    }

    /// A refusal names what it refuses, and that may be as long as a body: one of 25 MiB came back in an answer of 50.
    #[test]
    fn a_refusal_repeats_no_more_of_a_request_than_somebody_reads() {
        let long = "é".repeat(1 << 20);
        for body in [
            error_body(StatusCode::BAD_REQUEST, "unknown_model", &format!("unknown model '{long}'")),
            crate::api::middleware::validator::err_body("model_not_found", &format!("model '{long}' not found"), Some(&long), &long),
        ] {
            let text = body.to_string();
            assert!(text.len() < 20_000 && text.contains("model 'éé") && text.contains('…'), "{} bytes", text.len());
        }
        let short = error_body(StatusCode::BAD_REQUEST, "unknown_model", "unknown model 'mock/x'");
        assert_eq!(short["error"]["message"], "unknown model 'mock/x'");
    }

    /// The dashboard signs a person out on `authentication_error`, and sends a change again on `csrf_error`.
    #[test]
    fn only_a_sign_in_that_is_no_good_is_an_authentication_error() {
        let family = |status, code| error_body(status, code, "m")["error"]["type"].as_str().unwrap().to_string();
        for code in ["authentication_error", "sign_in_ended", "invalid_token"] {
            assert_eq!(family(StatusCode::UNAUTHORIZED, code), "authentication_error", "{code}");
        }
        for code in ["invalid_credentials", "password_login_unavailable", "not_authenticated"] {
            assert_eq!(family(StatusCode::UNAUTHORIZED, code), "invalid_request_error", "{code}");
        }
        assert_eq!(family(StatusCode::FORBIDDEN, "csrf_error"), "csrf_error");
    }
}
