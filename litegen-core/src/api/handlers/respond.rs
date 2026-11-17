use super::*;

/// `resp` with `X-Litegen-Dropped-Params` naming `dropped`, when anything
/// was (a quote drops what its generation would, N1).
pub(super) fn with_dropped(mut resp: axum::response::Response, dropped: &[String]) -> axum::response::Response {
    if let Some((k, v)) = dropped_header(dropped) {
        resp.headers_mut().insert(k, v);
    }
    resp
}

/// 403 used by tenant-data routes when the caller has no active organization
/// (e.g. a hosted master/platform context where `ctx.org_id == None`).
pub(super) fn forbidden_no_org() -> axum::response::Response {
    (
        StatusCode::FORBIDDEN,
        Json(error_response("no active organization", 403)),
    ).into_response()
}

pub(super) fn forbidden_perm_resp(perm: &str) -> axum::response::Response {
    (
        StatusCode::FORBIDDEN,
        Json(error_response(&format!("Permission '{perm}' required"), 403)),
    ).into_response()
}

/// A 500 that tells the caller nothing about its cause (SEC-DBERR): the
/// error goes to the server log at error level, with `context`, and the body
/// says "internal server error" (`internal_error`). A database error's own
/// text names tables, columns and constraints, and can echo the caller's
/// input.
pub(super) fn internal_error_response(context: &str, e: &dyn std::fmt::Display) -> axum::response::Response {
    error!(error = %e, "{context}");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("internal server error", 500))).into_response()
}

/// An error body; its `code` is the error's type, a string like every `code`
/// litegen sends (PixelGenie L15).
pub(super) fn error_response(message: &str, code: u16) -> serde_json::Value {
    let kind = match code {
        400 => "invalid_request_error",
        401 => "authentication_error",
        403 => "forbidden",
        404 => "not_found_error",
        424 => "provider_not_configured",
        429 => "rate_limit_error",
        502 => "provider_error",
        503 => "service_unavailable",
        504 => "vendor_timeout",
        _ => "internal_error",
    };
    serde_json::json!({ "error": { "message": message, "type": kind, "code": kind } })
}
