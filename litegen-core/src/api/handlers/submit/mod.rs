use super::*;
use crate::api::errors::{error, error_with};
use crate::config::Mode;
use crate::management::stored_keys;
mod refs;
pub use refs::*;
mod record;
pub(crate) use record::*;
mod sources;
pub(crate) use sources::*;

/// A 400 `validation_error` whose `code` says which rule refused it.
pub(super) fn validation_rejection_with_code(code: &str, message: &str, model: &str) -> axum::response::Response {
    (StatusCode::BAD_REQUEST, Json(crate::api::middleware::validator::err_body(code, message, None, model))).into_response()
}

/// 400 `option_needs_keeping`: a request that keeps nothing (`keep_outputs:
/// false`) set an output option litegen applies to the file it keeps, so it
/// could not apply. `param` names the option; every opt-in output option
/// refuses this way (the mesh-gaps overview, "Options users choose").
pub(crate) fn option_needs_keeping(param: &str, what: &str, model: &str) -> axum::response::Response {
    let message = format!("{param} needs a kept output: litegen {what} from the file it keeps, and this request keeps nothing (keep_outputs: false)");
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
    error(StatusCode::BAD_REQUEST, "invalid_keep_outputs_header", message)
}

/// What a request will be charged: its price with the markup in effect (3D
/// doc §3G) — what its quote says, its reservation and limits hold, and the
/// router's charge takes.
pub(super) fn charged_price(state: &AppState, price: f64) -> f64 {
    crate::providers::apply_markup(price, state.router.cost_markup_percent()).1
}

/// Whether a request costs anything, which is all that a budget already spent
/// needs to know (`management::enforce::admit`). `price` is what it comes to
/// so far: one that follows the source clip, not read yet, counts as
/// something.
pub(super) fn costs_something(schema: &crate::capabilities::ModelSchema, price: f64) -> bool {
    price > 0.0 || crate::capabilities::pricing::priced_by_source(schema)
}

/// The error answer for a router call that failed (a generation, a quote, a
/// status poll): what went wrong, whether the same request may be sent again
/// (`retryable`), and for a vendor's failure what it said and the job it had
/// accepted. A failed generation's names its row in the request log
/// (`generation_id`). Marked where it is the last word on the request, which is
/// what an `Idempotency-Key` records and replays.
pub(super) fn generation_error_response(mode: Mode, e: &crate::proxy::router::ProxyError, generation_id: Option<&str>) -> axum::response::Response {
    use crate::proxy::router::ProxyError;
    let mut fields = serde_json::json!({ "retryable": e.retryable() });
    if let Some(id) = generation_id {
        fields["generation_id"] = id.into();
    }
    match e {
        // One condition, one answer, wherever it is noticed (E8), with the
        // adapter's advice when it gave one (E9).
        ProxyError::ProviderNotConfigured { provider, detail } => return provider_not_configured_response(mode, provider, detail.as_deref(), generation_id),
        // A panic's text stays in the log (SEC-DBERR), which has a failed generation's already.
        ProxyError::Internal(_) if generation_id.is_none() => error!(error = %e, "the router failed"),
        // The adapter refused the request before calling its vendor (E9): an
        // error the caller can fix, told as the validator tells its own.
        ProxyError::Refused { model, .. } => {
            fields["type"] = "validation_error".into();
            fields["param"] = serde_json::Value::Null;
            fields["model"] = model.as_str().into();
        }
        // A vendor's own answer reaches the caller (PixelGenie L15): its
        // status, code and message.
        ProxyError::VendorRejected { vendor, vendor_job_id, .. } | ProxyError::VendorFailed { vendor, vendor_job_id, .. } => {
            fields["type"] = e.code().into();
            fields["provider_error"] = serde_json::json!(vendor);
            fields["vendor_job_id"] = serde_json::json!(vendor_job_id);
        }
        // As every other answer that a hook's failure is.
        ProxyError::CoolingDown { why: crate::proxy::router::LeftAlone::HookFailed, .. } => fields["type"] = "hook_error".into(),
        // Never sent again: the vendor may still run the job it accepted.
        ProxyError::VendorTimeout { vendor_job_id, .. } => fields["vendor_job_id"] = serde_json::json!(vendor_job_id),
        _ => {}
    }
    let status = StatusCode::from_u16(e.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut resp = error_with(status, e.code(), &e.logged_message(), fields);
    if let Some(secs) = e.retry_after_secs() {
        resp.headers_mut().insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from(secs));
    }
    if e.is_the_last_word() {
        resp.extensions_mut().insert(crate::api::middleware::idempotency::VendorAttempted);
    }
    resp
}

/// What gets a provider that has no key going, for whoever is told: the variables
/// are the operator's, who in a hosted deployment is somebody else.
fn how_to_set_up(provider: &str, mode: Mode) -> String {
    if provider == "mock" {
        return match mode {
            Mode::Hosted => "the mock models are off".to_string(),
            Mode::SingleTenant => "the mock models are off: turn them on in the dashboard, under Gateway, Providers, or start litegen with LITEGEN__PROVIDERS__MOCK__API_KEY= (it may be empty)".to_string(),
        };
    }
    let how = match mode {
        Mode::Hosted => "add your own in the dashboard, under Providers".to_string(),
        Mode::SingleTenant => format!(
            "add one in the dashboard, under Providers, or set {} and start litegen again",
            crate::util::words::listed(crate::config::key_variables(provider), "and")
        ),
    };
    format!("no key for '{provider}' is set up: {how}")
}

/// The 400 body for a model whose provider can't be called for this caller:
/// there is neither an org key nor a gateway one, or `detail` says what else is
/// wrong, such as the adapter's advice on a credential it can't use (Kling's
/// "store a Kling API key instead") or that the operator turned the provider
/// off. A detail that is only the provider's name (most adapters'
/// `NotConfigured("vidu")`) is none: the default text ([`how_to_set_up`])
/// stands.
///
/// Its `type` is its own, by which clients that bring their vendor keys know
/// it.
fn provider_not_configured_response(mode: Mode, provider: &str, detail: Option<&str>, generation_id: Option<&str>) -> axum::response::Response {
    let message = match detail.filter(|d| *d != provider) {
        Some(detail) => format!("Provider '{provider}' is not configured for this application: {detail}"),
        None => how_to_set_up(provider, mode),
    };
    let mut fields = serde_json::json!({ "type": "provider_not_configured", "retryable": false });
    if let Some(id) = generation_id {
        fields["generation_id"] = id.into();
    }
    error_with(StatusCode::BAD_REQUEST, "provider_not_configured", &message, fields)
}

/// Resolve the calling org's stored credential for `provider`, decrypted.
///
/// - `Ok(Some(creds))` — the org has a stored BYO credential (use it per-request).
/// - `Ok(None)` — the org has none (the caller should fall back to the platform
///   default, or surface `provider_not_configured` if there is none).
/// - `Err(response)` — it has one that can't be used: litegen has no secrets
///   key, or another than it was stored with, or it can't be read or looked up.
///   These are 500s, never 400s: the request was well-formed; the server is
///   misconfigured. And never `Ok(None)`: what is asked for on that key is the
///   org's to pay, not the gateway's.
pub(super) async fn resolve_org_provider_credential(
    state: &AppState,
    key_ctx: &Option<KeyContext>,
    provider: &str,
) -> Result<Option<crate::providers::ProviderCredentials>, axum::response::Response> {
    match key_ctx.as_ref().and_then(|c| c.org_id.as_deref()) {
        Some(org_id) => own_credential_of(state, org_id, provider).await,
        None => Ok(None),
    }
}

/// The credential that `org_id` has stored for `provider`, as [`resolve_org_provider_credential`] answers it.
pub(in crate::api::handlers) async fn own_credential_of(
    state: &AppState,
    org_id: &str,
    provider: &str,
) -> Result<Option<crate::providers::ProviderCredentials>, axum::response::Response> {
    match state.db.get_org_provider_credential(org_id, provider).await {
        Ok(Some((ciphertext, nonce))) => stored_keys::open(state.secrets_key, &ciphertext, &nonce).map(Some).map_err(|unopened| {
            tracing::error!(org_id, provider, error = %unopened.cause, "an organization's own vendor key can't be used: {}", unopened.said);
            error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", unopened.said)
        }),
        Ok(None) => Ok(None),
        // No vendor has been asked for anything yet.
        Err(e) => Err(crate::api::errors::not_looked_up(&e)),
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
    crate::proxy::router::Reach::new(&state.router, &state.registry, org).serves(schema).await.map_err(|e| generation_error_response(state.mode, &e, None))
}

/// What a generation that failed with `e` counts for, at its `price`. It isn't
/// charged. But where nobody says that its vendor, the `asked` provider, made
/// nothing, that may bill it to the gateway, on whose key it was asked, and it
/// counts against what the gateway's operator lets the org use.
pub(super) fn charge_of_failure(
    e: &crate::proxy::router::ProxyError,
    org: &crate::proxy::router::OrgCredentials,
    asked: &str,
    price: f64,
) -> crate::management::enforce::Charge {
    use crate::management::enforce::Charge;
    use crate::providers::Made;
    match e.made() {
        Made::Maybe => Charge::of(price, !org.has(asked)).undelivered(),
        Made::Nothing => Charge::NOTHING,
    }
}

/// The calling org's own credentials for every provider a request may go to,
/// each looked up with [`resolve_org_provider_credential`]: its model's own
/// (`own`), and those of `plan`'s deployments. The router hands each deployment
/// only its own provider's, so an org's key never reaches another vendor
/// (BYO-ROUTE, code review 2026-11-11).
pub(super) async fn org_credentials_for<R>(
    state: &AppState,
    key_ctx: &Option<KeyContext>,
    own: &str,
    plan: &crate::proxy::router::Plan<R>,
) -> Result<crate::proxy::router::OrgCredentials, axum::response::Response> {
    let mut creds = crate::proxy::router::OrgCredentials::default();
    let providers: std::collections::BTreeSet<&str> = plan.deployments.iter().map(|d| d.provider.as_str()).chain([own]).collect();
    for provider in providers {
        if let Some(c) = resolve_org_provider_credential(state, key_ctx, provider).await? {
            creds.insert(provider, c);
        }
    }
    Ok(whose(state, key_ctx, creds))
}

/// [`org_credentials_for`] a request that goes to `provider` alone, by no route.
pub(super) async fn org_credentials_at(
    state: &AppState,
    key_ctx: &Option<KeyContext>,
    provider: &str,
) -> Result<crate::proxy::router::OrgCredentials, axum::response::Response> {
    let own = resolve_org_provider_credential(state, key_ctx, provider).await?;
    Ok(whose(state, key_ctx, crate::proxy::router::OrgCredentials::of(provider, own)))
}

/// `creds`, which know whether the caller's organization is its operator's.
fn whose(state: &AppState, key_ctx: &Option<KeyContext>, creds: crate::proxy::router::OrgCredentials) -> crate::proxy::router::OrgCredentials {
    creds.of_the_operator(stored_keys::are_the_operators(state.mode, key_ctx.as_ref().and_then(|c| c.org_id.as_deref())))
}

/// The keys a quote of `plan` for `schema` goes by, of the caller whose org
/// holds `org`: those its generation would be sent on now. Where the org has a
/// key of its own for some of the deployments, and what the gateway's operator
/// lets it use doesn't cover the others, that is its own alone. Where it has
/// none, the price is a fair question all the same.
pub(super) async fn keys_to_quote<R>(
    state: &AppState,
    key_ctx: Option<&KeyContext>,
    plan: &mut crate::proxy::router::Plan<R>,
    schema: &crate::capabilities::ModelSchema,
    org: crate::proxy::router::OrgCredentials,
) -> Result<crate::proxy::router::OrgCredentials, axum::response::Response> {
    if state.router.keys_over(plan, schema, &org).await != crate::proxy::router::Keys::Either {
        return Ok(org);
    }
    match crate::management::enforce::covers(state, key_ctx, charged_price(state, plan.dearest().on_the_gateways)).await {
        Ok(true) => Ok(org),
        Ok(false) => Ok(state.router.own_keys_alone(plan, schema, org).await),
        Err(e) => Err(internal_error_response("limits lookup failed", &e)),
    }
}

#[cfg(test)]
mod error_response_tests {
    use super::*;
    use crate::proxy::router::{LeftAlone, ProxyError};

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
        let (status, routed) = status_and_body(generation_error_response(Mode::SingleTenant, &ProxyError::not_configured("vidu"), None)).await;
        let (_, handled) = status_and_body(provider_not_configured_response(Mode::SingleTenant, "vidu", None, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{routed}");
        assert_eq!(routed, handled);
    }

    /// E9: an adapter's advice on a credential it can't use reaches the
    /// caller, under the provider's name.
    #[tokio::test]
    async fn an_adapters_credential_advice_reaches_the_caller() {
        let advice = "kling: this credential is an access/secret key pair, which works only on Kling's legacy API; store a Kling API key instead";
        let e = ProxyError::ProviderNotConfigured { provider: "kling".into(), detail: Some(advice.into()) };
        let (status, body) = status_and_body(generation_error_response(Mode::SingleTenant, &e, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], "provider_not_configured", "{body}");
        let message = body["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("'kling'") && message.contains("store a Kling API key instead"), "{message}");
    }

    /// Handlers review #5: a request whose every vendor is being left alone
    /// answers 503, retryable, with `Retry-After` saying when the first may be
    /// asked again; nothing reached a vendor, so no key is spent.
    #[tokio::test]
    async fn a_request_whose_vendors_are_left_alone_answers_503_with_retry_after() {
        for (why, code) in [
            (LeftAlone::Failing, "circuit_open"),
            (LeftAlone::AtTheirLimits, "route_rate_limited"),
            (LeftAlone::Uncounted, "rate_limit_unverifiable"),
            (LeftAlone::NoRoom, "server_at_capacity"),
            (LeftAlone::Unreadable, "source_unavailable"),
            (LeftAlone::HookFailed, "hook_failed"),
        ] {
            let e = ProxyError::CoolingDown { model: "m".into(), retry_after_secs: 7, skipped: "fal: circuit open".into(), why };
            let resp = generation_error_response(Mode::SingleTenant, &e, None);
            let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
            let attempted = resp.extensions().get::<crate::api::middleware::idempotency::VendorAttempted>().is_some();
            let (status, body) = status_and_body(resp).await;
            assert_eq!((status, retry_after.as_deref(), attempted), (StatusCode::SERVICE_UNAVAILABLE, Some("7"), false), "{body}");
            assert_eq!((body["error"]["code"].as_str(), body["error"]["retryable"].as_bool()), (Some(code), Some(true)), "{body}");
            // Clients know a hook's answer by its type, wherever it comes from.
            assert_eq!(body["error"]["type"] == "hook_error", why == LeftAlone::HookFailed, "{body}");
        }
    }

    /// Handlers review #12: the generic 502 (a route whose deployments were
    /// skipped, or refused after a skip) says it is retryable, as
    /// `docs/gateway-settings.md` does.
    #[tokio::test]
    async fn the_generic_502_says_it_is_retryable() {
        let e = ProxyError::AllDeploymentsFailed { model: "m".into(), last_error: Some("fal: circuit open; replicate: not configured".into()) };
        let (status, body) = status_and_body(generation_error_response(Mode::SingleTenant, &e, None)).await;
        assert_eq!((status, body["error"]["retryable"].as_bool()), (StatusCode::BAD_GATEWAY, Some(true)), "{body}");
    }

    /// Handlers review #6: most adapters' "advice" is only their provider's
    /// name (`NotConfigured("vidu")`). That is no advice: the answer is the
    /// default one, with the dashboard hint. It read "Provider 'vidu' is not
    /// configured for this application: vidu".
    #[tokio::test]
    async fn advice_that_only_names_the_provider_gives_the_default_answer() {
        let e = ProxyError::ProviderNotConfigured { provider: "vidu".into(), detail: Some("vidu".into()) };
        let (status, routed) = status_and_body(generation_error_response(Mode::SingleTenant, &e, None)).await;
        let (_, default) = status_and_body(provider_not_configured_response(Mode::SingleTenant, "vidu", None, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{routed}");
        assert_eq!(routed, default);
    }

    /// Whoever runs litegen reads how to set the provider up; a customer of a hosted one, what they can do themselves.
    #[test]
    fn a_provider_that_is_not_set_up_is_told_how_to_be() {
        use crate::config::Mode::{Hosted, SingleTenant};
        for (provider, mode, says) in [
            ("openai", SingleTenant, "no key for 'openai' is set up: add one in the dashboard, under Providers, or set OPENAI_API_KEY and start litegen again"),
            ("openai", Hosted, "no key for 'openai' is set up: add your own in the dashboard, under Providers"),
            ("mock", SingleTenant, "the mock models are off: turn them on in the dashboard, under Gateway, Providers, or start litegen with LITEGEN__PROVIDERS__MOCK__API_KEY= (it may be empty)"),
            ("mock", Hosted, "the mock models are off"),
            // One that needs two.
            ("bedrock", SingleTenant, "no key for 'bedrock' is set up: add one in the dashboard, under Providers, or set BEDROCK_ACCESS_KEY_ID and BEDROCK_SECRET_ACCESS_KEY and start litegen again"),
            // The newest of its names, not the pair that its API no longer takes.
            ("kling", SingleTenant, "no key for 'kling' is set up: add one in the dashboard, under Providers, or set KLING_API_KEY and start litegen again"),
            ("bytedance", SingleTenant, "no key for 'bytedance' is set up: add one in the dashboard, under Providers, or set ARK_API_KEY and start litegen again"),
        ] {
            assert_eq!(how_to_set_up(provider, mode), says, "{provider} {mode:?}");
        }
    }

    /// SEC-DBERR: the router's internal errors carry a panic's text; it
    /// stays in the log.
    #[tokio::test]
    async fn an_internal_router_error_names_no_detail() {
        let e = ProxyError::Internal("mask normalisation stopped: task 7 panicked at src/proxy/x.rs:12".into());
        let (status, body) = status_and_body(generation_error_response(Mode::SingleTenant, &e, None)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert_eq!(body["error"]["message"], "internal server error", "{body}");
    }
}
