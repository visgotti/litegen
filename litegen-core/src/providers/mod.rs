use crate::capabilities::ModelSchema;
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;

pub mod auth;
mod failure;
pub mod image;
pub mod key_check;
mod key_pool;
mod key_trouble;
pub mod model3d;
pub(crate) mod vendor_api;
pub(crate) mod vendor_call;
pub mod video;

pub use auth::{AuthSpec, ProviderCredentials};
pub use failure::{Failure, Made};
pub use key_check::{KeyCheck, KeyVerdict};
pub(crate) use key_pool::weighted_turn;
pub use key_pool::{key_hint, parse_api_keys, ApiKeyPool, CredentialPool, JobKey, KeyPool, PoolEntry, PoolKey, Shunned};
pub use key_trouble::KeyTrouble;

// ─── W3C Trace Context Propagation ──────────────────────────────────────────

/// Inject W3C `traceparent` / `tracestate` headers from the current span into
/// a `reqwest::RequestBuilder`.  If there is no active span the builder is
/// returned unchanged.
///
/// In production, picks up the tracing span's OTel context via the
/// `tracing-opentelemetry` bridge.  Falls back to the raw OTel thread-local
/// context (used in tests that attach a context directly).
pub fn inject_trace_headers(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    // Resolve the active OTel context: first check the tracing span (for
    // in-flight request spans created by TraceLayer), then fall back to the
    // raw OTel thread-local (for tests and standalone callers).
    let ctx = {
        use tracing_opentelemetry::OpenTelemetrySpanExt;
        use opentelemetry::trace::TraceContextExt;
        let via_tracing = tracing::Span::current().context();
        if via_tracing.span().span_context().is_valid() {
            via_tracing
        } else {
            opentelemetry::Context::current()
        }
    };

    // Propagate into a plain HashMap, then attach each header.
    let mut carrier: HashMap<String, String> = HashMap::new();
    opentelemetry::global::get_text_map_propagator(|propagator| {
        propagator.inject_context(&ctx, &mut carrier);
    });

    let mut builder = req;
    for (k, v) in carrier {
        builder = builder.header(k, v);
    }
    builder
}

#[cfg(test)]
mod error_class_tests {
    use super::ProviderError;

    fn failed(status: Option<u16>, retryable: bool) -> ProviderError {
        ProviderError::RequestFailed { message: "x".into(), status_code: status, provider_error: None, retryable }
    }

    fn refusals() -> Vec<ProviderError> {
        vec![
            ProviderError::InvalidRequest("x".into()),
            ProviderError::ModelNotSupported { model: "m".into(), provider: "p".into() },
            ProviderError::PricingUnavailable { provider: "p".into(), model: "m".into(), reason: "r".into() },
            ProviderError::NotConfigured("p".into()),
        ]
    }

    /// E9: an adapter's verdict before any call is told apart from anything
    /// the vendor answered.
    #[test]
    fn a_refusal_before_any_call_is_told_apart_from_a_vendors_answer() {
        for e in refusals() {
            assert!(e.before_any_call(), "{e}");
        }
        let rate_limited = ProviderError::RateLimited { provider: "p".into(), retry_after_ms: 1, message: "m".into(), provider_error: None };
        for e in [failed(Some(400), false), failed(Some(500), true), failed(None, true), ProviderError::Timeout { timeout_ms: 1 }, rate_limited] {
            assert!(!e.before_any_call(), "{e}");
        }
    }

    /// A call whose answer was lost is final, and counts against an unwell
    /// vendor, whoever's key it was on.
    #[test]
    fn a_lost_answer_is_final_and_counts_against_an_unwell_vendor() {
        let lost = |unwell| ProviderError::Lost { message: "x".into(), provider_error: None, unwell };
        for (e, counts) in [(lost(true), true), (lost(false), false)] {
            assert!(!e.is_retryable() && !e.before_any_call(), "{e:?}");
            assert_eq!(e.says_the_deployment_is_unhealthy(), counts, "{e:?}");
        }
    }

    /// E9: what counts toward a deployment's circuit breaker: the deployment
    /// being unwell. Never the caller's own request being refused, nor the key
    /// it went out on, the gateway's or a tenant's: that counts, if it does, by
    /// what `KeyTrouble` reads.
    #[test]
    fn only_an_unwell_deployment_counts_toward_its_breaker() {
        for e in [failed(Some(500), true), failed(Some(503), true), failed(Some(408), true), failed(None, true), ProviderError::Timeout { timeout_ms: 1 }] {
            assert!(e.says_the_deployment_is_unhealthy(), "{e}");
        }
        let mut others: Vec<ProviderError> = [400, 401, 402, 403, 404, 422, 429].into_iter().map(|status| failed(Some(status), status == 429)).collect();
        others.push(ProviderError::RateLimited { provider: "p".into(), retry_after_ms: 1, message: "m".into(), provider_error: None });
        others.push(failed(None, false));
        others.extend(refusals());
        for e in others {
            assert!(!e.says_the_deployment_is_unhealthy(), "{e}");
        }
    }
}

#[cfg(test)]
mod trace_tests {
    use super::inject_trace_headers;

    /// Helper: parse headers from a built request without sending.
    fn get_header(req: reqwest::Request, name: &str) -> Option<String> {
        req.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
    }

    /// When a W3C propagator is installed and an OTel span context is active,
    /// `inject_trace_headers` adds a `traceparent` header.
    #[test]
    fn injects_traceparent_when_span_active() {
        use opentelemetry::trace::{TraceFlags, TraceId, SpanId, SpanContext, TraceContextExt};

        // Install a W3C propagator.
        opentelemetry::global::set_text_map_propagator(
            opentelemetry_sdk::propagation::TraceContextPropagator::new(),
        );

        // Build a fake, sampled span context with known trace/span IDs.
        let trace_id = TraceId::from_bytes([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        let span_id  = SpanId::from_bytes([1, 2, 3, 4, 5, 6, 7, 8]);
        let span_ctx = SpanContext::new(
            trace_id,
            span_id,
            TraceFlags::SAMPLED,
            false,
            Default::default(),
        );

        // Wrap in an OTel Context and attach it as the current context.
        let cx = opentelemetry::Context::current().with_remote_span_context(span_ctx);
        let _guard = cx.attach();

        let client = reqwest::Client::new();
        let builder = client.get("http://example.com");
        let builder = inject_trace_headers(builder);
        let built = builder.build().expect("build request");

        // The traceparent header must be present when there is an active span.
        let tp = get_header(built, "traceparent");
        assert!(
            tp.is_some(),
            "expected traceparent header to be present, headers were empty"
        );
        let tp_val = tp.unwrap();
        // W3C traceparent format: 00-<trace-id>-<span-id>-<flags>
        assert!(
            tp_val.starts_with("00-"),
            "traceparent should start with '00-', got: {tp_val}"
        );
    }

    /// When no span is active the builder is returned unchanged (no header injected).
    #[test]
    fn no_header_when_no_active_span() {
        opentelemetry::global::set_text_map_propagator(
            opentelemetry_sdk::propagation::TraceContextPropagator::new(),
        );

        let client = reqwest::Client::new();
        let builder = client.get("http://example.com");
        let builder = inject_trace_headers(builder);
        let built = builder.build().expect("build request");

        // Without an active span the carrier should be empty — no traceparent.
        let tp = get_header(built, "traceparent");
        assert!(
            tp.is_none(),
            "expected no traceparent without active span, got: {:?}",
            tp
        );
    }
}

// ─── Provider Trait ─────────────────────────────────────────────────────────

/// Result from a successful generation.
#[derive(Debug, Clone)]
pub struct GenerationOutput {
    /// Raw image/video bytes.
    pub data: Vec<u8>,
    /// MIME content type (e.g. "image/png", "video/mp4").
    pub content_type: String,
    /// Provider-specific metadata (revised_prompt, model version, etc.). A
    /// multiview image carries its `view` and `yaw_deg` here.
    pub metadata: HashMap<String, serde_json::Value>,
    /// The call's other images, in order, when one call makes several (a
    /// multiview model's views). Each is returned as its own result.
    pub more: Vec<GenerationOutput>,
}

impl GenerationOutput {
    /// An image's content type. The bytes say what they are; an adapter's
    /// label can be wrong (L9).
    pub fn image_type(&self) -> String {
        crate::util::content::image_content_type(&self.data).map_or_else(|| self.content_type.clone(), str::to_string)
    }
}

/// Configuration passed to a provider instance.
#[derive(Debug, Clone, Default)]
pub struct ProviderInstanceConfig {
    /// Primary API key.
    pub api_key: String,
    /// Additional API keys with weights.
    pub api_keys: Vec<crate::types::ApiKeyEntry>,
    /// Base URL override.
    pub api_base: Option<String>,
    /// Model mapping: internal ID → provider's model ID.
    pub model_mapping: HashMap<String, String>,
    /// Extra headers.
    pub extra_headers: HashMap<String, String>,
    /// Provider-specific options.
    pub options: Option<serde_json::Value>,
    /// Resolved auth credentials (api_key/keys mirrored here, plus key_id/
    /// key_secret/region for signing schemes). Built by `build_instance_config`.
    pub credentials: ProviderCredentials,
}

/// The settings an operator may name among a provider's `options` as well as
/// beside its key: Bedrock's output bucket. They are of the operator's own
/// vendor account, so no use to another account's key.
const SETTINGS_AMONG_OPTIONS: [&str; 1] = ["s3_output_uri"];

/// The settings that only say which of the vendor's hosts to call, which the
/// operator's `api_base` says in their place: an Alibaba key's workspace.
const SETTINGS_NAMING_A_HOST: [&str; 1] = ["workspace_id"];

impl ProviderInstanceConfig {
    /// What is set of `name`, one of the settings a provider lists beside its
    /// key (`GET /v1/providers`, `settings`). Nothing but blanks is nothing.
    pub fn setting(&self, name: &str) -> Option<&str> {
        let beside_the_key = match name {
            "region" => self.credentials.region.as_deref(),
            _ => self.credentials.extra.get(name).map(String::as_str),
        };
        let options = self.options.as_ref().filter(|_| SETTINGS_AMONG_OPTIONS.contains(&name));
        let among_options = options.and_then(|o| o.get(name)).and_then(serde_json::Value::as_str);
        [beside_the_key, among_options].into_iter().flatten().map(str::trim).find(|v| !v.is_empty())
    }

    /// Whether a model that needs the setting `name`
    /// ([`needs_setting`](ModelSchema::needs_setting)) can run on this.
    pub fn has_setting(&self, name: &str) -> bool {
        let own_host = SETTINGS_NAMING_A_HOST.contains(&name) && self.api_base.as_deref().is_some_and(|base| !base.trim().is_empty());
        own_host || self.setting(name).is_some()
    }

    /// Clone this config but replace its credentials (and the derived `api_key`/
    /// `api_keys`) with `creds`. Used to build a per-request provider instance
    /// carrying a per-app BYO credential, preserving non-credential fields
    /// (api_base, model_mapping, extra_headers, options). A setting of the
    /// operator's own vendor account goes ([`SETTINGS_AMONG_OPTIONS`]).
    pub fn with_credentials(&self, creds: ProviderCredentials) -> Self {
        let mut c = self.clone();
        if let Some(serde_json::Value::Object(options)) = &mut c.options {
            options.retain(|name, _| !SETTINGS_AMONG_OPTIONS.contains(&name.as_str()));
        }
        c.api_key = creds.api_key.clone().unwrap_or_default();
        c.api_keys = creds.api_keys.clone();
        c.credentials = creds;
        c
    }

    /// This config once for each key of its pool, with that key alone, and
    /// beside it the key, or the id of a signing pair. Without a pool, itself.
    pub(crate) fn one_key_each(&self) -> Vec<(String, Self)> {
        let own = &self.credentials;
        let alone = |creds: ProviderCredentials| self.with_credentials(ProviderCredentials { api_keys: Vec::new(), credential_sets: Vec::new(), ..creds });
        let keys = own.api_keys.iter().map(|entry| (entry.key.clone(), alone(own.with_api_key(entry.key.clone()))));
        let pairs = own.credential_sets.iter().map(|entry| (entry.key_id.clone(), alone(own.with_signing(entry))));
        let pool: Vec<_> = keys.chain(pairs).collect();
        if !pool.is_empty() {
            return pool;
        }
        let key = own.api_key.clone().or_else(|| own.key_id.clone()).unwrap_or_default();
        vec![(key, self.clone())]
    }
}

impl ProviderInstanceConfig {
    /// The id the vendor gets for catalog model `model_id`, when the operator
    /// mapped it (`model_mapping`): keyed by the catalog id
    /// (`bfl/flux-pro-1.1`), else by the id without its provider prefix
    /// (`flux-pro-1.1`). The catalog row still decides params, price and
    /// request shape; only the string the vendor reads changes.
    pub fn mapped_model(&self, model_id: &str) -> Option<&str> {
        self.model_mapping
            .get(model_id)
            .or_else(|| model_id.split_once('/').and_then(|(_, bare)| self.model_mapping.get(bare)))
            .map(String::as_str)
            .filter(|m| !m.trim().is_empty())
    }
}

/// The model id the vendor gets for catalog model `model_id`: the operator's
/// mapping (`model_mapping`, see [`ProviderInstanceConfig::mapped_model`]),
/// else the adapter's own `native` id. Behavior (endpoint, params) stays the
/// row's; only the string on the wire changes.
pub(crate) fn wire_model<'a>(config: Option<&'a ProviderInstanceConfig>, model_id: &str, native: &'a str) -> &'a str {
    config.and_then(|c| c.mapped_model(model_id)).unwrap_or(native)
}

/// The fields of a request's `extra` an adapter may send: every key of the
/// object except those `owned` names (fields the adapter sets itself from
/// canonical params, so `extra` cannot replace them: rule 11) and those
/// litegen keeps for itself ([`crate::capabilities::gateway_owned_extra`]:
/// where the vendor sends or stores a result, and whether it publishes it).
/// Every adapter that merges `extra` goes through here (E4a), so neither a
/// row, a runtime model nor an adapter's own list can hand a vendor callback
/// to a caller. The validator has already dropped every key the row does not
/// allowlist.
pub fn extra_fields<F: Fn(&str) -> bool>(
    extra: Option<&serde_json::Value>,
    owned: F,
) -> impl Iterator<Item = (&String, &serde_json::Value)> {
    extra
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .filter(move |(k, _)| !owned(k) && crate::capabilities::gateway_owned_extra(k).is_none())
}

#[cfg(test)]
mod extra_fields_tests {
    use serde_json::json;

    /// E4a: the adapter's own fields and litegen's are never sent; any
    /// other key is, with its value as given.
    #[test]
    fn extra_sends_neither_the_adapters_fields_nor_litegens() {
        let extra = json!({ "model": "dearer", "callback_url": "https://x", "isPublic": true, "storageUri": "gs://b", "watermark": false });
        let sent: Vec<(&String, &serde_json::Value)> = super::extra_fields(Some(&extra), |k| k == "model").collect();
        assert_eq!(sent, [(&"watermark".to_string(), &json!(false))]);
        assert_eq!(super::extra_fields(Some(&json!("not an object")), |_| false).count(), 0);
        assert_eq!(super::extra_fields(None, |_| false).count(), 0);
    }
}

/// Vendors (or single rows) whose API takes no model id: litegen picks the
/// endpoint (or action) per row, so nothing on the wire names a model that
/// `model_mapping` could replace.
pub const NO_MODEL_ID: &[(&str, &str)] = &[
    ("ideogram", "the endpoint (/v1/ideogram-v3/generate, /v2/image/generate/ideogram-4-6, /v2/video/generate/kling-4…) and rendering_speed pick the model"),
    ("pixellab", "one endpoint per model (/create-image-pixflux, /create-image-pixen, /inpaint…)"),
    ("hunyuan", "Tencent Cloud's X-TC-Action names the job type (SubmitHunyuanToVideoJob, SubmitImageToVideoGeneralJob…)"),
    ("recraft/remove-background", "POST /images/removeBackground takes only the image"),
    ("recraft/erase-region", "POST /images/eraseRegion takes only the image and its mask"),
    ("recraft/vectorize", "POST /images/vectorize names its vectorizer in `version`"),
    ("recraft/vectorize-pro", "POST /images/vectorize names its vectorizer in `version`"),
    ("recraft/upscale-crisp", "POST /images/crispUpscale takes only the image"),
    ("recraft/upscale-creative", "POST /images/creativeUpscale takes only the image"),
    ("recraft/enhance-details", "POST /images/enhance always runs Recraft V4.1 Pro"),
    ("recraft/remix", "POST /images/variateImage picks its own model unless told, and litegen tells it none"),
    ("tripo/multiview", "POST /generation/image-to-multiview takes only the image"),
    ("tripo/animate", "POST /animations/retarget takes only the rig's task and its presets"),
    ("meshy/rig", "POST /v2/rigging takes only the mesh and its skeleton"),
    ("meshy/animate", "POST /v2/animations takes only the rig's task and its actions"),
    ("meshy/remesh", "POST /v2/remesh takes only the mesh and what its new surface is made of"),
];

/// Headers a default on every request would break: the framing and
/// hop-by-hop headers reqwest and the vendor's server work out per request.
const RESERVED_EXTRA_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "proxy-authorization",
    "proxy-connection",
];

/// Why one of the operator's `extra_headers` can't be sent, if it can't.
fn extra_header_problem(name: &str, value: &str) -> Option<String> {
    if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() {
        return Some(format!("extra header '{name}' is not a valid HTTP header name"));
    }
    if RESERVED_EXTRA_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
        return Some(format!("extra header '{name}' can't be set: it is worked out per request"));
    }
    if crate::util::header_value(value).is_err() {
        return Some(format!("extra header '{name}' has a value that is not valid HTTP"));
    }
    None
}

/// The operator's `extra_headers`, refused when any can't be sent: not
/// valid HTTP, a framing or hop-by-hop header, or one header written twice
/// (its name's case says nothing), which has no one value. Startup and the
/// admin API both use it, so a bad header is reported, never sent.
pub fn check_extra_headers(headers: &HashMap<String, String>) -> Result<(), String> {
    let mut problems: Vec<String> = headers.iter().filter_map(|(k, v)| extra_header_problem(k, v)).collect();
    let mut names: Vec<&String> = headers.keys().collect();
    names.sort_by_key(|name| (name.to_ascii_lowercase(), name.as_str()));
    problems.extend(names.windows(2).filter(|two| two[0].eq_ignore_ascii_case(two[1])).map(|two| format!("extra header '{}' is '{}' again: send one of them", two[1], two[0])));
    problems.sort();
    if problems.is_empty() { Ok(()) } else { Err(problems.join("; ")) }
}

/// Follow a redirect only within the origin it came from. Sent on to another
/// host, a request loses its `Authorization` and nothing else: a key in a
/// header of its own (`x-key`, `x-goog-api-key`) and the operator's
/// `extra_headers` would go along. Such an answer comes back as it is, an
/// error status to whoever asked.
fn within_one_origin() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|next| {
        let hops = next.previous();
        if hops.len() <= 10 && hops.last().is_some_and(|from| from.origin() == next.url().origin()) {
            next.follow()
        } else {
            next.stop()
        }
    })
}

/// The client for a vendor's API: a total `timeout`, and the operator's
/// `extra_headers` on every request it makes. A header a request sets itself
/// (auth, `content-type`) wins over one of the same name, so these add to a
/// request and never replace its auth. It follows a redirect only within one
/// origin ([`within_one_origin`]). Result downloads use a separate client and
/// never carry them. A header that can't be sent is skipped with
/// a warning; startup and the admin API refuse it before it gets here.
///
/// It is the process's one client for this timeout and header set
/// ([`crate::util::http_clients`], P8): every adapter configured alike (a
/// global instance, one built for a single call on an org's own key, the
/// poller's for one row) sends through one connection pool, and a skipped
/// header is warned about once, when the client is built.
pub fn api_client(timeout: std::time::Duration, extra_headers: &HashMap<String, String>) -> reqwest::Client {
    let key = crate::util::http_clients::ClientKey::Api { timeout, headers: headers_digest(extra_headers) };
    crate::util::http_clients::shared(key, || {
        let mut defaults = reqwest::header::HeaderMap::new();
        for (name, value) in extra_headers {
            if let Some(problem) = extra_header_problem(name, value) {
                tracing::warn!(header = %name, "{problem}; not sent");
                continue;
            }
            if let (Ok(n), Ok(v)) = (
                reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                crate::util::header_value(value),
            ) {
                defaults.insert(n, v);
            }
        }
        reqwest::Client::builder()
            .timeout(timeout)
            .default_headers(defaults)
            .redirect(within_one_origin())
            .build()
            .expect("failed to build HTTP client")
    })
}

/// A digest of `headers`' names and values, in name order, each one
/// length-prefixed so no two different sets digest alike: the key of
/// [`api_client`]'s shared client, holding no copy of a header secret.
fn headers_digest(headers: &HashMap<String, String>) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut pairs: Vec<(&String, &String)> = headers.iter().collect();
    pairs.sort();
    let mut hasher = Sha256::new();
    for (name, value) in pairs {
        for part in [name.as_bytes(), value.as_bytes()] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
    }
    hasher.finalize().into()
}

/// Error from a provider.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("Provider not configured: {0}")]
    NotConfigured(String),

    #[error("Request failed: {message}")]
    RequestFailed {
        message: String,
        status_code: Option<u16>,
        provider_error: Option<serde_json::Value>,
        retryable: bool,
    },

    /// The vendor's own word on work it took: it came to nothing. So it made
    /// nothing, and bills nothing.
    #[error("Request failed: {message}")]
    Verdict {
        message: String,
        /// The status it came with, when that says so too.
        status_code: Option<u16>,
        /// The vendor's JSON that says so.
        provider_error: Option<serde_json::Value>,
    },

    /// A billed call with nothing to show for it: it went out, and no answer
    /// came, or one that broke off, isn't the vendor's, or names no job; or
    /// the vendor is done, and litegen can't have what it made. The vendor may
    /// be running it, or is done, and bills it. So it ends the request, as a
    /// timeout does: it is sent neither again nor to another vendor.
    #[error("Request failed: {message}")]
    Lost {
        message: String,
        /// The vendor's own JSON, when that is what came.
        provider_error: Option<serde_json::Value>,
        /// Whether it says that the vendor is unwell, whoever's request it was:
        /// silence, a page that isn't the vendor's, a host of its images that
        /// is down. Its own JSON is the vendor at work.
        unwell: bool,
    },

    /// A vendor's 429 that said when to come back (`Retry-After`): litegen
    /// waits at least that long before trying again, or doesn't retry when it
    /// is longer than the longest backoff (`docs/gateway-settings.md`).
    #[error("{message}")]
    RateLimited {
        provider: String,
        retry_after_ms: u64,
        /// The vendor's own words, as a `RequestFailed`'s.
        message: String,
        provider_error: Option<serde_json::Value>,
    },

    #[error("Request timed out after {timeout_ms}ms")]
    Timeout { timeout_ms: u64 },

    #[error("Model not supported: {model} by provider {provider}")]
    ModelNotSupported { model: String, provider: String },

    #[error("Pricing unavailable for {provider}/{model}: {reason}")]
    PricingUnavailable {
        provider: String,
        model: String,
        reason: String,
    },

    #[error("Invalid request: {0}")]
    InvalidRequest(String),
}

impl ProviderError {
    /// Whether this error should trigger a fallback to the next deployment.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::RequestFailed { retryable, .. } => *retryable,
            Self::Verdict { .. } | Self::Lost { .. } => false,
            Self::RateLimited { .. } => true,
            Self::Timeout { .. } => true,
            Self::NotConfigured(_) => false,
            Self::ModelNotSupported { .. } => false,
            Self::PricingUnavailable { .. } => false,
            Self::InvalidRequest(_) => false,
        }
    }

    /// Whether this is the adapter's verdict before anything was sent to the
    /// vendor (E9): a request it can't send (`InvalidRequest`), a model it
    /// doesn't serve, a price it can't work out, or no credential it can use.
    /// The caller's (or the operator's) to fix; nothing was billed.
    pub fn before_any_call(&self) -> bool {
        matches!(
            self,
            Self::InvalidRequest(_) | Self::ModelNotSupported { .. } | Self::PricingUnavailable { .. } | Self::NotConfigured(_)
        )
    }

    /// Whether this failure says the deployment itself is unwell, so it
    /// counts toward its circuit breaker (E9): no answer, or a web page for
    /// one, a timeout, a 5xx or a 408. Never a refusal of one request (another
    /// 4xx, a verdict such as moderation, the adapter's own refusal before any
    /// call), and never what is wrong with the key it went out on, which is
    /// read apart ([`KeyTrouble`]): one account's trouble says nothing of the
    /// calls on another's.
    pub fn says_the_deployment_is_unhealthy(&self) -> bool {
        match self {
            Self::Timeout { .. } => true,
            Self::RequestFailed { status_code: Some(s), .. } | Self::Verdict { status_code: Some(s), .. } => *s >= 500 || *s == 408,
            Self::RequestFailed { status_code: None, retryable, .. } => *retryable,
            Self::Lost { unwell, .. } => *unwell,
            Self::RateLimited { .. } | Self::Verdict { status_code: None, .. } => false,
            Self::NotConfigured(_) | Self::ModelNotSupported { .. } | Self::PricingUnavailable { .. } | Self::InvalidRequest(_) => false,
        }
    }

    /// Whether this says only that one request won't be served, by the vendor (a 4xx that isn't about its key or its load) or
    /// by the adapter before any call. That is its caller's matter: nothing is wrong with the vendor.
    pub fn is_about_the_request(&self) -> bool {
        match self {
            Self::RequestFailed { status_code: Some(s), .. } | Self::Verdict { status_code: Some(s), .. } => (400..500).contains(s) && !matches!(s, 401 | 402 | 403 | 408 | 429),
            _ => self.before_any_call(),
        }
    }

    /// What the vendor made of the call that ended with this, and bills.
    ///
    /// An answer that turns a call away says that nothing was made. But about
    /// work the vendor had `taken` before (a job it accepted, a call it answered
    /// with a success) it says nothing, nor does anything else but the vendor's
    /// word on that work.
    pub fn made(&self, taken: bool) -> Made {
        match self {
            Self::Verdict { .. } => Made::Nothing,
            Self::Lost { .. } | Self::Timeout { .. } => Made::Maybe,
            Self::RequestFailed { .. }
            | Self::RateLimited { .. }
            | Self::NotConfigured(_)
            | Self::ModelNotSupported { .. }
            | Self::PricingUnavailable { .. }
            | Self::InvalidRequest(_) => {
                if taken { Made::Maybe } else { Made::Nothing }
            }
        }
    }

    /// What was said, by the vendor where it said anything.
    pub fn words(&self) -> String {
        match self {
            Self::RequestFailed { message, .. } | Self::RateLimited { message, .. } | Self::Verdict { message, .. } | Self::Lost { message, .. } => message.clone(),
            other => other.to_string(),
        }
    }

    /// This refusal, which is the vendor's word on work it had taken, and not
    /// on the call that asked about it.
    pub(crate) fn by_vendor(self) -> Self {
        match self {
            Self::RequestFailed { message, status_code, provider_error, .. } => Self::Verdict { message, status_code, provider_error },
            other => other,
        }
    }

    /// This, as the end of a job that its vendor had taken.
    pub(crate) fn of_a_job(self) -> Failure {
        let made = self.made(true);
        match self {
            Self::RequestFailed { message, .. } | Self::RateLimited { message, .. } | Self::Verdict { message, .. } | Self::Lost { message, .. } => Failure::new(message, made),
            other => Failure::new(other.to_string(), made),
        }
    }
}

/// Where an adapter that submits a job and then waits for it records the
/// vendor's job id, the moment the vendor accepts it.
///
/// The router reads it after a failure. A job the vendor accepted is never
/// sent to it again, nor to another vendor unless this one says that it came to
/// nothing, since it may bill it; and a timeout reports its id. Adapters whose
/// call is a single request-response leave it empty.
#[derive(Debug, Clone, Default)]
pub struct VendorJobSink(Arc<std::sync::Mutex<Option<RecordedJob>>>);

/// A job a vendor accepted.
#[derive(Debug, Clone)]
struct RecordedJob {
    id: String,
    /// The state a late look resumes it from.
    resume: Option<serde_json::Value>,
    /// The key it runs on ([`JobKey::fingerprint`]).
    key: Option<String>,
}

impl VendorJobSink {
    /// The vendor accepted job `id`.
    pub fn record(&self, id: impl Into<String>) {
        self.keep(id.into(), None);
    }

    /// The vendor accepted job `id`, which [`ImageProvider::poll_job`] can
    /// ask about again with `resume` (BFL's regional polling URL).
    pub fn record_resumable(&self, id: impl Into<String>, resume: serde_json::Value) {
        self.keep(id.into(), Some(resume));
    }

    /// Recorded by the call that submitted the job, on the job's own key.
    fn keep(&self, id: String, resume: Option<serde_json::Value>) {
        let key = JobKey::current().and_then(|job| job.fingerprint());
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(RecordedJob { id, resume, key });
    }

    fn job(&self) -> Option<RecordedJob> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The job id recorded since the last [`clear`](Self::clear), if any.
    pub fn get(&self) -> Option<String> {
        self.job().map(|job| job.id)
    }

    /// What [`record_resumable`](Self::record_resumable) kept, if anything.
    pub fn resume(&self) -> Option<serde_json::Value> {
        self.job().and_then(|job| job.resume)
    }

    /// The key the recorded job runs on, for its row
    /// ([`JobKey::RECORDED_AS`]).
    pub fn vendor_key(&self) -> Option<String> {
        self.job().and_then(|job| job.key)
    }

    /// Forget the recorded id, before a fresh attempt.
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

/// One look at an image job the vendor accepted (late delivery,
/// docs/superpowers/specs/2026-11-03-delivery-and-billing-design.md).
#[derive(Debug)]
pub enum ImageJobPoll {
    /// Still queued or running.
    Running,
    /// Finished: the image, built as `generate` would have returned it.
    Done(GenerationOutput),
    /// It ended with no image that litegen can have.
    Failed(Failure),
}

tokio::task_local! {
    /// When litegen stops waiting for the vendor call running in this task.
    static CALL_DEADLINE: std::time::Instant;
    /// How long the caller waits for an image job before litegen answers that
    /// it is still running (`Prefer: wait`, `respond-async`).
    static CALL_WAIT: std::time::Duration;
    /// Set once the vendor call running in this task starts downloading a
    /// finished job's result ([`noting_result_download`]).
    static RESULT_DOWNLOAD: std::sync::Arc<std::sync::atomic::AtomicBool>;
    /// Set once a vendor took work it bills, in the call running in this task
    /// ([`noting_taken_work`]).
    static TAKEN: std::sync::Arc<std::sync::atomic::AtomicBool>;
}

/// Run `call`, setting `taken` once its vendor took what it bills: it answered
/// a billed call with a success. However the call fails from then on, that is no
/// refusal of the work, and only the vendor's own word says that it made nothing
/// ([`ProviderError::made`]).
pub(crate) async fn noting_taken_work<F: std::future::Future>(taken: std::sync::Arc<std::sync::atomic::AtomicBool>, call: F) -> F::Output {
    TAKEN.scope(taken, call).await
}

/// The vendor call running in this task was taken, and will be billed. An
/// answer to a billed call says so by itself (`vendor_call::Answer`): one that
/// takes it, and a refusal of what its vendor had taken and may bill, which is
/// the adapter's to tell from another (`vendor_call::Refused::Taken`).
pub(crate) fn note_taken() {
    let _ = TAKEN.try_with(|taken| taken.store(true, std::sync::atomic::Ordering::SeqCst));
}

/// Run `call`, setting `started` once it starts downloading the result of a
/// job its vendor reports finished ([`note_result_download`]): the vendor
/// has answered by then, and the download has its client's own limits. The
/// poller's budget for a vendor's answer stops counting there, as it does
/// when a 3D or video adapter asks its [`FetchGate`].
pub async fn noting_result_download<F: std::future::Future>(
    started: std::sync::Arc<std::sync::atomic::AtomicBool>,
    call: F,
) -> F::Output {
    RESULT_DOWNLOAD.scope(started, call).await
}

/// The vendor call running in this task starts downloading a finished job's
/// result now: noted for [`noting_result_download`], when it runs under one.
pub(crate) fn note_result_download() {
    let _ = RESULT_DOWNLOAD.try_with(|started| started.store(true, std::sync::atomic::Ordering::SeqCst));
}

/// Run `call` for a caller that waits at most `wait` for an image job: the
/// router's deadline is the sooner of this and the vendor timeout, and a job
/// still running then is delivered later (late delivery).
pub async fn with_wait<F: std::future::Future>(wait: std::time::Duration, call: F) -> F::Output {
    CALL_WAIT.scope(wait, call).await
}

/// The wait [`with_wait`] set for this task, if any.
pub fn call_wait() -> Option<std::time::Duration> {
    CALL_WAIT.try_with(|w| *w).ok()
}

/// Run `call` knowing litegen stops waiting for it at `deadline`: an adapter
/// that polls for its result keeps asking until then ([`PollBudget`]), so a
/// longer vendor timeout (`docs/gateway-settings.md`) reaches a slow job.
pub async fn with_deadline<F: std::future::Future>(deadline: std::time::Instant, call: F) -> F::Output {
    CALL_DEADLINE.scope(deadline, call).await
}

/// How long an adapter that polls for its result goes on: until litegen
/// stops waiting for the call ([`with_deadline`]), or for `default` when it
/// is called without one (directly, in tests).
pub struct PollBudget {
    until: std::time::Instant,
    interval: std::time::Duration,
}

impl PollBudget {
    pub fn new(default: std::time::Duration, interval: std::time::Duration) -> Self {
        let until = CALL_DEADLINE.try_with(|d| *d).unwrap_or_else(|_| std::time::Instant::now() + default);
        Self { until, interval }
    }

    /// Wait one interval, never past the deadline. False once out of time,
    /// at once when the deadline has already passed.
    pub async fn next(&mut self) -> bool {
        let now = std::time::Instant::now();
        if now >= self.until {
            return false;
        }
        tokio::time::sleep(self.interval.min(self.until - now)).await;
        true
    }

    /// The whole budget, for an error that reports it.
    pub fn total_ms(&self, started: std::time::Instant) -> u64 {
        self.until.saturating_duration_since(started).as_millis() as u64
    }
}

/// Extra image-specific parameters extracted from a validated request.
#[derive(serde::Serialize)]
pub struct ImageExtras {
    /// Pixels to add a side (3D doc §4), checked against the model's spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expand: Option<crate::types::Expand>,
    /// Layout boxes (3D doc §4), checked against the model's spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Vec<crate::types::LayoutItem>>,
    /// The area an edit replaces, named in text (3D doc §4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_prompt: Option<String>,
    /// Paste the init back outside the edit area (3D doc §4); part of the
    /// cache key, so a preserved answer is never served for an unpreserved
    /// request or the other way round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserve_unmasked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feather_px: Option<u32>,
    /// Colours as `#rrggbb` (PixelGenie L16), checked against the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub palette: Option<Vec<String>>,
    /// 4 or 8 facings, one image each (PixelGenie L16).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directions: Option<u32>,
    pub size: Option<String>,
    pub aspect_ratio: Option<String>,
    /// The output tier on litegen's scale (`1K`, `2K`, …), checked against the
    /// model's `resolution` values; each adapter maps it to its vendor's name.
    pub resolution: Option<String>,
    pub quality: Option<String>,
    pub style: Option<String>,
    pub steps: Option<u32>,
    pub guidance_scale: Option<f64>,
    pub strength: Option<f64>,
    pub response_format: String,
    pub extra: Option<serde_json::Value>,
    /// The views a `multiview` model makes, in order — the request's, or the
    /// model's default set (3D doc §3E). Empty for other models.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<String>,
    /// The container to ask the vendor for (`png` | `webp` | `jpeg`), when
    /// the request named one (PixelGenie L9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_format: Option<String>,
    /// `transparent` | `opaque`, when the request named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// A partial edit (3D doc §4) after litegen checked and converted it: the
    /// mask itself travels as the `mask` reference, in the vendor's
    /// convention.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<ImageEdit>,
    /// Filled by adapters that poll: see [`VendorJobSink`].
    #[serde(skip)]
    pub vendor_job: VendorJobSink,
}

/// What a vendor needs of a partial edit beyond its mask.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct ImageEdit {
    /// The box, for a model that takes a region as its own box: the region,
    /// or the vendor's minimum window around it.
    pub window: Option<crate::types::Region>,
    /// The growth for a vendor that grows masks itself — sent explicitly,
    /// even 0, because its default is not 0.
    pub vendor_grow_px: Option<u32>,
    /// What `preserve_unmasked` pastes back (3D doc §4); never serialised.
    #[serde(skip)]
    pub preserve: Option<Arc<crate::proxy::preserve::Preserve>>,
}

/// A video operation's source clip (3D doc §5). Its measurements, read from
/// the bytes, are what a price that follows the source reads and what the
/// job's record keeps; the rest is never serialised.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VideoSource {
    #[serde(skip)]
    pub bytes: bytes::Bytes,
    #[serde(skip)]
    pub content_type: String,
    pub duration_s: f64,
    pub fps: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Extra video-specific parameters extracted from a validated request.
#[derive(serde::Serialize)]
pub struct VideoExtras {
    /// The clip an operation works on, read and measured before billing
    /// (3D doc §5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<VideoSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_range: Option<crate::types::TimeRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replace: Option<String>,
    pub duration_seconds: f64,
    pub aspect_ratio: Option<String>,
    pub resolution: Option<String>,
    pub fps: Option<u32>,
    pub extra: Option<serde_json::Value>,
    /// `fixed` | `auto`, when the request named one (PixelGenie L10).
    pub camera: Option<String>,
    /// `false` for a silent clip, `true` for audio, when named.
    pub audio: Option<bool>,
    /// `true` for a clip that ends on its first frame, when named.
    #[serde(rename = "loop")]
    pub r#loop: Option<bool>,
}

/// The core trait that every provider (OpenAI, Recraft, Replicate, etc.) implements.
#[async_trait]
pub trait ImageProvider: Send + Sync {
    /// Unique provider name (e.g. "openai", "recraft", "replicate").
    fn name(&self) -> &str;

    /// Configure the provider with credentials and settings.
    fn configure(&mut self, config: ProviderInstanceConfig);

    /// Whether the provider has been configured with valid credentials.
    fn is_configured(&self) -> bool;

    /// What is wrong with what stands beside this instance's key (a region, a
    /// workspace, a bucket), in the words its calls are refused with. It is
    /// asked when settings are saved, so that nobody stores one that can't
    /// work. No vendor is called. Default: nothing.
    fn settings_fault(&self) -> Option<String> {
        None
    }

    /// Generate an image from a normalized request.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError>;

    /// Ask the vendor, for free, whether it takes this instance's key
    /// ([`key_check`]): one request, never one that could start or bill a job.
    /// It has no default, so a new adapter can't go without one.
    async fn check_key(&self) -> KeyCheck;

    /// Refuse, with `InvalidRequest`, what this adapter would refuse at
    /// submit for a reason the catalog can't say (a vendor rule across two of
    /// the request's fields, or of the images it carries), from the request
    /// alone: its params, prompt and `roles`, the role of each image it
    /// carries, a mask litegen draws from a region included. Never the
    /// images' bytes, which aren't read yet, and never `extras.edit`, which
    /// is made from them. No vendor is called. The quote and the generation
    /// run it before anything is quoted or reserved, and `generate` runs it
    /// first, so both refuse the same requests in the same words. Default:
    /// nothing to refuse.
    fn preflight(&self, _model: &ModelSchema, _base: &BaseGenerationRequest, _extras: &ImageExtras, _roles: &[&str]) -> Result<(), ProviderError> {
        Ok(())
    }

    /// Whether `model`'s jobs can be asked about again after the call that
    /// submitted them returned ([`poll_job`](Self::poll_job)): true for an
    /// adapter whose vendor runs jobs and records them in `extras.vendor_job`.
    fn resumable(&self, _model: &ModelSchema) -> bool {
        false
    }

    /// One look at job `job` of catalog model `model` (and the `resume` state
    /// it was recorded with):
    /// running, done (the image `generate` would have returned), or failed.
    /// A transient failure is a retryable `Err`. Download a finished job's
    /// image with `image::fetch_result`: the poller gives the vendor a
    /// budget to answer, which stops counting once that download starts
    /// ([`noting_result_download`]).
    async fn poll_job(&self, model: &str, job: &str, resume: Option<&serde_json::Value>) -> Result<ImageJobPoll, ProviderError> {
        let _ = (job, resume);
        Err(ProviderError::InvalidRequest(format!("'{model}' jobs can't be resumed")))
    }

    /// Promptable segmentation (PixelGenie L7): the vendor's masks for what
    /// the prompts select, best first. Core makes each a black-and-white PNG
    /// the image's size and measures its box, so return them as they came.
    async fn segment(&self, model: &ModelSchema, input: &SegmentationInput) -> Result<Vec<VendorMask>, ProviderError> {
        let _ = input;
        Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: self.name().to_string() })
    }
}

/// A segmentation request, checked against the model and the image.
#[derive(Debug, Clone)]
pub struct SegmentationInput {
    /// The image as sent, and its type read from the bytes.
    pub image: bytes::Bytes,
    pub content_type: String,
    pub width: u32,
    pub height: u32,
    pub prompts: Vec<crate::types::SegmentationPrompt>,
    /// The most masks to return.
    pub max_masks: usize,
}

/// One mask as the vendor returned it.
#[derive(Debug, Clone)]
pub struct VendorMask {
    /// Any image container the `image` crate reads; white or opaque means selected.
    pub bytes: Vec<u8>,
    pub score: Option<f64>,
}

/// The core trait for video generation providers.
#[async_trait]
pub trait VideoProvider: Send + Sync {
    fn name(&self) -> &str;
    fn configure(&mut self, config: ProviderInstanceConfig);
    fn is_configured(&self) -> bool;

    /// What is wrong with what stands beside this instance's key
    /// ([`ImageProvider::settings_fault`]).
    fn settings_fault(&self) -> Option<String> {
        None
    }

    /// Start a video generation (may be async/polling-based).
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError>;

    /// Poll the status of an in-flight generation.
    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError>;

    /// [`poll_status`](Self::poll_status), asking `gate` once the vendor says
    /// the video is ready and before downloading it. On [`Fetch::StandAside`]
    /// it downloads nothing and reports the job still processing. An adapter
    /// that hands over the video's bytes (it downloads them in its poll)
    /// overrides this; the default never asks, and the caller claims after
    /// the poll, before it downloads the video from its link.
    async fn poll_status_gated(&self, handle: &VideoGenerationHandle, gate: &dyn FetchGate) -> Result<VideoGenerationPollResult, ProviderError> {
        let _ = gate;
        self.poll_status(handle).await
    }

    /// Ask the vendor, for free, whether it takes this instance's key
    /// ([`key_check`]): one request, never one that could start or bill a job.
    /// It has no default, so a new adapter can't go without one.
    async fn check_key(&self) -> KeyCheck;

    /// Whether `model`'s finished video comes with a public link litegen can
    /// hand out when the app keeps nothing (docs/storage-access.md). False
    /// for a vendor that returns bytes, or a link only it can read: such a
    /// request is refused before the vendor runs.
    fn hands_out_links(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// Whether the clip an operation works on goes to the vendor as text inside
    /// its JSON, which takes room of its own ([`crate::util::room::Room::in_json`]).
    fn inlines_source(&self) -> bool {
        false
    }

    /// Refuse, with `InvalidRequest`, what this adapter would refuse at
    /// submit for a reason the catalog can't say (a vendor rule across two
    /// of the request's fields), from the request alone: its params,
    /// prompt and `roles`, the role of each image it carries. No vendor is
    /// called. The quote and the generation run it before anything is
    /// quoted or reserved, and `generate` runs it first, so both refuse the
    /// same requests in the same words. Default: nothing to refuse.
    fn preflight(&self, _model: &ModelSchema, _base: &BaseGenerationRequest, _extras: &VideoExtras, _roles: &[&str]) -> Result<(), ProviderError> {
        Ok(())
    }

    /// Ask the vendor to stop a job the caller cancelled (L18). The row is
    /// already `cancelled`; this decides whether the VENDOR keeps working (and
    /// billing), and the answer is what `vendor_cancelled` reports. Vendors
    /// without a cancel endpoint answer `Unsupported`.
    async fn cancel(&self, _handle: &VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        Ok(CancelOutcome::Unsupported)
    }
}

/// Handle returned when a video generation is started (for polling).
#[derive(Debug, Clone)]
pub struct VideoGenerationHandle {
    pub provider_job_id: String,
    pub provider: String,
    pub model: String,
}

/// Status from polling a video generation.
#[derive(Debug, Clone)]
pub struct VideoGenerationPollResult {
    pub status: crate::types::GenerationStatus,
    pub progress: u8,
    pub video_url: Option<String>,
    pub video_data: Option<VideoData>,
    pub content_type: Option<String>,
    /// Why a job that ended without a video did. A vendor may bill for one that
    /// doesn't say otherwise.
    pub error: Option<Failure>,
    pub metadata: HashMap<String, serde_json::Value>,
}

/// A finished clip, where its adapter had to fetch it: the vendor hands it to
/// nobody without the key.
#[derive(Debug, Clone)]
pub enum VideoData {
    /// On disk, where it went as it arrived: it may be 1 GiB.
    File(std::sync::Arc<SpooledVideo>),
    /// In memory: the mock draws its clips.
    Bytes(Vec<u8>),
}

/// A clip on disk, until it is kept or let go.
#[derive(Debug)]
pub struct SpooledVideo {
    pub(crate) file: crate::store::TempFile,
    pub len: u64,
    /// Lowercase hex SHA-256 of it.
    pub sha256: String,
}

impl From<SpooledVideo> for VideoData {
    fn from(clip: SpooledVideo) -> Self {
        Self::File(std::sync::Arc::new(clip))
    }
}

#[cfg(test)]
impl VideoData {
    pub(crate) fn read(&self) -> Vec<u8> {
        match self {
            Self::File(clip) => std::fs::read(clip.file.path()).unwrap(),
            Self::Bytes(bytes) => bytes.clone(),
        }
    }
}

/// The canonical 3D params of a validated request, as every adapter receives
/// them. What each one becomes on each vendor's wire is tabled in
/// `providers::model3d` (the module docs) and proven per adapter by tests that
/// assert the outbound field.
///
/// Every field has already passed the model's own spec: a param the model does
/// not declare arrives as `None` (dropped in lax mode, refused in strict), so
/// an adapter maps what it is given and never re-validates.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Model3dExtras {
    /// Containers this generation is committed to producing. Never empty —
    /// resolved through `ModelSchema::resolve_output_formats`, so an adapter can
    /// map it straight onto the vendor's field without re-deriving a default.
    /// Every entry must come back as a `Mesh` file or the generation fails;
    /// litegen derives the ones the vendor omits (whatever
    /// `proxy::model3d_convert::derivable_formats` covers), so an adapter asks
    /// the vendor for ONE container — see `asks_vendor_for` there, which
    /// applies `format_source`.
    pub output_formats: Vec<String>,
    /// Texture the mesh rather than returning bare geometry.
    pub texture: Option<bool>,
    /// PBR materials; `false` means flat shading, not "no material".
    pub pbr: Option<bool>,
    /// Approximate triangle budget.
    pub target_polycount: Option<u32>,
    /// `off` | `auto` | `on` (`types::Model3dSymmetry`).
    pub symmetry: Option<String>,
    /// `triangle` | `quad` (`types::Model3dTopology`).
    pub topology: Option<String>,
    /// Deliver the mesh with a skeleton.
    pub rig: Option<bool>,
    /// The skeleton to rig for (`types::Model3dSkeleton`).
    pub skeleton: Option<String>,
    /// The joint names to deliver (`types::Model3dJointNaming`); `None` keeps
    /// the vendor's own.
    pub joint_naming: Option<String>,
    /// The character's height in metres.
    pub height_m: Option<f64>,
    /// A `texture` model's map size (3D doc §3F).
    pub texture_resolution: Option<u32>,
    /// Paint the source's own UV layout.
    pub keep_uvs: Option<bool>,
    /// Opt-in placement (3D doc §3D), applied by litegen on delivery.
    pub ground: Option<bool>,
    pub center: Option<bool>,
    /// The clips to make, in order (3D doc §3C), presets resolved to the
    /// model's own ids.
    pub animations: Vec<AnimationClip>,
    /// Frames per second of the delivered clips.
    pub fps: Option<u32>,
    /// How FBX material and light colours are stored
    /// (`types::Model3dFbxColorSpace`), applied by litegen on delivery.
    pub fbx_color_space: Option<crate::types::Model3dFbxColorSpace>,
    /// The units FBX light strengths are stored in
    /// (`types::Model3dLightUnits`), applied by litegen on delivery.
    pub fbx_light_units: Option<crate::types::Model3dLightUnits>,
    /// Whether an FBX litegen writes is binary or text
    /// (`types::Model3dFbxEncoding`), applied by litegen on delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fbx_encoding: Option<crate::types::Model3dFbxEncoding>,
    /// The units USD light strengths are stored in
    /// (`types::Model3dLightUnits`), applied by litegen on delivery.
    pub usd_light_units: Option<crate::types::Model3dLightUnits>,
    /// How a Collada file stores a mesh's morph targets
    /// (`types::Model3dDaeMorphs`), applied by litegen on delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dae_morphs: Option<crate::types::Model3dDaeMorphs>,
    /// What the root layer of a usdz litegen writes is
    /// (`types::Model3dUsdzRoot`), applied by litegen on delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usdz_root: Option<crate::types::Model3dUsdzRoot>,
    /// Which clips a USD file litegen writes holds (`types::Model3dUsdClips`),
    /// applied by litegen on delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd_clips: Option<crate::types::Model3dUsdClips>,
    /// Where a promised fbx or usdz comes from: the adapter asks the vendor
    /// for its own export (`native`, the default) or its GLB (`glb`) — see
    /// `model3d_convert::asks_vendor_for`.
    pub format_source: Option<crate::types::Model3dFormatSource>,
    /// Also deliver each requested container's package (the file and its
    /// sidecars) as a zip (`output_packages`), applied by litegen on delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_packages: Option<bool>,
    /// What delivery does with a KTX2 texture (`ktx2_textures`), applied by
    /// litegen on delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ktx2_textures: Option<crate::types::Model3dKtx2Textures>,
    /// Vendor fields the canonical vocabulary does not cover, bounded by the
    /// model's `extra_allowlist` in strict mode. An adapter must never let one
    /// overwrite a field it derived from a canonical param above.
    pub extra: Option<serde_json::Value>,
    /// An operation's input mesh, already read, checked against the model's
    /// `source_model` spec and converted to a container it takes. `None` for
    /// generation models. Never serialised: it holds the mesh's bytes.
    #[serde(skip)]
    pub source: Option<SourceInput>,
    /// What the vendor's free preflight learned, for the submit to reuse
    /// (Tripo's uploaded file token and the rig type it detected). Never
    /// serialised.
    #[serde(skip)]
    pub preflight: Option<serde_json::Value>,
}

/// A test's [`Model3dExtras`]: committed to `formats`, every option unset, as
/// a request that names nothing else arrives. The struct has no `Default` (an
/// empty `output_formats` is never valid), so an adapter's tests start from
/// this and set what they test with struct update syntax:
/// `Model3dExtras { rig: Some(true), ..Model3dExtras::for_formats(&["glb"]) }`
/// (`.claude/skills/model3d-provider/references/adapter-template.md`).
#[cfg(test)]
impl Model3dExtras {
    pub(crate) fn for_formats(formats: &[&str]) -> Self {
        Model3dExtras {
            output_formats: formats.iter().map(|f| f.to_string()).collect(),
            texture: None,
            pbr: None,
            target_polycount: None,
            symmetry: None,
            topology: None,
            rig: None,
            skeleton: None,
            joint_naming: None,
            height_m: None,
            texture_resolution: None,
            keep_uvs: None,
            ground: None,
            center: None,
            animations: Vec::new(),
            fps: None,
            fbx_color_space: None,
            fbx_light_units: None,
            fbx_encoding: None,
            usd_light_units: None,
            dae_morphs: None,
            usdz_root: None,
            usd_clips: None,
            format_source: None,
            output_packages: None,
            ktx2_textures: None,
            extra: None,
            source: None,
            preflight: None,
        }
    }
}

#[cfg(test)]
mod model3d_extras_tests {
    use super::Model3dExtras;

    /// The adapter template's tests build their extras with
    /// [`Model3dExtras::for_formats`]: the formats asked for, and nothing
    /// else set, so a test reads only what it sets itself.
    #[test]
    fn test_extras_carry_the_formats_asked_for_and_no_option() {
        let extras = Model3dExtras::for_formats(&["glb", "fbx"]);
        assert_eq!(extras.output_formats, ["glb", "fbx"]);
        let mut fields = serde_json::to_value(&extras).expect("extras serialise");
        let fields = fields.as_object_mut().expect("an object");
        fields.remove("output_formats");
        let set: Vec<_> = fields.iter().filter(|(_, v)| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty)).collect();
        assert!(set.is_empty(), "options set: {set:?}");
        assert!(extras.source.is_none() && extras.preflight.is_none());
    }
}

/// How an operation's source reached the vendor — recorded on its row
/// (`metadata.source.delivery`), so a chain can be audited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceDelivery {
    /// The vendor's own task id for the source (the source came from this
    /// vendor, on this account): nothing re-uploaded.
    VendorTask,
    /// Uploaded to the vendor's own storage.
    Upload,
    /// A short-lived URL litegen signed for the vendor to fetch.
    SignedUrl,
    /// Inline, as a `data:` URI.
    DataUri,
}

impl SourceDelivery {
    pub const fn as_str(self) -> &'static str {
        match self {
            SourceDelivery::VendorTask => "vendor_task",
            SourceDelivery::Upload => "upload",
            SourceDelivery::SignedUrl => "signed_url",
            SourceDelivery::DataUri => "data_uri",
        }
    }
}

/// One clip an animate request asks for, resolved against the model's catalog
/// row (3D doc §3C).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnimationClip {
    /// The clip's name in the delivered file.
    pub name: String,
    /// The model's own preset id, resolved from a canonical one; `None` for a
    /// prompt clip.
    pub preset: Option<String>,
    /// Text-to-motion.
    pub prompt: Option<String>,
    /// A prompt clip's length in seconds.
    pub duration_s: Option<f64>,
    pub in_place: Option<bool>,
    pub loop_requested: Option<bool>,
}

impl AnimationClip {
    /// The request's clips with every preset as the model's own id.
    pub fn resolve(clips: &[crate::types::AnimationRequest], spec: &crate::capabilities::ParamSpecAnimationList) -> Vec<AnimationClip> {
        clips
            .iter()
            .map(|c| AnimationClip {
                name: c.name().to_string(),
                preset: c.preset.as_deref().map(|p| {
                    spec.presets
                        .iter()
                        .find(|s| s.id == p)
                        .or_else(|| spec.presets.iter().find(|s| s.canonical.as_deref() == Some(p)))
                        .map_or_else(|| p.to_string(), |s| s.id.clone())
                }),
                prompt: c.prompt.clone(),
                duration_s: c.duration_s,
                in_place: c.in_place,
                loop_requested: c.loop_requested,
            })
            .collect()
    }
}

/// An operation's source mesh, as its adapter receives it.
#[derive(Debug, Clone)]
pub struct SourceInput {
    /// In `format`, a container the model takes.
    pub bytes: bytes::Bytes,
    pub format: String,
    /// SHA-256 of the source as the caller sent it.
    pub sha256: String,
    pub facts: crate::proxy::model3d_source::SourceFacts,
    /// The source's own task id at this vendor, when it came from this same
    /// provider on this same vendor account: Tripo and Meshy chain by it, and
    /// some of their operations accept nothing else.
    pub vendor_task_id: Option<String>,
    /// The key that task was made on. The operation runs on it too, since its
    /// vendor knows the task on no other account. Empty for any other source:
    /// the first call for the operation then picks the key.
    pub vendor_key: JobKey,
    /// The axis a litegen generation's delivered mesh faces, from its
    /// manifest (`+z`, or `unverified`); `None` for a file of the caller's own.
    pub front: Option<String>,
    /// The joint naming the source's rig was delivered in (3D doc §3B),
    /// from the plan its row recorded: the source's own, or for an
    /// animation the rig it animated. `None` for the vendor's names, for a
    /// file of the caller's own, and for a row whose plan is missing or
    /// does not read. An animation of the source that names none is
    /// delivered in it too (`DeliveryPlan::for_request`).
    pub joint_naming: Option<String>,
    /// Where the adapter says how it sent the source.
    pub delivered: Arc<std::sync::Mutex<Option<SourceDelivery>>>,
}

impl SourceInput {
    /// The adapter sent the source this way.
    pub fn record(&self, how: SourceDelivery) {
        *self.delivered.lock().unwrap_or_else(|p| p.into_inner()) = Some(how);
    }

    /// How the adapter said it sent the source.
    pub fn delivery(&self) -> Option<SourceDelivery> {
        *self.delivered.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// One file a provider produced, already downloaded. litegen re-hosts every one
/// of these on its own storage, so providers hand back BYTES, not vendor URLs —
/// several vendors expire their download URLs within minutes of task success.
/// The exception is a job that keeps nothing ([`Fetch::LinksOnly`]): its
/// files are handed out by their vendor links, so each comes with its link
/// checked and its size, and no bytes.
#[derive(Debug, Clone)]
pub struct Model3dFile {
    pub kind: crate::types::Model3dAssetKind,
    /// Container/extension without the dot: "glb", "png", …. Free-form vendor
    /// text: rehost normalises it before it reaches a storage key.
    pub format: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    /// Meshes only; `None` when the provider does not report it. Never the
    /// requested `target_polycount` — that is the ask, not the result.
    pub polycount: Option<u32>,
    /// Pixel dimensions, for textures and previews whose vendor reports them.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// On delivered meshes: what litegen measured in them
    /// (`proxy::model3d_deliver`). Adapters leave it `None`.
    pub manifest: Option<crate::types::SceneManifest>,
    /// The vendor URL the bytes were downloaded from, which is what a
    /// generation that keeps nothing hands out (`keep_outputs: false`).
    /// `None` for bytes no URL serves, such as a file litegen derived.
    pub source_url: Option<String>,
    /// The file's size in bytes, as its host reported it when litegen checked
    /// the link instead of downloading the file ([`Fetch::LinksOnly`]: `bytes`
    /// is then empty). `None` otherwise: a re-host measures the bytes it keeps.
    pub size_bytes: Option<u64>,
}

/// Handle returned when a 3D generation is started (for polling).
#[derive(Debug, Clone)]
pub struct Model3dGenerationHandle {
    pub provider_job_id: String,
    pub provider: String,
    pub model: String,
    /// What the provider needs beside the id to find the job again, as
    /// `generate` noted it: fal keeps its endpoint and queue URLs here. It goes
    /// on the row at submit (`metadata.stage_context`) and never changes, so any
    /// process can rebuild the handle. Only that provider's own `poll_status`
    /// and `cancel` read it.
    pub stage_context: Option<serde_json::Value>,
}

/// Status from polling a 3D generation.
///
/// On `Completed`, `files` MUST carry at least one `Mesh` — whatever the vendor
/// itself emitted, already downloaded (for a job that keeps nothing, its link
/// checked: [`Fetch::LinksOnly`]). A completed generation without a mesh is
/// a contract violation, not a degraded success: the delivery both observers
/// run fails it (`proxy::model3d_deliver`). It also derives the containers the
/// caller asked for that the vendor did not emit; an adapter never does.
///
/// A job that has ended without one — its vendor failed it, or it is finished
/// and its result can't be retrieved — is `Ok` with `status: Failed`, so it
/// takes the normal terminal path (and its webhook). Its [`Failure`] says which
/// of the two it was. `Err` is for not knowing yet: retryable when asking again
/// can help, non-retryable when it never will.
#[derive(Debug, Clone)]
pub struct Model3dGenerationPollResult {
    pub status: crate::types::GenerationStatus,
    pub progress: u8,
    pub files: Vec<Model3dFile>,
    pub error: Option<Failure>,
    pub metadata: HashMap<String, serde_json::Value>,
    /// What the result lacks though the job is still worth delivering (one of
    /// its textures is gone from the vendor's host, say), in words for the
    /// caller: every mesh delivered lists them in its manifest.
    pub notes: Vec<String>,
}

impl Model3dGenerationPollResult {
    /// A job as its vendor reports it: no files, no error.
    pub fn at(status: crate::types::GenerationStatus, progress: u8, metadata: HashMap<String, serde_json::Value>) -> Self {
        Self { status, progress, files: Vec::new(), error: None, metadata, notes: Vec::new() }
    }

    /// A job that ended with nothing to deliver, and why. Its vendor may bill
    /// for it, unless the failure is by the vendor's word.
    pub fn failed(error: impl Into<Failure>, metadata: HashMap<String, serde_json::Value>) -> Self {
        Self { error: Some(error.into()), ..Self::at(crate::types::GenerationStatus::Failed, 100, metadata) }
    }

    /// A finished job that another observer delivers: still processing, short
    /// of done ([`Fetch::StandAside`]).
    pub fn standing_aside(metadata: HashMap<String, serde_json::Value>) -> Self {
        Self::at(crate::types::GenerationStatus::Processing, 99, metadata)
    }
}

/// What an observer of a finished job may do with its files: download them
/// (it delivers the job), only check their links (it delivers a 3D job that
/// keeps nothing), or stand aside (another observer does). Asked for 3D files
/// and for a finished video alike; a video is never answered links only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// Download them. `waited` is how long the observer waited for the
    /// right: an adapter whose links expire reads them again after
    /// [`REFRESH_LINKS_AFTER`].
    Go { waited: std::time::Duration },
    /// Another observer delivers the job: download nothing, and report it
    /// still processing, short of done, with no files and no error.
    StandAside,
    /// Deliver the job, but it keeps nothing (`keep_outputs: false`): check
    /// each file's link instead of downloading the file. A link that is dead
    /// counts as a file that would not download. `waited` is as for
    /// [`Fetch::Go`]: the links handed out are read again after
    /// [`REFRESH_LINKS_AFTER`].
    LinksOnly { waited: std::time::Duration },
}

/// Asked by an adapter once its vendor says a job finished, before it
/// downloads anything or checks any link: whether this observer delivers the
/// job, and how. Only one observer of a finished job (a client's poll or the
/// poller, on any replica) downloads its files; the server's delivery claim
/// answers (`proxy::delivery_lease::DeliveryGate`). An adapter asks once per
/// poll.
#[async_trait]
pub trait FetchGate: Send + Sync {
    async fn ask(&self) -> Fetch;

    /// Where a clip goes as it arrives, until it is kept.
    fn spool_dir(&self) -> std::path::PathBuf {
        std::env::temp_dir()
    }
}

/// A gate that always says go, at once: what a plain `poll_status` uses.
pub struct AlwaysFetch;

#[async_trait]
impl FetchGate for AlwaysFetch {
    async fn ask(&self) -> Fetch {
        Fetch::Go { waited: std::time::Duration::ZERO }
    }
}

/// An adapter that waited at least this long for its gate reads the job's
/// links again before downloading: a vendor's signed links can expire while
/// the poller waits for a delivery slot.
pub const REFRESH_LINKS_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The core trait for 3D model (mesh) generation providers.
///
/// Async submit + poll, mirroring [`VideoProvider`], with one deliberate
/// divergence: `poll_status` returns downloaded bytes rather than provider URLs,
/// because litegen re-hosts every 3D output so that per-app BYO buckets work
/// identically across images, video, and meshes.
#[async_trait]
pub trait Model3dProvider: Send + Sync {
    fn name(&self) -> &str;
    fn configure(&mut self, config: ProviderInstanceConfig);
    fn is_configured(&self) -> bool;

    /// What is wrong with what stands beside this instance's key
    /// ([`ImageProvider::settings_fault`]).
    fn settings_fault(&self) -> Option<String> {
        None
    }

    /// Start a 3D generation. Mode is inferred from `materialized.refs`: no refs
    /// → text-to-3D, an `init` ref → image-to-3D, `view-*` refs → multiview.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError>;

    /// Poll an in-flight generation. On `Completed`, every returned file must
    /// already be downloaded — the caller re-hosts within the same tick.
    async fn poll_status(
        &self,
        handle: &Model3dGenerationHandle,
    ) -> Result<Model3dGenerationPollResult, ProviderError>;

    /// [`poll_status`](Self::poll_status), asking `gate` once the vendor says
    /// the job finished and before downloading any of its files. On
    /// [`Fetch::StandAside`] it downloads nothing and reports the job still
    /// processing; on [`Fetch::LinksOnly`] it downloads nothing either, but
    /// checks each file's link and reports the job as `poll_status` would,
    /// each file with its link and size and no bytes. An adapter that
    /// downloads overrides this, and its `poll_status` asks [`AlwaysFetch`].
    /// The default never asks: the caller then claims after the poll.
    async fn poll_status_gated(
        &self,
        handle: &Model3dGenerationHandle,
        gate: &dyn FetchGate,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        let _ = gate;
        self.poll_status(handle).await
    }

    /// Ask the vendor, for free, whether it takes this instance's key
    /// ([`key_check`]): one request, never one that could start or bill a job.
    /// It has no default, so a new adapter can't go without one.
    async fn check_key(&self) -> KeyCheck;

    /// Whether the mesh an operation works on goes to the vendor as text inside
    /// its JSON ([`VideoProvider::inlines_source`]).
    fn inlines_source(&self) -> bool {
        false
    }

    /// Run the vendor's free preflight (Tripo's rig-check) before the billed
    /// submit: once per request, after the source is prepared and the
    /// caller's limits are checked. It runs on the source's key
    /// ([`SourceInput::vendor_key`]), and so does the submit after it, which
    /// can use what this uploaded. A refusal answers the caller 422 and
    /// bills nothing. Providers without one proceed.
    async fn preflight(&self, _model: &ModelSchema, _extras: &Model3dExtras) -> Result<Preflight, ProviderError> {
        Ok(Preflight::Proceed { context: None })
    }

    /// Ask the vendor to stop a job the caller cancelled. Best-effort: the row
    /// is already `cancelled` and nothing reads the job again, so this only
    /// decides whether the VENDOR keeps working (and billing). Vendors without
    /// a cancel endpoint answer `Unsupported`.
    async fn cancel(&self, _handle: &Model3dGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        Ok(CancelOutcome::Unsupported)
    }
}

/// What a vendor's free preflight said about a request, before anything is
/// billed (3D doc §3B).
#[derive(Debug, Clone, PartialEq)]
pub enum Preflight {
    /// Go ahead. `context` is what the submit may reuse (an uploaded file's
    /// token, a detected rig type); it reaches `generate` as
    /// `Model3dExtras::preflight`.
    Proceed { context: Option<serde_json::Value> },
    /// The vendor said no: the request is refused with `code` (422, or 400
    /// for a `param_…` one) and nothing is billed.
    Refuse { code: &'static str, message: String },
}

/// What a vendor said when asked to cancel a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    /// Accepted before the job ran, by the vendor's own answer: it never will,
    /// and isn't billed.
    NeverRan,
    /// Accepted. The job may have begun, since the answer doesn't say that it
    /// hadn't, and then it may still finish, and be billed.
    Requested,
    /// The job had already finished; there was nothing to stop.
    AlreadyFinished,
    /// The vendor has no record of the job.
    NotFound,
    /// This provider has no way to cancel a job.
    Unsupported,
}

impl CancelOutcome {
    /// Whether the vendor took the cancel.
    pub fn accepted(self) -> bool {
        matches!(self, Self::NeverRan | Self::Requested)
    }

    /// What the vendor made of the job, as far as this answer says. Of a job that
    /// had already finished it doesn't say whether that failed: a poll does.
    pub fn made(self) -> Made {
        match self {
            Self::NeverRan => Made::Nothing,
            Self::Requested | Self::AlreadyFinished | Self::NotFound | Self::Unsupported => Made::Maybe,
        }
    }
}

// ─── Shared Helpers ─────────────────────────────────────────────────────────

#[cfg(test)]
mod poll_budget_tests {
    use super::*;
    use std::time::{Duration, Instant};

    async fn rounds(mut budget: PollBudget) -> u32 {
        let mut n = 0;
        while budget.next().await {
            n += 1;
        }
        n
    }

    #[tokio::test]
    async fn the_poll_budget_ends_at_the_deadline_or_the_default() {
        // litegen's deadline for the call wins over the adapter's own budget.
        let started = Instant::now();
        // Bounded: a budget that ignored the deadline would wait out its hour.
        let n = tokio::time::timeout(
            Duration::from_secs(2),
            with_deadline(Instant::now() + Duration::from_millis(100), async {
                rounds(PollBudget::new(Duration::from_secs(3600), Duration::from_millis(30))).await
            }),
        )
        .await
        .expect("polled past the deadline");
        assert!((3..=5).contains(&n), "{n} rounds");
        assert!(started.elapsed() < Duration::from_millis(400), "ended at the deadline: {:?}", started.elapsed());

        // A deadline already past: not one round, not one interval's wait.
        let started = Instant::now();
        let n = tokio::time::timeout(
            Duration::from_secs(2),
            with_deadline(Instant::now(), async { rounds(PollBudget::new(Duration::from_secs(3600), Duration::from_secs(2))).await }),
        )
        .await
        .expect("waited although the deadline had passed");
        assert_eq!(n, 0);
        assert!(started.elapsed() < Duration::from_millis(100));

        // Called directly, with no deadline: the adapter's own budget.
        let started = Instant::now();
        let n = rounds(PollBudget::new(Duration::from_millis(100), Duration::from_millis(30))).await;
        assert!((3..=5).contains(&n), "{n} rounds");
        assert!(started.elapsed() < Duration::from_millis(400));
    }
}

/// Apply a configurable markup percentage to a base cost.
pub fn apply_markup(base_cost_usd: f64, markup_percent: f64) -> (f64, f64) {
    let markup = base_cost_usd * (markup_percent / 100.0);
    (markup, base_cost_usd + markup)
}

/// Convert USD to internal tokens. Default: 1 token = $0.001.
pub fn usd_to_tokens(usd: f64, rate: f64) -> u64 {
    (usd / rate).ceil() as u64
}

/// Build a CostEstimate from a base USD cost.
pub fn build_cost_estimate(
    base_cost_usd: f64,
    markup_percent: f64,
    cost_source: CostSource,
    breakdown: Option<serde_json::Value>,
) -> CostEstimate {
    let (markup_usd, total_cost_usd) = apply_markup(base_cost_usd, markup_percent);
    CostEstimate {
        base_cost_usd,
        markup_usd,
        total_cost_usd,
        tokens_required: usd_to_tokens(total_cost_usd, crate::types::generation::USD_PER_TOKEN),
        cost_source,
        breakdown,
    }
}

#[cfg(test)]
mod instance_config_tests {
    use super::*;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn mapping(pairs: &[(&str, &str)]) -> ProviderInstanceConfig {
        ProviderInstanceConfig {
            model_mapping: pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn mapped_model_matches_the_catalog_id_then_the_bare_id() {
        let full = mapping(&[("bfl/flux-pro-1.1", "flux-pro-1.1-finetuned"), ("flux-pro-1.1", "bare-loses")]);
        assert_eq!(full.mapped_model("bfl/flux-pro-1.1"), Some("flux-pro-1.1-finetuned"), "the catalog id wins");
        let bare = mapping(&[("flux-dev", "my-flux")]);
        assert_eq!(bare.mapped_model("bfl/flux-dev"), Some("my-flux"), "the id without its provider prefix");
        assert_eq!(bare.mapped_model("flux-dev"), Some("my-flux"));
        assert_eq!(bare.mapped_model("bfl/flux-pro"), None);
        assert_eq!(ProviderInstanceConfig::default().mapped_model("bfl/flux-dev"), None);
    }

    #[tokio::test]
    async fn api_client_sends_extra_headers_and_a_request_header_wins() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        let headers: HashMap<String, String> =
            [("cf-aig-authorization", "Bearer gw"), ("Authorization", "Bearer from-config"), ("x-title", "Café")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        let client = api_client(std::time::Duration::from_secs(30), &headers);
        client.get(server.uri()).header("Authorization", "Bearer from-request").send().await.unwrap();
        let got = &server.received_requests().await.unwrap()[0];
        assert_eq!(got.headers.get("cf-aig-authorization").unwrap(), "Bearer gw");
        let auth: Vec<_> = got.headers.get_all("authorization").iter().collect();
        assert_eq!(auth, vec!["Bearer from-request"], "a header the request sets wins, once");
        assert_eq!(got.headers.get("x-title").map(|v| v.as_bytes()), Some("Café".as_bytes()), "any letter");
    }

    /// A redirect within the vendor's own origin is followed, key
    /// and all; one to another host comes back as the answer.
    #[tokio::test]
    async fn a_redirect_is_followed_only_within_the_vendors_origin() {
        use wiremock::matchers::path;
        let (vendor, elsewhere) = (MockServer::start().await, MockServer::start().await);
        Mock::given(path("/moved")).respond_with(ResponseTemplate::new(308).insert_header("location", "/v2/jobs")).mount(&vendor).await;
        Mock::given(path("/v2/jobs")).respond_with(ResponseTemplate::new(200).set_body_string("made")).mount(&vendor).await;
        let away = format!("{}/v2/jobs", elsewhere.uri());
        Mock::given(path("/away")).respond_with(ResponseTemplate::new(307).insert_header("location", away.as_str())).mount(&vendor).await;
        let client = api_client(std::time::Duration::from_secs(30), &[("x-gateway".to_string(), "gw".to_string())].into_iter().collect());
        let post = |at: &str| client.post(format!("{}{at}", vendor.uri())).header("x-key", "secret").body("a prompt").send();
        assert_eq!(post("/moved").await.unwrap().text().await.unwrap(), "made");
        let last = vendor.received_requests().await.unwrap().pop().unwrap();
        assert_eq!((last.method.as_str(), &last.headers["x-key"], last.body.as_slice()), ("POST", &"secret".parse().unwrap(), &b"a prompt"[..]));
        assert_eq!(post("/away").await.unwrap().status(), 307);
        assert!(elsewhere.received_requests().await.unwrap().is_empty());
    }

    /// P8: adapters configured alike share one client, so one pool: two asked
    /// for with the same timeout and headers reach the vendor over one
    /// connection. Another header set is another client, with its headers.
    #[tokio::test]
    async fn adapters_configured_alike_share_one_client() {
        use std::sync::atomic::Ordering::SeqCst;
        let echo = axum::Router::new().route(
            "/",
            axum::routing::get(|h: axum::http::HeaderMap| async move { h.get("x-tenant").and_then(|v| v.to_str().ok()).unwrap_or("").to_string() }),
        );
        let (base, accepted) = crate::util::counting_vendor(echo).await;
        let set = |v: &str| -> HashMap<String, String> { [("x-tenant".to_string(), v.to_string())].into_iter().collect() };
        let timeout = std::time::Duration::from_secs(30);
        for _ in 0..2 {
            let got = api_client(timeout, &set("a")).get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
            assert_eq!(got, "a");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(accepted.load(SeqCst), 1, "two clients configured alike shared one connection");
        let got = api_client(timeout, &set("b")).get(format!("{base}/")).send().await.unwrap().text().await.unwrap();
        assert_eq!(got, "b", "another header set gets its own client, with its own headers");
        assert_eq!(accepted.load(SeqCst), 2);
    }

    /// The shared client's key covers header names and values, framed, so
    /// two different sets (a secret's value, a split moved between name and
    /// value) never share a client; the order of the set doesn't matter.
    #[test]
    fn the_header_digest_frames_names_and_values() {
        let set = |pairs: &[(&str, &str)]| -> HashMap<String, String> { pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        assert_ne!(headers_digest(&set(&[("k", "secret-1")])), headers_digest(&set(&[("k", "secret-2")])));
        assert_ne!(headers_digest(&set(&[("a", "bc")])), headers_digest(&set(&[("ab", "c")])));
        assert_ne!(headers_digest(&set(&[])), headers_digest(&set(&[("", "")])));
        assert_eq!(headers_digest(&set(&[("a", "1"), ("b", "2")])), headers_digest(&set(&[("b", "2"), ("a", "1")])));
    }

    #[test]
    fn check_extra_headers_refuses_invalid_and_framing_headers() {
        let one = |k: &str, v: &str| -> HashMap<String, String> { [(k.to_string(), v.to_string())].into_iter().collect() };
        assert!(check_extra_headers(&one("Helicone-Auth", "Bearer x")).is_ok());
        assert_eq!(check_extra_headers(&one("X-Title", "Café")), Ok(()));
        assert!(check_extra_headers(&HashMap::new()).is_ok());
        let twice = HashMap::from([("Helicone-Auth", "Bearer a"), ("helicone-auth", "Bearer b"), ("x-team", "growth")].map(|(k, v)| (k.to_string(), v.to_string())));
        assert_eq!(check_extra_headers(&twice).unwrap_err(), "extra header 'helicone-auth' is 'Helicone-Auth' again: send one of them");
        for (k, v) in [
            ("bad header", "x"),
            ("x-ok", "line\r\nbreak"),
            ("Host", "evil.example"),
            ("content-length", "5"),
            ("Transfer-Encoding", "chunked"),
            ("connection", "close"),
            ("keep-alive", "1"),
            ("upgrade", "h2c"),
            ("te", "trailers"),
            ("trailer", "x"),
            ("proxy-authorization", "Basic x"),
            ("proxy-connection", "close"),
        ] {
            let err = check_extra_headers(&one(k, v)).expect_err(k);
            assert!(err.contains(k.trim()), "{err} names {k}");
        }
    }
}
