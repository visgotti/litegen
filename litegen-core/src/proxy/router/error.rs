use super::*;

// ─── Proxy Error ────────────────────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("Model not found: {model}")]
    ModelNotFound { model: String },

    /// The provider has no usable credential: no instance at all, or the
    /// adapter's own verdict on the one it has (`detail`, e.g. Kling's "store
    /// a Kling API key instead").
    #[error("Provider not configured: {provider}{}", detail.as_ref().map(|d| format!(" ({d})")).unwrap_or_default())]
    ProviderNotConfigured { provider: String, detail: Option<String> },

    #[error("No deployments configured for model: {model}")]
    NoDeployments { model: String },

    /// No vendor of a route was called, and the request may work later: its
    /// deployments were skipped for different reasons (a breaker open, a
    /// provider missing), or one refused it after another was skipped.
    /// `last_error` says why each did not serve it.
    #[error("All deployments failed for model {model}{}", last_error.as_ref().map(|e| format!(": {e}")).unwrap_or_default())]
    AllDeploymentsFailed {
        model: String,
        last_error: Option<String>,
    },

    /// Every deployment of a route was skipped by its open circuit breaker,
    /// so nothing was asked (handlers review #5). The same request may work
    /// once the first of them closes, `retry_after_secs` from now.
    #[error("Every deployment of model {model} is cooling down after failures ({skipped}); retry in {retry_after_secs} s")]
    CoolingDown {
        model: String,
        retry_after_secs: u64,
        skipped: String,
    },

    /// The adapter refused the request before calling its vendor (E9): a
    /// combination the vendor can't make, a model it doesn't serve, a price
    /// it can't work out. The caller's to change; nothing was sent, so
    /// nothing was billed and an `Idempotency-Key` isn't spent.
    #[error("{message}")]
    Refused { model: String, provider: String, message: String },

    #[error("Provider {provider} error: {error}")]
    ProviderError {
        provider: String,
        error: String,
        retryable: bool,
    },

    /// The vendor's free preflight (3D doc §3B) failed: nothing was
    /// submitted, so nothing was billed.
    #[error("{provider} preflight failed: {error}")]
    PreflightFailed {
        provider: String,
        error: String,
        retryable: bool,
    },

    /// The vendor refused the request (its 4xx, PixelGenie L15): sending it
    /// unchanged again will not help.
    #[error("{provider} rejected the request for model {model}: {}{}", vendor.message, vendor_job_id.as_ref().map(|j| format!(" (vendor job {j})")).unwrap_or_default())]
    VendorRejected {
        model: String,
        provider: String,
        vendor: VendorError,
        vendor_job_id: Option<String>,
    },

    /// The vendor failed (a 5xx, a 429, or no answer at all): the same
    /// request may work later.
    #[error("{provider} failed for model {model}: {}{}", vendor.message, vendor_job_id.as_ref().map(|j| format!(" (vendor job {j})")).unwrap_or_default())]
    VendorFailed {
        model: String,
        provider: String,
        vendor: VendorError,
        vendor_job_id: Option<String>,
        /// Whether the same request may work later: by the vendor's status,
        /// or, with none, by the adapter's verdict; never once the vendor
        /// accepted the job.
        retryable: bool,
    },

    #[error("Internal error: {0}")]
    Internal(String),

    #[error("Not found: {0}")]
    NotFound(String),

    /// The vendor did not answer in time. Never re-sent: it may still run the
    /// job, and bill it. Carries the vendor's job id when it had accepted one.
    #[error("{} did not answer for model {model} in time{}", provider, vendor_job_id.as_ref().map(|j| format!(" (vendor job {j})")).unwrap_or_default())]
    VendorTimeout {
        model: String,
        provider: String,
        vendor_job_id: Option<String>,
    },
}

impl ProxyError {
    /// `provider` has no instance this request can use.
    pub fn not_configured(provider: &str) -> Self {
        Self::ProviderNotConfigured { provider: provider.to_string(), detail: None }
    }

    /// The provider whose deployment this error came from, when it names
    /// one. On a model route that is the deployment that failed, which need
    /// not be the model's own provider (handlers review #8).
    pub fn provider(&self) -> Option<&str> {
        match self {
            Self::ProviderNotConfigured { provider, .. }
            | Self::Refused { provider, .. }
            | Self::ProviderError { provider, .. }
            | Self::PreflightFailed { provider, .. }
            | Self::VendorRejected { provider, .. }
            | Self::VendorFailed { provider, .. }
            | Self::VendorTimeout { provider, .. } => Some(provider),
            _ => None,
        }
    }

    /// The error as a record a tenant can read keeps it (a failed request's
    /// log row and error artifact, `/v1/logs`): its own text, except an
    /// internal error's, which can carry a panic's (its file, line and
    /// message). That one is kept as "internal server error", as the answer
    /// says it; the server log has the detail (handlers review #7, the
    /// SEC-DBERR class).
    pub fn logged_message(&self) -> String {
        match self {
            Self::Internal(_) => "internal server error".to_string(),
            other => other.to_string(),
        }
    }

    pub fn status_code(&self) -> u16 {
        match self {
            Self::ModelNotFound { .. } => 404,
            // The model's provider has no usable credential (no per-app BYO key and
            // no platform default): a configuration problem, not a transient outage,
            // so not retryable. The documented BYO answer (README), the same 400
            // the handlers give when they notice it first (E8).
            Self::ProviderNotConfigured { .. } | Self::Refused { .. } => 400,
            Self::NoDeployments { .. } | Self::CoolingDown { .. } => 503,
            Self::AllDeploymentsFailed { .. } => 502,
            Self::ProviderError { retryable, .. } | Self::PreflightFailed { retryable, .. } => {
                if *retryable { 502 } else { 400 }
            }
            Self::Internal(_) => 500,
            Self::NotFound(_) => 404,
            Self::VendorTimeout { .. } => 504,
            // Its refusal of litegen's own credential is not the caller's to fix.
            Self::VendorRejected { vendor, .. } if matches!(vendor.status, Some(401 | 403)) => 424,
            Self::VendorRejected { .. } => 400,
            Self::VendorFailed { vendor, .. } if vendor.status == Some(429) => 429,
            Self::VendorFailed { .. } => 502,
        }
    }

    /// Whether the same request may work if sent again (PixelGenie L15) —
    /// never once the vendor accepted a job, which may still run and bill.
    pub fn retryable(&self) -> bool {
        match self {
            Self::VendorTimeout { vendor_job_id, .. } => vendor_job_id.is_none(),
            Self::VendorFailed { retryable, .. } => *retryable,
            Self::VendorRejected { .. } => false,
            Self::ProviderError { retryable, .. } | Self::PreflightFailed { retryable, .. } => *retryable,
            Self::NoDeployments { .. } | Self::AllDeploymentsFailed { .. } | Self::CoolingDown { .. } | Self::Internal(_) => true,
            Self::ModelNotFound { .. } | Self::ProviderNotConfigured { .. } | Self::Refused { .. } | Self::NotFound(_) => false,
        }
    }

    /// How many seconds until the same request may work, when litegen knows
    /// (`Retry-After`): a route whose every breaker is open.
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::CoolingDown { retry_after_secs, .. } => Some(*retry_after_secs),
            _ => None,
        }
    }

    /// Whether this failure happened after a vendor was called — i.e. whether
    /// the vendor may have done (and billed) work. An `Idempotency-Key`
    /// records such an outcome; a refusal before any vendor call does not
    /// spend the key.
    pub fn reached_vendor(&self) -> bool {
        match self {
            Self::ModelNotFound { .. } | Self::ProviderNotConfigured { .. } | Self::NoDeployments { .. } => false,
            // The adapter's own verdict, before anything was sent (E9).
            Self::Refused { .. } => false,
            // Built only when no vendor was called: deployments skipped (a
            // breaker open, a provider missing) or refused before any call.
            Self::AllDeploymentsFailed { .. } | Self::CoolingDown { .. } | Self::PreflightFailed { .. } => false,
            Self::ProviderError { .. }
            | Self::VendorTimeout { .. }
            | Self::VendorRejected { .. }
            | Self::VendorFailed { .. } => true,
            Self::Internal(_) | Self::NotFound(_) => false,
        }
    }
}

impl VendorError {
    pub(super) fn from_provider(err: &ProviderError) -> Self {
        let (status, body, fallback) = match err {
            ProviderError::RequestFailed { status_code, provider_error, message, .. } => (*status_code, provider_error.clone(), message.clone()),
            ProviderError::RateLimited { provider_error, message, .. } => (Some(429), provider_error.clone(), message.clone()),
            other => (None, None, other.to_string()),
        };
        let body = body.unwrap_or(serde_json::Value::Null);
        let text = |v: &serde_json::Value| match v {
            serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        let first_detail = &body["detail"][0];
        let code = [&body["error"]["code"], &body["error"]["type"], &first_detail["type"], &body["code"], &body["error_code"], &body["type"]]
            .into_iter()
            .find_map(text)
            .filter(|c| c != "0");
        let message = [&body["error"]["message"], &first_detail["msg"], &body["detail"], &body["message"], &body["msg"], &body["error"]]
            .into_iter()
            .find_map(text)
            .unwrap_or(fallback);
        Self { status, code, message }
    }

    /// Whether the same request may work later: no answer, a 5xx, or a 429.
    pub fn retryable(&self) -> bool {
        self.status.is_none_or(|s| s >= 500 || s == 429 || s == 408)
    }
}

/// The error a caller sees once every attempt has failed (PixelGenie L15): a
/// vendor's 4xx is its refusal, a 5xx or a dropped connection its failure, a
/// timeout a timeout. The adapter's own refusal before any call (E9) is the
/// caller's to fix, [`ProxyError::Refused`], or the provider's missing
/// credential, [`ProxyError::ProviderNotConfigured`] with the adapter's
/// advice: neither reached a vendor. Once the vendor took a job, though, any
/// error is a vendor attempt that names it: the job may still bill.
pub(super) fn failure(model: &str, provider: &str, last: Option<ProviderError>, vendor_job_id: Option<String>) -> ProxyError {
    let Some(err) = last else {
        return ProxyError::AllDeploymentsFailed { model: model.to_string(), last_error: None };
    };
    let (model, provider) = (model.to_string(), provider.to_string());
    if err.before_any_call() && vendor_job_id.is_none() {
        return match err {
            ProviderError::NotConfigured(detail) => ProxyError::ProviderNotConfigured { provider, detail: Some(detail) },
            ProviderError::InvalidRequest(message) => ProxyError::Refused { model, provider, message },
            other => ProxyError::Refused { model, provider, message: other.to_string() },
        };
    }
    match &err {
        ProviderError::Timeout { .. } => ProxyError::VendorTimeout { model, provider, vendor_job_id },
        ProviderError::RequestFailed { status_code: Some(s), .. } if (400..500).contains(s) && !matches!(s, 408 | 429) => {
            ProxyError::VendorRejected { model, provider, vendor: VendorError::from_provider(&err), vendor_job_id }
        }
        ProviderError::RequestFailed { .. } | ProviderError::RateLimited { .. } => {
            let vendor = VendorError::from_provider(&err);
            // A status says; with none (a moderation verdict, a task that
            // failed) the adapter's own verdict does. A job the vendor took
            // may still run and bill, so it is never one to send again.
            let retryable = vendor_job_id.is_none() && if vendor.status.is_some() { vendor.retryable() } else { err.is_retryable() };
            ProxyError::VendorFailed { model, provider, vendor, vendor_job_id, retryable }
        }
        _ => ProxyError::ProviderError { provider, error: with_vendor_job(err.to_string(), vendor_job_id), retryable: false },
    }
}

/// Whether a failed vendor attempt may be sent again, to the same deployment
/// or the next one (PixelGenie L1).
///
/// Never after a timeout: dropping the future withdraws nothing, and the
/// vendor may still run and bill the job. Never once the vendor accepted the
/// job, which an adapter that polls says by recording its id
/// ([`crate::providers::VendorJobSink`]): a failure from then on is a broken
/// poll, not a rejected submit. Otherwise, whatever the provider error says.
pub(super) fn may_resend(err: &ProviderError, vendor_accepted: bool) -> bool {
    err.is_retryable() && !vendor_accepted && !matches!(err, ProviderError::Timeout { .. })
}

/// How long to wait before retry `retry` (counted from 1) of a call that
/// failed with `err` (`docs/gateway-settings.md`): a random share (`jitter`,
/// 0 to 1) of `min(max_backoff, backoff · 2^(retry−1))`, "full jitter", and
/// never less than the vendor's `Retry-After`. `None`: don't retry, as the
/// vendor asked for longer than the longest wait; the caller backs off
/// instead of litegen holding the request open.
pub(super) fn retry_delay(retry: u32, err: &ProviderError, settings: &crate::management::settings::RetrySettings, jitter: f64) -> Option<std::time::Duration> {
    let doubling = 2u32.saturating_pow(retry.saturating_sub(1).min(31));
    let cap = settings.backoff.saturating_mul(doubling).min(settings.max_backoff);
    let wait = cap.mul_f64(jitter.clamp(0.0, 1.0));
    match err {
        ProviderError::RateLimited { retry_after_ms, .. } => {
            let floor = std::time::Duration::from_millis(*retry_after_ms);
            (floor <= settings.max_backoff).then(|| wait.max(floor))
        }
        _ => Some(wait),
    }
}

/// What a route's deployments did, for the error a caller sees when none
/// made the result (E9): which were passed over and why, the last failure
/// that reached a vendor, and the last refusal before any call.
#[derive(Default)]
pub(super) struct Attempts {
    skipped: Vec<(String, Skip)>,
    last_reached: Option<(String, ProviderError)>,
    last_refused: Option<(String, ProviderError)>,
}

/// Why a route's deployment was passed over without a vendor call.
pub(super) enum Skip {
    /// Its breaker is open, for this much longer.
    Open(std::time::Duration),
    /// Its provider has no instance this request can use, or its adapter
    /// found the credential unusable, with the adapter's advice (E9).
    NotConfigured(Option<String>),
}

impl Attempts {
    /// `provider`'s breaker is open, for `left` more.
    pub(super) fn skipped_open(&mut self, provider: &str, left: std::time::Duration) {
        self.skipped.push((provider.to_string(), Skip::Open(left)));
    }

    /// `provider` has no instance this request can use.
    pub(super) fn skipped_unconfigured(&mut self, provider: &str) {
        self.skipped.push((provider.to_string(), Skip::NotConfigured(None)));
    }

    pub(super) fn failed(&mut self, provider: &str, err: ProviderError) {
        // An adapter that finds no usable credential says what the registry
        // says when it has no instance: the deployment is not configured
        // (E8: one condition, one answer).
        if let ProviderError::NotConfigured(advice) = err {
            self.skipped.push((provider.to_string(), Skip::NotConfigured(Some(advice))));
            return;
        }
        let slot = if err.before_any_call() { &mut self.last_refused } else { &mut self.last_reached };
        *slot = Some((provider.to_string(), err));
    }

    /// The answer when no deployment made the result (E9, handlers review
    /// #4 and #5):
    /// - a vendor attempt wins: it may have billed, so the caller's key must
    ///   record it;
    /// - with nothing passed over, the last refusal: the caller's to fix;
    /// - every deployment not configured: what a direct request to its
    ///   provider answers, the 400 `provider_not_configured`;
    /// - every deployment's breaker open: a retryable 503 for when the first
    ///   one closes (`Retry-After`);
    /// - any other mix (both kinds of skip, or a refusal after a skip, which
    ///   the skipped deployment may serve once its breaker closes): a
    ///   retryable 502 that names why each deployment did not serve it.
    ///
    /// None of these but the first reached a vendor.
    pub(super) fn into_error(self, model: &str) -> ProxyError {
        if let Some((provider, err)) = self.last_reached {
            return failure(model, &provider, Some(err), None);
        }
        if self.skipped.is_empty() {
            return match self.last_refused {
                Some((provider, err)) => failure(model, &provider, Some(err), None),
                None => ProxyError::AllDeploymentsFailed { model: model.to_string(), last_error: None },
            };
        }
        let named = self
            .skipped
            .iter()
            .map(|(provider, skip)| skip.named(provider))
            .chain(self.last_refused.iter().map(|(provider, err)| format!("{provider}: {err}")))
            .collect::<Vec<_>>()
            .join("; ");
        if self.last_refused.is_none() {
            if self.skipped.iter().all(|(_, skip)| matches!(skip, Skip::NotConfigured(_))) {
                return not_configured_route(model, self.skipped);
            }
            let open: Option<Vec<std::time::Duration>> =
                self.skipped.iter().map(|(_, skip)| if let Skip::Open(left) = skip { Some(*left) } else { None }).collect();
            if let Some(shortest) = open.and_then(|lefts| lefts.into_iter().min()) {
                let retry_after_secs = u64::try_from(shortest.as_millis()).unwrap_or(u64::MAX).div_ceil(1000).max(1);
                return ProxyError::CoolingDown { model: model.to_string(), retry_after_secs, skipped: named };
            }
        }
        ProxyError::AllDeploymentsFailed { model: model.to_string(), last_error: Some(named) }
    }
}

impl Skip {
    /// `provider: why`, as an error names a passed-over deployment.
    fn named(&self, provider: &str) -> String {
        match self {
            Skip::Open(_) => format!("{provider}: circuit open"),
            Skip::NotConfigured(Some(advice)) if advice != provider => format!("{provider}: not configured ({advice})"),
            Skip::NotConfigured(_) => format!("{provider}: not configured"),
        }
    }
}

/// A route none of whose deployments is configured answers as a direct
/// request to its provider would (handlers review #5): 400
/// `provider_not_configured`, naming the first deployment's provider and its
/// adapter's advice when it is the only one, and every provider when there
/// are several. `skipped` holds only [`Skip::NotConfigured`], at least one.
pub(super) fn not_configured_route(model: &str, skipped: Vec<(String, Skip)>) -> ProxyError {
    let mut providers: Vec<String> = Vec::new();
    let mut advice = None;
    for (provider, skip) in skipped {
        if let Skip::NotConfigured(Some(a)) = skip {
            advice.get_or_insert(a);
        }
        if !providers.contains(&provider) {
            providers.push(provider);
        }
    }
    let detail = match providers.len() {
        0 | 1 => advice,
        _ => Some(format!(
            "no deployment of model {model}'s route is configured ({}); add a provider credential in the dashboard",
            providers.join(", ")
        )),
    };
    ProxyError::ProviderNotConfigured { provider: providers.into_iter().next().unwrap_or_default(), detail }
}

/// `last_error`'s text, naming the vendor job when one was accepted.
fn with_vendor_job(error: String, vendor_job_id: Option<String>) -> String {
    match vendor_job_id {
        Some(j) => format!("{error} (vendor job {j})"),
        None => error,
    }
}
