//! The metrics as Prometheus reads them. What there is to count is in
//! [`crate::measures`].
//!
//! [`init_prometheus`] sets up the library that adds the numbers up, without the
//! web server it could bring. The router serves [`metrics_handler`] at
//! `observability.metrics_path` (default `/metrics`) unless
//! `observability.metrics_enabled` is false: to anybody, or behind a credential
//! ([`crate::config::ObservabilityConfig::metrics_are_guarded`]).
use std::sync::OnceLock;

use axum::extract::Request;
use axum::http::header;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};

use crate::measures::{Kind, BUCKETS, SERIES};

static PROMETHEUS_HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

/// Set up the counting, once: the first call does, and every other gets what it made.
pub fn init_prometheus() -> &'static PrometheusHandle {
    PROMETHEUS_HANDLE.get_or_init(|| {
        let mut builder = PrometheusBuilder::new();
        for (name, upto) in BUCKETS {
            builder = builder.set_buckets_for_metric(Matcher::Full(name.to_string()), upto).expect("no list of buckets is empty");
        }
        let handle = builder.install_recorder().expect("nothing else installs a metrics recorder");
        for (name, kind, says) in SERIES {
            match kind {
                Kind::Counter => metrics::describe_counter!(name, says),
                Kind::Gauge => metrics::describe_gauge!(name, says),
                Kind::Histogram => metrics::describe_histogram!(name, says),
            }
        }
        handle
    })
}

/// `GET` at `observability.metrics_path`: every series, in Prometheus' text format.
pub async fn metrics_handler() -> impl IntoResponse {
    let body = PROMETHEUS_HANDLE.get().map(PrometheusHandle::render).unwrap_or_default();
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], body)
}

/// Around the metrics where they need a credential: whoever has the `token` made for them
/// (`observability.metrics_token`) needs no other. It opens nothing else, so a monitoring server that is broken into
/// gives nothing away but these.
pub(crate) async fn open_to(token: std::sync::Arc<str>, request: Request, next: Next) -> Response {
    let sent = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    if sent.is_some_and(|sent| crate::auth::tokens::constant_time_eq(sent, &token)) {
        return metrics_handler().await.into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn metrics_endpoint_returns_200_with_prometheus_body() {
        // Ensure the recorder is installed
        init_prometheus();

        // Record a test counter so there is at least one metric
        metrics::counter!("litegen_test_counter_total").increment(1);

        let app = axum::Router::new()
            .route("/metrics", axum::routing::get(metrics_handler));

        let req = Request::builder()
            .method("GET")
            .uri("/metrics")
            .body(Body::empty())
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();

        // Prometheus text format always has lines like "# TYPE ..." or "# HELP ..."
        assert!(
            body.contains("# TYPE") || body.contains("# HELP") || body.contains("litegen_test_counter_total"),
            "expected Prometheus format markers in body, got: {:?}",
            &body[..body.len().min(200)]
        );
    }
}
