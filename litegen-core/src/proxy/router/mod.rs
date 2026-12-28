use crate::proxy::cache::{AnswerToCache, CacheOutcome, CachePolicy};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;
use tracing::{debug, info, warn};

use crate::api::middleware::rate_limit::RateLimiter;
use crate::capabilities::{CapabilityRegistry, ModelSchema};
use crate::config::AppConfig;
use crate::providers::{
    apply_markup, GenerationOutput, ImageExtras, JobKey, Model3dExtras, Model3dGenerationHandle, ProviderCredentials, ProviderError, VideoExtras,
    VideoGenerationHandle,
};
use crate::proxy::cache::GenerationCache;
use crate::proxy::circuit_breaker::CircuitBreaker;
use crate::proxy::materializer::MaterializedRequest;
use crate::proxy::registry::ProviderRegistry;
use crate::types::*;
// USD per internal token, the one rate: every `UsageInfo` the router mints,
// submit and poll alike, converts at the rate a row answer uses, or the same
// generation would quote two different token counts.
use crate::types::generation::USD_PER_TOKEN;
// Now in util (engine boundary, D6); kept at this path for its callers.
pub use crate::util::content::{image_content_type, sha256_hex};

/// What a vendor said when it refused or failed (PixelGenie L15): its HTTP
/// status, its own error code and its message, read from the error shapes
/// vendors use (`{"error": {"message", "code"}}`, fal's `detail` list,
/// `{"code", "message"}` envelopes).
pub use crate::types::VendorError;

mod dispatch;
mod error;
mod image;
mod keys;
mod model3d;
mod operator;
mod plan;
mod rehost;
mod video;
pub use self::{error::*, image::*, model3d::*, operator::*, plan::*, rehost::*, video::*};

/// How long the router keeps a submitted video or 3D job in memory. The poller
/// reaps a generation still active after 2 hours, so a job older than this has
/// a terminal row and nothing left to poll it through.
const JOB_MAX_AGE_SECS: i64 = 3 * 60 * 60;

/// An in-flight video job, with the provider instance that took it and the
/// `usage` triple quoted when it was submitted.
///
/// - **`provider`:** an org's own key when it brought one, which a client's
///   poll must use too (the platform's key knows nothing of the job). As
///   `Model3dJob.provider`.
/// - **`usage`:** the consumer contract reads it off the POLL response, not
///   the submit response (a client that submits and polls from different
///   processes only ever sees the poll). Carrying the submit-time triple lets
///   every poll report the identical `cost_usd` / `tokens` / `cost_source`
///   the submit quoted and the generations row persisted, with no DB round
///   trip and no dependence on the row insert (which the submit handler
///   spawns) having landed yet.
#[derive(Clone)]
struct VideoJob {
    handle: VideoGenerationHandle,
    /// The model that was asked for: the handle names the row that runs, which
    /// is another one's when a route's deployment runs a row of its own.
    model: String,
    usage: Option<UsageInfo>,
    provider: Arc<dyn crate::providers::VideoProvider>,
    /// Which of the provider's keys took it. Its polls go out on that one.
    key: JobKey,
    /// When it was submitted (tokio's clock, so tests can age it): a job past
    /// [`JOB_MAX_AGE_SECS`] is let go at the next submit.
    submitted: tokio::time::Instant,
}

/// The calling org's own provider credentials (BYO) for one request, each
/// under the provider it was stored for.
///
/// A request reaches a vendor directly (the model's provider) or through a
/// model route's deployments, which may name other providers. Each gets only
/// the credential the org stored for its own provider, or none, and then the
/// platform's key, as a direct request to that provider would (registry
/// BYO-ROUTE, code review 2026-11-11). `Debug` names the providers only:
/// the credentials are secrets.
#[derive(Clone, Default)]
pub struct OrgCredentials {
    own: HashMap<String, ProviderCredentials>,
    /// Whether the gateway's keys are closed to the request ([`Self::alone`]).
    alone: bool,
    /// Whether these are the operator's own too ([`Self::of_the_operator`]).
    operators: bool,
}

/// Whose vendor keys a request may run on: its org's own, the gateway's, or, on
/// a model route over several vendors, some deployments on one and some on the
/// other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    Own,
    Gateways,
    Either,
}

impl Keys {
    /// All of `found` together. A request that can go out on none costs the
    /// gateway nothing.
    fn of(found: &[Keys]) -> Self {
        match (found.contains(&Keys::Own), found.contains(&Keys::Gateways)) {
            (_, false) => Keys::Own,
            (false, true) => Keys::Gateways,
            (true, true) => Keys::Either,
        }
    }
}

/// The most a request may come to, by whose vendor key it runs on: the dearest
/// of the deployments that key serves, 0 where it serves none.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Dearest {
    pub on_its_own: f64,
    pub on_the_gateways: f64,
}

impl Dearest {
    /// Of a request that goes to one provider, at `usd`.
    pub fn on(keys: Keys, usd: f64) -> Self {
        match keys {
            Keys::Own => Self { on_its_own: usd, on_the_gateways: 0.0 },
            Keys::Gateways => Self { on_its_own: 0.0, on_the_gateways: usd },
            Keys::Either => Self { on_its_own: usd, on_the_gateways: usd },
        }
    }

    pub fn of_all(self) -> f64 {
        self.on_its_own.max(self.on_the_gateways)
    }

    /// Each as `price` makes it: with the gateway's markup, say.
    pub fn each(self, price: impl Fn(f64) -> f64) -> Self {
        Self { on_its_own: price(self.on_its_own), on_the_gateways: price(self.on_the_gateways) }
    }
}

impl OrgCredentials {
    /// One provider's credential, as a direct request resolves it.
    pub fn of(provider: &str, creds: Option<ProviderCredentials>) -> Self {
        let mut all = Self::default();
        if let Some(c) = creds {
            all.insert(provider, c);
        }
        all
    }

    /// Add the org's credential for `provider`.
    pub fn insert(&mut self, provider: &str, creds: ProviderCredentials) {
        self.own.insert(provider.to_string(), creds);
    }

    /// The org's credential for `provider`, if it stored one.
    pub fn get(&self, provider: &str) -> Option<ProviderCredentials> {
        self.own.get(provider).cloned()
    }

    /// These, where the org is the `operators` own or a customer's: the
    /// operator hears of a key of theirs that a vendor turns down, and nobody
    /// but its org of a customer's (`management::stored_keys`).
    pub fn of_the_operator(self, operators: bool) -> Self {
        Self { operators, ..self }
    }

    /// These and none of the gateway's: what is left to a request that the
    /// gateway's operator's budget for its org doesn't cover.
    pub fn alone(self) -> Self {
        Self { alone: true, ..self }
    }

    /// Whether a call to `provider` would need the gateway's key, which the
    /// request may not use.
    pub fn closed_to(&self, provider: &str) -> bool {
        self.alone && !self.has(provider)
    }

    /// Whether the org stored a credential for `provider`.
    pub fn has(&self, provider: &str) -> bool {
        self.own.contains_key(provider)
    }
}

/// Which providers can serve one caller, and so whether a generation of a
/// model would reach a vendor for them (L14; FU-ROUTE, follow-ups
/// 2026-11-13). The generation and quote routes ask it before anything is
/// reserved, and `GET /v1/models` serves its answer as `is_available`, so the
/// two agree. Each provider's answer is kept per medium, so a listing asks
/// each once.
pub struct Reach<'a> {
    router: &'a ProxyRouter,
    /// The rows a route's deployments may run.
    catalog: &'a CapabilityRegistry,
    /// The caller's org's own vendor keys, with what stands beside each.
    org: &'a OrgCredentials,
    known: HashMap<(String, &'static str), bool>,
    /// What can't work beside the caller's key there, if anything.
    faults: HashMap<(String, &'static str), Option<String>>,
}

impl<'a> Reach<'a> {
    pub fn new(router: &'a ProxyRouter, catalog: &'a CapabilityRegistry, org: &'a OrgCredentials) -> Self {
        Self { router, catalog, org, known: HashMap::new(), faults: HashMap::new() }
    }

    /// Ok when a generation of `schema` would reach a vendor for this caller,
    /// else the 400 `provider_not_configured` it would answer.
    ///
    /// - **A model route in effect** ([`ProxyRouter::route_of`]: image
    ///   generations and videos, never segmentation or 3D): the route alone
    ///   decides, as dispatch sends the model to its deployments only. Served
    ///   when one of them can be; the refusal names the route's providers, as
    ///   the router's own answer does when it finds none it can use.
    /// - **Otherwise** the model's own provider, on the org's key or the
    ///   gateway's instance: the test generations have always made.
    ///
    /// Either way the key must have beside it what the row that runs needs
    /// (`needs_setting`).
    pub async fn serves(&mut self, schema: &ModelSchema) -> Result<(), ProxyError> {
        let Some(route) = self.router.route_of(schema) else {
            let provider = &schema.provider;
            let own = !self.router.registry.is_off(provider).await
                && !self.org.closed_to(provider)
                && (self.org.has(provider) || self.router.has_provider(schema.media_type, provider).await);
            if !own {
                return Err(self.router.not_served(provider).await);
            }
            let lacks = self.key_lacks(schema.media_type, provider, &schema.id, schema.needs_setting.as_deref()).await;
            return lacks.map_or(Ok(()), |why| Err(ProxyError::ProviderNotConfigured { provider: provider.clone(), detail: Some(why) }));
        };
        let mut skipped = Vec::with_capacity(route.deployments.len());
        for deployment in &route.deployments {
            match self.why_not(schema, deployment).await {
                None => return Ok(()),
                Some(why) => skipped.push((deployment.provider.clone(), why)),
            }
        }
        Err(not_configured_route(&schema.id, skipped))
    }

    /// Why `deployment` of a route can't serve a request for `schema`, if it
    /// can't: there is nothing to call its provider with, or what there is
    /// lacks a setting the row it runs needs.
    async fn why_not(&mut self, schema: &ModelSchema, deployment: &crate::config::DeploymentConfig) -> Option<Skip> {
        let provider = &deployment.provider;
        if !self.can_serve(schema.media_type, provider).await {
            return Some(self.router.no_adapter(provider).await);
        }
        let own = self.router.own_row_of(deployment, schema).await;
        let (row, needs) = match &own {
            Some(id) => (id, self.catalog.setting_needed_by(id)),
            None => (&schema.id, schema.needs_setting.clone()),
        };
        self.key_lacks(schema.media_type, provider, row, needs.as_deref()).await.map(|why| Skip::NotConfigured(Some(why)))
    }

    /// [`ProxyRouter::key_lacks`] of the key this caller has at `provider`.
    /// What can't work there is asked once: it holds for all its models of a
    /// medium.
    async fn key_lacks(&mut self, medium: crate::capabilities::MediaType, provider: &str, row: &str, needs: Option<&str>) -> Option<String> {
        let creds = self.org.own.get(provider);
        if let Some(missing) = self.router.missing_setting(provider, row, needs, creds).await {
            return Some(missing);
        }
        let key = (provider.to_string(), medium.as_str());
        if !self.faults.contains_key(&key) {
            let fault = self.router.registry.settings_fault(provider, medium, creds).await;
            self.faults.insert(key.clone(), fault);
        }
        self.faults[&key].clone()
    }

    /// Whether a route's deployment on `provider` can serve a `medium` request
    /// for this caller, as dispatch decides (`*_provider_for_request`): never
    /// on a provider the operator turned off; on the org's key when it stored
    /// one, if the provider has an adapter for the medium; otherwise on the
    /// gateway's instance, if it holds one and the caller may use it.
    async fn can_serve(&mut self, medium: crate::capabilities::MediaType, provider: &str) -> bool {
        let key = (provider.to_string(), medium.as_str());
        if let Some(&known) = self.known.get(&key) {
            return known;
        }
        let known = if self.router.registry.is_off(provider).await {
            false
        } else if self.org.has(provider) {
            adapts(medium, provider)
        } else {
            !self.org.closed_to(provider) && self.router.has_provider(medium, provider).await
        };
        self.known.insert(key, known);
        known
    }
}

/// Whether `provider` has an adapter for `medium`, which is what an org's own
/// key builds for it (`proxy::registry::build_*_provider`, mirrored by the
/// registry's lists).
fn adapts(medium: crate::capabilities::MediaType, provider: &str) -> bool {
    use crate::capabilities::MediaType as M;
    use crate::proxy::registry::{IMAGE_PROVIDERS, MODEL3D_PROVIDERS, VIDEO_PROVIDERS};
    match medium {
        M::Image => IMAGE_PROVIDERS,
        M::Video => VIDEO_PROVIDERS,
        M::Model3d => MODEL3D_PROVIDERS,
    }
    .contains(&provider)
}

impl std::fmt::Debug for OrgCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut providers: Vec<&str> = self.own.keys().map(String::as_str).collect();
        providers.sort_unstable();
        f.debug_tuple("OrgCredentials").field(&providers).finish()
    }
}

/// An in-flight 3D job.
///
/// Carries the containers promised to the caller at submit time alongside the
/// handle, rather than on `Model3dGenerationHandle`, so no adapter can forget
/// to populate them: the router stamps this from the validated extras at the
/// one point a job is tracked, and every observer of completion reads it back
/// from here. It is also written into `metadata.requested_formats` on the
/// terminal row, because the row outlives this map.
///
/// It also keeps the provider INSTANCE that submitted the job. With a per-org
/// BYO credential that instance is the only one holding the key the vendor
/// knows this job by: polling through the platform-default instance instead
/// asked the vendor with the operator's key (or no key at all), so a client's
/// `GET /v1/models3d/{id}` could never advance a BYO job and every one waited on
/// the background poller. The same instance answers `cancel`.
#[derive(Clone)]
struct Model3dJob {
    handle: Model3dGenerationHandle,
    usage: Option<UsageInfo>,
    /// What delivering it must do: the same plan the submit recorded on the
    /// row for the poller.
    delivery: crate::proxy::model3d_deliver::DeliveryPlan,
    provider: Arc<dyn crate::providers::Model3dProvider>,
    /// Which of the provider's keys took it. Its polls go out on that one.
    key: JobKey,
    /// Unix seconds at submit. Every poll reports this, not the poll time, so
    /// `created` means the same thing on every observer of one generation.
    created: i64,
}

/// The main proxy router that resolves model routes, applies routing
/// strategies (fallback, weighted, lowest-cost, lowest-latency), caching, and retries.
pub struct ProxyRouter {
    pub registry: Arc<ProviderRegistry>,
    pub cache: Arc<GenerationCache>,
    pub config: Arc<AppConfig>,
    /// How fast each provider has answered lately, for each row it ran.
    latencies: std::sync::Mutex<HashMap<(String, String), plan::Latency>>,
    /// Each weighted route's place in its rotation, by its pattern.
    weighted_turns: std::sync::Mutex<HashMap<String, usize>>,
    /// The deployments' `rpm_limit`s, shared by the replicas over Redis.
    deployment_limits: RateLimiter,
    /// In-flight video generation jobs, keyed by the locally-generated `litegen-vid-...` ID.
    video_jobs: Arc<tokio::sync::RwLock<HashMap<String, VideoJob>>>,
    /// In-flight 3D generation jobs, keyed by the local `litegen-3d-...` ID.
    model3d_jobs: Arc<tokio::sync::RwLock<HashMap<String, Model3dJob>>>,
    /// litegen's own store, for every result (S3 when configured, local
    /// otherwise).
    pub model3d_store: Arc<dyn crate::proxy::storage::ImageStorage>,
    /// Signs links to litegen's own stored files (`docs/storage-access.md`),
    /// keyed from the secrets key when it is set, otherwise from the key stored
    /// once in `server_secrets`. `new` builds a placeholder (keyed from the
    /// config's secrets key, or randomly without one) that `main` replaces
    /// through `with_link_signer` with the signer
    /// `access::signing::link_signer_for` picks.
    pub link_signer: Arc<crate::access::signing::LinkSigner>,
    /// Circuit breaker tracking consecutive failures per provider.
    pub circuit_breaker: Arc<CircuitBreaker>,
    /// The vendor keys that are left alone for a while.
    key_rests: Arc<dyn crate::proxy::key_rests::KeyRests>,
    /// Who hears of what the gateway's operator has to see to.
    operator: operator::Listener,
    /// Settings changed at runtime through the management API. Each set field
    /// overrides the matching `config` value for every request that follows.
    overrides: std::sync::RwLock<RuntimeOverrides>,
    /// The cache, retry, timeout and breaker settings in force, recomputed
    /// whenever the overrides change (`docs/gateway-settings.md`).
    settings: std::sync::RwLock<crate::management::settings::EffectiveSettings>,
    /// Bumped by every change of the overrides, so a settings refresh can
    /// tell a save landed while it was reading the database.
    overrides_version: std::sync::atomic::AtomicU64,
    /// The Redis several replicas share, when one is set (`docs/scaling.md`).
    shared: Option<Arc<crate::shared::SharedRedis>>,
    /// Which stored runtime models and provider configs this replica has
    /// applied, so a refresh can tell what changed in the database.
    applied_runtime: std::sync::Mutex<crate::management::runtime::AppliedRuntime>,
    /// Test only: a refresh's sync of a part stops right after its database
    /// read (see [`Self::pause_next_sync`]).
    #[cfg(test)]
    sync_pauses: std::sync::Mutex<HashMap<&'static str, Arc<crate::proxy::cache::LookupPause>>>,
}

/// Runtime overrides of [`AppConfig`] values, set through `/v1/admin/*`.
#[derive(Debug, Clone, Default)]
pub struct RuntimeOverrides {
    /// Replaces `config.model_routes` when set.
    pub model_routes: Option<Vec<crate::config::ModelRouteConfig>>,
    /// The stored gateway settings (markup, alerting, end-user defaults).
    pub gateway: crate::management::types::GatewaySettings,
}

impl ProxyRouter {
    /// A router that keeps what it makes where `config` says.
    ///
    /// # Panics
    ///
    /// When that is a bucket which can't be set up. A start looks first, to end in words, and brings the store it found
    /// ([`crate::start::store`], [`Self::over`]).
    pub fn new(registry: Arc<ProviderRegistry>, cache: Arc<GenerationCache>, config: Arc<AppConfig>) -> Self {
        let store = crate::proxy::storage::own_store(&config.image_storage, &config.server.public_base_url());
        Self::over(store.unwrap_or_else(|e| panic!("litegen's own store can't be set up: {e}")), registry, cache, config)
    }

    /// A router that keeps what it makes in `store`.
    pub fn over(
        store: Arc<dyn crate::proxy::storage::ImageStorage>,
        registry: Arc<ProviderRegistry>,
        cache: Arc<GenerationCache>,
        config: Arc<AppConfig>,
    ) -> Self {
        let cb = Arc::new(CircuitBreaker::new(config.circuit_breaker.threshold, std::time::Duration::from_secs(config.circuit_breaker.open_for_seconds)));
        let operator = operator::Listener::default();
        let model3d_store = Arc::new(operator::Watched::new(store, operator.clone()));
        let link_signer = Arc::new(crate::access::signing::LinkSigner::from_secrets_key(config.secrets_key.as_deref()));
        let settings = crate::management::settings::effective(&config, &Default::default());
        cache.reconfigure(settings.cache);
        Self {
            registry,
            cache,
            config,
            latencies: Default::default(),
            weighted_turns: Default::default(),
            deployment_limits: RateLimiter::new(),
            video_jobs: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            model3d_jobs: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            model3d_store,
            link_signer,
            circuit_breaker: cb,
            key_rests: Arc::new(crate::proxy::key_rests::LocalKeyRests::default()),
            operator,
            overrides: std::sync::RwLock::new(RuntimeOverrides::default()),
            settings: std::sync::RwLock::new(settings),
            overrides_version: std::sync::atomic::AtomicU64::new(0),
            shared: None,
            applied_runtime: std::sync::Mutex::new(Default::default()),
            #[cfg(test)]
            sync_pauses: Default::default(),
        }
    }

    /// litegen's own store as images are kept in it, and the prefix they have
    /// there: `image_storage.path_prefix` is a bucket's.
    pub fn image_home(&self) -> (Arc<dyn crate::proxy::storage::ImageStorage>, Option<String>) {
        let prefix = self.config.image_storage.path_prefix.clone().filter(|_| self.model3d_store.answers_by_url());
        (self.model3d_store.clone(), prefix)
    }

    /// What the files of generation `id` are called in a store: under
    /// `path_prefix`, else under `medium`.
    pub(crate) fn file_names(&self, id: &str, medium: &str, path_prefix: Option<&str>) -> crate::store::FileNames {
        crate::store::FileNames::of(id, medium, path_prefix, &*self.link_signer)
    }

    /// Share state with the other replicas through `shared`.
    pub fn with_shared(mut self, shared: Arc<crate::shared::SharedRedis>) -> Self {
        // The breaker's streaks move to Redis. Called right after `new`, so the
        // settings are the config's; gateway settings reconfigure it later.
        self.circuit_breaker = Arc::new(CircuitBreaker::with_store(
            self.config.circuit_breaker.threshold,
            std::time::Duration::from_secs(self.config.circuit_breaker.open_for_seconds),
            Arc::new(crate::shared::provider_breaker::RedisBreakerStore::new(shared.clone())),
        ));
        self.key_rests = Arc::new(crate::shared::key_rests::RedisKeyRests::new(shared.clone()));
        self.deployment_limits = RateLimiter::with_shared(shared.clone());
        // The cache gets a shared tier behind its own memory.
        self.cache.attach_shared(shared.clone());
        self.shared = Some(shared);
        self
    }

    /// Sign and verify links with `signer`, not the one `new` made from the
    /// config's secrets key. Called right after `new`, before the router is
    /// shared: `main` passes the key `access::signing::link_signer_for` picks,
    /// which may be the one stored in the database.
    pub fn with_link_signer(mut self, signer: Arc<crate::access::signing::LinkSigner>) -> Self {
        self.link_signer = signer;
        self
    }

    /// The Redis shared with the other replicas; `None` is a single replica.
    pub fn shared(&self) -> Option<&Arc<crate::shared::SharedRedis>> {
        self.shared.as_ref()
    }

    /// Test only: the next refresh's sync of `part` (`"runtime_models"` or
    /// `"model_states"`) stops right after its database read, and says so on
    /// `reached`. Per router, so tests running side by side don't trip each
    /// other.
    #[cfg(test)]
    pub(crate) fn pause_next_sync(&self, part: &'static str) -> Arc<crate::proxy::cache::LookupPause> {
        let pause = Arc::new(crate::proxy::cache::LookupPause { reached: tokio::sync::Notify::new(), resume: tokio::sync::Notify::new() });
        self.sync_pauses.lock().unwrap().insert(part, pause.clone());
        pause
    }

    #[cfg(test)]
    pub(crate) async fn pause_after_sync_read(&self, part: &'static str) {
        let pause = self.sync_pauses.lock().unwrap().remove(part);
        if let Some(pause) = pause {
            pause.reached.notify_one();
            pause.resume.notified().await;
        }
    }

    /// What this replica has applied of the stored runtime models and provider
    /// configs (`management::runtime::refresh`). Never hold it across an await.
    pub(crate) fn applied_runtime(&self) -> std::sync::MutexGuard<'_, crate::management::runtime::AppliedRuntime> {
        self.applied_runtime.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The cache, retry, timeout and breaker settings in force.
    pub fn settings(&self) -> crate::management::settings::EffectiveSettings {
        *self.settings.read().unwrap_or_else(|p| p.into_inner())
    }

    /// After attempt `attempt` (counted from 0, at most `max_retries` more
    /// follow) failed with `err`: whether to try again, having waited as the
    /// retry settings say (`retry_delay`). `may_resend` decides whether at all.
    async fn wait_to_retry(&self, attempt: u32, max_retries: u32, err: &ProviderError, vendor_accepted: bool) -> bool {
        if attempt >= max_retries || !may_resend(err, vendor_accepted) {
            return false;
        }
        match retry_delay(attempt + 1, err, &self.settings().retries, rand::random()) {
            Some(wait) => {
                if !wait.is_zero() {
                    info!(wait_ms = wait.as_millis() as u64, "waiting before a retry");
                    tokio::time::sleep(wait).await;
                }
                true
            }
            None => false,
        }
    }

    /// A snapshot of the runtime overrides.
    pub fn overrides(&self) -> RuntimeOverrides {
        self.overrides.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Replace the runtime overrides; applies to every request that follows.
    /// A change to one of them goes through [`Self::update_overrides`].
    pub fn set_overrides(&self, overrides: RuntimeOverrides) {
        self.apply_overrides(None, |current| *current = overrides);
    }

    /// Change the runtime overrides in place, for every request that follows:
    /// `change` runs under their write lock, so two changes at once to
    /// different fields both land (FU-LOCK). Reading them and then setting
    /// them whole let the one that wrote last put back the other's old value.
    pub fn update_overrides(&self, change: impl FnOnce(&mut RuntimeOverrides)) {
        self.apply_overrides(None, change);
    }

    /// How many times the overrides have changed.
    pub fn overrides_version(&self) -> u64 {
        self.overrides_version.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// [`Self::set_overrides`], unless they changed since `version` was read:
    /// a refresh whose database read raced a save never undoes the save.
    /// Whether it applied.
    pub fn set_overrides_unless_changed(&self, version: u64, overrides: RuntimeOverrides) -> bool {
        self.apply_overrides(Some(version), |current| *current = overrides)
    }

    /// Apply `change` to the overrides, unless they changed since version
    /// `expected`, and put the settings it makes in force. All of it happens
    /// under the overrides' write lock, the cache and breaker reconfiguring
    /// included, so two changes at once neither lose a field nor leave the
    /// cache or the breaker set by the older one.
    fn apply_overrides(&self, expected: Option<u64>, change: impl FnOnce(&mut RuntimeOverrides)) -> bool {
        use std::sync::atomic::Ordering;
        let mut guard = self.overrides.write().unwrap_or_else(|p| p.into_inner());
        if expected.is_some_and(|v| v != self.overrides_version.load(Ordering::SeqCst)) {
            return false;
        }
        change(&mut guard);
        let settings = crate::management::settings::effective(&self.config, &guard.gateway);
        self.overrides_version.fetch_add(1, Ordering::SeqCst);
        let previous = std::mem::replace(&mut *self.settings.write().unwrap_or_else(|p| p.into_inner()), settings);
        if settings.cache != previous.cache {
            self.cache.reconfigure(settings.cache);
        }
        if settings.breaker != previous.breaker {
            self.circuit_breaker.reconfigure(settings.breaker.threshold, settings.breaker.open_for);
        }
        true
    }

    /// What `read` makes of the stored gateway settings, as they are now.
    pub fn gateway<T>(&self, read: impl FnOnce(&crate::management::types::GatewaySettings) -> T) -> T {
        read(&self.overrides.read().unwrap_or_else(|p| p.into_inner()).gateway)
    }

    /// The markup in effect: the runtime override, else the config value.
    pub fn cost_markup_percent(&self) -> f64 {
        self.gateway(|settings| settings.cost_markup_percent).unwrap_or(self.config.cost_markup_percent)
    }

    /// The budget in effect for a principal of kind `t` that has no limits of
    /// its own: the runtime override, else the config's, each with its window.
    pub fn default_budget(&self, t: crate::management::types::EntityType) -> Option<crate::management::budget::DefaultBudget> {
        self.gateway(|settings| settings.default_budget(t)).or_else(|| self.config.default_budget(t))
    }

    /// The model routes in effect: the runtime override, else the config's.
    pub fn model_routes(&self) -> Vec<crate::config::ModelRouteConfig> {
        self.overrides.read().unwrap_or_else(|p| p.into_inner()).model_routes.clone().unwrap_or_else(|| self.config.model_routes.clone())
    }

    /// What `usd` of a vendor's work is charged, the markup included.
    fn usage(&self, usd: f64) -> UsageInfo {
        let (_, total) = apply_markup(usd, self.cost_markup_percent());
        UsageInfo { cost_usd: total, tokens: crate::providers::usd_to_tokens(total, USD_PER_TOKEN), cost_source: CostSource::Estimated }
    }

    // ─── Accessor helpers ───────────────────────────────────────────────

    /// Return the `provider_job_id` for an in-flight video job, if present.
    /// Used by the HTTP handler to persist the job id into the generations table.
    pub async fn get_provider_job_id(&self, local_id: &str) -> Option<String> {
        self.video_jobs.read().await.get(local_id).map(|j| j.handle.provider_job_id.clone())
    }

    /// Which of its provider's keys took an in-flight video or 3D job, as its
    /// row records it ([`JobKey::RECORDED_AS`]).
    pub async fn get_vendor_key(&self, local_id: &str) -> Option<String> {
        let video = self.video_jobs.read().await.get(local_id).map(|j| j.key.clone());
        let key = match video {
            Some(key) => key,
            None => self.model3d_jobs.read().await.get(local_id)?.key.clone(),
        };
        key.fingerprint()
    }

    /// Whether a global image provider instance is registered for `name`.
    /// Used by the HTTP layer to decide whether a missing per-app BYO credential
    /// should fall back to the platform default or surface `provider_not_configured`.
    pub async fn has_image_provider(&self, name: &str) -> bool {
        self.registry.image_provider_for(name).await.is_some()
    }

    /// Whether a global video provider instance is registered for `name`.
    /// See [`has_image_provider`](Self::has_image_provider).
    pub async fn has_video_provider(&self, name: &str) -> bool {
        self.registry.video_provider_for(name).await.is_some()
    }

    /// The refusal of a call that provider `name` can't serve: it is out of
    /// service, or there is no key to call it with.
    async fn not_served(&self, name: &str) -> ProxyError {
        match self.registry.why_out(name).await {
            Some(why) => ProxyError::ProviderNotConfigured { provider: name.to_string(), detail: Some(why.to_string()) },
            None => ProxyError::not_configured(name),
        }
    }

    /// What the registry found for a call on provider `name`, or why it found
    /// nothing.
    async fn served<P>(&self, name: &str, found: Option<P>) -> Result<P, ProxyError> {
        match found {
            Some(p) => Ok(p),
            None => Err(self.not_served(name).await),
        }
    }

    /// Whether the gateway holds an instance of provider `name` for `medium`.
    async fn has_provider(&self, medium: crate::capabilities::MediaType, name: &str) -> bool {
        use crate::capabilities::MediaType as M;
        match medium {
            M::Image => self.has_image_provider(name).await,
            M::Video => self.has_video_provider(name).await,
            M::Model3d => self.has_model3d_provider(name).await,
        }
    }

    /// What the row `row` needs beside its provider's key (`needs`) and the key
    /// a call to `provider` would go out on hasn't, in words: which setting, and
    /// where it goes. That key is the org's own when `creds` holds one, else
    /// the gateway's. A row sent to another provider, under that one's
    /// `model_mapping`, needs nothing of its own provider's.
    pub(super) async fn missing_setting(&self, provider: &str, row: &str, needs: Option<&str>, creds: Option<&ProviderCredentials>) -> Option<String> {
        let setting = needs.filter(|_| row.split_once('/').is_some_and(|(its, _)| its == provider))?;
        if self.registry.has_setting(provider, creds, setting).await {
            return None;
        }
        let listed = crate::proxy::registry::provider_catalog().into_iter().find(|p| p.name == provider);
        let field = listed.and_then(|p| p.settings.into_iter().find(|f| f.key == setting));
        // "Workspace ID" says no more than `workspace_id` does.
        let what = field.filter(|f| f.label.to_lowercase().replace(' ', "_") != setting).map_or(String::new(), |f| format!(" ({})", f.label));
        Some(match creds {
            Some(_) => format!(
                "{row} needs `{setting}`{what} beside the key, and your organization's own has none. Store the key again with it, on the \
                 dashboard's Providers page or in the `credentials` you send"
            ),
            None => {
                let field = if setting == "region" { setting.to_string() } else { format!("credentials_extra.{setting}") };
                format!(
                    "{row} needs `{setting}`{what} beside the key, and the gateway's own has none. Its operator sets \
                     providers.{provider}.{field}, or an organization stores a key of its own with it"
                )
            }
        })
    }

    /// Whose vendor keys a request for `asked` may run on, for a caller whose
    /// org stored `org`: over its `plan`'s deployments, which note it. At each
    /// provider it is the org's own where that has one, else the gateway's. A
    /// deployment that can't serve this caller at all is no choice, and is out of
    /// the plan from then on: nothing is held for it, and it is sent nothing.
    pub async fn keys_over<R>(&self, plan: &mut Plan<R>, asked: &ModelSchema, org: &OrgCredentials) -> Keys {
        let mut found = Vec::new();
        for deployment in &mut plan.deployments {
            deployment.key = match deployment.runs(asked) {
                Some(row) => self.key_at(&deployment.provider, row, org).await,
                None => None,
            };
            found.extend(deployment.key);
        }
        Keys::of(&found)
    }

    /// What is left to a request that may not use the gateway's keys: its org's
    /// own, `org`. The deployments of its `plan` on the gateway's are out of
    /// reach from then on.
    pub async fn own_keys_alone<R>(&self, plan: &mut Plan<R>, asked: &ModelSchema, org: OrgCredentials) -> OrgCredentials {
        let own = org.alone();
        self.keys_over(plan, asked, &own).await;
        own
    }

    /// [`Self::keys_over`], for a request that goes to `schema`'s own provider
    /// and nowhere else.
    pub async fn keys_for(&self, schema: &ModelSchema, org: &OrgCredentials) -> Keys {
        Keys::of(self.key_at(&schema.provider, schema, org).await.as_slice())
    }

    /// Whose key a call to `provider` that runs `row` goes out on, when one can.
    async fn key_at(&self, provider: &str, row: &ModelSchema, org: &OrgCredentials) -> Option<Keys> {
        let creds = org.own.get(provider);
        if org.closed_to(provider)
            || self.registry.is_off(provider).await
            || self.key_lacks(provider, row.media_type, &row.id, row.needs_setting.as_deref(), creds).await.is_some()
        {
            return None;
        }
        match creds {
            Some(_) => adapts(row.media_type, provider).then_some(Keys::Own),
            None => self.has_provider(row.media_type, provider).await.then_some(Keys::Gateways),
        }
    }

    /// Why the key a call to `provider` would go out on can't run the row `row`,
    /// in words: it lacks what the row `needs` ([`Self::missing_setting`]), or
    /// what stands beside it can't work, as the adapter for `medium` says.
    async fn key_lacks(
        &self,
        provider: &str,
        medium: crate::capabilities::MediaType,
        row: &str,
        needs: Option<&str>,
        creds: Option<&ProviderCredentials>,
    ) -> Option<String> {
        match self.missing_setting(provider, row, needs, creds).await {
            None => self.registry.settings_fault(provider, medium, creds).await,
            missing => missing,
        }
    }

    // ─── Helpers ────────────────────────────────────────────────────────

    /// Whether the cache is on for a model whose route says `cache` of it, and
    /// the time to live of what it stores: as the route says, else as the
    /// gateway's settings say (`docs/gateway-settings.md`).
    fn cache_for(&self, cache: Option<&crate::config::CacheRouteConfig>) -> (bool, std::time::Duration) {
        let settings = self.settings().cache;
        let on = cache.and_then(|c| c.enabled).unwrap_or(settings.enabled);
        (on, cache.and_then(|c| c.ttl_seconds).map_or(settings.ttl, std::time::Duration::from_secs))
    }
}

/// One output's price for a request about to run, from the extras built for
/// it (3D doc §3G): the same rules and facts the quote and the reservation use.
fn unit_price(schema: &ModelSchema, base: &BaseGenerationRequest, extras: &impl serde::Serialize) -> f64 {
    let params = serde_json::to_value(extras).unwrap_or_default();
    crate::capabilities::pricing::unit_price_usd(schema, &crate::capabilities::pricing::PriceFacts::new(schema, base, &params))
}

/// Whether a `model_routes` pattern names `model`: `*` names every model,
/// `<provider>/*` every one of that provider's, anything else the one id
/// (case-insensitively).
fn route_matches(pattern: &str, model: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix("/*") {
        return model.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'));
    }
    pattern.eq_ignore_ascii_case(model)
}

#[cfg(test)]
mod rehost_tests;

#[cfg(test)]
mod overrides_tests;

#[cfg(test)]
mod failure_tests;

#[cfg(test)]
mod breaker_credential_tests;

#[cfg(test)]
mod retry_tests;

#[cfg(test)]
mod router_tests;

#[cfg(test)]
mod model3d_router_tests;
