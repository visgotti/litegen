//! Every operation the OpenAPI document lists is served by the router, under
//! the method the document gives it.
//!
//! `/openapi.json` is built from the `#[utoipa::path]` attributes, not from the
//! route table, and the MCP coverage test
//! (`every_openapi_operation_is_a_tool_or_excluded`) checks the document
//! against the tool catalog, never against the router. So a route dropped from
//! `create_router_with_hooks`, or mounted under another method, would still be
//! documented, and only a caller would notice.
//!
//! This test sends one request per documented operation to the harness app,
//! without a credential, and fails on the two answers axum gives a request
//! that no route takes:
//! - `405 Method Not Allowed`: the path is routed, but not for this method;
//! - `404 Not Found` with an empty body: no route matches the path. The router
//!   sets no fallback, so that is axum's own answer. A handler's own 404, for a
//!   dummy id that names nothing, carries an error body.

mod harness;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use tower::ServiceExt;
use utoipa::OpenApi;

/// A documented path with its parameters filled in: `{x}` becomes `x0`, and a
/// wildcard `{*x}` becomes `a/b`.
fn concrete(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let end = start + rest[start..].find('}').unwrap_or_else(|| panic!("{path}: a parameter is never closed"));
        out.push_str(&rest[..start]);
        match rest[start + 1..end].strip_prefix('*') {
            Some(_) => out.push_str("a/b"),
            None => {
                out.push_str(&rest[start + 1..end]);
                out.push('0');
            }
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// One request without a credential (POST, PUT and PATCH carry `{}` as JSON):
/// its status, and whether it is a 404 with an empty body. `None` when no
/// answer comes within 60 s. The body is read only for a 404, so a streamed
/// answer can't hold the test.
async fn ask(app: &Router, method: Method, uri: &str) -> Option<(StatusCode, bool)> {
    let request = Request::builder().method(method.clone()).uri(uri);
    let request = if matches!(method, Method::POST | Method::PUT | Method::PATCH) {
        request.header("content-type", "application/json").body(Body::from("{}"))
    } else {
        request.body(Body::empty())
    }
    .unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let empty_404 = status == StatusCode::NOT_FOUND
            && axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap().is_empty();
        (status, empty_404)
    })
    .await
    .ok()
}

#[tokio::test]
async fn every_documented_operation_is_routed() {
    let (app, _db) = harness::app_with_mock_3d().await;

    // The two answers this test looks for are axum's own, for requests no
    // route takes. A fallback, or a layer wrapped around one, would answer
    // those requests itself, and every operation below would pass whatever
    // the router lost. So both answers are checked first.
    assert_eq!(
        ask(&app, Method::GET, "/route-inventory/unrouted").await,
        Some((StatusCode::NOT_FOUND, true)),
        "a path no route takes must get axum's empty 404, or this test can't see a dropped route"
    );
    assert_eq!(
        ask(&app, Method::TRACE, "/health/live").await.map(|(status, _)| status),
        Some(StatusCode::METHOD_NOT_ALLOWED),
        "a routed path under a method it doesn't serve must get axum's 405, or this test can't see a route under the wrong method"
    );
    // Most documented routes sit behind `Router::layer`ed auth, scope and CSRF
    // layers, which wrap a route's 405 too: an auth layer that turned a
    // credential-less request away would answer 401 for every method, and a
    // route mounted under the wrong method would pass. The harness's default
    // config lets such a request through, which this checks on a layered
    // GET-only route.
    assert_eq!(
        ask(&app, Method::PUT, "/v1/models").await.map(|(status, _)| status),
        Some(StatusCode::METHOD_NOT_ALLOWED),
        "PUT on the GET-only /v1/models, behind the auth, scope and CSRF layers, must get axum's 405: credential-less \
         requests no longer get past the auth layer, so this test's 405 check is blind"
    );

    let doc = litegen::api::openapi::ApiDoc::openapi();
    let mut checked = 0;
    let mut failures = Vec::new();
    for (path, item) in &doc.paths.paths {
        let operations = [
            (Method::GET, &item.get),
            (Method::PUT, &item.put),
            (Method::POST, &item.post),
            (Method::DELETE, &item.delete),
            (Method::OPTIONS, &item.options),
            (Method::HEAD, &item.head),
            (Method::PATCH, &item.patch),
            (Method::TRACE, &item.trace),
        ];
        for (method, operation) in operations {
            if operation.is_none() {
                continue;
            }
            checked += 1;
            let uri = concrete(path);
            match ask(&app, method.clone(), &uri).await {
                None => failures.push(format!("{method} {path} ({uri}): no answer within 60 s")),
                Some((status, _)) if status == StatusCode::METHOD_NOT_ALLOWED => {
                    failures.push(format!("{method} {path} ({uri}): {status}"));
                }
                Some((status, true)) => failures.push(format!("{method} {path} ({uri}): {status} with an empty body")),
                Some(_) => {}
            }
        }
    }
    assert!(checked > 0, "the OpenAPI document lists no operation");
    assert!(
        failures.is_empty(),
        "{} of {checked} documented operations are not routed under their method:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
