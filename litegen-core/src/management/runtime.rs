//! Runtime configuration: loading what the management API stored at boot, and
//! the helpers that apply a change to the live gateway.
//!
//! - Gateway settings and model routes live on the router: set whole at boot
//!   and by a refresh ([`ProxyRouter::set_overrides`](crate::proxy::router::ProxyRouter::set_overrides)),
//!   changed one field at a time by a save
//!   ([`ProxyRouter::update_overrides`](crate::proxy::router::ProxyRouter::update_overrides)).
//! - Runtime models and disabled ids live on the capability registry's runtime
//!   layer, so the validator and `/v1/models` see them immediately.
//! - Provider configs rebuild the provider instance in the provider registry.
//!   A job already in flight keeps the instance it submitted with.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::store::ManagementStore;
use super::types::*;
use crate::api::errors::Cause;
use crate::api::middleware::AppState;
use crate::capabilities::schema::{MediaType, ModelSchema};
use crate::config::{CacheRouteConfig, DeploymentConfig, Mode, ModelRouteConfig, ProviderEnvConfig};
use crate::proxy::registry::{IMAGE_PROVIDERS, MODEL3D_PROVIDERS, VIDEO_PROVIDERS};
use crate::shared::events::SharedEvent;
use crate::shared::Throttle;

/// `gateway_settings` key holding the [`GatewaySettings`] JSON.
pub const SETTINGS_KEY: &str = "gateway";
/// `gateway_settings` key holding the runtime model routes JSON.
pub const ROUTES_KEY: &str = "model_routes";

/// Providers whose adapter maps model ids through a fixed endpoint table: a
/// model id the table does not know would silently call a different model, so
/// runtime models cannot target them.
const TABLE_ROUTED_PROVIDERS: &[&str] = &["fal"];

// ─── Gateway settings ────────────────────────────────────────────────────────

/// The gateway settings the admin API stored, or none set.
pub async fn load_gateway_settings(store: &dyn ManagementStore) -> Result<GatewaySettings, sqlx::Error> {
    Ok(stored_row(store, SETTINGS_KEY).await?.unwrap_or_default())
}

/// The model routes the admin API stored, if any.
pub async fn load_routes(store: &dyn ManagementStore) -> Result<Option<Vec<RouteSpec>>, sqlx::Error> {
    stored_row(store, ROUTES_KEY).await
}

/// Give `settings` what is stored of the fields that a save keeps when it
/// leaves them out: the encryption of provider credentials, and the default
/// budgets. Taken off, each opens a door, to whoever reads the database and to
/// whoever signs up, and a client written before it existed doesn't know to send
/// it. `null` takes one off. They are read by themselves, so a save can replace
/// settings this version can't read whole.
pub async fn keep_what_is_left_out(store: &dyn ManagementStore, settings: &mut GatewaySettings) -> Result<(), sqlx::Error> {
    fn keep<T: serde::de::DeserializeOwned>(field: &mut Option<Option<T>>, name: &str, stored: &serde_json::Value) -> Result<(), sqlx::Error> {
        if field.is_none() {
            let unread = |_| {
                sqlx::Error::Decode(format!("the {name} stored holds something this version of litegen can't read: name it in the settings you save").into())
            };
            *field = Some(serde_json::from_value(stored[name].clone()).map_err(unread)?);
        }
        Ok(())
    }
    let stored: serde_json::Value = stored_row(store, SETTINGS_KEY).await?.unwrap_or_default();
    keep(&mut settings.encrypt_provider_credentials, "encrypt_provider_credentials", &stored)?;
    keep(&mut settings.default_org_max_budget_usd, "default_org_max_budget_usd", &stored)?;
    keep(&mut settings.default_org_budget_duration, "default_org_budget_duration", &stored)?;
    keep(&mut settings.default_end_user_max_budget_usd, "default_end_user_max_budget_usd", &stored)?;
    keep(&mut settings.default_end_user_budget_duration, "default_end_user_budget_duration", &stored)
}

/// The window that `settings`, whole ([`keep_what_is_left_out`]) and about to be
/// stored, name for a default budget without an amount, and the name of that
/// amount. It would bound nothing, one in the configuration file having its own
/// window, and whoever saved it would think that it does. One that is stored so
/// already, its amount having been taken off, is no news and may be sent back.
pub async fn window_without_an_amount(store: &dyn ManagementStore, settings: &GatewaySettings) -> Result<Option<(&'static str, &'static str)>, sqlx::Error> {
    let stored: serde_json::Value = stored_row(store, SETTINGS_KEY).await?.unwrap_or_default();
    let defaults = [
        ("default_org_budget_duration", &settings.default_org_budget_duration, "default_org_max_budget_usd", settings.default_org_max_budget_usd),
        (
            "default_end_user_budget_duration",
            &settings.default_end_user_budget_duration,
            "default_end_user_max_budget_usd",
            settings.default_end_user_max_budget_usd,
        ),
    ];
    let alone = defaults.into_iter().find(|(name, window, _, usd)| {
        let window = window.as_ref().and_then(Option::as_deref);
        usd.flatten().is_none() && window.is_some() && window != stored[name].as_str()
    });
    Ok(alone.map(|(window, _, amount, _)| (window, amount)))
}

/// Whether the stored settings have `encrypt_provider_credentials` on. Read by
/// itself, as [`keep_what_is_left_out`] does.
pub async fn stored_encrypts(store: &dyn ManagementStore) -> Result<bool, sqlx::Error> {
    let settings: Option<serde_json::Value> = stored_row(store, SETTINGS_KEY).await?;
    Ok(settings.is_some_and(|s| s["encrypt_provider_credentials"] == true))
}

/// The `gateway_settings` row `key`. One this version can't read, such as one
/// a newer replica stored a choice of its own in during an upgrade, is an
/// error and never "nothing set": that would put everything in it back to the
/// config file's, who may open stored files among it.
async fn stored_row<T: serde::de::DeserializeOwned>(store: &dyn ManagementStore, key: &str) -> Result<Option<T>, sqlx::Error> {
    let Some(json) = store.get_setting(key).await? else { return Ok(None) };
    serde_json::from_str(&json).map(Some).map_err(|e| sqlx::Error::Decode(format!("the gateway_settings row '{key}' {}", unread(&e)).into()))
}

/// Why stored JSON can't be read: where in it, and never what stands there,
/// which serde's own words quote and may be a credential.
fn unread(e: &serde_json::Error) -> String {
    format!("holds something this version of litegen can't read (line {}, column {})", e.line(), e.column())
}

pub fn validate_gateway_settings(s: &GatewaySettings) -> Result<(), String> {
    // The ranges the settings view serves (`limits`), so the two can't drift.
    let limits = GatewaySettingLimits::ALLOWED;
    if let Some(m) = s.cost_markup_percent {
        let r = limits.cost_markup_percent;
        if !m.is_finite() || !(r.min as f64..=r.max as f64).contains(&m) {
            return Err(format!("cost_markup_percent must be between {} and {}", r.min, r.max));
        }
    }
    if s.alert_webhook_url.as_deref().is_some_and(|url| !crate::config::is_of_the_web(url)) {
        return Err("alert_webhook_url must be an http(s) URL".into());
    }
    for (field, budget) in
        [("default_end_user_max_budget_usd", s.default_end_user_max_budget_usd), ("default_org_max_budget_usd", s.default_org_max_budget_usd)]
    {
        if budget.flatten().is_some_and(|b| !b.is_finite() || b < 0.0) {
            return Err(format!("{field} must be a non-negative number"));
        }
    }
    for duration in [&s.default_end_user_budget_duration, &s.default_org_budget_duration].into_iter().flatten().flatten() {
        super::budget::parse_duration(duration)?;
    }
    let range = |v: Option<u64>, field: &str, r: SettingRange| match v {
        Some(v) if !r.holds(v) => Err(format!("{field} must be between {} and {}", r.min, r.max)),
        _ => Ok(()),
    };
    range(s.cache_ttl_seconds, "cache_ttl_seconds", limits.cache_ttl_seconds)?;
    range(s.cache_max_items, "cache_max_items", limits.cache_max_items)?;
    range(s.cache_max_bytes, "cache_max_bytes", limits.cache_max_bytes)?;
    range(s.retry_max_retries.map(u64::from), "retry_max_retries", limits.retry_max_retries)?;
    range(s.retry_backoff_ms, "retry_backoff_ms", limits.retry_backoff_ms)?;
    range(s.retry_max_backoff_ms, "retry_max_backoff_ms", limits.retry_max_backoff_ms)?;
    if let (Some(first), Some(longest)) = (s.retry_backoff_ms, s.retry_max_backoff_ms) {
        if longest < first {
            return Err("retry_max_backoff_ms must be at least retry_backoff_ms".into());
        }
    }
    range(s.vendor_timeout_seconds, "vendor_timeout_seconds", limits.vendor_timeout_seconds)?;
    range(s.circuit_breaker_threshold.map(u64::from), "circuit_breaker_threshold", limits.circuit_breaker_threshold)?;
    range(s.circuit_breaker_open_for_seconds, "circuit_breaker_open_for_seconds", limits.circuit_breaker_open_for_seconds)?;
    if let Some(t) = s.storage_access_signed_url_ttl_seconds {
        let r = limits.storage_access_signed_url_ttl_seconds;
        if !r.holds(u64::from(t)) {
            return Err(format!("storage_access_signed_url_ttl_seconds must be between {} and {} seconds", r.min, r.max));
        }
    }
    range(s.storage_access_retention_days.map(u64::from), "storage_access_retention_days", limits.storage_access_retention_days)?;
    Ok(())
}

// ─── Routes ──────────────────────────────────────────────────────────────────

const STRATEGIES: &[&str] = &["fallback", "weighted_round_robin", "lowest_cost", "lowest_latency"];

pub fn known_provider(name: &str) -> bool {
    IMAGE_PROVIDERS.contains(&name) || VIDEO_PROVIDERS.contains(&name) || MODEL3D_PROVIDERS.contains(&name)
}

/// Why `routes` can't be used, if they can't: the first fault, by its place
/// in `list`, the name the caller knows the list by. The numbers have wide
/// ranges, which leave out only what couldn't work: a timeout of 0 answers
/// every request 504, and a weight is a share of a list litegen builds.
pub fn validate_routes(list: &str, routes: &[RouteSpec]) -> Result<(), String> {
    for (i, r) in routes.iter().enumerate() {
        if r.model.trim().is_empty() {
            return Err(format!("{list}[{i}].model must not be empty"));
        }
        let at = format!("{list}[{i}] ('{}')", r.model);
        if r.deployments.is_empty() {
            return Err(format!("{at} needs at least one deployment"));
        }
        for d in &r.deployments {
            if !known_provider(&d.provider) {
                return Err(format!("{at}: unknown provider '{}'", d.provider));
            }
            for (field, value, min, max) in [
                ("weight", u64::from(d.weight), 1, 10_000),
                ("max_retries", u64::from(d.max_retries), 0, 100),
                ("timeout_seconds", d.timeout_seconds, 1, 86_400),
            ] {
                if !(min..=max).contains(&value) {
                    return Err(format!("{at}: {field} must be between {min} and {max}, not {value}"));
                }
            }
        }
        if let Some(s) = r.strategy.as_deref() {
            if !STRATEGIES.contains(&s) {
                return Err(format!("{at}: strategy must be one of {}", STRATEGIES.join(", ")));
            }
        }
    }
    Ok(())
}

pub fn route_spec_to_config(r: &RouteSpec) -> ModelRouteConfig {
    ModelRouteConfig {
        model: r.model.clone(),
        deployments: r
            .deployments
            .iter()
            .map(|d| DeploymentConfig {
                provider: d.provider.clone(),
                model: d.model.clone(),
                weight: d.weight,
                max_retries: d.max_retries,
                timeout_seconds: d.timeout_seconds,
                rpm_limit: d.rpm_limit,
            })
            .collect(),
        strategy: r.strategy.clone(),
        cache: (r.cache_enabled.is_some() || r.cache_ttl_seconds.is_some())
            .then_some(CacheRouteConfig { enabled: r.cache_enabled, ttl_seconds: r.cache_ttl_seconds }),
    }
}

pub fn route_config_to_spec(r: &ModelRouteConfig) -> RouteSpec {
    RouteSpec {
        model: r.model.clone(),
        deployments: r
            .deployments
            .iter()
            .map(|d| RouteDeployment {
                provider: d.provider.clone(),
                model: d.model.clone(),
                weight: d.weight,
                max_retries: d.max_retries,
                timeout_seconds: d.timeout_seconds,
                rpm_limit: d.rpm_limit,
            })
            .collect(),
        strategy: r.strategy.clone(),
        cache_enabled: r.cache.as_ref().and_then(|c| c.enabled),
        cache_ttl_seconds: r.cache.as_ref().and_then(|c| c.ttl_seconds),
    }
}

// ─── Runtime models ──────────────────────────────────────────────────────────

/// Check a model posted to the API with the catalog loader's own rules, plus
/// what only matters at runtime: the id must not shadow a catalog model and
/// the provider must have an adapter for the media type that can route an
/// arbitrary vendor model id (the part of the id after `<provider>/`).
pub fn validate_runtime_model(state: &AppState, m: &ModelSchema) -> Result<(), String> {
    crate::capabilities::loader::validate_model("runtime model", m).map_err(|e| match e {
        crate::capabilities::loader::LoadError::Validate { message, .. } => message,
        other => other.to_string(),
    })?;
    if state.registry.is_catalog(&m.id) {
        return Err(format!("'{}' is a catalog model (models/*.yaml) and cannot be redefined through the API", m.id));
    }
    let supported = match m.media_type {
        MediaType::Image => IMAGE_PROVIDERS,
        MediaType::Video => VIDEO_PROVIDERS,
        MediaType::Model3d => MODEL3D_PROVIDERS,
    };
    if !supported.contains(&m.provider.as_str()) {
        return Err(format!("provider '{}' has no {:?} adapter", m.provider, m.media_type).to_lowercase());
    }
    if let Some(setting) = &m.needs_setting {
        let listed: Vec<String> =
            crate::proxy::registry::provider_catalog().into_iter().filter(|p| p.name == m.provider).flat_map(|p| p.settings).map(|f| f.key).collect();
        if !listed.contains(setting) {
            let has = if listed.is_empty() { "none".to_string() } else { listed.join(", ") };
            return Err(format!("needs_setting '{setting}' is no setting of provider '{}', which has {has}", m.provider));
        }
    }
    if TABLE_ROUTED_PROVIDERS.contains(&m.provider.as_str()) {
        return Err(format!(
            "provider '{}' maps model ids through a fixed endpoint table, so a runtime model could never reach the vendor model it names; add it to models/{}.yaml instead",
            m.provider, m.provider
        ));
    }
    Ok(())
}

// ─── Provider configs ────────────────────────────────────────────────────────

/// What the admin API, the audit log and `provider_configs.settings_json`
/// hold in place of a value they keep back: an extra header's value, the
/// user info of an `api_base` or of a URL in `options`.
pub const REDACTED: &str = "[redacted]";

/// What a stored config's ciphertext holds: its keys and, when its
/// credentials are encrypted (`encrypt_provider_credentials`, 2026-11-15),
/// its extra headers' values by name, its api_base when that has user info
/// and its options when a URL in them has, while `settings_json` keeps
/// [`REDACTED`] in their place. A ciphertext with the keys alone, as every
/// version before wrote and this one writes with the setting off, reads the
/// same.
#[derive(Default, Serialize, Deserialize)]
struct Sealed {
    #[serde(flatten)]
    keys: ProviderSecrets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra_headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    options: Option<serde_json::Value>,
}

fn open_sealed(state: &AppState, stored: &StoredProviderConfig) -> Result<Sealed, String> {
    let (Some(ct), Some(nonce)) = (&stored.ciphertext, &stored.nonce) else { return Ok(Sealed::default()) };
    let key = state.secrets_key.as_ref().ok_or("secrets key not configured (LITEGEN__SECRETS_KEY)")?;
    let plain = crate::auth::secrets::decrypt(key, ct, nonce)?;
    serde_json::from_slice(&plain).map_err(|e| e.to_string())
}

/// A stored config's settings as its `settings_json` keeps them. One this
/// version can't read is an error, as [`stored_row`]'s is: read as nothing
/// set, its key would go to the vendor's own host, and a provider switched off
/// would be on.
pub fn parse_settings(stored: &StoredProviderConfig) -> Result<ProviderSettings, String> {
    serde_json::from_str(&stored.settings_json).map_err(|e| format!("the settings of its provider_configs row {}", unread(&e)))
}

/// A stored config's keys, and its settings with each credential as set:
/// from the ciphertext when it is encrypted there, else as `settings_json`
/// keeps it (a row saved with `encrypt_provider_credentials` off, or by a
/// version before 2026-11-15).
pub fn open_config(state: &AppState, stored: &StoredProviderConfig) -> Result<(ProviderSecrets, ProviderSettings), String> {
    let Sealed { keys, extra_headers, api_base, options } = open_sealed(state, stored)?;
    let mut settings = parse_settings(stored)?;
    if let (Some(headers), Some(values)) = (settings.extra_headers.as_mut(), &extra_headers) {
        for (name, value) in headers.iter_mut() {
            if let Some(v) = values.get(name) {
                value.clone_from(v);
            }
        }
    }
    if api_base.is_some() {
        settings.api_base = api_base;
    }
    if options.is_some() {
        settings.options = options;
    }
    Ok((keys, settings))
}

/// A provider config's stored columns, from [`seal_config`].
pub struct SealedConfig {
    pub ciphertext: Option<String>,
    pub nonce: Option<String>,
    pub settings_json: String,
}

/// Why [`seal_config`] could not seal a config.
#[derive(Debug)]
pub enum SealError {
    /// There are keys, or credentials, to encrypt and no secrets key.
    KeyMissing,
    Failed(String),
}

/// Whether `gateway` has `encrypt_provider_credentials` on.
pub fn encrypts_credentials(gateway: &GatewaySettings) -> bool {
    gateway.encrypt_provider_credentials == Some(Some(true))
}

/// What `settings_json` keeps of `settings`. With `encrypt`, [`REDACTED`] in
/// place of each credential: each extra header's value, and the user info of
/// the api_base and of each URL in the options, as the admin API shows them.
/// Without, the settings as set.
fn stored_settings(encrypt: bool, settings: &ProviderSettings) -> ProviderSettings {
    let mut kept = settings.clone();
    if encrypt {
        if let Some(headers) = kept.extra_headers.as_mut() {
            headers.values_mut().for_each(|v| *v = REDACTED.to_string());
        }
        if let Some(base) = kept.api_base.as_mut() {
            *base = shown_api_base(base);
        }
        if let Some(options) = kept.options.as_mut() {
            *options = shown_options(options);
        }
    }
    kept
}

/// The stored columns for `keys` and `settings`. The keys are encrypted.
/// With `encrypt` (`encrypt_provider_credentials`), so are the credentials
/// in the settings, with them, and `settings_json` keeps [`REDACTED`] in their
/// place ([`stored_settings`]). Without it, `settings_json` holds the
/// settings as set and the ciphertext the keys alone, as versions before
/// 2026-11-15 wrote and read a row. Anything to encrypt needs a secrets key.
pub fn seal_config(key: Option<&[u8; 32]>, encrypt: bool, keys: &ProviderSecrets, settings: &ProviderSettings) -> Result<SealedConfig, SealError> {
    let kept = stored_settings(encrypt, settings);
    let mut sealed = Sealed { keys: keys.clone(), ..Sealed::default() };
    if encrypt {
        sealed.extra_headers = settings.extra_headers.clone().filter(|h| !h.is_empty());
        sealed.api_base = settings.api_base.clone().filter(|_| kept.api_base != settings.api_base);
        sealed.options = settings.options.clone().filter(|_| kept.options != settings.options);
    }
    let settings_json = serde_json::to_string(&kept).unwrap_or_else(|_| "{}".into());
    if keys.is_empty() && sealed.extra_headers.is_none() && sealed.api_base.is_none() && sealed.options.is_none() {
        return Ok(SealedConfig { ciphertext: None, nonce: None, settings_json });
    }
    let Some(key) = key else { return Err(SealError::KeyMissing) };
    let plain = serde_json::to_vec(&sealed).map_err(|e| SealError::Failed(e.to_string()))?;
    let (ciphertext, nonce) = crate::auth::secrets::encrypt(key, &plain).map_err(SealError::Failed)?;
    Ok(SealedConfig { ciphertext: Some(ciphertext), nonce: Some(nonce), settings_json })
}

/// What a URL's user info reads as once the admin API shows it.
pub fn redacted_user_info() -> String {
    format!("://{REDACTED}@")
}

/// Whether `settings` (as `settings_json` keeps them) hold [`REDACTED`] in
/// place of a credential, which only its ciphertext holds.
fn keeps_redacted(settings: &ProviderSettings) -> bool {
    fn any_string(v: &serde_json::Value, marker: &str) -> bool {
        match v {
            serde_json::Value::String(s) => s.contains(marker),
            serde_json::Value::Array(items) => items.iter().any(|i| any_string(i, marker)),
            serde_json::Value::Object(fields) => fields.values().any(|f| any_string(f, marker)),
            _ => false,
        }
    }
    let marker = redacted_user_info();
    settings.extra_headers.as_ref().is_some_and(|h| h.values().any(|v| v == REDACTED))
        || settings.api_base.as_deref().is_some_and(|b| b.contains(&marker))
        || settings.options.as_ref().is_some_and(|o| any_string(o, &marker))
}

/// Whether `settings` (as `settings_json` keeps them) hold a credential in
/// plain text: one [`stored_settings`] would replace with [`REDACTED`].
fn keeps_plain_credentials(settings: &ProviderSettings) -> bool {
    stored_settings(true, settings) != *settings
}

/// Whether `row` keeps its credentials otherwise than `encrypt` says: some in
/// plain text when they are to be encrypted, or some encrypted when they are
/// to be stored as set.
fn stored_otherwise(row: &StoredProviderConfig, encrypt: bool) -> bool {
    // What can't be read is left as it is.
    let Ok(settings) = parse_settings(row) else { return false };
    if encrypt {
        keeps_plain_credentials(&settings)
    } else {
        keeps_redacted(&settings)
    }
}

/// Store each runtime provider config (or only `only`'s) again as `encrypt`
/// says, where its row says otherwise: its credentials encrypted
/// ([`seal_config`]), or the row as versions before 2026-11-15 read it. A
/// save of the gateway settings runs this after it stored the setting, and
/// a provider save runs it for its own row when it finds the setting changed
/// after its write: each writes before it reads the other's, so a save that
/// races a switch still ends as the stored setting says. A row keeps its
/// `updated_at`, since its config is the same, so no replica applies it
/// again; one saved after it was read here is left to that save. One whose
/// secrets don't open with this replica's secrets key stays as it is, with a
/// warning. The providers whose rows were stored again, sorted.
pub async fn store_configs_as(state: &AppState, store: &dyn ManagementStore, encrypt: bool, only: Option<&str>) -> Result<Vec<String>, sqlx::Error> {
    let rows = match only {
        Some(name) => store.get_provider_config(name).await?.into_iter().collect(),
        None => store.list_provider_configs().await?,
    };
    let mut again = Vec::new();
    for row in rows.iter().filter(|r| stored_otherwise(r, encrypt)) {
        let next = open_config(state, row)
            .and_then(|(keys, settings)| seal_config(state.secrets_key.as_ref(), encrypt, &keys, &settings).map_err(|e| format!("{e:?}")));
        match next {
            Ok(s) => {
                let next = StoredProviderConfig { ciphertext: s.ciphertext, nonce: s.nonce, settings_json: s.settings_json, ..row.clone() };
                if store.reseal_provider_config(row, &next).await? {
                    again.push(row.provider.clone());
                }
            }
            Err(e) => tracing::warn!(
                provider = %row.provider,
                error = %e,
                encrypt_provider_credentials = encrypt,
                "this runtime provider config's credentials stay as they are stored: its stored secrets don't open with this replica's LITEGEN__SECRETS_KEY, or there is none"
            ),
        }
    }
    again.sort();
    Ok(again)
}

/// [`store_configs_as`] for every row, after a save of the gateway settings
/// stored `saved` for `encrypt_provider_credentials`, and again for the
/// stored setting for as long as another save has switched it meanwhile (a
/// few rounds at most). Each save stores its setting before its pass and
/// reads the setting again after it, so of two saves at once that switch it
/// opposite ways, the pass that ends last is for the setting that stands,
/// and the rows end as it says. The setting the rows were last stored for,
/// and the providers stored again, sorted, each once.
pub async fn store_configs_after_save(state: &AppState, store: &dyn ManagementStore, saved: bool) -> Result<(bool, Vec<String>), sqlx::Error> {
    let mut encrypt = saved;
    let mut again = Vec::new();
    for _ in 0..3 {
        again.extend(store_configs_as(state, store, encrypt, None).await?);
        let stands = stored_encrypts(store).await?;
        if stands == encrypt {
            break;
        }
        encrypt = stands;
    }
    again.sort();
    again.dedup();
    Ok((encrypt, again))
}

fn blank_env_config() -> ProviderEnvConfig {
    serde_json::from_value(serde_json::json!({})).expect("every ProviderEnvConfig field has a default")
}

/// The env/YAML config for `name`, if the operator set one.
pub fn env_config(state: &AppState, name: &str) -> Option<ProviderEnvConfig> {
    state.router.config.providers.get(name).cloned()
}

/// Layer a runtime config over the env config: every field the runtime config
/// sets wins, the rest falls through.
pub fn effective_config(env: Option<&ProviderEnvConfig>, secrets: &ProviderSecrets, settings: &ProviderSettings) -> ProviderEnvConfig {
    let mut c = env.cloned().unwrap_or_else(blank_env_config);
    // One key and a pool are two ways to set the same thing, and a pool is
    // used first: either one set at runtime replaces both of the env's.
    if secrets.api_key.is_some() || secrets.api_keys.is_some() {
        c.api_key.clone_from(&secrets.api_key);
        c.api_keys.clone_from(&secrets.api_keys);
    }
    if let Some(v) = &secrets.key_id {
        c.key_id = Some(v.clone());
    }
    if let Some(v) = &secrets.key_secret {
        c.key_secret = Some(v.clone());
    }
    if let Some(v) = &settings.api_base {
        c.api_base = Some(v.clone());
    }
    if let Some(v) = &settings.model_mapping {
        c.model_mapping = v.clone();
    }
    if let Some(v) = &settings.extra_headers {
        c.extra_headers = v.clone();
    }
    if let Some(v) = &settings.options {
        c.options = Some(v.clone());
    }
    if let Some(v) = &settings.region {
        c.region = Some(v.clone());
    }
    if let Some(v) = &settings.credentials_extra {
        c.credentials_extra = v.clone();
    }
    if let Some(v) = settings.enabled {
        c.enabled = v;
    }
    c
}

/// Rebuild provider `name` from its env config plus any stored runtime config,
/// registering or unregistering it. Returns whether it is now serving.
pub async fn apply_provider(state: &AppState, store: &dyn ManagementStore, name: &str) -> Result<bool, Cause> {
    let stored = store.get_provider_config(name).await?;
    let env = env_config(state, name);
    let (secrets, settings) = match &stored {
        Some(s) => open_config(state, s)?,
        None => (ProviderSecrets::default(), ProviderSettings::default()),
    };
    if stored.is_none() && env.is_none() {
        state.router.registry.unregister_provider(name).await;
        return Ok(false);
    }
    if stored.is_some() {
        remember_stored(state, name);
    }
    let effective = effective_config(env.as_ref(), &secrets, &settings);
    let instance = crate::proxy::registry::build_instance_config(&effective);
    Ok(state.router.registry.set_provider(name, instance, effective.enabled).await)
}

/// Record that provider `name` follows a stored row here, as one never seen
/// unless a refresh has seen it: the next refresh applies the row again, which
/// changes nothing, or finds it gone and goes back to the env config.
fn remember_stored(state: &AppState, name: &str) {
    state.router.applied_runtime().providers.entry(name.to_string()).or_insert(DateTime::<Utc>::MIN_UTC);
}

/// `api_base` as the admin API and the audit log show it: with [`REDACTED`]
/// in place of its user info (`https://[redacted]@host/v1`), which is a
/// credential (a proxy's basic auth, a token as the user name), and as set
/// when it has none.
pub fn shown_api_base(base: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(base) else { return base.to_string() };
    if url.username().is_empty() && url.password().is_none() {
        return base.to_string();
    }
    if url.set_username("").is_err() || url.set_password(None).is_err() {
        return REDACTED.to_string();
    }
    match url.as_str().split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{REDACTED}@{rest}"),
        None => REDACTED.to_string(),
    }
}

/// `options` as the admin API and the audit log show them: each URL in them,
/// wherever it sits (fal's `platform_api_base` and `sync_api_base`,
/// Bedrock's `s3_api_base`), as [`shown_api_base`] shows an api_base, with
/// [`REDACTED`] for its user info. Everything else as set.
pub fn shown_options(options: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match options {
        Value::String(s) => Value::String(shown_api_base(s)),
        Value::Array(items) => Value::Array(items.iter().map(shown_options).collect()),
        Value::Object(fields) => Value::Object(fields.iter().map(|(k, v)| (k.clone(), shown_options(v))).collect()),
        other => other.clone(),
    }
}

// The engine names a vendor's keys by it too (engine boundary, D6); kept at this path for its callers.
pub use crate::providers::key_hint;

/// The [`key_hint`] a provider's keys are shown by, that of the one that
/// serves: a pool goes before a single key, and is known by its first.
pub fn keys_hint(api_key: Option<&str>, api_keys: Option<&str>, key_id: Option<&str>) -> Option<String> {
    let pool = api_keys.and_then(|pool| crate::providers::parse_api_keys(pool).into_iter().next()).map(|first| first.key);
    pool.as_deref().or(api_key.filter(|key| !key.is_empty())).or(key_id).and_then(key_hint)
}

/// The masked admin view of provider `name`.
pub async fn provider_view(state: &AppState, store: &dyn ManagementStore, name: &str) -> Result<ProviderConfigView, Cause> {
    let stored = store.get_provider_config(name).await?;
    Ok(view_of_provider(state, name, stored).await)
}

/// [`provider_view`], where what is `stored` of the provider is at hand.
pub async fn view_of_provider(state: &AppState, name: &str, stored: Option<StoredProviderConfig>) -> ProviderConfigView {
    let env = env_config(state, name);
    // The hint a row keeps is for one whose keys no longer decrypt: it is
    // still shown, as what is stored.
    let mut hint = None;
    let (secrets, settings) = match &stored {
        Some(s) => open_config(state, s).unwrap_or_else(|_| {
            hint = s.display_hint.clone();
            (ProviderSecrets::default(), parse_settings(s).unwrap_or_default())
        }),
        None => (ProviderSecrets::default(), ProviderSettings::default()),
    };
    let effective = effective_config(env.as_ref(), &secrets, &settings);
    let mut modalities = Vec::new();
    if IMAGE_PROVIDERS.contains(&name) {
        modalities.push("image".to_string());
    }
    if VIDEO_PROVIDERS.contains(&name) {
        modalities.push("video".to_string());
    }
    if MODEL3D_PROVIDERS.contains(&name) {
        modalities.push("model3d".to_string());
    }
    let active = state.router.registry.registered_config(name).await.is_some();
    let serving = keys_hint(effective.api_key.as_deref(), effective.api_keys.as_deref(), effective.key_id.as_deref());
    let mut header_names: Vec<String> = effective.extra_headers.keys().cloned().collect();
    header_names.sort();
    ProviderConfigView {
        name: name.to_string(),
        modalities,
        active,
        source: if stored.is_some() {
            "runtime"
        } else if env.is_some() {
            "env"
        } else {
            "none"
        }
        .to_string(),
        has_secret: serving.is_some() || effective.key_secret.is_some(),
        key_hint: hint.or(serving),
        api_base: effective.api_base.as_deref().map(shown_api_base),
        region: effective.region.clone(),
        credentials_extra: effective.credentials_extra.clone(),
        model_mapping: effective.model_mapping.clone(),
        extra_header_names: header_names,
        options: effective.options.as_ref().map(shown_options),
        enabled: effective.enabled,
        updated_at: stored.map(|s| s.updated_at),
    }
}

/// Every adapter name litegen knows, sorted.
pub fn all_provider_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for n in IMAGE_PROVIDERS.iter().chain(VIDEO_PROVIDERS).chain(MODEL3D_PROVIDERS) {
        if !names.contains(n) {
            names.push(n);
        }
    }
    names.sort_unstable();
    names
}

// ─── Boot and refresh ────────────────────────────────────────────────────────

/// What this replica has applied of the stored runtime models and provider
/// configs: each id with the `updated_at` of the row it applied. Only boot and
/// [`refresh`] write that time, so it never claims more than they applied. A
/// row that does not validate is recorded as seen too, though none of it is
/// served, so it is not parsed and warned about again until it changes. Of a
/// save made on this replica through the API, a model is not in it, and a
/// provider is in it as never seen ([`remember_stored`]), until the next
/// refresh re-applies that row, which changes nothing.
///
/// That is also how a refresh that raced such a save heals. If it applied an
/// older row after the save's own apply, the record holds the older
/// `updated_at` and the database holds the newer one, so the next refresh
/// applies the newer row again.
#[derive(Debug, Default)]
pub(crate) struct AppliedRuntime {
    pub models: HashMap<String, DateTime<Utc>>,
    pub providers: HashMap<String, DateTime<Utc>>,
}

/// Keeps the warning for a provider config that cannot be applied to once a
/// minute per provider: one that stays unusable would otherwise repeat at every
/// refresh, and one provider's warning must not hide another's. The map holds
/// at most one entry per provider name.
static NOT_APPLIED: LazyLock<Mutex<HashMap<String, Throttle>>> = LazyLock::new(Default::default);

/// Whether the warning for `provider` may be logged now.
fn not_applied_warning_due(provider: &str) -> bool {
    // A panic while holding the lock leaves a map that is still right.
    let mut throttles = NOT_APPLIED.lock().unwrap_or_else(|p| p.into_inner());
    throttles.entry(provider.to_string()).or_default().due(Instant::now())
}

/// Reload everything the management API stores from the database and apply
/// what differs from what this replica runs, so a change saved on another
/// replica reaches this one (`docs/gateway-settings.md`): the gateway
/// settings, the runtime routes, runtime models, disabled models and provider
/// configs. Whether anything changed. Where one can't be read, what is in
/// force of it stays, the others still apply, and the answer is the error.
/// It also empties the cache's local tier if another replica cleared the
/// cache (`GenerationCache::sync_epoch`), which is not counted as a change.
pub async fn refresh(state: &AppState) -> Result<bool, sqlx::Error> {
    // First, and whatever the database says: a cache cleared on another
    // replica is emptied here too (the event for it can be lost).
    state.router.cache.sync_epoch().await;
    // The clock file links go by: this replica's own drifts.
    state.router.link_signer.keep_time_with(&*state.db).await;
    let Some(store) = state.db.management() else { return Ok(false) };
    let parts = [sync_gateway(state, store).await, sync_models(state, store).await, sync_model_states(state, store).await, sync_providers(state, store).await];
    parts.into_iter().try_fold(false, |changed, part| Ok(changed | part?))
}

/// How long [`catch_up`] waits. With the database away each read of a refresh
/// takes half a minute, and what is in force is what an operator looks at just
/// then.
const CATCH_UP_WITHIN: Duration = Duration::from_secs(5);

/// [`refresh`], before an operator is shown what is stored or changes it. A page
/// saves on one replica and reads from another: shown what stood there before,
/// it would put that back with its next save. One that is cut short is taken up
/// by the next.
pub async fn catch_up(state: &AppState) {
    in_time(refresh(state)).await;
}

/// [`catch_up`] for whoever goes by the gateway's settings alone.
pub async fn catch_up_with_settings(state: &AppState) {
    if let Some(store) = state.db.management() {
        in_time(sync_gateway(state, store)).await;
    }
}

async fn in_time(reading: impl std::future::Future<Output = Result<bool, sqlx::Error>>) {
    match tokio::time::timeout(CATCH_UP_WITHIN, reading).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "what other replicas saved can't be read; going by what this one has"),
        Err(_) => tracing::warn!("what other replicas saved can't be read in time; going by what this one has"),
    }
}

/// The gateway settings and the runtime routes, each by itself. Whether they
/// changed.
async fn sync_gateway(state: &AppState, store: &dyn ManagementStore) -> Result<bool, sqlx::Error> {
    // Read before the database: a save that lands during the read wins.
    let version = state.router.overrides_version();
    let (gateway, routes) = (load_gateway_settings(store).await, load_routes(store).await);
    let current = state.router.overrides();
    let mut next = current.clone();
    let mut unread = None;
    match gateway {
        Ok(gateway) => next.gateway = gateway,
        Err(e) => unread = Some(e),
    }
    match routes {
        Ok(routes) => next.model_routes = routes.map(|r| r.iter().map(route_spec_to_config).collect()),
        Err(e) => unread = unread.or(Some(e)),
    }
    let differs = current.gateway != next.gateway || current.model_routes != next.model_routes;
    let changed = differs && state.router.set_overrides_unless_changed(version, next);
    unread.map_or(Ok(changed), Err)
}

/// The runtime models: a row new or changed since this replica applied it is
/// applied again, and a model whose row is gone leaves the runtime layer.
/// That covers a model this replica saved itself, which the record does not
/// know: the layer is held to the database's rows, not only to the record.
async fn sync_models(state: &AppState, store: &dyn ManagementStore) -> Result<bool, sqlx::Error> {
    // Read before the database, as `sync_gateway` does: a save or delete on
    // this replica that lands during the read wins (the update below is then
    // refused), and the next refresh applies the database, which holds it.
    let version = state.registry.runtime_version();
    // The models served now, taken before the rows are read. A handler writes
    // its row before it serves the model, so a model in this list had its row
    // committed before the read below, and is swept only if the row is gone
    // since. Taken after the read, it could hold a model whose row the read
    // missed, and sweep it until the next tick.
    let served: Vec<String> = state.registry.runtime_models().iter().map(|m| m.id.clone()).collect();
    let rows = store.list_runtime_models().await?;
    #[cfg(test)]
    state.router.pause_after_sync_read("runtime_models").await;
    let applied = state.router.applied_runtime().models.clone();
    let (mut upserts, mut removals, mut seen) = (Vec::new(), Vec::new(), Vec::new());
    for row in rows.iter().filter(|r| applied.get(&r.id) != Some(&r.updated_at)) {
        match runtime_model_of(state, row) {
            Some(m) => upserts.push(m),
            // A row that does not validate changes what is served only by
            // taking an older version out.
            None => removals.push(row.id.clone()),
        }
        seen.push((row.id.clone(), row.updated_at));
    }
    let stored: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let gone: Vec<String> = applied.keys().cloned().chain(served).filter(|id| !stored.contains(id.as_str())).collect();
    removals.extend(gone.iter().cloned());
    let Some(changed) = state.registry.update_runtime_unless_changed(version, upserts, &removals) else {
        return Ok(false);
    };
    let mut record = state.router.applied_runtime();
    for (id, updated_at) in seen {
        record.models.insert(id, updated_at);
    }
    for id in &gone {
        record.models.remove(id);
    }
    Ok(changed)
}

/// Disabled models: the registry is made to hold the database's set, unless
/// a PATCH on this replica changed it while the database was read. That PATCH
/// stands (the replica skips its own reload event), and the next refresh
/// applies the database, which holds it.
async fn sync_model_states(state: &AppState, store: &dyn ManagementStore) -> Result<bool, sqlx::Error> {
    // Read before the database, as `sync_gateway` does.
    let version = state.registry.disabled_version();
    let stored: HashSet<String> = store.list_model_states().await?.into_iter().filter(|(_, disabled)| *disabled).map(|(id, _)| id).collect();
    #[cfg(test)]
    state.router.pause_after_sync_read("model_states").await;
    Ok(state.registry.replace_disabled_unless_changed(version, stored).unwrap_or(false))
}

/// Provider configs: one whose row is new or changed since this replica applied
/// it, or whose row is gone, goes through [`apply_provider`] again, which also
/// handles the deleted row (the env config, or out of service).
async fn sync_providers(state: &AppState, store: &dyn ManagementStore) -> Result<bool, sqlx::Error> {
    // Read before the rows: a save made here meanwhile has a row they lack.
    let applied = state.router.applied_runtime().providers.clone();
    let rows = store.list_provider_configs().await?;
    let stored: HashSet<&str> = rows.iter().map(|r| r.provider.as_str()).collect();
    let mut changed = false;

    for row in rows.iter().filter(|r| applied.get(&r.provider) != Some(&r.updated_at)) {
        if reapply_provider(state, store, &row.provider).await {
            state.router.applied_runtime().providers.insert(row.provider.clone(), row.updated_at);
            changed = true;
        }
    }
    for name in applied.keys().filter(|name| !stored.contains(name.as_str())) {
        if reapply_provider(state, store, name).await {
            state.router.applied_runtime().providers.remove(name);
            changed = true;
        }
    }
    Ok(changed)
}

/// [`apply_provider`] for a refresh. Whether it applied; a failure is logged
/// and tried again at the next refresh.
async fn reapply_provider(state: &AppState, store: &dyn ManagementStore, name: &str) -> bool {
    match apply_provider(state, store, name).await {
        Ok(_) => true,
        Err(e) => {
            if not_applied_warning_due(name) {
                tracing::warn!(provider = %name, error = %e, "runtime provider config not applied; trying again at the next refresh");
            }
            false
        }
    }
}

/// [`refresh`] every `every`, from the next tick (boot loaded everything
/// already), and at once when another replica says it changed something. The
/// listener needs Redis and `subscribe`; without it the tick alone keeps the
/// replicas in step, which takes up to `every` for a change.
pub fn spawn_runtime_sync(state: Arc<AppState>, every: Duration, subscribe: bool) -> tokio::task::JoinHandle<()> {
    let listen = if subscribe { state.router.shared().cloned().map(|shared| (shared, state.router.cache.clone())) } else { None };
    spawn_sync_loop(every, listen, move || {
        let state = state.clone();
        async move { refresh(&state).await }
    })
}

/// [`spawn_runtime_sync`]'s loop, with what one refresh does given by
/// `refresh` (a test passes its own), and Redis's events heard when `listen`
/// names it and the cache a heard clear empties.
fn spawn_sync_loop<R, F>(
    every: Duration,
    listen: Option<(Arc<crate::shared::SharedRedis>, Arc<crate::proxy::cache::GenerationCache>)>,
    mut refresh: R,
) -> tokio::task::JoinHandle<()>
where
    R: FnMut() -> F + Send + 'static,
    F: std::future::Future<Output = Result<bool, sqlx::Error>> + Send,
{
    tokio::spawn(async move {
        let wake = Arc::new(Notify::new());
        // Held for as long as this task runs: dropping the task stops the listener.
        let _listener = listen.map(|(shared, cache)| {
            let wake = wake.clone();
            StopOnDrop(crate::shared::events::spawn_event_listener(shared, move |event| match event {
                SharedEvent::Reload => wake.notify_one(),
                // Not through `wake`: a cache clear needs one read of the epoch,
                // not a reload of everything from the database. Spawned, so the
                // listener goes on reading events while Redis answers.
                SharedEvent::CacheClear => {
                    let cache = cache.clone();
                    tokio::spawn(async move { cache.sync_epoch().await });
                }
            }))
        });
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                _ = wake.notified() => {}
            }
            // A refresh that panics is logged by the guard, and the next tick
            // (or event) refreshes again.
            let Some(refreshed) = crate::supervise::Loop::SETTINGS.round(refresh()).await else { continue };
            match refreshed {
                Ok(true) => tracing::info!("runtime configuration refreshed from the database; changes applied"),
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, "could not refresh the runtime configuration; keeping the current one"),
            }
        }
    })
}

/// Aborts the task when dropped.
struct StopOnDrop(tokio::task::JoinHandle<()>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Tell the other replicas a change was saved, so they refresh now rather than
/// at their next tick. Best effort: with no shared Redis it does nothing, and a
/// failure is logged and never fails the request.
pub async fn announce(state: &AppState, event: SharedEvent) {
    if let Some(shared) = state.router.shared() {
        crate::shared::events::publish_event(shared, event).await;
    }
}

/// Run `work` to its end even if whoever awaits this is dropped: a client that
/// goes away makes the server drop the handler, and a clear of the shared cache
/// stopped half way would leave answers behind with no epoch raised and no
/// event sent. The caller still waits for `work`, so the answer to the client
/// is the same. A panic in `work` is the caller's.
pub async fn finish_even_if_dropped(work: impl std::future::Future<Output = ()> + Send + 'static) {
    finish_even_if_dropped_with(work).await;
}

/// [`finish_even_if_dropped`] for work whose outcome the caller answers with.
/// `None` only when the runtime is shutting down and cancelled the work.
pub async fn finish_even_if_dropped_with<T: Send + 'static>(work: impl std::future::Future<Output = T> + Send + 'static) -> Option<T> {
    match tokio::spawn(work).await {
        Ok(outcome) => Some(outcome),
        // Only a panic gets here, or the runtime shutting down.
        Err(e) => match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => None,
        },
    }
}

/// What [`apply_at_boot`] loaded.
#[derive(Debug, Default, PartialEq)]
pub struct BootReport {
    pub runtime_models: usize,
    pub skipped_models: usize,
    pub disabled_models: usize,
    pub provider_configs: usize,
    pub routes_overridden: bool,
}

/// Install one stored runtime model, as boot and [`refresh`] both do: parsed
/// and validated like a model posted to the API. Whether it is now served. A
/// row that does not hold up is logged and left out of the runtime layer, even
/// if an earlier version of it was in.
fn apply_runtime_model(state: &AppState, row: &StoredRuntimeModel) -> bool {
    match runtime_model_of(state, row) {
        Some(m) => {
            state.registry.upsert_runtime(m);
            true
        }
        None => {
            state.registry.remove_runtime(&row.id);
            false
        }
    }
}

/// A stored runtime model, parsed and validated like a model posted to the
/// API. `None`, logged, for a row that does not hold up.
fn runtime_model_of(state: &AppState, row: &StoredRuntimeModel) -> Option<ModelSchema> {
    let parsed: Result<ModelSchema, String> = serde_json::from_str(&row.schema_json).map_err(|e| e.to_string());
    match parsed.and_then(|m| validate_runtime_model(state, &m).map(|_| m)) {
        Ok(m) if m.id == row.id => return Some(m),
        Ok(_) => tracing::warn!(model = %row.id, "runtime model id does not match its schema; skipped"),
        Err(e) => tracing::warn!(model = %row.id, error = %e, "invalid runtime model skipped"),
    }
    None
}

/// Say once, at each start, which stored provider configs keep their
/// credentials otherwise than `encrypt_provider_credentials` (`encrypt`) and
/// the secrets key would have them, and what to do, never naming a value. A
/// start stores no row again (review #1, 2026-11-15): which way the rows are
/// stored changes only with a save of the gateway settings, so replicas on
/// two versions never undo each other's rows.
pub async fn provider_credentials_notice(state: &AppState, store: &dyn ManagementStore, encrypt: bool) -> Result<(), sqlx::Error> {
    let rows = store.list_provider_configs().await?;
    let named = |keeps: fn(&ProviderSettings) -> bool| -> Vec<String> {
        rows.iter().filter(|r| parse_settings(r).is_ok_and(|s| keeps(&s))).map(|r| r.provider.clone()).collect()
    };
    let (plain, redacted) = (named(keeps_plain_credentials), named(keeps_redacted));
    let keyed = state.secrets_key.is_some();
    if !keyed && !plain.is_empty() {
        tracing::warn!(
            providers = ?plain,
            "these runtime provider configs keep credentials (extra_headers values, URL user info) in plain text in the database \
             (provider_configs.settings_json): set LITEGEN__SECRETS_KEY, then turn on the gateway setting encrypt_provider_credentials to have them encrypted"
        );
    }
    if !keyed && encrypt {
        tracing::warn!(
            "the gateway setting encrypt_provider_credentials is on, but LITEGEN__SECRETS_KEY isn't set on this replica: \
             it can't read encrypted credentials, and refuses provider saves that hold credentials"
        );
    }
    if keyed && !encrypt {
        if !redacted.is_empty() {
            tracing::warn!(
                providers = ?redacted,
                "these runtime provider configs keep encrypted credentials although encrypt_provider_credentials is off, and a version \
                 before 2026-11-15 would send [redacted] in their place: before a rollback, save the gateway settings \
                 (PUT /v1/admin/settings) to store them as older versions read them"
            );
        }
        if plain.is_empty() {
            tracing::info!(
                "the gateway setting encrypt_provider_credentials is off, so provider configs saved through the admin API keep their \
                 extra_headers values and URL user info in plain text in the database: turn it on (PUT /v1/admin/settings) once every \
                 replica runs this version; a single replica can turn it on now"
            );
        } else {
            tracing::warn!(
                providers = ?plain,
                "these runtime provider configs keep credentials (extra_headers values, URL user info) in plain text in the database, \
                 since the gateway setting encrypt_provider_credentials is off: turn it on (PUT /v1/admin/settings) once every replica \
                 runs this version; a single replica can turn it on now"
            );
        }
    }
    if keyed && encrypt && !plain.is_empty() {
        tracing::warn!(
            providers = ?plain,
            "these runtime provider configs keep credentials in plain text although encrypt_provider_credentials is on (saved by a \
             version before 2026-11-15, or by a replica without LITEGEN__SECRETS_KEY): save the gateway settings (PUT /v1/admin/settings) \
             to encrypt them"
        );
    }
    Ok(())
}

/// Say it in the log when whoever signs up can spend without end on the
/// gateway's vendor accounts: they own an organization, whose limits are theirs
/// to set, and the operator set none for those that have none. A start says it,
/// and so does every change of the settings or of a vendor's key that leaves it
/// so: the next start may be weeks away.
pub async fn warn_of_sign_ups_without_a_budget(state: &AppState) {
    if let Some(warning) = sign_ups_without_a_budget(state).await {
        tracing::warn!("{warning}");
    }
}

async fn sign_ups_without_a_budget(state: &AppState) -> Option<String> {
    let open = state.mode == Mode::Hosted && (state.allow_password || !state.oauth.enabled_providers().is_empty());
    if !open || state.router.default_budget(EntityType::OrgCap).is_some() {
        return None;
    }
    let mut vendors = state.router.registry.configured_provider_names().await;
    vendors.retain(|name| name != "mock");
    (!vendors.is_empty()).then(|| {
        format!(
            "anyone can sign up here and generate on the gateway's own vendor keys ({}) with no budget of yours to hold them: an \
             organization's limits are its Owner's to change. Set default_org_max_budget_usd (PUT /v1/admin/settings, or litegen.yaml): \
             the most each organization may spend on them, or 0 for only what runs on a vendor key of its own",
            vendors.join(", ")
        )
    })
}

/// Apply everything the management API stored to a freshly built gateway. A
/// model that doesn't hold up is logged and left out, and a provider whose row
/// can't be applied is logged and out of service. Settings or routes that
/// can't be read are an error, and the start is refused (`main.rs`): nothing
/// is in force yet that could stay.
pub async fn apply_at_boot(state: &AppState) -> Result<BootReport, sqlx::Error> {
    let Some(store) = state.db.management() else { return Ok(BootReport::default()) };
    let mut report = BootReport::default();

    let gateway = load_gateway_settings(store).await?;
    let encrypt = encrypts_credentials(&gateway);
    let routes = load_routes(store).await?;
    report.routes_overridden = routes.is_some();
    state.router.set_overrides(crate::proxy::router::RuntimeOverrides { model_routes: routes.map(|r| r.iter().map(route_spec_to_config).collect()), gateway });

    for row in store.list_runtime_models().await? {
        if apply_runtime_model(state, &row) {
            report.runtime_models += 1;
        } else {
            report.skipped_models += 1;
        }
        state.router.applied_runtime().models.insert(row.id.clone(), row.updated_at);
    }

    for (id, disabled) in store.list_model_states().await? {
        state.registry.set_disabled(&id, disabled);
        if disabled {
            report.disabled_models += 1;
        }
    }

    // Said once; the start stores no provider row again (review #1).
    if let Err(e) = provider_credentials_notice(state, store, encrypt).await {
        tracing::warn!(error = %e, "could not read the runtime provider configs to say how their credentials are stored");
    }
    let providers = store.list_provider_configs().await?;
    for row in &providers {
        match apply_provider(state, store, &row.provider).await {
            Ok(_) => {
                report.provider_configs += 1;
                state.router.applied_runtime().providers.insert(row.provider.clone(), row.updated_at);
            }
            // What it says, its host and its switch included, can't be told,
            // so the vendor isn't called on the config file's settings either.
            Err(e) => {
                tracing::error!(
                    provider = %row.provider,
                    error = %e,
                    "this provider's stored config can't be applied, so the provider is out of service: give this replica the \
                     LITEGEN__SECRETS_KEY it was saved with, or delete it (DELETE /v1/admin/providers/{{name}}) to go back to the config file's"
                );
                remember_stored(state, &row.provider);
                state.router.registry.set_unreadable(&row.provider).await;
            }
        }
    }
    let own_keys = super::stored_keys::of_the_operator(state).await.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "could not read the vendor keys saved under Providers to say which others they hide");
        Vec::new()
    });
    if let Some(said) = super::saved_over::notice(state, &providers, &own_keys) {
        tracing::warn!("{said}");
    }
    warn_of_sign_ups_without_a_budget(state).await;
    Ok(report)
}

/// Collapse a model-mapping/extra-header map for comparisons in tests.
#[cfg(test)]
pub(crate) fn sorted(m: &std::collections::HashMap<String, String>) -> Vec<(String, String)> {
    let mut v: Vec<_> = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_provider_that_fails_to_apply_gets_its_own_warning_a_minute() {
        // The throttles are process-wide, so these names belong to this test.
        let (a, b) = (format!("test-a-{}", uuid::Uuid::new_v4()), format!("test-b-{}", uuid::Uuid::new_v4()));
        assert!(not_applied_warning_due(&a), "the first failure of a provider warns");
        assert!(!not_applied_warning_due(&a), "and then not again within the minute");
        assert!(not_applied_warning_due(&b), "another provider's failure is not hidden by it");
        assert!(!not_applied_warning_due(&b));
    }

    /// N5 (P11's guard): a refresh that panics is logged, and the sync goes on
    /// at its next tick; it used to end the task, so this replica stopped
    /// taking other replicas' saves until a restart.
    #[tokio::test]
    async fn the_sync_goes_on_after_a_refresh_panicked() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let refreshes = Arc::new(AtomicUsize::new(0));
        let counted = refreshes.clone();
        let sync = spawn_sync_loop(Duration::from_millis(20), None, move || {
            let n = counted.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    panic!("a refresh that panics");
                }
                Ok::<bool, sqlx::Error>(false)
            }
        });
        for _ in 0..150 {
            if refreshes.load(Ordering::SeqCst) >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let finished = sync.is_finished();
        sync.abort();
        assert!(refreshes.load(Ordering::SeqCst) >= 3, "the sync stopped at the panic (task finished: {finished})");
    }

    /// With the database away each of a refresh's reads waits half a minute for
    /// a connection, one after the other. What is in force is what an operator
    /// looks at just then, so their page waits for a few seconds of it.
    #[tokio::test]
    async fn what_this_replica_has_is_shown_soon_while_the_database_is_away() {
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let cache = Arc::new(crate::proxy::cache::GenerationCache::new(&crate::config::CacheGlobalConfig::default()));
        let router = crate::proxy::router::ProxyRouter::new(
            Arc::new(crate::proxy::registry::ProviderRegistry::new()),
            cache,
            Arc::new(crate::config::AppConfig::default()),
        );
        let state = AppState {
            router: Arc::new(router),
            db: db.clone(),
            master_key: None,
            registry: Arc::new(crate::capabilities::CapabilityRegistry::from_yaml_strs(&[]).unwrap()),
            materializer: Arc::new(crate::proxy::materializer::Materializer::new()),
            rate_limiter: Arc::new(crate::api::middleware::rate_limit::RateLimiter::new()),
            in_flight: Arc::new(crate::api::middleware::backpressure::InFlightLimit::new(1)),
            oauth: Default::default(),
            mode: crate::config::Mode::SingleTenant,
            secrets_key: None,
            dev: Default::default(),
            allow_password: true,
        };
        let mut taken = Vec::new();
        for _ in 0..10 {
            taken.push(db.pool().readers().acquire().await.unwrap());
        }
        tokio::time::pause();
        let began = tokio::time::Instant::now();
        catch_up(&state).await;
        assert!(began.elapsed() <= Duration::from_secs(6), "{:?}", began.elapsed());
    }

    #[tokio::test]
    async fn work_given_to_finish_even_if_dropped_outlives_a_dropped_caller() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let gate = Arc::new(Notify::new());
        let done = Arc::new(AtomicBool::new(false));
        let work = {
            let (gate, done) = (gate.clone(), done.clone());
            async move {
                gate.notified().await;
                done.store(true, Ordering::SeqCst);
            }
        };
        let caller = tokio::spawn(finish_even_if_dropped(work));
        tokio::task::yield_now().await;
        caller.abort();
        let _ = caller.await;
        gate.notify_one();
        for _ in 0..200 {
            if done.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the work was dropped with its caller");
    }

    fn spec(model: &str, provider: &str) -> RouteSpec {
        RouteSpec {
            model: model.into(),
            deployments: vec![RouteDeployment { provider: provider.into(), model: None, weight: 1, max_retries: 2, timeout_seconds: 60, rpm_limit: 0 }],
            strategy: None,
            cache_enabled: None,
            cache_ttl_seconds: None,
        }
    }

    #[test]
    fn routes_round_trip_through_config() {
        let mut r = spec("openai/*", "openai");
        r.strategy = Some("lowest_cost".into());
        r.cache_enabled = Some(true);
        r.cache_ttl_seconds = Some(60);
        assert_eq!(route_config_to_spec(&route_spec_to_config(&r)), r);
    }

    #[test]
    fn route_validation_names_the_problem() {
        assert!(validate_routes("routes", &[spec("openai/*", "openai")]).is_ok());
        assert!(validate_routes("routes", &[spec("", "openai")]).unwrap_err().contains("model"));
        assert!(validate_routes("routes", &[spec("x", "nope")]).unwrap_err().contains("unknown provider 'nope'"));
        let mut r = spec("x", "openai");
        r.strategy = Some("random".into());
        assert!(validate_routes("routes", &[r]).unwrap_err().contains("strategy"));
        let mut r = spec("x", "openai");
        r.deployments.clear();
        assert!(validate_routes("routes", &[r]).unwrap_err().contains("deployment"));
        let mut r = spec("x", "openai");
        r.deployments[0].weight = 0;
        assert!(validate_routes("routes", &[r]).unwrap_err().contains("weight"));
    }

    #[test]
    fn gateway_settings_validation() {
        assert!(validate_gateway_settings(&GatewaySettings::default()).is_ok());
        let bad = |s: GatewaySettings| validate_gateway_settings(&s).unwrap_err();
        assert!(bad(GatewaySettings { cost_markup_percent: Some(-1.0), ..Default::default() }).contains("markup"));
        assert!(bad(GatewaySettings { alert_webhook_url: Some("ftp://x".into()), ..Default::default() }).contains("alert_webhook_url"));
        assert!(bad(GatewaySettings { default_end_user_max_budget_usd: Some(Some(-2.0)), ..Default::default() }).contains("default_end_user"));
        assert!(bad(GatewaySettings { default_end_user_budget_duration: Some(Some("soon".into())), ..Default::default() }).contains("budget_duration"));
        assert!(bad(GatewaySettings { default_org_max_budget_usd: Some(Some(f64::NAN)), ..Default::default() }).contains("default_org_max_budget_usd"));
        assert!(bad(GatewaySettings { default_org_budget_duration: Some(Some("soon".into())), ..Default::default() }).contains("budget_duration"));
        assert!(validate_gateway_settings(&GatewaySettings {
            default_org_max_budget_usd: Some(Some(0.0)),
            default_org_budget_duration: Some(Some("30d".into())),
            ..Default::default()
        })
        .is_ok());
        assert!(
            bad(GatewaySettings { storage_access_signed_url_ttl_seconds: Some(59), ..Default::default() }).contains("storage_access_signed_url_ttl_seconds")
        );
        assert!(bad(GatewaySettings { storage_access_signed_url_ttl_seconds: Some(604_801), ..Default::default() }).contains("604800"));
        assert!(validate_gateway_settings(&GatewaySettings { storage_access_signed_url_ttl_seconds: Some(60), ..Default::default() }).is_ok());
        assert!(bad(GatewaySettings { storage_access_retention_days: Some(36_501), ..Default::default() }).contains("storage_access_retention_days"));
        assert!(validate_gateway_settings(&GatewaySettings { storage_access_retention_days: Some(36_500), ..Default::default() }).is_ok());
        assert!(validate_gateway_settings(&GatewaySettings { storage_access_retention_days: Some(0), ..Default::default() }).is_ok());
        for (s, field) in [
            (GatewaySettings { cache_ttl_seconds: Some(0), ..Default::default() }, "cache_ttl_seconds"),
            (GatewaySettings { cache_max_items: Some(1_000_001), ..Default::default() }, "cache_max_items"),
            (GatewaySettings { cache_max_bytes: Some(1_048_575), ..Default::default() }, "cache_max_bytes"),
            (GatewaySettings { cache_max_bytes: Some(68_719_476_737), ..Default::default() }, "cache_max_bytes"),
            (GatewaySettings { retry_max_retries: Some(6), ..Default::default() }, "retry_max_retries"),
            (GatewaySettings { retry_backoff_ms: Some(60_001), ..Default::default() }, "retry_backoff_ms"),
            (GatewaySettings { retry_backoff_ms: Some(2000), retry_max_backoff_ms: Some(1000), ..Default::default() }, "retry_max_backoff_ms"),
            (GatewaySettings { vendor_timeout_seconds: Some(4), ..Default::default() }, "vendor_timeout_seconds"),
            (GatewaySettings { circuit_breaker_threshold: Some(0), ..Default::default() }, "circuit_breaker_threshold"),
            (GatewaySettings { circuit_breaker_open_for_seconds: Some(3601), ..Default::default() }, "circuit_breaker_open_for_seconds"),
        ] {
            assert!(bad(s).contains(field), "{field}");
        }
        let fine = GatewaySettings {
            cache_enabled: Some(true),
            cache_ttl_seconds: Some(604_800),
            cache_max_items: Some(1),
            cache_max_bytes: Some(68_719_476_736),
            retry_max_retries: Some(0),
            retry_backoff_ms: Some(0),
            retry_max_backoff_ms: Some(60_000),
            vendor_timeout_seconds: Some(3600),
            circuit_breaker_threshold: Some(1000),
            circuit_breaker_open_for_seconds: Some(1),
            ..Default::default()
        };
        assert!(validate_gateway_settings(&fine).is_ok());
    }

    #[test]
    fn effective_config_layers_runtime_over_env() {
        let mut env = blank_env_config();
        env.api_key = Some("env-key".into());
        env.api_base = Some("https://env.example".into());
        env.region = Some("us-east-1".into());
        env.credentials_extra.insert("workspace_id".into(), "llm-env".into());
        let secrets = ProviderSecrets { api_key: None, ..Default::default() };
        let mut mapping = std::collections::HashMap::new();
        mapping.insert("a".to_string(), "b".to_string());
        let settings = ProviderSettings {
            api_base: Some("https://runtime.example".into()),
            model_mapping: Some(mapping.clone()),
            enabled: Some(false),
            ..Default::default()
        };
        let c = effective_config(Some(&env), &secrets, &settings);
        assert_eq!(c.api_key.as_deref(), Some("env-key"), "unset secret falls through to env");
        assert_eq!(c.api_base.as_deref(), Some("https://runtime.example"));
        assert_eq!(c.region.as_deref(), Some("us-east-1"));
        assert_eq!(c.credentials_extra["workspace_id"], "llm-env");
        let workspace = ProviderSettings { credentials_extra: Some([("workspace_id".to_string(), "llm-rt".to_string())].into()), ..Default::default() };
        assert_eq!(effective_config(Some(&env), &secrets, &workspace).credentials_extra["workspace_id"], "llm-rt");
        assert_eq!(sorted(&c.model_mapping), sorted(&mapping));
        assert!(!c.enabled);

        // A pool is used before a single key, so the env's would go on serving
        // over a key set at runtime.
        env.api_keys = Some("env-a:1,env-b:1".into());
        let c = effective_config(Some(&env), &ProviderSecrets { api_key: Some("rt".into()), ..Default::default() }, &ProviderSettings::default());
        assert_eq!((c.api_key.as_deref(), c.api_keys.as_deref()), (Some("rt"), None));
        let c = effective_config(Some(&env), &ProviderSecrets { api_keys: Some("rt:1".into()), ..Default::default() }, &ProviderSettings::default());
        assert_eq!((c.api_key.as_deref(), c.api_keys.as_deref()), (None, Some("rt:1")));
        let c = effective_config(Some(&env), &ProviderSecrets::default(), &settings);
        assert_eq!((c.api_key.as_deref(), c.api_keys.as_deref()), (Some("env-key"), Some("env-a:1,env-b:1")), "neither set at runtime: the env's stand");

        let c = effective_config(None, &ProviderSecrets { api_key: Some("rt".into()), ..Default::default() }, &ProviderSettings::default());
        assert_eq!(c.api_key.as_deref(), Some("rt"));
        assert!(c.enabled, "no env config defaults to enabled");
    }

    #[test]
    fn key_hints_never_reveal_short_secrets() {
        assert_eq!(key_hint("sk-abcdefgh1234").as_deref(), Some("…1234"));
        assert_eq!(key_hint("short").as_deref(), Some("…"));
    }

    #[test]
    fn provider_names_cover_every_adapter_once() {
        let names = all_provider_names();
        assert!(names.contains(&"openai") && names.contains(&"mock") && names.contains(&"fal"));
        let mut dedup = names.clone();
        dedup.dedup();
        assert_eq!(dedup.len(), names.len());
    }
}
