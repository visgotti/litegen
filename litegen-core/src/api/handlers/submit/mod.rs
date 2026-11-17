use super::*;
mod refs;
pub use refs::*;
mod record;
pub(crate) use record::*;
mod quota;
pub(crate) use quota::*;

/// A 400 `validation_error` whose `code` says which rule refused it.
pub(super) fn validation_rejection_with_code(code: &str, message: &str, model: &str) -> axum::response::Response {
    use axum::response::IntoResponse;
    let body = serde_json::json!({
        "error": {
            "type": "validation_error",
            "message": message,
            "code": code,
            "model": model,
        }
    });
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

pub(super) fn validation_rejection_response(message: &str, code: u16, model: &str) -> axum::response::Response {
    use axum::response::IntoResponse;
    let body = serde_json::json!({
        "error": {
            "type": "validation_error",
            "message": message,
            "code": "validation_error",
            "model": model,
        }
    });
    (StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST), Json(body)).into_response()
}

/// 400 `option_needs_keeping`: a request that keeps nothing (`keep_outputs:
/// false`) set an output option litegen applies to the file it keeps, so it
/// could not apply. `param` names the option; every opt-in output option
/// refuses this way (the mesh-gaps overview, "Options users choose").
pub(crate) fn option_needs_keeping(param: &str, what: &str, model: &str) -> axum::response::Response {
    let message = format!(
        "{param} needs a kept output: litegen {what} from the file it keeps, and this request keeps nothing (keep_outputs: false)"
    );
    param_rejection("option_needs_keeping", param, &message, model)
}

/// A 400 whose `code` names `param`: the body every request-option refusal
/// of a 3D generation has (`option_needs_keeping`, and `param_invalid` for a
/// value litegen does not take).
pub(super) fn param_rejection(code: &str, param: &str, message: &str, model: &str) -> axum::response::Response {
    let body = crate::api::middleware::validator::err_body(code, message, Some(param), model);
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

/// 400 `invalid_keep_outputs_header`: an `X-Litegen-Keep-Outputs` other than `false`.
pub(crate) fn keep_header_rejection(message: &str) -> axum::response::Response {
    let body = serde_json::json!({ "error": {
        "message": message,
        "type": "invalid_request_error",
        "code": "invalid_keep_outputs_header",
    }});
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

/// What a request will be charged: its price with the markup in effect (3D
/// doc §3G) — what its quote says, its reservation and limits hold, and the
/// router's charge takes.
pub(super) fn charged_price(state: &AppState, price: f64) -> f64 {
    crate::providers::apply_markup(price, state.router.cost_markup_percent()).1
}

/// The error answer for a router call that failed (a generation, a quote, a
/// status poll), marked as having reached a vendor when it did — which is
/// what an `Idempotency-Key` records and replays. A vendor timeout names the vendor's job, when it had
/// accepted one, and is never re-sent.
pub(super) fn generation_error_response(e: &crate::proxy::router::ProxyError) -> axum::response::Response {
    let status = StatusCode::from_u16(e.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    use crate::proxy::router::ProxyError;
    // A vendor's own answer reaches the caller (PixelGenie L15): its status,
    // code and message, and whether the same request may work later.
    let vendor_body = |kind: &str, vendor: &crate::proxy::router::VendorError, vendor_job_id: &Option<String>| {
        serde_json::json!({
            "error": {
                "message": e.to_string(),
                "type": kind,
                "code": kind,
                "retryable": e.retryable(),
                "provider_error": vendor,
                "vendor_job_id": vendor_job_id,
            }
        })
    };
    let body = match e {
        ProxyError::VendorTimeout { vendor_job_id, .. } => serde_json::json!({
            "error": {
                "message": e.to_string(),
                "type": "vendor_timeout",
                "code": "vendor_timeout",
                "retryable": e.retryable(),
                "vendor_job_id": vendor_job_id,
            }
        }),
        ProxyError::VendorRejected { vendor, vendor_job_id, .. } => vendor_body("vendor_rejected", vendor, vendor_job_id),
        ProxyError::VendorFailed { vendor, vendor_job_id, .. } => vendor_body("vendor_error", vendor, vendor_job_id),
        // One condition, one answer, wherever it is noticed (E8), with the
        // adapter's advice when it gave one (E9).
        ProxyError::ProviderNotConfigured { provider, detail } => return provider_not_configured_with(provider, detail.as_deref()),
        // The adapter refused the request before calling its vendor (E9): a
        // validation error the caller can fix, and no vendor attempt.
        ProxyError::Refused { model, message, .. } => {
            let mut body = crate::api::middleware::validator::err_body("request_unsupported", message, None, model);
            body["error"]["retryable"] = false.into();
            body
        }
        // A panic's text stays in the log (SEC-DBERR).
        ProxyError::Internal(_) => return internal_error_response("the router failed", e),
        // Every deployment of a route is cooling down (handlers review #5):
        // retry when the first one is back, which `Retry-After` says.
        ProxyError::CoolingDown { .. } => serde_json::json!({
            "error": {
                "message": e.to_string(),
                "type": "service_unavailable",
                "code": "circuit_open",
                "retryable": e.retryable(),
            }
        }),
        // Any other router error says whether the same request may work
        // later, the generic 502 of a passed-over route included (handlers
        // review #12).
        _ => {
            let mut body = error_response(&e.to_string(), status.as_u16());
            body["error"]["retryable"] = e.retryable().into();
            body
        }
    };
    let mut resp = (status, Json(body)).into_response();
    if let Some(secs) = e.retry_after_secs() {
        resp.headers_mut().insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from(secs));
    }
    if e.reached_vendor() {
        resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
    }
    resp
}

/// 400 body for a model whose provider has neither a per-app BYO credential nor a
/// registered platform default. Distinct from `error_response(400, ..)` because the
/// `type` is `provider_not_configured` (not `invalid_request_error`), matching the
/// documented BYO contract the dashboard/SDK keys off of.
pub(super) fn provider_not_configured_response(provider: &str) -> axum::response::Response {
    provider_not_configured_with(provider, None)
}

/// [`provider_not_configured_response`], with the adapter's own advice
/// (`detail`) when the provider's adapter judged the credential it has
/// unusable, e.g. Kling's "store a Kling API key instead" (E9). A detail that
/// is only the provider's name (most adapters' `NotConfigured("vidu")`) is no
/// advice: the default text, with its dashboard hint, stands.
fn provider_not_configured_with(provider: &str, detail: Option<&str>) -> axum::response::Response {
    let message = match detail.filter(|d| *d != provider) {
        Some(detail) => format!("Provider '{provider}' is not configured for this application: {detail}"),
        None => format!(
            "Provider '{provider}' is not configured for this application. \
             Add a provider credential in the dashboard."
        ),
    };
    let body = serde_json::json!({
        "error": {
            "type": "provider_not_configured",
            "code": "provider_not_configured",
            "message": message,
        }
    });
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

/// Resolve the calling org's stored credential for `provider`, decrypted.
///
/// - `Ok(Some(creds))` — the org has a stored BYO credential (use it per-request).
/// - `Ok(None)` — the org has none (the caller should fall back to the platform
///   default, or surface `provider_not_configured` if there is none).
/// - `Err(response)` — a server-side error (no/invalid secrets key, corrupt or
///   un-decryptable stored credential, DB failure). These are 500s, never 400s:
///   the request was well-formed; the server is misconfigured.
pub(super) async fn resolve_org_provider_credential(
    state: &AppState,
    key_ctx: &Option<KeyContext>,
    provider: &str,
) -> Result<Option<crate::providers::ProviderCredentials>, axum::response::Response> {
    let org_id = match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(o) => o,
        None => return Ok(None),
    };
    let secrets_key = match state.secrets_key {
        Some(k) => k,
        None => return Ok(None),
    };
    match state.db.get_org_provider_credential(org_id, provider).await {
        Ok(Some((ct, nonce))) => {
            let plaintext = crate::auth::secrets::decrypt(&secrets_key, &ct, &nonce).map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(error_response("failed to decrypt provider credential", 500)),
                )
                    .into_response()
            })?;
            let val: serde_json::Value = serde_json::from_slice(&plaintext).map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(error_response("stored provider credential is corrupt", 500)),
                )
                    .into_response()
            })?;
            Ok(Some(crate::providers::ProviderCredentials::from_json(&val)))
        }
        Ok(None) => Ok(None),
        Err(_) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(error_response("provider credential lookup failed", 500)),
        )
            .into_response()),
    }
}

/// The 400 `provider_not_configured` a generation of `schema` answers before
/// anything is reserved when it would reach no vendor for a caller whose org
/// holds `org` (L14, FU-ROUTE): [`Reach::serves`](crate::proxy::router::Reach::serves),
/// the test `GET /v1/models` reports as `is_available`.
pub(super) async fn refuse_unserved(
    state: &AppState,
    schema: &crate::capabilities::ModelSchema,
    org: &crate::proxy::router::OrgCredentials,
) -> Result<(), axum::response::Response> {
    crate::proxy::router::Reach::new(&state.router, |p: &str| org.has(p))
        .serves(schema)
        .await
        .map_err(|e| generation_error_response(&e))
}

/// The calling org's own credentials for every provider a request may reach:
/// the model's provider's (`app_creds`, which the caller resolved with
/// [`resolve_org_provider_credential`]) and, when a model route serves the
/// model, each deployment's provider's, with the same lookup. The router
/// hands each deployment only its own provider's, so an org's key never
/// reaches another vendor (BYO-ROUTE, code review 2026-11-11).
pub(super) async fn org_credentials_for(
    state: &AppState,
    key_ctx: &Option<KeyContext>,
    schema: &crate::capabilities::ModelSchema,
    app_creds: Option<crate::providers::ProviderCredentials>,
) -> Result<crate::proxy::router::OrgCredentials, axum::response::Response> {
    let mut creds = crate::proxy::router::OrgCredentials::of(&schema.provider, app_creds);
    for provider in state.router.route_providers(&schema.id) {
        if provider == schema.provider {
            continue;
        }
        if let Some(c) = resolve_org_provider_credential(state, key_ctx, &provider).await? {
            creds.insert(&provider, c);
        }
    }
    Ok(creds)
}

#[cfg(test)]
mod error_response_tests {
    use super::*;
    use crate::proxy::router::ProxyError;

    async fn status_and_body(resp: axum::response::Response) -> (StatusCode, serde_json::Value) {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// E8: one condition, one answer. A provider the router finds unusable
    /// (removed mid-request, or a BYO credential no adapter can be built
    /// from) answers as the handler's own check does: the documented 400
    /// `provider_not_configured`, not a 424 with another message.
    #[tokio::test]
    async fn a_provider_the_router_cannot_find_answers_as_the_handler_does() {
        let (status, routed) = status_and_body(generation_error_response(&ProxyError::not_configured("vidu"))).await;
        let (_, handled) = status_and_body(provider_not_configured_response("vidu")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{routed}");
        assert_eq!(routed, handled);
    }

    /// E9: an adapter's advice on a credential it can't use reaches the
    /// caller, under the provider's name.
    #[tokio::test]
    async fn an_adapters_credential_advice_reaches_the_caller() {
        let advice = "kling: this credential is an access/secret key pair, which works only on Kling's legacy API; store a Kling API key instead";
        let e = ProxyError::ProviderNotConfigured { provider: "kling".into(), detail: Some(advice.into()) };
        let (status, body) = status_and_body(generation_error_response(&e)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "provider_not_configured", "{body}");
        let message = body["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("'kling'") && message.contains("store a Kling API key instead"), "{message}");
    }

    /// Handlers review #5: a route whose every breaker is open answers 503
    /// `circuit_open`, retryable, with `Retry-After` saying when the first
    /// deployment is back; nothing reached a vendor, so no key is spent.
    #[tokio::test]
    async fn a_route_cooling_down_answers_503_with_retry_after() {
        let e = ProxyError::CoolingDown { model: "m".into(), retry_after_secs: 7, skipped: "fal: circuit open".into() };
        let resp = generation_error_response(&e);
        let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
        let attempted = resp.extensions().get::<crate::api::middleware::idempotency::VendorAttempted>().is_some();
        let (status, body) = status_and_body(resp).await;
        assert_eq!((status, retry_after.as_deref(), attempted), (StatusCode::SERVICE_UNAVAILABLE, Some("7"), false), "{body}");
        assert_eq!((body["error"]["code"].as_str(), body["error"]["retryable"].as_bool()), (Some("circuit_open"), Some(true)), "{body}");
    }

    /// Handlers review #12: the generic 502 (a route whose deployments were
    /// skipped, or refused after a skip) says it is retryable, as
    /// `docs/gateway-settings.md` does.
    #[tokio::test]
    async fn the_generic_502_says_it_is_retryable() {
        let e = ProxyError::AllDeploymentsFailed { model: "m".into(), last_error: Some("fal: circuit open; replicate: not configured".into()) };
        let (status, body) = status_and_body(generation_error_response(&e)).await;
        assert_eq!((status, body["error"]["retryable"].as_bool()), (StatusCode::BAD_GATEWAY, Some(true)), "{body}");
    }

    /// Handlers review #6: most adapters' "advice" is only their provider's
    /// name (`NotConfigured("vidu")`). That is no advice: the answer is the
    /// default one, with the dashboard hint. It read "Provider 'vidu' is not
    /// configured for this application: vidu".
    #[tokio::test]
    async fn advice_that_only_names_the_provider_gives_the_default_answer() {
        let e = ProxyError::ProviderNotConfigured { provider: "vidu".into(), detail: Some("vidu".into()) };
        let (status, routed) = status_and_body(generation_error_response(&e)).await;
        let (_, default) = status_and_body(provider_not_configured_response("vidu")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{routed}");
        assert_eq!(routed, default);
    }

    /// SEC-DBERR: the router's internal errors carry a panic's text; it
    /// stays in the log.
    #[tokio::test]
    async fn an_internal_router_error_names_no_detail() {
        let e = ProxyError::Internal("mask normalisation stopped: task 7 panicked at src/proxy/x.rs:12".into());
        let (status, body) = status_and_body(generation_error_response(&e)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert_eq!(body["error"]["message"], "internal server error", "{body}");
    }
}
