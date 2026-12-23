//! Runway 3D (mesh) generation: the third-party mesh models Runway resells
//! ([`MESHES`]: Microsoft's TRELLIS 2, Tripo H3.1 and H3.5, Tencent's Hunyuan
//! 3D 3.1 Pro), under the key and task API of its images and videos.
//!
//! ```text
//! POST {base}/text_to_mesh   {model, promptText, …}                                → {"id"}
//! POST {base}/image_to_mesh  {model, imageUri | referenceImages: [{uri, type}], …} → {"id"}
//! GET  {base}/tasks/{id}     status, progress, failure, output: [the GLB's URL]
//! ```
//!
//! `{base}` is `https://api.dev.runwayml.com/v1`; `api_base` overrides it, as
//! it does for Runway's images and videos.
//!
//! # References (read 2026-12-23)
//!
//! - Endpoints — "Use `POST /v1/text_to_mesh` for text or `POST
//!   /v1/image_to_mesh` for images. Do not combine a text prompt with
//!   reference images.": <https://docs.dev.runwayml.com/guides/models.md>
//! - Every field, its type and bounds: <https://docs.dev.runwayml.com/openapi.json>
//! - Views — "For Tripo, a single image may omit `type`. With multiple images,
//!   every image must have a distinct `type` and the views must form a set
//!   without gaps: `front`, `left`, `back`, `right`."; "For Hunyuan, include a
//!   front view and give each image a different `type`":
//!   <https://docs.dev.runwayml.com/assets/inputs.md>
//! - Output — "one GLB mesh in the successful task's `output` array"; "These
//!   endpoints do not offer OBJ, FBX, or an `outputFormat` selector."; the
//!   links "will expire within 24-48 hours":
//!   <https://docs.dev.runwayml.com/assets/outputs.md>
//! - Price — "Each request generates one GLB mesh. One credit costs $0.01.":
//!   <https://docs.dev.runwayml.com/guides/pricing.md>

use async_trait::async_trait;
use reqwest::{Client, Method, RequestBuilder};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use super::download::AssetError;
use crate::capabilities::ModelSchema;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::image::runway::{cancel_task, runway_uri, submit_task, RUNWAY_VERSION};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, CancelOutcome, Fetch, HealthCheckResult, Model3dExtras, Model3dFile,
    Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, Preflight, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

/// Runway's API, the one its images and videos call. `api_base` overrides it.
const DEFAULT_API_BASE: &str = "https://api.dev.runwayml.com/v1";

/// Largest result pulled down: litegen's mesh reader refuses more anyway.
const MAX_ASSET_BYTES: u64 = crate::mesh::MAX_INPUT_BYTES as u64;

/// How a model's image-to-mesh request takes its images.
enum Images {
    /// `imageUri`, "Exactly one image".
    One,
    /// `referenceImages`, each naming its side in `type`: litegen's view and
    /// Runway's name for it, front first.
    Views(&'static [(&'static str, &'static str)]),
}

/// The fields that turn textures and PBR on and off.
enum Materials {
    /// None: always a textured mesh.
    Textured,
    /// `texture` and `pbr` ("PBR enables textures even when `texture` is `false`").
    Switches,
    /// `generateType` (`Normal` "textured, the default" or `Geometry`
    /// "untextured") and `enablePbr`.
    GenerateType,
}

/// One mesh model: its branches of the two endpoints' request unions. Prices,
/// bounds and defaults are on its catalog row.
struct Mesh {
    /// Runway's `model`, and the catalog id's suffix.
    wire: &'static str,
    /// Whether `/v1/text_to_mesh` has a branch for it.
    text: bool,
    images: Images,
    materials: Materials,
    /// The field `target_polycount` goes in.
    faces: Option<&'static str>,
    /// The field `seed` goes in.
    seed: Option<&'static str>,
    /// `extra` fields only its text-to-mesh branch has…
    text_only: &'static [&'static str],
    /// …and only its image-to-mesh branch.
    images_only: &'static [&'static str],
}

const TRIPO_VIEWS: &[(&str, &str)] = &[("front", "front"), ("left", "left"), ("back", "back"), ("right", "right")];

const HUNYUAN_VIEWS: &[(&str, &str)] = &[
    ("front", "front"), ("back", "back"), ("left", "left"), ("right", "right"),
    ("top", "top"), ("bottom", "bottom"), ("front-left", "left_front"), ("front-right", "right_front"),
];

/// Every mesh model litegen carries (models/runway.yaml). Not carried:
/// seed3d_3_0, which is in the OpenAPI document but on neither the models nor
/// the pricing guide.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
const MESHES: &[Mesh] = &[
    Mesh { wire: "trellis_2", text: false, images: Images::One, materials: Materials::Textured, faces: None, seed: Some("seed"), text_only: &[], images_only: &[] },
    Mesh { wire: "tripo3d_h3_1", text: true, images: Images::Views(TRIPO_VIEWS), materials: Materials::Switches, faces: Some("faceLimit"), seed: Some("modelSeed"), text_only: &["imageSeed"], images_only: &["textureAlignment", "orientation"] },
    Mesh { wire: "tripo3d_h3_5", text: true, images: Images::Views(TRIPO_VIEWS), materials: Materials::Switches, faces: Some("faceLimit"), seed: Some("modelSeed"), text_only: &["imageSeed"], images_only: &["textureAlignment", "orientation"] },
    Mesh { wire: "hunyuan_3d_3_1_pro", text: true, images: Images::Views(HUNYUAN_VIEWS), materials: Materials::GenerateType, faces: Some("faceCount"), seed: None, text_only: &[], images_only: &[] },
];

/// Body fields litegen sets itself; `extra` cannot replace them.
const OWNED_FIELDS: &[&str] = &[
    "model", "promptText", "imageUri", "referenceImages", "texture", "pbr", "generateType", "enablePbr", "faceLimit", "faceCount", "seed",
    "modelSeed",
];

/// The most faces Tripo H3.1 makes with standard geometry: "Maximum face
/// count: 1,500,000 with standard geometry or 2,000,000 with detailed
/// geometry."
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
const TRIPO_H3_1_STANDARD_FACES: u32 = 1_500_000;

/// What Runway can't take of a request's own params, whichever images it
/// carries: `preflight` answers with it before the billed call, and
/// `generate` checks it again.
fn refusal(mesh: &Mesh, extras: &Model3dExtras) -> Option<String> {
    let extra = |key: &str| extras.extra.as_ref().and_then(|e| e.get(key)).and_then(Value::as_str);
    match mesh.wire {
        // "`enablePbr` defaults to `false` and requires `Normal`."
        "hunyuan_3d_3_1_pro" if extras.texture == Some(false) && extras.pbr == Some(true) => {
            Some("makes PBR materials only on a textured mesh: leave out pbr, or texture: false".into())
        }
        "tripo3d_h3_1"
            if extras.target_polycount.is_some_and(|n| n > TRIPO_H3_1_STANDARD_FACES) && extra("geometryQuality") != Some("detailed") =>
        {
            Some(format!("makes at most {TRIPO_H3_1_STANDARD_FACES} faces with standard geometry: send extra.geometryQuality \"detailed\" for more"))
        }
        _ => None,
    }
}

fn poll(status: GenerationStatus, progress: u8, error: Option<String>, files: Vec<Model3dFile>, meta: HashMap<String, Value>) -> Model3dGenerationPollResult {
    Model3dGenerationPollResult { status, progress, files, error, metadata: meta, stage_context: None, next_stage: None }
}

pub struct RunwayModel3dProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
    /// Result downloads, following no redirects past the public-address check.
    asset_client: Client,
    /// Only the tests, whose mock vendor runs on loopback, turn it off.
    public_assets_only: bool,
}

impl Default for RunwayModel3dProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl RunwayModel3dProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &HashMap<String, String>) -> Client {
        crate::providers::api_client(Duration::from_secs(120), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            auth: AuthSpec::bearer(),
            client: Self::api_client(&Default::default()),
            asset_client: crate::util::ssrf::public_only_download_client(Duration::from_secs(600), Duration::from_secs(60)),
            public_assets_only: true,
        }
    }

    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or(DEFAULT_API_BASE)
            .trim_end_matches('/')
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("runway".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, ProviderError> {
        let builder = self.client.request(method, format!("{}/{path}", self.api_base())).header("X-Runway-Version", RUNWAY_VERSION);
        crate::providers::auth::apply(&self.auth, &self.creds()?, builder)
    }

    /// The mesh model behind a litegen id; `None` for an id with no arm, which
    /// is refused rather than billed as another model (L13).
    fn mesh(model_id: &str) -> Option<&'static Mesh> {
        let id = model_id.strip_prefix("runway/").unwrap_or(model_id);
        MESHES.iter().find(|m| m.wire == id)
    }

    /// A task as Runway reports it (`GET {base}/tasks/{id}`).
    async fn task(&self, id: &str) -> Result<Value, ProviderError> {
        let resp = crate::providers::inject_trace_headers(self.request(Method::GET, &format!("tasks/{id}"))?).send().await.map_err(|e| {
            ProviderError::RequestFailed { message: format!("Runway poll failed: {e}"), status_code: None, provider_error: None, retryable: true }
        })?;
        crate::providers::video::read_poll_json(resp, "runway").await
    }

    /// The body of a request, and the endpoint its images choose.
    fn body(
        &self,
        mesh: &Mesh,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<(&'static str, Value), ProviderError> {
        let refuse = |why: String| ProviderError::InvalidRequest(format!("{} {why}", model.id));
        let mut images: Vec<(&str, String)> = Vec::new();
        for rf in &materialized.refs {
            let uri = runway_uri(&rf.form)?.ok_or_else(|| refuse("takes its images as URLs".into()))?;
            images.push((rf.role.as_str(), uri));
        }
        let prompt = base.prompt.trim();
        let (endpoint, other_mode, needs) = if images.is_empty() {
            ("text_to_mesh", mesh.images_only, "reference images")
        } else {
            ("image_to_mesh", mesh.text_only, "a prompt and no images")
        };
        if images.is_empty() && !mesh.text {
            return Err(refuse("makes a mesh from an image: send one".into()));
        }
        if images.is_empty() && prompt.is_empty() {
            return Err(refuse("needs a prompt, or reference images".into()));
        }
        if !images.is_empty() && !prompt.is_empty() {
            return Err(refuse("takes a prompt or reference images, not both".into()));
        }

        // `extra` first, so nothing below can be replaced by it.
        let mut body = json!({});
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
            if other_mode.contains(&k.as_str()) {
                return Err(refuse(format!("takes `{k}` only with {needs}")));
            }
            body[k] = v.clone();
        }
        body["model"] = json!(crate::providers::wire_model(self.config.as_ref(), &model.id, mesh.wire));
        if images.is_empty() {
            body["promptText"] = json!(base.prompt);
        } else {
            match &mesh.images {
                Images::One => {
                    let [(_, uri)] = images.as_slice() else { return Err(refuse("takes exactly one image".into())) };
                    body["imageUri"] = json!(uri);
                }
                Images::Views(views) => body["referenceImages"] = Self::reference_images(&images, views).map_err(refuse)?,
            }
        }
        match mesh.materials {
            Materials::Textured => {}
            Materials::Switches => {
                if let Some(texture) = extras.texture {
                    body["texture"] = json!(texture);
                }
                if let Some(pbr) = extras.pbr {
                    body["pbr"] = json!(pbr);
                }
            }
            Materials::GenerateType => {
                if let Some(texture) = extras.texture {
                    body["generateType"] = json!(if texture { "Normal" } else { "Geometry" });
                }
                if let Some(pbr) = extras.pbr {
                    body["enablePbr"] = json!(pbr);
                }
            }
        }
        // Each reaches only a model whose row declares it (the validator). A
        // row's default face count is sent too: it keeps the file readable.
        if let (Some(field), Some(faces)) = (mesh.faces, super::int_or_default(model, "target_polycount", extras.target_polycount)) {
            body[field] = json!(faces);
        }
        if let (Some(field), Some(seed)) = (mesh.seed, base.seed) {
            body[field] = json!(seed);
        }
        Ok((endpoint, body))
    }

    /// `referenceImages`: a lone `init` image without a `type`, or each view
    /// with its own, front first whatever order they came in.
    fn reference_images(images: &[(&str, String)], views: &[(&str, &str)]) -> Result<Value, String> {
        if let [("init", uri)] = images {
            return Ok(json!([{ "uri": uri }]));
        }
        let sent: Vec<(&str, &String)> = images.iter().filter_map(|(role, uri)| Some((role.strip_prefix("view-")?, uri))).collect();
        if sent.len() < images.len() {
            return Err("takes one init image or view-* images, not both".into());
        }
        if let Some((view, _)) = sent.iter().find(|(view, _)| !views.iter().any(|(ours, _)| ours == view)) {
            return Err(format!("takes no view-{view} image"));
        }
        let in_order = views.iter().flat_map(|(ours, theirs)| {
            sent.iter().filter(move |(view, _)| view == ours).map(move |(_, uri)| json!({ "uri": uri, "type": theirs }))
        });
        Ok(Value::Array(in_order.collect()))
    }
}

#[async_trait]
impl Model3dProvider for RunwayModel3dProvider {
    fn name(&self) -> &str {
        "runway"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        if !config.api_keys.is_empty() {
            self.key_pool = Some(ApiKeyPool::shared(config.api_keys.clone()));
        }
        self.client = Self::api_client(&config.extra_headers);
        self.config = Some(config);
    }

    fn is_configured(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.key_pool.is_some())
    }

    /// Runway has no free check to run; a combination of params it documents
    /// as impossible ([`refusal`]) is refused before the billed call.
    async fn preflight(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Preflight, ProviderError> {
        if let Some(why) = Self::mesh(&model.id).and_then(|mesh| refusal(mesh, extras)) {
            return Ok(Preflight::Refuse { code: "param_conflict", message: format!("{} {why}", model.id) });
        }
        Ok(Preflight::Proceed { context: None })
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let mesh = Self::mesh(&model.id)
            .ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "runway".into() })?;
        if let Some(why) = refusal(mesh, extras) {
            return Err(ProviderError::InvalidRequest(format!("{} {why}", model.id)));
        }
        let (endpoint, body) = self.body(mesh, model, base, extras, materialized)?;
        let id = submit_task(self.request(Method::POST, endpoint)?.json(&body)).await?;
        Ok(Model3dGenerationHandle { provider_job_id: id, provider: "runway".into(), model: model.id.clone(), stage_context: None })
    }

    async fn poll_status(&self, handle: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
        self.poll_status_gated(handle, &crate::providers::AlwaysFetch).await
    }

    /// On success, `gate` decides whether this observer downloads the mesh,
    /// or for a job that keeps nothing only checks its link; after a long
    /// wait for it, the task is read again for a link that has not expired.
    async fn poll_status_gated(
        &self,
        handle: &Model3dGenerationHandle,
        gate: &dyn crate::providers::FetchGate,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        let id = &handle.provider_job_id;
        let meta: HashMap<String, Value> = HashMap::from([("provider".to_string(), json!("runway")), ("task_id".to_string(), json!(id))]);
        let failed = |why: String| poll(GenerationStatus::Failed, 100, Some(why), Vec::new(), meta.clone());
        let task = self.task(id).await?;
        match task["status"].as_str() {
            Some("SUCCEEDED") => {}
            Some("PENDING") => return Ok(poll(GenerationStatus::Pending, 0, None, Vec::new(), meta)),
            // RUNNING `progress` is a fraction: "minimum": 0, "maximum": 1.
            Some("RUNNING" | "THROTTLED") => {
                let progress = (task["progress"].as_f64().unwrap_or(0.5) * 100.0).round().clamp(1.0, 99.0) as u8;
                return Ok(poll(GenerationStatus::Processing, progress, None, Vec::new(), meta));
            }
            Some(state @ ("FAILED" | "CANCELLED")) => {
                let why = task["failure"].as_str().or_else(|| task["failureCode"].as_str()).unwrap_or("no reason given");
                return Ok(failed(format!("Runway task {}: {why}", state.to_ascii_lowercase())));
            }
            other => return Ok(failed(crate::providers::video::unknown_state_message("runway", other))),
        }
        let output = |task: &Value| task["output"][0].as_str().filter(|u| !u.is_empty()).map(str::to_string);
        let Some(mut url) = output(&task) else {
            return Ok(failed("Runway task succeeded with no output".into()));
        };
        let answer = gate.ask().await;
        match answer {
            Fetch::StandAside => {
                let mut aside = poll(GenerationStatus::Completed, 100, None, Vec::new(), meta);
                crate::proxy::model3d_deliver::stand_aside(&mut aside);
                return Ok(aside);
            }
            Fetch::Go { waited } | Fetch::LinksOnly { waited } if waited >= crate::providers::REFRESH_LINKS_AFTER => {
                if let Some(fresh) = output(&self.task(id).await?) {
                    url = fresh;
                }
            }
            Fetch::Go { .. } | Fetch::LinksOnly { .. } => {}
        }
        // Keeping nothing, the link is the answer: checked, not downloaded.
        let links_only = matches!(answer, Fetch::LinksOnly { .. });
        let got = match super::download::fetch_or_check(&self.asset_client, &url, MAX_ASSET_BYTES, self.public_assets_only, "runway", links_only).await {
            Ok(got) => got,
            Err(AssetError::Transient(e)) => return Err(e),
            Err(AssetError::Gone(why)) => return Ok(failed(format!("Runway's mesh could not be downloaded: {why}"))),
        };
        let file = Model3dFile {
            kind: Model3dAssetKind::Mesh,
            format: DEFAULT_MODEL3D_FORMAT.to_string(),
            content_type: crate::store::model3d_content_type(DEFAULT_MODEL3D_FORMAT, &got.content_type).to_string(),
            bytes: got.bytes,
            polycount: None,
            width: None,
            height: None,
            manifest: None,
            source_url: Some(url),
            size_bytes: got.size_bytes,
        };
        Ok(poll(GenerationStatus::Completed, 100, None, vec![file], meta))
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &Model3dGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, None))
    }

    /// Cancel a task that has not finished ([`cancel_task`]).
    async fn cancel(&self, handle: &Model3dGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        let path = format!("tasks/{}", handle.provider_job_id);
        cancel_task(self.request(Method::GET, &path)?, self.request(Method::DELETE, &path)?).await
    }

    async fn health_check(&self) -> HealthCheckResult {
        let configured = self.is_configured();
        HealthCheckResult {
            healthy: configured,
            // Runway has no cheap unauthenticated ping; report configured.
            message: if configured { "Runway 3D provider configured".into() } else { "Runway 3D provider not configured".into() },
            latency_ms: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn catalog() -> crate::capabilities::CapabilityRegistry {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).unwrap()
    }

    fn schema(id: &str) -> ModelSchema {
        catalog().get(id).unwrap_or_else(|| panic!("{id} is not in the catalog")).clone()
    }

    fn provider(server: &MockServer) -> RunwayModel3dProvider {
        let mut p = RunwayModel3dProvider::new();
        p.configure(ProviderInstanceConfig {
            api_keys: vec![ApiKeyEntry { key: "rw_pooled".into(), weight: 1, label: None }],
            api_base: Some(format!("{}/v1", server.uri())),
            ..Default::default()
        });
        p.public_assets_only = false;
        p
    }

    fn base(model: &str, prompt: &str, seed: Option<i64>) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.into(), model: model.into(), n: 1, negative_prompt: None, seed,
            reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn extras(extra: Value) -> Model3dExtras {
        Model3dExtras { extra: Some(extra), ..Model3dExtras::for_formats(&["glb"]) }
    }

    fn images(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .map(|role| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Url(format!("https://example.com/{role}.png")), time_s: None })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// A Runway that takes every mesh task, answering with its id.
    async fn accepting_server() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("authorization", "Bearer rw_pooled"))
            .and(header("x-runway-version", "2024-11-06"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "mesh-1" })))
            .mount(&server)
            .await;
        server
    }

    /// The path and body of the last request the server saw.
    async fn last_sent(server: &MockServer) -> (String, Value) {
        let all = server.received_requests().await.unwrap();
        let r = all.last().expect("a request");
        (r.url.path().to_string(), serde_json::from_slice(&r.body).unwrap())
    }

    #[test]
    fn every_runway_mesh_row_is_served_here_and_every_model_here_is_in_the_catalog() {
        let catalog = catalog();
        let mut rows: Vec<String> =
            catalog.for_provider("runway").filter(|m| m.media_type == crate::capabilities::MediaType::Model3d).map(|m| m.id.clone()).collect();
        rows.sort();
        let mut served: Vec<String> = MESHES.iter().map(|m| format!("runway/{}", m.wire)).collect();
        served.sort();
        assert_eq!(rows, served);
        for m in MESHES {
            let row = schema(&format!("runway/{}", m.wire));
            assert_eq!(row.capabilities.text_to_3d, m.text, "{}: text-to-mesh", row.id);
            assert_eq!(row.capabilities.multiview_to_3d, matches!(m.images, Images::Views(_)), "{}: views", row.id);
            assert_eq!(row.params.contains_key("target_polycount"), m.faces.is_some(), "{}: a face count", row.id);
            assert_eq!(row.params.contains_key("seed"), m.seed.is_some(), "{}: a seed", row.id);
            assert_eq!(row.params.contains_key("texture"), !matches!(m.materials, Materials::Textured), "{}: textures", row.id);
            // Every side the row takes has a Runway name.
            let views: std::collections::BTreeSet<String> = match m.images {
                Images::Views(views) => views.iter().map(|(ours, _)| format!("view-{ours}")).collect(),
                Images::One => Default::default(),
            };
            let roles = &row.ref_inputs.as_ref().unwrap().roles;
            assert_eq!(roles.keys().filter(|k| k.starts_with("view-")).cloned().collect::<std::collections::BTreeSet<_>>(), views, "{}", row.id);
        }
        assert!(RunwayModel3dProvider::mesh("runway/not-a-model").is_none());
    }

    /// TRELLIS 2 takes one `imageUri`, its `seed` and its own options, and no
    /// prompt.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (POST /v1/image_to_mesh, 2026-12-23)
    #[tokio::test]
    async fn trellis_sends_one_image_and_its_own_options() {
        let server = accepting_server().await;
        let id = "runway/trellis_2";
        let x = extras(json!({ "resolution": 1536, "textureSize": 4096, "decimationTarget": 200000, "remesh": false, "model": "tripo3d_h3_1", "imageUri": "x" }));
        let h = provider(&server).generate(&schema(id), &base(id, "", Some(7)), &x, &images(&["init"])).await.unwrap();
        assert_eq!((h.provider_job_id.as_str(), h.provider.as_str(), h.model.as_str()), ("mesh-1", "runway", id));
        let (path, body) = last_sent(&server).await;
        assert_eq!(path, "/v1/image_to_mesh");
        assert_eq!(body, json!({
            "model": "trellis_2", "imageUri": "https://example.com/init.png", "seed": 7,
            "resolution": 1536, "textureSize": 4096, "decimationTarget": 200000, "remesh": false,
        }));
    }

    /// Tripo: text goes to text_to_mesh with its own fields; views go to
    /// image_to_mesh, each with its `type`, front first; a lone init image
    /// "may omit `type`". H3.5 always gets a face count: left to itself it
    /// makes about 5 million faces, some 155 MB, more than litegen reads, so
    /// the job would be billed and lost.
    /// @see <https://docs.dev.runwayml.com/assets/inputs.md> (3D mesh inputs, 2026-12-23)
    #[tokio::test]
    async fn tripo_takes_a_prompt_or_named_views() {
        let server = accepting_server().await;
        let p = provider(&server);
        let id = "runway/tripo3d_h3_5";
        let x = Model3dExtras {
            texture: Some(false), pbr: Some(false), target_polycount: Some(50_000),
            ..extras(json!({ "imageSeed": 3, "geometryQuality": "detailed" }))
        };
        p.generate(&schema(id), &base(id, "a knight", Some(7)), &x, &images(&[])).await.unwrap();
        let (path, body) = last_sent(&server).await;
        assert_eq!(path, "/v1/text_to_mesh");
        assert_eq!(body, json!({
            "model": "tripo3d_h3_5", "promptText": "a knight", "texture": false, "pbr": false,
            "faceLimit": 50000, "modelSeed": 7, "imageSeed": 3, "geometryQuality": "detailed",
        }));

        let x = extras(json!({ "textureQuality": "extreme", "orientation": "align_image", "upscale": true }));
        p.generate(&schema(id), &base(id, "", None), &x, &images(&["view-back", "view-front", "view-left"])).await.unwrap();
        let (path, body) = last_sent(&server).await;
        assert_eq!(path, "/v1/image_to_mesh");
        assert_eq!(body, json!({
            "model": "tripo3d_h3_5",
            "referenceImages": [
                { "uri": "https://example.com/view-front.png", "type": "front" },
                { "uri": "https://example.com/view-left.png", "type": "left" },
                { "uri": "https://example.com/view-back.png", "type": "back" },
            ],
            "textureQuality": "extreme", "orientation": "align_image", "upscale": true, "faceLimit": 2_000_000,
        }));

        let id = "runway/tripo3d_h3_1";
        p.generate(&schema(id), &base(id, "", None), &extras(json!({})), &images(&["init"])).await.unwrap();
        let (_, body) = last_sent(&server).await;
        assert_eq!(body, json!({ "model": "tripo3d_h3_1", "referenceImages": [{ "uri": "https://example.com/init.png" }] }));
    }

    /// Hunyuan spells its switches `generateType` ("Normal" textured,
    /// "Geometry" untextured) and `enablePbr`, and its corner views
    /// `left_front` and `right_front`.
    /// @see <https://docs.dev.runwayml.com/guides/models.md> (3D mesh generation, 2026-12-23)
    #[tokio::test]
    async fn hunyuan_maps_materials_faces_and_corner_views() {
        let server = accepting_server().await;
        let p = provider(&server);
        let id = "runway/hunyuan_3d_3_1_pro";
        let x = Model3dExtras { texture: Some(true), pbr: Some(true), target_polycount: Some(40_000), ..extras(json!({})) };
        p.generate(&schema(id), &base(id, "", None), &x, &images(&["view-front-right", "view-front", "view-front-left"])).await.unwrap();
        let (path, body) = last_sent(&server).await;
        assert_eq!(path, "/v1/image_to_mesh");
        assert_eq!(body, json!({
            "model": "hunyuan_3d_3_1_pro", "generateType": "Normal", "enablePbr": true, "faceCount": 40000,
            "referenceImages": [
                { "uri": "https://example.com/view-front.png", "type": "front" },
                { "uri": "https://example.com/view-front-left.png", "type": "left_front" },
                { "uri": "https://example.com/view-front-right.png", "type": "right_front" },
            ],
        }));
        let x = Model3dExtras { texture: Some(false), ..extras(json!({})) };
        p.generate(&schema(id), &base(id, "a vase", None), &x, &images(&[])).await.unwrap();
        let (path, body) = last_sent(&server).await;
        assert_eq!(path, "/v1/text_to_mesh");
        // The row's default face count, the one Runway adds nothing for:
        // "`faceCount` other than 500,000 | 15".
        assert_eq!(body, json!({ "model": "hunyuan_3d_3_1_pro", "promptText": "a vase", "generateType": "Geometry", "faceCount": 500_000 }));
    }

    /// Requests Runway documents as impossible are refused before any call:
    /// "Do not combine a text prompt with reference images"; `imageSeed` is
    /// in the text branch only, `textureAlignment` and `orientation` in the
    /// image one; "`enablePbr` … requires `Normal`"; Tripo H3.1's "1,500,000
    /// with standard geometry". The last two need no images to know, so the
    /// preflight refuses them, before the billed call.
    /// @see <https://docs.dev.runwayml.com/guides/models.md> (2026-12-23)
    /// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
    #[tokio::test]
    async fn a_request_runway_cannot_take_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let p = provider(&server);
        let geometry_pbr = Model3dExtras { texture: Some(false), pbr: Some(true), ..extras(json!({})) };
        let many_faces = |quality: Value| Model3dExtras { target_polycount: Some(1_600_000), ..extras(quality) };
        for (id, prompt, x, roles) in [
            ("runway/trellis_2", "", extras(json!({})), &[][..]),
            ("runway/tripo3d_h3_1", "", extras(json!({})), &[][..]),
            ("runway/tripo3d_h3_1", "a knight", extras(json!({})), &["init"][..]),
            ("runway/tripo3d_h3_1", "", extras(json!({ "imageSeed": 3 })), &["init"][..]),
            ("runway/tripo3d_h3_5", "a knight", extras(json!({ "textureAlignment": "geometry" })), &[][..]),
            ("runway/tripo3d_h3_5", "", extras(json!({})), &["init", "view-front"][..]),
            ("runway/tripo3d_h3_5", "", extras(json!({})), &["view-front", "view-top"][..]),
            ("runway/hunyuan_3d_3_1_pro", "a vase", geometry_pbr.clone(), &[][..]),
            ("runway/tripo3d_h3_1", "a knight", many_faces(json!({})), &[][..]),
        ] {
            let err = p.generate(&schema(id), &base(id, prompt, None), &x, &images(roles)).await.unwrap_err();
            assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.starts_with(id)), "{id} {roles:?}: {err:?}");
        }
        for (id, x) in [("runway/hunyuan_3d_3_1_pro", geometry_pbr), ("runway/tripo3d_h3_1", many_faces(json!({ "geometryQuality": "standard" })))] {
            let v = p.preflight(&schema(id), &x).await.unwrap();
            assert!(matches!(&v, Preflight::Refuse { code: "param_conflict", message } if message.starts_with(id)), "{id}: {v:?}");
        }
        let detailed = many_faces(json!({ "geometryQuality": "detailed" }));
        assert!(matches!(p.preflight(&schema("runway/tripo3d_h3_1"), &detailed).await.unwrap(), Preflight::Proceed { .. }));
        assert!(server.received_requests().await.unwrap().is_empty(), "a refused request reached Runway");
    }

    /// Runway's 400 names the field that was wrong in `issues`; the caller
    /// gets both, and a refused submit is not sent again.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (POST /v1/text_to_mesh, 400, 2026-12-23)
    #[tokio::test]
    async fn runways_reason_reaches_the_caller() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "error": "Validation of body failed",
                "issues": [{ "code": "too_small", "path": ["faceLimit"], "message": "Number must be greater than or equal to 1000" }],
                "docUrl": "https://docs.dev.runwayml.com/api",
            })))
            .mount(&server)
            .await;
        let id = "runway/tripo3d_h3_1";
        let err = provider(&server).generate(&schema(id), &base(id, "a knight", None), &extras(json!({})), &images(&[])).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { status_code: Some(400), retryable: false, .. }), "{err:?}");
        let shown = err.to_string();
        assert!(shown.contains("Validation of body failed") && shown.contains("faceLimit: Number must be greater"), "{shown}");
    }

    // ─── Polling ────────────────────────────────────────────────────────────

    fn handle() -> Model3dGenerationHandle {
        // As the poller rebuilds it from the row: only the job id matters.
        Model3dGenerationHandle { provider_job_id: "mesh-1".into(), provider: "runway".into(), model: "runway/trellis_2".into(), stage_context: None }
    }

    async fn mount_task(server: &MockServer, task: Value) {
        Mock::given(method("GET"))
            .and(path("/v1/tasks/mesh-1"))
            .and(header("authorization", "Bearer rw_pooled"))
            .and(header("x-runway-version", "2024-11-06"))
            .respond_with(ResponseTemplate::new(200).set_body_json(task))
            .mount(server)
            .await;
    }

    fn finished(server: &MockServer, at: &str) -> Value {
        json!({ "id": "mesh-1", "status": "SUCCEEDED", "output": [format!("{}{at}?_jwt=1", server.uri())] })
    }

    #[tokio::test]
    async fn every_task_status_is_mapped() {
        for (task, status, progress, error) in [
            (json!({ "status": "PENDING" }), GenerationStatus::Pending, 0, None),
            (json!({ "status": "RUNNING", "progress": 0.42 }), GenerationStatus::Processing, 42, None),
            (json!({ "status": "THROTTLED" }), GenerationStatus::Processing, 50, None),
            (json!({ "status": "FAILED", "failure": "The image has no object", "failureCode": "ASSET.INVALID" }), GenerationStatus::Failed, 100, Some("The image has no object")),
            (json!({ "status": "CANCELLED" }), GenerationStatus::Failed, 100, Some("cancelled")),
            (json!({ "status": "SUCCEEDED", "output": [] }), GenerationStatus::Failed, 100, Some("no output")),
        ] {
            let server = MockServer::start().await;
            mount_task(&server, task.clone()).await;
            let r = provider(&server).poll_status(&handle()).await.unwrap();
            assert_eq!((r.status, r.progress), (status, progress), "{task}");
            assert_eq!(r.error.is_some(), error.is_some(), "{task}: {:?}", r.error);
            assert!(error.is_none_or(|e| r.error.as_deref().is_some_and(|got| got.contains(e))), "{task}: {:?}", r.error);
        }
    }

    /// The finished GLB is downloaded in the poll that sees it, without the
    /// key, and names the URL it came from.
    #[tokio::test]
    async fn a_finished_mesh_is_downloaded_without_the_key() {
        let server = MockServer::start().await;
        let glb = crate::providers::model3d::glb::generate_cube_glb("a knight");
        Mock::given(method("GET"))
            .and(path("/cdn/mesh.glb"))
            .respond_with(ResponseTemplate::new(200).insert_header("content-type", "application/octet-stream").set_body_bytes(glb.clone()))
            .mount(&server)
            .await;
        mount_task(&server, finished(&server, "/cdn/mesh.glb")).await;
        let r = provider(&server).poll_status(&handle()).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        let [file] = r.files.as_slice() else { panic!("{} files", r.files.len()) };
        assert_eq!((file.kind, file.format.as_str(), file.content_type.as_str()), (Model3dAssetKind::Mesh, "glb", "model/gltf-binary"));
        assert_eq!(file.bytes, glb);
        assert_eq!(file.source_url.as_deref(), Some(format!("{}/cdn/mesh.glb?_jwt=1", server.uri()).as_str()));
        let requests = server.received_requests().await.unwrap();
        let download = requests.iter().find(|q| q.url.path() == "/cdn/mesh.glb").unwrap();
        assert!(!download.headers.contains_key("authorization") && !download.headers.contains_key("x-runway-version"));
    }

    /// A link that is gone fails the job (the vendor's result cannot be
    /// retrieved); a host having a bad moment is asked again.
    #[tokio::test]
    async fn a_dead_link_fails_the_job_and_a_busy_host_is_asked_again() {
        for (status, gone) in [(404, true), (503, false)] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).and(path("/cdn/mesh.glb")).respond_with(ResponseTemplate::new(status)).mount(&server).await;
            mount_task(&server, finished(&server, "/cdn/mesh.glb")).await;
            match provider(&server).poll_status(&handle()).await {
                Ok(r) => assert!(gone && r.status == GenerationStatus::Failed, "{status}: {:?} {:?}", r.status, r.error),
                Err(e) => assert!(!gone && e.is_retryable(), "{status}: {e:?}"),
            }
        }
    }

    /// A delivery gate with one answer.
    struct Answers(Fetch);

    #[async_trait]
    impl crate::providers::FetchGate for Answers {
        async fn ask(&self) -> Fetch {
            self.0
        }
    }

    /// An observer that does not deliver the job downloads nothing.
    #[tokio::test]
    async fn a_gate_that_says_stand_aside_downloads_nothing() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/cdn/mesh.glb")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec())).mount(&server).await;
        mount_task(&server, finished(&server, "/cdn/mesh.glb")).await;
        let r = provider(&server).poll_status_gated(&handle(), &Answers(Fetch::StandAside)).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Processing);
        assert!(r.files.is_empty() && r.error.is_none() && r.progress < 100, "{:?} {}", r.error, r.progress);
        assert!(server.received_requests().await.unwrap().iter().all(|q| q.url.path() != "/cdn/mesh.glb"));
    }

    /// A job that keeps nothing hands out Runway's own link: checked with a
    /// one-byte GET, never downloaded. An observer that waited long for the
    /// delivery reads the task again and uses the fresh link.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_a_fresh_link_and_downloads_nothing() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/cdn/old.glb")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/cdn/new.glb"))
            .and(header("range", "bytes=0-0"))
            .respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 0-0/2048").set_body_bytes(b"g".to_vec()))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/tasks/mesh-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(finished(&server, "/cdn/old.glb")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        mount_task(&server, finished(&server, "/cdn/new.glb")).await;
        let gate = Answers(Fetch::LinksOnly { waited: Duration::from_secs(11) });
        let r = provider(&server).poll_status_gated(&handle(), &gate).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!((r.files[0].bytes.len(), r.files[0].size_bytes), (0, Some(2048)));
        assert_eq!(r.files[0].source_url.as_deref(), Some(format!("{}/cdn/new.glb?_jwt=1", server.uri()).as_str()));
        assert!(server.received_requests().await.unwrap().iter().all(|q| q.url.path() != "/cdn/old.glb"), "the stale link was not tried");
    }

    /// A running task is cancelled; the same DELETE would delete a finished
    /// one, so that is left alone.
    /// @see <https://docs.dev.runwayml.com/openapi.json> (DELETE /v1/tasks/{id}, 2026-12-23)
    #[tokio::test]
    async fn cancel_stops_a_running_task_and_leaves_a_finished_one() {
        for (status, deletes, want) in [("RUNNING", 1, CancelOutcome::Requested), ("SUCCEEDED", 0, CancelOutcome::AlreadyFinished)] {
            let server = MockServer::start().await;
            mount_task(&server, json!({ "id": "mesh-1", "status": status })).await;
            Mock::given(method("DELETE"))
                .and(path("/v1/tasks/mesh-1"))
                .and(header("authorization", "Bearer rw_pooled"))
                .and(header("x-runway-version", "2024-11-06"))
                .respond_with(ResponseTemplate::new(204))
                .expect(deletes)
                .mount(&server)
                .await;
            assert_eq!(provider(&server).cancel(&handle()).await.unwrap(), want, "{status}");
        }
    }
}
