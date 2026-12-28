use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::config::{AppConfig, ProviderEnvConfig};
use crate::providers::image::alibaba::AlibabaImageProvider;
use crate::providers::image::bedrock::BedrockImageProvider;
use crate::providers::image::bfl::BflProvider;
use crate::providers::image::bytedance::ByteDanceImageProvider;
use crate::providers::image::fal::FalProvider;
use crate::providers::image::google::GoogleProvider;
use crate::providers::image::tokenhub::TokenHubImageProvider;
use crate::providers::image::ideogram::IdeogramProvider;
use crate::providers::image::kling::KlingImageProvider;
use crate::providers::image::leonardo::LeonardoImageProvider;
use crate::providers::image::luma::LumaImageProvider;
use crate::providers::image::minimax::MiniMaxImageProvider;
use crate::providers::image::mock::MockProvider;
use crate::providers::image::pixellab::PixelLabProvider;
use crate::providers::image::recraft::RecraftProvider;
use crate::providers::image::runway::RunwayImageProvider;
use crate::providers::image::openai::OpenAiProvider;
use crate::providers::image::replicate::ReplicateProvider;
use crate::providers::image::tripo::TripoImageProvider;
use crate::providers::image::vidu::ViduImageProvider;
use crate::providers::image::xai::XaiImageProvider;
use crate::providers::video::alibaba::AlibabaVideoProvider;
use crate::providers::video::bedrock::BedrockVideoProvider;
use crate::providers::video::bfl::BflVideoProvider;
use crate::providers::video::bytedance::ByteDanceVideoProvider;
use crate::providers::video::fal::FalVideoProvider;
use crate::providers::video::hunyuan::HunyuanVideoProvider;
use crate::providers::video::ideogram::IdeogramVideoProvider;
use crate::providers::video::tokenhub::TokenHubVideoProvider;
use crate::providers::video::kling::KlingVideoProvider;
use crate::providers::video::leonardo::LeonardoVideoProvider;
use crate::providers::video::luma::LumaProvider;
use crate::providers::video::minimax::MiniMaxVideoProvider;
use crate::providers::video::pixverse::PixverseProvider;
use crate::providers::video::vidu::ViduProvider;
use crate::providers::video::xai::XaiVideoProvider;
use crate::providers::video::mock::MockVideoProvider;
use crate::providers::video::replicate::ReplicateVideoProvider;
use crate::providers::video::runway::RunwayProvider;
use crate::providers::model3d::fal::FalModel3dProvider;
use crate::providers::model3d::mock::MockModel3dProvider;
use crate::providers::Model3dProvider;
use crate::providers::{
    ImageProvider, JobKey, PoolKey, ProviderCredentials, ProviderInstanceConfig, VideoProvider, parse_api_keys,
};
use crate::providers::key_check::{KeyCheck, KeyVerdict};
use crate::providers::KeyTrouble;
use crate::proxy::key_rests::{self, KeyRests, Rest};
use crate::management::stored_keys::StoredKeys;
use crate::types::{ApiKeyEntry, KeyHealth, KeyLeftAlone, KeysOf, MediaType, ProviderHealth};

/// What a refused call is told of a provider its operator turned off.
const TURNED_OFF: &str = "this gateway's operator has turned it off";
/// And of one whose stored settings can't be read, so that nobody can tell what they say.
const UNREADABLE: &str = "this gateway can't read what it has stored for it (its log says why)";

/// Every provider as the operator set it up, by name, with the gateway's own
/// instances of those it holds a key for.
#[derive(Default)]
pub struct ProviderRegistry {
    providers: RwLock<HashMap<String, Provider>>,
}

/// One provider as its operator set it up.
#[derive(Default)]
struct Provider {
    /// The host, headers, model names and options every call goes through,
    /// and the gateway's own key if it has one. A call on an org's key takes
    /// that key's place and keeps the rest.
    config: ProviderInstanceConfig,
    /// Why no call may be made to it: it is turned off (`enabled: false`), or
    /// its stored settings can't be read.
    out: Option<&'static str>,
    /// The gateway's own instances: none while the provider is off or the
    /// gateway has no key for it.
    own: Adapters,
}

/// A provider's adapters: one for each medium it serves, or none.
#[derive(Default, Clone)]
struct Adapters {
    image: Option<Arc<dyn ImageProvider>>,
    video: Option<Arc<dyn VideoProvider>>,
    model3d: Option<Arc<dyn Model3dProvider>>,
}

impl Adapters {
    /// New ones for provider `name`, on `config`.
    fn of(name: &str, config: &ProviderInstanceConfig) -> Self {
        Self {
            image: build_image_provider(name, config).map(Arc::from),
            video: build_video_provider(name, config).map(Arc::from),
            model3d: build_model3d_provider(name, config).map(Arc::from),
        }
    }

    /// The media they serve.
    fn media(&self) -> Vec<MediaType> {
        [
            self.image.as_ref().map(|_| MediaType::Image),
            self.video.as_ref().map(|_| MediaType::Video),
            self.model3d.as_ref().map(|_| MediaType::Model3d),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Whether one of them has a key to call with.
    fn is_configured(&self) -> bool {
        self.image.as_ref().is_some_and(|p| p.is_configured())
            || self.video.as_ref().is_some_and(|p| p.is_configured())
            || self.model3d.as_ref().is_some_and(|p| p.is_configured())
    }

    /// What one of them says is wrong with what stands beside the key.
    fn settings_fault(&self) -> Option<String> {
        let image = || self.image.as_ref().and_then(|p| p.settings_fault());
        let video = || self.video.as_ref().and_then(|p| p.settings_fault());
        let model3d = || self.model3d.as_ref().and_then(|p| p.settings_fault());
        image().or_else(video).or_else(model3d)
    }

    /// Ask the vendor, for free, whether it takes the key they run on. They
    /// share it and the question (`providers::key_check`), so the first there
    /// is asks for all. (Kling answers that question once a second: asked by
    /// both its adapters at a time, it would turn one down.)
    async fn check_key(&self) -> Option<KeyCheck> {
        match self {
            Self { image: Some(p), .. } => Some(p.check_key().await),
            Self { video: Some(p), .. } => Some(p.check_key().await),
            Self { model3d: Some(p), .. } => Some(p.check_key().await),
            Self { image: None, video: None, model3d: None } => None,
        }
    }

    /// [`check_key`](Self::check_key) of each of `keys`, those they run on, in
    /// their order. The mock runs on none, and is asked how it is.
    async fn check_keys(&self, keys: &[PoolKey]) -> Vec<KeyCheck> {
        if keys.is_empty() {
            return self.check_key().await.into_iter().collect();
        }
        let of = |at: usize| {
            let only = JobKey::default();
            only.start_over(keys.iter().enumerate().filter(|(other, _)| *other != at).map(|(_, key)| (key.mark.clone(), std::time::Duration::MAX)).collect());
            async move { only.scope(self.check_key()).await }
        };
        futures::future::join_all((0..keys.len()).map(of)).await.into_iter().flatten().collect()
    }
}

/// How good a key is, by what its vendor said: the more, the better.
fn worth(check: &KeyCheck) -> u8 {
    match check.verdict {
        KeyVerdict::Accepted if check.is_good() => 3,
        KeyVerdict::Accepted => 2,
        KeyVerdict::Unknown => 1,
        KeyVerdict::Refused => 0,
    }
}

/// `check` of a key that a request met trouble on in the last minutes, `met`.
/// A vendor takes many a key that it is only asked about, whatever its account
/// can pay, so what it said to a request is the better word. What passes by
/// itself is no trouble of the key's.
fn with_what_was_met(check: KeyCheck, met: Option<&Rest>) -> KeyCheck {
    let known = |verdict, no_credit, but: &str| KeyCheck { verdict, no_credit, message: format!("{}. But in the last minutes {but}", check.message), ..check.clone() };
    match met.map(|rest| rest.why) {
        _ if check.verdict == KeyVerdict::Refused || check.no_credit => check,
        Some(KeyTrouble::Refused) => known(KeyVerdict::Refused, false, "it refused the key for a request"),
        Some(KeyTrouble::NoCredit) => known(KeyVerdict::Accepted, true, "it turned a request on it down, since the account has no credit"),
        _ => check,
    }
}

/// The keys of a provider that a health report asks about.
struct Asked {
    provider: String,
    whose: KeysOf,
    /// The adapters that run on them.
    own: Adapters,
    keys: Vec<PoolKey>,
    /// What is set beside them: Alibaba's hosts are named by a workspace.
    beside: HashMap<String, String>,
    /// Why nobody can be asked: they can't be opened.
    unopened: Option<&'static str>,
}

impl Asked {
    /// Whether `other` asks the same vendor the same: about these keys,
    /// whatever they are called there.
    fn is_as(&self, other: &Self) -> bool {
        let keys = |asked: &Self| asked.keys.iter().map(|key| key.whole.clone()).collect::<Vec<_>>();
        (&self.provider, self.unopened, &self.beside, keys(self)) == (&other.provider, other.unopened, &other.beside, keys(other))
    }

    /// What the vendor says of each of them, with what requests met on it in
    /// the last minutes, which `rests` knows, and how each rests now.
    async fn check(&self, rests: &dyn KeyRests) -> (Vec<KeyCheck>, Vec<Option<Rest>>) {
        let checks = match self.unopened {
            Some(why) => vec![KeyCheck::unknown(why)],
            None => self.own.check_keys(&self.keys).await,
        };
        let names: Vec<String> = self.keys.iter().map(|key| key_rests::name_of(&self.provider, key)).collect();
        let at_rest = rests.resting(&names).await;
        // The mock has an answer and no key.
        let met = at_rest.iter().map(Option::as_ref).chain(std::iter::repeat(None));
        (checks.into_iter().zip(met).map(|(check, met)| with_what_was_met(check, met)).collect(), at_rest)
    }
}

/// What the `checks` of the keys `asked` about make of their provider for one
/// `modality`: it is as good as the best of them, since that one serves.
/// `at_rest` says how each of them rests now.
fn health_of(asked: &Asked, modality: MediaType, checks: &[KeyCheck], at_rest: &[Option<Rest>], now: chrono::DateTime<chrono::Utc>) -> Option<ProviderHealth> {
    let Asked { provider, whose, keys, .. } = asked;
    let best = checks.iter().max_by_key(|check| worth(check))?;
    let bad: Vec<String> = keys.iter().zip(checks).filter(|(_, check)| !check.is_good()).map(|(key, check)| format!("{}: {}", key.name, check.message)).collect();
    let message = if checks.len() == 1 || bad.is_empty() {
        best.message.clone()
    } else {
        format!("{} of {} keys can be used. {}", checks.len() - bad.len(), checks.len(), bad.join("; "))
    };
    let message = match whose {
        KeysOf::Organization => format!("Saved under Providers: {message}"),
        KeysOf::Gateway => message,
    };
    let seconds = |left: std::time::Duration| u64::try_from(left.as_millis()).unwrap_or(u64::MAX).div_ceil(1000);
    let each = |((key, check), rest): ((&PoolKey, &KeyCheck), &Option<Rest>)| KeyHealth {
        name: key.name.clone(),
        key: check.verdict,
        no_credit: check.no_credit,
        message: check.message.clone(),
        // One alone is asked all the same.
        left_alone: rest.filter(|_| keys.len() > 1).map(|rest| KeyLeftAlone { why: rest.why, for_seconds: seconds(rest.left) }),
    };
    Some(ProviderHealth {
        provider: provider.clone(),
        whose: *whose,
        modality,
        healthy: best.is_good(),
        key: best.verdict,
        no_credit: best.no_credit,
        message: Some(message),
        latency_ms: best.latency_ms,
        last_checked: Some(now),
        keys: keys.iter().zip(checks).zip(at_rest).map(each).collect(),
        recent: None,
    })
}

/// A medium, by its adapter: which of a provider's own instances serves it,
/// and what builds a new one.
trait Medium: Send + Sync {
    fn own(adapters: &Adapters) -> Option<&Arc<Self>>;
    fn build(name: &str, config: &ProviderInstanceConfig) -> Option<Box<Self>>;
    fn fault(&self) -> Option<String>;
}

impl Medium for dyn ImageProvider {
    fn own(adapters: &Adapters) -> Option<&Arc<Self>> {
        adapters.image.as_ref()
    }
    fn build(name: &str, config: &ProviderInstanceConfig) -> Option<Box<Self>> {
        build_image_provider(name, config)
    }
    fn fault(&self) -> Option<String> {
        self.settings_fault()
    }
}

impl Medium for dyn VideoProvider {
    fn own(adapters: &Adapters) -> Option<&Arc<Self>> {
        adapters.video.as_ref()
    }
    fn build(name: &str, config: &ProviderInstanceConfig) -> Option<Box<Self>> {
        build_video_provider(name, config)
    }
    fn fault(&self) -> Option<String> {
        self.settings_fault()
    }
}

impl Medium for dyn Model3dProvider {
    fn own(adapters: &Adapters) -> Option<&Arc<Self>> {
        adapters.model3d.as_ref()
    }
    fn build(name: &str, config: &ProviderInstanceConfig) -> Option<Box<Self>> {
        build_model3d_provider(name, config)
    }
    fn fault(&self) -> Option<String> {
        self.settings_fault()
    }
}

/// Whether the gateway itself can call provider `name` with `config`: with a
/// key of its own, or a key ID and secret (Bedrock, Hunyuan). The mock has no
/// vendor behind it and needs none.
pub(crate) fn has_a_key(name: &str, config: &ProviderInstanceConfig) -> bool {
    name == "mock" || config.credentials.any_present()
}

/// What the log says of a provider the gateway has no key for.
const NO_KEY: &str = "No credentials configured: only an org's own key can use this provider";

/// What became of a provider somebody set up.
#[derive(PartialEq)]
enum Put {
    /// The gateway serves it on a key of its own.
    Serving,
    /// It is on, and the gateway has no key for it.
    Keyless,
    /// It is off, or litegen has no adapter for it.
    Aside,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set up every provider the config file and the environment name.
    pub async fn init_from_config(&self, config: &AppConfig) {
        let mut keyless = Vec::new();
        for (name, provider_config) in &config.providers {
            if self.put(name, build_instance_config(provider_config), provider_config.enabled).await == Put::Keyless {
                keyless.push(name.as_str());
            }
        }
        // The example config names every vendor.
        if !keyless.is_empty() {
            keyless.sort_unstable();
            info!(providers = %keyless.join(", "), "{NO_KEY}");
        }
    }

    /// Put provider `name` in the state its operator set: its settings, kept
    /// whether or not the gateway has a key for it, since an org's own key
    /// goes through them too, and whether it is on. Returns whether the
    /// gateway now serves it on a key of its own; false for a name litegen
    /// has no adapter for.
    ///
    /// A job in flight keeps the instance it was submitted on, so a new key or
    /// host applies to new requests only.
    pub async fn set_provider(&self, name: &str, config: ProviderInstanceConfig, enabled: bool) -> bool {
        let put = self.put(name, config, enabled).await;
        if put == Put::Keyless {
            info!(provider = %name, "{NO_KEY}");
        }
        put == Put::Serving
    }

    /// [`set_provider`](Self::set_provider), which leaves it to its caller to say that there is no key.
    async fn put(&self, name: &str, config: ProviderInstanceConfig, enabled: bool) -> Put {
        if ![IMAGE_PROVIDERS, VIDEO_PROVIDERS, MODEL3D_PROVIDERS].iter().any(|served| served.contains(&name)) {
            warn!(provider = %name, "Unknown provider, skipping");
            return Put::Aside;
        }
        let own = if enabled && has_a_key(name, &config) { Adapters::of(name, &config) } else { Adapters::default() };
        let media = own.media();
        let put = match (enabled, media.is_empty()) {
            (true, false) => {
                info!(provider = %name, modalities = ?media, "Registered provider");
                Put::Serving
            }
            (true, true) => Put::Keyless,
            (false, _) => {
                info!(provider = %name, "Provider turned off");
                Put::Aside
            }
        };
        self.providers.write().await.insert(name.to_string(), Provider { config, out: (!enabled).then_some(TURNED_OFF), own });
        put
    }

    /// Forget provider `name`: its operator sets it up nowhere any more. An
    /// org's own key then reaches it at the vendor's own address.
    pub async fn unregister_provider(&self, name: &str) {
        self.providers.write().await.remove(name);
    }

    /// Take provider `name` out of service: what is stored of it can't be read,
    /// its host and its switch included.
    pub async fn set_unreadable(&self, name: &str) {
        self.providers.write().await.insert(name.to_string(), Provider { out: Some(UNREADABLE), ..Default::default() });
    }

    /// Whether provider `name` is out of service for everyone, an org with a
    /// key of its own included.
    pub async fn is_off(&self, name: &str) -> bool {
        self.why_out(name).await.is_some()
    }

    /// Why it is, for whoever calls it.
    pub async fn why_out(&self, name: &str) -> Option<&'static str> {
        self.providers.read().await.get(name).and_then(|p| p.out)
    }

    /// The config the gateway serves provider `name` with, when it does on a
    /// key of its own.
    pub async fn registered_config(&self, name: &str) -> Option<ProviderInstanceConfig> {
        self.providers.read().await.get(name).filter(|p| !p.own.media().is_empty()).map(|p| p.config.clone())
    }

    /// The keys that a call to provider `name` may go out on: the org's own
    /// (`creds`), else the gateway's.
    pub async fn keys_of(&self, name: &str, creds: Option<&ProviderCredentials>) -> Vec<PoolKey> {
        match creds {
            Some(creds) => PoolKey::all_of(&ProviderInstanceConfig::default().with_credentials(creds.clone())),
            None => self.providers.read().await.get(name).map(|p| PoolKey::all_of(&p.config)).unwrap_or_default(),
        }
    }

    /// Whether the operator says what provider `name` calls the model `id`
    /// (`model_mapping`).
    pub async fn maps_model(&self, name: &str, id: &str) -> bool {
        self.providers.read().await.get(name).is_some_and(|p| p.config.mapped_model(id).is_some())
    }

    /// Whether a call on provider `name` has the setting a model needs beside
    /// the key (`ModelSchema::needs_setting`): on an org's credential
    /// (`creds`) what the org stored with it, on the gateway's own key what the
    /// operator configured.
    pub async fn has_setting(&self, name: &str, creds: Option<&ProviderCredentials>, setting: &str) -> bool {
        let providers = self.providers.read().await;
        let configured = providers.get(name).map(|p| &p.config);
        match creds {
            None => configured.is_some_and(|c| c.has_setting(setting)),
            Some(creds) => configured.unwrap_or(&ProviderInstanceConfig::default()).with_credentials(creds.clone()).has_setting(setting),
        }
    }

    /// The config a call on an org's own key runs with: the operator's
    /// settings for `name`, with the org's credential in place of the
    /// gateway's. `None` for a provider that is off.
    async fn org_config(&self, name: &str, creds: ProviderCredentials) -> Option<ProviderInstanceConfig> {
        match self.providers.read().await.get(name) {
            Some(p) if p.out.is_some() => None,
            Some(p) => Some(p.config.with_credentials(creds)),
            None => Some(ProviderInstanceConfig::default().with_credentials(creds)),
        }
    }

    /// The config a job its vendor already has is asked about with, whether
    /// or not the provider was turned off since: the operator's settings, and
    /// the org's key if the job runs on it, else the gateway's own. `None`
    /// when there is no key to ask with.
    async fn job_config(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<ProviderInstanceConfig> {
        let config = self.providers.read().await.get(name).map(|p| p.config.clone());
        match creds {
            Some(creds) => Some(config.unwrap_or_default().with_credentials(creds)),
            None => config.filter(|c| has_a_key(name, c)),
        }
    }

    /// Whether a call could be sent on an org's own credential, as far as its
    /// adapter can tell without asking the vendor. A provider the operator
    /// turned off is judged too.
    pub async fn usable(&self, name: &str, creds: ProviderCredentials) -> Result<(), Unusable> {
        let config = self.job_config(name, Some(creds)).await.ok_or(Unusable::NoKey)?;
        let adapters = Adapters::of(name, &config);
        if !adapters.is_configured() {
            return Err(Unusable::NoKey);
        }
        adapters.settings_fault().map_or(Ok(()), |why| Err(Unusable::Settings(why)))
    }

    /// What provider `name`'s vendor says of an org's own keys ([`check_keys`]),
    /// asked as a generation on them would: with the operator's settings, also
    /// while the operator has the provider turned off.
    pub async fn check_org_keys(&self, name: &str, creds: ProviderCredentials, most: usize) -> Option<KeyCheck> {
        check_keys(name, &self.job_config(name, Some(creds)).await?, most).await
    }

    /// What is wrong with what stands beside the key that a call for `medium`
    /// goes out on at provider `name`, in its adapter's words: the org's own
    /// (`creds`), else the gateway's.
    pub async fn settings_fault(&self, name: &str, medium: crate::capabilities::MediaType, creds: Option<&ProviderCredentials>) -> Option<String> {
        use crate::capabilities::MediaType as M;
        match medium {
            M::Image => self.fault_of::<dyn ImageProvider>(name, creds).await,
            M::Video => self.fault_of::<dyn VideoProvider>(name, creds).await,
            M::Model3d => self.fault_of::<dyn Model3dProvider>(name, creds).await,
        }
    }

    async fn fault_of<P: Medium + ?Sized>(&self, name: &str, creds: Option<&ProviderCredentials>) -> Option<String> {
        self.for_request::<P>(name, creds.cloned()).await?.fault()
    }

    /// The gateway's own instance of `name` for a medium.
    async fn own<P: Medium + ?Sized>(&self, name: &str) -> Option<Arc<P>> {
        self.providers.read().await.get(name).and_then(|p| P::own(&p.own).cloned())
    }

    /// The adapter for a new request: the gateway's own instance, or with an
    /// org's credential one built for the call on the operator's settings
    /// ([`org_config`](Self::org_config)).
    async fn for_request<P: Medium + ?Sized>(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<P>> {
        match creds {
            None => self.own(name).await,
            Some(creds) => P::build(name, &self.org_config(name, creds).await?).map(Arc::from),
        }
    }

    /// The adapter for a job its vendor already has: what a new request would
    /// get, and still there once the operator turned the provider off, so the
    /// job finishes ([`job_config`](Self::job_config)).
    async fn for_job<P: Medium + ?Sized>(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<P>> {
        if creds.is_none() {
            if let Some(own) = self.own(name).await {
                return Some(own);
            }
        }
        P::build(name, &self.job_config(name, creds).await?).map(Arc::from)
    }

    /// The image adapter for a new request on provider `name`: the gateway's
    /// own instance, or with an org's credential (`creds`) one built for the
    /// call. `None` when the provider is off, has no key to run on, or makes
    /// no images.
    pub async fn image_provider_for_request(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn ImageProvider>> {
        self.for_request(name, creds).await
    }

    /// The video adapter for a new request
    /// ([`image_provider_for_request`](Self::image_provider_for_request)).
    pub async fn video_provider_for_request(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn VideoProvider>> {
        self.for_request(name, creds).await
    }

    /// The 3D adapter for a new request
    /// ([`image_provider_for_request`](Self::image_provider_for_request)).
    pub async fn model3d_provider_for_request(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn Model3dProvider>> {
        self.for_request(name, creds).await
    }

    /// The image adapter to poll a job with that its vendor already has, on
    /// the org's credential (`creds`) if the job runs on it. It is there for a
    /// provider turned off since, so a job in flight finishes. For polls and
    /// cancels only: a new request goes through
    /// [`image_provider_for_request`](Self::image_provider_for_request).
    pub async fn image_provider_for_job(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn ImageProvider>> {
        self.for_job(name, creds).await
    }

    /// The video adapter to poll or cancel a job with
    /// ([`image_provider_for_job`](Self::image_provider_for_job)).
    pub async fn video_provider_for_job(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn VideoProvider>> {
        self.for_job(name, creds).await
    }

    /// The 3D adapter to poll or cancel a job with
    /// ([`image_provider_for_job`](Self::image_provider_for_job)).
    pub async fn model3d_provider_for_job(&self, name: &str, creds: Option<ProviderCredentials>) -> Option<Arc<dyn Model3dProvider>> {
        self.for_job(name, creds).await
    }

    /// The gateway's own image instance of provider `name`.
    pub async fn image_provider_for(&self, name: &str) -> Option<Arc<dyn ImageProvider>> {
        self.own(name).await
    }

    /// The gateway's own video instance of provider `name`.
    pub async fn video_provider_for(&self, name: &str) -> Option<Arc<dyn VideoProvider>> {
        self.own(name).await
    }

    /// The gateway's own 3D instance of provider `name`.
    pub async fn model3d_provider_for(&self, name: &str) -> Option<Arc<dyn Model3dProvider>> {
        self.own(name).await
    }

    /// The gateway's own instances of the providers it serves, by name,
    /// sorted, with the keys they run on. Copied out, so nothing holds the lock
    /// while a vendor answers: tokio's `RwLock` queues a new reader behind a
    /// waiting writer, so a guard held across a slow vendor call would stall a
    /// provider change and, behind it, every request's lookup (P1, code review
    /// 2026-11-11).
    async fn serving(&self) -> Vec<Asked> {
        let providers = self.providers.read().await;
        let serving = providers.iter().filter(|(_, p)| !p.own.media().is_empty());
        let asked = |(name, p): (&String, &Provider)| Asked {
            provider: name.clone(),
            whose: KeysOf::Gateway,
            own: p.own.clone(),
            keys: PoolKey::all_of(&p.config),
            beside: p.config.credentials.extra.clone(),
            unopened: None,
        };
        let mut serving: Vec<_> = serving.map(asked).collect();
        serving.sort_by(|a, b| a.provider.cmp(&b.provider));
        serving
    }

    /// The same of the keys that an organization `saved`, on the operator's
    /// settings, as its requests go out on them. None of a provider that is out
    /// of service.
    async fn serving_on(&self, saved: Vec<StoredKeys>) -> Vec<Asked> {
        let mut serving = Vec::with_capacity(saved.len());
        for StoredKeys { provider, credentials } in saved {
            let (credentials, unopened) = match credentials {
                Ok(credentials) => (credentials, None),
                Err(unopened) => (ProviderCredentials::default(), Some(unopened.said)),
            };
            let Some(config) = self.org_config(&provider, credentials).await else { continue };
            let keys = if unopened.is_some() { Vec::new() } else { PoolKey::all_of(&config) };
            serving.push(Asked { whose: KeysOf::Organization, own: Adapters::of(&provider, &config), keys, beside: config.credentials.extra, unopened, provider });
        }
        serving
    }

    /// The providers configured with the gateway's own keys, by name, sorted.
    /// No vendor is called.
    pub async fn configured_provider_names(&self) -> Vec<String> {
        self.serving().await.into_iter().map(|own| own.provider).collect()
    }

    /// Run the health check of every provider configured with the gateway's
    /// own keys, and of those that the operator's own organization has `saved`
    /// keys for: the image entries, then video, then 3D, each naming its
    /// modality, by provider, the saved keys before the gateway's. A vendor is
    /// asked once about each key, and its answer stands for each modality
    /// and each place the key is in. (Kling answers one such question a second.)
    /// The checks run side by side: a sweep takes the slowest vendor's time, not
    /// the sum.
    pub async fn health_check_all(&self, saved: Vec<StoredKeys>, rests: &dyn KeyRests) -> Vec<ProviderHealth> {
        let mut serving = self.serving_on(saved).await;
        serving.extend(self.serving().await);
        serving.sort_by(|a, b| (&a.provider, a.whose).cmp(&(&b.provider, b.whose)));
        // A key that is saved and in the environment as well: the two are neighbours here.
        let each: Vec<&[Asked]> = serving.chunk_by(Asked::is_as).collect();
        let answers = futures::future::join_all(each.iter().map(|same| same[0].check(rests))).await;
        let checked: Vec<_> = each.iter().zip(&answers).flat_map(|(same, answer)| same.iter().map(move |asked| (asked, answer))).collect();
        let now = chrono::Utc::now();
        let mut health = Vec::new();
        for modality in [MediaType::Image, MediaType::Video, MediaType::Model3d] {
            let serving = checked.iter().filter(|(asked, _)| asked.own.media().contains(&modality));
            health.extend(serving.filter_map(|(asked, (checks, at_rest))| health_of(asked, modality, checks, at_rest, now)));
        }
        health
    }

    /// Test helper: an image adapter of the test's own under a name.
    #[cfg(test)]
    pub async fn register_image_provider_named(&self, name: &str, provider: Arc<dyn ImageProvider>) {
        self.providers.write().await.entry(name.to_string()).or_default().own.image = Some(provider);
    }

    /// Test helper: an image adapter of the test's own as the mock's.
    #[cfg(test)]
    pub async fn register_mock_image(&self, provider: Arc<dyn ImageProvider>) {
        self.register_image_provider_named("mock", provider).await;
    }

    /// Test helper: a video adapter of the test's own as the mock's.
    #[cfg(test)]
    pub async fn register_mock_video(&self, provider: Arc<dyn VideoProvider>) {
        self.providers.write().await.entry("mock".to_string()).or_default().own.video = Some(provider);
    }

    /// Test helper: a 3D adapter of the test's own as the mock's.
    #[cfg(test)]
    pub async fn register_mock_model3d(&self, provider: Arc<dyn Model3dProvider>) {
        self.providers.write().await.entry("mock".to_string()).or_default().own.model3d = Some(provider);
    }
}

/// Pure factory: build the image-provider implementation for `name`, configured
/// with `config`. Returns `None` for vendors without an image provider (or an
/// unknown name). Builds the gateway's own instances ([`Adapters::of`]) and
/// one for each call on an org's own key.
pub(crate) fn build_image_provider(
    name: &str,
    config: &ProviderInstanceConfig,
) -> Option<Box<dyn ImageProvider>> {
    // The vendors that make images; many also make video (build_video_provider).
    // Tripo's images are its multiview views (its 3D is build_model3d_provider).
    macro_rules! configured {
        ($ty:ty) => {{
            let mut p = <$ty>::new();
            p.configure(config.clone());
            Some(Box::new(p) as Box<dyn ImageProvider>)
        }};
    }
    match name {
        "openai" => configured!(OpenAiProvider),
        "replicate" => configured!(ReplicateProvider),
        "google" => configured!(GoogleProvider),
        "fal" => configured!(FalProvider),
        "runway" => configured!(RunwayImageProvider),
        "luma" => configured!(LumaImageProvider),
        "bfl" => configured!(BflProvider),
        "ideogram" => configured!(IdeogramProvider),
        "recraft" => configured!(RecraftProvider),
        "pixellab" => configured!(PixelLabProvider),
        "minimax" => configured!(MiniMaxImageProvider),
        // Tencent TokenHub: Hunyuan's new home, a Bearer-key API of its own
        // (the old Tencent Cloud API stays as `hunyuan` for its videos).
        "tokenhub" => configured!(TokenHubImageProvider),
        "bedrock" => configured!(BedrockImageProvider),
        "kling" => configured!(KlingImageProvider),
        "leonardo" => configured!(LeonardoImageProvider),
        "bytedance" => configured!(ByteDanceImageProvider),
        "tripo" => configured!(TripoImageProvider),
        "vidu" => configured!(ViduImageProvider),
        "xai" => configured!(XaiImageProvider),
        "alibaba" => configured!(AlibabaImageProvider),
        "mock" => configured!(MockProvider),
        _ => None,
    }
}

/// Pure factory: build the video-provider implementation for `name`. Returns
/// `None` for image-only vendors (or an unknown name). Mirror of
/// [`build_image_provider`].
pub(crate) fn build_video_provider(
    name: &str,
    config: &ProviderInstanceConfig,
) -> Option<Box<dyn VideoProvider>> {
    macro_rules! configured {
        ($ty:ty) => {{
            let mut p = <$ty>::new();
            p.configure(config.clone());
            Some(Box::new(p) as Box<dyn VideoProvider>)
        }};
    }
    match name {
        "replicate" => configured!(ReplicateVideoProvider),
        "fal" => configured!(FalVideoProvider),
        "runway" => configured!(RunwayProvider),
        "luma" => configured!(LumaProvider),
        "minimax" => configured!(MiniMaxVideoProvider),
        "vidu" => configured!(ViduProvider),
        "hunyuan" => configured!(HunyuanVideoProvider),
        "tokenhub" => configured!(TokenHubVideoProvider),
        "ideogram" => configured!(IdeogramVideoProvider),
        "bedrock" => configured!(BedrockVideoProvider),
        "kling" => configured!(KlingVideoProvider),
        "leonardo" => configured!(LeonardoVideoProvider),
        "pixverse" => configured!(PixverseProvider),
        "bytedance" => configured!(ByteDanceVideoProvider),
        "bfl" => configured!(BflVideoProvider),
        "xai" => configured!(XaiVideoProvider),
        "alibaba" => configured!(AlibabaVideoProvider),
        "mock" => configured!(MockVideoProvider),
        _ => None,
    }
}

/// Pure factory: build the 3D-provider implementation for `name`. Returns
/// `None` for vendors without a 3D implementation (or an unknown name). Mirror
/// of [`build_image_provider`].
pub(crate) fn build_model3d_provider(
    name: &str,
    config: &ProviderInstanceConfig,
) -> Option<Box<dyn Model3dProvider>> {
    macro_rules! configured {
        ($ty:ty) => {{
            let mut p = <$ty>::new();
            p.configure(config.clone());
            Some(Box::new(p) as Box<dyn Model3dProvider>)
        }};
    }
    match name {
        "mock" => configured!(MockModel3dProvider),
        "fal" => configured!(FalModel3dProvider),
        "tripo" => configured!(crate::providers::model3d::tripo::TripoModel3dProvider),
        "meshy" => configured!(crate::providers::model3d::meshy::MeshyModel3dProvider),
        "runway" => configured!(crate::providers::model3d::runway::RunwayModel3dProvider),
        "tokenhub" => configured!(crate::providers::model3d::tokenhub::TokenHubModel3dProvider),
        _ => None,
    }
}

/// What is wrong with what stands beside the key in `config`, in the words of
/// provider `name`'s adapter: a region its vendor doesn't have, a bucket's
/// address nobody can read. The key itself isn't looked at.
pub(crate) fn settings_fault(name: &str, config: &ProviderInstanceConfig) -> Option<String> {
    Adapters::of(name, config).settings_fault()
}

/// Why no call can be sent on an org's own credential.
pub enum Unusable {
    /// There is no key in it that its provider's adapter can read.
    NoKey,
    /// What stands beside the key can't work, in the adapter's words.
    Settings(String),
}

/// How many of a pool's keys a vendor is asked about at a time.
const ASKED_AT_ONCE: usize = 8;

/// Ask provider `name`'s vendor, for free, whether it takes the keys in
/// `config`, `most` of them at the most: each as a generation would send it,
/// with the config's api_base, region and headers. Of a pool the worst answer
/// counts, and says which key it is about: that key would fail its share of the
/// requests. `None` for an unknown name.
pub(crate) async fn check_keys(name: &str, config: &ProviderInstanceConfig, most: usize) -> Option<KeyCheck> {
    use futures::StreamExt as _;
    let each = config.one_key_each();
    let (all, pool) = (each.len(), each.len() > 1);
    let ask = async |(key, one): (String, ProviderInstanceConfig)| Some((key, Adapters::of(name, &one).check_key().await?));
    let answers: Vec<Option<(String, KeyCheck)>> = futures::stream::iter(each.into_iter().take(most).map(ask)).buffered(ASKED_AT_ONCE).collect().await;
    let answers: Vec<(String, KeyCheck)> = answers.into_iter().flatten().collect();
    let asked = answers.len();
    let least = answers.iter().map(|(_, check)| worth(check)).min()?;
    let worst: Vec<_> = answers.iter().filter(|(_, check)| worth(check) == least).collect();
    let (key, check) = *worst.first()?;
    let mut check = check.clone();
    if pool && !check.is_good() {
        let hint = crate::management::runtime::key_hint(key).unwrap_or_default();
        check.message = format!("{} of {asked} keys, the first of them {hint}: {}", worst.len(), check.message);
    }
    if asked < all {
        check.message = format!("{} (only the first {asked} of its {all} keys were asked about)", check.message);
    }
    Some(check)
}

/// Canonical list of providers with an image implementation. Keep in sync with
/// [`build_image_provider`]'s match arms — the `provider_catalog_covers_registry`
/// test asserts every name here actually builds.
pub const IMAGE_PROVIDERS: &[&str] = &[
    "openai", "replicate", "google", "fal", "runway", "luma", "bfl",
    "ideogram", "recraft", "minimax", "tokenhub", "bedrock", "kling", "leonardo",
    "bytedance", "tripo", "pixellab", "vidu", "xai", "alibaba", "mock",
];

/// Canonical list of providers with a video implementation. Mirrors
/// [`build_video_provider`].
pub const VIDEO_PROVIDERS: &[&str] = &[
    "replicate", "fal", "runway", "luma", "minimax", "vidu",
    "hunyuan", "tokenhub", "ideogram", "bedrock", "kling", "leonardo", "pixverse", "bytedance", "bfl", "xai", "alibaba", "mock",
];

/// Canonical list of providers with a 3D implementation. Mirrors
/// [`build_model3d_provider`].
pub const MODEL3D_PROVIDERS: &[&str] = &["mock", "fal", "tripo", "meshy", "runway", "tokenhub"];

/// Build the provider catalog that drives the dashboard credential form. Each
/// entry says which media a provider serves, which credential fields to collect,
/// and which JSON array to submit them in — `api_keys` for bearer schemes,
/// `credential_sets` for signing schemes (Bedrock/Hunyuan/Kling). The dashboard
/// renders dynamic weighted rows generically from this, so it never drifts.
pub fn provider_catalog() -> Vec<crate::types::ProviderCatalogEntry> {
    use crate::types::{CredentialFieldSpec, ProviderCatalogEntry};

    // Union of image+video+model3d names, de-duplicated and stably ordered.
    let mut names: Vec<&str> = Vec::new();
    for n in IMAGE_PROVIDERS
        .iter()
        .chain(VIDEO_PROVIDERS.iter())
        .chain(MODEL3D_PROVIDERS.iter())
    {
        if !names.contains(n) {
            names.push(n);
        }
    }
    names.sort_unstable();

    let field = |key: &str, label: &str, secret: bool, optional: bool| CredentialFieldSpec {
        key: key.to_string(),
        label: label.to_string(),
        secret,
        optional,
    };

    names
        .into_iter()
        .map(|name| {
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
            // Only the two signing providers need a credential set; everything
            // else is a single api_key. Kling joined the api_key providers on
            // 2026-11-03: "API Key authentication must be used to call Kling AI
            // API" (its access/secret key pair works only on the legacy design).
            // @see <https://kling.ai/document-api/api/get-started/authentication.md>
            let (auth_scheme, pool_field, fields) = match name {
                "bedrock" => (
                    "aws_sigv4",
                    "credential_sets",
                    vec![
                        field("key_id", "Access key ID", false, false),
                        field("key_secret", "Secret access key", true, false),
                    ],
                ),
                "hunyuan" => (
                    "tencent_tc3",
                    "credential_sets",
                    vec![
                        field("key_id", "Secret ID", false, false),
                        field("key_secret", "Secret key", true, false),
                        field("region", "Region", false, true),
                    ],
                ),
                _ => ("api_key", "api_keys", vec![field("key", "API key", true, false)]),
            };
            let settings = match name {
                "alibaba" => vec![field("region", "Region", false, true), field("workspace_id", "Workspace ID", false, true)],
                "bedrock" => vec![field("s3_output_uri", "Bucket for videos in us-west-2, as s3://bucket/prefix", false, true)],
                _ => Vec::new(),
            };
            ProviderCatalogEntry {
                name: name.to_string(),
                modalities,
                auth_scheme: auth_scheme.to_string(),
                pool_field: pool_field.to_string(),
                fields,
                settings,
            }
        })
        .collect()
}

/// `model_mapping` keys that would do nothing, one line each: a key naming
/// no catalog model of its provider (by full or bare id — a typo, a retired
/// model), or a provider or row whose vendor takes no model id
/// ([`crate::providers::NO_MODEL_ID`]). `main` logs them at startup.
pub fn model_mapping_warnings(
    providers: &HashMap<String, ProviderEnvConfig>,
    catalog: &crate::capabilities::CapabilityRegistry,
) -> Vec<String> {
    let exempt = |id: &str| crate::providers::NO_MODEL_ID.iter().find(|(k, _)| *k == id).map(|(_, why)| *why);
    let mut names: Vec<&String> = providers.keys().collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let mut keys: Vec<&String> = providers[name].model_mapping.keys().collect();
        keys.sort();
        if keys.is_empty() {
            continue;
        }
        if let Some(why) = exempt(name) {
            out.push(format!("providers.{name}.model_mapping is unused: {name} takes no model id ({why})"));
            continue;
        }
        for key in keys {
            let row = catalog
                .for_provider(name)
                .find(|m| m.id == *key || m.id.split_once('/').is_some_and(|(_, bare)| bare == key.as_str()));
            match row {
                None => out.push(format!("providers.{name}.model_mapping key '{key}' names no {name} model")),
                Some(m) => {
                    if let Some(why) = exempt(&m.id) {
                        out.push(format!("providers.{name}.model_mapping key '{key}' is unused: {} takes no model id ({why})", m.id));
                    }
                }
            }
        }
    }
    out
}

pub(crate) fn build_instance_config(env_config: &ProviderEnvConfig) -> ProviderInstanceConfig {
    let api_key = env_config.api_key.clone().unwrap_or_default();
    let api_keys = env_config
        .api_keys
        .as_deref()
        .map(parse_api_keys)
        .unwrap_or_else(|| {
            if api_key.is_empty() {
                Vec::new()
            } else {
                vec![ApiKeyEntry {
                    key: api_key.clone(),
                    weight: 1,
                    label: None,
                }]
            }
        });

    let credentials = crate::providers::ProviderCredentials {
        api_key: if api_key.is_empty() { None } else { Some(api_key.clone()) },
        api_keys: api_keys.clone(),
        // Signing credential pools arrive via per-app BYO credentials, not env.
        credential_sets: Vec::new(),
        key_id: env_config.key_id.clone().filter(|s| !s.is_empty()),
        key_secret: env_config.key_secret.clone().filter(|s| !s.is_empty()),
        region: env_config.region.clone().filter(|s| !s.is_empty()),
        extra: env_config.credentials_extra.clone(),
    };

    ProviderInstanceConfig {
        api_key,
        api_keys,
        api_base: env_config.api_base.clone(),
        model_mapping: env_config.model_mapping.clone(),
        extra_headers: env_config.extra_headers.clone(),
        options: env_config.options.clone(),
        credentials,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal global config carrying a single api_key.
    fn cfg_with_key(key: &str) -> ProviderInstanceConfig {
        let creds = ProviderCredentials {
            api_key: Some(key.to_string()),
            ..Default::default()
        };
        ProviderInstanceConfig {
            api_key: key.to_string(),
            credentials: creds,
            ..Default::default()
        }
    }

    /// A `model_mapping` key that names no model of its provider (a typo, a
    /// retired id), or one whose vendor takes no model id, is reported at
    /// startup: it would otherwise do nothing, silently.
    #[test]
    fn model_mapping_warnings_name_keys_that_do_nothing() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let provider = |mapping: serde_json::Value| -> ProviderEnvConfig {
            serde_json::from_value(serde_json::json!({ "api_key": "k", "model_mapping": mapping })).unwrap()
        };
        let mut providers = HashMap::new();
        providers.insert("bfl".to_string(), provider(serde_json::json!({ "bfl/flux-pro-1.1": "a", "flux-dev": "b", "bfl/flux-typo": "c" })));
        providers.insert("ideogram".to_string(), provider(serde_json::json!({ "ideogram/ideogram-v4": "x" })));
        let warnings = model_mapping_warnings(&providers, &catalog);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("bfl/flux-typo") && w.contains("no bfl model")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("ideogram") && w.contains("takes no model id")), "{warnings:?}");
    }

    /// `with_credentials` swaps the derived api_key + credentials, keeping the
    /// non-credential fields. This is the per-request override the registry uses.
    #[test]
    fn with_credentials_swaps_api_key() {
        let mut base = cfg_with_key("GLOBAL");
        base.api_base = Some("https://custom.example/v1".to_string());

        let app = ProviderCredentials {
            api_key: Some("APPKEY".to_string()),
            ..Default::default()
        };
        let overridden = base.with_credentials(app);

        assert_eq!(overridden.api_key, "APPKEY");
        assert_eq!(overridden.credentials.api_key.as_deref(), Some("APPKEY"));
        // Non-credential field preserved.
        assert_eq!(overridden.api_base.as_deref(), Some("https://custom.example/v1"));
    }

    /// With a registered global "openai", `image_provider_for_request(.., None)`
    /// returns the SAME cached Arc as `image_provider_for` (behavior unchanged),
    /// while `Some(app_creds)` returns a DISTINCT, freshly-built instance.
    #[tokio::test]
    async fn image_provider_for_request_override_uses_app_key() {
        let reg = ProviderRegistry::new();
        reg.set_provider("openai", cfg_with_key("GLOBAL"), true).await;

        // None → cached global instance (identity-equal to image_provider_for).
        let global = reg.image_provider_for("openai").await.expect("global registered");
        let via_none = reg
            .image_provider_for_request("openai", None)
            .await
            .expect("none returns global");
        assert!(
            Arc::ptr_eq(&global, &via_none),
            "None must return the cached global Arc (unchanged behavior)"
        );

        // Some(app_creds) → fresh per-request instance (different allocation),
        // still configured.
        let app = ProviderCredentials {
            api_key: Some("APPKEY".to_string()),
            ..Default::default()
        };
        let via_override = reg
            .image_provider_for_request("openai", Some(app))
            .await
            .expect("override builds an instance");
        assert!(
            !Arc::ptr_eq(&global, &via_override),
            "override must be a fresh instance, not the cached global"
        );
        assert!(via_override.is_configured(), "override instance is configured");
        assert_eq!(via_override.name(), "openai");
    }

    /// BYO works even when no global "openai" is registered: the override path
    /// builds a fresh instance from default config + the app key, and it reports
    /// configured.
    #[tokio::test]
    async fn image_provider_for_request_byo_without_global() {
        let reg = ProviderRegistry::new();
        // Nothing is set up: there is no global "openai".
        assert!(reg.image_provider_for("openai").await.is_none());

        let app = ProviderCredentials {
            api_key: Some("K".to_string()),
            ..Default::default()
        };
        let prov = reg
            .image_provider_for_request("openai", Some(app))
            .await
            .expect("BYO builds an instance without a global");
        assert!(prov.is_configured(), "BYO instance is configured with just the app key");
    }

    fn org_key() -> Option<ProviderCredentials> {
        Some(ProviderCredentials { api_key: Some("ORG".into()), ..Default::default() })
    }

    async fn started_with(providers: serde_json::Value) -> ProviderRegistry {
        let config: AppConfig = serde_json::from_value(serde_json::json!({ "providers": providers })).expect("a config");
        let reg = ProviderRegistry::new();
        reg.init_from_config(&config).await;
        reg
    }

    /// The operator's host, headers, model names and options hold
    /// for a call on an org's own key too, whether or not the gateway has a
    /// key of its own (docs/provider-config.md: "everything else on this page
    /// still comes from the operator's config"). A provider without one was
    /// skipped whole, so the org's key and prompts went to the vendor's
    /// default host.
    #[tokio::test]
    async fn an_orgs_key_runs_on_the_operators_settings_without_a_gateway_key() {
        let reg = started_with(serde_json::json!({ "openai": {
            "api_base": "https://eu.gateway.example/openai/v1",
            "extra_headers": { "cf-aig-authorization": "Bearer gw" },
            "model_mapping": { "openai/gpt-image-2": "my-deployment" },
            "options": { "tier": "eu" }
        }}))
        .await;
        assert!(reg.image_provider_for_request("openai", None).await.is_none(), "the gateway has no key of its own");
        assert!(reg.registered_config("openai").await.is_none(), "so it doesn't serve the vendor itself");
        let used = reg.org_config("openai", org_key().unwrap()).await.expect("an org's own key");
        assert_eq!(used.credentials.api_key.as_deref(), Some("ORG"));
        assert_eq!(used.api_base.as_deref(), Some("https://eu.gateway.example/openai/v1"));
        assert_eq!(used.extra_headers.get("cf-aig-authorization").map(String::as_str), Some("Bearer gw"));
        assert_eq!(used.mapped_model("openai/gpt-image-2"), Some("my-deployment"));
        assert_eq!(used.options, Some(serde_json::json!({ "tier": "eu" })));
    }

    /// A provider the operator turned off (`enabled: false`, "takes
    /// the provider out of service until re-enabled") serves nobody, an org
    /// with its own key included. It used to go on, on the vendor's default
    /// host. A job the vendor already has is still asked about and cancelled.
    #[tokio::test]
    async fn a_provider_that_is_off_serves_nobody_but_finishes_its_jobs() {
        let reg = started_with(serde_json::json!({
            "xai": { "api_key": "GATEWAY", "enabled": false },
            "tripo": { "enabled": false },
            "bfl": {}
        }))
        .await;
        assert!(reg.is_off("xai").await && reg.is_off("tripo").await, "both are off");
        assert!(!reg.is_off("bfl").await && !reg.is_off("luma").await, "one without a key, or never configured, is not off");
        assert!(reg.image_provider_for_request("xai", org_key()).await.is_none(), "an image on an org's key");
        assert!(reg.video_provider_for_request("xai", org_key()).await.is_none(), "a video on an org's key");
        assert!(reg.model3d_provider_for_request("tripo", org_key()).await.is_none(), "a mesh on an org's key");
        assert!(reg.image_provider_for_request("xai", None).await.is_none(), "and the gateway's own");
        assert!(reg.registered_config("xai").await.is_none() && reg.configured_provider_names().await.is_empty());
        for creds in [None, org_key()] {
            assert!(reg.image_provider_for_job("xai", creds.clone()).await.is_some_and(|p| p.is_configured()), "a late image's poll");
            assert!(reg.video_provider_for_job("xai", creds).await.is_some_and(|p| p.is_configured()), "a clip's poll or cancel");
        }
        assert!(reg.model3d_provider_for_job("tripo", org_key()).await.is_some(), "a mesh's poll");
        assert!(reg.model3d_provider_for_job("tripo", None).await.is_none(), "no key to ask with");
        assert!(reg.image_provider_for_request("bfl", org_key()).await.is_some(), "a provider that is on still takes an org's key");

        // Turned on again, it serves again; dropped from the config, it is
        // neither off nor set up.
        assert!(reg.set_provider("xai", cfg_with_key("GATEWAY"), true).await);
        assert!(!reg.is_off("xai").await && reg.image_provider_for_request("xai", None).await.is_some());
        reg.unregister_provider("xai").await;
        assert!(reg.org_config("xai", org_key().unwrap()).await.unwrap().api_base.is_none());
    }

    /// Video override path mirrors the image path: None → cached global,
    /// Some → fresh instance; and BYO works without a global.
    #[tokio::test]
    async fn video_provider_for_request_override_and_byo() {
        let reg = ProviderRegistry::new();
        reg.set_provider("xai", cfg_with_key("GLOBAL"), true).await;

        let global = reg.video_provider_for("xai").await.expect("global video registered");
        let via_none = reg
            .video_provider_for_request("xai", None)
            .await
            .expect("none returns global video");
        assert!(Arc::ptr_eq(&global, &via_none));

        let app = ProviderCredentials {
            api_key: Some("APPKEY".to_string()),
            ..Default::default()
        };
        let via_override = reg
            .video_provider_for_request("xai", Some(app.clone()))
            .await
            .expect("override builds a video instance");
        assert!(!Arc::ptr_eq(&global, &via_override));
        assert!(via_override.is_configured());

        // BYO without a global, on a fresh registry.
        let reg2 = ProviderRegistry::new();
        let byo = reg2
            .video_provider_for_request("xai", Some(app))
            .await
            .expect("BYO video instance without a global");
        assert!(byo.is_configured());
    }

    /// A provider's one setup gives it an adapter for each medium its vendor
    /// serves, and for no other.
    #[tokio::test]
    async fn a_provider_has_an_adapter_for_each_medium_it_serves() {
        let reg = ProviderRegistry::new();
        reg.set_provider("xai", cfg_with_key("GLOBAL"), true).await;
        assert!(reg.image_provider_for("xai").await.is_some());
        assert!(reg.video_provider_for("xai").await.is_some());

        // An image-only vendor.
        reg.set_provider("recraft", cfg_with_key("GLOBAL"), true).await;
        assert!(reg.image_provider_for("recraft").await.is_some());
        assert!(reg.video_provider_for("recraft").await.is_none());

        // A video-only vendor.
        reg.set_provider("pixverse", cfg_with_key("GLOBAL"), true).await;
        assert!(reg.video_provider_for("pixverse").await.is_some());
        assert!(reg.image_provider_for("pixverse").await.is_none());
    }

    /// BYO with a weighted multi-key pool and NO single api_key: the per-request
    /// instance is configured purely from the pool, proving with_credentials →
    /// configure → ApiKeyPool flows end to end.
    #[tokio::test]
    async fn image_provider_for_request_byo_weighted_pool() {
        let reg = ProviderRegistry::new();
        let app = ProviderCredentials {
            api_key: None,
            api_keys: vec![
                crate::types::ApiKeyEntry { key: "sk-1".into(), weight: 3, label: None },
                crate::types::ApiKeyEntry { key: "sk-2".into(), weight: 1, label: None },
            ],
            ..Default::default()
        };
        let prov = reg
            .image_provider_for_request("openai", Some(app))
            .await
            .expect("BYO builds an instance from a key pool alone");
        assert!(prov.is_configured(), "a multi-key pool alone configures the provider");
    }

    /// The full stored-credential chain: decrypted JSON (as persisted in
    /// `provider_credentials`) → `from_json` → registry → a configured, pooled
    /// provider. This is the path a multi-tenant BYO customer exercises.
    #[tokio::test]
    async fn byo_from_stored_json_builds_pooled_provider() {
        let creds = ProviderCredentials::from_json(&serde_json::json!({
            "api_keys": [{"key": "sk-1", "weight": 2}, {"key": "sk-2"}]
        }));
        assert_eq!(creds.api_keys.len(), 2, "stored JSON yields a two-key pool");

        let reg = ProviderRegistry::new();
        let prov = reg
            .image_provider_for_request("openai", Some(creds))
            .await
            .expect("stored-JSON multi-key creds build a configured provider");
        assert!(prov.is_configured());
    }

    /// The signing-scheme analogue: a weighted `credential_sets` pool from stored
    /// JSON → `from_json` → registry → a configured Bedrock (SigV4) provider,
    /// with no single key_id/key_secret present.
    #[tokio::test]
    async fn byo_signing_credential_pool_builds_configured_provider() {
        let creds = ProviderCredentials::from_json(&serde_json::json!({
            "credential_sets": [
                {"key_id": "AKIA1", "key_secret": "s1", "region": "us-east-1", "weight": 2},
                {"key_id": "AKIA2", "key_secret": "s2", "region": "eu-west-1"}
            ]
        }));
        assert_eq!(creds.credential_sets.len(), 2);
        assert!(creds.key_id.is_none(), "pool-only: no single credential");

        let reg = ProviderRegistry::new();
        let prov = reg
            .image_provider_for_request("bedrock", Some(creds))
            .await
            .expect("stored-JSON credential_sets build a configured signing provider");
        assert!(prov.is_configured(), "a credential pool alone configures the signing provider");
    }

    /// Kling takes an API key since 2026-11-03 ("API Key authentication must be
    /// used to call Kling AI API"; its access/secret key pair works only on the
    /// legacy design litegen left): the dashboard's form is one `key`, pooled
    /// as `api_keys`, and a stored pool configures both Kling adapters.
    /// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
    #[tokio::test]
    async fn kling_takes_an_api_key_pool() {
        let kling = provider_catalog().into_iter().find(|e| e.name == "kling").unwrap();
        assert_eq!((kling.auth_scheme.as_str(), kling.pool_field.as_str()), ("api_key", "api_keys"));
        assert_eq!(kling.fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["key"]);
        let creds = || ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "kling-key" }] }));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("kling", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("kling", Some(creds())).await.expect("video").is_configured());
    }

    /// TokenHub (Tencent's model hub, a provider of its own beside `hunyuan`,
    /// the old Tencent Cloud API): one Bearer API key — "鉴权方式为请求头
    /// Authorization: Bearer YOUR_API_KEY" — so the dashboard's generic key form,
    /// and a stored pool configures its adapters.
    /// @see <https://cloud.tencent.com/document/product/1823/135745> (2026-11-04)
    #[tokio::test]
    async fn tokenhub_takes_an_api_key_pool() {
        let th = provider_catalog().into_iter().find(|e| e.name == "tokenhub").expect("tokenhub in the catalog");
        assert_eq!((th.auth_scheme.as_str(), th.pool_field.as_str()), ("api_key", "api_keys"));
        assert_eq!(th.fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["key"]);
        assert!(th.modalities.contains(&"image".to_string()), "{:?}", th.modalities);
        let creds = || ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "th-key" }] }));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("tokenhub", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("tokenhub", Some(creds())).await.expect("video").is_configured());
        assert!(th.modalities.contains(&"video".to_string()), "{:?}", th.modalities);
        // Hy3D 3.6 and PolyGen 3.0 since 2026-12-23.
        assert!(reg.model3d_provider_for_request("tokenhub", Some(creds())).await.expect("3D").is_configured());
        assert!(th.modalities.contains(&"model3d".to_string()), "{:?}", th.modalities);
        let hunyuan = provider_catalog().into_iter().find(|e| e.name == "hunyuan").expect("hunyuan stays");
        assert_eq!(hunyuan.auth_scheme, "tencent_tc3", "the old platform keeps its TC3 pair");
    }

    /// Ideogram's one dashboard key (`api_keys`) configures its video adapter
    /// too (2026-11-10, the resold video on v2): no new name, field or env var.
    #[tokio::test]
    async fn ideogram_video_takes_the_same_api_key_pool() {
        let entry = provider_catalog().into_iter().find(|e| e.name == "ideogram").expect("ideogram in the catalog");
        assert_eq!(entry.modalities, vec!["image".to_string(), "video".to_string()]);
        let creds = || ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "id-key" }] }));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("ideogram", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("ideogram", Some(creds())).await.expect("video").is_configured());
    }

    /// BFL's one dashboard key (`api_keys`) configures its video adapter too
    /// (2026-12-23, FLUX 3 and 3.1 Video): no new name, field or env var.
    #[tokio::test]
    async fn bfl_video_takes_the_same_api_key_pool() {
        let entry = provider_catalog().into_iter().find(|e| e.name == "bfl").expect("bfl in the catalog");
        assert_eq!(entry.modalities, vec!["image".to_string(), "video".to_string()]);
        let creds = || ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "bfl-key" }] }));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("bfl", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("bfl", Some(creds())).await.expect("video").is_configured());
    }

    /// xAI takes one bearer key for every model ("Supply an `Authorization:
    /// Bearer <XAI_API_KEY>` header"): the dashboard's generic key form, whose
    /// stored pool configures both of its adapters.
    /// @see <https://docs.grok.com/developers/debugging.md> (2026-12-23)
    #[tokio::test]
    async fn xai_images_and_videos_take_one_api_key_pool() {
        let entry = provider_catalog().into_iter().find(|e| e.name == "xai").expect("xai in the catalog");
        assert_eq!(entry.modalities, vec!["image".to_string(), "video".to_string()]);
        assert_eq!((entry.auth_scheme.as_str(), entry.pool_field.as_str()), ("api_key", "api_keys"));
        let creds = || ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "xai-key" }] }));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("xai", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("xai", Some(creds())).await.expect("video").is_configured());
    }

    /// Alibaba takes one bearer key for every model of its region: the
    /// dashboard's generic key form, whose stored pool configures both
    /// adapters. What else a credential may say (its region, its workspace)
    /// is stored beside the keys.
    #[tokio::test]
    async fn alibaba_images_and_videos_take_one_api_key_pool() {
        let entry = provider_catalog().into_iter().find(|e| e.name == "alibaba").expect("alibaba in the catalog");
        assert_eq!((entry.auth_scheme.as_str(), entry.pool_field.as_str()), ("api_key", "api_keys"));
        assert_eq!(entry.modalities, vec!["image".to_string(), "video".to_string()]);
        let stored = serde_json::json!({ "api_keys": [{ "key": "sk-1" }], "region": "cn-beijing", "workspace_id": "llm-1" });
        let creds = || ProviderCredentials::from_json(&stored);
        assert_eq!((creds().region.as_deref(), creds().extra["workspace_id"].as_str()), (Some("cn-beijing"), "llm-1"));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("alibaba", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("alibaba", Some(creds())).await.expect("video").is_configured());
    }

    /// Vidu's one key serves its videos and, since 2026-12-23, its images.
    #[tokio::test]
    async fn vidu_images_take_the_same_api_key_pool() {
        let entry = provider_catalog().into_iter().find(|e| e.name == "vidu").expect("vidu in the catalog");
        assert_eq!(entry.modalities, vec!["image".to_string(), "video".to_string()]);
        let creds = || ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "vidu-key" }] }));
        let reg = ProviderRegistry::new();
        assert!(reg.image_provider_for_request("vidu", Some(creds())).await.expect("image").is_configured());
        assert!(reg.video_provider_for_request("vidu", Some(creds())).await.expect("video").is_configured());
    }

    /// A model that needs a setting beside the key names one its provider
    /// lists (`provider_catalog`, `settings`): the dashboard's form asks for it
    /// by that name, and a refusal says where it goes.
    #[test]
    fn a_models_setting_is_one_its_provider_lists() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let mut needing: Vec<(String, String)> = catalog.all().filter_map(|m| Some((m.id.clone(), m.needs_setting.clone()?))).collect();
        needing.sort();
        for (id, setting) in &needing {
            let provider = id.split('/').next().unwrap();
            let listed = provider_catalog().into_iter().find(|p| p.name == provider).unwrap_or_else(|| panic!("{id}")).settings;
            assert!(listed.iter().any(|f| f.key == *setting), "{id} needs {setting}, which {provider} doesn't list");
        }
        let needing: Vec<(&str, &str)> = needing.iter().map(|(id, setting)| (id.as_str(), setting.as_str())).collect();
        assert_eq!(
            needing,
            [
                ("alibaba/happywan", "workspace_id"),
                ("alibaba/happywan-edit-video", "workspace_id"),
                ("alibaba/happywan-extend-video", "workspace_id"),
                ("alibaba/happywan-prime", "workspace_id"),
                ("alibaba/happywan-prime-edit-video", "workspace_id"),
                ("alibaba/happywan-prime-extend-video", "workspace_id"),
                ("bedrock/luma.ray-v2:0", "s3_output_uri"),
            ]
        );
    }

    /// Each medium's list names exactly the providers its factory builds.
    /// `router::Reach` reads the lists to tell whether an org's own key builds
    /// a route's deployment an adapter, where dispatch calls the factory
    /// (`*_provider_for_request`, FU-ROUTE): a provider missing from a list
    /// would make a routed model look unservable on that key, and one listed
    /// without an arm would look servable and then be skipped at dispatch.
    #[test]
    fn each_mediums_list_names_exactly_what_its_factory_builds() {
        let default = ProviderInstanceConfig::default();
        for entry in provider_catalog() {
            let name = entry.name.as_str();
            assert_eq!(build_image_provider(name, &default).is_some(), IMAGE_PROVIDERS.contains(&name), "{name}: image");
            assert_eq!(build_video_provider(name, &default).is_some(), VIDEO_PROVIDERS.contains(&name), "{name}: video");
            assert_eq!(build_model3d_provider(name, &default).is_some(), MODEL3D_PROVIDERS.contains(&name), "{name}: 3D");
        }
    }

    /// Every adapter has a model in the catalog. One without is code nobody can
    /// use, and everybody keeps up.
    #[test]
    fn every_adapter_has_a_model_in_the_catalog() {
        use crate::capabilities::{CapabilityRegistry, MediaType};
        let catalog = CapabilityRegistry::shipped();
        let without: Vec<String> = [(MediaType::Image, IMAGE_PROVIDERS), (MediaType::Video, VIDEO_PROVIDERS), (MediaType::Model3d, MODEL3D_PROVIDERS)]
            .into_iter()
            .flat_map(|(media, names)| names.iter().map(move |name| (media, *name)))
            .filter(|(media, name)| !catalog.for_provider(name).any(|m| m.media_type == *media))
            .map(|(media, name)| format!("{name} ({})", media.as_str()))
            .collect();
        assert!(without.is_empty(), "no model reaches these adapters: {without:?}");
    }

    /// The catalog must cover exactly the providers the registry can build, and
    /// describe each with at least one credential field + a valid pool field.
    /// This ties the IMAGE_PROVIDERS/VIDEO_PROVIDERS lists to the build matches.
    #[test]
    fn provider_catalog_covers_registry() {
        let default = ProviderInstanceConfig::default();

        for entry in provider_catalog() {
            let builds = build_image_provider(&entry.name, &default).is_some()
                || build_video_provider(&entry.name, &default).is_some()
                || build_model3d_provider(&entry.name, &default).is_some();
            assert!(builds, "catalog provider '{}' does not build in the registry", entry.name);
            assert!(!entry.fields.is_empty(), "{} exposes no credential fields", entry.name);
            assert!(
                entry.pool_field == "api_keys" || entry.pool_field == "credential_sets",
                "{} has an unexpected pool_field {}",
                entry.name,
                entry.pool_field
            );
        }

        // Every registered provider name appears in the catalog (no drift).
        let catalog: std::collections::BTreeSet<String> =
            provider_catalog().into_iter().map(|e| e.name).collect();
        for name in IMAGE_PROVIDERS
            .iter()
            .chain(VIDEO_PROVIDERS.iter())
            .chain(MODEL3D_PROVIDERS.iter())
        {
            assert!(catalog.contains(*name), "registered provider '{name}' missing from catalog");
        }

        // Signing providers expose a credential set (key_id/key_secret), not an
        // api_key, and Hunyuan a region, which is optional. Bedrock has none:
        // its models run in us-west-2 alone. Bearer providers expose `key`.
        let bedrock = provider_catalog().into_iter().find(|e| e.name == "bedrock").unwrap();
        assert_eq!(bedrock.pool_field, "credential_sets");
        assert_eq!(bedrock.modalities, vec!["image".to_string(), "video".to_string()]);
        assert_eq!(bedrock.fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["key_id", "key_secret"]);
        let hunyuan = provider_catalog().into_iter().find(|e| e.name == "hunyuan").unwrap();
        assert!(hunyuan.fields.iter().any(|f| f.key == "region" && f.optional));

        let openai = provider_catalog().into_iter().find(|e| e.name == "openai").unwrap();
        assert_eq!(openai.pool_field, "api_keys");
        assert_eq!(openai.fields.len(), 1);
        assert_eq!(openai.fields[0].key, "key");
        assert!(openai.fields[0].secret);

        // Image-only and video-only vendors report a single modality.
        let recraft = provider_catalog().into_iter().find(|e| e.name == "recraft").unwrap();
        assert_eq!(recraft.modalities, vec!["image".to_string()]);
        let pixverse = provider_catalog().into_iter().find(|e| e.name == "pixverse").unwrap();
        assert_eq!(pixverse.modalities, vec!["video".to_string()]);
    }

    #[test]
    fn model3d_providers_const_matches_the_build_arms() {
        // Same drift guard IMAGE_PROVIDERS/VIDEO_PROVIDERS get: every name in the
        // const must actually build, and nothing may build that isn't listed.
        let default = ProviderInstanceConfig::default();
        for name in MODEL3D_PROVIDERS {
            assert!(
                build_model3d_provider(name, &default).is_some(),
                "MODEL3D_PROVIDERS lists '{name}' but it does not build"
            );
        }
        assert!(build_model3d_provider("definitely-not-a-vendor", &default).is_none());
    }

    #[test]
    fn catalog_reports_the_model3d_modality() {
        let mock = provider_catalog().into_iter().find(|e| e.name == "mock").unwrap();
        assert!(
            mock.modalities.contains(&"model3d".to_string()),
            "mock serves 3D; the dashboard credential form reads modalities: {:?}",
            mock.modalities
        );
        // A vendor with no 3D implementation must not claim the modality.
        let recraft = provider_catalog().into_iter().find(|e| e.name == "recraft").unwrap();
        assert!(!recraft.modalities.contains(&"model3d".to_string()));
    }

    #[tokio::test]
    async fn a_stored_tripo_key_configures_the_tripo_3d_adapter() {
        // The dashboard stores `{"api_keys":[…]}` with no single api_key.
        let reg = ProviderRegistry::new();
        let creds = ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "tsk_1", "weight": 1 }] }));
        let p = reg.model3d_provider_for_request("tripo", Some(creds.clone())).await.expect("tripo builds");
        assert_eq!(p.name(), "tripo");
        assert!(p.is_configured(), "a pooled key is enough");
        let images = reg.image_provider_for_request("tripo", Some(creds)).await.expect("tripo's multiview images build");
        assert!(images.is_configured(), "the same key serves Tripo's images");
        let tripo = provider_catalog().into_iter().find(|e| e.name == "tripo").expect("tripo is in the credential form");
        assert_eq!(tripo.modalities, vec!["image".to_string(), "model3d".to_string()]);
    }

    #[tokio::test]
    async fn a_stored_meshy_key_configures_the_meshy_3d_adapter() {
        let reg = ProviderRegistry::new();
        let creds = ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "msy_1", "weight": 1 }] }));
        let p = reg.model3d_provider_for_request("meshy", Some(creds)).await.expect("meshy builds");
        assert_eq!(p.name(), "meshy");
        assert!(p.is_configured());
        let meshy = provider_catalog().into_iter().find(|e| e.name == "meshy").expect("meshy is in the credential form");
        assert_eq!(meshy.modalities, vec!["model3d".to_string()]);
    }

    /// Runway's one key serves its images, its videos and the meshes it resells.
    #[tokio::test]
    async fn a_stored_runway_key_configures_the_runway_3d_adapter() {
        let reg = ProviderRegistry::new();
        let creds = ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "key_1", "weight": 1 }] }));
        let p = reg.model3d_provider_for_request("runway", Some(creds)).await.expect("runway builds");
        assert_eq!(p.name(), "runway");
        assert!(p.is_configured());
        let runway = provider_catalog().into_iter().find(|e| e.name == "runway").expect("runway is in the credential form");
        assert_eq!(runway.modalities, vec!["image".to_string(), "video".to_string(), "model3d".to_string()]);
    }

    #[tokio::test]
    async fn registers_and_resolves_a_model3d_provider() {
        let reg = ProviderRegistry::new();
        reg.set_provider("mock", ProviderInstanceConfig::default(), true).await;
        assert!(reg.model3d_provider_for("mock").await.is_some());
        assert!(reg.model3d_provider_for("recraft").await.is_none());
    }

    #[tokio::test]
    async fn health_covers_providers_that_only_serve_3d() {
        // `/health` and `/health/ready` both read this list; a 3D-only vendor
        // missing from it could never report a revoked key.
        struct Only3d;
        #[async_trait::async_trait]
        impl Model3dProvider for Only3d {
            fn name(&self) -> &str { "mock" }
            fn configure(&mut self, _c: ProviderInstanceConfig) {}
            fn is_configured(&self) -> bool { true }
            async fn generate(
                &self,
                _m: &crate::capabilities::ModelSchema,
                _b: &crate::types::BaseGenerationRequest,
                _e: &crate::providers::Model3dExtras,
                _r: &crate::proxy::materializer::MaterializedRequest,
            ) -> Result<crate::providers::Model3dGenerationHandle, crate::providers::ProviderError> {
                unreachable!()
            }
            async fn poll_status(
                &self,
                _h: &crate::providers::Model3dGenerationHandle,
            ) -> Result<crate::providers::Model3dGenerationPollResult, crate::providers::ProviderError> {
                unreachable!()
            }
            async fn check_key(&self) -> crate::providers::KeyCheck {
                crate::providers::KeyCheck::refused("3d key revoked")
            }
        }

        let registry = ProviderRegistry::new();
        registry.register_mock_model3d(Arc::new(Only3d)).await;
        let health = registry.health_check_all(Vec::new(), &key_rests::LocalKeyRests::default()).await;
        assert_eq!(health.len(), 1, "{health:?}");
        assert!(!health[0].healthy);
        assert_eq!(health[0].message.as_deref(), Some("3d key revoked"));
    }

    /// How a stand-in vendor's health check waits (P1, code review 2026-11-11).
    enum Hold {
        /// Says it started, then waits to be released: a slow vendor.
        Until { started: Arc<tokio::sync::Notify>, release: Arc<tokio::sync::Notify> },
        /// Waits until every check sharing the barrier has started.
        Together(Arc<tokio::sync::Barrier>),
    }

    struct HeldCheck(Hold);

    #[async_trait::async_trait]
    impl ImageProvider for HeldCheck {
        fn name(&self) -> &str { "held" }
        fn configure(&mut self, _c: ProviderInstanceConfig) {}
        fn is_configured(&self) -> bool { true }
        async fn generate(
            &self,
            _m: &crate::capabilities::ModelSchema,
            _b: &crate::types::BaseGenerationRequest,
            _e: &crate::providers::ImageExtras,
            _r: &crate::proxy::materializer::MaterializedRequest,
        ) -> Result<crate::providers::GenerationOutput, crate::providers::ProviderError> {
            unreachable!()
        }
        async fn check_key(&self) -> crate::providers::KeyCheck {
            match &self.0 {
                Hold::Until { started, release } => {
                    started.notify_one();
                    release.notified().await;
                }
                Hold::Together(barrier) => {
                    barrier.wait().await;
                }
            }
            crate::providers::KeyCheck::accepted("ok")
        }
    }

    /// A vendor slow to answer its health check must not hold the registry:
    /// a provider change made meanwhile, and every request's lookup behind
    /// it, go through at once (tokio's RwLock queues a reader behind a
    /// waiting writer, so a read guard held across the vendor call stalled
    /// both until the vendor answered).
    #[tokio::test]
    async fn a_slow_health_check_holds_up_neither_a_provider_change_nor_a_lookup() {
        let reg = Arc::new(ProviderRegistry::new());
        let (started, release) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        reg.register_mock_image(Arc::new(HeldCheck(Hold::Until { started: started.clone(), release: release.clone() }))).await;
        let sweep = tokio::spawn({
            let reg = reg.clone();
            async move { reg.health_check_all(Vec::new(), &key_rests::LocalKeyRests::default()).await }
        });
        started.notified().await;
        // An operator changes a provider while the vendor is slow.
        let change = tokio::spawn({
            let reg = reg.clone();
            async move { reg.set_provider("mock", ProviderInstanceConfig::default(), true).await }
        });
        // On this current-thread runtime the change runs only once the test
        // yields. Without the sleep the lookup below would take the read lock
        // before the change queued for the write lock, and pass by accident.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let lookup = tokio::time::timeout(std::time::Duration::from_secs(2), reg.image_provider_for("mock")).await;
        assert!(lookup.is_ok(), "a request's provider lookup waited for a vendor's health check behind a queued provider change");
        let changed = tokio::time::timeout(std::time::Duration::from_secs(2), change).await;
        assert!(matches!(changed, Ok(Ok(true))), "the provider change waited for a vendor's health check: {changed:?}");
        release.notify_one();
        let health = sweep.await.unwrap();
        assert_eq!(health.len(), 1, "the sweep checks the providers it found when it started: {health:?}");
    }

    /// The checks run side by side, so a sweep takes the slowest vendor's
    /// time, not the sum: each check here waits until the other has started.
    #[tokio::test]
    async fn health_checks_run_side_by_side() {
        let reg = ProviderRegistry::new();
        let together = Arc::new(tokio::sync::Barrier::new(2));
        reg.register_image_provider_named("a", Arc::new(HeldCheck(Hold::Together(together.clone())))).await;
        reg.register_image_provider_named("b", Arc::new(HeldCheck(Hold::Together(together)))).await;
        let health = tokio::time::timeout(std::time::Duration::from_secs(2), reg.health_check_all(Vec::new(), &key_rests::LocalKeyRests::default()))
            .await
            .expect("health checks ran one after another: a sweep took the sum of its vendors' latencies");
        assert_eq!(health.len(), 2, "{health:?}");
    }

    /// `/health` lists a provider once per modality it serves, and each entry
    /// says which (registry NEW 3): the mock serves all three.
    #[tokio::test]
    async fn health_entries_name_their_modality() {
        let reg = ProviderRegistry::new();
        reg.set_provider("mock", ProviderInstanceConfig::default(), true).await;
        let health = serde_json::to_value(reg.health_check_all(Vec::new(), &key_rests::LocalKeyRests::default()).await).unwrap();
        let mut seen: Vec<(String, String)> = health
            .as_array()
            .unwrap()
            .iter()
            .map(|h| (h["provider"].as_str().unwrap_or("").to_string(), h["modality"].as_str().unwrap_or("").to_string()))
            .collect();
        seen.sort();
        let want: Vec<(String, String)> = [("mock", "image"), ("mock", "model3d"), ("mock", "video")]
            .iter()
            .map(|(p, m)| (p.to_string(), m.to_string()))
            .collect();
        assert_eq!(seen, want, "each health entry names the modality it checked: {health}");
    }

    /// One question a vendor: Runway's three adapters share the key and the
    /// way to check it, so a sweep asks Runway once and reports its answer
    /// for each modality. (Kling answers one such request a second.)
    #[tokio::test]
    async fn a_sweep_asks_each_vendor_once() {
        use crate::types::MediaType;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let vendor = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "creditBalance": 10 })))
            .mount(&vendor)
            .await;
        let reg = ProviderRegistry::new();
        let mut cfg = cfg_with_key("K");
        cfg.api_base = Some(vendor.uri());
        reg.set_provider("runway", cfg, true).await;
        let health = reg.health_check_all(Vec::new(), &key_rests::LocalKeyRests::default()).await;
        assert!(health.iter().all(|h| h.healthy && h.provider == "runway"), "{health:?}");
        assert_eq!(health.iter().map(|h| h.modality).collect::<Vec<_>>(), [MediaType::Image, MediaType::Video, MediaType::Model3d]);
        assert_eq!(vendor.received_requests().await.unwrap().len(), 1);
    }

    /// Somebody put a key into the environment and saved it under Providers as well. The report has it in both places, and its
    /// vendor is asked about it once: Kling answers one such question a second, and a second one at the same moment would read
    /// as trouble.
    #[tokio::test]
    async fn a_key_that_is_in_two_places_is_asked_about_once() {
        use crate::types::KeysOf::{Gateway, Organization};
        use crate::types::MediaType::{Image, Model3d, Video};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        for (saved, questions) in [("the-same-key", 1), ("another-key", 2)] {
            let vendor = MockServer::start().await;
            let answer = ResponseTemplate::new(200).set_body_json(serde_json::json!({ "creditBalance": 10 }));
            Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&vendor).await;
            let reg = ProviderRegistry::new();
            let mut cfg = cfg_with_key("the-same-key");
            cfg.api_base = Some(vendor.uri());
            reg.set_provider("runway", cfg, true).await;
            let credentials = Ok(ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": saved, "label": "ours" }] })));
            let health = reg.health_check_all(vec![StoredKeys { provider: "runway".into(), credentials }], &key_rests::LocalKeyRests::default()).await;
            let entries: Vec<_> = health.iter().map(|h| (h.modality, h.whose, h.healthy)).collect();
            let both = |modality| [(modality, Organization, true), (modality, Gateway, true)];
            assert_eq!(entries, [both(Image), both(Video), both(Model3d)].concat(), "{health:?}");
            assert_eq!((health[0].keys[0].name.as_str(), health[1].keys[0].name.as_str()), ("ours", "…-key"), "each by its own name");
            assert_eq!(vendor.received_requests().await.unwrap().len(), questions, "{saved}");
        }
    }

    /// A pair with the right id and a mistyped secret is as good as a wrong key, and what a vendor says of it is no word on the
    /// right pair that stands behind it.
    #[tokio::test]
    async fn a_pair_with_another_secret_is_another_key() {
        use crate::types::KeysOf::{Gateway, Organization};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let vendor = MockServer::start().await;
        Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({}))).mount(&vendor).await;
        let pair = |secret: &str| ProviderCredentials::from_json(&serde_json::json!({ "credential_sets": [{ "key_id": "AKIAEXAMPLE1234", "key_secret": secret }] }));
        let reg = ProviderRegistry::new();
        reg.set_provider("bedrock", ProviderInstanceConfig { api_base: Some(vendor.uri()), credentials: pair("the-right-secret"), ..Default::default() }, true).await;
        let (mistyped, rests) = (pair("a-mistyped-secret"), key_rests::LocalKeyRests::default());
        // A request met this on the saved pair.
        let met = PoolKey::all_of(&ProviderInstanceConfig::default().with_credentials(mistyped.clone()));
        rests.rest(&key_rests::name_of("bedrock", &met[0]), Rest { why: KeyTrouble::Refused, left: std::time::Duration::from_secs(300) }).await;
        let health = reg.health_check_all(vec![StoredKeys { provider: "bedrock".into(), credentials: Ok(mistyped) }], &rests).await;
        let entries: Vec<_> = health.iter().map(|h| (h.whose, h.healthy)).collect();
        assert_eq!(entries, [(Organization, false), (Gateway, true), (Organization, false), (Gateway, true)], "pictures, then videos: {health:?}");
        assert_eq!(vendor.received_requests().await.unwrap().len(), 2, "two keys, two questions");
    }

    /// P8 (code review 2026-11-11): an org's own key builds an adapter for
    /// each call, and each adapter built its own HTTP clients, so every call
    /// paid a new TCP (and TLS) connection to the vendor. Three calls on one
    /// org's key must reuse one connection, as calls on the gateway's key do.
    #[tokio::test]
    async fn calls_on_one_byo_credential_reuse_one_vendor_connection() {
        use std::sync::atomic::Ordering;
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let app = axum::Router::new().route(
            "/v1/images/generations",
            axum::routing::post({
                let seen = seen.clone();
                move |headers: axum::http::HeaderMap| {
                    let seen = seen.clone();
                    async move {
                        seen.lock().unwrap().push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string());
                        axum::Json(serde_json::json!({ "created": 1, "data": [{ "b64_json": "aW1n" }] }))
                    }
                }
            }),
        );
        let (base, accepted) = crate::util::counting_vendor(app).await;
        let reg = ProviderRegistry::new();
        let mut cfg = cfg_with_key("PLATFORM");
        cfg.api_base = Some(format!("{base}/v1"));
        reg.set_provider("openai", cfg, true).await;
        let schema = crate::capabilities::CapabilityRegistry::shipped().get("openai/gpt-image-2").unwrap().clone();
        let base_req: crate::types::BaseGenerationRequest =
            serde_json::from_value(serde_json::json!({ "prompt": "a cat", "model": "openai/gpt-image-2" })).unwrap();
        let extras = crate::providers::ImageExtras {
            vendor_job: Default::default(),
            size: Some("1024x1024".into()), resolution: None, aspect_ratio: None, quality: None, style: None, steps: None,
            guidance_scale: None, strength: None, response_format: "b64_json".to_string(),
            edit: None, views: Vec::new(), extra: None, output_format: None, background: None,
            expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        };
        for _ in 0..3 {
            let org_key = ProviderCredentials::from_json(&serde_json::json!({ "api_keys": [{ "key": "org-key" }] }));
            let p = reg.image_provider_for_request("openai", Some(org_key)).await.expect("a BYO instance");
            p.generate(&schema, &base_req, &extras, &crate::proxy::materializer::MaterializedRequest::default()).await.expect("generated");
            // A finished HTTP/1 connection goes back to the pool from a
            // spawned task a moment after its body is read.
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let n = accepted.load(Ordering::SeqCst);
        assert_eq!(n, 1, "three calls on one org's key opened {n} connections: each built its own HTTP client");
        assert_eq!(*seen.lock().unwrap(), vec!["Bearer org-key"; 3]);
    }

    /// Readiness reads the providers configured with the gateway's own keys
    /// from the registry, each once and sorted, with no vendor call.
    #[tokio::test]
    async fn configured_provider_names_lists_each_provider_once() {
        let reg = ProviderRegistry::new();
        reg.set_provider("openai", cfg_with_key("K"), true).await;
        reg.set_provider("mock", ProviderInstanceConfig::default(), true).await;
        reg.set_provider("meshy", cfg_with_key("K"), true).await;
        assert_eq!(reg.configured_provider_names().await, ["meshy", "mock", "openai"]);
    }
}
