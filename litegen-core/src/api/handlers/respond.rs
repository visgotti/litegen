use super::*;
use crate::api::errors;

/// `resp` with `X-Litegen-Dropped-Params` naming `dropped`, when anything
/// was (a quote drops what its generation would, N1).
pub(super) fn with_dropped(mut resp: axum::response::Response, dropped: &[String]) -> axum::response::Response {
    if let Some((k, v)) = dropped_header(dropped) {
        resp.headers_mut().insert(k, v);
    }
    resp
}

/// [`errors::internal`], with `context` in the log beside the cause.
#[track_caller]
pub(super) fn internal_error_response(context: &str, e: &dyn std::fmt::Display) -> axum::response::Response {
    errors::internal(format_args!("{context}: {e}"))
}

/// The outermost layer of every route: a handler that panics, or a layer
/// around it, is answered as any other failure of litegen's own. Without it
/// the connection drops and the caller gets nothing. The log says where it
/// was, with what the panic said.
pub(super) async fn answer_panics(req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    use futures::FutureExt as _;
    let (method, route) = (req.method().clone(), crate::api::requests::route_of(&req).to_string());
    match std::panic::AssertUnwindSafe(next.run(req)).catch_unwind().await {
        Ok(resp) => resp,
        Err(panic) => {
            error!(%method, %route, panic = %crate::supervise::panic_text(&*panic), "a request's handler panicked");
            errors::error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "internal server error")
        }
    }
}
