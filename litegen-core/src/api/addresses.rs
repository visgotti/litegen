//! What no address may hold: the character U+0000. Postgres can't store one, so litegen failed at nearly every id and filter that
//! had one, for somebody without an account too, and each failure of that kind wakes whoever watches the server. A body is read
//! for it on its way in ([`read_json`](super::middleware::body::read_json)).

use axum::extract::{Query, Request};
use axum::http::{StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;

use super::errors::field_error;

/// Around every route: an address that holds one is refused before anything reads it.
pub(crate) async fn without_nul(request: Request, next: Next) -> Response {
    // There is one way to write it in an address, with nothing to be decoded first.
    let holds = |part: &str| part.contains("%00");
    let address = request.uri();
    let refused = |place: &str, param: Option<&str>| {
        field_error(StatusCode::BAD_REQUEST, "nul_character", &format!("{place} holds the character U+0000, which litegen can't store"), param)
    };
    if holds(address.path()) {
        refused("the address", None)
    } else if address.query().is_some_and(holds) {
        let parameter = parameter_with_nul(address);
        refused(parameter.as_deref().unwrap_or("the query"), parameter.as_deref())
    } else {
        next.run(request).await
    }
}

/// The parameter of `address` that holds one, or whose name does.
fn parameter_with_nul(address: &Uri) -> Option<String> {
    let Query(pairs) = Query::<Vec<(String, String)>>::try_from_uri(address).ok()?;
    let (name, _) = pairs.into_iter().find(|(name, value)| name.contains('\0') || value.contains('\0'))?;
    Some(name.replace('\0', "")).filter(|name| !name.is_empty())
}
