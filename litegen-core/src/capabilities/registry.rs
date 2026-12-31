use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::capabilities::loader::{self, LoadError};
use crate::capabilities::schema::*;

#[derive(Debug, Default)]
pub struct CapabilityRegistry {
    models: HashMap<String, Arc<ModelSchema>>,
    by_provider: HashMap<String, Vec<String>>,
    /// Models created through the management API, layered over the catalog.
    /// `get`/`all`/`for_provider` stay catalog-only; serving paths use
    /// [`resolve`](Self::resolve) and [`served`](Self::served).
    runtime: std::sync::RwLock<Runtime>,
    /// Model ids switched off platform-wide (catalog or runtime).
    disabled: std::sync::RwLock<Disabled>,
    /// The last [`catalog_version`](Self::catalog_version).
    fingerprint: std::sync::Mutex<Option<Fingerprint>>,
    /// The last day its lifecycles go by ([`status_of`](Self::status_of)). Only the tests' catalog has one ([`shipped`](Self::shipped)).
    last_day: Option<chrono::NaiveDate>,
}

/// A catalog version, and what it was worked out from: how often the runtime
/// layer and the disabled set had changed, and the day, which retires models.
#[derive(Debug)]
struct Fingerprint {
    of: (u64, u64, chrono::NaiveDate),
    version: std::sync::Arc<str>,
}

/// The runtime layer, and how many times it has changed.
#[derive(Debug, Default)]
struct Runtime {
    models: HashMap<String, Arc<ModelSchema>>,
    /// Bumped by every `upsert_runtime` and `remove_runtime`, and by an
    /// update that changed the layer (see
    /// [`CapabilityRegistry::update_runtime_unless_changed`]).
    version: u64,
}

/// The disabled set, and how many times it has changed.
#[derive(Debug, Default)]
struct Disabled {
    ids: std::collections::HashSet<String>,
    /// Bumped by every `set_disabled`, and by a replace that changed the set
    /// (see [`CapabilityRegistry::replace_disabled_unless_changed`]).
    version: u64,
}

impl CapabilityRegistry {
    pub fn from_dir(dir: &Path) -> Result<Self, LoadError> {
        let files = loader::discover_model_files(dir)?;
        let mut inputs: Vec<(String, String)> = Vec::new();
        for p in files {
            let content = std::fs::read_to_string(&p).map_err(|e| LoadError::Io { path: p.display().to_string(), source: e })?;
            inputs.push((p.display().to_string(), content));
        }
        let refs: Vec<(&str, &str)> = inputs.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
        Self::from_yaml_strs(&refs)
    }

    /// This source tree's own catalog, `models/`, for the tests: they ask for it thousands of times, and reading 683 rows of
    /// YAML takes most of a test's time. So it is read once a process. Each call answers a registry of its own over the same
    /// rows, whose runtime models and switched-off ones are nobody else's.
    ///
    /// For it, today is no later than the first day on which a vendor shuts one of its models down. From the next day on every test that
    /// uses that one would fail, though nobody had changed anything. When a row has to go, `scripts/model-drift/retired.mjs` says so.
    #[doc(hidden)]
    pub fn shipped() -> Self {
        static ROWS: std::sync::LazyLock<CapabilityRegistry> = std::sync::LazyLock::new(|| {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
            CapabilityRegistry::from_dir(&dir).unwrap_or_else(|e| panic!("models/ doesn't load: {e}"))
        });
        let last_day = ROWS.all().filter_map(|m| m.retires_at.as_deref()?.parse().ok()).min();
        Self { models: ROWS.models.clone(), by_provider: ROWS.by_provider.clone(), last_day, ..Default::default() }
    }

    pub fn from_yaml_strs(files: &[(&str, &str)]) -> Result<Self, LoadError> {
        let mut all = Vec::new();
        let mut errors: Vec<LoadError> = Vec::new();
        for (path, yaml) in files {
            match loader::parse_file(path, yaml) {
                Ok(models) => {
                    for m in models {
                        all.push((path.to_string(), m));
                    }
                }
                Err(e) => errors.push(e),
            }
        }
        if !errors.is_empty() {
            return Err(if errors.len() == 1 { errors.remove(0) } else { LoadError::Aggregate(errors) });
        }

        let mut models: HashMap<String, Arc<ModelSchema>> = HashMap::new();
        let mut by_provider: HashMap<String, Vec<String>> = HashMap::new();
        for (path, m) in all {
            if models.contains_key(&m.id) {
                return Err(LoadError::Validate { path, message: format!("duplicate model id '{}'", m.id) });
            }
            by_provider.entry(m.provider.clone()).or_default().push(m.id.clone());
            models.insert(m.id.clone(), Arc::new(m));
        }
        for ids in by_provider.values_mut() {
            ids.sort();
        }
        Ok(Self { models, by_provider, ..Default::default() })
    }

    pub fn get(&self, id: &str) -> Option<&ModelSchema> {
        self.models.get(id).map(|m| &**m)
    }
    pub fn all(&self) -> impl Iterator<Item = &ModelSchema> {
        self.models.values().map(|m| &**m)
    }
    pub fn for_provider<'a>(&'a self, provider: &str) -> impl Iterator<Item = &'a ModelSchema> {
        let ids = self.by_provider.get(provider).cloned().unwrap_or_default();
        ids.into_iter().filter_map(move |id| self.get(&id))
    }
    pub fn len(&self) -> usize {
        self.models.len()
    }
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    // ─── Runtime layer (management API) ─────────────────────────────────

    /// The row for `id`, whether or not it is served: catalog first, then
    /// runtime. The row itself, as every reader gets it: a catalog of hundreds
    /// is never copied to be read.
    pub fn row(&self, id: &str) -> Option<Arc<ModelSchema>> {
        self.models.get(id).cloned().or_else(|| self.runtime_model(id))
    }

    /// Every row, served or not, by its id.
    pub fn rows(&self) -> Vec<Arc<ModelSchema>> {
        let runtime = self.runtime.read().unwrap_or_else(|p| p.into_inner());
        let mut rows: Vec<Arc<ModelSchema>> = self.models.values().chain(runtime.models.values()).cloned().collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows
    }

    /// Where `model`, a row of this, is in its vendor's lifecycle today.
    pub fn status_of(&self, model: &ModelSchema) -> ModelStatus {
        model.status_on(self.today())
    }

    fn today(&self) -> chrono::NaiveDate {
        let today = chrono::Utc::now().date_naive();
        self.last_day.map_or(today, |last| today.min(last))
    }

    /// The schema served for `id`. None when the id is unknown or disabled.
    pub fn resolve(&self, id: &str) -> Option<Arc<ModelSchema>> {
        if self.is_disabled(id) {
            return None;
        }
        // Past its vendor's shutdown, a model is no longer served (L14).
        self.row(id).filter(|m| self.status_of(m) != ModelStatus::Retired)
    }

    /// The setting the row `id` needs beside its provider's key
    /// ([`ModelSchema::needs_setting`]).
    pub fn setting_needed_by(&self, id: &str) -> Option<String> {
        match self.models.get(id) {
            Some(m) => m.needs_setting.clone(),
            None => self.runtime.read().unwrap_or_else(|p| p.into_inner()).models.get(id)?.needs_setting.clone(),
        }
    }

    /// Whether any row of `provider`'s needs a setting beside its key.
    pub fn needs_settings(&self, provider: &str) -> bool {
        let needs = |m: &Arc<ModelSchema>| m.provider == provider && m.needs_setting.is_some();
        self.models.values().any(needs) || self.runtime.read().unwrap_or_else(|p| p.into_inner()).models.values().any(needs)
    }

    /// The row for `id` when it is past its retirement (catalog or runtime):
    /// what a request for it is told instead of "not found".
    pub fn retired(&self, id: &str) -> Option<Arc<ModelSchema>> {
        self.row(id).filter(|m| self.status_of(m) == ModelStatus::Retired)
    }

    /// A fingerprint of everything served: it changes whenever any served
    /// model's field does (L14), so a client can cache the listing by it.
    /// Kept until something served changes, since every listing carries it.
    pub fn catalog_version(&self) -> Arc<str> {
        use sha2::Digest;
        // Read before the models: a change that lands meanwhile moves on from
        // this key, and the next call works it out again.
        let now = (self.runtime_version(), self.disabled_version(), self.today());
        if let Some(last) = self.fingerprint.lock().unwrap_or_else(|p| p.into_inner()).as_ref().filter(|last| last.of == now) {
            return last.version.clone();
        }
        // A row reads the same in every process, so replicas agree.
        let mut digest = sha2::Sha256::new();
        for model in self.served() {
            digest.update(serde_json::to_vec(&*model).unwrap_or_default());
        }
        let version: Arc<str> = digest.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect::<String>().into();
        *self.fingerprint.lock().unwrap_or_else(|p| p.into_inner()) = Some(Fingerprint { of: now, version: version.clone() });
        version
    }

    /// Every served model (catalog + runtime, minus disabled), by its id.
    pub fn served(&self) -> Vec<Arc<ModelSchema>> {
        let mut served = self.rows();
        let disabled = self.disabled.read().unwrap_or_else(|p| p.into_inner());
        served.retain(|m| !disabled.ids.contains(&m.id) && self.status_of(m) != ModelStatus::Retired);
        served
    }

    /// Whether `id` is defined by the YAML catalog.
    pub fn is_catalog(&self, id: &str) -> bool {
        self.models.contains_key(id)
    }

    pub fn runtime_model(&self, id: &str) -> Option<Arc<ModelSchema>> {
        self.runtime.read().unwrap_or_else(|p| p.into_inner()).models.get(id).cloned()
    }

    pub fn runtime_models(&self) -> Vec<Arc<ModelSchema>> {
        let mut v: Vec<Arc<ModelSchema>> = self.runtime.read().unwrap_or_else(|p| p.into_inner()).models.values().cloned().collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Add or replace a runtime model. Callers validate it first and must
    /// never pass a catalog id.
    pub fn upsert_runtime(&self, schema: impl Into<Arc<ModelSchema>>) {
        let schema = schema.into();
        let mut runtime = self.runtime.write().unwrap_or_else(|p| p.into_inner());
        runtime.models.insert(schema.id.clone(), schema);
        runtime.version += 1;
    }

    pub fn remove_runtime(&self, id: &str) -> bool {
        let mut runtime = self.runtime.write().unwrap_or_else(|p| p.into_inner());
        runtime.version += 1;
        runtime.models.remove(id).is_some()
    }

    /// How many times the runtime layer has changed. A refresh reads it before
    /// the database, and applies what it read with
    /// [`update_runtime_unless_changed`](Self::update_runtime_unless_changed).
    pub fn runtime_version(&self) -> u64 {
        self.runtime.read().unwrap_or_else(|p| p.into_inner()).version
    }

    /// Add `upserts` to the runtime layer and take `removals` out, all at
    /// once, unless the layer changed since `version` was read: then nothing
    /// is applied and the answer is `None`. A save on this replica that landed
    /// while the caller read the database therefore stands, and the caller's
    /// next read (which holds the save) applies. Otherwise whether anything
    /// changed: any upsert, or a removal of a model that was there. A change
    /// moves the version, so a second update planned from the same version
    /// stands down too.
    pub fn update_runtime_unless_changed(&self, version: u64, upserts: Vec<ModelSchema>, removals: &[String]) -> Option<bool> {
        let mut runtime = self.runtime.write().unwrap_or_else(|p| p.into_inner());
        if runtime.version != version {
            return None;
        }
        let mut changed = !upserts.is_empty();
        for m in upserts {
            runtime.models.insert(m.id.clone(), Arc::new(m));
        }
        for id in removals {
            changed |= runtime.models.remove(id).is_some();
        }
        if changed {
            runtime.version += 1;
        }
        Some(changed)
    }

    pub fn set_disabled(&self, id: &str, disabled: bool) {
        let mut set = self.disabled.write().unwrap_or_else(|p| p.into_inner());
        if disabled {
            set.ids.insert(id.to_string());
        } else {
            set.ids.remove(id);
        }
        set.version += 1;
    }

    pub fn is_disabled(&self, id: &str) -> bool {
        self.disabled.read().unwrap_or_else(|p| p.into_inner()).ids.contains(id)
    }

    /// How many times the disabled set has changed. A refresh reads it before
    /// the database, and applies what it read with
    /// [`replace_disabled_unless_changed`](Self::replace_disabled_unless_changed).
    pub fn disabled_version(&self) -> u64 {
        self.disabled.read().unwrap_or_else(|p| p.into_inner()).version
    }

    /// Make `ids` the disabled set, unless it changed since `version` was
    /// read: then nothing is applied and the answer is `None`. A PATCH on
    /// this replica that landed while the caller read the database therefore
    /// stands, and the caller's next read (which holds it) applies. Otherwise
    /// whether the set changed. A change moves the version (one that changes
    /// nothing leaves it), so a second replace planned from the same version
    /// stands down too.
    pub fn replace_disabled_unless_changed(&self, version: u64, ids: std::collections::HashSet<String>) -> Option<bool> {
        let mut set = self.disabled.write().unwrap_or_else(|p| p.into_inner());
        if set.version != version {
            return None;
        }
        if set.ids == ids {
            return Some(false);
        }
        set.ids = ids;
        set.version += 1;
        Some(true)
    }
}

#[cfg(test)]
mod ship_tests {
    use super::*;

    fn shipped_registry() -> CapabilityRegistry {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        CapabilityRegistry::from_dir(&p).expect("models/*.yaml must load cleanly")
    }

    /// Smoke test: every shipped models/*.yaml must load cleanly.
    #[test]
    fn ships_models_directory_loads() {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        if !p.exists() {
            return; // smoke test only runs when models/ is present
        }
        let r = CapabilityRegistry::from_dir(&p).expect("models/*.yaml must load cleanly");
        assert!(r.len() >= 20, "expected at least 20 shipped models, got {}", r.len());
    }

    /// Vendors that take an fps from a list say so in the catalog, and the
    /// validator holds callers to it.
    #[test]
    fn ltx_2_3_and_hunyuan_i2v_state_their_fps_sets() {
        let r = shipped_registry();
        for (id, want) in [("fal/ltx-2.3", vec![24, 25, 48, 50]), ("hunyuan/hunyuan-video-i2v", vec![16, 24, 30])] {
            match r.get(id).and_then(|m| m.params.get("fps")) {
                Some(ParamSpec::Int(s)) => assert_eq!(s.values, want, "{id}"),
                other => panic!("{id}: fps is {other:?}"),
            }
        }
    }

    /// The rows that took their start frame only as `init` take
    /// `first_frame` too (and make it the default), so the API reports
    /// `supports_first_frame` for them; one image still at most.
    #[test]
    fn the_init_start_frame_rows_take_first_frame_too() {
        let r = shipped_registry();
        for id in ["fal/video", "fal/ltx-2.3", "runway/gen4-turbo", "runway/gen4.5"] {
            let refs = r.get(id).and_then(|m| m.ref_inputs.as_ref()).unwrap_or_else(|| panic!("{id} takes refs"));
            assert!(refs.roles.contains_key("first_frame") && refs.roles.contains_key("init"), "{id}: {:?}", refs.roles.keys());
            assert_eq!(refs.default_role.as_deref(), Some("first_frame"), "{id}");
            assert_eq!(refs.max_total, 1, "{id}");
        }
    }

    /// Rows whose vendor's price varies price the variant asked for, as the
    /// vendors' tables say (re-read 2026-11-03; each row cites its source).
    #[test]
    fn varying_rows_price_the_variant_asked_for() {
        let r = shipped_registry();
        let quote = |id: &str, params: serde_json::Value, refs: serde_json::Value| -> f64 {
            let m = r.get(id).unwrap_or_else(|| panic!("{id}"));
            let base: crate::types::BaseGenerationRequest =
                serde_json::from_value(serde_json::json!({ "model": id, "prompt": "p", "reference_images": refs })).unwrap();
            crate::capabilities::pricing::request_price_usd(m, &base, &params)
        };
        let none = serde_json::json!([]);
        // `n` reference images; the row's default role takes each.
        let refs = |n: usize| serde_json::Value::Array((0..n).map(|i| serde_json::json!({ "type": "url", "value": format!("https://x/{i}.png") })).collect());
        // `n` images named as `reference`, on a row whose default role is a frame.
        let references = |n: usize| {
            serde_json::Value::Array((0..n).map(|i| serde_json::json!({ "type": "url", "value": format!("https://x/{i}.png"), "role": "reference" })).collect())
        };
        // The views of one subject, each named for its side.
        let views = |names: &[&str]| {
            serde_json::Value::Array(
                names.iter().map(|v| serde_json::json!({ "type": "url", "value": format!("https://x/{v}.png"), "role": format!("view-{v}") })).collect(),
            )
        };
        let cases: Vec<(&str, serde_json::Value, serde_json::Value, f64)> = vec![
            // Seedance 1.0 Pro: $2.5 per 1M tokens, 24 fps, 16:9 sizes.
            ("bytedance/doubao-seedance-1-0-pro-250528", serde_json::json!({ "duration_seconds": 10.0 }), none.clone(), 1.224),
            ("bytedance/doubao-seedance-1-0-pro-250528", serde_json::json!({ "resolution": "720p" }), none.clone(), 0.2574),
            ("bytedance/doubao-seedance-1-0-pro-250528", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.1215),
            // Seedance 1.0 Pro Fast: $1 per 1M tokens.
            ("bytedance/seedance-1-0-pro-fast-251015", serde_json::json!({}), none.clone(), 0.2448),
            ("bytedance/seedance-1-0-pro-fast-251015", serde_json::json!({ "resolution": "720p", "duration_seconds": 10.0 }), none.clone(), 0.20592),
            // Seedance 2.0 mini: $3.5 per 1M tokens, 720p default.
            ("bytedance/dreamina-seedance-2-0-mini-260615", serde_json::json!({}), none.clone(), 0.378),
            ("bytedance/dreamina-seedance-2-0-mini-260615", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.17577),
            // Seedance 2.x, the 5 s billing examples of BytePlus's price page (2026-12-23):
            // 2.6 "$3.110 per video" at 1080p, "$5.054" at 4K; 2.6 flash (list price)
            // "$0.250" at 480p, "$1.021" at 1080p; 2.5 "$0.514", "$2.843", "$4.568"; 2.5
            // flash "$0.34" at 480p; 2.0 "$0.35", "$1.87", "$3.89"; 2.0 fast "$0.28". Reference
            // images add no tokens.
            ("bytedance/dreamina-seedance-2-6-261215", serde_json::json!({ "resolution": "1080p" }), none.clone(), 3.1104),
            ("bytedance/dreamina-seedance-2-6-261215", serde_json::json!({ "resolution": "4k" }), none.clone(), 5.0544),
            (
                "bytedance/dreamina-seedance-2-6-261215",
                serde_json::json!({ "duration_seconds": 30 }),
                serde_json::json!([{ "type": "url", "value": "https://x/a.png", "role": "reference" }]),
                7.5816,
            ),
            ("bytedance/dreamina-seedance-2-6-flash-261215", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.249795),
            ("bytedance/dreamina-seedance-2-6-flash-261215", serde_json::json!({ "resolution": "1080p" }), none.clone(), 1.0206),
            ("bytedance/dreamina-seedance-2-5-260628", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.51400125),
            ("bytedance/dreamina-seedance-2-5-260628", serde_json::json!({ "resolution": "1080p" }), none.clone(), 2.8431),
            ("bytedance/dreamina-seedance-2-5-260628", serde_json::json!({ "resolution": "4k" }), none.clone(), 4.5684),
            ("bytedance/dreamina-seedance-2-5-flash-261115", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.3362625),
            ("bytedance/dreamina-seedance-2-0-260128", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.35154),
            ("bytedance/dreamina-seedance-2-0-260128", serde_json::json!({ "resolution": "1080p" }), none.clone(), 1.8711),
            ("bytedance/dreamina-seedance-2-0-260128", serde_json::json!({ "resolution": "4k" }), none.clone(), 3.888),
            ("bytedance/dreamina-seedance-2-0-fast-260128", serde_json::json!({ "resolution": "480p" }), none.clone(), 0.281232),
            // Seedream 5.5: "$0.020" up to 1536² × 1.05² pixels, "$0.035" up to 2048² × 1.05²,
            // "$0.079" up to 2880²; "$0.008" for every input image.
            ("bytedance/dola-seedream-5-5-261028", serde_json::json!({ "size": "1536x1536" }), none.clone(), 0.02),
            ("bytedance/dola-seedream-5-5-261028", serde_json::json!({ "size": "2048x2048" }), none.clone(), 0.035),
            ("bytedance/dola-seedream-5-5-261028", serde_json::json!({ "size": "3840x2160" }), none.clone(), 0.079),
            ("bytedance/dola-seedream-5-5-261028", serde_json::json!({}), refs(1), 0.043),
            ("bytedance/dola-seedream-5-5-261028", serde_json::json!({ "size": "1536x1536" }), refs(10), 0.10),
            // Kling, per second (2026-12-23): 4.0 "$0.157", "$0.235", "$0.549", HDR + "$0.047" at
            // 1080p and "$0.078" at 4K; 4.0 Flash "$0.094"; 4.5 Preview "$0.066" at 480p, "$0.246"
            // at 1080p; 3.0 Omni with native audio "$0.112", "$0.14", "$0.42"; O1 "$0.112" at 1080p.
            ("kling/video-kling-v4", serde_json::json!({ "resolution": "4k", "duration_seconds": 5 }), none.clone(), 2.745),
            ("kling/video-kling-v4", serde_json::json!({ "duration_seconds": 5, "extra": { "dynamic_range": "hdr" } }), none.clone(), 1.41),
            (
                "kling/video-kling-v4",
                serde_json::json!({ "resolution": "4k", "duration_seconds": 5, "extra": { "dynamic_range": "hdr" } }),
                none.clone(),
                3.135,
            ),
            ("kling/video-kling-v4", serde_json::json!({ "resolution": "720p", "extra": { "dynamic_range": "sdr" } }), none.clone(), 1.57),
            ("kling/video-kling-v4-flash", serde_json::json!({ "duration_seconds": 20 }), none.clone(), 1.88),
            ("kling/video-kling-v4-5-preview", serde_json::json!({ "resolution": "480p", "duration_seconds": 6 }), none.clone(), 0.396),
            ("kling/video-kling-v4-5-preview", serde_json::json!({ "duration_seconds": 6 }), none.clone(), 1.476),
            ("kling/video-kling-v3-omni", serde_json::json!({ "audio": true }), none.clone(), 0.56),
            ("kling/video-kling-v3-omni", serde_json::json!({ "audio": true, "resolution": "1080p" }), none.clone(), 0.70),
            ("kling/video-kling-v3-omni", serde_json::json!({ "audio": true, "resolution": "4k" }), none.clone(), 2.1),
            ("kling/video-kling-o1", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.56),
            // Kling images: 4.0 "$0.063 / image" at 2K, "$0.094" at 4K, "$0.003 / image" for each
            // reference; 3.0 Omni "$0.056 / image" at 4K, references free.
            ("kling/kling-v4", serde_json::json!({ "resolution": "4K" }), none.clone(), 0.094),
            ("kling/kling-v4", serde_json::json!({}), refs(3), 0.072),
            ("kling/kling-v3-omni", serde_json::json!({ "resolution": "4K" }), refs(2), 0.056),
            // MiniMax Hailuo: 768P 6 s, 768P 10 s, 1080P 6 s.
            ("minimax/MiniMax-Hailuo-02", serde_json::json!({ "duration_seconds": 10.0 }), none.clone(), 0.56),
            ("minimax/MiniMax-Hailuo-02", serde_json::json!({ "resolution": "1080P" }), none.clone(), 0.49),
            ("minimax/MiniMax-Hailuo-2.3", serde_json::json!({ "duration_seconds": 10.0 }), none.clone(), 0.56),
            ("minimax/MiniMax-Hailuo-2.3", serde_json::json!({ "resolution": "1080P" }), none.clone(), 0.49),
            ("minimax/MiniMax-Hailuo-2.3-Fast", serde_json::json!({ "duration_seconds": 10.0 }), none.clone(), 0.32),
            ("minimax/MiniMax-Hailuo-2.3-Fast", serde_json::json!({ "resolution": "1080P" }), none.clone(), 0.33),
            // Vidu 2.0 (credits at $0.005): 4 s 360p 20, 720p 40, 1080p 100; 8 s 720p 100; reference 80.
            ("vidu/vidu2.0", serde_json::json!({}), none.clone(), 0.20),
            ("vidu/vidu2.0", serde_json::json!({ "resolution": "360p" }), none.clone(), 0.10),
            ("vidu/vidu2.0", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.50),
            ("vidu/vidu2.0", serde_json::json!({ "duration_seconds": 8 }), none.clone(), 0.50),
            ("vidu/vidu2.0", serde_json::json!({}), serde_json::json!([{ "type": "url", "value": "https://x/a.png", "role": "reference" }]), 0.40),
            // Vidu Q2 Pro image-to-video: 720p 15 + 10/s; 1080p 55 + 15/s; 540p 8 + 10 + 5/s.
            ("vidu/viduq2-pro", serde_json::json!({}), none.clone(), 0.275),
            ("vidu/viduq2-pro", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.575),
            ("vidu/viduq2-pro", serde_json::json!({ "resolution": "540p" }), none.clone(), 0.165),
            // Q2-Pro reference-to-video: 720p 30 + 5/s.
            ("vidu/viduq2-pro", serde_json::json!({}), serde_json::json!([{ "type": "url", "value": "https://x/a.png", "role": "reference" }]), 0.25),
            // Gemini 3 Pro Image: 1K/2K $0.134, 4K $0.24.
            ("google/gemini-3-pro-image", serde_json::json!({ "resolution": "4K" }), none.clone(), 0.24),
            ("google/gemini-3-pro-image", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.134),
            // Gemini 3.1 Flash Image: "$0.045 per 0.5K image … $0.067 per 1K image,
            // $0.101 per 2K image, and $0.151 per 4K image".
            ("google/gemini-3.1-flash-image", serde_json::json!({ "resolution": "0.5K" }), none.clone(), 0.045),
            ("google/gemini-3.1-flash-image", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.101),
            ("google/gemini-3.1-flash-image", serde_json::json!({ "resolution": "4K" }), none.clone(), 0.151),
            // Nano Banana 2.1: $0.0336 per 1K, $0.0504 per 2K, $0.113 per 4K.
            ("google/gemini-nano-banana-2.1", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.0504),
            // Nano Banana 3: the same three prices, and $0.00168 for each image
            // sent, 1,120 tokens at "$1.50" per 1M (2026-12-23).
            ("google/gemini-nano-banana-3", serde_json::json!({}), none.clone(), 0.0336),
            ("google/gemini-nano-banana-3", serde_json::json!({ "resolution": "2K", "background": "transparent" }), none.clone(), 0.0504),
            ("google/gemini-nano-banana-3", serde_json::json!({ "resolution": "4K" }), refs(2), 0.11636),
            // Input images past the free ones (2026-11-03): Seedream 5.0 Pro "From the
            // second image: $0.003"; MiniMax H3 / Highspeed / Lite "The first 5 images
            // per task are free" ($0.04 / $0.03 / $0.02 each after), H3-Max "The first
            // 2 images" ($0.074 each after).
            ("bytedance/dola-seedream-5-0-pro-260628", serde_json::json!({}), refs(1), 0.09),
            ("bytedance/dola-seedream-5-0-pro-260628", serde_json::json!({}), refs(3), 0.096),
            ("bytedance/dola-seedream-5-0-pro-260628", serde_json::json!({}), refs(10), 0.117),
            ("minimax/MiniMax-H3", serde_json::json!({}), refs(5), 0.40),
            ("minimax/MiniMax-H3", serde_json::json!({}), refs(6), 0.44),
            ("minimax/MiniMax-H3-Highspeed", serde_json::json!({}), refs(7), 0.36),
            ("minimax/MiniMax-H3-Lite", serde_json::json!({ "resolution": "480P" }), refs(9), 0.205),
            ("minimax/MiniMax-H3-Max", serde_json::json!({}), refs(2), 0.40),
            ("minimax/MiniMax-H3-Max", serde_json::json!({}), refs(9), 0.918),
            // MiniMax's 2026-12-23 page: H3 at 480P $0.038 a second, H3-Max at 1080P
            // $0.16; the extended models by tier and task, "reference" dearer on
            // Max-Turbo and MG; Max-Turbo's images "$0.06 first 2 free", MG's "Free",
            // NC's "$0.015 first 5 free" ($0.011 at 480P).
            ("minimax/MiniMax-H3", serde_json::json!({ "resolution": "480P" }), refs(1), 0.19),
            ("minimax/MiniMax-H3", serde_json::json!({ "resolution": "480P" }), references(7), 0.27),
            ("minimax/MiniMax-H3-Max", serde_json::json!({ "resolution": "1080P", "duration_seconds": 10 }), none.clone(), 1.60),
            ("minimax/MiniMax-H3-Max-Turbo", serde_json::json!({}), refs(1), 0.20),
            ("minimax/MiniMax-H3-Max-Turbo", serde_json::json!({ "resolution": "1080P" }), none.clone(), 0.40),
            ("minimax/MiniMax-H3-Max-Turbo", serde_json::json!({}), references(1), 0.40),
            ("minimax/MiniMax-H3-Max-Turbo", serde_json::json!({ "resolution": "1080P" }), references(2), 0.40),
            ("minimax/MiniMax-H3-Max-Turbo", serde_json::json!({ "resolution": "480P" }), references(4), 0.37),
            ("minimax/MiniMax-H3-MG", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.50),
            ("minimax/MiniMax-H3-MG", serde_json::json!({}), references(9), 0.30),
            ("minimax/MiniMax-H3-MG", serde_json::json!({ "resolution": "2K" }), references(1), 0.60),
            ("minimax/MiniMax-H3-NC", serde_json::json!({ "resolution": "480P" }), none.clone(), 0.11),
            ("minimax/MiniMax-H3-NC", serde_json::json!({}), references(9), 0.21),
            ("minimax/MiniMax-H3-NC", serde_json::json!({ "resolution": "480P" }), references(6), 0.121),
            // MiniMax-H3-Image's "Example total cost" (list price) by output tier and
            // reference count: none, 1, and 3 (which 2 bills too), then the dearest step
            // between those examples for each image past three, $0.0076 or the
            // Highspeed's $0.01. An exact size bills the smallest tier it fits, 2K's
            // being 3552x1184.
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "resolution": "1K" }), none.clone(), 0.02179),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "resolution": "2K" }), refs(1), 0.02658),
            ("minimax/MiniMax-H3-Image", serde_json::json!({}), refs(2), 0.07914),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "resolution": "1K" }), refs(16), 0.03563 + 13.0 * 0.0076),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "size": "1024x1024" }), refs(4), 0.03563 + 0.0076),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "size": "1024x1024" }), none.clone(), 0.02179),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "size": "3552x1184" }), none.clone(), 0.02333),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "size": "2720x1536" }), refs(3), 0.04177),
            ("minimax/MiniMax-H3-Image", serde_json::json!({ "size": "4096x2160" }), refs(1), 0.07312),
            ("minimax/MiniMax-H3-Image-Highspeed", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.03622),
            ("minimax/MiniMax-H3-Image-Highspeed", serde_json::json!({ "size": "1024x1024" }), refs(1), 0.04525),
            ("minimax/MiniMax-H3-Image-Highspeed", serde_json::json!({}), refs(3), 0.15407),
            ("minimax/MiniMax-H3-Image-Highspeed", serde_json::json!({ "resolution": "2K" }), refs(6), 0.06069 + 3.0 * 0.01),
            // PixVerse credits at 225 to the dollar (2026-12-23): V7 8 / 16 / 32 / 60 a
            // second, sound and references free; V5.6 and V5.5 a clip, + 45 and + 10 for
            // sound, V5.5 + 30 for its multi-shot mode.
            ("pixverse/v7", serde_json::json!({ "resolution": "480p", "duration_seconds": 10 }), none.clone(), 80.0 / 225.0),
            ("pixverse/v7", serde_json::json!({ "audio": true }), references(30), 80.0 / 225.0),
            ("pixverse/v7", serde_json::json!({ "resolution": "2k", "duration_seconds": 60 }), none.clone(), 16.0),
            ("pixverse/v5.6", serde_json::json!({ "duration_seconds": 10 }), none.clone(), 77.0 / 225.0),
            ("pixverse/v5.6", serde_json::json!({ "resolution": "1080p", "duration_seconds": 8, "audio": true }), none.clone(), 195.0 / 225.0),
            ("pixverse/v5.6", serde_json::json!({ "resolution": "720p", "duration_seconds": 10, "audio": true }), references(1), 144.0 / 225.0),
            ("pixverse/v5.5", serde_json::json!({ "duration_seconds": 10, "audio": true }), none.clone(), 109.0 / 225.0),
            ("pixverse/v5.5", serde_json::json!({ "resolution": "1080p", "extra": { "generate_multi_clip_switch": true } }), none.clone(), 150.0 / 225.0),
            (
                "pixverse/v5.5",
                serde_json::json!({ "resolution": "720p", "duration_seconds": 8, "audio": true, "extra": { "generate_multi_clip_switch": true } }),
                none.clone(),
                160.0 / 225.0,
            ),
            ("pixverse/v5.5", serde_json::json!({ "extra": { "generate_multi_clip_switch": false } }), none.clone(), 45.0 / 225.0),
            // Pixel tiers and bands (2026-11-03). FLUX 3: a custom size "is billed at the
            // smallest `resolution` with at least as many pixels" (768², 1024², 1536²,
            // 2048², then 4k), and width/height override a tier.
            ("bfl/flux-3-image", serde_json::json!({ "size": "512x512" }), none.clone(), 0.041),
            ("bfl/flux-3-image", serde_json::json!({ "size": "1024x1024" }), none.clone(), 0.048),
            ("bfl/flux-3-image", serde_json::json!({ "size": "1536x1536" }), none.clone(), 0.07),
            ("bfl/flux-3-image", serde_json::json!({ "size": "2560x1440" }), none.clone(), 0.10),
            ("bfl/flux-3-image", serde_json::json!({ "size": "4096x4096" }), none.clone(), 0.607),
            ("bfl/flux-3-image", serde_json::json!({ "size": "1024x1024", "resolution": "4K" }), none.clone(), 0.048),
            ("bfl/flux-3-image", serde_json::json!({ "resolution": "match_input" }), none.clone(), 0.10),
            ("bfl/flux-3-image-klein", serde_json::json!({ "size": "2048x1152" }), none.clone(), 0.011),
            ("bfl/flux-3-image-klein", serde_json::json!({ "size": "3000x2000" }), none.clone(), 0.036),
            // Seedream 5.0 Pro: "Up to 2.61 million pixels (1.5K or lower): $0.045".
            ("bytedance/dola-seedream-5-0-pro-260628", serde_json::json!({ "size": "1600x1600" }), none.clone(), 0.045),
            ("bytedance/dola-seedream-5-0-pro-260628", serde_json::json!({ "size": "2048x2048" }), none.clone(), 0.09),
            ("bytedance/dola-seedream-5-0-pro-260628", serde_json::json!({ "size": "1600x1600" }), refs(3), 0.051),
            // FLUX.2: the first megapixel flat, each further one rounded up (1 MP = 1024²).
            ("bfl/flux-2-pro", serde_json::json!({ "size": "1024x1024" }), none.clone(), 0.03),
            ("bfl/flux-2-pro", serde_json::json!({ "size": "1440x1440" }), none.clone(), 0.045),
            ("bfl/flux-2-pro", serde_json::json!({ "size": "2048x2048" }), none.clone(), 0.075),
            ("bfl/flux-2-max", serde_json::json!({ "size": "2048x1024" }), none.clone(), 0.10),
            ("bfl/flux-2-klein-9b", serde_json::json!({ "size": "2048x2048" }), none.clone(), 0.021),
            ("bfl/flux-2-flex", serde_json::json!({ "size": "1440x1440" }), none.clone(), 0.10),
            ("bfl/flux-2-flex", serde_json::json!({ "size": "2048x2048" }), none.clone(), 0.20),
            // Vidu Q2: "The direct audio/video output feature for image-to-video/
            // reference-to-video consumes an additional 15 credits".
            ("vidu/viduq2-pro", serde_json::json!({ "audio": true }), none.clone(), 0.35),
            ("vidu/viduq2-pro", serde_json::json!({ "audio": false }), none.clone(), 0.275),
            // Vidu Q3 / Q3 Mix / Q3 Pro Fast (credits a second), Q2 and Q2 Turbo (the first
            // second, then a rate), Q1 Classic (80 credits).
            ("vidu/viduq3", serde_json::json!({ "resolution": "1080p", "duration_seconds": 10 }), none.clone(), 0.75),
            ("vidu/viduq3-mix", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.725),
            ("vidu/viduq3-pro-fast", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.375),
            ("vidu/viduq2", serde_json::json!({ "resolution": "540p", "duration_seconds": 10 }), none.clone(), 0.14),
            ("vidu/viduq2", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.30),
            ("vidu/viduq2-turbo", serde_json::json!({ "duration_seconds": 2 }), none.clone(), 0.09),
            ("vidu/viduq2-turbo", serde_json::json!({ "resolution": "1080p", "duration_seconds": 8 }), none.clone(), 0.525),
            // TokenHub's resold Vidu (2026-11-04): per second, and Q2's first second + rate.
            ("tokenhub/vidu-video-q4-preview", serde_json::json!({ "resolution": "4K", "duration_seconds": 10 }), refs(1), 3.653),
            ("tokenhub/vidu-video-q3-turbo", serde_json::json!({ "resolution": "540p" }), refs(0), 0.164),
            ("tokenhub/vidu-video-q2", serde_json::json!({}), none.clone(), 0.1638),
            ("tokenhub/vidu-video-q2-pro", serde_json::json!({ "resolution": "540p", "duration_seconds": 1 }), refs(1), 0.0375),
            ("tokenhub/vidu-video-q2-pro", serde_json::json!({ "resolution": "1080p", "audio": true }), refs(1), 0.6091),
            ("tokenhub/vidu-video-q2-turbo", serde_json::json!({}), refs(1), 0.2246),
            ("tokenhub/vidu-video-q2-turbo", serde_json::json!({ "resolution": "1080p", "duration_seconds": 8 }), refs(1), 0.4915),
            // TokenHub's price table of 2026-12-23, at $0.14987 a yuan. Kling 4.0: 4K ¥3.5 a second,
            // HDR + ¥0.3 at 1080p and + ¥0.5 at 4K; 4.0 Flash ¥0.6.
            ("tokenhub/kling-video-v4", serde_json::json!({ "resolution": "4k" }), none.clone(), 2.6225),
            ("tokenhub/kling-video-v4", serde_json::json!({ "extra": { "dynamic_range": "hdr" } }), none.clone(), 1.349),
            (
                "tokenhub/kling-video-v4",
                serde_json::json!({ "resolution": "4k", "duration_seconds": 10, "extra": { "dynamic_range": "hdr" } }),
                references(10),
                5.995,
            ),
            ("tokenhub/kling-video-v4-flash", serde_json::json!({ "duration_seconds": 20 }), references(3), 1.798),
            ("tokenhub/kling-video-v3-omni", serde_json::json!({ "resolution": "1080p", "audio": true }), references(7), 0.7495),
            // MiniMax H3-Max: "输入图片前2张免费，第三张起 0.5 元/张"; H3-Highspeed and H3-Lite: five free.
            ("tokenhub/minimax-video-h3-max", serde_json::json!({}), references(2), 0.3745),
            ("tokenhub/minimax-video-h3-max", serde_json::json!({ "resolution": "480P" }), references(9), 0.7718),
            ("tokenhub/minimax-video-h3-highspeed", serde_json::json!({ "resolution": "480P", "duration_seconds": 4 }), none.clone(), 0.156),
            ("tokenhub/minimax-video-h3-highspeed", serde_json::json!({}), references(6), 0.3295),
            ("tokenhub/minimax-video-h3-lite", serde_json::json!({ "resolution": "480P" }), none.clone(), 0.12),
            ("tokenhub/minimax-video-h3-lite", serde_json::json!({ "duration_seconds": 15 }), references(9), 0.663),
            ("tokenhub/pixverse-video-v6.0-max", serde_json::json!({ "resolution": "360p" }), none.clone(), 0.132),
            ("tokenhub/pixverse-video-v6.0-max", serde_json::json!({ "resolution": "720p", "audio": true }), refs(1), 0.3295),
            ("tokenhub/pixverse-video-v6.0-max", serde_json::json!({ "resolution": "1080p", "audio": true }), none.clone(), 0.6155),
            ("tokenhub/magi-video-v2", serde_json::json!({ "duration_seconds": 30, "audio": false }), refs(10), 2.247),
            // Hy-Image-3.5: ¥0.15 at 1K (2,359,296 px), ¥0.2 at 2K, half as much again transparent.
            ("tokenhub/hy-image-v3.5", serde_json::json!({ "resolution": "1K" }), refs(5), 0.0225),
            ("tokenhub/hy-image-v3.5", serde_json::json!({ "size": "1536x1536" }), none.clone(), 0.0225),
            ("tokenhub/hy-image-v3.5", serde_json::json!({ "size": "2048x2048" }), none.clone(), 0.03),
            ("tokenhub/hy-image-v3.5", serde_json::json!({ "background": "transparent" }), none.clone(), 0.045),
            // Kling Image 4.0: ¥0.4 / ¥0.6 and ¥0.02 a reference image; a long page by its skill and length.
            ("tokenhub/kling-image-v4", serde_json::json!({}), refs(1), 0.0629),
            ("tokenhub/kling-image-v4", serde_json::json!({ "resolution": "4K" }), refs(10), 0.1199),
            ("tokenhub/kling-image-v4-long", serde_json::json!({}), refs(2), 0.4556),
            ("tokenhub/kling-image-v4-long", serde_json::json!({ "extra": { "length": "short" } }), refs(1), 0.2278),
            ("tokenhub/kling-image-v4-long", serde_json::json!({ "extra": { "length": "long" } }), refs(3), 0.7584),
            (
                "tokenhub/kling-image-v4-long",
                serde_json::json!({}),
                serde_json::json!([{ "type": "url", "value": "https://x/s.png", "role": "style" }]),
                0.5275,
            ),
            // MiniMax H3-Image by tier and input images (a price for one, and for three).
            ("tokenhub/minimax-image-h3", serde_json::json!({ "resolution": "1K" }), none.clone(), 0.0214),
            ("tokenhub/minimax-image-h3", serde_json::json!({ "size": "2720x1536" }), none.clone(), 0.0229),
            ("tokenhub/minimax-image-h3", serde_json::json!({ "size": "4096x4096" }), none.clone(), 0.0678),
            ("tokenhub/minimax-image-h3", serde_json::json!({}), refs(1), 0.0721),
            ("tokenhub/minimax-image-h3", serde_json::json!({ "resolution": "2K" }), refs(2), 0.0412),
            ("tokenhub/minimax-image-h3", serde_json::json!({ "size": "1024x1024" }), refs(3), 0.0352),
            ("tokenhub/minimax-image-h3-highspeed", serde_json::json!({ "resolution": "2K" }), refs(3), 0.06),
            ("tokenhub/minimax-image-h3-highspeed", serde_json::json!({ "size": "2720x1536" }), refs(1), 0.0451),
            ("tokenhub/minimax-image-h3-highspeed", serde_json::json!({}), refs(3), 0.1521),
            // Seedream 5.5: ¥0.13 up to 2.61 MP, ¥0.23 above, ¥0.05 an input image.
            ("tokenhub/seedream-image-v5.5", serde_json::json!({ "resolution": "1.5K" }), none.clone(), 0.0195),
            ("tokenhub/seedream-image-v5.5", serde_json::json!({ "size": "1280x720" }), refs(1), 0.027),
            ("tokenhub/seedream-image-v5.5", serde_json::json!({}), refs(10), 0.1095),
            // HiDream's edits: "输入图片首张免费 第二张起 0.02 元/张".
            ("tokenhub/hidream-image-o1-1.5-edit", serde_json::json!({}), refs(1), 0.0974),
            ("tokenhub/hidream-image-o1-1.5-edit", serde_json::json!({}), refs(6), 0.1124),
            // Hy3D in credits of ¥0.12: text 50, an image or views 45, + 15 for an 8K texture; a white
            // model 30 and 25. Flash: 30, 25, 15 and 10.
            ("tokenhub/hy-3d-3.6", serde_json::json!({ "texture_resolution": 8192 }), none.clone(), 1.169),
            ("tokenhub/hy-3d-3.6", serde_json::json!({}), refs(1), 0.8093),
            ("tokenhub/hy-3d-3.6", serde_json::json!({ "texture_resolution": 8192 }), refs(1), 1.0791),
            ("tokenhub/hy-3d-3.6", serde_json::json!({ "texture": false }), none.clone(), 0.5395),
            ("tokenhub/hy-3d-3.6", serde_json::json!({ "texture": false }), refs(1), 0.4496),
            ("tokenhub/hy-3d-3.6-flash", serde_json::json!({}), refs(1), 0.4496),
            ("tokenhub/hy-3d-3.6-flash", serde_json::json!({ "texture": false }), none.clone(), 0.2698),
            ("tokenhub/hy-3d-3.6-flash", serde_json::json!({ "texture": false }), refs(1), 0.1798),
            ("vidu/viduq2-turbo", serde_json::json!({ "resolution": "540p" }), none.clone(), 0.07),
            ("vidu/viduq2-turbo", serde_json::json!({ "audio": true }), none.clone(), 0.315),
            ("vidu/viduq1-classic", serde_json::json!({}), none.clone(), 0.40),
            // Vidu Q4 Preview: 9 / 16 / 16 / 32 / 64 credits a second ($0.005 a credit)
            // since 2026-12-08.
            ("vidu/viduq4-preview", serde_json::json!({}), none.clone(), 0.40),
            ("vidu/viduq4-preview", serde_json::json!({ "resolution": "540p", "duration_seconds": 10 }), none.clone(), 0.45),
            ("vidu/viduq4-preview", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.40),
            ("vidu/viduq4-preview", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.80),
            ("vidu/viduq4-preview", serde_json::json!({ "resolution": "4K", "duration_seconds": 16 }), none.clone(), 5.12),
            // Vidu's images: viduq2 from text 6 / 8 / 10 credits by tier, from 1–3
            // images 8 / 12 / 20, from 4–7 images 10 / 16 / 30; viduq1 20.
            ("vidu/image-viduq2", serde_json::json!({ "resolution": "4K" }), none.clone(), 0.05),
            ("vidu/image-viduq2", serde_json::json!({}), refs(1), 0.04),
            ("vidu/image-viduq2", serde_json::json!({ "resolution": "2K" }), refs(3), 0.06),
            ("vidu/image-viduq2", serde_json::json!({}), refs(4), 0.05),
            ("vidu/image-viduq2", serde_json::json!({ "resolution": "4K" }), refs(7), 0.15),
            ("vidu/image-viduq1", serde_json::json!({}), refs(1), 0.10),
            // Ideogram 4.5: Generate Low / Medium / High $0.03 / $0.06 / $0.10; with
            // source images Very Low … High $0.008 / $0.03 / $0.06 / $0.22.
            ("ideogram/ideogram-4-5", serde_json::json!({}), none.clone(), 0.10),
            ("ideogram/ideogram-4-5", serde_json::json!({ "quality": "low" }), none.clone(), 0.03),
            ("ideogram/ideogram-4-5", serde_json::json!({}), refs(1), 0.06),
            ("ideogram/ideogram-4-5", serde_json::json!({ "quality": "high" }), refs(2), 0.22),
            ("ideogram/ideogram-4-5", serde_json::json!({ "quality": "very_low" }), refs(1), 0.008),
            // FLUX 3 Image on Replicate: "$0.048 per output image … when target resolution equals 1k", … $0.607 at 4k
            // (doubled on Replicate since 2026-11-03; the 2026-11-16 drift run).
            ("replicate/flux-3-image", serde_json::json!({}), none.clone(), 0.048),
            ("replicate/flux-3-image", serde_json::json!({ "resolution": "4K" }), none.clone(), 0.607),
            // FLUX 3 Image and Klein: per image, by `resolution` (1k when omitted).
            ("bfl/flux-3-image", serde_json::json!({}), none.clone(), 0.048),
            ("bfl/flux-3-image", serde_json::json!({ "resolution": "4K" }), none.clone(), 0.607),
            ("bfl/flux-3-image", serde_json::json!({ "resolution": "0.75K" }), none.clone(), 0.041),
            ("bfl/flux-3-image-klein", serde_json::json!({ "resolution": "2K" }), none.clone(), 0.014),
            ("bfl/flux-3-image-klein", serde_json::json!({ "resolution": "1.5K" }), none.clone(), 0.011),
            // Kling v2.1 image: text-to-image 4 units, image-to-image 8.
            ("kling/kling-v2-1", serde_json::json!({}), serde_json::json!([{ "type": "url", "value": "https://x/a.png" }]), 0.028),
            // Hunyuan3D 3.1 Pro: "$0.50 per generation, or $0.30 for geometry only. PBR
            // materials, multi-view images and a custom face count each add $0.20." (fal
            // raised it from $0.375 on 2026-12-23), and a lone front view is the plain
            // image-to-3D input.
            ("fal/hunyuan3d-v3.1-pro", serde_json::json!({ "texture": false }), refs(1), 0.30),
            ("fal/hunyuan3d-v3.1-pro", serde_json::json!({ "texture": false, "target_polycount": 100000 }), views(&["front", "back"]), 0.70),
            ("fal/hunyuan3d-v3.1-pro", serde_json::json!({ "pbr": true, "target_polycount": 100000 }), views(&["front", "back"]), 1.10),
            ("fal/hunyuan3d-v3.1-pro", serde_json::json!({}), serde_json::json!([{ "type": "url", "value": "https://x/f.png", "role": "view-front" }]), 0.50),
            (
                "fal/hunyuan3d-v3.1-pro",
                serde_json::json!({}),
                serde_json::json!([
                    { "type": "url", "value": "https://x/f.png", "role": "view-front" },
                    { "type": "url", "value": "https://x/b.png", "role": "view-back" }
                ]),
                0.70,
            ),
            (
                "fal/hunyuan3d-v3.1-pro",
                serde_json::json!({}),
                serde_json::json!([
                    { "type": "url", "value": "https://x/f.png", "role": "init" },
                    { "type": "url", "value": "https://x/l.png", "role": "view-left" },
                    { "type": "url", "value": "https://x/r.png", "role": "view-right" }
                ]),
                0.70,
            ),
            // Mesh models read 2026-12-23. Hunyuan3D 3.6 (fal lowered it that day): text
            // $1.40, or $0.60 untextured; one image $1.30 or $0.50; views $1.70 or $0.50; 8K
            // textures + $0.10; a lone front view is one image.
            ("fal/hunyuan3d-v3.6", serde_json::json!({}), none.clone(), 1.40),
            ("fal/hunyuan3d-v3.6", serde_json::json!({ "texture_resolution": 8192 }), none.clone(), 1.50),
            ("fal/hunyuan3d-v3.6", serde_json::json!({ "texture": false }), none.clone(), 0.60),
            ("fal/hunyuan3d-v3.6", serde_json::json!({ "pbr": true, "texture_resolution": 8192 }), refs(1), 1.40),
            ("fal/hunyuan3d-v3.6", serde_json::json!({ "texture": false, "texture_resolution": 8192 }), refs(1), 0.50),
            ("fal/hunyuan3d-v3.6", serde_json::json!({}), views(&["front"]), 1.30),
            ("fal/hunyuan3d-v3.6", serde_json::json!({}), views(&["front", "back"]), 1.70),
            ("fal/hunyuan3d-v3.6", serde_json::json!({ "texture_resolution": 8192 }), views(&["front", "back"]), 1.80),
            ("fal/hunyuan3d-v3.6", serde_json::json!({ "texture": false }), views(&["front", "back"]), 0.50),
            // Meshy on fal: 7.5 $1.20, $1.40 at 8K, $0.80 untextured, Ultra + $0.20; 7.1
            // $1.20 or $0.80; T3 $0.80, $1.00 at 8K, $0.40; T2.5 and T2 $0.60 or $0.20.
            ("fal/meshy-v7.5", serde_json::json!({ "texture_resolution": 4096, "pbr": true }), refs(1), 1.20),
            ("fal/meshy-v7.5", serde_json::json!({ "texture_resolution": 8192, "extra": { "geometry_resolution": "4k" } }), none.clone(), 1.60),
            ("fal/meshy-v7.5", serde_json::json!({ "texture": false, "extra": { "geometry_resolution": "2k" } }), refs(1), 1.00),
            ("fal/meshy-v7.5", serde_json::json!({ "extra": { "geometry_resolution": "standard" } }), views(&["front", "back"]), 1.20),
            ("fal/meshy-v7.1", serde_json::json!({ "texture": false }), none.clone(), 0.80),
            ("fal/meshy-t3-preview", serde_json::json!({ "texture_resolution": 8192 }), refs(1), 1.00),
            ("fal/meshy-t3-preview", serde_json::json!({ "texture": false }), refs(1), 0.40),
            ("fal/meshy-t2.5", serde_json::json!({ "texture": false }), none.clone(), 0.20),
            ("fal/meshy-t2", serde_json::json!({ "pbr": true }), none.clone(), 0.60),
            // Tripo on fal: H3.5 $0.40 / $0.50 / $0.60 by texture, $0.30 without, detailed
            // geometry + $0.15; P2 $1.10 / $1.20 / $1.30, $1.00; H3.1 $0.20 / $0.30 from
            // text and $0.10 more from an image, $0.10 less untextured, geometry + $0.20.
            ("fal/tripo-h3.5", serde_json::json!({ "texture": false }), none.clone(), 0.40),
            ("fal/tripo-h3.5", serde_json::json!({ "texture": false, "pbr": false, "extra": { "geometry_quality": "detailed" } }), refs(1), 0.45),
            ("fal/tripo-h3.5", serde_json::json!({ "extra": { "texture_quality": "extreme", "geometry_quality": "detailed" } }), refs(1), 0.75),
            ("fal/tripo-p2", serde_json::json!({ "extra": { "texture_quality": "fast" } }), none.clone(), 1.10),
            ("fal/tripo-p2", serde_json::json!({ "extra": { "texture_quality": "extreme" } }), refs(1), 1.30),
            ("fal/tripo-p2", serde_json::json!({ "texture": false, "pbr": false }), refs(1), 1.00),
            ("fal/tripo-h3.1", serde_json::json!({}), none.clone(), 0.20),
            ("fal/tripo-h3.1", serde_json::json!({ "texture": false, "pbr": false }), none.clone(), 0.10),
            ("fal/tripo-h3.1", serde_json::json!({ "extra": { "texture_quality": "detailed", "geometry_quality": "detailed" } }), refs(1), 0.60),
            (
                "fal/tripo-h3.1-multiview",
                serde_json::json!({ "extra": { "texture_quality": "detailed", "geometry_quality": "detailed" } }),
                views(&["front", "left"]),
                0.60,
            ),
            ("fal/tripo-h3.1-multiview", serde_json::json!({ "texture": false, "pbr": false }), views(&["front", "left"]), 0.20),
            ("fal/tripo-p1", serde_json::json!({ "texture": false }), refs(1), 0.40),
            // Seed3D 3.0: geometry $0.168 / $0.216 / $0.408 / $0.504 / $2.184, 4K textures $0.288.
            ("fal/seed3d-v3", serde_json::json!({}), refs(1), 0.504),
            ("fal/seed3d-v3", serde_json::json!({ "extra": { "geometry_quality": "ultra" } }), refs(1), 2.472),
            ("fal/seed3d-v3", serde_json::json!({ "texture": false, "extra": { "geometry_quality": "low" } }), refs(1), 0.168),
            ("fal/trellis-2", serde_json::json!({ "extra": { "resolution": 1536 } }), refs(1), 0.35),
            ("fal/trellis-2", serde_json::json!({ "extra": { "resolution": 512 } }), refs(1), 0.25),
            // Hi3D 3.0: $2.10 or $9.10 textured with PBR; PBR is 5 credits and the texture
            // 10, at $0.02 a credit.
            ("fal/hi3d-v3", serde_json::json!({ "extra": { "resolution": "2048master" } }), refs(1), 9.10),
            ("fal/hi3d-v3", serde_json::json!({ "pbr": false }), refs(1), 2.00),
            ("fal/hi3d-v3", serde_json::json!({ "texture": false }), refs(1), 1.80),
            ("fal/hi3d-v3", serde_json::json!({ "texture": false, "pbr": false }), refs(1), 1.80),
            ("fal/idol-max", serde_json::json!({ "pbr": true }), refs(1), 0.30),
            ("fal/idol-max-turbo", serde_json::json!({ "pbr": true }), refs(1), 0.20),
            ("fal/meshy-v7-retexture", serde_json::json!({ "texture_resolution": 8192 }), none.clone(), 0.45),
            ("fal/trellis-2-retexture", serde_json::json!({ "extra": { "resolution": 512 } }), none.clone(), 0.20),
            // Meshy direct, credits at $0.02: 7.5 and 7.1 30, 35 at 8K, 20 untextured, Ultra
            // + 5; T3 20 / 25 / 10; T2.5, T2 and 6 Lite 15 / 20 / 5; retexture 10, 15 at 8K.
            ("meshy/meshy-7.5", serde_json::json!({}), refs(1), 0.60),
            ("meshy/meshy-7.5", serde_json::json!({ "texture_resolution": 8192, "extra": { "geometry_resolution": "2k" } }), refs(1), 0.80),
            ("meshy/meshy-7.1", serde_json::json!({ "texture": false }), none.clone(), 0.40),
            ("meshy/meshy-t3-preview", serde_json::json!({ "texture_resolution": 8192 }), refs(1), 0.50),
            ("meshy/meshy-t3-preview", serde_json::json!({ "texture": false }), refs(1), 0.20),
            ("meshy/meshy-t2.5", serde_json::json!({ "texture_resolution": 8192 }), refs(1), 0.40),
            ("meshy/meshy-t2", serde_json::json!({ "texture": false }), refs(1), 0.10),
            ("meshy/meshy-6-lite", serde_json::json!({}), views(&["front", "back"]), 0.30),
            ("meshy/meshy-7-retexture", serde_json::json!({ "texture_resolution": 8192 }), none.clone(), 0.30),
            ("meshy/meshy-n1-retexture", serde_json::json!({}), none.clone(), 0.20),
            // Tripo direct: H3.5 as on fal; H3.1 text $0.20, images $0.30, untextured $0.10
            // less, HD + $0.10, 8K + $0.20, detailed geometry + $0.20; P2 $1.10 / $1.00;
            // P1 text $0.40 / $0.30, images $0.10 more; texture $0.10 / $0.20 / $0.30.
            ("tripo/h3.5", serde_json::json!({ "extra": { "texture_quality": "extreme", "geometry_quality": "detailed" } }), views(&["front", "back"]), 0.75),
            ("tripo/h3.5", serde_json::json!({ "texture": false, "pbr": false }), none.clone(), 0.30),
            ("tripo/h3.1", serde_json::json!({}), none.clone(), 0.20),
            ("tripo/h3.1", serde_json::json!({ "texture": false, "pbr": false }), refs(1), 0.20),
            ("tripo/h3.1", serde_json::json!({ "extra": { "texture_quality": "extreme", "geometry_quality": "detailed" } }), refs(1), 0.70),
            ("tripo/p2", serde_json::json!({ "extra": { "texture_quality": "detailed" } }), refs(1), 1.20),
            ("tripo/p2", serde_json::json!({ "texture": false, "pbr": false }), none.clone(), 1.00),
            ("tripo/p1", serde_json::json!({}), none.clone(), 0.40),
            ("tripo/p1", serde_json::json!({ "extra": { "texture_quality": "extreme" } }), refs(1), 0.70),
            ("tripo/p1", serde_json::json!({ "texture": false, "pbr": false }), views(&["front", "left"]), 0.40),
            ("tripo/texture", serde_json::json!({ "extra": { "texture_quality": "extreme" } }), none.clone(), 0.30),
            ("tripo/texture", serde_json::json!({ "extra": { "texture_quality": "fast" } }), none.clone(), 0.10),
            ("tripo/texture-s1", serde_json::json!({}), none.clone(), 0.10),
            // The 2026-11-09 audit (docs/superpowers/2026-11-09-provider-audit.md), each
            // re-read that day. GPT Image 2 at 1024x1024: "Low $0.006 · Medium $0.053 ·
            // High $0.211" (image-generation guide, "Historical output costs").
            ("openai/gpt-image-2", serde_json::json!({}), none.clone(), 0.053),
            ("openai/gpt-image-2", serde_json::json!({ "quality": "low" }), none.clone(), 0.006),
            ("openai/gpt-image-2", serde_json::json!({ "quality": "high" }), none.clone(), 0.211),
            // "1536 × 1024 or 1024 × 1536" costs less than the square (the guide's
            // "Calculating costs" table, 2026-12-23), by quality; `auto` as medium.
            ("openai/gpt-image-2", serde_json::json!({ "size": "1536x1024" }), none.clone(), 0.0412),
            ("openai/gpt-image-2", serde_json::json!({ "size": "1024x1536", "quality": "high" }), none.clone(), 0.1646),
            ("openai/gpt-image-2.5-sunburst", serde_json::json!({ "size": "1536x1024" }), none.clone(), 0.0103),
            ("openai/gpt-image-2.5-flare", serde_json::json!({ "size": "1024x1536", "quality": "low" }), none.clone(), 0.0047),
            ("openai/gpt-image-2.6-sunburst", serde_json::json!({ "size": "1024x1024", "quality": "medium" }), none.clone(), 0.0435),
            ("openai/gpt-image-2.6-flare", serde_json::json!({ "size": "1536x1024", "quality": "xhigh" }), none.clone(), 0.0738),
            // Ideogram 3.0 "with Character Reference": Turbo $0.10, Default $0.15, Quality
            // $0.20; a style reference keeps the model's rate.
            ("ideogram/ideogram-v3", serde_json::json!({}), refs(1), 0.06),
            ("ideogram/ideogram-v3", serde_json::json!({}), serde_json::json!([{ "type": "url", "value": "https://x/c.png", "role": "character" }]), 0.15),
            (
                "ideogram/ideogram-v3-turbo",
                serde_json::json!({}),
                serde_json::json!([{ "type": "url", "value": "https://x/c.png", "role": "character" }]),
                0.10,
            ),
            (
                "ideogram/ideogram-v3-quality",
                serde_json::json!({}),
                serde_json::json!([{ "type": "url", "value": "https://x/c.png", "role": "character" }]),
                0.20,
            ),
            // Gemini 2.5 Flash Image "$0.039 per image"; 3.1 Flash Lite "equivalent to
            // $0.0336 per image" at 1K, its only size.
            ("google/gemini-2.5-flash-image", serde_json::json!({}), none.clone(), 0.039),
            ("google/gemini-3.1-flash-lite-image", serde_json::json!({}), none.clone(), 0.0336),
            // Vidu credits a second at 540p / 720p / 1080p: Q3 Turbo 7 / 12 / 13, Q3 Pro
            // 9 / 20 / 24; Q2 Pro Fast 1080P "16 credits for the 1st second, +4
            // credits/second thereafter" (credits at $0.005).
            ("vidu/viduq3-turbo", serde_json::json!({}), none.clone(), 0.30),
            ("vidu/viduq3-turbo", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.325),
            ("vidu/viduq3-turbo", serde_json::json!({ "resolution": "540p", "duration_seconds": 10 }), none.clone(), 0.35),
            ("vidu/viduq3-pro", serde_json::json!({}), none.clone(), 0.50),
            ("vidu/viduq3-pro", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.60),
            ("vidu/viduq3-pro", serde_json::json!({ "resolution": "540p" }), none.clone(), 0.225),
            ("vidu/viduq2-pro-fast", serde_json::json!({}), none.clone(), 0.08),
            ("vidu/viduq2-pro-fast", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.16),
            ("vidu/viduq2-pro-fast", serde_json::json!({ "resolution": "1080p", "duration_seconds": 1 }), none.clone(), 0.08),
            // Luma "Create cost (for 5s Ray 2 video)": 1080p 0.95, 4k 1.05.
            ("luma/ray-2", serde_json::json!({}), none.clone(), 0.40),
            ("luma/ray-2", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.95),
            ("luma/ray-2", serde_json::json!({ "resolution": "4k" }), none.clone(), 1.05),
            ("luma/dream-machine", serde_json::json!({ "resolution": "1080p" }), none.clone(), 0.95),
            ("luma/dream-machine", serde_json::json!({ "resolution": "4k" }), none.clone(), 1.05),
        ];
        let wrong: Vec<String> = cases
            .into_iter()
            .filter_map(|(id, params, refs, want)| {
                let got = quote(id, params.clone(), refs);
                ((got - want).abs() > 1e-6).then(|| format!("{id} {params}: {got} (want {want})"))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Every new mock model id must resolve in the registry.
    #[test]
    fn new_mock_model_ids_present() {
        let r = shipped_registry();
        let new_ids = [
            "mock/all-params-image",
            "mock/freeform-size-image",
            "mock/url-refs-image",
            "mock/base64-refs-image",
            "mock/multipart-refs-image",
            "mock/inpainting-image",
            "mock/passthrough-image",
            "mock/expensive-image",
            "mock/keyframe-video",
            "mock/passthrough-video",
            "mock/strict-duration-video",
            "mock/expensive-video",
        ];
        for id in &new_ids {
            assert!(r.get(id).is_some(), "model '{}' missing from registry", id);
        }
    }
}

#[cfg(test)]
mod refresh_guard_tests {
    use super::*;
    use std::collections::HashSet;

    fn ids(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn model(id: &str, name: &str) -> ModelSchema {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "provider": "mock",
            "media_type": "image",
            "display_name": name,
            "pricing": { "base_cost_usd": 1.0 },
            "capabilities": { "text_to_image": true },
            "prompt": { "required": true }
        }))
        .expect("a model schema")
    }

    /// A refresh holds the disabled set to the database's, unless a change was
    /// made here after it read the version: that change stands, and the next
    /// refresh applies the database, which holds it.
    #[test]
    fn the_disabled_set_is_replaced_only_if_nothing_changed_it_since() {
        let r = CapabilityRegistry::default();
        let v = r.disabled_version();
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&["a/x"])), Some(true), "applied");
        assert!(r.is_disabled("a/x"));
        let v = r.disabled_version();
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&["a/x"])), Some(false), "the same set changes nothing");
        let v = r.disabled_version();
        r.set_disabled("a/y", true); // a PATCH here, after the refresh read the version
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&[])), None, "refused: the PATCH stands");
        assert!(r.is_disabled("a/x") && r.is_disabled("a/y"));
        assert_eq!(r.replace_disabled_unless_changed(r.disabled_version(), ids(&[])), Some(true), "a fresh read applies");
    }

    /// Of two refreshes that read the same version, the second stands down
    /// once the first changed the set (the next tick applies the database).
    #[test]
    fn a_replace_that_changed_the_set_makes_an_overlapping_one_stand_down() {
        let r = CapabilityRegistry::default();
        let v = r.disabled_version();
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&["a/x"])), Some(true));
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&[])), None, "it read before the first one applied");
        assert!(r.is_disabled("a/x"));
        let v = r.disabled_version();
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&["a/x"])), Some(false));
        assert_eq!(r.replace_disabled_unless_changed(v, ids(&["a/x"])), Some(false), "one that changed nothing leaves the version");
    }

    /// The same guard for the runtime layer: an update a refresh planned from
    /// its read is refused once a save here changed the layer after it read
    /// the version.
    #[test]
    fn the_runtime_layer_is_updated_only_if_nothing_changed_it_since() {
        let r = CapabilityRegistry::default();
        let v = r.runtime_version();
        assert_eq!(r.update_runtime_unless_changed(v, vec![model("m/a", "one")], &[]), Some(true));
        assert_eq!(r.runtime_model("m/a").unwrap().display_name, "one");
        let v = r.runtime_version();
        assert_eq!(r.update_runtime_unless_changed(v, vec![], &["m/none".to_string()]), Some(false), "nothing to remove");
        let v = r.runtime_version();
        r.remove_runtime("m/a"); // a DELETE here, after the refresh read the version
        assert_eq!(r.update_runtime_unless_changed(v, vec![model("m/a", "one")], &[]), None, "refused: the DELETE stands");
        assert!(r.runtime_model("m/a").is_none());
        let v = r.runtime_version();
        r.upsert_runtime(model("m/b", "two")); // a POST or PUT here
        assert_eq!(r.update_runtime_unless_changed(v, vec![], &["m/b".to_string()]), None, "refused: the save stands");
        assert_eq!(r.runtime_model("m/b").unwrap().display_name, "two");
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    fn registry(retires_at: &str) -> CapabilityRegistry {
        CapabilityRegistry::from_yaml_strs(&[(
            "t.yaml",
            &format!(
                r#"
models:
  - id: x/old
    provider: x
    media_type: image
    display_name: Old
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true }}
    prompt: {{ required: true }}
    deprecated_at: 2020-01-01
    retires_at: {retires_at}
    replaced_by: x/new
  - id: x/new
    provider: x
    media_type: image
    display_name: New
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true }}
    prompt: {{ required: true }}
"#
            ),
        )])
        .unwrap()
    }

    /// L14: from the day after its retirement a model is neither listed nor
    /// resolved for a request; until then it is served, as deprecated.
    #[test]
    fn a_model_past_its_retirement_is_no_longer_served() {
        let gone = registry("2020-06-30");
        assert!(gone.served().iter().all(|m| m.id != "x/old"));
        assert!(gone.resolve("x/old").is_none());
        let going = registry("2999-12-31");
        let old = going.resolve("x/old").expect("still served");
        assert_eq!(going.status_of(&old), crate::capabilities::ModelStatus::Deprecated);
        assert_eq!(going.status_of(&going.resolve("x/new").unwrap()), crate::capabilities::ModelStatus::Active);
    }

    /// The tests' own catalog serves every row, whatever day it is: they'd fail by themselves from a vendor's shutdown on.
    #[test]
    fn the_tests_catalog_outlives_its_vendors() {
        let r = CapabilityRegistry::shipped();
        let retired: Vec<_> = r.all().filter(|m| r.retired(&m.id).is_some()).map(|m| &m.id).collect();
        assert!(retired.is_empty(), "{retired:?}");
        assert_eq!(r.served().len(), r.len());
    }

    /// A deprecation dated ahead is the vendor's notice: the model is active
    /// until that day, deprecated from it. A shutdown date marks it
    /// deprecated at once, since the end is announced.
    #[test]
    fn a_deprecation_dated_ahead_starts_on_its_day() {
        let r = CapabilityRegistry::from_yaml_strs(&[(
            "t.yaml",
            r#"
models:
  - id: x/later
    provider: x
    media_type: image
    display_name: Later
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
    deprecated_at: 2030-01-01
"#,
        )])
        .unwrap();
        let m = r.get("x/later").unwrap();
        let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
        assert_eq!(m.status_on(day("2029-12-31")), crate::capabilities::ModelStatus::Active);
        assert_eq!(m.status_on(day("2030-01-01")), crate::capabilities::ModelStatus::Deprecated);
        let going = registry("2999-12-31");
        assert_eq!(
            going.get("x/old").unwrap().status_on(day("2019-01-01")),
            crate::capabilities::ModelStatus::Deprecated,
            "a shutdown date is announced at once"
        );
    }

    /// Whoever asks for the models gets the rows there are: a copy of the whole
    /// catalog takes megabytes, for each list that is made of it.
    #[test]
    fn reading_the_catalog_copies_none_of_it() {
        let r = registry("2999-12-31");
        let mut added = r.get("x/old").unwrap().clone();
        added.id = "x/added".into();
        r.upsert_runtime(added);
        let (first, second) = (r.served(), r.served());
        assert_eq!(first.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["x/added", "x/new", "x/old"]);
        for (one, again) in first.iter().zip(&second) {
            assert!(Arc::ptr_eq(one, again) && Arc::ptr_eq(one, &r.resolve(&one.id).unwrap()), "{}", one.id);
        }
    }

    /// A row that reads otherwise on the next replica, or after a restart, is
    /// taken for somebody else's change.
    #[test]
    fn a_model_reads_the_same_after_every_start() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let read = || {
            let r = CapabilityRegistry::from_dir(&dir).unwrap();
            r.all().map(|m| (m.id.clone(), serde_json::to_string(m).unwrap())).collect::<std::collections::BTreeMap<_, _>>()
        };
        let (first, second) = (read(), read());
        let differ: Vec<&String> = first.iter().filter(|(id, text)| second.get(*id) != Some(*text)).map(|(id, _)| id).collect();
        assert!(differ.is_empty(), "{} of {} models: {:?}", differ.len(), first.len(), &differ[..differ.len().min(5)]);
    }

    #[test]
    fn the_catalog_version_changes_with_any_field() {
        let a = registry("2999-12-31").catalog_version();
        assert_eq!(a, registry("2999-12-31").catalog_version());
        assert_ne!(a, registry("2999-12-30").catalog_version());
    }

    /// Every model listing carries the version, and working it out reads the
    /// whole catalog, so it is kept until something served changes: a runtime
    /// model, the disabled set, or (by date) a retirement.
    #[test]
    fn the_catalog_version_is_kept_until_what_is_served_changes() {
        let r = registry("2999-12-31");
        let first = r.catalog_version();
        assert!(std::sync::Arc::ptr_eq(&first, &r.catalog_version()), "worked out again with nothing changed");

        r.set_disabled("x/old", true);
        let without = r.catalog_version();
        assert_ne!(without, first);
        r.set_disabled("x/old", false);
        assert_eq!(r.catalog_version(), first, "a function of what is served, not of how it got there");

        let mut added = r.get("x/old").unwrap().clone();
        added.id = "x/added".into();
        r.upsert_runtime(added);
        assert_ne!(r.catalog_version(), first);
        r.remove_runtime("x/added");
        assert_eq!(r.catalog_version(), first);
    }

    /// Two processes or replicas serving one catalog report one version: the
    /// fingerprint cannot follow a map's per-instance iteration order.
    #[test]
    fn the_catalog_version_is_a_function_of_the_catalog_alone() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../models");
        let versions: Vec<std::sync::Arc<str>> = (0..4).map(|_| CapabilityRegistry::from_dir(&dir).unwrap().catalog_version()).collect();
        assert!(versions.windows(2).all(|w| w[0] == w[1]), "{versions:?}");
    }
}
