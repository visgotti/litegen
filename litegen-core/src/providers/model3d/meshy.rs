//! Meshy 3D on Meshy's API v2: text, images or views to a mesh, retexturing
//! (PixelGenie 3D doc §3F), rigging and animation (§3B, §3C).
//!
//! ```text
//! POST {base}/v2/{text,image,multi-image}-to-3d  {ai_model, texture_model, …} → the task, with its id
//! POST {base}/v2/retexture     {model_url | input_task_id, texture_model, …}
//! POST {base}/v2/rigging       {model_url | input_task_id, animation_type, skeleton_template, height_meters}
//! POST {base}/v2/animations    {rig_task_id, action_ids, post_process}
//! GET  {base}/v2/tasks/{id}    status, progress, task_error, output (its files' links)
//! ```
//!
//! `{base}` is `https://api.meshy.ai/openapi`. API v1, which litegen called
//! until 2026-12-23, stops working on 2027-03-15; a job it submitted there is
//! read here too: `GET /v2/tasks/{id}` answers for a v1 task, in v2's shape.
//!
//! # References (read 2026-12-23)
//!
//! - Base and auth — "API Base URL: `https://api.meshy.ai/openapi/`";
//!   "Authorization: Bearer msy_YOUR_API_KEY": <https://docs.meshy.ai/llms.txt>
//! - The end of v1 — Verbatim: "API v1: every v1 endpoint that has a v2
//!   version. API v1 gets no new features after January 15, 2027.", retired
//!   "March 15, 2027": <https://docs.meshy.ai/api/deprecations>
//! - The task object, `PENDING` | `IN_PROGRESS` | `SUCCEEDED` | `FAILED` |
//!   `CANCELED`, and `task_error` {type, code, message, doc_url}:
//!   <https://docs.meshy.ai/api/v2/tasks>
//! - Verbatim: "Don't resend a create request automatically after a timeout,
//!   dropped connection or `5xx`." (Meshy has no idempotency key):
//!   <https://docs.meshy.ai/llms.txt>
//! - Every request body: <https://docs.meshy.ai/api/v2/openapi.json>
//!   (TextTo3DRequest, ImageTo3DRequest, MultiImageTo3DRequest,
//!   RetextureRequest, RiggingRequest, AnimationRequest)
//! - Rigging — `skeleton_template` "default: `mixamo`" since v2 (v1's was
//!   `meshyrig`, whose joints `joint_naming` reads), and Verbatim: "A
//!   quadruped rig takes no `skeleton_template`":
//!   <https://docs.meshy.ai/api/v2/rigging>
//! - Animation — "up to 10 library animations to join into one file, with no
//!   repeats", and `post_process`'s `change_fps`, "an FBX file at another
//!   frame rate" (24, 25, 30 or 60), returned as
//!   `processed_animation_fps_fbx_url`: <https://docs.meshy.ai/api/v2/animation>
//! - Request errors are `{type, code, message, doc_url, param}`:
//!   <https://docs.meshy.ai/api/v2/errors>
//! - Price — credits only: <https://docs.meshy.ai/api/pricing>

use async_trait::async_trait;
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use super::download::AssetError;
use crate::capabilities::ModelSchema;
use crate::providers::key_check::Question;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, KeyCheck, Model3dExtras, Model3dFile,
    Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, Preflight, ProviderError,
    ProviderInstanceConfig, SourceDelivery,
};
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::types::*;

/// Meshy's free question about a key: the credit balance ("Calling this
/// endpoint is free."). A key limited to some permissions may lack this one.
/// @see <https://docs.meshy.ai/api/v2/balance.md> (2026-12-23) — `GET /openapi/v2/balance`
/// @see <https://docs.meshy.ai/api/v2/errors.md> (2026-12-23) — "`api_key_invalid` | `authentication_error` | 401", which a
///   made-up key got (2026-12-23); "`scope_not_granted` | `permission_denied` | 403"; "`account:balance:read` | Read the credit
///   balance."
pub(crate) const KEY_QUESTION: Question = Question::get("Meshy", "/v2/balance", |a| {
    if a.body["code"] == "scope_not_granted" {
        return Some(a.not_permitted("read the balance (account:balance:read)"));
    }
    a.body["balance"].as_f64().is_some_and(|credits| credits <= 0.0).then(|| a.no_credit())
});

/// Meshy's API. `api_base` overrides it.
const DEFAULT_API_BASE: &str = "https://api.meshy.ai/openapi";

/// Largest result pulled down: litegen's mesh reader refuses more anyway.
const MAX_ASSET_BYTES: u64 = crate::mesh::MAX_INPUT_BYTES as u64;

/// The frame rates `change_fps` makes.
const CHANGE_FPS_RATES: [u32; 4] = [24, 25, 30, 60];

/// The litegen models served here. A test ties it to `models/meshy.yaml`.
pub const MODELS: &[&str] = &[
    "meshy/rig",
    "meshy/animate",
    "meshy/meshy-7.5",
    "meshy/meshy-7.1",
    "meshy/meshy-6-lite",
    "meshy/meshy-t3-preview",
    "meshy/meshy-t2.5",
    "meshy/meshy-t2",
    "meshy/meshy-7-retexture",
    "meshy/meshy-n1-retexture",
    "meshy/meshy-6-lite-retexture",
];

/// A geometry model: `ai_model`, and what it takes that the others don't.
struct Generator {
    ai_model: &'static str,
    /// A standard model, whose mesh keeps its own face count unless it is
    /// remeshed. Left alone it can be larger than litegen reads ("A `4k` mesh
    /// can reach about 10 million faces and 490 MB"), so it always is. The
    /// Smart Topology models make their mesh at the count they are given.
    remesh: bool,
    /// Whether it takes several images: "One to four images of the same
    /// object".
    multi_image: bool,
}

/// The geometry model behind a litegen id.
/// @see <https://docs.meshy.ai/api/v2/models> (2026-12-23)
fn generator(id: &str) -> Option<Generator> {
    let (ai_model, remesh, multi_image) = match id {
        "meshy/meshy-7.5" => ("meshy-7.5", true, true),
        "meshy/meshy-7.1" => ("meshy-7.1", true, true),
        "meshy/meshy-6-lite" => ("meshy-6-lite", true, true),
        "meshy/meshy-t3-preview" => ("meshy-t3-preview", false, false),
        "meshy/meshy-t2.5" => ("meshy-t2.5", false, false),
        "meshy/meshy-t2" => ("meshy-t2", false, false),
        _ => return None,
    };
    Some(Generator { ai_model, remesh, multi_image })
}

/// The model that textures a generated mesh, which a textured request must
/// name: the one that "makes PBR maps and textures up to 8K".
const TEXTURE_MODEL: &str = "meshy-7";

/// The texture model behind a retexture row's id.
fn texturer(id: &str) -> Option<&'static str> {
    Some(match id {
        "meshy/meshy-7-retexture" => "meshy-7",
        "meshy/meshy-n1-retexture" => "meshy-n1",
        "meshy/meshy-6-lite-retexture" => "meshy-6-lite",
        _ => return None,
    })
}

/// The views of a multi-image request in the order they are sent: "Put the
/// front view first." The rest carry no label, so theirs is by yaw.
const VIEWS: [&str; 10] = ["front", "front-left", "left", "back-left", "back", "back-right", "right", "front-right", "top", "bottom"];

/// The fields this adapter fills itself, which an `extra` never replaces: one
/// that renamed the model or asked for a second one would be billed at a
/// price litegen did not quote.
const RESERVED: &[&str] = &[
    "ai_model", "model_type", "texture_model", "mode", "preview_task_id", "input_task_id", "model_url", "prompt", "image_url", "image_urls",
    "texture_prompt", "texture_image_url", "texture_image_urls", "multiview_image_urls", "should_texture", "enable_pbr", "texture_resolution",
    "should_remesh", "topology", "target_polycount", "decimation_mode", "target_formats", "uv_mode", "add_low_poly",
];

/// Meshy's word for a texture size: `2k`, `4k` or `8k`.
fn texture_size(pixels: u32) -> String {
    format!("{}k", pixels / 1024)
}

/// Each reference image by role, as Meshy takes one: "a public http(s) URL or
/// a data URI". The rows declare `provider_format: url`.
fn image_urls<'a>(model: &ModelSchema, materialized: &'a MaterializedRequest) -> Result<Vec<(&'a str, String)>, ProviderError> {
    materialized
        .refs
        .iter()
        .map(|r| match &r.form {
            MaterializedRefForm::Url(u) => Ok((r.role.as_str(), u.clone())),
            MaterializedRefForm::Base64(b64) => Ok((r.role.as_str(), crate::proxy::materializer::base64_data_uri(b64, None))),
            MaterializedRefForm::MultipartField { .. } => {
                Err(ProviderError::InvalidRequest(format!("'{}' takes its images as URLs; its catalog entry must not declare multipart", model.id)))
            }
        })
        .collect()
}

/// Whether Meshy refused a request because of the task it was chained to:
/// one whose files are gone ("Meshy removed the referenced task's files after
/// the retention period"), or that made nothing this endpoint takes. Nothing
/// was created, so the source's own file can go instead.
/// @see <https://docs.meshy.ai/api/v2/errors> (`input_task_expired`, `input_task_unsupported`, `input_task_not_found`)
fn refuses_the_task(e: &ProviderError) -> bool {
    matches!(e, ProviderError::RequestFailed { status_code: Some(400..=499), provider_error: Some(body), .. }
        if body["code"].as_str().is_some_and(|c| c.starts_with("input_task_")))
}

fn poll(status: GenerationStatus, progress: u8, error: Option<String>, files: Vec<Model3dFile>, meta: HashMap<String, Value>) -> Model3dGenerationPollResult {
    Model3dGenerationPollResult { status, progress, files, error, metadata: meta, stage_context: None, next_stage: None }
}

pub struct MeshyModel3dProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
    /// Result downloads, following no redirects past the public-address check.
    asset_client: Client,
    /// Only the tests, whose mock vendor runs on loopback, turn it off.
    public_assets_only: bool,
}

impl Default for MeshyModel3dProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MeshyModel3dProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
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
            .ok_or_else(|| ProviderError::NotConfigured("meshy".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, ProviderError> {
        let builder = self.client.request(method, format!("{}/{path}", self.api_base()));
        let builder = crate::providers::auth::apply(&self.auth, &self.creds()?, builder)?;
        Ok(crate::providers::inject_trace_headers(builder))
    }

    /// Send a call and read its JSON. A create is never re-sent once it may
    /// have reached Meshy — not even after a 5xx, which Meshy says not to
    /// resend — so only a connection that never opened, or a 429, is
    /// retryable for one.
    async fn call(&self, req: RequestBuilder, what: &str, creates: bool) -> Result<Value, ProviderError> {
        let resp = req.send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("meshy {what} failed: {e}"),
            status_code: None,
            provider_error: None,
            retryable: e.is_connect() || !creates,
        })?;
        let status = resp.status();
        let retry_after = crate::providers::retry_after_ms(resp.headers());
        let text = resp.text().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("meshy {what} reply could not be read: {e}"),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: !creates,
        })?;
        let json: Option<Value> = serde_json::from_str(&text).ok();
        if !status.is_success() {
            let transient = status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT || status == StatusCode::TOO_MANY_REQUESTS;
            let retryable = if creates { status == StatusCode::TOO_MANY_REQUESTS } else { transient };
            let message = match json.as_ref().and_then(described) {
                Some(m) => m,
                None => text.chars().take(200).collect(),
            };
            if let Some(e) = crate::providers::rate_limited("meshy", status, retry_after, &message, json.as_ref()) {
                return Err(e);
            }
            return Err(ProviderError::RequestFailed {
                message: format!("meshy {what} returned HTTP {}: {message}", status.as_u16()),
                status_code: Some(status.as_u16()),
                provider_error: json,
                retryable,
            });
        }
        json.ok_or_else(|| ProviderError::RequestFailed {
            message: format!("meshy {what} answered {} with a body that is not JSON", status.as_u16()),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: !creates,
        })
    }

    /// A create's task id: v2 answers with the task itself.
    fn task_id(created: &Value, what: &str) -> Result<String, ProviderError> {
        created["id"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| ProviderError::RequestFailed {
                message: format!("meshy {what} answered without a task id"),
                status_code: None,
                provider_error: Some(created.clone()),
                retryable: false,
            })
    }

    /// The containers a rig or an animation downloads: glb, plus Meshy's own
    /// fbx when one was promised and the request asks the vendor for it.
    fn want(extras: &Model3dExtras) -> Vec<&'static str> {
        Self::want_of(&["fbx"], extras)
    }

    /// glb, plus each of `own` that was promised and that the request asks
    /// the vendor for (`asks_vendor_for`: not under `format_source: glb`,
    /// which makes them from the glb).
    fn want_of(own: &[&'static str], extras: &Model3dExtras) -> Vec<&'static str> {
        let promised = |format: &str| extras.output_formats.iter().any(|f| f.eq_ignore_ascii_case(format));
        let mut want = vec!["glb"];
        want.extend(own.iter().filter(|f| promised(f) && crate::proxy::model3d_convert::asks_vendor_for(f, extras.format_source)));
        want
    }

    fn handle(model: &ModelSchema, task: String, ctx: Value) -> Model3dGenerationHandle {
        Model3dGenerationHandle { provider_job_id: task, provider: "meshy".to_string(), model: model.id.clone(), stage_context: Some(ctx) }
    }

    /// `POST /v2/{endpoint}` with the source in `body`: by Meshy's own task id
    /// when it made it, else inline as a glb `data:` URI, which also goes
    /// when Meshy no longer has the task.
    async fn create_from(&self, endpoint: &str, source: &crate::providers::SourceInput, mut body: serde_json::Map<String, Value>) -> Result<Value, ProviderError> {
        use base64::Engine;
        if let Some(id) = &source.vendor_task_id {
            body.insert("input_task_id".into(), json!(id));
            match self.call(self.request(Method::POST, &format!("v2/{endpoint}"))?.json(&body), endpoint, true).await {
                Ok(created) => {
                    source.record(SourceDelivery::VendorTask);
                    return Ok(created);
                }
                Err(e) if refuses_the_task(&e) => {
                    tracing::info!(task = %id, error = %e, "meshy no longer has the source's task; sending the file");
                    body.remove("input_task_id");
                }
                Err(e) => return Err(e),
            }
        }
        if !source.format.eq_ignore_ascii_case("glb") {
            return Err(ProviderError::InvalidRequest(format!("Meshy takes a glb inline; the source is {}", source.format)));
        }
        let uri = format!("data:model/gltf-binary;base64,{}", base64::engine::general_purpose::STANDARD.encode(&source.bytes));
        body.insert("model_url".into(), json!(uri));
        let created = self.call(self.request(Method::POST, &format!("v2/{endpoint}"))?.json(&body), endpoint, true).await?;
        source.record(SourceDelivery::DataUri);
        Ok(created)
    }

    /// `POST /v2/rigging`.
    async fn submit_rig(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Model3dGenerationHandle, ProviderError> {
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        let mut body = serde_json::Map::new();
        match extras.skeleton.as_deref().unwrap_or("humanoid") {
            "humanoid" => {
                body.insert("animation_type".into(), json!("biped"));
                // v2 rigs on `mixamo` unless told otherwise; `joint_naming`
                // reads the names of Meshy's own skeleton.
                body.insert("skeleton_template".into(), json!("meshyrig"));
                // "Without it, or with `0`, the model keeps its own size":
                // the row's 1.7 m, as v1 had it.
                if let Some(h) = super::float_or_default(model, "height_m", extras.height_m) {
                    body.insert("height_meters".into(), json!(h));
                }
            }
            "quadruped" => {
                body.insert("animation_type".into(), json!("quadruped"));
                if let Some(h) = extras.height_m {
                    body.insert("height_meters".into(), json!(h));
                }
            }
            other => return Err(ProviderError::InvalidRequest(format!("Meshy rigs bipeds and quadrupeds, not '{other}'"))),
        }
        let created = self.create_from("rigging", source, body).await?;
        let task = Self::task_id(&created, "rigging")?;
        let ctx = json!({ "task_id": task, "kind": "rigging", "want": Self::want(extras), "fps_fbx": false });
        Ok(Self::handle(model, task, ctx))
    }

    /// `POST /v2/{text,image,multi-image}-to-3d`: a mesh and its texture in one
    /// task. A lone front view is one image.
    async fn submit_model(
        &self,
        model: &ModelSchema,
        generator: Generator,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(why));
        let refs = image_urls(model, materialized)?;
        let views: Vec<(&str, &str)> = refs.iter().filter_map(|(role, u)| Some((role.strip_prefix("view-")?, u.as_str()))).collect();
        let textured = super::bool_or_default(model, "texture", extras.texture) != Some(false);
        let mut body = serde_json::Map::new();
        body.insert("ai_model".into(), json!(crate::providers::wire_model(self.config.as_ref(), &model.id, generator.ai_model)));

        let prompt = Some(base.prompt.as_str()).filter(|p| !p.trim().is_empty());
        let endpoint = match refs.as_slice() {
            [] => {
                let Some(prompt) = prompt else {
                    return refuse("text-to-3D needs a prompt; send one, or a reference image".into());
                };
                body.insert("prompt".into(), json!(prompt));
                "text-to-3d"
            }
            [(role, url)] if *role == "view-front" || views.is_empty() => {
                body.insert("image_url".into(), json!(url));
                "image-to-3d"
            }
            all => {
                if views.len() != all.len() {
                    return refuse("send an init image (image-to-3D) or view-* images (multiview-to-3D), not both".into());
                }
                if !generator.multi_image {
                    return refuse(format!("'{}' takes no views; send one init image", model.id));
                }
                if !views.iter().any(|(v, _)| *v == "front") {
                    return refuse("multiview-to-3D needs a view-front image".into());
                }
                let urls: Vec<&str> = VIEWS.iter().filter_map(|v| views.iter().find(|(name, _)| name == v).map(|(_, u)| *u)).collect();
                body.insert("image_urls".into(), json!(urls));
                "multi-image-to-3d"
            }
        };
        // Beside an image a prompt guides the texture, so it needs one.
        if let Some(prompt) = prompt.filter(|_| !refs.is_empty()) {
            if textured {
                body.insert("texture_prompt".into(), json!(prompt));
            } else if base.strict {
                return refuse(format!("'{}' reads a prompt beside an image as guidance for the texture, and this mesh has none; leave the prompt out", model.id));
            } else {
                tracing::warn!(model = %model.id, "meshy: dropping a texture prompt for an untextured mesh");
            }
        }

        body.insert("should_texture".into(), json!(textured));
        if textured {
            body.insert("texture_model".into(), json!(TEXTURE_MODEL));
            if let Some(pbr) = super::bool_or_default(model, "pbr", extras.pbr) {
                body.insert("enable_pbr".into(), json!(pbr));
            }
            if let Some(pixels) = super::int_or_default(model, "texture_resolution", extras.texture_resolution) {
                body.insert("texture_resolution".into(), json!(texture_size(pixels)));
            }
        }
        if generator.remesh {
            body.insert("should_remesh".into(), json!(true));
        }
        if let Some(topology) = extras.topology.as_deref().or(model.string_default("topology")) {
            body.insert("topology".into(), json!(topology));
        }
        if let Some(faces) = super::int_or_default(model, "target_polycount", extras.target_polycount) {
            body.insert("target_polycount".into(), json!(faces));
        }
        let want = Self::want_of(&["fbx", "usdz"], extras);
        body.insert("target_formats".into(), json!(want));
        Self::add_extras(&mut body, model, extras);

        let created = self.call(self.request(Method::POST, &format!("v2/{endpoint}"))?.json(&body), endpoint, true).await?;
        let task = Self::task_id(&created, endpoint)?;
        let ctx = json!({ "task_id": task, "kind": "model", "want": want });
        Ok(Self::handle(model, task, ctx))
    }

    /// `POST /v2/retexture`: the source painted from a prompt, or from `style`
    /// images instead.
    async fn submit_retexture(
        &self,
        model: &ModelSchema,
        texture_model: &'static str,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(why));
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        let refs = image_urls(model, materialized)?;
        let styles: Vec<&str> = refs.iter().filter(|(role, _)| *role == "style").map(|(_, u)| u.as_str()).collect();
        let prompt = Some(base.prompt.as_str()).filter(|p| !p.trim().is_empty());
        let mut body = serde_json::Map::new();
        body.insert("texture_model".into(), json!(crate::providers::wire_model(self.config.as_ref(), &model.id, texture_model)));
        match (styles.as_slice(), prompt) {
            ([], None) => return refuse(format!("'{}' paints from a prompt or a style image; send one", model.id)),
            ([], Some(prompt)) => {
                body.insert("texture_prompt".into(), json!(prompt));
            }
            (_, Some(_)) if base.strict => {
                return refuse(format!("'{}' paints from a prompt or a style image, not both; send one", model.id));
            }
            (images, dropped) => {
                if dropped.is_some() {
                    tracing::warn!(model = %model.id, "meshy: dropping the prompt sent beside a style image");
                }
                match images {
                    [one] => body.insert("texture_image_url".into(), json!(one)),
                    several => body.insert("multiview_image_urls".into(), json!(several)),
                };
            }
        }
        // `meshy-n1` makes a base colour at 2K and refuses to be asked for
        // more, so its row declares neither.
        if let Some(pbr) = super::bool_or_default(model, "pbr", extras.pbr) {
            body.insert("enable_pbr".into(), json!(pbr));
        }
        if let Some(pixels) = super::int_or_default(model, "texture_resolution", extras.texture_resolution) {
            body.insert("texture_resolution".into(), json!(texture_size(pixels)));
        }
        let uv_mode = match extras.keep_uvs {
            Some(true) => "preserve",
            Some(false) => "regenerate",
            None => "auto",
        };
        body.insert("uv_mode".into(), json!(uv_mode));
        let want = Self::want_of(&["fbx", "usdz"], extras);
        body.insert("target_formats".into(), json!(want));
        Self::add_extras(&mut body, model, extras);

        let created = self.create_from("retexture", source, body).await?;
        let task = Self::task_id(&created, "retexture")?;
        let ctx = json!({ "task_id": task, "kind": "model", "want": want });
        Ok(Self::handle(model, task, ctx))
    }

    /// The request's `extra`, less anything this adapter fills itself.
    fn add_extras(body: &mut serde_json::Map<String, Value>, model: &ModelSchema, extras: &Model3dExtras) {
        for (key, value) in crate::providers::extra_fields(extras.extra.as_ref(), |_| false) {
            if RESERVED.contains(&key.as_str()) {
                tracing::warn!(model = %model.id, field = %key, "meshy: ignoring an extra field that would override a canonical param");
            } else {
                body.insert(key.clone(), value.clone());
            }
        }
    }

    /// `POST /v2/animations` on the Meshy rig the source is.
    async fn submit_animation(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Model3dGenerationHandle, ProviderError> {
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        let rig = source.vendor_task_id.clone().ok_or_else(|| {
            ProviderError::InvalidRequest("Meshy animates only a rig it made on this account; rig with meshy/rig first".into())
        })?;
        let mut ids: Vec<i64> = Vec::new();
        for c in &extras.animations {
            let preset = c.preset.as_deref().ok_or_else(|| ProviderError::InvalidRequest(format!("clip '{}': Meshy animates library actions only", c.name)))?;
            let id: i64 = preset
                .parse()
                .map_err(|_| ProviderError::InvalidRequest(format!("clip '{}': '{preset}' is not a Meshy action id", c.name)))?;
            if ids.contains(&id) {
                return Err(ProviderError::InvalidRequest(format!(
                    "Meshy takes each action once per request; action {id} is asked twice"
                )));
            }
            ids.push(id);
        }
        if !(1..=10).contains(&ids.len()) {
            return Err(ProviderError::InvalidRequest(format!("Meshy applies 1 to 10 actions per request; {} asked", ids.len())));
        }
        let mut body = json!({ "rig_task_id": rig, "action_ids": ids });
        // Meshy's own rate change makes only an fbx; litegen keys the glb.
        let fps_fbx = extras.fps.is_some_and(|f| CHANGE_FPS_RATES.contains(&f));
        if let Some(fps) = extras.fps.filter(|_| fps_fbx) {
            body["post_process"] = json!({ "operation_type": "change_fps", "fps": fps });
        }
        let created = self.call(self.request(Method::POST, "v2/animations")?.json(&body), "animations", true).await?;
        let task = Self::task_id(&created, "animations")?;
        source.record(SourceDelivery::VendorTask);
        let ctx = json!({ "task_id": task, "kind": "animations", "want": Self::want(extras), "fps_fbx": fps_fbx });
        Ok(Self::handle(model, task, ctx))
    }

    /// Download a result file, or for a job that keeps nothing (`links_only`)
    /// only check its link, under the same rules.
    async fn fetch_or_check(&self, url: &str, links_only: bool) -> Result<super::download::Fetched, AssetError> {
        super::download::fetch_or_check(&self.asset_client, url, MAX_ASSET_BYTES, self.public_assets_only, "meshy", links_only).await
    }
}

/// What an error says: Meshy's `message`, with the `code` its documentation
/// lists it under.
fn described(error: &Value) -> Option<String> {
    let message = error["message"].as_str().filter(|m| !m.is_empty())?;
    Some(match error["code"].as_str().filter(|c| !c.is_empty()) {
        Some(code) => format!("{message} ({code})"),
        None => message.to_string(),
    })
}

/// The container a result URL names, from its path's extension.
fn format_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    match path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase()) {
        Some(e) if !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()) => e,
        _ => DEFAULT_MODEL3D_FORMAT.to_string(),
    }
}

#[async_trait]
impl Model3dProvider for MeshyModel3dProvider {
    fn name(&self) -> &str {
        "meshy"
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

    /// Meshy animates only a rig it made: a source without its rig task id is
    /// refused before anything is billed. Meshy has no free check to run.
    async fn preflight(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Preflight, ProviderError> {
        if model.id == "meshy/animate" && extras.source.as_ref().is_some_and(|s| s.vendor_task_id.is_none()) {
            return Ok(Preflight::Refuse {
                code: "source_not_chainable",
                message: "Meshy animates only a rig it made on this Meshy account: send a meshy/rig generation's id".into(),
            });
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
        match model.id.as_str() {
            "meshy/rig" => return self.submit_rig(model, extras).await,
            "meshy/animate" => return self.submit_animation(model, extras).await,
            _ => {}
        }
        if let Some(generator) = generator(&model.id) {
            return self.submit_model(model, generator, base, extras, materialized).await;
        }
        if let Some(texture_model) = texturer(&model.id) {
            return self.submit_retexture(model, texture_model, base, extras, materialized).await;
        }
        Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "meshy".into() })
    }

    /// `GET /v2/tasks/{id}`; on `SUCCEEDED`, download the files the job wants
    /// in the same call (Meshy keeps them at most 3 days, behind signed URLs).
    async fn poll_status(&self, handle: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
        self.poll_status_gated(handle, &crate::providers::AlwaysFetch).await
    }

    /// On success, `gate` decides whether this observer downloads the
    /// result, or for a job that keeps nothing only checks its links; after
    /// a long wait for it, the task is read again for links that have not
    /// expired.
    async fn poll_status_gated(
        &self,
        handle: &Model3dGenerationHandle,
        gate: &dyn crate::providers::FetchGate,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        let ctx = handle.stage_context.clone().unwrap_or(Value::Null);
        let task = ctx["task_id"].as_str().filter(|t| !t.is_empty()).unwrap_or(&handle.provider_job_id).to_string();
        let kind = match ctx["kind"].as_str() {
            Some(k @ ("rigging" | "animations" | "model")) => k.to_string(),
            _ if handle.model == "meshy/animate" => "animations".to_string(),
            _ if handle.model == "meshy/rig" => "rigging".to_string(),
            _ => "model".to_string(),
        };
        let t = self.call(self.request(Method::GET, &format!("v2/tasks/{task}"))?, "poll", false).await?;
        let meta: HashMap<String, Value> = HashMap::from([("provider".to_string(), json!("meshy")), ("task_id".to_string(), json!(task))]);
        let progress = t["progress"].as_u64().map(|p| p.min(100) as u8);
        let reason = || described(&t["task_error"]).unwrap_or_else(|| "no reason given".to_string());
        match t["status"].as_str().unwrap_or("") {
            "PENDING" => Ok(poll(GenerationStatus::Pending, progress.unwrap_or(0), None, Vec::new(), meta)),
            "SUCCEEDED" => {
                let want: Vec<String> = ctx["want"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_else(|| vec!["glb".to_string()]);
                // The files to download: (format, link), or why the job failed.
                let wanted = |t: &Value| -> Result<Vec<(&'static str, String)>, String> {
                    let r = &t["output"];
                    let urls: Vec<(&'static str, Option<&str>)> = match kind.as_str() {
                        "rigging" => vec![("glb", r["rigged_character_glb_url"].as_str()), ("fbx", r["rigged_character_fbx_url"].as_str())],
                        "animations" => {
                            let fbx = if ctx["fps_fbx"].as_bool() == Some(true) {
                                r["processed_animation_fps_fbx_url"].as_str().or(r["animation_fbx_url"].as_str())
                            } else {
                                r["animation_fbx_url"].as_str()
                            };
                            vec![("glb", r["animation_glb_url"].as_str()), ("fbx", fbx)]
                        }
                        _ => ["glb", "fbx", "usdz"].map(|f| (f, r["model_urls"][f].as_str())).to_vec(),
                    };
                    let mut list = Vec::new();
                    for (format, url) in urls {
                        if !want.iter().any(|w| w == format) {
                            continue;
                        }
                        match url.filter(|u| !u.is_empty()) {
                            Some(url) => list.push((format, url.to_string())),
                            None if format == "glb" => return Err(format!("meshy {kind} finished without a glb")),
                            None => {}
                        }
                    }
                    Ok(list)
                };
                let mut urls = match wanted(&t) {
                    Ok(list) => list,
                    Err(why) => return Ok(poll(GenerationStatus::Failed, 100, Some(why), Vec::new(), meta)),
                };
                let mut preview = t["output"]["thumbnail_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string);
                // Keeping nothing, the links are handed out: each is checked,
                // no file is downloaded.
                let mut links_only = false;
                if !urls.is_empty() {
                    let answer = gate.ask().await;
                    links_only = matches!(answer, crate::providers::Fetch::LinksOnly { .. });
                    match answer {
                        crate::providers::Fetch::StandAside => {
                            let mut aside = poll(GenerationStatus::Completed, 100, None, Vec::new(), meta);
                            crate::proxy::model3d_deliver::stand_aside(&mut aside);
                            return Ok(aside);
                        }
                        crate::providers::Fetch::Go { waited } | crate::providers::Fetch::LinksOnly { waited }
                            if waited >= crate::providers::REFRESH_LINKS_AFTER =>
                        {
                            let again = self.call(self.request(Method::GET, &format!("v2/tasks/{task}"))?, "poll", false).await?;
                            if again["status"].as_str() == Some("SUCCEEDED") {
                                if let Ok(fresh) = wanted(&again) {
                                    urls = fresh;
                                    preview = again["output"]["thumbnail_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string);
                                }
                            }
                        }
                        crate::providers::Fetch::Go { .. } | crate::providers::Fetch::LinksOnly { .. } => {}
                    }
                }
                let mut files = Vec::new();
                for (format, url) in &urls {
                    let (format, url) = (*format, url.as_str());
                    let primary = format == "glb";
                    match self.fetch_or_check(url, links_only).await {
                        Ok(got) => files.push(Model3dFile {
                            kind: Model3dAssetKind::Mesh,
                            format: if format_of(url) == format { format.to_string() } else { format_of(url) },
                            content_type: crate::store::model3d_content_type(format, &got.content_type).to_string(),
                            bytes: got.bytes,
                            polycount: None,
                            width: None,
                            height: None,
                            manifest: None,
                            source_url: Some(url.to_string()),
                            size_bytes: got.size_bytes,
                        }),
                        Err(AssetError::Transient(e)) => return Err(e),
                        Err(AssetError::Gone(why)) if primary => {
                            return Ok(poll(GenerationStatus::Failed, 100, Some(format!("meshy {kind} glb could not be downloaded: {why}")), Vec::new(), meta))
                        }
                        // Keeping nothing, litegen derives nothing: the fbx the
                        // caller asked for can only be Meshy's own.
                        Err(AssetError::Gone(why)) if links_only => {
                            let error = format!(
                                "meshy {kind} {format} could not be downloaded: {why}; this generation keeps nothing (keep_outputs: false), so litegen can't make it from the glb"
                            );
                            return Ok(poll(GenerationStatus::Failed, 100, Some(error), Vec::new(), meta));
                        }
                        Err(AssetError::Gone(why)) => tracing::warn!(reason = %why, format, "meshy's own container would not download; litegen derives it"),
                    }
                }
                // A preview is a courtesy: one that will not download never
                // fails a good mesh.
                if let Some(url) = preview {
                    match self.fetch_or_check(&url, links_only).await {
                        Ok(got) => files.push(Model3dFile {
                            kind: Model3dAssetKind::Preview,
                            format: format_of(&url),
                            content_type: got.content_type,
                            bytes: got.bytes,
                            polycount: None,
                            width: None,
                            height: None,
                            manifest: None,
                            source_url: Some(url),
                            size_bytes: got.size_bytes,
                        }),
                        Err(_) => tracing::warn!(task = %task, "meshy preview could not be downloaded; skipped"),
                    }
                }
                Ok(poll(GenerationStatus::Completed, 100, None, files, meta))
            }
            "FAILED" => Ok(poll(GenerationStatus::Failed, 100, Some(format!("meshy {kind} failed: {}", reason())), Vec::new(), meta)),
            "CANCELED" => Ok(poll(GenerationStatus::Failed, 100, Some(format!("meshy {kind} was canceled")), Vec::new(), meta)),
            // IN_PROGRESS, and a task "rescheduled from IN_PROGRESS back to PENDING".
            "IN_PROGRESS" => Ok(poll(GenerationStatus::Processing, progress.unwrap_or(50), None, Vec::new(), meta)),
            other => Ok(poll(
                GenerationStatus::Failed,
                0,
                Some(crate::providers::video::unknown_state_message("meshy", Some(other).filter(|s| !s.is_empty()))),
                Vec::new(),
                meta,
            )),
        }
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &Model3dGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, None))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{AnimationClip, SourceDelivery, SourceInput};
    use crate::proxy::materializer::Cleanup;
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    fn ref_schema(id: &str) -> ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).unwrap().get(id).unwrap().clone()
    }

    fn provider(server: &MockServer) -> MeshyModel3dProvider {
        let mut p = MeshyModel3dProvider::new();
        p.configure(ProviderInstanceConfig {
            api_keys: vec![ApiKeyEntry { key: "msy_pooled".into(), weight: 1, label: None }],
            api_base: Some(format!("{}/openapi", server.uri())),
            ..Default::default()
        });
        p.public_assets_only = false;
        p
    }

    fn base(model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: String::new(), model: model.into(), n: 1, negative_prompt: None, seed: None,
            reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn source(vendor_task_id: Option<&str>) -> SourceInput {
        SourceInput {
            bytes: crate::providers::model3d::glb::generate_cube_glb("a knight"),
            format: "glb".into(),
            sha256: "00".into(),
            facts: crate::proxy::model3d_source::SourceFacts { triangles: 12, skinned: true, textured: true },
            vendor_task_id: vendor_task_id.map(str::to_string),
            front: None,
            joint_naming: None,
            delivered: Default::default(),
        }
    }

    fn extras(formats: &[&str], src: SourceInput) -> Model3dExtras {
        Model3dExtras {
            output_formats: formats.iter().map(|f| f.to_string()).collect(),
            texture: None, pbr: None, target_polycount: None, symmetry: None, topology: None, rig: None,
            skeleton: None, joint_naming: None, height_m: None, animations: Vec::new(), fps: None,
            extra: None, source: Some(src), preflight: None, fbx_color_space: None, fbx_light_units: None, usd_light_units: None, dae_morphs: None, usdz_root: None, usd_clips: None, format_source:None, output_packages: None, ktx2_textures: None,
            texture_resolution: None, keep_uvs: None,
            ground: None, center: None,
        }
    }

    /// The caller's `format_source`: `glb` downloads Meshy's GLB alone and
    /// litegen makes the promised fbx from it; the default (`native`) also
    /// downloads Meshy's own fbx.
    #[test]
    fn format_source_glb_downloads_only_the_glb() {
        let x = |source| Model3dExtras {
            output_formats: vec!["glb".into(), "fbx".into()],
            texture: None, pbr: None, target_polycount: None, symmetry: None, topology: None, rig: None,
            skeleton: None, joint_naming: None, height_m: None, animations: Vec::new(), fps: None,
            extra: None, source: None, preflight: None, fbx_color_space: None, fbx_light_units: None, usd_light_units: None, dae_morphs: None, usdz_root: None, usd_clips: None, format_source:source, output_packages: None, ktx2_textures: None,
            texture_resolution: None, keep_uvs: None,
            ground: None, center: None,
        };
        assert_eq!(MeshyModel3dProvider::want(&x(None)), ["glb", "fbx"]);
        assert_eq!(MeshyModel3dProvider::want(&x(Some(crate::types::Model3dFormatSource::Native))), ["glb", "fbx"]);
        assert_eq!(MeshyModel3dProvider::want(&x(Some(crate::types::Model3dFormatSource::Glb))), ["glb"]);
    }

    fn clip(name: &str, preset: &str) -> AnimationClip {
        AnimationClip { name: name.into(), preset: Some(preset.into()), prompt: None, duration_s: None, in_place: None, loop_requested: None }
    }

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() }
    }

    async fn mount_create(server: &MockServer, at: &str, id: &str) {
        Mock::given(method("POST"))
            .and(path(at.to_string()))
            .and(header("authorization", "Bearer msy_pooled"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({ "id": id, "type": "rig", "status": "PENDING", "progress": 0, "output": null })))
            .mount(server)
            .await;
    }

    async fn sent(server: &MockServer, at: &str) -> Vec<Request> {
        server.received_requests().await.unwrap().into_iter().filter(|r| r.url.path() == at).collect()
    }

    async fn body_of(server: &MockServer, at: &str) -> Value {
        let s = sent(server, at).await;
        assert_eq!(s.len(), 1, "one create at {at}");
        serde_json::from_slice(&s[0].body).unwrap()
    }

    // ─── Rigging ────────────────────────────────────────────────────────────
    // @see <https://docs.meshy.ai/api/v2/rigging.md>

    #[tokio::test]
    async fn a_rig_sends_the_source_as_a_glb_data_uri_with_its_height_and_skeleton() {
        use base64::Engine;
        let server = MockServer::start().await;
        mount_create(&server, "/openapi/v2/rigging", "rig-1").await;
        let mut x = extras(&["glb"], source(None));
        x.height_m = Some(1.8);
        x.skeleton = Some("quadruped".into());
        let h = provider(&server).generate(&ref_schema("meshy/rig"), &base("meshy/rig"), &x, &no_refs()).await.unwrap();
        let uri = format!("data:model/gltf-binary;base64,{}", base64::engine::general_purpose::STANDARD.encode(&x.source.as_ref().unwrap().bytes));
        assert_eq!(body_of(&server, "/openapi/v2/rigging").await, json!({ "model_url": uri, "height_meters": 1.8, "animation_type": "quadruped" }));
        assert_eq!(h.provider_job_id, "rig-1");
        assert_eq!(h.stage_context.as_ref().unwrap()["kind"], "rigging");
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::DataUri));
    }

    #[tokio::test]
    async fn a_humanoid_rig_keeps_meshys_own_skeleton_at_the_rows_height() {
        // v2 rigs on `mixamo` unless told otherwise, and has no default
        // height; v1 used `meshyrig`, whose joints `joint_naming` reads, and
        // 1.7 m. A request that names no skeleton is a humanoid's.
        for skeleton in [Some("humanoid"), None] {
            let server = MockServer::start().await;
            mount_create(&server, "/openapi/v2/rigging", "rig-1").await;
            let mut x = extras(&["glb"], source(None));
            x.skeleton = skeleton.map(str::to_string);
            provider(&server).generate(&ref_schema("meshy/rig"), &base("meshy/rig"), &x, &no_refs()).await.unwrap();
            assert_eq!(
                body_of(&server, "/openapi/v2/rigging").await,
                json!({ "model_url": glb_uri(&x), "animation_type": "biped", "skeleton_template": "meshyrig", "height_meters": 1.7 }),
                "{skeleton:?}"
            );
        }
        // "A quadruped rig takes no `skeleton_template`", and keeps its own size.
        let server = MockServer::start().await;
        mount_create(&server, "/openapi/v2/rigging", "rig-2").await;
        let mut x = extras(&["glb"], source(None));
        x.skeleton = Some("quadruped".into());
        provider(&server).generate(&ref_schema("meshy/rig"), &base("meshy/rig"), &x, &no_refs()).await.unwrap();
        assert_eq!(body_of(&server, "/openapi/v2/rigging").await, json!({ "model_url": glb_uri(&x), "animation_type": "quadruped" }));
    }

    // ─── Animations ─────────────────────────────────────────────────────────
    // @see <https://docs.meshy.ai/api/v2/animation.md>

    fn animate(chained: Option<&str>, presets: &[&str], fps: Option<u32>, formats: &[&str]) -> Model3dExtras {
        let mut x = extras(formats, source(chained));
        x.animations = presets.iter().enumerate().map(|(i, p)| clip(&format!("c{i}"), p)).collect();
        x.fps = fps;
        x
    }

    #[tokio::test]
    async fn an_animation_goes_to_the_meshy_rig_with_its_action_ids_and_change_fps() {
        let server = MockServer::start().await;
        mount_create(&server, "/openapi/v2/animations", "anim-1").await;
        let x = animate(Some("rig-9"), &["0", "30"], Some(60), &["glb", "fbx"]);
        let h = provider(&server).generate(&ref_schema("meshy/animate"), &base("meshy/animate"), &x, &no_refs()).await.unwrap();
        assert_eq!(body_of(&server, "/openapi/v2/animations").await, json!({
            "rig_task_id": "rig-9",
            "action_ids": [0, 30],
            "post_process": { "operation_type": "change_fps", "fps": 60 },
        }));
        let ctx = h.stage_context.unwrap();
        assert_eq!((ctx["kind"].as_str(), ctx["fps_fbx"].as_bool()), (Some("animations"), Some(true)));
        assert_eq!(ctx["want"], json!(["glb", "fbx"]));
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::VendorTask));
    }

    #[tokio::test]
    async fn a_rate_meshy_cannot_make_is_left_to_litegen() {
        let server = MockServer::start().await;
        mount_create(&server, "/openapi/v2/animations", "anim-1").await;
        let x = animate(Some("rig-9"), &["0"], Some(48), &["glb"]);
        provider(&server).generate(&ref_schema("meshy/animate"), &base("meshy/animate"), &x, &no_refs()).await.unwrap();
        assert!(body_of(&server, "/openapi/v2/animations").await.get("post_process").is_none());
    }

    #[tokio::test]
    async fn a_repeated_action_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let x = animate(Some("rig-9"), &["30", "30"], None, &["glb"]);
        let err = provider(&server).generate(&ref_schema("meshy/animate"), &base("meshy/animate"), &x, &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("30")), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_source_meshy_did_not_rig_is_not_chainable() {
        let server = MockServer::start().await;
        let v = provider(&server).preflight(&ref_schema("meshy/animate"), &animate(None, &["0"], None, &["glb"])).await.unwrap();
        assert!(matches!(&v, Preflight::Refuse { code: "source_not_chainable", message } if message.contains("meshy/rig")), "{v:?}");
        let v = provider(&server).preflight(&ref_schema("meshy/animate"), &animate(Some("rig-9"), &["0"], None, &["glb"])).await.unwrap();
        assert!(matches!(v, Preflight::Proceed { .. }));
    }

    // ─── Errors and polling ─────────────────────────────────────────────────

    #[tokio::test]
    async fn meshys_message_reaches_the_caller_and_a_create_is_never_resent_after_a_5xx() {
        for (status, retryable) in [(500, false), (429, true), (402, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/openapi/v2/rigging"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({ "message": "Insufficient funds" })))
                .mount(&server)
                .await;
            let err = provider(&server)
                .generate(&ref_schema("meshy/rig"), &base("meshy/rig"), &extras(&["glb"], source(None)), &no_refs())
                .await
                .unwrap_err();
            assert_eq!(err.is_retryable(), retryable, "{status}: {err:?}");
            assert!(err.to_string().contains("Insufficient funds"), "{err}");
        }
    }

    fn handle(kind: &str, want: Value, fps_fbx: bool) -> Model3dGenerationHandle {
        Model3dGenerationHandle {
            provider_job_id: "t-1".into(),
            provider: "meshy".into(),
            model: if kind == "rigging" { "meshy/rig".into() } else { "meshy/animate".into() },
            stage_context: Some(json!({ "task_id": "t-1", "kind": kind, "want": want, "fps_fbx": fps_fbx })),
        }
    }

    #[tokio::test]
    async fn every_task_status_is_mapped() {
        for (status, expect) in [
            ("PENDING", GenerationStatus::Pending),
            ("IN_PROGRESS", GenerationStatus::Processing),
            ("FAILED", GenerationStatus::Failed),
            ("CANCELED", GenerationStatus::Failed),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/openapi/v2/tasks/t-1"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "id": "t-1", "status": status, "progress": 40,
                    "task_error": { "message": if status == "FAILED" { "Pose estimation failed" } else { "" } },
                })))
                .mount(&server)
                .await;
            let r = provider(&server).poll_status(&handle("rigging", json!(["glb"]), false)).await.unwrap();
            assert_eq!(r.status, expect, "{status}");
            if status == "FAILED" {
                assert!(r.error.as_deref().is_some_and(|e| e.contains("Pose estimation failed")), "{:?}", r.error);
            }
        }
    }

    /// A delivery gate that always says another observer delivers.
    struct Refuse;

    #[async_trait]
    impl crate::providers::FetchGate for Refuse {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::StandAside
        }
    }

    /// Review 2026-11-11 P5: an observer that does not deliver the job
    /// downloads none of its files.
    #[tokio::test]
    async fn a_gate_that_says_stand_aside_downloads_nothing() {
        let server = MockServer::start().await;
        for at in ["/cdn/rig.glb", "/cdn/rig.fbx"] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec())).mount(&server).await;
        }
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "t-1", "status": "SUCCEEDED", "progress": 100,
                "output": {
                    "rigged_character_glb_url": format!("{}/cdn/rig.glb", server.uri()),
                    "rigged_character_fbx_url": format!("{}/cdn/rig.fbx", server.uri()),
                },
            })))
            .mount(&server)
            .await;
        let r = provider(&server).poll_status_gated(&handle("rigging", json!(["glb", "fbx"]), false), &Refuse).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Processing);
        assert!(r.files.is_empty() && r.error.is_none() && r.progress < 100, "{:?} {:?} {}", r.files.len(), r.error, r.progress);
        let downloads = server.received_requests().await.unwrap().iter().filter(|q| q.url.path().starts_with("/cdn/")).count();
        assert_eq!(downloads, 0);
    }

    /// A delivery gate that lets this observer deliver after a long wait.
    struct SlowGo;

    #[async_trait]
    impl crate::providers::FetchGate for SlowGo {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::Go { waited: std::time::Duration::from_secs(11) }
        }
    }

    /// Review 2026-11-11 P5 (payloads review #7): Meshy's links are signed
    /// and expire (`?Expires=`), so an observer that waited long for the
    /// delivery reads the task again and downloads the fresh link, not the
    /// one it first saw, as Tripo's adapter does.
    #[tokio::test]
    async fn links_are_read_again_after_a_long_wait_for_the_delivery() {
        let server = MockServer::start().await;
        let rig = crate::providers::model3d::glb::generate_cube_glb("a rig");
        Mock::given(method("GET")).and(path("/cdn/old.glb")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
        Mock::given(method("GET")).and(path("/cdn/new.glb")).respond_with(ResponseTemplate::new(200).set_body_bytes(rig.clone())).mount(&server).await;
        let task = |at: &str| {
            json!({ "id": "t-1", "status": "SUCCEEDED", "progress": 100, "output": { "rigged_character_glb_url": format!("{}{at}", server.uri()) } })
        };
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(task("/cdn/old.glb")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(task("/cdn/new.glb")))
            .mount(&server)
            .await;
        let r = provider(&server).poll_status_gated(&handle("rigging", json!(["glb"]), false), &SlowGo).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!(r.files[0].bytes, rig);
        assert_eq!(r.files[0].source_url.as_deref(), Some(format!("{}/cdn/new.glb", server.uri()).as_str()));
        let requests = server.received_requests().await.unwrap();
        let at = |p: &str| requests.iter().filter(|q| q.url.path() == p).count();
        assert_eq!(at("/cdn/old.glb"), 0, "the stale link was not tried");
        assert_eq!(at("/openapi/v2/tasks/t-1"), 2, "the task was read again");
    }

    /// A delivery gate for a job that keeps nothing: check the links, after
    /// waiting this long for the right to.
    struct LinksOnly(std::time::Duration);

    #[async_trait]
    impl crate::providers::FetchGate for LinksOnly {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::LinksOnly { waited: self.0 }
        }
    }

    /// Mount `at` answering a one-byte range with `size` as the file's total.
    async fn mount_range(server: &MockServer, at: &str, size: u64) {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("range", "bytes=0-0"))
            .respond_with(ResponseTemplate::new(206).insert_header("content-range", format!("bytes 0-0/{size}")).set_body_bytes(b"x".to_vec()))
            .mount(server)
            .await;
    }

    /// A finished rig whose glb and fbx are at `glb` and `fbx` on `server`.
    async fn mount_finished_rig(server: &MockServer, glb: &str, fbx: &str) {
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "t-1", "status": "SUCCEEDED", "progress": 100,
                "output": {
                    "rigged_character_glb_url": format!("{}{glb}?Expires=1", server.uri()),
                    "rigged_character_fbx_url": format!("{}{fbx}?Expires=1", server.uri()),
                },
            })))
            .mount(server)
            .await;
    }

    /// Keeping nothing, the caller gets Meshy's own links: each file the job
    /// wants is checked with a one-byte GET, none is downloaded, and each
    /// file's size comes from its check.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_each_link_and_downloads_nothing() {
        let server = MockServer::start().await;
        mount_range(&server, "/cdn/rig.glb", 3_145_728).await;
        mount_range(&server, "/cdn/rig.fbx", 5_242_880).await;
        // A plain GET would download each file whole.
        for at in ["/cdn/rig.glb", "/cdn/rig.fbx"] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; 4 << 20])).mount(&server).await;
        }
        mount_finished_rig(&server, "/cdn/rig.glb", "/cdn/rig.fbx").await;
        let gate = LinksOnly(std::time::Duration::ZERO);
        let r = provider(&server).poll_status_gated(&handle("rigging", json!(["glb", "fbx"]), false), &gate).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        let files: Vec<(String, String, Option<u64>, usize)> =
            r.files.iter().map(|f| (f.format.clone(), f.source_url.clone().unwrap_or_default(), f.size_bytes, f.bytes.len())).collect();
        assert_eq!(
            files,
            [
                ("glb".to_string(), format!("{}/cdn/rig.glb?Expires=1", server.uri()), Some(3_145_728), 0),
                ("fbx".to_string(), format!("{}/cdn/rig.fbx?Expires=1", server.uri()), Some(5_242_880), 0),
            ],
            "each vendor link with its size, and no bytes"
        );
        let cdn: Vec<(String, Option<String>)> = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|q| q.url.path().starts_with("/cdn/"))
            .map(|q| (q.method.to_string(), q.headers.get("range").and_then(|v| v.to_str().ok()).map(str::to_string)))
            .collect();
        let one_byte = ("GET".to_string(), Some("bytes=0-0".to_string()));
        assert_eq!(cdn, [one_byte.clone(), one_byte], "one one-byte GET per file");
    }

    /// Keeping nothing, litegen derives nothing, so a requested fbx whose
    /// link is dead fails the job as a dead glb does: the caller asked for
    /// it, and nothing can make it.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_fails_when_a_requested_fbx_link_is_dead() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/cdn/rig.glb"))
            .respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 0-0/1000").set_body_bytes(b"x".to_vec()))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/cdn/rig.fbx")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        mount_finished_rig(&server, "/cdn/rig.glb", "/cdn/rig.fbx").await;
        let gate = LinksOnly(std::time::Duration::ZERO);
        let r = provider(&server).poll_status_gated(&handle("rigging", json!(["glb", "fbx"]), false), &gate).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Failed, "delivered {:?}", r.files.iter().map(|f| f.format.as_str()).collect::<Vec<_>>());
        let error = r.error.unwrap_or_default();
        assert!(error.contains("fbx") && error.contains("keeps nothing"), "{error}");
    }

    /// A dead glb link fails a job that keeps nothing, as it fails one that
    /// keeps its files.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_fails_when_its_glb_link_is_dead() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/cdn/rig.glb")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        mount_finished_rig(&server, "/cdn/rig.glb", "/cdn/rig.fbx").await;
        let gate = LinksOnly(std::time::Duration::ZERO);
        let r = provider(&server).poll_status_gated(&handle("rigging", json!(["glb"]), false), &gate).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Failed);
        assert!(r.error.as_deref().is_some_and(|e| e.contains("glb could not be downloaded")), "{:?}", r.error);
    }

    /// Keeping nothing, the links are the answer, so an observer that waited
    /// long for the delivery reads the task again and checks (and hands out)
    /// the fresh link, not the one it first saw.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_fresh_links_after_a_long_wait() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/cdn/old.glb")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
        mount_range(&server, "/cdn/new.glb", 2_048).await;
        let task = |at: &str| {
            json!({ "id": "t-1", "status": "SUCCEEDED", "progress": 100, "output": { "rigged_character_glb_url": format!("{}{at}", server.uri()) } })
        };
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(task("/cdn/old.glb")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(task("/cdn/new.glb")))
            .mount(&server)
            .await;
        let gate = LinksOnly(std::time::Duration::from_secs(11));
        let r = provider(&server).poll_status_gated(&handle("rigging", json!(["glb"]), false), &gate).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!(r.files[0].source_url.as_deref(), Some(format!("{}/cdn/new.glb", server.uri()).as_str()));
        assert_eq!(r.files[0].size_bytes, Some(2_048));
    }

    #[tokio::test]
    async fn a_finished_animation_downloads_the_glb_and_the_rate_changed_fbx_promised() {
        let server = MockServer::start().await;
        let glb = crate::providers::model3d::humanoid::rigged_humanoid_glb(&crate::providers::model3d::humanoid::MOCK_JOINTS);
        for (at, bytes) in [("/cdn/anim.glb", glb.clone()), ("/cdn/anim.fbx", b"plain".to_vec()), ("/cdn/processed_60fps.fbx", b"rate-changed".to_vec())] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&server).await;
        }
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "t-1", "type": "animate", "status": "SUCCEEDED", "progress": 100,
                "output": {
                    "animation_glb_url": format!("{}/cdn/anim.glb?Expires=1", server.uri()),
                    "animation_fbx_url": format!("{}/cdn/anim.fbx?Expires=1", server.uri()),
                    "processed_animation_fps_fbx_url": format!("{}/cdn/processed_60fps.fbx?Expires=1", server.uri()),
                },
            })))
            .mount(&server)
            .await;
        let done = provider(&server).poll_status(&handle("animations", json!(["glb", "fbx"]), true)).await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
        assert_eq!(done.files.iter().map(|f| f.format.as_str()).collect::<Vec<_>>(), ["glb", "fbx"]);
        assert_eq!(done.files[0].bytes, glb);
        assert_eq!(done.files[1].bytes, b"rate-changed", "Meshy's own fbx at the asked rate");
        assert!(
            done.files.iter().all(|f| f.source_url.as_deref().is_some_and(|u| u.starts_with(&server.uri()))),
            "each file names the URL it came from"
        );
    }

    /// A source Meshy made is rigged from Meshy's own copy of it. When
    /// Meshy no longer has that copy ("Meshy removed the referenced task's
    /// files after the retention period"), nothing was created, so the file
    /// litegen keeps goes instead.
    #[tokio::test]
    async fn a_chained_source_meshy_no_longer_has_is_sent_as_a_file() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/openapi/v2/rigging"))
            .and(body_partial_json(json!({ "input_task_id": "gen-9" })))
            .respond_with(ResponseTemplate::new(404).set_body_json(json!({
                "type": "invalid_input", "code": "input_task_expired", "message": "The input task's files were deleted",
            })))
            .mount(&server)
            .await;
        let x = extras(&["glb"], source(Some("gen-9")));
        Mock::given(method("POST"))
            .and(path("/openapi/v2/rigging"))
            .and(body_partial_json(json!({ "model_url": glb_uri(&x) })))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({ "id": "rig-1", "status": "PENDING" })))
            .mount(&server)
            .await;
        let h = provider(&server).generate(&ref_schema("meshy/rig"), &base("meshy/rig"), &x, &no_refs()).await.unwrap();
        assert_eq!(h.provider_job_id, "rig-1");
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::DataUri));

        // Any other refusal is the caller's to read, and nothing is re-sent.
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/openapi/v2/rigging"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "code": "model_too_many_faces", "message": "too many triangles" })))
            .mount(&server)
            .await;
        let err = provider(&server).generate(&ref_schema("meshy/rig"), &base("meshy/rig"), &extras(&["glb"], source(Some("gen-9"))), &no_refs()).await.unwrap_err();
        assert!(err.to_string().contains("too many triangles") && err.to_string().contains("model_too_many_faces"), "{err}");
        assert_eq!(sent(&server, "/openapi/v2/rigging").await.len(), 1);
    }

    // ─── Generation ─────────────────────────────────────────────────────────
    // @see <https://docs.meshy.ai/api/v2/openapi.json> (TextTo3DRequest, ImageTo3DRequest, MultiImageTo3DRequest)

    const IMG: &str = "https://example.com/robot.png";

    fn glb_uri(x: &Model3dExtras) -> String {
        use base64::Engine;
        format!("data:model/gltf-binary;base64,{}", base64::engine::general_purpose::STANDARD.encode(&x.source.as_ref().unwrap().bytes))
    }

    fn refs(list: &[(&str, &str)]) -> MaterializedRequest {
        MaterializedRequest {
            refs: list.iter().map(|(role, url)| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Url(url.to_string()), time_s: None }).collect(),
            cleanup: Cleanup::empty(),
        }
    }

    fn prompted(model: &str, prompt: &str) -> BaseGenerationRequest {
        BaseGenerationRequest { prompt: prompt.into(), ..base(model) }
    }

    /// The body Meshy receives at `at` for one request on `id`, and the job
    /// it answers with.
    async fn submitted(id: &str, at: &str, b: BaseGenerationRequest, x: &Model3dExtras, r: MaterializedRequest) -> (Value, Model3dGenerationHandle) {
        let server = MockServer::start().await;
        mount_create(&server, at, "gen-1").await;
        let h = provider(&server).generate(&ref_schema(id), &b, x, &r).await.unwrap_or_else(|e| panic!("{id}: {e}"));
        (body_of(&server, at).await, h)
    }

    #[tokio::test]
    async fn a_standard_model_is_textured_and_remeshed_in_one_call() {
        let id = "meshy/meshy-7.5";
        let x = Model3dExtras::for_formats(&["glb", "obj"]);
        let (body, h) = submitted(id, "/openapi/v2/text-to-3d", prompted(id, "a brass owl"), &x, no_refs()).await;
        assert_eq!(
            body,
            json!({
                "ai_model": "meshy-7.5", "prompt": "a brass owl", "should_texture": true, "texture_model": "meshy-7", "enable_pbr": false,
                "texture_resolution": "2k", "should_remesh": true, "topology": "triangle", "target_polycount": 300_000, "target_formats": ["glb"],
            }),
            "left unremeshed, a 7.5 mesh can be larger than litegen reads"
        );
        assert_eq!(h.provider_job_id, "gen-1");
        assert_eq!(h.stage_context.as_ref().unwrap()["want"], json!(["glb"]));

        // An image, with a prompt to guide its texture, and Meshy's own fbx.
        let x = Model3dExtras {
            pbr: Some(true), texture_resolution: Some(8192), topology: Some("quad".into()), target_polycount: Some(9_000),
            extra: Some(json!({ "geometry_resolution": "2k", "ai_model": "meshy-6" })),
            ..Model3dExtras::for_formats(&["glb", "fbx"])
        };
        let (body, h) = submitted(id, "/openapi/v2/image-to-3d", prompted(id, "aged brass"), &x, refs(&[("init", IMG)])).await;
        assert_eq!(
            body,
            json!({
                "ai_model": "meshy-7.5", "image_url": IMG, "texture_prompt": "aged brass", "should_texture": true, "texture_model": "meshy-7",
                "enable_pbr": true, "texture_resolution": "8k", "should_remesh": true, "topology": "quad", "target_polycount": 9_000,
                "target_formats": ["glb", "fbx"], "geometry_resolution": "2k",
            }),
            "an extra never replaces the model litegen quoted"
        );
        assert_eq!(h.stage_context.as_ref().unwrap()["want"], json!(["glb", "fbx"]));

        // Views: "Put the front view first."
        let x = Model3dExtras { texture: Some(false), pbr: Some(true), ..Model3dExtras::for_formats(&["glb"]) };
        let views = refs(&[("view-back", "https://example.com/b.png"), ("view-front", "https://example.com/f.png")]);
        let (body, _) = submitted(id, "/openapi/v2/multi-image-to-3d", base(id), &x, views).await;
        assert_eq!(
            body,
            json!({
                "ai_model": "meshy-7.5", "image_urls": ["https://example.com/f.png", "https://example.com/b.png"], "should_texture": false,
                "should_remesh": true, "topology": "triangle", "target_polycount": 300_000, "target_formats": ["glb"],
            }),
            "an untextured mesh takes no texture field"
        );
        let x = Model3dExtras::for_formats(&["glb"]);
        let (body, _) = submitted(id, "/openapi/v2/image-to-3d", base(id), &x, refs(&[("view-front", IMG)])).await;
        assert_eq!(body["image_url"], IMG, "one view is one image");
    }

    #[tokio::test]
    async fn each_meshy_model_sends_its_own_face_count_and_topology() {
        for (id, ai_model, want) in [
            ("meshy/meshy-7.1", "meshy-7.1", json!({ "should_remesh": true, "topology": "triangle", "target_polycount": 300_000 })),
            ("meshy/meshy-6-lite", "meshy-6-lite", json!({ "should_remesh": true, "topology": "triangle", "target_polycount": 30_000 })),
            // Smart Topology: the mesh is made at its face count, so nothing is remeshed.
            ("meshy/meshy-t3-preview", "meshy-t3-preview", json!({ "topology": "quad" })),
            ("meshy/meshy-t2.5", "meshy-t2.5", json!({ "target_polycount": 15_000 })),
            ("meshy/meshy-t2", "meshy-t2", json!({ "target_polycount": 4_000 })),
        ] {
            let x = Model3dExtras::for_formats(&["glb"]);
            let (body, _) = submitted(id, "/openapi/v2/image-to-3d", base(id), &x, refs(&[("init", IMG)])).await;
            let mut full = json!({
                "ai_model": ai_model, "image_url": IMG, "should_texture": true, "texture_model": "meshy-7", "enable_pbr": false,
                "texture_resolution": "2k", "target_formats": ["glb"],
            });
            full.as_object_mut().unwrap().extend(want.as_object().unwrap().clone());
            assert_eq!(body, full, "{id}");
        }
    }

    #[tokio::test]
    async fn what_meshy_would_only_refuse_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let p = provider(&server);
        let x = Model3dExtras::for_formats(&["glb"]);
        let bare = Model3dExtras { texture: Some(false), ..Model3dExtras::for_formats(&["glb"]) };
        let id = "meshy/meshy-7.5";
        // Nothing to make a model from; and a prompt with no texture to guide.
        for (b, x, r) in [(base(id), &x, no_refs()), (prompted(id, "aged brass"), &bare, refs(&[("init", IMG)]))] {
            let err = p.generate(&ref_schema(id), &b, x, &r).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("prompt")), "{err}");
        }
        // T2.5 has no multi-image endpoint.
        let id = "meshy/meshy-t2.5";
        let views = refs(&[("view-front", IMG), ("view-back", IMG)]);
        let err = p.generate(&ref_schema(id), &base(id), &x, &views).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("view")), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_finished_model_downloads_what_was_wanted_and_its_preview() {
        let server = MockServer::start().await;
        let glb = crate::providers::model3d::glb::generate_cube_glb("an owl");
        for (at, bytes) in [("/cdn/model.glb", glb.clone()), ("/cdn/model.fbx", b"meshy fbx".to_vec()), ("/cdn/preview.png", b"\x89PNG".to_vec())] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&server).await;
        }
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "t-1", "type": "image-to-3d", "status": "SUCCEEDED", "progress": 100, "task_error": null,
                "output": {
                    "model_urls": {
                        "glb": format!("{}/cdn/model.glb?Expires=1", server.uri()),
                        "fbx": format!("{}/cdn/model.fbx?Expires=1", server.uri()),
                    },
                    "thumbnail_url": format!("{}/cdn/preview.png?Expires=1", server.uri()),
                    "face_count": 12,
                },
            })))
            .mount(&server)
            .await;
        for (want, formats) in [(json!(["glb", "fbx"]), vec!["glb", "fbx", "png"]), (json!(["glb"]), vec!["glb", "png"])] {
            let h = Model3dGenerationHandle {
                provider_job_id: "t-1".into(),
                provider: "meshy".into(),
                model: "meshy/meshy-7.5".into(),
                stage_context: Some(json!({ "task_id": "t-1", "kind": "model", "want": want })),
            };
            let done = provider(&server).poll_status(&h).await.unwrap();
            assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
            assert_eq!(done.files.iter().map(|f| f.format.as_str()).collect::<Vec<_>>(), formats);
            assert_eq!(done.files[0].bytes, glb);
            assert_eq!(done.files.last().unwrap().kind, Model3dAssetKind::Preview);
        }
    }

    /// v2 names the reason: `task_error.code` goes with its message.
    #[tokio::test]
    async fn a_failed_task_says_which_problem_meshy_names() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/openapi/v2/tasks/t-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "t-1", "status": "FAILED", "progress": 40, "output": null,
                "task_error": { "type": "invalid_input", "code": "model_not_riggable", "message": "No limbs were found", "doc_url": "https://docs.meshy.ai" },
            })))
            .mount(&server)
            .await;
        let r = provider(&server).poll_status(&handle("rigging", json!(["glb"]), false)).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Failed);
        let error = r.error.unwrap();
        assert!(error.contains("No limbs were found") && error.contains("model_not_riggable"), "{error}");
    }

    // ─── Retexture ──────────────────────────────────────────────────────────
    // @see <https://docs.meshy.ai/api/v2/retexture.md>

    #[tokio::test]
    async fn a_retexture_paints_the_source_from_a_prompt_or_style_images() {
        let at = "/openapi/v2/retexture";
        let id = "meshy/meshy-7-retexture";
        let x = Model3dExtras { keep_uvs: Some(true), pbr: Some(true), texture_resolution: Some(4096), ..extras(&["glb", "usdz"], source(None)) };
        let (body, h) = submitted(id, at, prompted(id, "mossy stone"), &x, no_refs()).await;
        assert_eq!(
            body,
            json!({
                "model_url": glb_uri(&x), "texture_model": "meshy-7", "texture_prompt": "mossy stone", "enable_pbr": true,
                "texture_resolution": "4k", "uv_mode": "preserve", "target_formats": ["glb", "usdz"],
            })
        );
        assert_eq!(h.stage_context.as_ref().unwrap()["want"], json!(["glb", "usdz"]));
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::DataUri));

        // Meshy's own model by its task, painted after one image.
        let x = Model3dExtras { keep_uvs: Some(false), ..extras(&["glb"], source(Some("gen-9"))) };
        let (body, _) = submitted(id, at, base(id), &x, refs(&[("style", IMG)])).await;
        assert_eq!(
            body,
            json!({
                "input_task_id": "gen-9", "texture_model": "meshy-7", "texture_image_url": IMG, "enable_pbr": false,
                "texture_resolution": "2k", "uv_mode": "regenerate", "target_formats": ["glb"],
            })
        );

        // N1 makes a 2K base colour from images only.
        let id = "meshy/meshy-n1-retexture";
        let x = extras(&["glb"], source(None));
        let (body, _) = submitted(id, at, base(id), &x, refs(&[("style", IMG), ("style", "https://example.com/b.png")])).await;
        assert_eq!(
            body,
            json!({
                "model_url": glb_uri(&x), "texture_model": "meshy-n1", "multiview_image_urls": [IMG, "https://example.com/b.png"],
                "uv_mode": "auto", "target_formats": ["glb"],
            })
        );
        let id = "meshy/meshy-6-lite-retexture";
        let x = extras(&["glb"], source(None));
        let (body, _) = submitted(id, at, prompted(id, "mossy stone"), &x, no_refs()).await;
        assert_eq!((&body["texture_model"], &body["texture_resolution"]), (&json!("meshy-6-lite"), &json!("2k")));
    }

    #[tokio::test]
    async fn a_retexture_takes_a_prompt_or_images_not_both() {
        let id = "meshy/meshy-7-retexture";
        let server = MockServer::start().await;
        let x = extras(&["glb"], source(None));
        let err = provider(&server).generate(&ref_schema(id), &prompted(id, "mossy stone"), &x, &refs(&[("style", IMG)])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("prompt") && m.contains("style")), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn every_meshy_row_is_served_here_and_every_model_here_is_in_the_catalog() {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let catalog = crate::capabilities::CapabilityRegistry::from_dir(&p).unwrap();
        let mut rows: Vec<String> = catalog.for_provider("meshy").map(|m| m.id.clone()).collect();
        rows.sort();
        let mut served: Vec<String> = MODELS.iter().map(|m| m.to_string()).collect();
        served.sort();
        assert_eq!(rows, served);
    }

    /// A key is checked by asking for the account's balance: "Calling this
    /// endpoint is free." A key limited to some permissions may lack this one.
    /// @see <https://docs.meshy.ai/api/v2/balance.md> (2026-12-23)
    /// @see <https://docs.meshy.ai/api/v2/errors.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_the_balance() {
        use crate::providers::key_check::testing::{answer, mesh, reads};
        use crate::providers::KeyVerdict::*;
        let balance = |n: i64| json!({ "balance": n, "monthly_credits": 0, "permanent_credits": n, "monthly_resets_at": null });
        let error = |kind: &str, code: &str, message: &str| json!({ "type": kind, "code": code, "message": message, "doc_url": null });
        reads(
            &[mesh::<MeshyModel3dProvider>()],
            "GET /v2/balance",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, balance(1000)), Accepted, ""),
                (answer(200, balance(0)), Accepted, "no credit"),
                // What a made-up key got on 2026-12-23 (its links cut).
                (answer(401, error("authentication_error", "api_key_invalid", "Invalid API key. Check the key, or create a new one")), Refused, "Invalid API key"),
                (answer(403, error("permission_denied", "scope_not_granted", "This credential lacks the permissions the request needs")), Accepted, "may not read the balance"),
                (answer(403, error("permission_denied", "ip_not_authorized", "The request came from 203.0.113.9")), Refused, "203.0.113.9"),
            ],
        )
        .await;
    }
}
