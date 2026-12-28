//! What somebody saved on the dashboard, or through the admin API, in place of what the config file or a variable says. The
//! saved one holds (`docs/configuration.md`, "Which source wins"), and of every other source that loses a start says so
//! (`config::load`). Whoever put a new key into `.env` for one that its vendor refused read there that it was in force.

use super::runtime::{effective_config, open_config};
use super::stored_keys::StoredKeys;
use super::types::{GatewaySettings, StoredProviderConfig};
use crate::api::middleware::AppState;
use crate::config::{AppConfig, ProviderEnvConfig};
use crate::providers::{PoolKey, ProviderCredentials, ProviderInstanceConfig};

/// What a start says of them, if there are any: the names of the settings and of what else sets each, never a value.
/// `providers` is what is stored of the providers, and `own_keys` the vendor keys that the operator's own organization saved. Those
/// are on another page of the dashboard, and so they are said to be.
pub fn notice(state: &AppState, providers: &[StoredProviderConfig], own_keys: &[StoredKeys]) -> Option<String> {
    let (config, saved) = (&state.router.config, state.router.overrides());
    let mut names: Vec<String> = settings_saved_over(config, &saved.gateway).into_iter().map(String::from).collect();
    if saved.model_routes.is_some_and(|routes| routes != config.model_routes) {
        names.push("model_routes".into());
    }
    for stored in providers {
        // One that can't be opened is out of service, and the log says that.
        let (Some(written), Ok((keys, settings))) = (config.providers.get(&stored.provider), open_config(state, stored)) else { continue };
        let now = effective_config(Some(written), &keys, &settings);
        names.extend(provider_saved_over(written, &now).into_iter().map(|name| format!("providers.{}.{name}", stored.provider)));
    }
    let mut own = Vec::new();
    for StoredKeys { provider, credentials } in own_keys {
        let (Some(written), Ok(credentials)) = (config.providers.get(provider), credentials) else { continue };
        own.extend(keys_saved_over(written, credentials).into_iter().map(|name| format!("providers.{provider}.{name}")));
    }
    // Its requests go out on its own key, whatever is saved for the gateway behind that.
    names.retain(|name| !own.contains(name));
    let behind = |name: &String, page: &str| Some(format!("{name} ({}{page})", config.who_sets(name)?));
    let hidden: Vec<String> =
        names.iter().filter_map(|name| behind(name, "")).chain(own.iter().filter_map(|name| behind(name, "; saved under Providers"))).collect();
    (!hidden.is_empty()).then(|| {
        format!(
            "saved on the dashboard or through the API, and so in force instead of what stands behind each: {}. To go by that again, take the saved one \
             back there (docs/configuration.md, \"Which source wins\")",
            hidden.join(", ")
        )
    })
}

/// The settings that `saved` has otherwise than `config`, by their names in the config file.
fn settings_saved_over(config: &AppConfig, saved: &GatewaySettings) -> Vec<&'static str> {
    // Taken apart whole, so that nobody adds a setting without a thought of this.
    let GatewaySettings {
        cost_markup_percent,
        alert_webhook_url: _,            // The config file has neither this
        encrypt_provider_credentials: _, // nor this.
        default_end_user_max_budget_usd,
        default_end_user_budget_duration,
        default_org_max_budget_usd,
        default_org_budget_duration,
        storage_access_mode,
        storage_access_owner_scope,
        storage_access_signed_url_ttl_seconds,
        storage_access_keep_outputs,
        storage_access_retention_days,
        storage_access_signed_links,
        cache_enabled,
        cache_ttl_seconds,
        cache_max_items,
        cache_max_bytes,
        cache_charge_hits,
        retry_max_retries,
        retry_backoff_ms,
        retry_max_backoff_ms,
        vendor_timeout_seconds,
        circuit_breaker_threshold,
        circuit_breaker_open_for_seconds,
    } = saved;
    fn other<T: PartialEq>(saved: &Option<T>, written: &T) -> bool {
        saved.as_ref().is_some_and(|saved| saved != written)
    }
    let (access, cache, retries, breaker) = (&config.storage_access, &config.cache, &config.retries, &config.circuit_breaker);
    // A default budget that is saved comes with its window; without an amount the config's holds, whole.
    let (end_user, org) = (default_end_user_max_budget_usd.flatten(), default_org_max_budget_usd.flatten());
    let window = |amount: Option<f64>, saved: &Option<Option<String>>, written: &Option<String>| amount.is_some() && saved.clone().flatten() != *written;
    let settings = [
        ("cost_markup_percent", other(cost_markup_percent, &config.cost_markup_percent)),
        ("default_end_user_max_budget_usd", end_user.is_some() && end_user != config.default_end_user_max_budget_usd),
        ("default_end_user_budget_duration", window(end_user, default_end_user_budget_duration, &config.default_end_user_budget_duration)),
        ("default_org_max_budget_usd", org.is_some() && org != config.default_org_max_budget_usd),
        ("default_org_budget_duration", window(org, default_org_budget_duration, &config.default_org_budget_duration)),
        ("storage_access.mode", other(storage_access_mode, &access.mode)),
        ("storage_access.owner_scope", other(storage_access_owner_scope, &access.owner_scope)),
        ("storage_access.signed_url_ttl_seconds", other(storage_access_signed_url_ttl_seconds, &access.signed_url_ttl_seconds)),
        ("storage_access.keep_outputs", other(storage_access_keep_outputs, &access.keep_outputs)),
        ("storage_access.retention_days", storage_access_retention_days.is_some() && *storage_access_retention_days != access.retention_days),
        ("storage_access.signed_links", other(storage_access_signed_links, &access.signed_links)),
        ("cache.enabled", other(cache_enabled, &cache.enabled)),
        ("cache.default_ttl_seconds", other(cache_ttl_seconds, &cache.default_ttl_seconds)),
        ("cache.max_items", other(cache_max_items, &cache.max_items)),
        ("cache.max_bytes", other(cache_max_bytes, &cache.max_bytes)),
        ("cache.charge_hits", other(cache_charge_hits, &cache.charge_hits)),
        ("retries.max_retries", other(retry_max_retries, &retries.max_retries)),
        ("retries.backoff_ms", other(retry_backoff_ms, &retries.backoff_ms)),
        ("retries.max_backoff_ms", other(retry_max_backoff_ms, &retries.max_backoff_ms)),
        ("server.vendor_timeout_secs", vendor_timeout_seconds.is_some() && *vendor_timeout_seconds != config.server.vendor_timeout_secs),
        ("circuit_breaker.threshold", other(circuit_breaker_threshold, &breaker.threshold)),
        ("circuit_breaker.open_for_seconds", other(circuit_breaker_open_for_seconds, &breaker.open_for_seconds)),
    ];
    settings.into_iter().filter(|(_, another)| *another).map(|(name, _)| name).collect()
}

/// The settings of a provider that `now`, in force, has otherwise than `written`, by their names below it in the config file.
fn provider_saved_over(written: &ProviderEnvConfig, now: &ProviderEnvConfig) -> Vec<&'static str> {
    let ProviderEnvConfig { api_key, api_keys, api_base, model_mapping, extra_headers, options, key_id, key_secret, region, credentials_extra, enabled } =
        written;
    // One key and a pool are one setting: either one saved takes the place of both.
    let keys = (api_key, api_keys) != (&now.api_key, &now.api_keys);
    let settings = [
        ("api_key", keys),
        ("api_keys", keys),
        ("key_id", *key_id != now.key_id),
        ("key_secret", *key_secret != now.key_secret),
        ("api_base", *api_base != now.api_base),
        ("region", *region != now.region),
        ("model_mapping", *model_mapping != now.model_mapping),
        ("extra_headers", *extra_headers != now.extra_headers),
        ("options", *options != now.options),
        ("credentials_extra", *credentials_extra != now.credentials_extra),
        ("enabled", *enabled != now.enabled),
    ];
    settings.into_iter().filter(|(_, another)| *another).map(|(name, _)| name).collect()
}

/// The settings of a provider that hold its keys in `written`, by their names below it in the config file, where an organization
/// has `saved` others: its requests go out on those.
fn keys_saved_over(written: &ProviderEnvConfig, saved: &ProviderCredentials) -> Vec<&'static str> {
    let keys = |config: &ProviderInstanceConfig| {
        let mut keys: Vec<String> = PoolKey::all_of(config).into_iter().map(|key| key.whole).collect();
        keys.sort_unstable();
        keys
    };
    let behind = keys(&crate::proxy::registry::build_instance_config(written));
    if behind.is_empty() || behind == keys(&ProviderInstanceConfig::default().with_credentials(saved.clone())) {
        return Vec::new();
    }
    let settings = [("api_key", &written.api_key), ("api_keys", &written.api_keys), ("key_id", &written.key_id), ("key_secret", &written.key_secret)];
    settings.into_iter().filter(|(_, key)| key.as_deref().is_some_and(|key| !key.trim().is_empty())).map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_budget_takes_its_window_along_and_one_taken_off_takes_nothing() {
        let config = AppConfig { default_org_max_budget_usd: Some(5.0), default_org_budget_duration: Some("1mo".into()), ..Default::default() };
        let over = |saved: GatewaySettings| settings_saved_over(&config, &saved);
        assert_eq!(over(GatewaySettings::default()), Vec::<&str>::new());
        assert_eq!(
            over(GatewaySettings { default_org_max_budget_usd: Some(None), default_org_budget_duration: Some(None), ..Default::default() }),
            Vec::<&str>::new()
        );
        assert_eq!(
            over(GatewaySettings { default_org_max_budget_usd: Some(Some(9.0)), ..Default::default() }),
            ["default_org_max_budget_usd", "default_org_budget_duration"]
        );
        let the_same =
            GatewaySettings { default_org_max_budget_usd: Some(Some(5.0)), default_org_budget_duration: Some(Some("1mo".into())), ..Default::default() };
        assert_eq!(over(the_same), Vec::<&str>::new());
    }

    #[test]
    fn the_keys_an_organization_saved_stand_in_front_of_others_and_not_of_the_same() {
        let written = |json: serde_json::Value| serde_json::from_value::<ProviderEnvConfig>(json).unwrap();
        let saved = |json: serde_json::Value| ProviderCredentials::from_json(&json);
        let one = written(serde_json::json!({ "api_key": "a", "region": "eu" }));
        assert_eq!(keys_saved_over(&one, &saved(serde_json::json!({ "api_keys": [{ "key": "b" }] }))), ["api_key"]);
        assert_eq!(keys_saved_over(&one, &saved(serde_json::json!({ "api_key": "a" }))), Vec::<&str>::new(), "the same key");
        let pool = written(serde_json::json!({ "api_key": "a", "api_keys": "b,c" }));
        assert_eq!(keys_saved_over(&pool, &saved(serde_json::json!({ "api_keys": "c,b" }))), Vec::<&str>::new(), "the same pool, in another order");
        assert_eq!(keys_saved_over(&pool, &saved(serde_json::json!({ "api_key": "b" }))), ["api_key", "api_keys"]);
        let pair = written(serde_json::json!({ "key_id": "AKIA1", "key_secret": "s" }));
        assert_eq!(
            keys_saved_over(&pair, &saved(serde_json::json!({ "credential_sets": [{ "key_id": "AKIA2", "key_secret": "s" }] }))),
            ["key_id", "key_secret"]
        );
        let mistyped = saved(serde_json::json!({ "credential_sets": [{ "key_id": "AKIA1", "key_secret": "another" }] }));
        assert_eq!(keys_saved_over(&pair, &mistyped), ["key_id", "key_secret"], "the same id with another secret");
        assert_eq!(
            keys_saved_over(
                &written(serde_json::json!({ "api_key": " ", "api_base": "https://proxy.example" })),
                &saved(serde_json::json!({ "api_key": "b" }))
            ),
            Vec::<&str>::new(),
            "nothing stands behind it"
        );
    }

    #[test]
    fn a_pool_that_is_saved_takes_the_place_of_a_key_and_a_pool() {
        let of = |json: serde_json::Value| serde_json::from_value::<ProviderEnvConfig>(json).unwrap();
        let written = of(serde_json::json!({ "api_key": "a", "api_keys": "b,c", "region": "eu" }));
        assert_eq!(provider_saved_over(&written, &written), Vec::<&str>::new());
        let now = of(serde_json::json!({ "api_keys": "d", "region": "eu", "enabled": false }));
        assert_eq!(provider_saved_over(&written, &now), ["api_key", "api_keys", "enabled"]);
    }
}
