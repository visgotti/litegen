//! A vendor's API as its adapter is set up to call it: where it is, with which
//! key, through which client. Every adapter that calls with a key holds one
//! [`VendorApi`] and builds its requests from it, for
//! [`vendor_call::send`](super::vendor_call::send) to send. A vendor whose
//! requests are signed over their body (Bedrock, Tencent Cloud) builds its own.

use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder};

use super::auth::{AuthSpec, ProviderCredentials};
use super::key_check::Question;
use super::{ApiKeyPool, KeyCheck, ProviderError, ProviderInstanceConfig};

pub(crate) struct VendorApi {
    /// The provider, as the config and the catalog name it.
    provider: &'static str,
    /// The vendor's documented production base, which `api_base` replaces.
    home: &'static str,
    auth: AuthSpec,
    /// How long one call may take.
    within: Duration,
    /// For its API alone, never a result's download: it carries the operator's
    /// `extra_headers`.
    pub(crate) client: Client,
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
}

impl VendorApi {
    pub(crate) fn new(provider: &'static str, home: &'static str, auth: AuthSpec, within: Duration) -> Self {
        Self { provider, home, auth, within, client: super::api_client(within, &Default::default()), config: None, key_pool: None }
    }

    /// Take the operator's settings, with the operator's own key in them or an
    /// org's.
    pub(crate) fn configure(&mut self, mut config: ProviderInstanceConfig) {
        if config.credentials.api_key.is_none() && !config.api_key.is_empty() {
            config.credentials.api_key = Some(config.api_key.clone());
        }
        self.key_pool = ApiKeyPool::of(&config.api_keys, config.credentials.api_key.as_deref());
        self.client = super::api_client(self.within, &config.extra_headers);
        self.config = Some(config);
    }

    /// Whether it has a key to call with.
    pub(crate) fn is_configured(&self) -> bool {
        self.key_pool.is_some() || self.config.as_ref().is_some_and(|c| self.auth.is_satisfied_by(&c.credentials))
    }

    pub(crate) fn config(&self) -> Option<&ProviderInstanceConfig> {
        self.config.as_ref()
    }

    /// Where the API is, without a slash at its end.
    pub(crate) fn base(&self) -> &str {
        self.config.as_ref().and_then(|c| c.api_base.as_deref()).unwrap_or(self.home).trim_end_matches('/')
    }

    /// The credential of a call. From a pool it is the job's own key, the same
    /// for every call of one job ([`JobKey`](super::JobKey)), so ask for it at
    /// each call and keep none.
    pub(crate) fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let creds = self.config.as_ref().map(|c| c.credentials.clone()).ok_or_else(|| ProviderError::NotConfigured(self.provider.into()))?;
        Ok(match &self.key_pool {
            Some(pool) => creds.with_api_key(pool.next().to_string()),
            None => creds,
        })
    }

    /// A call to `path` of the API, with its key.
    pub(crate) fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, ProviderError> {
        self.request_to(method, &format!("{}/{}", self.base(), path.trim_start_matches('/')))
    }

    pub(crate) fn get(&self, path: &str) -> Result<RequestBuilder, ProviderError> {
        self.request(Method::GET, path)
    }

    pub(crate) fn post(&self, path: &str) -> Result<RequestBuilder, ProviderError> {
        self.request(Method::POST, path)
    }

    /// A call, with the key, to a URL the vendor named for a job. The caller has
    /// checked that it is the vendor's own: the key goes wherever this does.
    pub(crate) fn request_to(&self, method: Method, url: &str) -> Result<RequestBuilder, ProviderError> {
        super::auth::apply(&self.auth, &self.creds()?, self.client.request(method, url))
    }

    /// The name the vendor gets for catalog model `id`: `native`, unless the
    /// operator mapped it (`model_mapping`).
    pub(crate) fn wire_model<'a>(&'a self, id: &str, native: &'a str) -> &'a str {
        super::wire_model(self.config(), id, native)
    }

    /// Ask the vendor whether it takes the key.
    pub(crate) async fn check_key(&self, question: &Question) -> KeyCheck {
        self.check_key_at(self.base(), question).await
    }

    /// [`Self::check_key`], for a vendor that answers the question at another
    /// address of its own than its calls go to.
    pub(crate) async fn check_key_at(&self, base: &str, question: &Question) -> KeyCheck {
        question.ask(&self.client, base, &self.auth, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ApiKeyEntry;

    fn acme() -> VendorApi {
        VendorApi::new("acme", "https://api.acme.test/v1/", AuthSpec::raw_header("x-key"), Duration::from_secs(60))
    }

    fn configured(config: ProviderInstanceConfig) -> VendorApi {
        let mut api = acme();
        api.configure(config);
        api
    }

    fn sent(request: RequestBuilder) -> (String, String) {
        let request = request.build().unwrap();
        (request.url().to_string(), request.headers()["x-key"].to_str().unwrap().to_string())
    }

    /// Without a config, or with one that holds no key, it is not configured,
    /// and never panics.
    #[test]
    fn without_a_key_it_is_not_configured() {
        assert!(!acme().is_configured());
        assert!(matches!(acme().get("me"), Err(ProviderError::NotConfigured(p)) if p == "acme"));
        assert!(!configured(ProviderInstanceConfig::default()).is_configured());
    }

    /// The key counts wherever the config holds it: the plain field, the
    /// credentials an org stored, or a pool.
    #[test]
    fn a_key_is_found_wherever_the_config_holds_it() {
        let entry = ApiKeyEntry { key: "k".into(), weight: 1, label: None };
        let stored = ProviderCredentials { api_key: Some("k".into()), ..Default::default() };
        for config in [
            ProviderInstanceConfig { api_key: "k".into(), ..Default::default() },
            ProviderInstanceConfig { credentials: stored, ..Default::default() },
            ProviderInstanceConfig { api_keys: vec![entry], ..Default::default() },
        ] {
            let api = configured(config);
            assert!(api.is_configured());
            assert_eq!(sent(api.get("me").unwrap()), ("https://api.acme.test/v1/me".to_string(), "k".to_string()));
        }
    }

    /// The operator's base replaces the vendor's, with or without a slash at
    /// its end, and a URL the vendor named is called as it is.
    #[test]
    fn the_operators_base_replaces_the_vendors() {
        for base in ["https://proxy.test/acme", "https://proxy.test/acme/"] {
            let api = configured(ProviderInstanceConfig { api_key: "k".into(), api_base: Some(base.into()), ..Default::default() });
            for path in ["tasks", "/tasks"] {
                assert_eq!(sent(api.post(path).unwrap()).0, "https://proxy.test/acme/tasks");
            }
            assert_eq!(sent(api.request_to(Method::GET, "https://eu.acme.test/tasks/1").unwrap()).0, "https://eu.acme.test/tasks/1");
        }
    }
}
