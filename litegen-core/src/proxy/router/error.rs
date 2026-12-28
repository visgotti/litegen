use super::*;
use crate::providers::{KeyTrouble, Made};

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

    /// No vendor of a route was called, and the request may work later: its
    /// deployments were skipped for different reasons (a breaker open, a
    /// provider missing), or one refused it after another was skipped.
    /// `last_error` says why each did not serve it.
    #[error("All deployments failed for model {model}{}", last_error.as_ref().map(|e| format!(": {e}")).unwrap_or_default())]
    AllDeploymentsFailed {
        model: String,
        last_error: Option<String>,
    },

    /// Every vendor the request may go to is being left alone for now, so
    /// nothing was asked (handlers review #5). The same request may work once
    /// the first of them may be asked again, `retry_after_secs` from now.
    #[error("Model {model} can't be served right now ({skipped}); retry in {retry_after_secs} s")]
    CoolingDown {
        model: String,
        retry_after_secs: u64,
        skipped: String,
        why: LeftAlone,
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
        /// What it made of the work, and bills ([`ProxyError::made`]).
        made: Made,
    },

    /// The vendor's free preflight (3D doc §3B) failed: nothing was
    /// submitted, so nothing was billed.
    #[error("{provider} preflight failed: {error}")]
    PreflightFailed {
        provider: String,
        error: String,
        retryable: bool,
    },

    /// The vendor refused the request (its 4xx, PixelGenie L15), or the account
    /// it came on: sending it unchanged again will not help.
    #[error("{provider} rejected the request for model {model}: {}{}", vendor.message, vendor_job_id.as_ref().map(|j| format!(" (vendor job {j})")).unwrap_or_default())]
    VendorRejected {
        model: String,
        provider: String,
        vendor: VendorError,
        vendor_job_id: Option<String>,
        /// What it made of the work, and bills ([`ProxyError::made`]).
        made: Made,
        /// The account, when that is what it refused.
        account: Option<Account>,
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
        /// What it made of the work, and bills ([`ProxyError::made`]).
        made: Made,
        /// The account, when that was sent all it takes for now.
        account: Option<Account>,
        /// How long the vendor asked to be left alone.
        retry_after_secs: Option<u64>,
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

/// The account at a vendor that a call went out on, and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub trouble: KeyTrouble,
    pub on: OnKey,
}

/// Whose key a call went out on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnKey {
    /// One of the gateway's own. Which, is its operator's to know.
    Gateways,
    /// One that the caller's organization saved, by its label or its last characters.
    Saved(String),
}

/// Why every vendor a request may go to is being left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftAlone {
    /// They kept failing: a circuit breaker is open.
    Failing,
    /// Each was sent as many requests as the route allows a minute.
    AtTheirLimits,
    /// Redis, which counts those requests, doesn't answer, and this gateway
    /// refuses what it can't count.
    Uncounted,
    /// The row a deployment runs needs a copy of the request's images of its
    /// own, and litegen holds as much as it can.
    NoRoom,
    /// The same, and the store that has them, or is to keep one for its
    /// vendor, doesn't answer.
    Unreadable,
    /// The same, and a hook that has to allow one of them failed.
    HookFailed,
}

impl LeftAlone {
    pub fn code(self) -> &'static str {
        match self {
            Self::Failing => "circuit_open",
            Self::AtTheirLimits => "route_rate_limited",
            Self::Uncounted => "rate_limit_unverifiable",
            Self::NoRoom => "server_at_capacity",
            Self::Unreadable => "source_unavailable",
            Self::HookFailed => "hook_failed",
        }
    }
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

    /// The error as its caller reads it, in the answer and in every record a
    /// tenant can read (a failed request's log row and error artifact,
    /// `/v1/logs`): its own text, except an internal error's, which can carry a
    /// panic's (its file, line and message). That one is kept as "internal
    /// server error", as the answer says it; the server log has the detail
    /// (handlers review #7, the SEC-DBERR class).
    ///
    /// Of a key that their organization saved it says which one that was:
    /// somebody who put another into the environment sees no other sign that it
    /// isn't the one in use. The server's log prints the error's own text, which
    /// has no word of it, since that key may be a customer's.
    pub fn logged_message(&self) -> String {
        if let Self::Internal(_) = self {
            return "internal server error".to_string();
        }
        let mut said = self.to_string();
        if let Some(OnKey::Saved(key)) = self.account().map(|account| &account.on) {
            said.truncate(said.trim_end_matches('.').len());
            said.push_str(". The request ran on the key saved under Providers");
            if !key.is_empty() {
                said.push_str(&format!(" ({key})"));
            }
        }
        said
    }

    /// The level the log says it at, by whose matter it is: its caller's own (they asked for what can't be had, or what the
    /// vendor won't make), a vendor's or that of the gateway's account there, or a fault of litegen's.
    pub fn log_level(&self) -> tracing::Level {
        match self {
            Self::ModelNotFound { .. } | Self::Refused { .. } | Self::NotFound(_) => tracing::Level::INFO,
            Self::VendorRejected { vendor, account: None, .. } if !matches!(vendor.status, Some(401..=403)) => tracing::Level::INFO,
            Self::Internal(_) => tracing::Level::ERROR,
            _ => tracing::Level::WARN,
        }
    }

    /// What an answer calls it (`docs/errors.md`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::ModelNotFound { .. } => "model_not_found",
            Self::ProviderNotConfigured { .. } => "provider_not_configured",
            Self::Refused { .. } => "request_unsupported",
            Self::CoolingDown { why, .. } => why.code(),
            Self::AllDeploymentsFailed { .. } | Self::ProviderError { .. } | Self::PreflightFailed { .. } => "provider_error",
            Self::VendorRejected { .. } => "vendor_rejected",
            Self::VendorFailed { .. } => "vendor_error",
            Self::VendorTimeout { .. } => "vendor_timeout",
            Self::NotFound(_) => "generation_not_found",
            Self::Internal(_) => "internal_error",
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
            Self::CoolingDown { .. } => 503,
            Self::AllDeploymentsFailed { .. } => 502,
            Self::ProviderError { retryable, .. } | Self::PreflightFailed { retryable, .. } => {
                if *retryable { 502 } else { 400 }
            }
            Self::Internal(_) => 500,
            Self::NotFound(_) => 404,
            Self::VendorTimeout { .. } => 504,
            // Its refusal of the account it was called on is not the caller's to fix.
            Self::VendorRejected { account: Some(_), .. } => 424,
            Self::VendorRejected { vendor, .. } if matches!(vendor.status, Some(401 | 403)) => 424,
            Self::VendorRejected { .. } => 400,
            Self::VendorFailed { account: Some(_), .. } => 429,
            Self::VendorFailed { vendor, .. } if vendor.status == Some(429) => 429,
            Self::VendorFailed { .. } => 502,
        }
    }

    /// Whether the same request may work if it is sent again (PixelGenie L15).
    /// Never where the vendor may have made, or be making, what was asked for:
    /// it bills that, and would bill it twice. After a timeout nobody knows, with
    /// a job's id or without one.
    pub fn retryable(&self) -> bool {
        match self {
            Self::VendorTimeout { .. } | Self::Internal(_) => false,
            Self::VendorFailed { retryable, .. } => *retryable,
            Self::VendorRejected { .. } => false,
            Self::ProviderError { retryable, .. } | Self::PreflightFailed { retryable, .. } => *retryable,
            Self::AllDeploymentsFailed { .. } | Self::CoolingDown { .. } => true,
            Self::ModelNotFound { .. } | Self::ProviderNotConfigured { .. } | Self::Refused { .. } | Self::NotFound(_) => false,
        }
    }

    /// How many seconds until the same request may work, when litegen knows
    /// (`Retry-After`): every vendor it may go to is being left alone, or the
    /// last one asked for that.
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::CoolingDown { retry_after_secs, .. } => Some(*retry_after_secs),
            Self::VendorFailed { retry_after_secs, .. } => *retry_after_secs,
            _ => None,
        }
    }

    /// The account at the vendor whose trouble this is, if it is one's.
    pub fn account(&self) -> Option<&Account> {
        match self {
            Self::VendorRejected { account, .. } | Self::VendorFailed { account, .. } => account.as_ref(),
            _ => None,
        }
    }

    /// This, of a call that went out on that key.
    pub(super) fn on(mut self, key: OnKey) -> Self {
        if let Self::VendorRejected { account: Some(account), .. } | Self::VendorFailed { account: Some(account), .. } = &mut self {
            account.on = key;
        }
        self
    }

    /// This as one of the gateway's customers may read it, where it is about the
    /// gateway's own account at a vendor: whose that is, what it has left and
    /// what it may do is its operator's to know. `None`: as it is.
    pub fn for_a_customer(&self) -> Option<Self> {
        let trouble = self.account().filter(|account| account.on == OnKey::Gateways)?.trouble;
        let told = |provider: &str, vendor: &VendorError| VendorError {
            status: vendor.status,
            code: None,
            message: match trouble {
                KeyTrouble::Busy => format!("the gateway's account at {provider} takes no more requests for now"),
                KeyTrouble::NotAllowed => format!("the gateway's account at {provider} can't use this model; its operator has to see to it"),
                KeyTrouble::Refused | KeyTrouble::NoCredit => format!("the gateway's account at {provider} can't be used now; its operator has to see to it"),
            },
        };
        match self {
            Self::VendorRejected { model, provider, vendor, vendor_job_id, made, account } => Some(Self::VendorRejected {
                model: model.clone(),
                provider: provider.clone(),
                vendor: told(provider, vendor),
                vendor_job_id: vendor_job_id.clone(),
                made: *made,
                account: account.clone(),
            }),
            Self::VendorFailed { model, provider, vendor, vendor_job_id, retryable, made, account, retry_after_secs } => Some(Self::VendorFailed {
                model: model.clone(),
                provider: provider.clone(),
                vendor: told(provider, vendor),
                vendor_job_id: vendor_job_id.clone(),
                retryable: *retryable,
                made: *made,
                account: account.clone(),
                retry_after_secs: *retry_after_secs,
            }),
            _ => None,
        }
    }

    /// What a vendor made of the request this ended, though nobody got it: it
    /// bills what it made, and the caller isn't charged.
    pub fn made(&self) -> Made {
        match self {
            Self::VendorTimeout { .. } => Made::Maybe,
            Self::ProviderError { made, .. } | Self::VendorRejected { made, .. } | Self::VendorFailed { made, .. } => *made,
            // litegen stopped at what a vendor had handed over.
            Self::Internal(_) => Made::Maybe,
            // No vendor was asked, or only what is free.
            Self::ModelNotFound { .. }
            | Self::ProviderNotConfigured { .. }
            | Self::AllDeploymentsFailed { .. }
            | Self::CoolingDown { .. }
            | Self::Refused { .. }
            | Self::PreflightFailed { .. }
            | Self::NotFound(_) => Made::Nothing,
        }
    }

    /// Whether an `Idempotency-Key` keeps this answer and plays it back: the
    /// vendor said no to the request itself, or may have made something of it. A
    /// refusal before any vendor was called doesn't spend the key, and neither does
    /// a failure that may pass and of which the vendor made nothing: whoever sends
    /// the request again with its key, as they are told to, gets another try. So
    /// does one that was refused for its account, once that is put right.
    pub fn is_the_last_word(&self) -> bool {
        let may_be_sent_again = self.retryable() || self.account().is_some();
        self.reached_vendor() && !(may_be_sent_again && self.made() == Made::Nothing)
    }

    /// Whether this failure happened after a vendor was called — i.e. whether
    /// the vendor may have done (and billed) work.
    pub fn reached_vendor(&self) -> bool {
        match self {
            Self::ModelNotFound { .. } | Self::ProviderNotConfigured { .. } => false,
            // The adapter's own verdict, before anything was sent (E9).
            Self::Refused { .. } => false,
            // Built only when no vendor was called: deployments skipped (a
            // breaker open, a provider missing) or refused before any call.
            Self::AllDeploymentsFailed { .. } | Self::CoolingDown { .. } | Self::PreflightFailed { .. } => false,
            Self::ProviderError { .. }
            | Self::VendorTimeout { .. }
            | Self::VendorRejected { .. }
            | Self::VendorFailed { .. } => true,
            // litegen stopped at what a vendor had handed over.
            Self::Internal(_) => true,
            Self::NotFound(_) => false,
        }
    }
}

impl VendorError {
    pub(super) fn from_provider(err: &ProviderError) -> Self {
        let (status, body, fallback) = match err {
            ProviderError::RequestFailed { status_code, provider_error, message, .. } => (*status_code, provider_error.clone(), message.clone()),
            ProviderError::RateLimited { provider_error, message, .. } => (Some(429), provider_error.clone(), message.clone()),
            ProviderError::Verdict { status_code, provider_error, message } => (*status_code, provider_error.clone(), message.clone()),
            ProviderError::Lost { provider_error, message, .. } => (None, provider_error.clone(), message.clone()),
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
/// timeout a timeout. What it says of the account that it was called on
/// ([`KeyTrouble`]) is its refusal too, whatever the status, unless that passes
/// by itself. The adapter's own refusal before any call (E9) is the
/// caller's to fix, [`ProxyError::Refused`], or the provider's missing
/// credential, [`ProxyError::ProviderNotConfigured`] with the adapter's
/// advice: neither reached a vendor. Once the vendor had `taken` the work,
/// though, any error is a vendor attempt, which names the job when there is one
/// (`vendor_job_id`): it may still bill.
pub(super) fn failure(model: &str, provider: &str, last: Option<ProviderError>, vendor_job_id: Option<String>, taken: bool) -> ProxyError {
    let Some(err) = last else {
        return ProxyError::AllDeploymentsFailed { model: model.to_string(), last_error: None };
    };
    let (model, provider) = (model.to_string(), provider.to_string());
    let taken = taken || vendor_job_id.is_some();
    if err.before_any_call() && !taken {
        return match err {
            ProviderError::NotConfigured(detail) => ProxyError::ProviderNotConfigured { provider, detail: Some(detail) },
            ProviderError::InvalidRequest(message) => ProxyError::Refused { model, provider, message },
            other => ProxyError::Refused { model, provider, message: other.to_string() },
        };
    }
    let made = err.made(taken);
    // Whose it is, whoever knows says ([`ProxyError::on`]).
    let account = KeyTrouble::of(&provider, &err).filter(|_| !taken).map(|trouble| Account { trouble, on: OnKey::Gateways });
    match &err {
        ProviderError::Timeout { .. } => ProxyError::VendorTimeout { model, provider, vendor_job_id },
        _ if account.as_ref().is_some_and(|account| !account.trouble.passes()) => {
            ProxyError::VendorRejected { model, provider, vendor: VendorError::from_provider(&err), vendor_job_id, made, account }
        }
        ProviderError::RequestFailed { status_code: Some(s), .. } | ProviderError::Verdict { status_code: Some(s), .. }
            if account.is_none() && (400..500).contains(s) && !matches!(s, 408 | 429) =>
        {
            ProxyError::VendorRejected { model, provider, vendor: VendorError::from_provider(&err), vendor_job_id, made, account }
        }
        ProviderError::RequestFailed { .. } | ProviderError::RateLimited { .. } | ProviderError::Verdict { .. } | ProviderError::Lost { .. } => {
            let vendor = VendorError::from_provider(&err);
            // A status says; with none (a moderation verdict, a task that
            // failed) the adapter's own verdict does. Work the vendor took
            // may still run and bill, so it is never one to send again.
            let passes = account.is_some() || if vendor.status.is_some() { vendor.retryable() } else { err.is_retryable() };
            let retryable = !taken && passes;
            let retry_after_secs = match &err {
                ProviderError::RateLimited { retry_after_ms, .. } if retryable => Some(retry_after_ms.div_ceil(1000).max(1)),
                _ => None,
            };
            ProxyError::VendorFailed { model, provider, vendor, vendor_job_id, retryable, made, account, retry_after_secs }
        }
        _ => ProxyError::ProviderError { provider, error: with_vendor_job(err.to_string(), vendor_job_id), retryable: false, made },
    }
}

/// Whether a failed vendor attempt may be sent again, to the same deployment
/// or the next one (PixelGenie L1).
///
/// Never after a timeout or a lost answer: dropping the future withdraws
/// nothing, and the vendor may still run and bill the job. Never once the vendor accepted the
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

/// What the deployments a request may go to did, for the error its caller sees
/// when none made the result (E9): which were passed over and why, the last
/// failure that reached a vendor, and the last refusal before any call.
#[derive(Default)]
pub(super) struct Attempts {
    skipped: Vec<(String, Skip)>,
    /// With the job its vendor had taken, if it had one, and the key it went
    /// out on.
    last_reached: Option<(String, ProviderError, Option<String>, OnKey)>,
    last_refused: Option<(String, ProviderError)>,
}

/// Why a deployment was passed over without a vendor call.
pub(super) enum Skip {
    /// Its breaker is open, for this much longer.
    Open(std::time::Duration),
    /// It was sent as many requests as its route allows a minute. The next may
    /// go in this long.
    AtItsLimit(std::time::Duration),
    /// It has such a limit, and nobody can say how much of it is left.
    Uncounted,
    /// Its provider has no instance this request can use, or its adapter
    /// found the credential unusable, with the adapter's advice (E9).
    NotConfigured(Option<String>),
    /// The row it runs can't make what was asked for, and why. No wait and no
    /// credential changes that.
    CannotRun(String),
    /// What the row it runs needs of the request isn't to be had just now, and
    /// why: a moment later it may be.
    NotReadyNow(LeftAlone, String),
}

impl From<NotReady> for Skip {
    fn from(why: NotReady) -> Self {
        match why {
            NotReady::Ever(why) => Skip::CannotRun(why),
            NotReady::Now(what, why) => Skip::NotReadyNow(what, why),
        }
    }
}

impl Attempts {
    /// `provider`'s deployment was passed over.
    pub(super) fn passed_over(&mut self, provider: &str, why: Skip) {
        self.skipped.push((provider.to_string(), why));
    }

    /// `provider`'s deployment failed with `err`: its adapter's own refusal, or
    /// its vendor's word, on `job` if it had taken one, that nothing was made.
    pub(super) fn failed(&mut self, provider: &str, err: ProviderError, job: Option<String>) {
        self.failed_on(OnKey::Gateways, provider, err, job);
    }

    /// [`failed`](Self::failed), of a call that went out on the key `on`.
    pub(super) fn failed_on(&mut self, on: OnKey, provider: &str, err: ProviderError, job: Option<String>) {
        // An adapter that finds no usable credential says what the registry
        // says when it has no instance: the deployment is not configured
        // (E8: one condition, one answer).
        if let ProviderError::NotConfigured(advice) = err {
            self.skipped.push((provider.to_string(), Skip::NotConfigured(Some(advice))));
            return;
        }
        if err.before_any_call() {
            self.last_refused = Some((provider.to_string(), err));
        } else {
            self.last_reached = Some((provider.to_string(), err, job, on));
        }
    }

    /// The answer when no deployment made the result (E9, handlers review
    /// #4 and #5):
    /// - a vendor attempt wins: it may have billed, so the caller's key must
    ///   record it;
    /// - a deployment whose row can't make what was asked for never will, so
    ///   the others decide. With none left, that or the last refusal is the
    ///   caller's to fix;
    /// - the others not configured: what a direct request to its provider
    ///   answers, the 400 `provider_not_configured`;
    /// - the others left alone for now ([`LeftAlone`]): a retryable 503 for when
    ///   the first may be asked again (`Retry-After`);
    /// - a refusal, and the others not configured: that refusal, which names
    ///   them, since no wait changes either;
    /// - any other mix (one left alone and one not configured, or a refusal
    ///   after one was left alone, which may serve the request later): a
    ///   retryable 502 that names why each deployment did not serve it.
    ///
    /// None of these but the first reached a vendor.
    pub(super) fn into_error(self, model: &str) -> ProxyError {
        if let Some((provider, err, job, on)) = self.last_reached {
            return failure(model, &provider, Some(err), job, false).on(on);
        }
        let named = self
            .skipped
            .iter()
            .map(|(provider, skip)| skip.named(provider))
            .chain(self.last_refused.iter().map(|(provider, err)| format!("{provider}: {err}")))
            .collect::<Vec<_>>()
            .join("; ");
        let could_run: Vec<&Skip> = self.skipped.iter().map(|(_, skip)| skip).filter(|skip| !matches!(skip, Skip::CannotRun(_))).collect();
        if could_run.is_empty() {
            return match (self.last_refused, self.skipped.into_iter().next()) {
                (Some((provider, err)), _) => failure(model, &provider, Some(err), None, false),
                (None, Some((provider, _))) => ProxyError::Refused { model: model.to_string(), provider, message: format!("no vendor of model {model} can make this: {named}") },
                (None, None) => ProxyError::AllDeploymentsFailed { model: model.to_string(), last_error: None },
            };
        }
        if self.last_refused.is_none() {
            if could_run.iter().all(|skip| matches!(skip, Skip::NotConfigured(_))) {
                let missing = self.skipped.into_iter().filter(|(_, skip)| matches!(skip, Skip::NotConfigured(_))).collect();
                return not_configured_route(model, missing);
            }
            let waits: Option<Vec<std::time::Duration>> = could_run.iter().map(|skip| skip.wait()).collect();
            if let Some(shortest) = waits.and_then(|lefts| lefts.into_iter().min()) {
                let retry_after_secs = u64::try_from(shortest.as_millis()).unwrap_or(u64::MAX).div_ceil(1000).max(1);
                // One that isn't ready may be asked first of all.
                let not_ready = could_run.iter().find_map(|skip| if let Skip::NotReadyNow(what, _) = skip { Some(*what) } else { None });
                let limits_only = could_run.iter().all(|skip| matches!(skip, Skip::AtItsLimit(_) | Skip::Uncounted));
                let uncounted = could_run.iter().any(|skip| matches!(skip, Skip::Uncounted));
                let why = not_ready.unwrap_or(match (limits_only, uncounted) {
                    (true, true) => LeftAlone::Uncounted,
                    (true, false) => LeftAlone::AtTheirLimits,
                    (false, _) => LeftAlone::Failing,
                });
                return ProxyError::CoolingDown { model: model.to_string(), retry_after_secs, skipped: named, why };
            }
        }
        if let Some((provider, _)) = self.last_refused.filter(|_| could_run.iter().all(|skip| skip.wait().is_none())) {
            return ProxyError::Refused { model: model.to_string(), provider, message: format!("no vendor of model {model} can make this: {named}") };
        }
        ProxyError::AllDeploymentsFailed { model: model.to_string(), last_error: Some(named) }
    }
}

impl Skip {
    /// `provider: why`, as an error names a passed-over deployment.
    pub(super) fn named(&self, provider: &str) -> String {
        match self {
            Skip::Open(_) => format!("{provider}: circuit open"),
            Skip::AtItsLimit(_) => format!("{provider}: at its route's requests a minute"),
            Skip::Uncounted => format!("{provider}: its route's requests a minute can't be counted just now"),
            Skip::CannotRun(why) | Skip::NotReadyNow(_, why) => format!("{provider}: {why}"),
            Skip::NotConfigured(Some(advice)) if advice != provider => format!("{provider}: not configured ({advice})"),
            Skip::NotConfigured(_) => format!("{provider}: not configured"),
        }
    }

    /// How long until the deployment may be asked, when only that is wrong.
    fn wait(&self) -> Option<std::time::Duration> {
        match self {
            Skip::Open(left) | Skip::AtItsLimit(left) => Some(*left),
            Skip::NotReadyNow(..) | Skip::Uncounted => Some(std::time::Duration::from_secs(1)),
            Skip::NotConfigured(_) | Skip::CannotRun(_) => None,
        }
    }
}

/// A route none of whose deployments is configured answers as a direct
/// request to its provider would (handlers review #5): 400
/// `provider_not_configured`, naming the first deployment's provider and why
/// it can't be used when it is the only one, and every provider, each with
/// its reason when it has one, when there are several. `skipped` holds only
/// [`Skip::NotConfigured`], at least one.
pub(super) fn not_configured_route(model: &str, skipped: Vec<(String, Skip)>) -> ProxyError {
    let mut providers: Vec<(String, Option<String>)> = Vec::new();
    for (provider, skip) in skipped {
        // An adapter's "advice" that is only its provider's name is none.
        let why = match skip {
            Skip::NotConfigured(why) => why.filter(|w| *w != provider),
            Skip::Open(_) | Skip::AtItsLimit(_) | Skip::Uncounted | Skip::CannotRun(_) | Skip::NotReadyNow(..) => None,
        };
        match providers.iter_mut().find(|(known, _)| *known == provider) {
            Some((_, known)) => *known = known.take().or(why),
            None => providers.push((provider, why)),
        }
    }
    let detail = match providers.as_slice() {
        [] => None,
        [(_, why)] => why.clone(),
        several => {
            let named: Vec<String> = several.iter().map(|(p, why)| why.as_ref().map_or(p.clone(), |w| format!("{p}: {w}"))).collect();
            Some(format!(
                "no deployment of model {model}'s route is configured ({}); add a provider credential in the dashboard",
                named.join(", ")
            ))
        }
    };
    ProxyError::ProviderNotConfigured { provider: providers.into_iter().next().map(|(p, _)| p).unwrap_or_default(), detail }
}

/// `last_error`'s text, naming the vendor job when one was accepted.
fn with_vendor_job(error: String, vendor_job_id: Option<String>) -> String {
    match vendor_job_id {
        Some(j) => format!("{error} (vendor job {j})"),
        None => error,
    }
}
