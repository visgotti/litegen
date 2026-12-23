//! Tripo (VAST AI) 3D on Tripo's v3 API: text, images or views to a mesh,
//! texturing (PixelGenie 3D doc §3F), rigging and animation (§3B, §3C).
//!
//! ```text
//! POST {base}/files                  multipart `file` → data.file_token
//! POST {base}/generation/{text,image,multiview}-to-model   {model, prompt | input | inputs, …} → data.task_id
//! POST {base}/models/texture         {input, model, texture_prompt, …} → data.task_id
//! POST {base}/animations/rig-check   {input} → data.task_id   (free; output.riggable, output.rig_type)
//! POST {base}/animations/rig         {input, model, rig_type, spec, out_format} → data.task_id
//! POST {base}/animations/retarget    {input, animations, …} → data.task_id
//! GET  {base}/tasks/{task_id}        status, progress, output.model_url, error_code, error_message
//! ```
//!
//! `{base}` is `https://openapi.tripo3d.ai/v3` for international accounts.
//! Keys belong to their region, so a China-mainland key sets `api_base` to
//! `https://openapi.tripo3d.com/v3`.

//! # References (read 2026-10-30)
//!
//! - Base URL and auth — "https://openapi.tripo3d.ai/v3";
//!   "Authorization: Bearer {api_key}"; the envelope is `{"code": 0, "data"}`
//!   and an error `{"code", "status": "error", "message", "suggestion"}`:
//!   <https://developers.tripo3d.ai/en/docs/introduction>
//! - Rig-check, free and asynchronous — output `riggable`, `rig_type`:
//!   <https://developers.tripo3d.ai/en/docs/animations-rig-check>
//! - Rig — Verbatim: "`v3.0-20260909` — recommended for humanoid characters …
//!   The default is unchanged; v3.0 must be requested explicitly." and, of
//!   `spec`, "Only takes effect when `rig_type` is `biped`.":
//!   <https://developers.tripo3d.ai/en/docs/animations-rig>
//! - Task query — `queued | running | success | failed | cancelled`; Verbatim:
//!   "If a legacy response returns `banned` or `expired`, treat either as
//!   terminal. Other values, such as `unknown`, may occur: use a bounded wait":
//!   <https://developers.tripo3d.ai/en/docs/task-query>
//! - Files — `POST /v3/files`, multipart `file`; Verbatim: "Models: `GLB`,
//!   `GLTF`, `FBX`, `OBJ`, `STL`. Max **150 MB**.":
//!   <https://developers.tripo3d.ai/en/docs/files>
//! - Errors — Verbatim: "A task-creation request may have succeeded even if
//!   its response was lost; avoid resubmitting until its outcome is known.":
//!   <https://developers.tripo3d.ai/en/docs/error-handling>
//! - Retarget — `input` is, Verbatim, "The task_id of a rigged model" and
//!   nothing else; `animations` "up to 5"; `animate_in_place` "Play animation
//!   in place without displacement.":
//!   <https://developers.tripo3d.ai/en/docs/animations-retarget>
//! - Generation (read 2026-12-23) — the H and P models, by `model` version:
//!   <https://developers.tripo3d.ai/en/docs/generation-text-to-model/standard>,
//!   <https://developers.tripo3d.ai/en/docs/generation-image-to-model/p>
//! - Texture (read 2026-12-23) — "Regenerate texture maps for an existing
//!   model.": <https://developers.tripo3d.ai/en/docs/models-texture>
//! - A task's files are kept 7 days; after that a request naming it is refused,
//!   Verbatim: "HTTP 400 — Invalid source task or expired task output"
//!   (code 2006): <https://developers.tripo3d.ai/en/docs/error-handling>
//! - Price (read 2026-12-23) — "| Auto Rig | $0.25 |", "| Rig Check | Free |",
//!   "| Animation Retarget | $0.10 / animation |", and each model's own on its
//!   row in models/tripo.yaml: <https://developers.tripo3d.ai/en/pricing>

use async_trait::async_trait;
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::download::AssetError;
use crate::capabilities::ModelSchema;
use crate::providers::key_check::Question;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, KeyCheck, Model3dExtras, Model3dFile,
    Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, Preflight, ProviderError,
    ProviderInstanceConfig, SourceDelivery, SourceInput,
};
use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::types::*;

/// Tripo's free question about a key: the account's balance.
/// @see <https://developers.tripo3d.ai/en/docs/account.md> (2026-12-23) — `GET /account/balance`
/// @see <https://developers.tripo3d.ai/en/docs/error-handling.md> (2026-12-23) — "401 | Unauthenticated | The API Key is missing
///   or invalid"; "403 | … or your credits are insufficient", told apart by code 2010. A made-up key got 401, code 2
///   "Invalid API key" (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("Tripo", "/account/balance", |a| match a.body["code"].as_i64() {
    Some(0) => Some(if a.body["data"]["balance"].as_f64().is_some_and(|credits| credits <= 0.0) { a.no_credit() } else { a.accepted() }),
    Some(2010) => Some(a.no_credit()),
    _ => (a.status == 200).then(|| a.unclear()),
});

/// Tripo's v3 API for international accounts. `api_base` overrides it.
const DEFAULT_API_BASE: &str = "https://openapi.tripo3d.ai/v3";

/// Largest result pulled down: litegen's mesh reader refuses more anyway.
const MAX_ASSET_BYTES: u64 = crate::mesh::MAX_INPUT_BYTES as u64;

/// How often rig-check is polled: "Query once every 1-2 seconds" (task lifecycle).
const CHECK_INTERVAL: Duration = Duration::from_millis(1500);

/// How long the preflight waits for rig-check; the router's vendor timeout
/// bounds it too.
const CHECK_BUDGET: Duration = Duration::from_secs(100);

/// The litegen models served here. A test ties it to `models/tripo.yaml`
/// both ways.
pub const MODELS: &[&str] = &[
    "tripo/rig",
    "tripo/animate",
    "tripo/h3.5",
    "tripo/h3.1",
    "tripo/p2",
    "tripo/p1",
    "tripo/texture",
    "tripo/texture-s1",
];

/// The generation models: a litegen id, and the `model` version Tripo takes.
const GENERATORS: &[(&str, &str)] = &[
    ("tripo/h3.5", "v3.5-20261108"),
    ("tripo/h3.1", "v3.1-20260211"),
    ("tripo/p2", "P2-20260801"),
    ("tripo/p1", "P1-20260311"),
];

/// The texture models, the same way.
const TEXTURERS: &[(&str, &str)] = &[("tripo/texture", "v3.5-20260815"), ("tripo/texture-s1", "S-v1.0-20261209")];

/// The version `table` names for a litegen id.
fn version(table: &[(&'static str, &'static str)], id: &str) -> Option<&'static str> {
    table.iter().find(|(litegen, _)| *litegen == id).map(|(_, version)| *version)
}

/// Tripo's views, in the order it reads them.
const VIEWS: [&str; 4] = ["front", "left", "back", "right"];

/// The fields this adapter fills itself, which an `extra` never replaces: one
/// that named another model, or asked for parts or quads, would be billed at
/// a price litegen did not quote.
const RESERVED: &[&str] = &[
    "model", "prompt", "input", "inputs", "texture", "pbr", "face_limit", "model_seed", "texture_prompt", "texture_version", "quad",
    "smart_low_poly", "generate_parts", "parameters", "export_orientation", "compress",
];

/// Tripo's refusal of a source by task id: "Invalid source task or expired
/// task output".
const TASK_REFUSED: i64 = 2006;

/// Whether Tripo refused a request because of the task it was chained to.
/// Nothing was created, so the source's own file can go instead.
fn refuses_the_task(e: &ProviderError) -> bool {
    matches!(e, ProviderError::RequestFailed { provider_error: Some(body), .. } if body["code"].as_i64() == Some(TASK_REFUSED))
}

/// Retarget's preset limit: "up to 5. Sending more than 5 returns an error."
const MAX_RETARGET_CLIPS: usize = 5;

/// Tripo's `rig_type` for a canonical skeleton (3D doc §3B: its `biped` is
/// litegen's `humanoid`, its `others` litegen's `other`).
fn rig_type(skeleton: &str) -> Option<&'static str> {
    Some(match skeleton {
        "humanoid" => "biped",
        "quadruped" => "quadruped",
        "hexapod" => "hexapod",
        "octopod" => "octopod",
        "avian" => "avian",
        "serpentine" => "serpentine",
        "aquatic" => "aquatic",
        "other" => "others",
        _ => return None,
    })
}

/// The canonical skeleton for a `rig_type` rig-check reported.
fn skeleton_of(rig_type: &str) -> &str {
    match rig_type {
        "biped" => "humanoid",
        "others" => "other",
        t => t,
    }
}

/// Tripo's rig model for a rig type: v3.0 is "recommended for humanoid
/// characters" and the only one taking `others`; v2.5 is for "non-humanoid
/// creatures".
fn rig_model(rig_type: &str) -> &'static str {
    match rig_type {
        "biped" | "others" => "v3.0-20260909",
        _ => "v2.5-20260210",
    }
}

/// Tripo's `spec` for a joint naming. `vendor` sends none, keeping Tripo's
/// own (`tripo`). `vrm`, `unity` and `unreal` need the v3.0 rig model, which
/// every humanoid rig here uses.
fn spec(naming: &str) -> Option<&'static str> {
    match naming {
        "vrm" => Some("vrm"),
        "mixamo" => Some("mixamo"),
        "unity" => Some("unity"),
        "unreal" => Some("unreal"),
        _ => None,
    }
}

/// The message out of Tripo's error envelope.
fn envelope_message(body: &Value) -> String {
    let msg = body["message"].as_str().filter(|m| !m.is_empty()).unwrap_or("Unknown error");
    let mut out = match body["code"].as_i64() {
        Some(c) => format!("{msg} (code {c})"),
        None => msg.to_string(),
    };
    if let Some(s) = body["suggestion"].as_str().filter(|s| !s.is_empty()) {
        out.push_str(&format!("; {s}"));
    }
    out
}

/// A failed task's own reason.
fn task_error(task: &Value) -> String {
    let msg = task["error_message"].as_str().filter(|m| !m.is_empty()).unwrap_or("no reason given");
    match task["error_code"].as_i64() {
        Some(c) => format!("{msg} (error_code {c})"),
        None => msg.to_string(),
    }
}

/// The container a result URL names, from its path's extension.
fn format_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase());
    match ext {
        Some(e) if !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()) => e,
        _ => DEFAULT_MODEL3D_FORMAT.to_string(),
    }
}

fn poll(status: GenerationStatus, progress: u8, error: Option<String>, files: Vec<Model3dFile>, meta: HashMap<String, Value>) -> Model3dGenerationPollResult {
    Model3dGenerationPollResult { status, progress, files, error, metadata: meta, stage_context: None, next_stage: None }
}

pub struct TripoModel3dProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    /// Tripo API calls.
    client: Client,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    public_assets_only: bool,
    max_asset_bytes: u64,
    check_interval: Duration,
}

impl Default for TripoModel3dProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TripoModel3dProvider {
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
            max_asset_bytes: MAX_ASSET_BYTES,
            check_interval: CHECK_INTERVAL,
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
            .ok_or_else(|| ProviderError::NotConfigured("tripo".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    pub(crate) fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, ProviderError> {
        let builder = self.client.request(method, format!("{}/{path}", self.api_base()));
        let builder = crate::providers::auth::apply(&self.auth, &self.creds()?, builder)?;
        Ok(crate::providers::inject_trace_headers(builder))
    }

    /// Send a call and read Tripo's envelope: its `data` on `code: 0`.
    ///
    /// A call that creates a task is never retried once it may have reached
    /// Tripo: "A task-creation request may have succeeded even if its response
    /// was lost". A connection that never opened, a 429 and a 5xx are answers
    /// that it did not.
    pub(crate) async fn call(&self, req: RequestBuilder, what: &str, creates_task: bool) -> Result<Value, ProviderError> {
        let resp = req.send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("tripo {what} failed: {e}"),
            status_code: None,
            provider_error: None,
            retryable: e.is_connect() || !creates_task,
        })?;
        let status = resp.status();
        let retry_after = crate::providers::retry_after_ms(resp.headers());
        let text = resp.text().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("tripo {what} reply could not be read: {e}"),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: !status.is_success() || !creates_task,
        })?;
        let json: Option<Value> = serde_json::from_str(&text).ok();
        if !status.is_success() {
            let retryable = status.is_server_error()
                || status == StatusCode::REQUEST_TIMEOUT
                || status == StatusCode::TOO_MANY_REQUESTS;
            let message = match &json {
                Some(j) => envelope_message(j),
                None => text.chars().take(200).collect(),
            };
            if let Some(e) = crate::providers::rate_limited("tripo", status, retry_after, &message, json.as_ref()) {
                return Err(e);
            }
            return Err(ProviderError::RequestFailed {
                message: format!("tripo {what} returned HTTP {}: {message}", status.as_u16()),
                status_code: Some(status.as_u16()),
                provider_error: json,
                retryable,
            });
        }
        let Some(json) = json else {
            return Err(ProviderError::RequestFailed {
                message: format!("tripo {what} answered {} with a body that is not JSON", status.as_u16()),
                status_code: Some(status.as_u16()),
                provider_error: None,
                retryable: !creates_task,
            });
        };
        if json["code"].as_i64() != Some(0) {
            return Err(ProviderError::RequestFailed {
                message: format!("tripo {what} was refused: {}", envelope_message(&json)),
                status_code: Some(status.as_u16()),
                provider_error: Some(json),
                retryable: false,
            });
        }
        Ok(json["data"].clone())
    }

    /// A created task's id out of `data`.
    pub(crate) fn task_id(data: &Value, what: &str) -> Result<String, ProviderError> {
        data["task_id"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| ProviderError::RequestFailed {
                message: format!("tripo {what} answered without a task_id"),
                status_code: None,
                provider_error: Some(data.clone()),
                retryable: false,
            })
    }

    /// Upload a source litegen holds: `POST /v3/files`, multipart `file`.
    async fn upload(&self, source: &SourceInput) -> Result<String, ProviderError> {
        self.upload_bytes(&source.bytes, &source.format).await
    }

    /// Upload any file Tripo takes (an image, a mesh) and answer its
    /// `file_token`.
    pub(crate) async fn upload_bytes(&self, bytes: &[u8], ext: &str) -> Result<String, ProviderError> {
        let part = reqwest::multipart::Part::bytes(bytes.to_vec())
            .file_name(format!("source.{ext}"))
            .mime_str("application/octet-stream")
            .map_err(|e| ProviderError::InvalidRequest(format!("tripo upload: {e}")))?;
        let form = reqwest::multipart::Form::new().part("file", part);
        let data = self.call(self.request(Method::POST, "files")?.multipart(form), "upload", false).await?;
        data["file_token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| ProviderError::RequestFailed {
                message: "tripo upload answered without a file_token".into(),
                status_code: None,
                provider_error: Some(data.clone()),
                retryable: false,
            })
    }

    /// The source as Tripo's `input`: its own task id when the source came from
    /// a Tripo job on this account, else an uploaded file's token.
    async fn input(&self, source: &SourceInput) -> Result<(String, SourceDelivery), ProviderError> {
        match &source.vendor_task_id {
            Some(id) => Ok((id.clone(), SourceDelivery::VendorTask)),
            None => Ok((self.upload(source).await?, SourceDelivery::Upload)),
        }
    }

    /// Create a task on a source: by its own task id when a Tripo job on this
    /// account made it, else, or when Tripo no longer has that task, from an
    /// uploaded file. Answers the new task's id with the `input` that worked.
    async fn create_from(
        &self,
        endpoint: &str,
        what: &str,
        source: &SourceInput,
        body: impl Fn(&str) -> Value,
    ) -> Result<(String, String, SourceDelivery), ProviderError> {
        let (mut input, mut delivery) = self.input(source).await?;
        let mut created = self.call(self.request(Method::POST, endpoint)?.json(&body(&input)), what, true).await;
        if matches!((&created, &delivery), (Err(e), SourceDelivery::VendorTask) if refuses_the_task(e)) {
            tracing::info!(task = %input, "tripo no longer has the source's task; uploading the file");
            (input, delivery) = (self.upload(source).await?, SourceDelivery::Upload);
            created = self.call(self.request(Method::POST, endpoint)?.json(&body(&input)), what, true).await;
        }
        Ok((Self::task_id(&created?, what)?, input, delivery))
    }

    /// Upload a reference image and answer what a request names it by.
    async fn upload_image(&self, image: &MaterializedRef) -> Result<String, ProviderError> {
        use base64::Engine;
        let decoded;
        let bytes: &[u8] = match &image.form {
            MaterializedRefForm::Url(url) => return Ok(url.clone()),
            MaterializedRefForm::Base64(b64) => {
                decoded = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| ProviderError::InvalidRequest(format!("the {} image is not base64: {e}", image.role)))?;
                &decoded
            }
            MaterializedRefForm::MultipartField { bytes, .. } => bytes,
        };
        self.upload_bytes(bytes, crate::providers::image::tripo::upload_ext(bytes)?).await
    }

    /// The request's `extra`, less anything this adapter fills itself.
    fn add_extras(body: &mut Value, model: &ModelSchema, extras: &Model3dExtras) {
        for (key, value) in crate::providers::extra_fields(extras.extra.as_ref(), |_| false) {
            if RESERVED.contains(&key.as_str()) {
                tracing::warn!(model = %model.id, field = %key, "tripo: ignoring an extra field that would override a canonical param");
            } else {
                body[key.as_str()] = value.clone();
            }
        }
    }

    /// `POST /v3/generation/{text,image,multiview}-to-model`. Views go by name;
    /// a lone front view is one image ("at least 2 images are required").
    async fn submit_generation(
        &self,
        model: &ModelSchema,
        version: &'static str,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(why));
        let refs = &materialized.refs;
        let has_prompt = !base.prompt.trim().is_empty();
        // Everything Tripo would only refuse, before an image is uploaded.
        if refs.is_empty() && !has_prompt {
            return refuse("text-to-3D needs a prompt; send one, or a reference image".into());
        }
        if !refs.is_empty() && has_prompt {
            if base.strict {
                return refuse(format!("'{}' takes a prompt or an image, not both; leave the prompt out", model.id));
            }
            tracing::warn!(model = %model.id, "tripo: dropping a prompt the image endpoints have no field for");
        }
        let view = |name: &str| refs.iter().find(|r| r.role.strip_prefix("view-") == Some(name));
        let views = refs.iter().filter(|r| r.role.starts_with("view-")).count();
        if views > 0 {
            if views != refs.len() {
                return refuse("send an init image (image-to-3D) or view-* images (multiview-to-3D), not both".into());
            }
            if view("front").is_none() {
                return refuse("multiview-to-3D needs a view-front image".into());
            }
            if let Some(other) = refs.iter().find(|r| !VIEWS.iter().any(|v| r.role.strip_prefix("view-") == Some(*v))) {
                return refuse(format!("'{}' takes no {} image", model.id, other.role));
            }
        }

        let mut body = json!({ "model": crate::providers::wire_model(self.config.as_ref(), &model.id, version) });
        let endpoint = match refs.as_slice() {
            [] => {
                body["prompt"] = json!(base.prompt);
                "text-to-model"
            }
            [one] => {
                body["input"] = json!(self.upload_image(one).await?);
                "image-to-model"
            }
            _ => {
                let mut inputs = Vec::new();
                for name in VIEWS {
                    if let Some(image) = view(name) {
                        inputs.push(json!({ name: self.upload_image(image).await? }));
                    }
                }
                body["inputs"] = json!(inputs);
                "multiview-to-model"
            }
        };
        // Both go out as the quote reads them: "When `pbr` is set to `true`,
        // `texture` will be automatically forced to `true`."
        if let Some(texture) = super::bool_or_default(model, "texture", extras.texture) {
            body["texture"] = json!(texture);
        }
        if let Some(pbr) = super::bool_or_default(model, "pbr", extras.pbr) {
            body["pbr"] = json!(pbr);
        }
        if let Some(faces) = super::int_or_default(model, "target_polycount", extras.target_polycount) {
            body["face_limit"] = json!(faces);
        }
        if let Some(seed) = base.seed {
            body["model_seed"] = json!(seed);
        }
        Self::add_extras(&mut body, model, extras);
        let created = self.call(self.request(Method::POST, &format!("generation/{endpoint}"))?.json(&body), endpoint, true).await?;
        let task = Self::task_id(&created, endpoint)?;
        Ok(Self::handle(model, task))
    }

    /// `POST /v3/models/texture`: the source painted from a prompt, a `style`
    /// image, or a prompt in the style of one.
    async fn submit_texture(
        &self,
        model: &ModelSchema,
        version: &'static str,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        let has_prompt = !base.prompt.trim().is_empty();
        let style = match materialized.refs.iter().find(|r| r.role == "style") {
            Some(image) => {
                let sent = self.upload_image(image).await?;
                Some(if matches!(image.form, MaterializedRefForm::Url(_)) { json!({ "url": sent }) } else { json!({ "file_token": sent }) })
            }
            None => None,
        };
        // "`text` / `image` / `images` are mutually exclusive — use exactly one
        // (`style_image` may accompany `text`)."
        let guidance = match (has_prompt, style) {
            (true, None) => json!({ "text": base.prompt }),
            (true, Some(style)) => json!({ "text": base.prompt, "style_image": style }),
            (false, Some(image)) => json!({ "image": image }),
            (false, None) => {
                return Err(ProviderError::InvalidRequest(format!("'{}' paints from a prompt, a style image, or both; send one", model.id)));
            }
        };
        let mut body = json!({ "model": crate::providers::wire_model(self.config.as_ref(), &model.id, version), "texture_prompt": guidance });
        if let Some(pbr) = super::bool_or_default(model, "pbr", extras.pbr) {
            body["pbr"] = json!(pbr);
        }
        if let Some(seed) = base.seed {
            body["texture_seed"] = json!(seed);
        }
        Self::add_extras(&mut body, model, extras);
        let (task, _, delivery) = self
            .create_from("models/texture", "texture", source, |input| {
                let mut body = body.clone();
                body["input"] = json!(input);
                body
            })
            .await?;
        source.record(delivery);
        Ok(Self::handle(model, task))
    }

    /// A created task, as every poll reads it.
    fn handle(model: &ModelSchema, task: String) -> Model3dGenerationHandle {
        Model3dGenerationHandle {
            provider_job_id: task.clone(),
            provider: "tripo".to_string(),
            model: model.id.clone(),
            stage_context: Some(json!({ "task_id": task })),
        }
    }

    /// One container from Tripo, which emits glb or fbx; litegen derives the
    /// rest. Its own fbx when one was promised and `format_source` lets the
    /// vendor make it (`asks_vendor_for`); with `format_source: glb`, its glb.
    fn out_format(extras: &Model3dExtras) -> &'static str {
        if extras
            .output_formats
            .iter()
            .any(|f| f.eq_ignore_ascii_case("fbx") && crate::proxy::model3d_convert::asks_vendor_for(f, extras.format_source))
        {
            "fbx"
        } else {
            "glb"
        }
    }

    /// Retarget presets onto a Tripo rig: `POST /v3/animations/retarget`.
    async fn submit_retarget(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Model3dGenerationHandle, ProviderError> {
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        let input = source.vendor_task_id.clone().ok_or_else(|| {
            ProviderError::InvalidRequest("Tripo retargets only onto a rig it made on this account; rig with tripo/rig first".into())
        })?;
        let presets = extras
            .animations
            .iter()
            .map(|c| c.preset.clone().ok_or_else(|| ProviderError::InvalidRequest(format!("clip '{}': Tripo makes no motion from a prompt", c.name))))
            .collect::<Result<Vec<_>, _>>()?;
        if presets.is_empty() || presets.len() > MAX_RETARGET_CLIPS {
            return Err(ProviderError::InvalidRequest(format!(
                "Tripo retargets 1 to {MAX_RETARGET_CLIPS} presets per call; {} asked",
                presets.len()
            )));
        }
        // Always glb: an fbx litegen reads keeps one take, so Tripo's own fbx
        // of several clips would fail delivery after Tripo billed it; every
        // promised container is derived from the glb (3D doc §3C).
        let mut body = json!({ "input": input, "animations": presets, "out_format": "glb" });
        // One flag for the whole call: it keeps every clip in place, so it is
        // sent only when every clip asks. Otherwise litegen holds the ones
        // that do (`model3d_deliver`).
        if extras.animations.iter().all(|c| c.in_place == Some(true)) {
            body["animate_in_place"] = json!(true);
        }
        let created = self
            .call(self.request(Method::POST, "animations/retarget")?.json(&body), "retarget", true)
            .await?;
        let task = Self::task_id(&created, "retarget")?;
        source.record(SourceDelivery::VendorTask);
        Ok(Self::handle(model, task))
    }

    /// Download a result file Tripo names, with no key, SSRF-checked and capped.
    pub(crate) async fn fetch(&self, url: &str) -> Result<(Vec<u8>, String), AssetError> {
        super::download::fetch_asset(&self.asset_client, url, self.max_asset_bytes, self.public_assets_only, "tripo").await
    }

    /// [`fetch`](Self::fetch), or for a job that keeps nothing (`links_only`)
    /// only a check of the link, under the same rules.
    async fn fetch_or_check(&self, url: &str, links_only: bool) -> Result<super::download::Fetched, AssetError> {
        super::download::fetch_or_check(&self.asset_client, url, self.max_asset_bytes, self.public_assets_only, "tripo", links_only).await
    }

    /// How often a task is polled while a call waits on it.
    pub(crate) fn poll_interval(&self) -> Duration {
        self.check_interval
    }

    /// For tests whose stand-in Tripo runs on loopback: downloads allowed
    /// there, and polls without a real wait.
    #[cfg(test)]
    pub(crate) fn on_loopback_for_tests(&mut self) {
        self.public_assets_only = false;
        self.check_interval = Duration::from_millis(5);
    }

    /// For the poller's and the router's tests: a Tripo on a wiremock server
    /// whose rig task `rig-1` has finished, with its mesh at
    /// `/files/rigged.glb` ([`Self::rig_downloads_for_tests`] counts them).
    #[cfg(test)]
    pub(crate) async fn finished_rig_for_tests() -> (wiremock::MockServer, Self) {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let task = json!({ "code": 0, "data": {
            "task_id": "rig-1", "status": "success", "progress": 100,
            "output": { "model_url": format!("{}/files/rigged.glb", server.uri()) },
        }});
        Mock::given(method("GET")).and(path("/v3/tasks/rig-1")).respond_with(ResponseTemplate::new(200).set_body_json(task)).mount(&server).await;
        let mesh = crate::providers::model3d::glb::generate_cube_glb("a rig");
        Mock::given(method("GET")).and(path("/files/rigged.glb")).respond_with(ResponseTemplate::new(200).set_body_bytes(mesh)).mount(&server).await;
        let mut p = Self::new();
        p.configure(ProviderInstanceConfig {
            api_keys: vec![ApiKeyEntry { key: "tsk_pooled".into(), weight: 1, label: None }],
            api_base: Some(format!("{}/v3", server.uri())),
            ..Default::default()
        });
        p.on_loopback_for_tests();
        (server, p)
    }

    /// How often the mesh of [`Self::finished_rig_for_tests`] was downloaded.
    #[cfg(test)]
    pub(crate) async fn rig_downloads_for_tests(server: &wiremock::MockServer) -> usize {
        server.received_requests().await.unwrap().iter().filter(|r| r.url.path() == "/files/rigged.glb").count()
    }

    /// The `Range` header of each request for the mesh of
    /// [`Self::finished_rig_for_tests`]: `bytes=0-0` for a link check, `None`
    /// for a download.
    #[cfg(test)]
    pub(crate) async fn rig_ranges_for_tests(server: &wiremock::MockServer) -> Vec<Option<String>> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/files/rigged.glb")
            .map(|r| r.headers.get("range").and_then(|v| v.to_str().ok()).map(str::to_string))
            .collect()
    }

    fn served(model: &ModelSchema) -> Result<(), ProviderError> {
        if MODELS.contains(&model.id.as_str()) {
            Ok(())
        } else {
            Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "tripo".into() })
        }
    }
}

#[async_trait]
impl Model3dProvider for TripoModel3dProvider {
    fn name(&self) -> &str {
        "tripo"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        // Guarded: `ApiKeyPool::shared` panics on an empty list, and the
        // registry builds every provider once with a default config.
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

    /// Tripo's free rig-check. Its verdict decides whether the billed rig
    /// runs: a mesh it cannot rig, or reads as another skeleton than the one
    /// asked for, is refused `not_riggable`. The upload (or chained task id)
    /// and the skeleton it found carry over to the submit. Generation and
    /// texture have no check to run.
    async fn preflight(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Preflight, ProviderError> {
        Self::served(model)?;
        if !matches!(model.id.as_str(), "tripo/rig" | "tripo/animate") {
            return Ok(Preflight::Proceed { context: None });
        }
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        if model.id == "tripo/animate" {
            // Retarget takes nothing but the task id of a rig Tripo made.
            return Ok(match source.vendor_task_id {
                Some(_) => Preflight::Proceed { context: None },
                None => Preflight::Refuse {
                    code: "source_not_chainable",
                    message: "Tripo retargets only onto a rig it made on this Tripo account: send a tripo/rig generation's id".into(),
                },
            });
        }
        let (task, input, delivery) = self.create_from("animations/rig-check", "rig-check", source, |input| json!({ "input": input })).await?;
        let started = Instant::now();
        loop {
            let t = self.call(self.request(Method::GET, &format!("tasks/{task}"))?, "rig-check poll", false).await?;
            match t["status"].as_str().unwrap_or("") {
                "success" => {
                    let found = t["output"]["rig_type"].as_str().unwrap_or("").to_string();
                    if t["output"]["riggable"].as_bool() != Some(true) {
                        return Ok(Preflight::Refuse {
                            code: "not_riggable",
                            message: "Tripo's rig-check says this mesh cannot be rigged".into(),
                        });
                    }
                    // rig-check never reports `others`, so `other` is never
                    // contradicted.
                    if let Some(want) = extras.skeleton.as_deref().filter(|w| *w != "other") {
                        if !found.is_empty() && rig_type(want) != Some(found.as_str()) {
                            return Ok(Preflight::Refuse {
                                code: "not_riggable",
                                message: format!(
                                    "Tripo's rig-check reads this mesh as a {} skeleton, not the {want} asked for",
                                    skeleton_of(&found)
                                ),
                            });
                        }
                    }
                    let delivery = match delivery {
                        SourceDelivery::VendorTask => "vendor_task",
                        _ => "upload",
                    };
                    return Ok(Preflight::Proceed {
                        context: Some(json!({ "input": input, "delivery": delivery, "rig_type": found })),
                    });
                }
                "failed" | "banned" | "expired" => {
                    return Ok(Preflight::Refuse {
                        code: "not_riggable",
                        message: format!("Tripo's rig-check failed: {}", task_error(&t)),
                    });
                }
                "cancelled" => {
                    return Err(ProviderError::RequestFailed {
                        message: "tripo rig-check was cancelled".into(),
                        status_code: None,
                        provider_error: Some(t),
                        retryable: true,
                    });
                }
                _ => {}
            }
            if started.elapsed() >= CHECK_BUDGET {
                return Err(ProviderError::RequestFailed {
                    message: format!("tripo rig-check did not finish within {}s", CHECK_BUDGET.as_secs()),
                    status_code: None,
                    provider_error: None,
                    retryable: true,
                });
            }
            tokio::time::sleep(self.check_interval).await;
        }
    }

    /// Submit the job: the row's generation, texture or retarget, or the rig
    /// itself (`POST /v3/animations/rig`).
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        Self::served(model)?;
        if let Some(version) = version(GENERATORS, &model.id) {
            return self.submit_generation(model, version, base, extras, materialized).await;
        }
        if let Some(version) = version(TEXTURERS, &model.id) {
            return self.submit_texture(model, version, base, extras, materialized).await;
        }
        if model.id == "tripo/animate" {
            return self.submit_retarget(model, extras).await;
        }
        let source = extras
            .source
            .as_ref()
            .ok_or_else(|| ProviderError::InvalidRequest(format!("'{}' needs a source_model", model.id)))?;
        let pre = extras.preflight.clone().unwrap_or(Value::Null);
        // The requested skeleton, else what rig-check found, else Tripo's own
        // default (biped).
        let rig = match extras.skeleton.as_deref() {
            Some(s) => rig_type(s).ok_or_else(|| ProviderError::InvalidRequest(format!("skeleton '{s}' has no Tripo rig_type")))?,
            None => pre["rig_type"].as_str().and_then(|found| rig_type(skeleton_of(found))).unwrap_or("biped"),
        };
        let naming = extras.joint_naming.as_deref().unwrap_or("vendor");
        let spec = spec(naming);
        if naming != "vendor" && (rig != "biped" || spec.is_none()) {
            return Err(ProviderError::InvalidRequest(format!(
                "joint_naming '{naming}' applies to humanoid rigs only: Tripo's spec \"only takes effect when rig_type is biped\""
            )));
        }
        let (input, delivery) = match (pre["input"].as_str(), pre["delivery"].as_str()) {
            (Some(i), Some("vendor_task")) => (i.to_string(), SourceDelivery::VendorTask),
            (Some(i), Some(_)) => (i.to_string(), SourceDelivery::Upload),
            _ => self.input(source).await?,
        };
        let mut body = json!({ "input": input, "model": rig_model(rig), "rig_type": rig, "out_format": Self::out_format(extras) });
        if let Some(s) = spec {
            body["spec"] = json!(s);
        }
        let created = self
            .call(self.request(Method::POST, "animations/rig")?.json(&body), "rig", true)
            .await?;
        let task = Self::task_id(&created, "rig")?;
        source.record(delivery);
        Ok(Self::handle(model, task))
    }

    /// `GET /v3/tasks/{task_id}`; on success, download `output.model_url`
    /// (a temporary signed URL) in the same call.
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
        let task = handle
            .stage_context
            .as_ref()
            .and_then(|c| c["task_id"].as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(&handle.provider_job_id)
            .to_string();
        let t = self.call(self.request(Method::GET, &format!("tasks/{task}"))?, "poll", false).await?;
        let meta: HashMap<String, Value> =
            HashMap::from([("provider".to_string(), json!("tripo")), ("task_id".to_string(), json!(task))]);
        let progress = t["progress"].as_u64().map(|p| p.min(100) as u8);
        let status = t["status"].as_str().unwrap_or("");
        match status {
            "queued" => Ok(poll(GenerationStatus::Pending, progress.unwrap_or(0), None, Vec::new(), meta)),
            "success" => {
                if t["output"]["model_url"].as_str().filter(|u| !u.is_empty()).is_none() {
                    return Ok(poll(GenerationStatus::Failed, 100, Some("tripo finished without a model_url".into()), Vec::new(), meta));
                }
                let answer = gate.ask().await;
                let t = match answer {
                    crate::providers::Fetch::StandAside => {
                        let mut aside = poll(GenerationStatus::Completed, 100, None, Vec::new(), meta);
                        crate::proxy::model3d_deliver::stand_aside(&mut aside);
                        return Ok(aside);
                    }
                    crate::providers::Fetch::Go { waited } | crate::providers::Fetch::LinksOnly { waited }
                        if waited >= crate::providers::REFRESH_LINKS_AFTER =>
                    {
                        let again = self.call(self.request(Method::GET, &format!("tasks/{task}"))?, "poll", false).await?;
                        let fresh = again["status"].as_str() == Some("success")
                            && again["output"]["model_url"].as_str().is_some_and(|u| !u.is_empty());
                        if fresh { again } else { t }
                    }
                    crate::providers::Fetch::Go { .. } | crate::providers::Fetch::LinksOnly { .. } => t,
                };
                // Keeping nothing, the links are handed out: each is checked, no file is downloaded.
                let links_only = matches!(answer, crate::providers::Fetch::LinksOnly { .. });
                let url = t["output"]["model_url"].as_str().unwrap_or_default();
                let mesh = match self.fetch_or_check(url, links_only).await {
                    Ok(v) => v,
                    Err(AssetError::Transient(e)) => return Err(e),
                    Err(AssetError::Gone(why)) => {
                        return Ok(poll(GenerationStatus::Failed, 100, Some(format!("tripo model could not be downloaded: {why}")), Vec::new(), meta))
                    }
                };
                let format = format_of(url);
                let content_type = crate::store::model3d_content_type(&format, &mesh.content_type).to_string();
                let mut files = vec![Model3dFile {
                    kind: Model3dAssetKind::Mesh,
                    format,
                    content_type,
                    bytes: mesh.bytes,
                    polycount: None,
                    width: None,
                    height: None,
                    manifest: None,
                    source_url: Some(url.to_string()),
                    size_bytes: mesh.size_bytes,
                }];
                // A preview is a courtesy: one that will not download never
                // fails a good mesh.
                if let Some(img) = t["output"]["rendered_image_url"].as_str().filter(|u| !u.is_empty()) {
                    match self.fetch_or_check(img, links_only).await {
                        Ok(preview) => files.push(Model3dFile {
                            kind: Model3dAssetKind::Preview,
                            format: format_of(img),
                            content_type: preview.content_type,
                            bytes: preview.bytes,
                            polycount: None,
                            width: None,
                            height: None,
                            manifest: None,
                            source_url: Some(img.to_string()),
                            size_bytes: preview.size_bytes,
                        }),
                        Err(_) => tracing::warn!(task = %task, "tripo preview could not be downloaded; skipped"),
                    }
                }
                Ok(poll(GenerationStatus::Completed, 100, None, files, meta))
            }
            "failed" => Ok(poll(GenerationStatus::Failed, 100, Some(format!("tripo task failed: {}", task_error(&t))), Vec::new(), meta)),
            "cancelled" => Ok(poll(GenerationStatus::Failed, 100, Some("tripo task was cancelled".into()), Vec::new(), meta)),
            "banned" | "expired" => Ok(poll(GenerationStatus::Failed, 100, Some(format!("tripo task {status}: {}", task_error(&t))), Vec::new(), meta)),
            // `unknown` is Tripo's own word for a status it can't tell yet:
            // asked again, like `queued` and `running`.
            "running" | "unknown" => Ok(poll(GenerationStatus::Processing, progress.unwrap_or(50), None, Vec::new(), meta)),
            other => Ok(poll(
                GenerationStatus::Failed,
                0,
                Some(crate::providers::video::unknown_state_message("tripo", Some(other).filter(|s| !s.is_empty()))),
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
    use crate::providers::{SourceDelivery, SourceInput};
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm};
    use wiremock::matchers::{body_json, body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    fn ref_schema(id: &str) -> ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).unwrap().get(id).unwrap().clone()
    }

    fn provider(server: &MockServer) -> TripoModel3dProvider {
        let mut p = TripoModel3dProvider::new();
        p.configure(ProviderInstanceConfig {
            api_key: String::new(),
            api_keys: vec![ApiKeyEntry { key: "tsk_pooled".into(), weight: 1, label: None }],
            api_base: Some(format!("{}/v3", server.uri())),
            ..Default::default()
        });
        p.public_assets_only = false;
        p.check_interval = Duration::from_millis(5);
        p
    }

    fn base() -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: String::new(), model: "tripo/rig".into(), n: 1, negative_prompt: None, seed: None,
            reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn source(vendor_task_id: Option<&str>) -> SourceInput {
        SourceInput {
            bytes: crate::providers::model3d::glb::generate_cube_glb("a knight"),
            format: "glb".into(),
            sha256: "00".into(),
            facts: crate::proxy::model3d_source::SourceFacts { triangles: 12, skinned: false, textured: false },
            vendor_task_id: vendor_task_id.map(str::to_string),
            front: None,
            joint_naming: None,
            delivered: Default::default(),
        }
    }

    fn extras(formats: &[&str], skeleton: Option<&str>, naming: Option<&str>, src: SourceInput) -> Model3dExtras {
        Model3dExtras {
            output_formats: formats.iter().map(|f| f.to_string()).collect(),
            texture: None, pbr: None, target_polycount: None, symmetry: None, topology: None, rig: None,
            skeleton: skeleton.map(str::to_string),
            joint_naming: naming.map(str::to_string),
            height_m: None,
            extra: None,
            source: Some(src),
            animations: Vec::new(), fps: None,
            preflight: None, fbx_color_space: None, fbx_light_units: None, usd_light_units: None, dae_morphs: None, usdz_root: None, usd_clips: None, format_source: None,output_packages: None, ktx2_textures: None,
            texture_resolution: None, keep_uvs: None,
            ground: None, center: None,
        }
    }

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() }
    }

    fn ok(data: Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": data }))
    }

    async fn mount_upload(server: &MockServer, token: &str) {
        Mock::given(method("POST"))
            .and(path("/v3/files"))
            .and(header("authorization", "Bearer tsk_pooled"))
            .respond_with(ok(json!({ "file_token": token })))
            .mount(server)
            .await;
    }

    async fn mount_task(server: &MockServer, id: &str, data: Value) {
        Mock::given(method("GET"))
            .and(path(format!("/v3/tasks/{id}")))
            .and(header("authorization", "Bearer tsk_pooled"))
            .respond_with(ok(data))
            .mount(server)
            .await;
    }

    async fn mount_check(server: &MockServer, input: &str, riggable: bool, rig_type: &str) {
        Mock::given(method("POST"))
            .and(path("/v3/animations/rig-check"))
            .and(body_json(json!({ "input": input })))
            .respond_with(ok(json!({ "task_id": "chk-1" })))
            .mount(server)
            .await;
        mount_task(server, "chk-1", json!({
            "task_id": "chk-1", "type": "animate_prerigcheck", "status": "success", "progress": 100,
            "output": { "riggable": riggable, "rig_type": rig_type },
        })).await;
    }

    async fn received(server: &MockServer, at: &str) -> Vec<Request> {
        server.received_requests().await.unwrap().into_iter().filter(|r| r.url.path() == at).collect()
    }

    // ─── Preflight: rig-check (free) ────────────────────────────────────────
    // @see <https://developers.tripo3d.ai/en/docs/animations-rig-check>

    #[tokio::test]
    async fn the_preflight_uploads_the_source_and_asks_rig_check() {
        let server = MockServer::start().await;
        mount_upload(&server, "file_abc").await;
        mount_check(&server, "file_abc", true, "biped").await;
        let p = provider(&server);
        let x = extras(&["glb"], None, None, source(None));
        let verdict = p.preflight(&ref_schema("tripo/rig"), &x).await.unwrap();
        let Preflight::Proceed { context: Some(ctx) } = verdict else { panic!("{verdict:?}") };
        assert_eq!(ctx["input"], "file_abc");
        assert_eq!(ctx["delivery"], "upload");
        assert_eq!(ctx["rig_type"], "biped", "what rig-check found");
        let upload = &received(&server, "/v3/files").await[0];
        let body = String::from_utf8_lossy(&upload.body);
        assert!(body.contains("name=\"file\"") && body.contains("filename=\"source.glb\""), "multipart field `file`: {body}");
    }

    #[tokio::test]
    async fn a_source_rig_check_refuses_is_not_riggable() {
        let server = MockServer::start().await;
        mount_upload(&server, "file_abc").await;
        mount_check(&server, "file_abc", false, "biped").await;
        let verdict = provider(&server).preflight(&ref_schema("tripo/rig"), &extras(&["glb"], None, None, source(None))).await.unwrap();
        assert!(matches!(&verdict, Preflight::Refuse { code: "not_riggable", .. }), "{verdict:?}");
        assert!(received(&server, "/v3/animations/rig").await.is_empty(), "nothing billed");
    }

    #[tokio::test]
    async fn a_skeleton_rig_check_did_not_find_is_not_riggable() {
        let server = MockServer::start().await;
        mount_upload(&server, "file_abc").await;
        mount_check(&server, "file_abc", true, "quadruped").await;
        let verdict = provider(&server)
            .preflight(&ref_schema("tripo/rig"), &extras(&["glb"], Some("humanoid"), None, source(None)))
            .await
            .unwrap();
        let Preflight::Refuse { code, message } = verdict else { panic!("{verdict:?}") };
        assert_eq!(code, "not_riggable");
        assert!(message.contains("quadruped") && message.contains("humanoid"), "{message}");
    }

    #[tokio::test]
    async fn a_chained_source_goes_to_tripo_by_its_own_task_id() {
        let server = MockServer::start().await;
        mount_check(&server, "tripo-gen-1", true, "biped").await;
        let verdict = provider(&server)
            .preflight(&ref_schema("tripo/rig"), &extras(&["glb"], None, None, source(Some("tripo-gen-1"))))
            .await
            .unwrap();
        let Preflight::Proceed { context: Some(ctx) } = verdict else { panic!("{verdict:?}") };
        assert_eq!((ctx["input"].as_str(), ctx["delivery"].as_str()), (Some("tripo-gen-1"), Some("vendor_task")));
        assert!(received(&server, "/v3/files").await.is_empty(), "no upload");
    }

    // ─── Rig: the billed call ───────────────────────────────────────────────
    // @see <https://developers.tripo3d.ai/en/docs/animations-rig>

    async fn submit(server: &MockServer, x: Model3dExtras, preflight: Value) -> (Model3dGenerationHandle, Value, Model3dExtras) {
        Mock::given(method("POST"))
            .and(path("/v3/animations/rig"))
            .and(header("authorization", "Bearer tsk_pooled"))
            .respond_with(ok(json!({ "task_id": "rig-1" })))
            .mount(server)
            .await;
        let mut x = x;
        x.preflight = Some(preflight);
        let h = provider(server).generate(&ref_schema("tripo/rig"), &base(), &x, &no_refs()).await.unwrap();
        let sent = received(server, "/v3/animations/rig").await;
        assert_eq!(sent.len(), 1);
        (h, serde_json::from_slice(&sent[0].body).unwrap(), x)
    }

    #[tokio::test]
    async fn a_humanoid_rig_asks_for_v3_and_the_requested_naming() {
        let server = MockServer::start().await;
        let (h, body, x) = submit(
            &server,
            extras(&["glb"], Some("humanoid"), Some("vrm"), source(None)),
            json!({ "input": "file_abc", "delivery": "upload", "rig_type": "biped" }),
        ).await;
        assert_eq!(body, json!({ "input": "file_abc", "model": "v3.0-20260909", "rig_type": "biped", "spec": "vrm", "out_format": "glb" }));
        assert_eq!(h.provider_job_id, "rig-1");
        assert_eq!(h.stage_context, Some(json!({ "task_id": "rig-1" })));
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::Upload));
    }

    #[tokio::test]
    async fn vendor_naming_sends_no_spec_and_a_creature_asks_for_v2_5() {
        let server = MockServer::start().await;
        let (_, body, _) = submit(
            &server,
            extras(&["glb"], Some("quadruped"), None, source(None)),
            json!({ "input": "file_abc", "delivery": "upload", "rig_type": "quadruped" }),
        ).await;
        assert_eq!(body, json!({ "input": "file_abc", "model": "v2.5-20260210", "rig_type": "quadruped", "out_format": "glb" }));
    }

    #[tokio::test]
    async fn an_omitted_skeleton_rigs_what_rig_check_found() {
        let server = MockServer::start().await;
        let (_, body, x) = submit(
            &server,
            extras(&["glb"], None, None, source(Some("tripo-gen-1"))),
            json!({ "input": "tripo-gen-1", "delivery": "vendor_task", "rig_type": "avian" }),
        ).await;
        assert_eq!(body["rig_type"], "avian");
        assert_eq!(body["input"], "tripo-gen-1");
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::VendorTask));
    }

    #[tokio::test]
    async fn an_fbx_promise_asks_tripo_for_its_own_fbx() {
        let server = MockServer::start().await;
        let (_, body, _) = submit(
            &server,
            extras(&["glb", "fbx"], Some("humanoid"), None, source(None)),
            json!({ "input": "file_abc", "delivery": "upload", "rig_type": "biped" }),
        ).await;
        assert_eq!(body["out_format"], "fbx");
    }

    /// `format_source: glb` wants the fbx litegen makes from Tripo's glb, as
    /// every 3D adapter reads it (`asks_vendor_for`): Tripo is asked for its
    /// glb, not its own fbx.
    #[tokio::test]
    async fn an_fbx_made_from_the_glb_asks_tripo_for_its_glb() {
        let server = MockServer::start().await;
        let mut x = extras(&["glb", "fbx"], Some("humanoid"), None, source(None));
        x.format_source = Some(Model3dFormatSource::Glb);
        let (_, body, _) = submit(&server, x, json!({ "input": "file_abc", "delivery": "upload", "rig_type": "biped" })).await;
        assert_eq!(body["out_format"], "glb", "{body}");
    }

    #[tokio::test]
    async fn joint_naming_on_a_creature_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let mut x = extras(&["glb"], Some("quadruped"), Some("vrm"), source(None));
        x.preflight = Some(json!({ "input": "file_abc", "delivery": "upload", "rig_type": "quadruped" }));
        let err = provider(&server).generate(&ref_schema("tripo/rig"), &base(), &x, &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("humanoid")), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn tripos_error_envelope_reaches_the_caller() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v3/animations/rig"))
            .respond_with(ResponseTemplate::new(403).set_body_json(json!({
                "code": 2010, "status": "error", "message": "your credits are insufficient",
                "suggestion": "top up", "request_id": "req_1",
            })))
            .mount(&server)
            .await;
        let mut x = extras(&["glb"], None, None, source(None));
        x.preflight = Some(json!({ "input": "file_abc", "delivery": "upload", "rig_type": "biped" }));
        let err = provider(&server).generate(&ref_schema("tripo/rig"), &base(), &x, &no_refs()).await.unwrap_err();
        assert!(!err.is_retryable(), "{err:?}");
        assert!(err.to_string().contains("your credits are insufficient") && err.to_string().contains("2010"), "{err}");

        let busy = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v3/animations/rig"))
            .respond_with(ResponseTemplate::new(429).set_body_json(json!({ "code": 2000, "message": "concurrency limit" })))
            .mount(&busy)
            .await;
        let err = provider(&busy).generate(&ref_schema("tripo/rig"), &base(), &x, &no_refs()).await.unwrap_err();
        assert!(err.is_retryable(), "a 429 was refused, not accepted: {err:?}");
    }

    // ─── Retarget: animations on a Tripo rig ────────────────────────────────
    // @see <https://developers.tripo3d.ai/en/docs/animations-retarget>

    fn clips(specs: &[(&str, &str, Option<bool>)]) -> Vec<crate::providers::AnimationClip> {
        specs
            .iter()
            .map(|(name, preset, in_place)| crate::providers::AnimationClip {
                name: name.to_string(),
                preset: Some(preset.to_string()),
                prompt: None,
                duration_s: None,
                in_place: *in_place,
                loop_requested: None,
            })
            .collect()
    }

    fn animate_extras(chained: Option<&str>, clips: Vec<crate::providers::AnimationClip>) -> Model3dExtras {
        let mut x = extras(&["glb"], None, None, source(chained));
        x.animations = clips;
        x
    }

    async fn retarget(server: &MockServer, x: &Model3dExtras) -> (Model3dGenerationHandle, Value) {
        Mock::given(method("POST"))
            .and(path("/v3/animations/retarget"))
            .and(header("authorization", "Bearer tsk_pooled"))
            .respond_with(ok(json!({ "task_id": "anim-1" })))
            .mount(server)
            .await;
        let h = provider(server).generate(&ref_schema("tripo/animate"), &base(), x, &no_refs()).await.unwrap();
        let sent = received(server, "/v3/animations/retarget").await;
        assert_eq!(sent.len(), 1);
        (h, serde_json::from_slice(&sent[0].body).unwrap())
    }

    #[tokio::test]
    async fn a_retarget_sends_the_rigs_task_id_its_presets_and_tripos_in_place_flag() {
        let server = MockServer::start().await;
        let x = animate_extras(Some("rig-task-9"), clips(&[("walk", "preset:walk", Some(true)), ("idle", "preset:idle", Some(true))]));
        let (h, body) = retarget(&server, &x).await;
        assert_eq!(body, json!({
            "input": "rig-task-9",
            "animations": ["preset:walk", "preset:idle"],
            "out_format": "glb",
            "animate_in_place": true,
        }));
        assert_eq!(h.stage_context, Some(json!({ "task_id": "anim-1" })));
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::VendorTask));
    }

    /// 3D doc §3C: the promised containers are derived from the one file
    /// Tripo returns. An FBX litegen reads keeps one take, so a retarget of
    /// several clips asks for Tripo's glb — every clip in it — and the fbx
    /// is derived from it; asked for Tripo's own fbx, the delivery's clip
    /// count fails after Tripo has billed.
    #[tokio::test]
    async fn a_retarget_is_asked_for_tripos_glb_even_when_an_fbx_is_promised() {
        let server = MockServer::start().await;
        let mut x = animate_extras(Some("rig-task-9"), clips(&[("walk", "preset:walk", None), ("run", "preset:run", None)]));
        x.output_formats = vec!["fbx".into()];
        let (_, body) = retarget(&server, &x).await;
        assert_eq!(body["out_format"], "glb", "{body}");
    }

    #[tokio::test]
    async fn clips_that_differ_on_in_place_leave_it_to_litegen() {
        let server = MockServer::start().await;
        let x = animate_extras(Some("rig-task-9"), clips(&[("walk", "preset:walk", Some(true)), ("run", "preset:run", Some(false))]));
        let (_, body) = retarget(&server, &x).await;
        assert!(body.get("animate_in_place").is_none(), "one flag cannot serve both: {body}");
    }

    #[tokio::test]
    async fn a_source_tripo_did_not_rig_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let x = animate_extras(None, clips(&[("walk", "preset:walk", None)]));
        let verdict = provider(&server).preflight(&ref_schema("tripo/animate"), &x).await.unwrap();
        let Preflight::Refuse { code, message } = verdict else { panic!("{verdict:?}") };
        assert_eq!(code, "source_not_chainable");
        assert!(message.contains("tripo/rig"), "{message}");
        assert!(server.received_requests().await.unwrap().is_empty());
        let chained = animate_extras(Some("rig-task-9"), clips(&[("walk", "preset:walk", None)]));
        assert!(matches!(provider(&server).preflight(&ref_schema("tripo/animate"), &chained).await.unwrap(), Preflight::Proceed { .. }));
    }

    // ─── Poll ───────────────────────────────────────────────────────────────
    // @see <https://developers.tripo3d.ai/en/docs/task-query>

    fn rig_handle() -> Model3dGenerationHandle {
        Model3dGenerationHandle {
            provider_job_id: "rig-1".into(),
            provider: "tripo".into(),
            model: "tripo/rig".into(),
            stage_context: Some(json!({ "task_id": "rig-1" })),
        }
    }

    #[tokio::test]
    async fn a_finished_rig_is_downloaded_and_tagged() {
        let server = MockServer::start().await;
        let rig = crate::providers::model3d::humanoid::rigged_humanoid_glb(&crate::providers::model3d::humanoid::MOCK_JOINTS);
        Mock::given(method("GET"))
            .and(path("/cdn/rigged.glb"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(rig.clone()))
            .mount(&server)
            .await;
        mount_task(&server, "rig-1", json!({
            "task_id": "rig-1", "type": "animate_rig", "status": "success", "progress": 100,
            "output": { "model_url": format!("{}/cdn/rigged.glb?Expires=1", server.uri()) },
        })).await;
        let done = provider(&server).poll_status(&rig_handle()).await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
        assert_eq!(done.files.len(), 1);
        let f = &done.files[0];
        assert_eq!((f.kind, f.format.as_str(), f.content_type.as_str()), (Model3dAssetKind::Mesh, "glb", "model/gltf-binary"));
        assert_eq!(f.bytes, rig);
        assert_eq!(f.source_url.as_deref(), Some(format!("{}/cdn/rigged.glb?Expires=1", server.uri()).as_str()), "the URL it came from");
        let cdn = received(&server, "/cdn/rigged.glb").await;
        assert!(cdn[0].headers.get("authorization").is_none(), "no key to the CDN");
    }

    /// A delivery gate that always says another observer delivers.
    struct Refuse;

    #[async_trait]
    impl crate::providers::FetchGate for Refuse {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::StandAside
        }
    }

    /// A delivery gate that says go after an 11 s wait for a slot.
    struct SlowGo;

    #[async_trait]
    impl crate::providers::FetchGate for SlowGo {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::Go { waited: Duration::from_secs(11) }
        }
    }

    /// Review 2026-11-11 P5: an observer that does not deliver the job
    /// downloads neither the mesh nor the preview.
    #[tokio::test]
    async fn a_gate_that_says_stand_aside_downloads_nothing() {
        let server = MockServer::start().await;
        for at in ["/cdn/rigged.glb", "/cdn/preview.png"] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec())).mount(&server).await;
        }
        mount_task(&server, "rig-1", json!({
            "task_id": "rig-1", "status": "success", "progress": 100,
            "output": { "model_url": format!("{}/cdn/rigged.glb", server.uri()), "rendered_image_url": format!("{}/cdn/preview.png", server.uri()) },
        })).await;
        let r = provider(&server).poll_status_gated(&rig_handle(), &Refuse).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Processing);
        assert!(r.files.is_empty() && r.error.is_none() && r.progress < 100, "{:?} {:?} {}", r.files.len(), r.error, r.progress);
        assert!(received(&server, "/cdn/rigged.glb").await.is_empty(), "no mesh download");
        assert!(received(&server, "/cdn/preview.png").await.is_empty(), "no preview download");
    }

    /// Review 2026-11-11 P5: Tripo's links are signed and expire, so an
    /// observer that waited long for the delivery reads the task again and
    /// downloads the fresh link, not the one it first saw.
    #[tokio::test]
    async fn links_are_read_again_after_a_long_wait_for_the_delivery() {
        let server = MockServer::start().await;
        let rig = crate::providers::model3d::glb::generate_cube_glb("a rig");
        Mock::given(method("GET")).and(path("/cdn/old.glb")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
        Mock::given(method("GET")).and(path("/cdn/new.glb")).respond_with(ResponseTemplate::new(200).set_body_bytes(rig.clone())).mount(&server).await;
        let task = |at: &str| json!({ "task_id": "rig-1", "status": "success", "progress": 100, "output": { "model_url": format!("{}{at}", server.uri()) } });
        Mock::given(method("GET")).and(path("/v3/tasks/rig-1")).respond_with(ok(task("/cdn/old.glb"))).up_to_n_times(1).mount(&server).await;
        Mock::given(method("GET")).and(path("/v3/tasks/rig-1")).respond_with(ok(task("/cdn/new.glb"))).mount(&server).await;

        let r = provider(&server).poll_status_gated(&rig_handle(), &SlowGo).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!(r.files[0].bytes, rig);
        assert_eq!(r.files[0].source_url.as_deref(), Some(format!("{}/cdn/new.glb", server.uri()).as_str()));
        assert!(received(&server, "/cdn/old.glb").await.is_empty(), "the stale link was not tried");
        assert_eq!(received(&server, "/v3/tasks/rig-1").await.len(), 2, "the task was read again");
    }

    /// A delivery gate for a job that keeps nothing: check the links, after
    /// waiting this long for the right to.
    struct LinksOnly(Duration);

    #[async_trait]
    impl crate::providers::FetchGate for LinksOnly {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::LinksOnly { waited: self.0 }
        }
    }

    /// Mount `at` answering a one-byte range with `size` as the file's
    /// total, as object storage does.
    async fn mount_range(server: &MockServer, at: &str, size: u64, content_type: &str) {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("range", "bytes=0-0"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", format!("bytes 0-0/{size}"))
                    .insert_header("content-type", content_type)
                    .set_body_bytes(b"x".to_vec()),
            )
            .mount(server)
            .await;
    }

    /// Each file request the vendor's CDN saw: its method and Range header.
    async fn cdn_requests(server: &MockServer) -> Vec<(String, Option<String>)> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|q| q.url.path().starts_with("/cdn/"))
            .map(|q| (q.method.to_string(), q.headers.get("range").and_then(|v| v.to_str().ok()).map(str::to_string)))
            .collect()
    }

    /// Keeping nothing, the caller gets Tripo's own links: the adapter checks
    /// each one with a one-byte GET and downloads neither file, and each
    /// file's size comes from its check.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_each_link_and_downloads_nothing() {
        let server = MockServer::start().await;
        mount_range(&server, "/cdn/rigged.glb", 7_340_032, "model/gltf-binary").await;
        // A plain GET would download the mesh whole.
        Mock::given(method("GET"))
            .and(path("/cdn/rigged.glb"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; 4 << 20]))
            .mount(&server)
            .await;
        // The preview's host ignores the range and sends the whole file.
        Mock::given(method("GET"))
            .and(path("/cdn/preview.webp"))
            .respond_with(ResponseTemplate::new(200).insert_header("content-type", "image/webp").set_body_bytes(vec![0u8; 4 << 20]))
            .mount(&server)
            .await;
        mount_task(&server, "rig-1", json!({
            "task_id": "rig-1", "status": "success", "progress": 100,
            "output": {
                "model_url": format!("{}/cdn/rigged.glb?Expires=1", server.uri()),
                "rendered_image_url": format!("{}/cdn/preview.webp", server.uri()),
            },
        })).await;
        let r = provider(&server).poll_status_gated(&rig_handle(), &LinksOnly(Duration::ZERO)).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        let files: Vec<(Model3dAssetKind, String, Option<u64>, usize)> =
            r.files.iter().map(|f| (f.kind, f.source_url.clone().unwrap_or_default(), f.size_bytes, f.bytes.len())).collect();
        assert_eq!(
            files,
            [
                (Model3dAssetKind::Mesh, format!("{}/cdn/rigged.glb?Expires=1", server.uri()), Some(7_340_032), 0),
                (Model3dAssetKind::Preview, format!("{}/cdn/preview.webp", server.uri()), Some(4 << 20), 0),
            ],
            "each vendor link with its size, and no bytes"
        );
        let one_byte = ("GET".to_string(), Some("bytes=0-0".to_string()));
        assert_eq!(cdn_requests(&server).await, [one_byte.clone(), one_byte], "one one-byte GET per file");
    }

    /// Keeping nothing changes no outcome: a mesh whose link is dead fails
    /// the job, as one that will not download does, and a passing failure
    /// is asked again at the next poll.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_fails_when_its_mesh_link_is_dead() {
        for (status, retried) in [(404, false), (503, true)] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).and(path("/cdn/rigged.glb")).respond_with(ResponseTemplate::new(status)).mount(&server).await;
            mount_task(&server, "rig-1", json!({
                "task_id": "rig-1", "status": "success", "progress": 100,
                "output": { "model_url": format!("{}/cdn/rigged.glb", server.uri()) },
            })).await;
            let r = provider(&server).poll_status_gated(&rig_handle(), &LinksOnly(Duration::ZERO)).await;
            if retried {
                assert!(r.unwrap_err().is_retryable(), "{status}");
            } else {
                let r = r.unwrap();
                assert_eq!(r.status, GenerationStatus::Failed, "{status}");
                assert!(r.error.as_deref().is_some_and(|e| e.contains("could not be downloaded")), "{:?}", r.error);
            }
        }
    }

    /// A preview whose link is dead is left out, as one that will not
    /// download is: it never fails a good mesh.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_skips_a_preview_whose_link_is_dead() {
        let server = MockServer::start().await;
        mount_range(&server, "/cdn/rigged.glb", 1_000, "model/gltf-binary").await;
        Mock::given(method("GET")).and(path("/cdn/preview.webp")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        mount_task(&server, "rig-1", json!({
            "task_id": "rig-1", "status": "success", "progress": 100,
            "output": {
                "model_url": format!("{}/cdn/rigged.glb", server.uri()),
                "rendered_image_url": format!("{}/cdn/preview.webp", server.uri()),
            },
        })).await;
        let r = provider(&server).poll_status_gated(&rig_handle(), &LinksOnly(Duration::ZERO)).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!(r.files.iter().map(|f| f.kind).collect::<Vec<_>>(), [Model3dAssetKind::Mesh]);
    }

    /// Keeping nothing, the links themselves are the answer, so an observer
    /// that waited long for the delivery reads the task again and checks
    /// (and hands out) the fresh link, not the one it first saw.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_fresh_links_after_a_long_wait() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/cdn/old.glb")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
        mount_range(&server, "/cdn/new.glb", 2_048, "model/gltf-binary").await;
        let task = |at: &str| json!({ "task_id": "rig-1", "status": "success", "progress": 100, "output": { "model_url": format!("{}{at}", server.uri()) } });
        Mock::given(method("GET")).and(path("/v3/tasks/rig-1")).respond_with(ok(task("/cdn/old.glb"))).up_to_n_times(1).mount(&server).await;
        Mock::given(method("GET")).and(path("/v3/tasks/rig-1")).respond_with(ok(task("/cdn/new.glb"))).mount(&server).await;

        let r = provider(&server).poll_status_gated(&rig_handle(), &LinksOnly(Duration::from_secs(11))).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!(r.files[0].source_url.as_deref(), Some(format!("{}/cdn/new.glb", server.uri()).as_str()));
        assert_eq!(r.files[0].size_bytes, Some(2_048));
        assert!(received(&server, "/cdn/old.glb").await.is_empty(), "the stale link was not handed out");
    }

    #[tokio::test]
    async fn every_task_status_is_mapped() {
        for (status, extra, expect) in [
            ("queued", json!({}), GenerationStatus::Pending),
            ("running", json!({}), GenerationStatus::Processing),
            ("unknown", json!({}), GenerationStatus::Processing),
            ("failed", json!({ "error_code": 2008, "error_message": "content policy" }), GenerationStatus::Failed),
            ("cancelled", json!({}), GenerationStatus::Failed),
            ("banned", json!({}), GenerationStatus::Failed),
            ("expired", json!({}), GenerationStatus::Failed),
            ("success", json!({ "output": {} }), GenerationStatus::Failed),
        ] {
            let server = MockServer::start().await;
            let mut data = json!({ "task_id": "rig-1", "status": status, "progress": 40 });
            if let Value::Object(m) = extra {
                for (k, v) in m {
                    data[k] = v;
                }
            }
            mount_task(&server, "rig-1", data).await;
            let r = provider(&server).poll_status(&rig_handle()).await.unwrap();
            assert_eq!(r.status, expect, "{status}");
            if expect == GenerationStatus::Failed {
                assert!(r.error.as_deref().is_some_and(|e| !e.is_empty()), "{status}: a reason");
            }
            if status == "failed" {
                assert!(r.error.as_deref().unwrap().contains("content policy"), "{:?}", r.error);
            }
            if status == "running" {
                assert_eq!(r.progress, 40);
            }
        }
    }

    #[tokio::test]
    async fn a_poll_tripo_cannot_answer_yet_is_retried_and_a_lost_task_is_not() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v3/tasks/rig-1"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        assert!(provider(&server).poll_status(&rig_handle()).await.unwrap_err().is_retryable());
        let gone = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v3/tasks/rig-1"))
            .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "code": 2001, "message": "task not found" })))
            .mount(&gone)
            .await;
        assert!(!provider(&gone).poll_status(&rig_handle()).await.unwrap_err().is_retryable());
    }

    // ─── Catalog ↔ adapter ──────────────────────────────────────────────────

    #[test]
    fn every_tripo_row_is_served_here_and_every_model_here_is_in_the_catalog() {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let catalog = crate::capabilities::CapabilityRegistry::from_dir(&p).unwrap();
        let rows: Vec<String> = catalog
            .for_provider("tripo")
            .filter(|m| m.media_type == crate::capabilities::MediaType::Model3d)
            .map(|m| m.id.clone())
            .collect();
        let mut sorted_rows = rows.clone();
        sorted_rows.sort();
        let mut served: Vec<String> = MODELS.iter().map(|m| m.to_string()).collect();
        served.sort();
        assert_eq!(sorted_rows, served);
    }

    #[test]
    fn credentials_satisfy_the_bearer_scheme() {
        let mut p = TripoModel3dProvider::new();
        p.configure(ProviderInstanceConfig { credentials: ProviderCredentials { api_key: Some("tsk_1".into()), ..Default::default() }, ..Default::default() });
        assert!(p.is_configured());
        let mut empty = TripoModel3dProvider::new();
        empty.configure(ProviderInstanceConfig::default());
        assert!(!empty.is_configured());
    }

    // ─── Generation ─────────────────────────────────────────────────────────
    // @see <https://developers.tripo3d.ai/en/docs/generation-text-to-model/standard>
    // @see <https://developers.tripo3d.ai/en/docs/generation-image-to-model/p>
    // @see <https://developers.tripo3d.ai/en/docs/generation-multiview-to-model/standard>

    /// A PNG that says which image it is, so an upload can be told apart.
    fn png(mark: &str) -> Vec<u8> {
        [b"\x89PNG\r\n\x1a\n".as_slice(), mark.as_bytes()].concat()
    }

    fn refs(roles: &[&str]) -> MaterializedRequest {
        use base64::Engine;
        MaterializedRequest {
            refs: roles
                .iter()
                .map(|r| MaterializedRef {
                    role: r.to_string(),
                    form: MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(png(r))),
                    time_s: None,
                })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// Upload each image under a token named for its role.
    async fn mount_uploads(server: &MockServer, roles: &[&str]) {
        for role in roles {
            let mark = png(role);
            Mock::given(method("POST"))
                .and(path("/v3/files"))
                .and(move |r: &Request| r.body.windows(mark.len()).any(|w| w == mark))
                .respond_with(ok(json!({ "file_token": format!("tok-{role}") })))
                .mount(server)
                .await;
        }
    }

    /// The body Tripo receives at `at` for one request on `id`.
    async fn created(id: &str, at: &str, prompt: &str, seed: Option<i64>, x: &Model3dExtras, roles: &[&str]) -> Value {
        let server = MockServer::start().await;
        mount_uploads(&server, roles).await;
        Mock::given(method("POST")).and(path(at.to_string())).respond_with(ok(json!({ "task_id": "gen-1" }))).mount(&server).await;
        let b = BaseGenerationRequest { prompt: prompt.into(), model: id.into(), seed, ..base() };
        let h = provider(&server).generate(&ref_schema(id), &b, x, &refs(roles)).await.unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(h.provider_job_id, "gen-1");
        assert_eq!(h.stage_context, Some(json!({ "task_id": "gen-1" })), "polled like a rig");
        let sent = received(&server, at).await;
        assert_eq!(sent.len(), 1);
        serde_json::from_slice(&sent[0].body).unwrap()
    }

    #[tokio::test]
    async fn each_mode_goes_to_its_own_endpoint_with_the_rows_model_version() {
        let x = Model3dExtras::for_formats(&["glb"]);
        let body = created("tripo/h3.5", "/v3/generation/text-to-model", "a small house", Some(7), &x, &[]).await;
        assert_eq!(
            body,
            json!({ "model": "v3.5-20261108", "prompt": "a small house", "texture": true, "pbr": true, "face_limit": 2_000_000, "model_seed": 7 }),
            "left to itself H3.5 can make more faces than litegen reads"
        );
        // "When `pbr` is set to `true`, `texture` will be automatically forced to
        // `true`": only both off is untextured, so a texture switched off alone
        // goes out beside the row's pbr, as the quote charges it.
        let x = Model3dExtras { texture: Some(false), ..Model3dExtras::for_formats(&["glb"]) };
        let body = created("tripo/h3.5", "/v3/generation/text-to-model", "a small house", None, &x, &[]).await;
        assert_eq!((&body["texture"], &body["pbr"]), (&json!(false), &json!(true)));
        let x = Model3dExtras {
            texture: Some(false), pbr: Some(false), target_polycount: Some(40_000),
            extra: Some(json!({ "geometry_quality": "detailed", "model": "v3.0-20250812" })),
            ..Model3dExtras::for_formats(&["glb"])
        };
        let body = created("tripo/h3.5", "/v3/generation/image-to-model", "", None, &x, &["init"]).await;
        assert_eq!(
            body,
            json!({ "model": "v3.5-20261108", "input": "tok-init", "texture": false, "pbr": false, "face_limit": 40_000, "geometry_quality": "detailed" }),
            "an extra never replaces the model litegen quoted"
        );
        let x = Model3dExtras::for_formats(&["glb"]);
        for (id, version) in [("tripo/h3.1", "v3.1-20260211"), ("tripo/p2", "P2-20260801"), ("tripo/p1", "P1-20260311")] {
            let body = created(id, "/v3/generation/multiview-to-model", "", None, &x, &["view-back", "view-front"]).await;
            assert_eq!(
                body,
                json!({ "model": version, "inputs": [{ "front": "tok-view-front" }, { "back": "tok-view-back" }], "texture": true, "pbr": true }),
                "{id}: a view not sent is left out"
            );
            let body = created(id, "/v3/generation/image-to-model", "", None, &x, &["view-front"]).await;
            assert_eq!(body["input"], "tok-view-front", "{id}: \"at least 2 images are required\" for multiview, so one is an image");
        }
    }

    #[tokio::test]
    async fn what_tripo_would_only_refuse_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let p = provider(&server);
        let x = Model3dExtras::for_formats(&["glb"]);
        let schema = ref_schema("tripo/h3.5");
        for (prompt, roles, word) in [("", vec![], "prompt"), ("make it blue", vec!["init"], "prompt"), ("", vec!["view-left", "view-back"], "view-front")] {
            let b = BaseGenerationRequest { prompt: prompt.into(), model: "tripo/h3.5".into(), ..base() };
            let err = p.generate(&schema, &b, &x, &refs(&roles)).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains(word)), "{prompt:?} {roles:?}: {err}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
        // `strict: false`: the image is made, without the prompt Tripo has no field for.
        mount_uploads(&server, &["init"]).await;
        Mock::given(method("POST")).and(path("/v3/generation/image-to-model")).respond_with(ok(json!({ "task_id": "gen-1" }))).mount(&server).await;
        let b = BaseGenerationRequest { prompt: "make it blue".into(), model: "tripo/h3.5".into(), strict: false, ..base() };
        p.generate(&schema, &b, &x, &refs(&["init"])).await.unwrap();
        let sent = received(&server, "/v3/generation/image-to-model").await;
        assert!(serde_json::from_slice::<Value>(&sent[0].body).unwrap().get("prompt").is_none());
    }

    // ─── Texture ────────────────────────────────────────────────────────────
    // @see <https://developers.tripo3d.ai/en/docs/models-texture>

    fn paint(chained: Option<&str>) -> Model3dExtras {
        Model3dExtras { source: Some(source(chained)), ..Model3dExtras::for_formats(&["glb"]) }
    }

    #[tokio::test]
    async fn a_texture_request_paints_from_a_prompt_a_style_image_or_both() {
        let at = "/v3/models/texture";
        let x = Model3dExtras { pbr: Some(false), extra: Some(json!({ "texture_quality": "detailed" })), ..paint(Some("gen-9")) };
        let body = created("tripo/texture", at, "worn leather", Some(5), &x, &[]).await;
        assert_eq!(
            body,
            json!({ "input": "gen-9", "model": "v3.5-20260815", "texture_prompt": { "text": "worn leather" }, "pbr": false, "texture_seed": 5, "texture_quality": "detailed" })
        );
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::VendorTask));

        let body = created("tripo/texture", at, "", None, &paint(Some("gen-9")), &["style"]).await;
        assert_eq!(body["texture_prompt"], json!({ "image": { "file_token": "tok-style" } }), "a style alone is the reference image");
        let body = created("tripo/texture-s1", at, "cyberpunk", None, &paint(Some("gen-9")), &["style"]).await;
        assert_eq!(body["model"], "S-v1.0-20261209");
        assert_eq!(body["texture_prompt"], json!({ "text": "cyberpunk", "style_image": { "file_token": "tok-style" } }));
        assert_eq!(body["pbr"], true);
    }

    /// Tripo keeps a task's files 7 days, then answers "HTTP 400 — Invalid
    /// source task or expired task output" (code 2006). Nothing was created,
    /// so the file litegen keeps goes instead — for the free rig-check too.
    #[tokio::test]
    async fn a_chained_source_tripo_no_longer_has_is_uploaded() {
        async fn mount(server: &MockServer, at: &str) {
            Mock::given(method("POST"))
                .and(path(at.to_string()))
                .and(body_partial_json(json!({ "input": "gen-old" })))
                .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "code": 2006, "status": "error", "message": "The task is invalid" })))
                .mount(server)
                .await;
            Mock::given(method("POST"))
                .and(path(at.to_string()))
                .and(body_partial_json(json!({ "input": "file_abc" })))
                .respond_with(ok(json!({ "task_id": "new-1" })))
                .mount(server)
                .await;
            mount_upload(server, "file_abc").await;
        }
        let server = MockServer::start().await;
        mount(&server, "/v3/models/texture").await;
        let x = paint(Some("gen-old"));
        let b = BaseGenerationRequest { prompt: "worn leather".into(), model: "tripo/texture".into(), ..base() };
        let h = provider(&server).generate(&ref_schema("tripo/texture"), &b, &x, &no_refs()).await.unwrap();
        assert_eq!(h.provider_job_id, "new-1");
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(SourceDelivery::Upload));

        let server = MockServer::start().await;
        mount(&server, "/v3/animations/rig-check").await;
        mount_task(&server, "new-1", json!({ "task_id": "new-1", "status": "success", "output": { "riggable": true, "rig_type": "biped" } })).await;
        let verdict = provider(&server).preflight(&ref_schema("tripo/rig"), &extras(&["glb"], None, None, source(Some("gen-old")))).await.unwrap();
        let Preflight::Proceed { context: Some(ctx) } = verdict else { panic!("{verdict:?}") };
        assert_eq!((ctx["input"].as_str(), ctx["delivery"].as_str()), (Some("file_abc"), Some("upload")), "the billed rig reuses the upload");

        // Another refusal is the caller's to read, and nothing is uploaded.
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v3/models/texture"))
            .respond_with(ResponseTemplate::new(403).set_body_json(json!({ "code": 2010, "message": "your credits are insufficient" })))
            .mount(&server)
            .await;
        let err = provider(&server).generate(&ref_schema("tripo/texture"), &b, &paint(Some("gen-9")), &no_refs()).await.unwrap_err();
        assert!(err.to_string().contains("insufficient"), "{err}");
        assert!(received(&server, "/v3/files").await.is_empty());
    }

    /// Both Tripo adapters check a key by asking for the account's balance. A
    /// 403 can be an empty account, and code 2010 says so: "HTTP 403 —
    /// Insufficient balance".
    /// @see <https://developers.tripo3d.ai/en/docs/account.md> (2026-12-23)
    /// @see <https://developers.tripo3d.ai/en/docs/error-handling.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_the_balance() {
        use crate::providers::key_check::testing::{answer, image, mesh, reads};
        use crate::providers::KeyVerdict::*;
        let balance = |credits: f64| json!({ "code": 0, "data": { "balance": credits, "frozen": 0.0, "currency": "USD" } });
        reads(
            &[image::<crate::providers::image::tripo::TripoImageProvider>(), mesh::<TripoModel3dProvider>()],
            "GET /account/balance",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, balance(10000.0)), Accepted, ""),
                (answer(200, balance(0.0)), Accepted, "no credit"),
                // What a made-up key got on 2026-12-23.
                (answer(401, json!({ "code": 2, "status": "error", "message": "Invalid API key", "suggestion": "Check if your credentials is valid" })), Refused, "Invalid API key"),
                (answer(403, json!({ "code": 2010, "status": "error", "message": "Insufficient balance" })), Accepted, "no credit: Insufficient balance"),
                (answer(200, json!({ "code": 1000, "message": "Unknown error on server side" })), Unknown, "Unknown error"),
            ],
        )
        .await;
    }
}
