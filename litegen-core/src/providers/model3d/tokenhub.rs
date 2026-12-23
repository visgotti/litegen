//! Tencent TokenHub 3D: Tencent's own mesh models ([`MODELS`]: Hy3D 3.6 and
//! its flash version, Hy3D PolyGen 3.0 and its flash version), under the key
//! and the API base of TokenHub's images and videos.
//!
//! ```text
//! POST {base}/api/3d/submit  {model, prompt | image_url | image_base64, …} → {"id", "status": "queued"}
//! POST {base}/api/3d/query   {model, id} → status, error, data: [the result's files]
//! ```
//!
//! `{base}` is `https://tokenhub.tencentmaas.com/v1`; `api_base` overrides it,
//! as it does for TokenHub's images and videos.
//!
//! # References (read 2026-12-23)
//!
//! - Hy3D 3.6, every field and the two calls:
//!   <https://cloud.tencent.com/document/product/1823/141364>
//! - Hy3D 3.6 flash: <https://cloud.tencent.com/document/product/1823/142355>
//! - PolyGen Image 3.0: <https://cloud.tencent.com/document/product/1823/141535>;
//!   its flash version: <https://cloud.tencent.com/document/product/1823/141651>
//! - Status — "completed：任务成功，failed：任务失败，in_progress：执行中，queued：等待中。"
//!   (every guide)
//! - Files — "默认返回 OBJ、GLB 格式（generate_type 选择 Geometry 时，默认返回 GLB 格式）…
//!   一次只能指定一种额外导出的目标格式，默认的基础格式文件仍会一并返回"; the OBJ is a zip
//!   ("type 为 obj 时实际下载 .zip"), so litegen makes its own from the GLB (Hy3D 3.6)
//! - Price — "1积分对应0.12元": <https://cloud.tencent.com/document/product/1823/130055>

use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::Duration;

use super::download::{AssetError, Fetched};
use crate::capabilities::{ModelSchema, ParamSpec};
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::image::tokenhub::{vendor_reason, TOKENHUB_API_BASE};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, HealthCheckResult, Model3dExtras, Model3dFile, Model3dGenerationHandle,
    Model3dGenerationPollResult, Model3dProvider, Preflight, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::{strip_data_prefix, MaterializedRefForm, MaterializedRequest};
use crate::proxy::model3d_convert::asks_vendor_for;
use crate::types::*;

/// Largest result pulled down: litegen's mesh reader refuses more anyway.
const MAX_ASSET_BYTES: u64 = crate::mesh::MAX_INPUT_BYTES as u64;

/// How a TokenHub 3D model takes its images and names its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Hy3D 3.6: text, one image, or views, of which the front is `image_url`
    /// and the others `multi_view_images`. `data[]` names each file's `type`.
    Hy3d,
    /// Hy3D 3.6 flash: the same, with the front among `multi_view_images`.
    Hy3dFlash,
    /// PolyGen Image 3.0: one image. `data[0]` has a link per container.
    Polygen,
}

/// The litegen models served here: id, TokenHub's `model`, kind. A test ties
/// them to `models/tokenhub.yaml`.
const MODELS: &[(&str, &str, Kind)] = &[
    ("tokenhub/hy-3d-3.6", "hy-3d-3.6", Kind::Hy3d),
    ("tokenhub/hy-3d-3.6-flash", "hy-3d-3.6-flash", Kind::Hy3dFlash),
    ("tokenhub/hy-3d-polygen-image-3.0", "hy-3d-polygen-image-3.0", Kind::Polygen),
    ("tokenhub/hy-3d-polygen-flash-image-3.0", "hy-3d-polygen-flash-image-3.0", Kind::Polygen),
];

/// The model behind a litegen id; `None` for one with no arm, which is refused
/// rather than billed as another model.
fn served(model_id: &str) -> Option<(&'static str, Kind)> {
    MODELS.iter().find(|(id, _, _)| *id == model_id).map(|(_, native, kind)| (*native, *kind))
}

/// litegen's name for each side a view shows, and TokenHub's `view_type`, in
/// the order they are sent. Both name the subject's own side: "视角：以物体自身朝向
/// 为准，例如面对镜头时，其左手侧在画面右侧，拍该侧即 left。"
/// @see <https://cloud.tencent.com/document/product/1823/141364> (2026-12-23)
const VIEWS: &[(&str, &str)] = &[
    ("front", "front"), ("back", "back"), ("left", "left"), ("right", "right"),
    ("top", "top"), ("bottom", "bottom"), ("front-left", "left_front"), ("front-right", "right_front"),
];

/// Body fields litegen sets itself; `extra` cannot replace them.
const OWNED_FIELDS: &[&str] = &[
    "model", "prompt", "image_url", "image_base64", "multi_view_images", "generate_type", "enable_pbr", "face_count", "tex_res",
    "result_format", "num_of_faces", "polygon_type",
];

/// Tencent's own fields that shape a texture: "Geometry 时 enable_pbr、seam_less、
/// tex_res、tex_fmt、bake_lighting、ao_strength 均不生效，传入后忽略。"
const TEXTURE_FIELDS: &[&str] = &["seam_less", "tex_fmt", "bake_lighting", "ao_strength"];

/// A reference as TokenHub takes it.
enum Image<'a> {
    /// A link it fetches.
    Url(&'a str),
    /// An upload, "须去掉 data:image/...base64前缀".
    Base64(&'a str),
}

fn image(form: &MaterializedRefForm) -> Option<Image<'_>> {
    match form {
        MaterializedRefForm::Url(u) if u.starts_with("data:") => Some(Image::Base64(strip_data_prefix(u))),
        MaterializedRefForm::Url(u) => Some(Image::Url(u)),
        MaterializedRefForm::Base64(b64) => Some(Image::Base64(b64)),
        MaterializedRefForm::MultipartField { .. } => None,
    }
}

/// Why a request's texture settings can't go together, if they can't: a white
/// model has no texture, and TokenHub would drop the setting without a word;
/// 8K textures as png can outgrow what litegen reads back.
fn texture_conflict(model: &ModelSchema, extras: &Model3dExtras) -> Option<String> {
    let extra = |k: &str| extras.extra.as_ref().and_then(|e| e.get(k)).filter(|v| !v.is_null());
    if extras.texture == Some(false) {
        let setting = if extras.pbr == Some(true) {
            "pbr"
        } else if extras.texture_resolution.is_some() {
            "texture_resolution"
        } else {
            TEXTURE_FIELDS.iter().copied().find(|k| extra(k).is_some())?
        };
        return Some(format!("{}: texture: false makes a white model, which has no texture for {setting} to set", model.id));
    }
    let png = extra("tex_fmt").is_some_and(|v| v == "png");
    (png && extras.texture_resolution == Some(8192))
        .then(|| format!("{}: 8K textures as png can outgrow the {} MiB litegen reads back; ask for jpeg or webp", model.id, MAX_ASSET_BYTES >> 20))
}

/// The container of Tencent's own to ask for beside the GLB: the first one
/// promised that its export should supply ("一次只能指定一种额外导出的目标格式").
fn extra_container(extras: &Model3dExtras) -> Option<&'static str> {
    extras
        .output_formats
        .iter()
        .filter(|f| asks_vendor_for(f, extras.format_source))
        .find_map(|f| ["fbx", "usdz"].into_iter().find(|own| own.eq_ignore_ascii_case(f)))
}

/// The files of a finished job litegen wants: (container, link), and the
/// link of its preview; or why the job failed.
type Links = (Vec<(String, String)>, Option<String>);

fn links(kind: Kind, answer: &Value, want: &[String]) -> Result<Links, String> {
    let data = answer["data"].as_array().map(Vec::as_slice).unwrap_or_default();
    let link = |v: &Value| v.as_str().filter(|u| !u.is_empty()).map(str::to_string);
    let of = |format: &str| match kind {
        Kind::Polygen => data.first().and_then(|d| link(&d[format!("{format}_url")])),
        _ => data.iter().find(|d| d["type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(format))).and_then(|d| link(&d["url"])),
    };
    let files: Vec<(String, String)> = want.iter().filter_map(|f| Some((f.clone(), of(f)?))).collect();
    if !files.iter().any(|(f, _)| f == "glb") {
        return Err("TokenHub 3D finished without a glb".into());
    }
    let preview = match kind {
        Kind::Polygen => data.first().and_then(|d| link(&d["image_url"])),
        _ => data.iter().find_map(|d| link(&d["preview_image_url"])),
    };
    Ok((files, preview))
}

fn poll(status: GenerationStatus, progress: u8, error: Option<String>, files: Vec<Model3dFile>, meta: HashMap<String, Value>) -> Model3dGenerationPollResult {
    Model3dGenerationPollResult { status, progress, files, error, metadata: meta, stage_context: None, next_stage: None }
}

fn file(kind: Model3dAssetKind, format: &str, url: String, got: Fetched) -> Model3dFile {
    Model3dFile {
        kind,
        format: format.to_string(),
        content_type: crate::store::model3d_content_type(format, &got.content_type).to_string(),
        bytes: got.bytes,
        polycount: None,
        width: None,
        height: None,
        manifest: None,
        source_url: Some(url),
        size_bytes: got.size_bytes,
    }
}

/// Tencent TokenHub's 3D models (see the module docs).
pub struct TokenHubModel3dProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
    /// Result downloads, following no redirects past the public-address check.
    asset_client: Client,
    /// Only the tests, whose mock vendor runs on loopback, turn it off.
    public_assets_only: bool,
}

impl Default for TokenHubModel3dProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TokenHubModel3dProvider {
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

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("tokenhub".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    /// `POST {base}/api/3d/{call}` with `body`. Only a connection that never
    /// opened is safe to send a submit again after (`resend` says a query is
    /// always safe).
    async fn call(&self, call: &str, body: &Value, resend: bool) -> Result<reqwest::Response, ProviderError> {
        let base = self.config.as_ref().and_then(|c| c.api_base.as_deref()).unwrap_or(TOKENHUB_API_BASE).trim_end_matches('/');
        let builder = self.client.post(format!("{base}/api/3d/{call}")).header("Content-Type", "application/json").json(body);
        let builder = crate::providers::auth::apply(&self.auth, &self.creds()?, builder)?;
        crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("TokenHub 3D {call} failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            retryable: resend || e.is_connect(),
        })
    }

    /// The state of a task: `POST {base}/api/3d/query {model, id}`.
    async fn query(&self, model: &str, task: &str) -> Result<Value, ProviderError> {
        let resp = self.call("query", &json!({ "model": model, "id": task }), true).await?;
        crate::providers::video::read_poll_json(resp, "tokenhub").await
    }

    /// Hy3D 3.6's request, and the containers to download when it is done.
    fn hy3d_body(
        model: &ModelSchema,
        kind: Kind,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
        body: &mut Map<String, Value>,
    ) -> Result<Vec<&'static str>, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        // An `init` image is the front view alone.
        let mut views: Vec<(usize, Image)> = Vec::new();
        for r in &materialized.refs {
            let side = r.role.strip_prefix("view-").unwrap_or("front");
            match (VIEWS.iter().position(|(ours, _)| *ours == side), image(&r.form)) {
                (Some(at), Some(image)) => views.push((at, image)),
                _ => return refuse(format!("takes no {} image", r.role)),
            }
        }
        views.sort_by_key(|(at, _)| *at);
        let prompt = base.prompt.trim();
        let has = |k: &str| extras.extra.as_ref().is_some_and(|e| e.get(k).is_some_and(|v| !v.is_null()));
        match views.as_slice() {
            [] if prompt.is_empty() => return refuse("text-to-3D needs a prompt; send one, or a reference image".into()),
            [] => {
                body.insert("prompt".into(), json!(prompt));
            }
            // "prompt 和 image_base64/image_url 不能同时存在".
            _ if !prompt.is_empty() => return refuse("send a prompt or images, not both".into()),
            // "仅文本输入支持 … 单图或多图输入不支持，传入时拒绝提交。"
            _ if has("style") => return refuse("extra.style goes with a prompt, not with images".into()),
            [(0, one)] => match one {
                Image::Url(url) => {
                    body.insert("image_url".into(), json!(url));
                }
                Image::Base64(b64) => {
                    body.insert("image_base64".into(), json!(b64));
                }
            },
            // "多图的时候需要同时传入 image_url，此时 image_url 为正视图"; "除正视图外，必须至少提供一个其他视角".
            [(0, front), ..] => {
                let mut list = Vec::new();
                for (at, view) in &views {
                    let Image::Url(url) = view else {
                        return refuse("TokenHub fetches each view by its link: send every view as a public image URL, not an upload".into());
                    };
                    if *at > 0 || kind == Kind::Hy3dFlash {
                        list.push(json!({ "view_type": VIEWS[*at].1, "view_image_url": url }));
                    }
                }
                if let (Kind::Hy3d, Image::Url(url)) = (kind, front) {
                    body.insert("image_url".into(), json!(url));
                }
                body.insert("multi_view_images".into(), Value::Array(list));
            }
            _ => return refuse("multiview-to-3D needs a view-front image".into()),
        }
        // "仅多图输入且 generate_type=Normal 时支持，Normal 模式下单图或文本输入不支持，传入时拒绝提交。"
        if has("ao_strength") && views.len() < 2 {
            return refuse("extra.ao_strength needs views besides the front".into());
        }
        if let Some(why) = texture_conflict(model, extras) {
            return Err(ProviderError::InvalidRequest(why));
        }
        let int_default = |param: &str| match model.params.get(param) {
            Some(ParamSpec::Int(s)) => s.default,
            _ => None,
        };
        let textured = extras.texture != Some(false);
        body.insert("generate_type".into(), json!(if textured { "Normal" } else { "Geometry" }));
        // Always sent: TokenHub's own default is 2,000,000 faces, more than
        // litegen reads back.
        if let Some(faces) = extras.target_polycount.map(i64::from).or_else(|| int_default("target_polycount")) {
            body.insert("face_count".into(), json!(faces));
        }
        if textured {
            if let Some(pbr) = extras.pbr {
                body.insert("enable_pbr".into(), json!(pbr));
            }
            // Always sent: the price depends on it. "支持 2k、4k、8k，默认 4k。"
            if let Some(pixels) = extras.texture_resolution.map(i64::from).or_else(|| int_default("texture_resolution")) {
                body.insert("tex_res".into(), json!(format!("{}k", pixels / 1024)));
            }
        }
        let own = extra_container(extras);
        if let Some(format) = own {
            body.insert("result_format".into(), json!(format.to_ascii_uppercase()));
        }
        Ok(std::iter::once("glb").chain(own).collect())
    }

    /// PolyGen's request, and the containers to download when it is done.
    fn polygen_body(
        model: &ModelSchema,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
        body: &mut Map<String, Value>,
    ) -> Result<Vec<&'static str>, ProviderError> {
        let Some(Image::Url(url)) = materialized.refs.first().and_then(|r| image(&r.form)) else {
            return Err(ProviderError::InvalidRequest(format!("{}: TokenHub fetches the image by its link: send one public image URL", model.id)));
        };
        body.insert("image_url".into(), json!(url));
        if let Some(faces) = extras.target_polycount {
            body.insert("num_of_faces".into(), json!(faces));
        }
        let quads = extras.topology.as_deref() == Some("quad");
        if let Some(topology) = extras.topology.as_deref() {
            body.insert("polygon_type".into(), json!(if topology == "quad" { "quadrilateral" } else { topology }));
        }
        // A job returns all three. "glb_url 为三角面，原生四边面请用 fbx_url 或 obj_url": an
        // obj litegen made from the glb would lose the quads.
        let asked = |f: &str| extras.output_formats.iter().any(|o| o.eq_ignore_ascii_case(f));
        let mut want = vec!["glb"];
        if asked("fbx") && asks_vendor_for("fbx", extras.format_source) {
            want.push("fbx");
        }
        if quads && asked("obj") && extras.format_source != Some(Model3dFormatSource::Glb) {
            want.push("obj");
        }
        Ok(want)
    }
}

#[async_trait]
impl Model3dProvider for TokenHubModel3dProvider {
    fn name(&self) -> &str {
        "tokenhub"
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

    /// Texture settings that can't go together are refused before the billed
    /// call. TokenHub has no free check to run.
    async fn preflight(&self, model: &ModelSchema, extras: &Model3dExtras) -> Result<Preflight, ProviderError> {
        Ok(match texture_conflict(model, extras) {
            Some(message) => Preflight::Refuse { code: "param_conflict", message },
            None => Preflight::Proceed { context: None },
        })
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let (native, kind) =
            served(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "tokenhub".into() })?;
        let native = crate::providers::wire_model(self.config.as_ref(), &model.id, native);
        let mut body: Map<String, Value> = crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        body.insert("model".into(), json!(native));
        let want = match kind {
            Kind::Polygen => Self::polygen_body(model, extras, materialized, &mut body)?,
            _ => Self::hy3d_body(model, kind, base, extras, materialized, &mut body)?,
        };
        let resp = self.call("submit", &Value::Object(body), false).await?;
        let answer = crate::providers::read_vendor_json(resp, "TokenHub").await?;
        let id = answer["id"].as_str().filter(|id| !id.is_empty() && answer["status"].as_str() != Some("failed"));
        let Some(id) = id else {
            let why = vendor_reason(&answer).unwrap_or_else(|| "the answer names no id".into());
            return Err(ProviderError::RequestFailed {
                message: format!("TokenHub {native} was not accepted: {why}"),
                status_code: None,
                provider_error: Some(answer),
                retryable: false,
            });
        };
        Ok(Model3dGenerationHandle {
            provider_job_id: id.to_string(),
            provider: "tokenhub".into(),
            model: model.id.clone(),
            stage_context: Some(json!({ "task_id": id, "model": native, "want": want })),
        })
    }

    async fn poll_status(&self, handle: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
        self.poll_status_gated(handle, &crate::providers::AlwaysFetch).await
    }

    /// On success, `gate` decides whether this observer downloads the
    /// result, or for a job that keeps nothing only checks its links; after a
    /// long wait for it, the task is queried again for links that have not
    /// expired.
    async fn poll_status_gated(
        &self,
        handle: &Model3dGenerationHandle,
        gate: &dyn crate::providers::FetchGate,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        use crate::providers::Fetch;
        let (native, kind) =
            served(&handle.model).ok_or_else(|| ProviderError::ModelNotSupported { model: handle.model.clone(), provider: "tokenhub".into() })?;
        let ctx = handle.stage_context.clone().unwrap_or(Value::Null);
        let task = ctx["task_id"].as_str().unwrap_or(&handle.provider_job_id).to_string();
        // The model the submit named (the operator may map it).
        let model = ctx["model"].as_str().unwrap_or(native).to_string();
        let want: Vec<String> = ctx["want"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_else(|| vec!["glb".to_string()]);
        let answer = self.query(&model, &task).await?;
        let mut meta: HashMap<String, Value> = HashMap::from([("provider".to_string(), json!("tokenhub")), ("task_id".to_string(), json!(task))]);
        // "result_credit_consumed | integer | 本次任务消耗的积分数量。"
        if let Some(credits) = answer["result_credit_consumed"].as_i64() {
            meta.insert("tokenhub_credits".to_string(), json!(credits));
        }
        let (mut files, mut preview) = match answer["status"].as_str() {
            Some("queued") => return Ok(poll(GenerationStatus::Pending, 0, None, Vec::new(), meta)),
            Some("in_progress") => return Ok(poll(GenerationStatus::Processing, 50, None, Vec::new(), meta)),
            Some("failed") => {
                let why = vendor_reason(&answer).unwrap_or_else(|| "no reason given".into());
                return Ok(poll(GenerationStatus::Failed, 100, Some(format!("TokenHub 3D task failed: {why}")), Vec::new(), meta));
            }
            Some("completed") => match links(kind, &answer, &want) {
                Ok(found) => found,
                Err(why) => return Ok(poll(GenerationStatus::Failed, 100, Some(why), Vec::new(), meta)),
            },
            other => {
                let why = crate::providers::video::unknown_state_message("tokenhub", other);
                return Ok(poll(GenerationStatus::Failed, 0, Some(why), Vec::new(), meta));
            }
        };
        // Keeping nothing, the links are handed out: each is checked, no file
        // is downloaded.
        let told = gate.ask().await;
        let links_only = matches!(told, Fetch::LinksOnly { .. });
        match told {
            Fetch::StandAside => {
                let mut aside = poll(GenerationStatus::Completed, 100, None, Vec::new(), meta);
                crate::proxy::model3d_deliver::stand_aside(&mut aside);
                return Ok(aside);
            }
            Fetch::Go { waited } | Fetch::LinksOnly { waited } if waited >= crate::providers::REFRESH_LINKS_AFTER => {
                let again = self.query(&model, &task).await?;
                if again["status"].as_str() == Some("completed") {
                    if let Ok(fresh) = links(kind, &again, &want) {
                        (files, preview) = fresh;
                    }
                }
            }
            Fetch::Go { .. } | Fetch::LinksOnly { .. } => {}
        }
        let fetch = |url: String| async move {
            let got = super::download::fetch_or_check(&self.asset_client, &url, MAX_ASSET_BYTES, self.public_assets_only, "tokenhub", links_only).await;
            (url, got)
        };
        let mut out = Vec::new();
        for (format, url) in files {
            match fetch(url).await {
                (url, Ok(got)) => out.push(file(Model3dAssetKind::Mesh, &format, url, got)),
                (_, Err(AssetError::Transient(e))) => return Err(e),
                (_, Err(AssetError::Gone(why))) if format == "glb" => {
                    let error = format!("TokenHub 3D glb could not be downloaded: {why}");
                    return Ok(poll(GenerationStatus::Failed, 100, Some(error), Vec::new(), meta));
                }
                // Litegen converts nothing for a job that keeps nothing: this
                // container can only be Tencent's own.
                (_, Err(AssetError::Gone(why))) if links_only => {
                    let error = format!(
                        "TokenHub 3D {format} could not be downloaded: {why}; this generation keeps nothing (keep_outputs: false), so litegen can't make it from the glb"
                    );
                    return Ok(poll(GenerationStatus::Failed, 100, Some(error), Vec::new(), meta));
                }
                (_, Err(AssetError::Gone(why))) => tracing::warn!(reason = %why, %format, "a TokenHub 3D file would not download; litegen makes it from the glb"),
            }
        }
        // A preview is a courtesy: one that will not download never fails a
        // good mesh.
        if let Some(url) = preview {
            match fetch(url).await {
                (url, Ok(got)) => out.push(file(Model3dAssetKind::Preview, "png", url, got)),
                (_, Err(_)) => tracing::warn!(task = %task, "a TokenHub 3D preview could not be downloaded; skipped"),
            }
        }
        Ok(poll(GenerationStatus::Completed, 100, None, out, meta))
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &Model3dGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, None))
    }

    /// TokenHub documents no free, read-only call to probe a key with, so this
    /// reports configuration only.
    async fn health_check(&self) -> HealthCheckResult {
        let healthy = self.is_configured();
        let message = if healthy { "TokenHub key configured (not probed: TokenHub has no free status call)" } else { "TokenHub not configured" };
        HealthCheckResult { healthy, message: message.into(), latency_ms: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::Fetch;
    use crate::proxy::materializer::{Cleanup, MaterializedRef};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const HY3D: &str = "tokenhub/hy-3d-3.6";
    const FLASH: &str = "tokenhub/hy-3d-3.6-flash";
    const POLYGEN: &str = "tokenhub/hy-3d-polygen-image-3.0";

    fn catalog() -> crate::capabilities::CapabilityRegistry {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).unwrap()
    }

    fn schema(id: &str) -> ModelSchema {
        catalog().get(id).unwrap_or_else(|| panic!("{id} is not in the catalog")).clone()
    }

    fn provider(server: &MockServer) -> TokenHubModel3dProvider {
        let mut p = TokenHubModel3dProvider::new();
        p.configure(ProviderInstanceConfig {
            api_keys: vec![ApiKeyEntry { key: "th-pooled".into(), weight: 1, label: None }],
            api_base: Some(format!("{}/v1", server.uri())),
            ..Default::default()
        });
        p.public_assets_only = false;
        p
    }

    fn base(model: &str, prompt: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.into(), model: model.into(), n: 1, negative_prompt: None, seed: None,
            reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn formats(formats: &[&str]) -> Model3dExtras {
        Model3dExtras::for_formats(formats)
    }

    fn with_extra(extra: Value) -> Model3dExtras {
        Model3dExtras { extra: Some(extra), ..formats(&["glb"]) }
    }

    /// Each role with the URL of its image; `data:` stands for an upload.
    fn images(refs: &[(&str, &str)]) -> MaterializedRequest {
        MaterializedRequest {
            refs: refs.iter().map(|(role, url)| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Url(url.to_string()), time_s: None }).collect(),
            cleanup: Cleanup::empty(),
        }
    }

    const UPLOAD: &str = "data:image/png;base64,iVBORw0KGgo=";

    /// A TokenHub that takes every 3D task.
    async fn accepting() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/api/3d/submit"))
            .and(header("authorization", "Bearer th-pooled"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "1472", "request_id": "r", "object": "3d_job", "status": "queued" })))
            .mount(&server)
            .await;
        server
    }

    async fn sent(server: &MockServer, at: &str) -> Vec<Value> {
        let all = server.received_requests().await.unwrap();
        all.iter().filter(|r| r.url.path() == at).map(|r| serde_json::from_slice(&r.body).unwrap()).collect()
    }

    /// Submit to a vendor that takes the task: the body it got, and the handle.
    async fn submitted(id: &str, prompt: &str, x: Model3dExtras, refs: MaterializedRequest) -> (Value, Model3dGenerationHandle) {
        let server = accepting().await;
        let h = provider(&server).generate(&schema(id), &base(id, prompt), &x, &refs).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_eq!((h.provider_job_id.as_str(), h.provider.as_str(), h.model.as_str()), ("1472", "tokenhub", id));
        let mut bodies = sent(&server, "/v1/api/3d/submit").await;
        assert_eq!(bodies.len(), 1);
        (bodies.remove(0), h)
    }

    /// Refused before anything reaches TokenHub, in words holding `words`.
    async fn refused(id: &str, prompt: &str, x: Model3dExtras, refs: MaterializedRequest, words: &str) {
        let server = MockServer::start().await;
        match provider(&server).generate(&schema(id), &base(id, prompt), &x, &refs).await {
            Err(ProviderError::InvalidRequest(m)) => assert!(m.starts_with(id) && m.contains(words), "{id}: {m}"),
            other => panic!("{id}: wanted a refusal naming {words:?}, got {other:?}"),
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "{id}: nothing is sent");
    }

    /// Text-to-3D: the prompt and every setting its price depends on, sent
    /// rather than left to TokenHub: textured ("默认 Normal"), a 4K texture
    /// ("默认 4k") and the row's face count (TokenHub's own default is 2,000,000,
    /// more than litegen reads back).
    /// @see <https://cloud.tencent.com/document/product/1823/141364> (2026-12-23)
    #[tokio::test]
    async fn text_to_3d_sends_the_settings_it_is_priced_at() {
        for id in [HY3D, FLASH] {
            let (body, h) = submitted(id, " a small cat ", formats(&["glb"]), images(&[])).await;
            assert_eq!(
                body,
                json!({ "model": id.trim_start_matches("tokenhub/"), "prompt": "a small cat", "generate_type": "Normal", "face_count": 500000, "tex_res": "4k" })
            );
            assert_eq!(h.stage_context.unwrap()["want"], json!(["glb"]));
        }
        let x = Model3dExtras { pbr: Some(true), target_polycount: Some(20_000), texture_resolution: Some(8192), ..formats(&["glb"]) };
        let (body, _) = submitted(HY3D, "a vase", x, images(&[])).await;
        assert_eq!((&body["enable_pbr"], &body["face_count"], &body["tex_res"]), (&json!(true), &json!(20000), &json!("8k")));
    }

    /// "Geometry：生成不带纹理的几何模型（白模）": no texture setting goes with it
    /// ("…均不生效，传入后忽略"), so one asked for beside it is refused, before the
    /// billed call too.
    #[tokio::test]
    async fn a_white_model_takes_no_texture_settings() {
        let white = || Model3dExtras { texture: Some(false), ..formats(&["glb"]) };
        let (body, _) = submitted(HY3D, "a vase", white(), images(&[])).await;
        assert_eq!(body, json!({ "model": "hy-3d-3.6", "prompt": "a vase", "generate_type": "Geometry", "face_count": 500000 }));
        for (x, words) in [
            (Model3dExtras { pbr: Some(true), ..white() }, "pbr"),
            (Model3dExtras { texture_resolution: Some(2048), ..white() }, "texture_resolution"),
            (Model3dExtras { extra: Some(json!({ "tex_fmt": "png" })), ..white() }, "tex_fmt"),
        ] {
            let p = TokenHubModel3dProvider::new();
            let verdict = p.preflight(&schema(HY3D), &x).await.unwrap();
            assert!(matches!(&verdict, Preflight::Refuse { code: "param_conflict", message } if message.contains(words)), "{verdict:?}");
            refused(HY3D, "a vase", x, images(&[]), words).await;
        }
        assert_eq!(TokenHubModel3dProvider::new().preflight(&schema(HY3D), &white()).await.unwrap(), Preflight::Proceed { context: None });
    }

    /// An 8K texture is 192 MiB of pixels, and a png keeps them all: beside the
    /// mesh, more than the 128 MiB litegen reads back, once the job is billed.
    /// So 8K goes as jpeg (TokenHub's default) or webp.
    #[tokio::test]
    async fn an_8k_texture_goes_as_jpeg_or_webp() {
        let at = |pixels: u32, fmt: &str| Model3dExtras { texture_resolution: Some(pixels), ..with_extra(json!({ "tex_fmt": fmt })) };
        let verdict = TokenHubModel3dProvider::new().preflight(&schema(HY3D), &at(8192, "png")).await.unwrap();
        assert!(matches!(&verdict, Preflight::Refuse { code: "param_conflict", message } if message.contains("8K")), "{verdict:?}");
        refused(HY3D, "a vase", at(8192, "png"), images(&[]), "jpeg or webp").await;
        for (pixels, fmt) in [(8192, "webp"), (4096, "png")] {
            let (body, _) = submitted(HY3D, "a vase", at(pixels, fmt), images(&[])).await;
            assert_eq!((&body["tex_res"], &body["tex_fmt"]), (&json!(format!("{}k", pixels / 1024)), &json!(fmt)));
        }
    }

    /// One image: a link as `image_url`, an upload as `image_base64` without its
    /// `data:` prefix ("image_base64 须去掉 data:image/...base64前缀"), never beside a
    /// prompt ("prompt 和 image_base64/image_url 不能同时存在"). A front view alone is
    /// one image too.
    #[tokio::test]
    async fn one_image_goes_as_a_link_or_as_raw_base64() {
        for id in [HY3D, FLASH] {
            let (body, _) = submitted(id, "", formats(&["glb"]), images(&[("init", "https://example.com/cup.png")])).await;
            assert_eq!(body["image_url"], "https://example.com/cup.png");
            assert!(body.get("prompt").is_none() && body.get("image_base64").is_none(), "{body}");
            let (body, _) = submitted(id, "", formats(&["glb"]), images(&[("view-front", UPLOAD)])).await;
            assert_eq!(body["image_base64"], "iVBORw0KGgo=");
            assert!(body.get("image_url").is_none() && body.get("multi_view_images").is_none(), "{body}");
            refused(id, "a cup", formats(&["glb"]), images(&[("init", UPLOAD)]), "a prompt or images, not both").await;
            refused(id, "  ", formats(&["glb"]), images(&[]), "a prompt").await;
        }
    }

    /// Views, each by its link: Hy3D 3.6's front is `image_url` ("多图的时候需要同时
    /// 传入 image_url，此时 image_url 为正视图"), flash's goes in the list with the
    /// others; "left_front：左前45°视图 right_front：右前45°视图". An upload has no link.
    #[tokio::test]
    async fn views_go_by_link_named_for_the_side_they_show() {
        let url = |side: &str| format!("https://example.com/{side}.png");
        let views = [("view-back", url("back")), ("view-front-left", url("fl")), ("view-front", url("front"))];
        let views: Vec<(&str, &str)> = views.iter().map(|(r, u)| (*r, u.as_str())).collect();
        let (body, _) = submitted(HY3D, "", formats(&["glb"]), images(&views)).await;
        assert_eq!(body["image_url"], url("front"));
        let sides = json!([{ "view_type": "back", "view_image_url": url("back") }, { "view_type": "left_front", "view_image_url": url("fl") }]);
        assert_eq!(body["multi_view_images"], sides);
        let (body, _) = submitted(FLASH, "", formats(&["glb"]), images(&views)).await;
        assert!(body.get("image_url").is_none(), "{body}");
        assert_eq!(body["multi_view_images"][0], json!({ "view_type": "front", "view_image_url": url("front") }));
        assert_eq!(body["multi_view_images"].as_array().map(Vec::len), Some(3));
        for id in [HY3D, FLASH] {
            refused(id, "", formats(&["glb"]), images(&[("view-front", UPLOAD), ("view-back", &url("back"))]), "public image URL").await;
            refused(id, "", formats(&["glb"]), images(&[("view-back", &url("back")), ("view-left", &url("left"))]), "view-front").await;
        }
    }

    /// "一次只能指定一种额外导出的目标格式，默认的基础格式文件仍会一并返回": Tencent's own
    /// fbx or usdz beside the GLB, the first one asked for; nothing extra for
    /// what litegen makes, or under `format_source: glb`.
    #[tokio::test]
    async fn one_container_of_tencents_own_is_asked_for_beside_the_glb() {
        let glb_only = Model3dExtras { format_source: Some(Model3dFormatSource::Glb), ..formats(&["fbx"]) };
        for (x, field, want) in [
            (formats(&["glb", "fbx"]), json!("FBX"), json!(["glb", "fbx"])),
            (formats(&["usdz", "fbx"]), json!("USDZ"), json!(["glb", "usdz"])),
            (formats(&["obj", "stl"]), Value::Null, json!(["glb"])),
            (glb_only, Value::Null, json!(["glb"])),
        ] {
            let (body, h) = submitted(HY3D, "a vase", x, images(&[])).await;
            assert_eq!(body.get("result_format").cloned().unwrap_or(Value::Null), field, "{body}");
            assert_eq!(h.stage_context.unwrap()["want"], want);
        }
    }

    /// The vendor's own fields pass through, never over one litegen sets;
    /// "style … 仅文本输入支持 … 单图或多图输入不支持，传入时拒绝提交", "ao_strength … 仅多图输入
    /// 且 generate_type=Normal 时支持" are refused here rather than by TokenHub.
    #[tokio::test]
    async fn tencents_own_fields_pass_through_where_they_apply() {
        let extra = json!({ "style": "cartoon", "seam_less": true, "model": "hy-3d-3.0", "face_count": 9, "result_format": "OBJ", "image_url": "https://x/y.png" });
        let (body, _) = submitted(HY3D, "a vase", with_extra(extra), images(&[])).await;
        assert_eq!((&body["style"], &body["seam_less"], &body["model"], &body["face_count"]), (&json!("cartoon"), &json!(true), &json!("hy-3d-3.6"), &json!(500000)));
        assert!(body.get("result_format").is_none() && body.get("image_url").is_none(), "{body}");
        let one = || images(&[("init", "https://example.com/cup.png")]);
        refused(HY3D, "", with_extra(json!({ "style": "cartoon" })), one(), "style goes with a prompt").await;
        refused(HY3D, "", with_extra(json!({ "ao_strength": 0.5 })), one(), "ao_strength needs views").await;
        let two = images(&[("view-front", "https://example.com/f.png"), ("view-back", "https://example.com/b.png")]);
        assert_eq!(submitted(HY3D, "", with_extra(json!({ "ao_strength": 0.5 })), two).await.0["ao_strength"], 0.5);
    }

    /// PolyGen: one image by its link, a face budget ("面数范围100 ~ 60000"), and
    /// `quadrilateral`, whose quads are in the fbx and obj alone ("glb_url 为三角面，
    /// 原生四边面请用 fbx_url 或 obj_url"), so an obj is then Tencent's own.
    /// @see <https://cloud.tencent.com/document/product/1823/141535> (2026-12-23)
    #[tokio::test]
    async fn polygen_sends_one_image_its_faces_and_its_topology() {
        let one = || images(&[("init", "https://example.com/cup.png")]);
        let (body, h) = submitted(POLYGEN, "", formats(&["glb", "obj"]), one()).await;
        assert_eq!(body, json!({ "model": "hy-3d-polygen-image-3.0", "image_url": "https://example.com/cup.png" }));
        assert_eq!(h.stage_context.unwrap()["want"], json!(["glb"]), "a triangle obj is made from the glb");
        let quads = |f: &[&str]| Model3dExtras { topology: Some("quad".into()), target_polycount: Some(5000), ..formats(f) };
        let (body, h) = submitted("tokenhub/hy-3d-polygen-flash-image-3.0", "", quads(&["fbx", "obj"]), one()).await;
        assert_eq!((&body["num_of_faces"], &body["polygon_type"]), (&json!(5000), &json!("quadrilateral")));
        assert_eq!(h.stage_context.unwrap()["want"], json!(["glb", "fbx", "obj"]));
        refused(POLYGEN, "", formats(&["glb"]), images(&[("init", UPLOAD)]), "public image URL").await;
    }

    /// A refused submit names the vendor's reason and is not sent again:
    /// `{"status": "failed", "error": {"code": "FailedOperation.ImageDownloadError", …}}`.
    /// A 503 turned it away; an answer without an id is final.
    #[tokio::test]
    async fn a_refused_submit_names_the_vendors_reason() {
        for (status, answer, retryable, words) in [
            (200, json!({ "status": "failed", "error": { "code": "FailedOperation.ImageDownloadError", "message": "图片下载错误。", "type": "api_error" }, "object": "3d_job" }), false, "图片下载错误"),
            (400, json!({ "error": { "code": "1201", "message": "Invalid parameters" } }), false, "Invalid parameters"),
            (503, json!({ "error": { "code": "5001", "message": "Server is temporarily unavailable" } }), true, "temporarily unavailable"),
            (200, json!({ "request_id": "r" }), false, "names no id"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_json(answer)).mount(&server).await;
            let err = provider(&server).generate(&schema(HY3D), &base(HY3D, "a vase"), &formats(&["glb"]), &images(&[])).await.unwrap_err();
            assert_eq!(err.is_retryable(), retryable, "HTTP {status}: {err:?}");
            assert!(err.to_string().contains(words), "{err}");
        }
    }

    // ─── Polling ────────────────────────────────────────────────────────────

    /// As the poller rebuilds it from the row.
    fn handle(model: &str, want: Value) -> Model3dGenerationHandle {
        let ctx = json!({ "task_id": "1472", "model": model.trim_start_matches("tokenhub/"), "want": want });
        Model3dGenerationHandle { provider_job_id: "1472".into(), provider: "tokenhub".into(), model: model.into(), stage_context: Some(ctx) }
    }

    async fn mount_query(server: &MockServer, answer: Value) {
        Mock::given(method("POST"))
            .and(path("/v1/api/3d/query"))
            .and(header("authorization", "Bearer th-pooled"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(server)
            .await;
    }

    async fn mount_file(server: &MockServer, at: &str, bytes: &[u8]) {
        Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.to_vec())).mount(server).await;
    }

    /// "completed：任务成功，failed：任务失败，in_progress：执行中，queued：等待中。"; the query is
    /// a POST of the model and the id.
    #[tokio::test]
    async fn every_task_status_is_mapped() {
        for (answer, want, words) in [
            (json!({ "status": "queued" }), GenerationStatus::Pending, ""),
            (json!({ "status": "in_progress" }), GenerationStatus::Processing, ""),
            (json!({ "status": "failed", "error": { "code": "FailedOperation.JobNotExist", "message": "任务不存在。" } }), GenerationStatus::Failed, "任务不存在"),
            (json!({ "status": "completed", "data": [] }), GenerationStatus::Failed, "without a glb"),
            (json!({ "status": "paused" }), GenerationStatus::Failed, "paused"),
        ] {
            let server = MockServer::start().await;
            mount_query(&server, answer.clone()).await;
            let r = provider(&server).poll_status(&handle(HY3D, json!(["glb"]))).await.unwrap();
            assert_eq!(r.status, want, "{answer}");
            assert!(r.error.as_deref().unwrap_or_default().contains(words), "{answer}: {:?}", r.error);
            assert_eq!(sent(&server, "/v1/api/3d/query").await, [json!({ "model": "hy-3d-3.6", "id": "1472" })]);
        }
        for (status, retryable) in [(503, true), (401, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status)).mount(&server).await;
            assert_eq!(provider(&server).poll_status(&handle(HY3D, json!(["glb"]))).await.unwrap_err().is_retryable(), retryable, "{status}");
        }
    }

    /// Hy3D's `data[]` names each file's `type`; its obj is a zip ("type 为 obj 时实际
    /// 下载 .zip") litegen leaves alone. Files come without the key.
    #[tokio::test]
    async fn a_finished_mesh_is_downloaded_with_the_fbx_asked_for_and_its_preview() {
        let server = MockServer::start().await;
        let glb = crate::providers::model3d::glb::generate_cube_glb("a vase");
        mount_file(&server, "/cos/a.glb", &glb).await;
        mount_file(&server, "/cos/a.fbx", b"Kaydara FBX Binary  ").await;
        mount_file(&server, "/cos/a.png", b"\x89PNG\r\n\x1a\n").await;
        let at = |f: &str| format!("{}/cos/{f}", server.uri());
        mount_query(&server, json!({
            "status": "completed", "result_credit_consumed": 45,
            "data": [
                { "type": "obj", "url": at("a.zip"), "preview_image_url": at("a.png") },
                { "type": "glb", "url": at("a.glb"), "preview_image_url": at("a.png") },
                { "type": "fbx", "url": at("a.fbx") },
            ],
        })).await;
        let r = provider(&server).poll_status(&handle(HY3D, json!(["glb", "fbx"]))).await.unwrap();
        assert_eq!((r.status, r.progress), (GenerationStatus::Completed, 100), "{:?}", r.error);
        assert_eq!(r.metadata["tokenhub_credits"], 45);
        let got: Vec<(Model3dAssetKind, &str, &str)> = r.files.iter().map(|f| (f.kind, f.format.as_str(), f.content_type.as_str())).collect();
        assert_eq!(got[0], (Model3dAssetKind::Mesh, "glb", "model/gltf-binary"));
        assert_eq!((got[1].0, got[1].1, got[2].0, got[2].1), (Model3dAssetKind::Mesh, "fbx", Model3dAssetKind::Preview, "png"));
        assert_eq!((r.files[0].bytes == glb, r.files[0].source_url.as_deref()), (true, Some(at("a.glb").as_str())));
        let requests = server.received_requests().await.unwrap();
        assert!(requests.iter().filter(|q| q.url.path().starts_with("/cos/")).all(|q| !q.headers.contains_key("authorization")));
        assert!(requests.iter().all(|q| q.url.path() != "/cos/a.zip"), "the zipped obj is not fetched");
    }

    /// PolyGen's one `data[0]` names a link per container. An extra that won't
    /// download is left for litegen to make; a dead GLB fails the job, and a
    /// host having a bad moment is asked again.
    #[tokio::test]
    async fn polygen_files_are_read_by_container_and_only_the_glb_is_vital() {
        for (glb, fbx, want) in [(200, 200, Some(2)), (200, 404, Some(1)), (404, 200, Some(0)), (503, 200, None)] {
            let server = MockServer::start().await;
            for (at, status) in [("/cos/p.glb", glb), ("/cos/p.fbx", fbx)] {
                Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(status).set_body_bytes(b"mesh".to_vec())).mount(&server).await;
            }
            let at = |f: &str| format!("{}/cos/{f}", server.uri());
            mount_query(&server, json!({ "status": "completed", "data": [{ "glb_url": at("p.glb"), "fbx_url": at("p.fbx"), "obj_url": at("p.obj"), "image_url": "", "quads_info": "" }] })).await;
            let r = provider(&server).poll_status(&handle(POLYGEN, json!(["glb", "fbx"]))).await;
            match want {
                None => assert!(r.unwrap_err().is_retryable()),
                Some(0) => {
                    let r = r.unwrap();
                    assert!(r.status == GenerationStatus::Failed && r.error.as_deref().is_some_and(|e| e.contains("could not be downloaded")), "{:?}", r.error);
                }
                Some(n) => {
                    let r = r.unwrap();
                    assert_eq!((r.status, r.files.len()), (GenerationStatus::Completed, n), "glb {glb}, fbx {fbx}: {:?}", r.error);
                }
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

    fn finished(server: &MockServer, glb: &str) -> Value {
        json!({ "status": "completed", "data": [{ "type": "glb", "url": format!("{}{glb}", server.uri()) }] })
    }

    /// An observer that does not deliver the job downloads nothing.
    #[tokio::test]
    async fn a_gate_that_says_stand_aside_downloads_nothing() {
        let server = MockServer::start().await;
        mount_file(&server, "/cos/a.glb", b"x").await;
        mount_query(&server, finished(&server, "/cos/a.glb")).await;
        let r = provider(&server).poll_status_gated(&handle(HY3D, json!(["glb"])), &Answers(Fetch::StandAside)).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Processing);
        assert!(r.files.is_empty() && r.error.is_none() && r.progress < 100, "{:?} {}", r.error, r.progress);
        assert!(server.received_requests().await.unwrap().iter().all(|q| q.url.path() != "/cos/a.glb"));
    }

    /// A job that keeps nothing hands out TokenHub's own link: checked with a
    /// one-byte GET, never downloaded. An observer that waited long for the
    /// delivery queries the task again and uses the fresh link. A promised fbx
    /// whose link is dead fails the job: litegen converts nothing for it.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_a_fresh_link_and_downloads_nothing() {
        let server = MockServer::start().await;
        let mount_link = |at: &'static str| {
            Mock::given(method("GET"))
                .and(path(at))
                .and(header("range", "bytes=0-0"))
                .respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 0-0/2048").set_body_bytes(b"g".to_vec()))
        };
        mount_link("/cos/new.glb").mount(&server).await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(403)).with_priority(9).mount(&server).await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(finished(&server, "/cos/old.glb"))).up_to_n_times(1).mount(&server).await;
        mount_query(&server, finished(&server, "/cos/new.glb")).await;
        let gate = Answers(Fetch::LinksOnly { waited: Duration::from_secs(11) });
        let r = provider(&server).poll_status_gated(&handle(HY3D, json!(["glb"])), &gate).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        assert_eq!((r.files[0].bytes.len(), r.files[0].size_bytes), (0, Some(2048)));
        assert_eq!(r.files[0].source_url.as_deref(), Some(format!("{}/cos/new.glb", server.uri()).as_str()));
        assert!(server.received_requests().await.unwrap().iter().all(|q| q.url.path() != "/cos/old.glb"), "the stale link was not tried");

        let server = MockServer::start().await;
        mount_link("/cos/a.glb").mount(&server).await;
        Mock::given(method("GET")).and(path("/cos/a.fbx")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        let at = |f: &str| format!("{}/cos/{f}", server.uri());
        mount_query(&server, json!({ "status": "completed", "data": [{ "type": "glb", "url": at("a.glb") }, { "type": "fbx", "url": at("a.fbx") }] })).await;
        let gate = Answers(Fetch::LinksOnly { waited: Duration::ZERO });
        let r = provider(&server).poll_status_gated(&handle(HY3D, json!(["glb", "fbx"])), &gate).await.unwrap();
        assert!(r.status == GenerationStatus::Failed && r.error.as_deref().is_some_and(|e| e.contains("keeps nothing")), "{:?}", r.error);
    }

    // ─── Catalog ↔ adapter ──────────────────────────────────────────────────

    #[test]
    fn every_tokenhub_3d_row_is_served_here_and_every_model_here_is_in_the_catalog() {
        let catalog = catalog();
        let mut rows: Vec<String> =
            catalog.for_provider("tokenhub").filter(|m| m.media_type == crate::capabilities::MediaType::Model3d).map(|m| m.id.clone()).collect();
        rows.sort();
        let mut ours: Vec<String> = MODELS.iter().map(|(id, _, _)| id.to_string()).collect();
        ours.sort();
        assert_eq!(rows, ours);
        for (id, _, kind) in MODELS {
            // Every side a row takes has a name TokenHub reads.
            let row = schema(id);
            let sides: std::collections::BTreeSet<String> = match kind {
                Kind::Polygen => Default::default(),
                _ => VIEWS.iter().map(|(ours, _)| format!("view-{ours}")).collect(),
            };
            let roles = &row.ref_inputs.as_ref().unwrap().roles;
            assert_eq!(roles.keys().filter(|k| k.starts_with("view-")).cloned().collect::<std::collections::BTreeSet<_>>(), sides, "{id}");
        }
        assert!(served("tokenhub/not-a-model").is_none());
    }
}
