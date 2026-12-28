//! What a request gets that no route takes: an error like every other. It names
//! the address that was probably meant.

use axum::http::{Method, StatusCode, Uri};
use axum::response::Response;

use super::errors::{error, repeated};

/// The longest address that is compared with those there are.
const LONGEST: usize = 200;
/// How many letters may be wrong in one that is taken for another.
const SLIPS: usize = 2;

/// The 404 for an address litegen doesn't have.
pub(crate) fn no_such_route(method: &Method, uri: &Uri) -> Response {
    let path = uri.path();
    let message = format!("there is no {method} {}.{} GET /openapi.json lists every route", repeated(path, LONGEST), hint(method, path));
    error(StatusCode::NOT_FOUND, "unknown_route", &message)
}

/// The 405 for an address that takes other methods, which its `Allow` header names.
pub(crate) async fn wrong_method(method: Method, uri: Uri) -> Response {
    let path = uri.path();
    let message = format!("{} doesn't take {method}: the Allow header names what it takes.{}", repeated(path, LONGEST), hint(&method, path));
    error(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", &message)
}

/// " Did you mean …?", where there is something to name.
fn hint(method: &Method, path: &str) -> String {
    meant(method, path).map(|route| format!(" Did you mean {route}?")).unwrap_or_default()
}

/// The route that takes `method` and that `path` is probably meant to be: it lacks the `/v1`, has it twice, ends in a
/// slash, or is a letter or two off.
fn meant(method: &Method, path: &str) -> Option<&'static str> {
    if path.len() > LONGEST {
        return None;
    }
    let path = path.trim_end_matches('/');
    let once = path.strip_prefix("/v1").filter(|rest| rest.starts_with("/v1/")).unwrap_or(path);
    let with = format!("/v1{once}");
    super::openapi::routes_taking(method)
        .filter_map(|route| [once, &with].into_iter().filter_map(|asked| slips(route, asked)).min().map(|slips| (slips, route)))
        // Of two as near, the one that spells out more: `/v1/models3d/generations`, not `/v1/models3d/{id}`.
        .min_by_key(|(slips, route)| (*slips, route.matches('{').count()))
        .map(|(_, route)| route)
}

/// How many letters `asked` is off `route`, whose `{…}` take anything: `None` for too many.
fn slips(route: &str, asked: &str) -> Option<usize> {
    let (route, asked) = (route.split('/').collect::<Vec<_>>(), asked.split('/').collect::<Vec<_>>());
    if route.len() != asked.len() {
        return None;
    }
    let mut all = 0;
    for (one, other) in route.iter().zip(&asked) {
        if !one.starts_with('{') || other.is_empty() {
            all += letters_apart(one, other);
        }
        if all > SLIPS {
            return None;
        }
    }
    Some(all)
}

/// How many letters to put in, take out or change to make one word the other.
pub(super) fn letters_apart(one: &str, other: &str) -> usize {
    let other: Vec<char> = other.chars().collect();
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (i, a) in one.chars().enumerate() {
        let mut before = i; // what stood up and to the left
        row[0] = i + 1;
        for (j, b) in other.iter().enumerate() {
            let changed = before + usize::from(a != *b);
            before = row[j + 1];
            row[j + 1] = changed.min(before + 1).min(row[j] + 1);
        }
    }
    row[other.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_is_nearly_right_names_the_right_one() {
        for (method, asked, route) in [
            // A client whose base URL lacks the /v1, or has it already.
            (Method::POST, "/images/generations", "/v1/images/generations"),
            (Method::POST, "/v1/v1/images/generations", "/v1/images/generations"),
            (Method::POST, "/v1/image/generations", "/v1/images/generations"),
            // To a GET this is a clip with an odd id.
            (Method::POST, "/v1/videos/generation", "/v1/videos/generations"),
            (Method::POST, "/v1/model3d/generations", "/v1/models3d/generations"),
            (Method::GET, "/v1/models/", "/v1/models"),
            (Method::GET, "/v1/generation/litegen-img-1", "/v1/generations/{id}"),
            (Method::HEAD, "/helth", "/health"),
        ] {
            assert_eq!(meant(&method, asked), Some(route), "{method} {asked}");
        }
        for nothing_like_it in ["/", "/v1", "/v1/chat/completions", "/wp-login.php", "/v1/embeddings", &format!("/v1/{}", "a".repeat(5000))] {
            assert_eq!(meant(&Method::GET, nothing_like_it), None, "{nothing_like_it}");
        }
    }

    #[test]
    fn letters_apart_counts_each_slip_once() {
        for (one, other, apart) in
            [("", "", 0), ("models", "models", 0), ("models", "model", 1), ("image", "images", 1), ("cost", "coat", 1), ("abc", "", 3), ("ünï", "uni", 2)]
        {
            assert_eq!((letters_apart(one, other), letters_apart(other, one)), (apart, apart), "{one} {other}");
        }
    }
}
