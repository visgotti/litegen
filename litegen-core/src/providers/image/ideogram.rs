use async_trait::async_trait;
use reqwest::multipart::Form;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::auth::AuthSpec;
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call};
use crate::providers::{BaseGenerationRequest, Failure, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, Made, ProviderError, ProviderInstanceConfig};
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};

/// Ideogram's free question about a key: the custom models it owns, which any
/// key may ask. The account endpoints (`/v2/account/…`) answer only a key
/// whose creator manages billing, and any other 404.
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (2026-12-23) — `GET /models`
/// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-23) — "Missing or invalid key | `401`"; "No access
///   to the endpoint, model or custom model | `403`"; "Not enough balance, or a plan limit | `402`". A made-up key got 401
///   "Access denied. Please verify your API Token is valid." (2026-12-23)
pub(crate) const KEY_QUESTION: Question =
    Question::get("Ideogram", "/models?scope=owned", |a| (a.status == 403).then(|| a.not_permitted("list custom models")));

/// The Ideogram generation endpoint a catalog id is served by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Generation {
    /// `POST /v1/ideogram-v3/generate`: `prompt`, `aspect_ratio`, `seed`,
    /// `style_type`, reference images; JSON or multipart.
    V3,
    /// `POST /v1/ideogram-v4/generate`: `text_prompt`, `resolution`,
    /// `rendering_speed`; multipart/form-data only.
    V4,
    /// `POST /v2/image/precise-edit/{model}` (Ideogram 4.5 and 4.6): `image`,
    /// `mask`, `context_window`, `prompt`, `quality`, `seed`;
    /// multipart/form-data.
    ///
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/precise-edit/ideogram-4-5.md>
    ///   Verbatim: "`y_min,x_min,y_max,x_max` names the region explicitly, by its
    ///   corners. Rows come first" and "The maximum edges are exclusive".
    PreciseEdit(&'static str),
    /// `POST /v2/image/generate/{model}` (Ideogram 4.5 and 4.6, multipart):
    /// `prompt`, `images` (the edited one first), `mask`, `size`,
    /// `background`, `quality`, `seed`.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-5.md> (2026-11-03)
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-6.md> (2026-12-23)
    Generate(&'static str),
    /// `POST /v2/image/remix/{model}` (Ideogram 4.5 and 4.6, multipart):
    /// `prompt`, `image` (the one transformed), `reference_images`,
    /// `image_weight`, `size`, `quality`.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/remix/ideogram-4-6.md> (2026-12-23)
    Remix(&'static str),
    /// `POST /v2/image/generate/{model}`: a model Ideogram resells (Nano Banana),
    /// multipart: `prompt`, `images`, `aspect_ratio`, `resolution_tier`,
    /// `num_images`; synchronous, the same `data[]` answer. No `seed`.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
    V2Resold(&'static str),
    /// `POST /v2/image/generate/seedream-5-5` (multipart): `prompt`, `images`,
    /// `aspect_ratio` and `resolution_tier` or one exact `resolution`,
    /// `background`, `num_images`. No `seed`.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/seedream-5-5.md> (2026-12-23)
    V2Seedream,
    /// `POST /v2/image/generate/p-image-ideogram` (JSON): `prompt`, `quality`
    /// ("Defaults to `medium`"), `resolution` "1k" | "2k" ("Defaults to
    /// `1k`"), `aspect_ratio` as "16x9", `seed`, `num_images`.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-11-04)
    V2PImage,
    /// `POST /v2/image/generate/{model}` for "PNGs with alpha" (Ideogram 4.0
    /// and 3.0 transparent, JSON): `prompt`, `rendering_speed`,
    /// `aspect_ratio` as "16x9", `seed`; `output_resolution` on 4.0,
    /// `negative_prompt` and `upscale_factor` on 3.0.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-transparent.md> (2026-12-23)
    V2Transparent(&'static str),
    /// `POST /v2/svg/generate/ideogram-vector-1` (multipart), a job: `prompt`,
    /// `images`, `aspect_ratio`, `quality`, `seed`, `use_gradient`.
    /// @see <https://developer.ideogram.ai/v2/api-reference/vectors/generate-svg.md> (2026-12-23)
    SvgGenerate,
    /// `POST /v2/svg/vectorize/ideogram-vector-1` (multipart), a job: `image`,
    /// `mode`, `shape_density`, `color_variety`, `use_gradient`.
    /// @see <https://developer.ideogram.ai/v2/api-reference/vectors/image-to-svg.md> (2026-12-23)
    SvgVectorize,
    /// `POST /v2/image/remove-background/ideogram-1` (multipart): `image`,
    /// `private`; synchronous.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/remove-background/ideogram-1.md> (2026-12-23)
    RemoveBackground,
    /// `POST /v2/image/replace-background/ideogram-3` (multipart), a job:
    /// `image`, `prompt`, `rendering_speed`, `private`.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/replace-background/ideogram-3.md> (2026-12-23)
    ReplaceBackground,
}

impl Generation {
    /// Ideogram 4.5 and 4.6 run up to 4K, and `high` "renders several
    /// candidates": "For anything that can take long, send the request
    /// asynchronously (`async` …), record the `generation_id`, and poll", since
    /// one that outlasts the wait "keeps running and is billed when it
    /// completes" with no id to ask about.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-23)
    fn asks_for_a_job(self) -> bool {
        matches!(self, Self::PreciseEdit(_) | Self::Generate(_) | Self::Remix(_))
    }

    /// Answered with a `generation_id` to poll, not with the image: asked for
    /// ([`Self::asks_for_a_job`]), or the endpoint's only way.
    fn is_job(self) -> bool {
        self.asks_for_a_job() || matches!(self, Self::SvgGenerate | Self::SvgVectorize | Self::ReplaceBackground)
    }

    /// Whether Ideogram may run it as a workflow of several steps: "a response
    /// that includes `generation_kind` says `workflow` for these", and these are
    /// the endpoints whose answers include it.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-26)
    fn may_be_a_workflow(self) -> bool {
        matches!(self, Self::PreciseEdit(_) | Self::Generate(_) | Self::SvgGenerate)
    }
}

/// Ideogram image generation provider (its videos are video/ideogram.rs).
///
/// Mostly synchronous: `POST /v1/ideogram-v3/generate` returns `{created, data:
/// [{url, seed, resolution, is_image_safe, style_type}]}`. Auth via the
/// `Api-Key` header (NOT Bearer). Reference images (style/character) are
/// multipart file uploads, so requests with refs use `multipart/form-data`;
/// prompt-only requests use JSON. Result URLs expire, so bytes are fetched
/// immediately.
///
/// The `ideogram/ideogram-v4*` ids go to `POST /v1/ideogram-v4/generate`
/// instead (see [`Generation::V4`]): a different request contract with the
/// same response shape. Every model since is on v2, `POST
/// /v2/{image,svg}/{action}/{model}`, one [`Generation`] arm per contract; the
/// slow ones ([`Generation::is_job`]) answer a `generation_id`, polled at `GET
/// /v2/generations/{generation_id}`.
///
/// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (2026-10-30) — the v1 spec
/// @see <https://developer.ideogram.ai/v1/api-reference/generate-images/generate-v3> (2026-10-30)
///   Verbatim (the page's Python sample, a JSON body): `json={ "prompt": "A picture of a cat",
///   "rendering_speed": "TURBO" }`
/// @see <https://developer.ideogram.ai/v1/api-reference/generate-images/generate-v4.md> (2026-10-30)
pub struct IdeogramProvider {
    api: VendorApi,
    /// Fetches the result: no redirects, no key, and only from public
    /// addresses, judged again at connect.
    asset_client: Client,
    /// Fetches a result on the configured API host itself, which the operator
    /// chose (it may be an internal relay), so it isn't held to public
    /// addresses.
    own_asset_client: Client,
    /// Results only from public addresses; tests serve them from loopback.
    pub(crate) public_assets_only: bool,
}

impl IdeogramProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("ideogram", "https://api.ideogram.ai", AuthSpec::raw_header("Api-Key"), super::LONGEST_CALL),
            asset_client: super::download_client(),
            own_asset_client: crate::util::ssrf::no_redirect_download_client(std::time::Duration::from_secs(120), std::time::Duration::from_secs(30)),
            public_assets_only: true,
        }
    }

    /// Map model id → optional rendering_speed (TURBO/QUALITY/DEFAULT).
    ///
    /// 4.0 has the same tiers as 3.0 (`RenderingSpeed` enum). Its `FLASH` is
    /// "coming soon": "requests with `rendering_speed=FLASH` currently return
    /// a 400", so no catalog id maps to it.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (POST /v1/ideogram-v4/generate)
    fn rendering_speed(model_id: &str) -> Option<&'static str> {
        match model_id.strip_prefix("ideogram/").unwrap_or(model_id) {
            "ideogram-v3-turbo" | "ideogram-v4-turbo" => Some("TURBO"),
            "ideogram-v3-quality" | "ideogram-v4-quality" => Some("QUALITY"),
            _ => None,
        }
    }

    /// The one v2 generate model with output tiers (`size` "auto_2k", "auto_4k").
    const V4_6: &'static str = "ideogram-4-6";
    /// The transparent model with an `output_resolution`.
    const V4_TRANSPARENT: &'static str = "ideogram-4-transparent";

    /// Which endpoint serves a catalog id.
    fn generation(model_id: &str) -> Option<Generation> {
        Some(match model_id.strip_prefix("ideogram/").unwrap_or(model_id) {
            "ideogram-v3" | "ideogram-v3-turbo" | "ideogram-v3-quality" => Generation::V3,
            "ideogram-v4" | "ideogram-v4-turbo" | "ideogram-v4-quality" => Generation::V4,
            "ideogram-4-5-precise-edit" => Generation::PreciseEdit("ideogram-4-5"),
            "ideogram-4-6-precise-edit" => Generation::PreciseEdit("ideogram-4-6"),
            "ideogram-4-5" => Generation::Generate("ideogram-4-5"),
            "ideogram-4-6" => Generation::Generate(Self::V4_6),
            "ideogram-4-5-remix" => Generation::Remix("ideogram-4-5"),
            "ideogram-4-6-remix" => Generation::Remix("ideogram-4-6"),
            // Resold on v2 ("/v2/image/generate/nano-banana-2", ".../nano-banana-pro").
            "nano-banana-2" => Generation::V2Resold("nano-banana-2"),
            "nano-banana-2-1" => Generation::V2Resold("nano-banana-2-1"),
            "nano-banana-3" => Generation::V2Resold("nano-banana-3"),
            "nano-banana-pro" => Generation::V2Resold("nano-banana-pro"),
            "seedream-5-5" => Generation::V2Seedream,
            // P-Image, Ideogram's budget tier, on v2 with a JSON body.
            "p-image-ideogram" => Generation::V2PImage,
            "ideogram-4-transparent" => Generation::V2Transparent(Self::V4_TRANSPARENT),
            "ideogram-3-transparent" => Generation::V2Transparent("ideogram-3-transparent"),
            "ideogram-vector-1" => Generation::SvgGenerate,
            "ideogram-vector-1-vectorize" => Generation::SvgVectorize,
            "remove-background" => Generation::RemoveBackground,
            "ideogram-3-replace-background" => Generation::ReplaceBackground,
            // An id with no arm is refused, not run as Ideogram 3.0.
            _ => return None,
        })
    }

    /// What litegen itself sends to `POST /v1/ideogram-v3/generate`; `extra`
    /// cannot replace it.
    const V3_OWNED_FIELDS: &'static [&'static str] = &[
        "prompt",
        "aspect_ratio",
        "resolution",
        "rendering_speed",
        "negative_prompt",
        "num_images",
        "seed",
        "style_type",
        "style_reference_images",
        "character_reference_images",
        "character_reference_images_mask",
    ];

    /// A 3.0 request's extras: only the row's `extra_allowlist`, and never a
    /// field litegen sends (`rendering_speed` QUALITY on a TURBO row would
    /// bill another tier).
    fn v3_extras<'a>(model: &ModelSchema, extras: &'a ImageExtras) -> Vec<(&'a String, &'a Value)> {
        let owned = |k: &str| !model.extra_allowlist.iter().any(|a| a == k) || Self::V3_OWNED_FIELDS.contains(&k);
        crate::providers::extra_fields(extras.extra.as_ref(), owned).collect()
    }

    /// The text fields of a `POST /v1/ideogram-v4/generate` request.
    ///
    /// The spec declares only a `multipart/form-data` body, with `text_prompt`
    /// (mutually exclusive with the structured `json_prompt`), `resolution`
    /// (`ResolutionV4`, "WxH"), `rendering_speed` and
    /// `enable_copyright_detection`. There is no `prompt`, `aspect_ratio`,
    /// `seed`, `negative_prompt`, `num_images`, `style_type` or reference
    /// image field, so none is sent. Extras are limited to the model's
    /// `extra_allowlist` (the validator only filters them in strict mode), and
    /// multipart carries scalars as text (`enable_copyright_detection` is a
    /// boolean).
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (POST /v1/ideogram-v4/generate)
    fn v4_fields(model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras) -> Vec<(String, String)> {
        let mut fields = vec![("text_prompt".to_string(), base.prompt.clone())];
        if let Some(size) = extras.size.as_deref() {
            fields.push(("resolution".to_string(), size.to_string()));
        }
        if let Some(s) = Self::rendering_speed(&model.id) {
            fields.push(("rendering_speed".to_string(), s.to_string()));
        }
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| !model.extra_allowlist.iter().any(|a| a == k)) {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Bool(_) | Value::Number(_) => v.to_string(),
                _ => continue,
            };
            fields.push((k.clone(), text));
        }
        fields
    }

    /// POST a request and read the JSON it answers. "When a synchronous
    /// request is still running after about a minute, the API sends its `200`
    /// status", so "Check every `200` body for `error` before you read `data`":
    /// that is a failure too, and one that may have run, so it isn't sent
    /// again. A generation that failed isn't billed. But when the wait for one
    /// runs out (a 503, or for a workflow a 504), "only your wait ends: the
    /// generation keeps running and is billed when it completes".
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
    async fn submit(&self, request: reqwest::RequestBuilder) -> Result<Value, ProviderError> {
        let data = send(request, "Ideogram", Call::Billed).await?.json()?;
        if let Some(error) = data["error"].as_str() {
            let message = format!("Ideogram request failed: {error}");
            let status_code = data["status_code"].as_u64().and_then(|s| u16::try_from(s).ok());
            return Err(match status_code {
                Some(503 | 504) => ProviderError::Lost { message, provider_error: Some(data), unwell: true },
                _ => ProviderError::Verdict { message, status_code, provider_error: Some(data) },
            });
        }
        Ok(data)
    }

    /// The link to the first result in `data`. `url` is null when
    /// `is_image_safe` is false ("If false, the url field will be empty"). A
    /// request "is billed when it completes, including when an image is withheld
    /// by the safety check".
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (ImageGenerationObjectV4)
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
    fn result_url(data: &Value) -> Result<&str, ProviderError> {
        let first = &data["data"][0];
        match first["url"].as_str() {
            Some(url) if !url.is_empty() => Ok(url),
            _ if first["is_image_safe"] == Value::Bool(false) => Err(super::failed("Ideogram withheld the image: data[0].is_image_safe is false", data)),
            _ => Err(super::failed(super::by_its_list(&data["data"], "Ideogram response missing data[0].url"), data)),
        }
    }

    /// The first result of an answer (synchronous, or a finished job's),
    /// downloaded.
    async fn image_of(&self, data: Value) -> Result<GenerationOutput, super::NoImage> {
        let image_url = Self::result_url(&data)?;
        let first = &data["data"][0];
        // A result on the configured API host is that host's own; any other
        // must be public.
        let own = crate::providers::model3d::fal::same_origin_url(self.api.base(), Some(image_url)).is_some();
        let client = if own { &self.own_asset_client } else { &self.asset_client };
        let bytes = super::fetch_result(client, image_url, self.public_assets_only && !own, "ideogram image").await?;
        let mut metadata = HashMap::new();
        metadata.insert("url".to_string(), Value::String(image_url.to_string()));
        if let Some(seed) = first["seed"].as_i64() {
            metadata.insert("seed".to_string(), Value::Number(seed.into()));
        }
        // An `svg.generation` says so.
        let otherwise = if first["mime_type"] == "image/svg+xml" { "image/svg+xml" } else { "image/png" };
        Ok(super::output(bytes, otherwise, metadata))
    }

    /// Send a generate request and download the first image. Every
    /// synchronous endpoint answers `{created, data: [{url, seed, resolution,
    /// is_image_safe, …}]}`; a 422 carries `{"error": …}` for a prompt that
    /// failed the safety check.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (ImageGenerationObjectV4, GenerateImageSafetyError)
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<GenerationOutput, ProviderError> {
        let data = self.submit(request).await?;
        Ok(self.image_of(data).await?)
    }

    /// Submit a job, note its `generation_id` (so an image that comes after
    /// litegen stops waiting is still delivered), and wait for its result. An
    /// answer that already holds the result is taken as it is.
    async fn run_job(&self, generation: Generation, request: reqwest::RequestBuilder, extras: &ImageExtras) -> Result<GenerationOutput, ProviderError> {
        let data = self.submit(request).await?;
        if data["data"].is_array() {
            return Ok(self.image_of(data).await?);
        }
        let id = job_id(&data, "/generation_id", "Ideogram")?;
        let kind = &data["generation_kind"];
        extras.vendor_job.record_resumable(&id, json!({ "generation_kind": kind }));
        super::wait_for(super::ASK_EVERY, || self.look(&id, kind, Some(generation)), |done| self.image_of(done)).await
    }

    /// Ask about a job (`GET /v2/generations/{generation_id}`: "`pending`",
    /// "`completed`", "`failed`"): its answer once it is completed.
    ///
    /// "A generation that fails is not billed", but for one: a workflow "is
    /// charged when its work finishes", and an error of Ideogram's own after that
    /// is reported as `failure_reason: generation_failed`, "and the charge stays".
    /// This answer doesn't say which a generation was. The submit's did, in the
    /// `generation_kind` that was kept with the job; without one the endpoint
    /// says whether it may have been.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (GET /v2/generations/{generation_id}, 2026-12-23)
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
    async fn look(&self, id: &str, kind: &Value, generation: Option<Generation>) -> Result<Option<Value>, ProviderError> {
        let data = super::ask(self.api.get(&format!("v2/generations/{id}"))?, "Ideogram").await?.json()?;
        match data["status"].as_str() {
            Some("completed") => Ok(Some(data)),
            Some("pending") => Ok(None),
            Some("failed") => {
                let why = data["failure_reason"].as_str().unwrap_or("no reason given");
                let a_workflow = kind.as_str().map_or_else(|| generation.is_none_or(Generation::may_be_a_workflow), |kind| kind == "workflow");
                let charged = why == "generation_failed" && a_workflow;
                let made = if charged { Made::Maybe } else { Made::Nothing };
                Err(super::failed(Failure::new(format!("Ideogram failed the generation: {why}"), made), &data))
            }
            other => Err(super::unknown_state("ideogram", other)),
        }
    }

    /// What litegen itself sends to a v2 endpoint; `extra` cannot replace it.
    /// `num_images` is never more than one (one image is billed), and
    /// `webhook_url` never sent (litegen fires its own).
    const V2_OWNED: &'static [&'static str] = &[
        "prompt",
        "negative_prompt",
        "image",
        "images",
        "reference_images",
        "mask",
        "context_window",
        "image_weight",
        "size",
        "aspect_ratio",
        "resolution",
        "resolution_tier",
        "output_resolution",
        "background",
        "quality",
        "rendering_speed",
        "seed",
        "num_images",
        "private",
        "async",
        "webhook_url",
    ];

    /// A v2 request's extras: only the row's `extra_allowlist`, and never a
    /// field litegen sends.
    fn v2_extras<'a>(model: &ModelSchema, extras: &'a ImageExtras) -> Vec<(&'a String, &'a Value)> {
        let owned = |k: &str| !model.extra_allowlist.iter().any(|a| a == k) || Self::V2_OWNED.contains(&k);
        crate::providers::extra_fields(extras.extra.as_ref(), owned).collect()
    }

    /// A v2 multipart body: `fields` in order, the allowlisted extras as text,
    /// then each image as a file part under its role's field. "The first image is the one being edited;
    /// any others are extra references": the `init` goes first, then each
    /// reference, then the mask (already black-edits: litegen converted it).
    fn v2_form(
        model: &ModelSchema,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
        fields: Vec<(&'static str, String)>,
    ) -> Result<Form, ProviderError> {
        let mut form = Form::new();
        for (k, v) in fields {
            form = form.text(k, v);
        }
        for (k, v) in Self::v2_extras(model, extras) {
            form = form.text(k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
        }
        let mut refs: Vec<_> = materialized.refs.iter().collect();
        refs.sort_by_key(|r| match r.role.as_str() {
            "init" => 0,
            "mask" => 2,
            _ => 1,
        });
        for r in refs {
            if let MaterializedRefForm::MultipartField { field_name, .. } = &r.form {
                form = form.part(field_name.clone(), r.form.to_part(field_name)?);
            }
        }
        Ok(form)
    }

    /// The text fields of a v2 multipart request, in the order they go out
    /// ([`Self::v2_form`] adds the extras and the images).
    fn v2_fields(
        generation: Generation,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Vec<(&'static str, String)> {
        let has = |role: &str| materialized.refs.iter().any(|r| r.role == role);
        let mut fields: Vec<(&'static str, String)> = Vec::new();
        // The vectorizer and the background remover take no prompt.
        if !matches!(generation, Generation::SvgVectorize | Generation::RemoveBackground) {
            fields.push(("prompt", base.prompt.clone()));
        }
        let quality = extras.quality.as_deref();
        let aspect = extras.aspect_ratio.as_deref();
        match generation {
            Generation::PreciseEdit(_) => {
                // The region, as Ideogram's own box: rows first, ends exclusive.
                if let Some(w) = extras.edit.as_ref().and_then(|e| e.window) {
                    fields.push(("context_window", format!("{},{},{},{}", w.y, w.x, w.y + w.h, w.x + w.w)));
                }
            }
            Generation::Generate(slug) => {
                if let Some(size) = extras.size.as_deref() {
                    fields.push(("size", size.to_string()));
                } else if slug == Self::V4_6 && !has("mask") {
                    // The tier by name: "auto" is only "currently 2K". With a
                    // mask the output is the source's own size.
                    let tier = if extras.resolution.as_deref() == Some("4K") { "auto_4k" } else { "auto_2k" };
                    fields.push(("size", tier.to_string()));
                }
            }
            Generation::Remix(_) => {
                // "from 1 to 100", how closely the result follows the image:
                // litegen's strength (0 stays closest) the other way round.
                if let Some(strength) = extras.strength {
                    fields.push(("image_weight", format!("{}", ((1.0 - strength) * 100.0).round().clamp(1.0, 100.0))));
                }
                if let Some(size) = extras.size.as_deref() {
                    fields.push(("size", size.to_string()));
                } else if extras.resolution.as_deref() == Some("4K") {
                    // "source" (the default) keeps the image's shape at 2K, "source_4k" at 4K.
                    fields.push(("size", "source_4k".to_string()));
                }
            }
            Generation::V2Resold(_) => {
                // One image: litegen returns and bills one, whatever `n` was.
                fields.push(("num_images", "1".to_string()));
                fields.extend(aspect.map(|ar| ("aspect_ratio", ar.to_string())));
                // "resolution_tier … The output resolution tier." (1K, 2K, 4K: litegen's own spelling).
                fields.push(("resolution_tier", extras.resolution.clone().unwrap_or_else(|| "1K".into())));
            }
            Generation::V2Seedream => {
                fields.push(("num_images", "1".to_string()));
                if let Some(size) = extras.size.as_deref() {
                    // "Cannot be combined with `aspect_ratio` or `resolution_tier`."
                    fields.push(("resolution", size.to_string()));
                } else {
                    // "Defaults to "1:1"", an edit's too; "auto" lets it
                    // "follow its reference images".
                    let edit = !materialized.refs.is_empty();
                    fields.extend(aspect.or(edit.then_some("auto")).map(|ar| ("aspect_ratio", ar.to_string())));
                    fields.push(("resolution_tier", extras.resolution.clone().unwrap_or_else(|| "2K".into())));
                }
            }
            Generation::SvgGenerate => {
                fields.push(("quality", quality.unwrap_or("medium").to_string()));
                fields.extend(aspect.map(|ar| ("aspect_ratio", Self::ideogram_aspect(ar))));
            }
            Generation::ReplaceBackground => fields.push(("rendering_speed", quality.unwrap_or("default").to_string())),
            _ => {}
        }
        // Keep every result out of the public gallery. The background
        // endpoints default to the plan's setting, "or public if your plan has
        // none"; the vector ones are "private by default", said all the same.
        // @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (`private`, 2026-12-23)
        if matches!(generation, Generation::RemoveBackground | Generation::ReplaceBackground | Generation::SvgGenerate | Generation::SvgVectorize) {
            fields.push(("private", "true".to_string()));
        }
        if matches!(generation, Generation::PreciseEdit(_) | Generation::Generate(_) | Generation::Remix(_)) {
            fields.extend(quality.map(|q| ("quality", q.to_string())));
        }
        // Of the resold ones Nano Banana 3 alone has it, and its row alone takes one.
        if matches!(generation, Generation::Generate(_) | Generation::V2Seedream | Generation::V2Resold(_)) {
            fields.extend(extras.background.as_deref().map(|b| ("background", b.to_string())));
        }
        if matches!(generation, Generation::PreciseEdit(_) | Generation::Generate(_) | Generation::SvgGenerate) {
            fields.extend(base.seed.map(|seed| ("seed", seed.to_string())));
        }
        if generation.asks_for_a_job() {
            fields.push(("async", "true".to_string()));
        }
        fields
    }

    /// Transparent output (`POST /v2/image/generate/{slug}`, JSON): litegen's
    /// `quality` is Ideogram's `rendering_speed`; it and 4.0's
    /// `output_resolution` always go, so the bill is the asked one.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
    async fn generate_transparent(
        &self,
        slug: &str,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
    ) -> Result<GenerationOutput, ProviderError> {
        let mut body: serde_json::Map<String, Value> = Self::v2_extras(model, extras).into_iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        body.insert("prompt".into(), json!(base.prompt));
        body.insert("num_images".into(), json!(1));
        body.insert("rendering_speed".into(), json!(extras.quality.as_deref().unwrap_or("default")));
        if slug == Self::V4_TRANSPARENT {
            body.insert("output_resolution".into(), json!(extras.resolution.as_deref().unwrap_or("1K").to_lowercase()));
        }
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body.insert("aspect_ratio".into(), json!(Self::ideogram_aspect(ar)));
        }
        if let Some(np) = base.negative_prompt.as_deref() {
            body.insert("negative_prompt".into(), json!(np));
        }
        if let Some(seed) = base.seed {
            body.insert("seed".into(), json!(seed));
        }
        self.send(with_json(self.api.post(&format!("v2/image/generate/{slug}"))?, Value::Object(body))).await
    }

    /// P-Image (`POST /v2/image/generate/p-image-ideogram`, JSON): the prompt,
    /// one image, the asked `quality` or the row's medium, the tier as
    /// Ideogram's "1k" | "2k" (litegen's 1K | 2K), the ratio as "16x9", and the
    /// seed. `extra` adds `magic_prompt` and `enable_copyright_detection` but
    /// can't replace these.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-11-04)
    async fn generate_p_image(&self, base: &BaseGenerationRequest, extras: &ImageExtras) -> Result<GenerationOutput, ProviderError> {
        let mut body = serde_json::Map::new();
        let owned = |k: &str| {
            matches!(
                k,
                "prompt" | "num_images" | "quality" | "resolution" | "aspect_ratio" | "seed" | "async" | "webhook_url" | "custom_width" | "custom_height"
            )
        };
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
            body.insert(k.clone(), v.clone());
        }
        body.insert("prompt".into(), Value::String(base.prompt.clone()));
        // One image: litegen returns and bills one, whatever `n` was.
        body.insert("num_images".into(), json!(1));
        body.insert("quality".into(), Value::String(extras.quality.clone().unwrap_or_else(|| "medium".into())));
        body.insert("resolution".into(), Value::String(extras.resolution.as_deref().unwrap_or("1K").to_lowercase()));
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body.insert("aspect_ratio".into(), Value::String(Self::ideogram_aspect(ar)));
        }
        if let Some(seed) = base.seed {
            body.insert("seed".into(), json!(seed));
        }
        self.send(with_json(self.api.post("v2/image/generate/p-image-ideogram")?, Value::Object(body))).await
    }

    /// Ideogram uses `WxH` aspect-ratio tokens (e.g. "16x9"), not "16:9".
    fn ideogram_aspect(ar: &str) -> String {
        ar.replace(':', "x")
    }

    /// Whether `quality: very_low` makes this size: "At `very_low` quality the
    /// total is at most 2048x2048 pixels and no side may be longer than
    /// 4608px."
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (/v2/image/generate/ideogram-4-6, 2026-12-23)
    fn very_low_makes((w, h): (u32, u32)) -> bool {
        super::pixels((w, h)) <= 2048 * 2048 && w.max(h) <= 4608
    }
}

impl Default for IdeogramProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for IdeogramProvider {
    fn name(&self) -> &str {
        "ideogram"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What the v2 endpoints can't take, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first, with a mask litegen drew
    /// from a region among the images, which only then is known on the
    /// precise-edit rows (they take their region as a box):
    /// - Generate: a mask edits a source image; "With a mask, the output is
    ///   always the first source image's own size, so `size` cannot be set";
    ///   "A masked request can include at most three other source images." On
    ///   4.5 "`very_low`, the fastest and cheapest, requires source images";
    ///   on 4.6 it is [bounded](Self::very_low_makes), and a tier and an exact
    ///   size are the one `size` field.
    /// - Precise edit: an image to edit, and "A request with a `mask` can
    ///   include at most three [reference images], because the mask takes up
    ///   one reference slot".
    /// - Remix, on 4.6: a tier or an exact size, as above.
    /// - Seedream 5.5: `resolution` "Cannot be combined with `aspect_ratio` or
    ///   `resolution_tier`."
    ///
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-5.md> (2026-11-03)
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/precise-edit/ideogram-4-5.md> (2026-11-03)
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some(generation) = Self::generation(&model.id) else { return Ok(()) };
        // Each image's multipart field, as the materializer names it.
        let field_map = match model.ref_inputs.as_ref().map(|r| &r.provider_format) {
            Some(crate::capabilities::RefProviderFormat::Multipart(f)) => Some(&f.field_map),
            _ => None,
        };
        let count = |field: &str| roles.iter().filter(|role| field_map.and_then(|f| f.get(**role)).map_or(**role, String::as_str) == field).count();
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("'{}': {why}", model.id)));
        match generation {
            Generation::PreciseEdit(_) => {
                if count("mask") > 0 && count("reference_images") > 3 {
                    return Err(ProviderError::InvalidRequest(format!(
                        "'{}' takes at most 3 reference images beside a mask or region (the mask takes the fourth slot)",
                        model.id
                    )));
                }
                if count("image") == 0 {
                    return Err(ProviderError::InvalidRequest(format!("'{}' edits an image: send one with role init", model.id)));
                }
            }
            Generation::Generate(slug) => {
                let images = count("images");
                let very_low = extras.quality.as_deref() == Some("very_low");
                if count("mask") > 0 {
                    if images == 0 {
                        return refuse("a mask edits a source image: send one with role init");
                    }
                    if extras.size.is_some() || extras.resolution.is_some() {
                        // Only 4.6 has a tier to leave out.
                        return refuse(if slug == Self::V4_6 {
                            "with a mask the output is the source image's size; send no size or resolution"
                        } else {
                            "with a mask the output is the source image's size; send no size"
                        });
                    }
                    if images > 4 {
                        return refuse("takes at most 3 other images beside a mask");
                    }
                }
                if slug != Self::V4_6 {
                    if very_low && images == 0 {
                        return refuse("quality very_low needs a source image");
                    }
                    return Ok(());
                }
                if extras.size.is_some() && extras.resolution.is_some() {
                    return refuse("send an exact size or a resolution, not both");
                }
                if very_low && (extras.resolution.as_deref() == Some("4K") || super::asked_size(extras).is_some_and(|size| !Self::very_low_makes(size))) {
                    return refuse("quality very_low makes at most 2048x2048 pixels, with no side over 4608");
                }
            }
            Generation::Remix(_) if extras.size.is_some() && extras.resolution.is_some() => {
                return refuse("send an exact size or a resolution, not both");
            }
            Generation::V2Seedream if extras.size.is_some() && (extras.resolution.is_some() || extras.aspect_ratio.is_some()) => {
                return refuse("send an exact size, or resolution and/or aspect_ratio");
            }
            _ => {}
        }
        Ok(())
    }

    /// Ideogram 4.5 and 4.6, SVGs and background replacement run as jobs.
    fn resumable(&self, model: &ModelSchema) -> bool {
        Self::generation(&model.id).is_some_and(Generation::is_job)
    }

    /// One look at an accepted job, read as `generate` reads it.
    async fn poll_job(&self, model: &str, job: &str, resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        let kind = resume.map_or(&Value::Null, |kept| &kept["generation_kind"]);
        super::look_again(self.look(job, kind, Self::generation(model)), |done| self.image_of(done)).await
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let generation =
            Self::generation(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "ideogram".into() })?;
        // The quote asked the same before anything was reserved; here a mask
        // litegen drew from a region is among the images too.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        // The v2 endpoint, `{content}/{action}/{model}`, for each multipart arm.
        let endpoint = match generation {
            Generation::PreciseEdit(slug) => Some(format!("image/precise-edit/{slug}")),
            Generation::Generate(slug) | Generation::V2Resold(slug) => Some(format!("image/generate/{slug}")),
            Generation::Remix(slug) => Some(format!("image/remix/{slug}")),
            Generation::V2Seedream => Some("image/generate/seedream-5-5".to_string()),
            Generation::SvgGenerate => Some("svg/generate/ideogram-vector-1".to_string()),
            Generation::SvgVectorize => Some("svg/vectorize/ideogram-vector-1".to_string()),
            Generation::RemoveBackground => Some("image/remove-background/ideogram-1".to_string()),
            Generation::ReplaceBackground => Some("image/replace-background/ideogram-3".to_string()),
            Generation::V3 | Generation::V4 | Generation::V2PImage | Generation::V2Transparent(_) => None,
        };
        if let Some(endpoint) = endpoint {
            let fields = Self::v2_fields(generation, base, extras, materialized);
            let form = Self::v2_form(model, extras, materialized, fields)?;
            let request = self.api.post(&format!("v2/{endpoint}"))?.multipart(form);
            return if generation.is_job() { self.run_job(generation, request, extras).await } else { self.send(request).await };
        }
        if generation == Generation::V2PImage {
            return self.generate_p_image(base, extras).await;
        }
        if let Generation::V2Transparent(slug) = generation {
            return self.generate_transparent(slug, model, base, extras).await;
        }
        if generation == Generation::V4 {
            let mut form = Form::new();
            for (k, v) in Self::v4_fields(model, base, extras) {
                form = form.text(k, v);
            }
            return self.send(self.api.post("v1/ideogram-v4/generate")?.multipart(form)).await;
        }

        let speed = Self::rendering_speed(&model.id);

        // Collect the common string fields once (shared by JSON + multipart).
        let mut fields: Vec<(&str, String)> = vec![("prompt", base.prompt.clone())];
        // "aspect_ratio … Cannot be combined with resolution": an exact size
        // (`resolution`, the ResolutionV3 enum) wins, and the ratio it already
        // fixes is not sent beside it.
        // @see https://developer.ideogram.ai/openapi/ideogram-api-v1.json (2026-11-03)
        if let Some(size) = extras.size.as_deref() {
            fields.push(("resolution", size.to_string()));
        } else if let Some(ar) = extras.aspect_ratio.as_deref() {
            fields.push(("aspect_ratio", Self::ideogram_aspect(ar)));
        }
        if let Some(s) = speed {
            fields.push(("rendering_speed", s.to_string()));
        }
        if let Some(np) = base.negative_prompt.as_deref() {
            fields.push(("negative_prompt", np.to_string()));
        }
        if let Some(seed) = base.seed {
            fields.push(("seed", seed.to_string()));
        }
        if let Some(style) = extras.style.as_deref() {
            fields.push(("style_type", style.to_string()));
        }

        let has_refs = materialized.refs.iter().any(|r| matches!(r.form, MaterializedRefForm::MultipartField { .. }));

        let request = self.api.post("v1/ideogram-v3/generate")?;
        let request = if has_refs {
            // multipart/form-data: text fields + reference-image file parts.
            let mut form = Form::new();
            for (k, v) in &fields {
                form = form.text(k.to_string(), v.clone());
            }
            // Extras as text parts. The spec does not say how multipart
            // carries a list or an object: `style_codes` ("A list of
            // 8-character hexadecimal codes") goes as repeated parts,
            // `color_palette` as JSON text.
            for (k, v) in Self::v3_extras(model, extras) {
                match v {
                    Value::String(text) => form = form.text(k.clone(), text.clone()),
                    Value::Array(items) => {
                        for item in items {
                            form = form.text(k.clone(), item.as_str().map(str::to_string).unwrap_or_else(|| item.to_string()));
                        }
                    }
                    other => form = form.text(k.clone(), other.to_string()),
                }
            }
            for r in &materialized.refs {
                if let MaterializedRefForm::MultipartField { field_name, .. } = &r.form {
                    form = form.part(field_name.clone(), r.form.to_part(field_name)?);
                }
            }
            request.multipart(form)
        } else {
            // JSON body for prompt-only requests.
            let mut body = serde_json::Map::new();
            for (k, v) in &fields {
                // The seed is a number in JSON.
                let val = match *k {
                    "seed" => v.parse::<i64>().map(Value::from).unwrap_or(Value::String(v.clone())),
                    _ => Value::String(v.clone()),
                };
                body.insert(k.to_string(), val);
            }
            for (k, v) in Self::v3_extras(model, extras) {
                body.insert(k.clone(), v.clone());
            }
            with_json(request, Value::Object(body))
        };

        self.send(request).await
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::BaseGenerationRequest;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> IdeogramProvider {
        let mut p = IdeogramProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: " id-key".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("id-key".to_string());
        p.configure(cfg);
        p.public_assets_only = false;
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(),
            model: model.to_string(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None,
            resolution: None,
            aspect_ratio: Some("16:9".to_string()),
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "url".to_string(),
            edit: None,
            views: Vec::new(),
            extra: None,
            output_format: None,
            background: None,
            expand: None,
            layout: None,
            mask_prompt: None,
            preserve_unmasked: None,
            feather_px: None,
            palette: None,
            directions: None,
        }
    }

    /// S6 I1: Ideogram bills the generation once it answers, so a result
    /// that will not download is never asked for by a second generation.
    #[tokio::test]
    async fn a_result_that_will_not_download_is_never_generated_again() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/ideogram-v3/generate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{ "url": "http://127.0.0.1:1/gone.png", "seed": 1, "is_image_safe": true }]
            })))
            .mount(&server)
            .await;
        let materialized = MaterializedRequest { refs: vec![] };
        let err = make_provider(&server.uri())
            .generate(&ref_schema("ideogram/ideogram-v3"), &make_base("x", "ideogram/ideogram-v3"), &make_extras(), &materialized)
            .await
            .unwrap_err();
        assert!(!err.is_retryable(), "{err:?}");
    }

    /// A gateway's 5xx page and a 429 turned the call away, judged by their
    /// status before any parse; a 400 is Ideogram's refusal.
    #[tokio::test]
    async fn a_gateway_page_or_a_rate_limit_may_be_sent_again() {
        for (status, body, retryable) in [(503, "<html>bad gateway</html>", true), (429, "slow down", true), (400, "{\"error\":\"bad\"}", false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&server).await;
            let materialized = MaterializedRequest { refs: vec![] };
            let err = make_provider(&server.uri())
                .generate(&ref_schema("ideogram/ideogram-v3"), &make_base("x", "ideogram/ideogram-v3"), &make_extras(), &materialized)
                .await
                .unwrap_err();
            assert!(
                matches!(&err, ProviderError::RequestFailed { retryable: r, status_code: Some(s), .. } if *r == retryable && *s == status),
                "{status}: {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn generates_ideogram_v3_json() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/img.png", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/v1/ideogram-v3/generate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": "2026-05-30T00:00:00Z",
                "data": [{ "url": image_url.clone(), "seed": 42, "is_image_safe": true, "resolution": "1344x768" }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"IDEOGRAMPNG".to_vec()).insert_header("content-type", "image/png"))
            .mount(&image_server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("ideogram/ideogram-v3");
        let base = make_base("a vintage travel poster of Mars", "ideogram/ideogram-v3");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![] };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, b"IDEOGRAMPNG");

        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        assert_eq!(post.headers.get("api-key").unwrap(), "id-key");
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(body["prompt"], "a vintage travel poster of Mars");
        assert_eq!(body["aspect_ratio"], "16x9"); // ':' -> 'x'
    }

    // ─── Ideogram 4.0: POST /v1/ideogram-v4/generate ────────────────────────
    // @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (post_generate_image_v4)

    /// Extract a simple text field's value out of a multipart/form-data body.
    fn multipart_field(body: &[u8], name: &str) -> Option<String> {
        let s = String::from_utf8_lossy(body).into_owned();
        let marker = format!("name=\"{name}\"");
        let at = s.find(&marker)? + marker.len();
        let rest = &s[at..];
        let value_at = rest.find("\r\n\r\n")? + 4;
        let value = &rest[value_at..];
        let end = value.find("\r\n")?;
        Some(value[..end].to_string())
    }

    fn v4_extras(size: Option<&str>) -> ImageExtras {
        ImageExtras { size: size.map(str::to_string), resolution: None, aspect_ratio: None, ..make_extras() }
    }

    /// Start an image host serving b"V4PNG", then mount the v4 generate
    /// response built from that host's image URL. Returns (api, image host).
    async fn mock_v4(respond: impl FnOnce(String) -> ResponseTemplate) -> (MockServer, MockServer) {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"V4PNG".to_vec()).insert_header("content-type", "image/png"))
            .mount(&image_server)
            .await;
        Mock::given(method("POST")).and(path("/v1/ideogram-v4/generate")).respond_with(respond(format!("{}/v4.png", image_server.uri()))).mount(&server).await;
        (server, image_server)
    }

    fn v4_ok(image_url: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "response_type": "url",
            "created": "2026-09-11T00:00:00Z",
            "data": [{ "url": image_url, "prompt": "a cat, magic-prompted", "resolution": "1280x720", "is_image_safe": true, "seed": 7 }]
        }))
    }

    fn empty_materialized() -> MaterializedRequest {
        MaterializedRequest { refs: vec![] }
    }

    #[test]
    fn only_the_v4_ids_route_to_the_v4_endpoint() {
        for id in ["ideogram/ideogram-v4", "ideogram/ideogram-v4-turbo", "ideogram/ideogram-v4-quality"] {
            assert_eq!(IdeogramProvider::generation(id), Some(Generation::V4), "{id}");
        }
        for id in ["ideogram/ideogram-v3", "ideogram/ideogram-v3-turbo", "ideogram/ideogram-v3-quality"] {
            assert_eq!(IdeogramProvider::generation(id), Some(Generation::V3), "{id}");
        }
    }

    /// Text-only submit: multipart to the v4 path with `text_prompt` (not
    /// `prompt`), `resolution` from `size`, the Api-Key header, and none of the
    /// v3-only fields. The default tier sends no `rendering_speed`.
    #[tokio::test]
    async fn v4_submits_multipart_text_prompt_to_the_v4_path() {
        let (server, _img) = mock_v4(|url| v4_ok(&url)).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("ideogram/ideogram-v4");
        let base = make_base("a neon sign that says OPEN", "ideogram/ideogram-v4");
        let out = provider.generate(&schema, &base, &v4_extras(Some("1280x720")), &empty_materialized()).await.expect("generate");
        assert_eq!(out.data, b"V4PNG");
        assert_eq!(out.metadata.get("seed"), Some(&json!(7)));

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        let post = &received[0];
        assert_eq!(post.url.path(), "/v1/ideogram-v4/generate");
        assert_eq!(post.headers.get("api-key").unwrap(), "id-key");
        let ct = post.headers.get("content-type").unwrap().to_str().unwrap();
        assert!(ct.starts_with("multipart/form-data"), "content-type {ct}");
        assert_eq!(multipart_field(&post.body, "text_prompt").as_deref(), Some("a neon sign that says OPEN"));
        assert_eq!(multipart_field(&post.body, "resolution").as_deref(), Some("1280x720"));
        for absent in ["prompt", "rendering_speed", "aspect_ratio", "num_images", "seed", "style_type", "negative_prompt"] {
            assert_eq!(multipart_field(&post.body, absent), None, "{absent} must not be sent to v4");
        }
    }

    /// The -turbo / -quality rows send their tier; allowlisted extras pass as
    /// text, and keys outside the allowlist are not forwarded.
    #[tokio::test]
    async fn v4_tiers_send_rendering_speed_and_allowlisted_extras() {
        for (id, speed) in [("ideogram/ideogram-v4-turbo", "TURBO"), ("ideogram/ideogram-v4-quality", "QUALITY")] {
            let (server, _img) = mock_v4(|url| v4_ok(&url)).await;

            let provider = make_provider(&server.uri());
            let schema = ref_schema(id);
            let mut extras = v4_extras(None);
            extras.extra = Some(json!({ "enable_copyright_detection": true, "magic_prompt": "OFF" }));
            provider.generate(&schema, &make_base("a cat", id), &extras, &empty_materialized()).await.expect("generate");

            let body = &server.received_requests().await.unwrap()[0].body;
            assert_eq!(multipart_field(body, "rendering_speed").as_deref(), Some(speed), "{id}");
            assert_eq!(multipart_field(body, "enable_copyright_detection").as_deref(), Some("true"), "{id}");
            assert_eq!(multipart_field(body, "magic_prompt"), None, "{id}: not in the v4 allowlist");
            assert_eq!(multipart_field(body, "resolution"), None, "{id}: no size, no resolution");
        }
    }

    /// Vendor failures surface as errors carrying the vendor's message: a 400
    /// (e.g. FLASH on v4) and the 422 safety error `{"error": …}`.
    #[tokio::test]
    async fn v4_vendor_errors_carry_the_vendor_message() {
        for (status, body) in
            [(400, json!({ "detail": "rendering_speed=FLASH is not supported for Ideogram V4" })), (422, json!({ "error": "Prompt failed the safety check" }))]
        {
            let (server, _img) = mock_v4(|_| ResponseTemplate::new(status).set_body_json(body.clone())).await;
            let provider = make_provider(&server.uri());
            let err = provider
                .generate(&ref_schema("ideogram/ideogram-v4"), &make_base("x", "ideogram/ideogram-v4"), &v4_extras(None), &empty_materialized())
                .await
                .expect_err("vendor error must fail");
            match err {
                ProviderError::RequestFailed { message, status_code, provider_error, retryable } => {
                    assert_eq!(status_code, Some(status));
                    assert_eq!(provider_error, Some(body.clone()));
                    let vendor_text = body.as_object().unwrap().values().next().unwrap().as_str().unwrap();
                    assert!(message.contains(vendor_text), "{message}");
                    assert!(!retryable);
                }
                other => panic!("expected RequestFailed, got {other:?}"),
            }
        }
    }

    /// A 200 without a usable image fails instead of fetching nothing: an
    /// empty `data`, and `url: null` with `is_image_safe: false`.
    #[tokio::test]
    async fn v4_success_without_an_image_url_fails() {
        for (body, expect) in [
            (json!({ "created": "2026-09-11T00:00:00Z", "data": [] }), "missing data[0].url"),
            (
                json!({ "created": "2026-09-11T00:00:00Z", "data": [{ "url": null, "prompt": "p", "resolution": "1024x1024", "is_image_safe": false, "seed": 1 }] }),
                "is_image_safe is false",
            ),
        ] {
            let (server, _img) = mock_v4(|_| ResponseTemplate::new(200).set_body_json(body)).await;
            let provider = make_provider(&server.uri());
            let err = provider
                .generate(&ref_schema("ideogram/ideogram-v4"), &make_base("x", "ideogram/ideogram-v4"), &v4_extras(None), &empty_materialized())
                .await
                .expect_err("no image must fail");
            assert!(err.to_string().contains(expect), "{err}");
        }
    }

    // ─── Ideogram audit, 2026-10-30 ─────────────────────────────────────────

    /// F11: every catalog row has its own endpoint, and an id with none is
    /// refused rather than run as Ideogram 3.0.
    #[test]
    fn every_catalog_row_has_its_own_endpoint_and_an_unknown_id_is_refused() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        // Video rows are video/ideogram.rs's (its own resolution test).
        for m in catalog.for_provider("ideogram").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            assert!(IdeogramProvider::generation(&m.id).is_some(), "{} has no arm", m.id);
        }
        assert!(IdeogramProvider::generation("ideogram/ideogram-9").is_none());
    }

    /// Ideogram answers every 3.0 generate with a 400, so only the outbound
    /// body matters.
    async fn refusing_v3() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/ideogram-v3/generate"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" })))
            .mount(&server)
            .await;
        server
    }

    /// F4: on 3.0 `extra` carries only the row's allowlist, and never over
    /// what litegen sends (`rendering_speed` QUALITY on a TURBO row would bill
    /// another tier, `num_images` more images).
    #[tokio::test]
    async fn a_3_0_request_sends_only_allowlisted_extras_and_never_over_what_litegen_sends() {
        let server = refusing_v3().await;
        let mut extras = make_extras();
        extras.extra = Some(json!({
            "prompt": "other", "rendering_speed": "QUALITY", "num_images": 4, "magic_prompt": "OFF", "not_allowlisted": 1
        }));
        let _ = make_provider(&server.uri())
            .generate(&ref_schema("ideogram/ideogram-v3-turbo"), &make_base("a lantern", "ideogram/ideogram-v3-turbo"), &extras, &empty_materialized())
            .await;
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["prompt"], "a lantern");
        assert_eq!(body["rendering_speed"], "TURBO");
        assert!(body.get("num_images").is_none() && body.get("not_allowlisted").is_none(), "{body}");
        assert_eq!(body["magic_prompt"], "OFF");
    }

    /// F4: with reference images the body is multipart, and an allowlisted
    /// list (`style_codes`, "A list of 8-character hexadecimal codes") or
    /// object (`color_palette`) goes too, not only strings. The spec does not
    /// say how multipart carries them: a list as repeated parts, an object as
    /// JSON text.
    /// @see <https://developer.ideogram.ai/v1/api-reference/generate-images/generate-v3> (2026-10-30)
    #[tokio::test]
    async fn a_3_0_request_with_references_sends_every_allowlisted_extra() {
        let server = refusing_v3().await;
        let mut extras = make_extras();
        extras.extra = Some(json!({
            "style_codes": ["AAAAAAAA", "BBBBBBBB"], "color_palette": { "name": "EMBER" }, "rendering_speed": "QUALITY"
        }));
        let refs = MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "style".into(),
                form: MaterializedRefForm::MultipartField {
                    field_name: "style_reference_images".into(),
                    bytes: bytes::Bytes::from_static(b"\x89PNG\r\n\x1a\n"),
                    content_type: "image/png".into(),
                },
                time_s: None,
            }],
        };
        let _ = make_provider(&server.uri())
            .generate(&ref_schema("ideogram/ideogram-v3-turbo"), &make_base("x", "ideogram/ideogram-v3-turbo"), &extras, &refs)
            .await;
        let received = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&received[0].body).to_string();
        assert_eq!(body.matches("name=\"style_codes\"").count(), 2, "{body}");
        assert!(body.contains("AAAAAAAA") && body.contains("BBBBBBBB"), "{body}");
        assert_eq!(multipart_field(&received[0].body, "color_palette").as_deref(), Some("{\"name\":\"EMBER\"}"));
        assert_eq!(body.matches("name=\"rendering_speed\"").count(), 1, "{body}");
        assert_eq!(multipart_field(&received[0].body, "rendering_speed").as_deref(), Some("TURBO"));
    }

    // ─── Vendor feature audit, 2026-11-03 ───────────────────────────────────

    /// 3.0: "aspect_ratio … Output aspect ratio. Cannot be combined with
    /// resolution." An exact size goes as `resolution` and the ratio it already
    /// fixes is not sent beside it; a ratio alone still goes.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (2026-11-03)
    #[tokio::test]
    async fn a_3_0_size_goes_as_resolution_without_an_aspect_ratio() {
        let server = refusing_v3().await;
        let provider = make_provider(&server.uri());
        let id = "ideogram/ideogram-v3";
        let mut both = make_extras();
        both.size = Some("1024x1024".into());
        both.aspect_ratio = Some("16:9".into());
        let _ = provider.generate(&ref_schema(id), &make_base("x", id), &both, &MaterializedRequest { refs: vec![] }).await;
        let _ = provider.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &MaterializedRequest { refs: vec![] }).await;
        let received = server.received_requests().await.unwrap();
        let sized: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(sized["resolution"], "1024x1024", "{sized}");
        assert!(sized.get("aspect_ratio").is_none(), "{sized}");
        let ratio: Value = serde_json::from_slice(&received[1].body).unwrap();
        assert_eq!(ratio["aspect_ratio"], "16x9", "{ratio}");
        assert!(ratio.get("resolution").is_none(), "{ratio}");
    }

    fn parts(fields: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: fields
                .iter()
                .map(|f| crate::proxy::materializer::MaterializedRef {
                    role: match *f {
                        "image" => "init",
                        "mask" => "mask",
                        _ => "reference",
                    }
                    .into(),
                    form: MaterializedRefForm::MultipartField {
                        field_name: (*f).into(),
                        bytes: bytes::Bytes::from_static(b"\x89PNG\r\n\x1a\n"),
                        content_type: "image/png".into(),
                    },
                    time_s: None,
                })
                .collect(),
        }
    }

    /// Precise Edit: "`reference_images` … Optional images to guide the edit
    /// (max 4 …). A request with a `mask` can include at most three, because
    /// the mask takes up one reference slot." Each goes as its own
    /// `reference_images` part; four beside a mask (one litegen drew from a
    /// region counts) are refused before anything is sent.
    /// @see <https://developer.ideogram.ai/v2/api-reference/images/precise-edit/ideogram-4-5.md> (2026-11-03)
    #[tokio::test]
    async fn a_masked_precise_edit_takes_at_most_three_references() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/image/precise-edit/ideogram-4-5"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" })))
            .mount(&server)
            .await;
        let provider = make_provider(&server.uri());
        let id = "ideogram/ideogram-4-5-precise-edit";
        let r = "reference_images";
        let err = provider.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &parts(&["image", "mask", r, r, r, r])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
        for fields in [&["image", r, r, r, r][..], &["image", "mask", r, r, r][..]] {
            let _ = provider.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &parts(fields)).await;
        }
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 2);
        for (req, n) in received.iter().zip([4, 3]) {
            let body = String::from_utf8_lossy(&req.body).to_string();
            assert_eq!(body.matches("name=\"reference_images\"").count(), n, "{body}");
        }
    }

    // ─── Ideogram 4.5: POST /v2/image/generate/ideogram-4-5 ────────────────
    // @see <https://developer.ideogram.ai/v2/api-reference/images/generate/ideogram-4-5.md> (2026-11-03)

    /// Source images as 4.5 takes them: (role, multipart field, a byte tag).
    fn parts_45(items: &[(&str, &str, &'static [u8])]) -> MaterializedRequest {
        MaterializedRequest {
            refs: items
                .iter()
                .map(|(role, field, tag)| crate::proxy::materializer::MaterializedRef {
                    role: (*role).into(),
                    form: MaterializedRefForm::MultipartField {
                        field_name: (*field).into(),
                        bytes: bytes::Bytes::from_static(tag),
                        content_type: "image/png".into(),
                    },
                    time_s: None,
                })
                .collect(),
        }
    }

    async fn refusing_45() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/image/generate/ideogram-4-5"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" })))
            .mount(&server)
            .await;
        server
    }

    fn extras_45() -> ImageExtras {
        ImageExtras { aspect_ratio: None, ..make_extras() }
    }

    /// "POST https://api.ideogram.ai/v2/image/generate/ideogram-4-5" as
    /// multipart: prompt, size, quality, background and seed as their own
    /// fields; `extra` adds `magic_prompt` but cannot replace a field litegen
    /// sends, nor ask for more than one image.
    #[tokio::test]
    async fn ideogram_4_5_generates_with_its_own_fields() {
        let server = refusing_45().await;
        let id = "ideogram/ideogram-4-5";
        let mut base = make_base("a lighthouse", id);
        base.seed = Some(7);
        let mut extras = extras_45();
        extras.size = Some("2048x2048".into());
        extras.quality = Some("high".into());
        extras.background = Some("transparent".into());
        extras.extra = Some(json!({ "magic_prompt": "off", "quality": "low", "num_images": 4, "prompt": "other" }));
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &base, &extras, &empty_materialized()).await;
        let req = &server.received_requests().await.unwrap()[0];
        assert_eq!(req.url.path(), "/v2/image/generate/ideogram-4-5");
        for (field, want) in
            [("prompt", "a lighthouse"), ("size", "2048x2048"), ("quality", "high"), ("background", "transparent"), ("seed", "7"), ("magic_prompt", "off")]
        {
            assert_eq!(multipart_field(&req.body, field).as_deref(), Some(want), "{field}");
        }
        let body = String::from_utf8_lossy(&req.body).to_string();
        assert!(!body.contains("name=\"num_images\"") && !body.contains("name=\"images\""), "{body}");
        assert_eq!(body.matches("name=\"quality\"").count(), 1, "{body}");
    }

    /// Nano Banana resold on Ideogram v2 (`POST /v2/image/generate/nano-banana-2`,
    /// multipart): prompt, the images (the edited one first), aspect_ratio,
    /// `resolution_tier` (litegen's tier), one image ("num_images" 1). Its body
    /// has no `seed`, and `async` and `webhook_url` never go out.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)
    #[tokio::test]
    async fn nano_banana_through_ideogram_sends_its_own_fields() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" }))).mount(&server).await;
        let id = "ideogram/nano-banana-2";
        let mut base = make_base("a koi pond", id);
        base.seed = Some(7);
        base.n = 3;
        let mut extras = extras_45();
        extras.aspect_ratio = Some("21:9".into());
        extras.resolution = Some("2K".into());
        let refs = parts_45(&[("reference", "images", b"REF-A"), ("init", "images", b"INIT")]);
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &base, &extras, &refs).await;
        let req = &server.received_requests().await.unwrap()[0];
        assert_eq!(req.url.path(), "/v2/image/generate/nano-banana-2");
        for (field, want) in [("prompt", "a koi pond"), ("aspect_ratio", "21:9"), ("resolution_tier", "2K"), ("num_images", "1")] {
            assert_eq!(multipart_field(&req.body, field).as_deref(), Some(want), "{field}");
        }
        let body = String::from_utf8_lossy(&req.body).to_string();
        assert!(body.find("INIT").unwrap() < body.find("REF-A").unwrap(), "the edited image first: {body}");
        for absent in ["seed", "async", "webhook_url"] {
            assert_eq!(multipart_field(&req.body, absent), None, "{absent}");
        }
        // Nano Banana 2.1 has the same request at its own path.
        let id = "ideogram/nano-banana-2-1";
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a koi pond", id), &extras_45(), &empty_materialized()).await;
        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent[1].url.path(), "/v2/image/generate/nano-banana-2-1");
        assert_eq!(multipart_field(&sent[1].body, "resolution_tier").as_deref(), Some("1K"));
        // So has Nano Banana 3, with a `background`: "`transparent` returns images with an alpha channel".
        let id = "ideogram/nano-banana-3";
        let cutout = ImageExtras { background: Some("transparent".into()), ..extras_45() };
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a koi pond", id), &cutout, &empty_materialized()).await;
        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent[2].url.path(), "/v2/image/generate/nano-banana-3");
        assert_eq!(multipart_field(&sent[2].body, "background").as_deref(), Some("transparent"));
    }

    /// P-Image on Ideogram v2 (`POST /v2/image/generate/p-image-ideogram`,
    /// JSON): prompt, `quality` (the row's default, medium, when none is
    /// asked), `resolution` as Ideogram's "1k" | "2k", aspect_ratio as "16x9",
    /// seed, one image; `async` and `webhook_url` never go out.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-11-04)
    #[tokio::test]
    async fn p_image_through_ideogram_sends_its_json_fields() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" }))).mount(&server).await;
        let id = "ideogram/p-image-ideogram";
        let mut base = make_base("a paper boat", id);
        base.seed = Some(7);
        base.n = 3;
        let mut extras = extras_45();
        extras.quality = Some("high".into());
        extras.resolution = Some("2K".into());
        extras.aspect_ratio = Some("16:9".into());
        let p = make_provider(&server.uri());
        let _ = p.generate(&ref_schema(id), &base, &extras, &empty_materialized()).await;
        let _ = p.generate(&ref_schema(id), &make_base("a paper boat", id), &extras_45(), &empty_materialized()).await;
        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].url.path(), "/v2/image/generate/p-image-ideogram");
        let body: serde_json::Value = serde_json::from_slice(&received[0].body).expect("a JSON body");
        assert_eq!(body, json!({ "prompt": "a paper boat", "num_images": 1, "quality": "high", "resolution": "2k", "aspect_ratio": "16x9", "seed": 7 }));
        let plain: serde_json::Value = serde_json::from_slice(&received[1].body).expect("a JSON body");
        assert_eq!((plain["quality"].as_str(), plain["resolution"].as_str()), (Some("medium"), Some("1k")), "the row's defaults go out: {plain}");
    }

    /// "The first image is the one being edited; any others are extra
    /// references": the `init` goes first whatever order the request listed
    /// them in, then each reference, then the mask.
    #[tokio::test]
    async fn ideogram_4_5_sends_the_edited_image_first() {
        let server = refusing_45().await;
        let id = "ideogram/ideogram-4-5";
        let refs = parts_45(&[("reference", "images", b"REF-A"), ("mask", "mask", b"MASK"), ("init", "images", b"INIT"), ("reference", "images", b"REF-B")]);
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &extras_45(), &refs).await;
        let body = String::from_utf8_lossy(&server.received_requests().await.unwrap()[0].body).to_string();
        let at = |tag: &str| body.find(tag).unwrap_or_else(|| panic!("{tag} missing: {body}"));
        assert!(at("INIT") < at("REF-A") && at("REF-A") < at("REF-B") && at("REF-B") < at("MASK"), "{body}");
        assert_eq!((body.matches("name=\"images\"").count(), body.matches("name=\"mask\"").count()), (3, 1), "{body}");
    }

    /// What 4.5 cannot make is refused before any call: "`very_low` … requires
    /// source images"; "With a mask, the output is always the first source
    /// image's own size, so `size` cannot be set"; "A masked request can
    /// include at most three other source images"; a mask needs an image.
    #[tokio::test]
    async fn what_ideogram_4_5_cannot_make_is_refused_before_any_call() {
        let server = refusing_45().await;
        let id = "ideogram/ideogram-4-5";
        let p = make_provider(&server.uri());
        let none = empty_materialized();
        let very_low = ImageExtras { quality: Some("very_low".into()), ..extras_45() };
        let sized = ImageExtras { size: Some("1024x1024".into()), ..extras_45() };
        let plain = extras_45();
        let masked = parts_45(&[("init", "images", b"I"), ("mask", "mask", b"M")]);
        let crowded = parts_45(&[
            ("init", "images", b"I"),
            ("reference", "images", b"A"),
            ("reference", "images", b"B"),
            ("reference", "images", b"C"),
            ("reference", "images", b"D"),
            ("mask", "mask", b"M"),
        ]);
        let mask_only = parts_45(&[("mask", "mask", b"M")]);
        for (extras, refs, why) in [
            (&very_low, &none, "very_low without source images"),
            (&sized, &masked, "a size beside a mask"),
            (&plain, &crowded, "four others beside a mask"),
            (&plain, &mask_only, "a mask with no image"),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), extras, refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{why}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
    }

    // ─── Ideogram 4.6, remix, transparent output, vectors and backgrounds ───
    // @see <https://developer.ideogram.ai/openapi/ideogram-api-v2.json> (2026-12-23)

    /// An Ideogram that refuses every call: only what was sent matters.
    async fn refusing() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "stop" }))).mount(&server).await;
        server
    }

    /// An Ideogram that takes every job as `gen_1`, answers its poll with
    /// `poll` (given the server's address) and serves `file` at `/result`.
    async fn running_jobs(poll: impl Fn(&str) -> ResponseTemplate, file: &[u8]) -> MockServer {
        let server = MockServer::start().await;
        let answer = poll(&server.uri());
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "generation_kind": "workflow", "generation_id": "gen_1" })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/v2/generations/gen_1")).respond_with(answer).mount(&server).await;
        Mock::given(method("GET")).and(path("/result")).respond_with(ResponseTemplate::new(200).set_body_bytes(file.to_vec())).mount(&server).await;
        server
    }

    /// A multipart request's parts in order: (field, its text or file bytes).
    fn form_parts(r: &wiremock::Request) -> Vec<(String, String)> {
        let ct = r.headers.get("content-type").unwrap().to_str().unwrap().to_string();
        let boundary = ct.split("boundary=").nth(1).expect("a multipart body").trim_matches('"').to_string();
        String::from_utf8_lossy(&r.body)
            .split(&format!("--{boundary}"))
            .filter_map(|part| {
                let name = part.split("name=\"").nth(1)?.split('"').next()?.to_string();
                Some((name, part.split("\r\n\r\n").nth(1)?.trim_end_matches("\r\n").to_string()))
            })
            .collect()
    }

    fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
        want.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// Ideogram 4.6 generate names its tier: `size` "auto" is only "currently
    /// 2K", while "auto_2k" and "auto_4k" "always render it at 2K or 4K"; an
    /// exact size goes instead of a tier; with a mask neither does ("the
    /// output is always the first source image's own size, so `size` cannot be
    /// set"). Quality, background, seed and the allowlisted extras are its
    /// own fields; litegen asks for one image, `num_images`' default.
    #[tokio::test]
    async fn ideogram_4_6_names_its_output_tier() {
        let server = refusing().await;
        let p = make_provider(&server.uri());
        let id = "ideogram/ideogram-4-6";
        let at =
            |resolution: Option<&str>, size: Option<&str>| ImageExtras { resolution: resolution.map(Into::into), size: size.map(Into::into), ..extras_45() };
        let masked = parts_45(&[("mask", "mask", b"MASK"), ("reference", "images", b"REF"), ("init", "images", b"INIT")]);
        for (extras, refs) in [(at(None, None), &empty_materialized()), (at(Some("4K"), None), &empty_materialized()), (at(None, None), &masked)] {
            let _ = p.generate(&ref_schema(id), &make_base("a lighthouse", id), &extras, refs).await;
        }
        let mut base = make_base("a lighthouse", id);
        base.seed = Some(7);
        let mut sized = at(None, Some("4096x2048"));
        sized.quality = Some("high".into());
        sized.background = Some("transparent".into());
        sized.extra = Some(json!({ "magic_prompt": "off", "num_images": 4, "size": "auto_4k" }));
        let _ = p.generate(&ref_schema(id), &base, &sized, &empty_materialized()).await;
        let sent = server.received_requests().await.unwrap();
        assert!(sent.len() == 4 && sent.iter().all(|r| r.url.path() == "/v2/image/generate/ideogram-4-6"));
        assert_eq!(form_parts(&sent[0]), pairs(&[("prompt", "a lighthouse"), ("size", "auto_2k"), ("async", "true")]));
        assert_eq!(form_parts(&sent[1]), pairs(&[("prompt", "a lighthouse"), ("size", "auto_4k"), ("async", "true")]));
        assert_eq!(form_parts(&sent[2]), pairs(&[("prompt", "a lighthouse"), ("async", "true"), ("images", "INIT"), ("images", "REF"), ("mask", "MASK")]));
        let mut got = form_parts(&sent[3]);
        got.sort();
        assert_eq!(
            got,
            pairs(&[
                ("async", "true"),
                ("background", "transparent"),
                ("magic_prompt", "off"),
                ("prompt", "a lighthouse"),
                ("quality", "high"),
                ("seed", "7"),
                ("size", "4096x2048")
            ])
        );
    }

    /// What 4.6 cannot make is refused before any call: a mask with a size or
    /// a tier, with no image, or beside four others; a size and a tier at
    /// once; and `very_low` past "at most 2048x2048 pixels and no side …
    /// longer than 4608px" ("`auto_4k` is not available at `very_low`").
    /// Unlike 4.5, `very_low` needs no source image.
    #[tokio::test]
    async fn what_ideogram_4_6_cannot_make_is_refused_before_any_call() {
        let server = refusing().await;
        let p = make_provider(&server.uri());
        let id = "ideogram/ideogram-4-6";
        let at = |quality: Option<&str>, resolution: Option<&str>, size: Option<&str>| ImageExtras {
            quality: quality.map(Into::into),
            resolution: resolution.map(Into::into),
            size: size.map(Into::into),
            ..extras_45()
        };
        let none = empty_materialized();
        let masked = parts_45(&[("init", "images", b"I"), ("mask", "mask", b"M")]);
        let mask_only = parts_45(&[("mask", "mask", b"M")]);
        let r = ("reference", "images", &b"R"[..]);
        let crowded = parts_45(&[("init", "images", b"I"), r, r, r, r, ("mask", "mask", b"M")]);
        for (extras, refs, why) in [
            (at(None, None, Some("1024x1024")), &masked, "a size beside a mask"),
            (at(None, Some("4K"), None), &masked, "a tier beside a mask"),
            (at(None, None, None), &mask_only, "a mask with no image"),
            (at(None, None, None), &crowded, "four others beside a mask"),
            (at(None, Some("4K"), Some("1024x1024")), &none, "a size and a tier"),
            (at(Some("very_low"), Some("4K"), None), &none, "very_low at 4K"),
            (at(Some("very_low"), None, Some("2560x2560")), &none, "very_low over 2048x2048"),
            (at(Some("very_low"), None, Some("4640x896")), &none, "very_low with a side over 4608"),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{why}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
        for extras in [at(Some("very_low"), None, None), at(Some("very_low"), None, Some("2048x2048"))] {
            let _ = p.generate(&ref_schema(id), &make_base("x", id), &extras, &none).await;
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 2, "very_low from text is made");
    }

    /// Precise Edit on 4.6 takes 4.5's request at its own path.
    #[tokio::test]
    async fn precise_edit_4_6_has_its_own_path() {
        let server = refusing().await;
        let id = "ideogram/ideogram-4-6-precise-edit";
        let refs = parts(&["image", "mask", "reference_images"]);
        let extras = ImageExtras { quality: Some("low".into()), extra: Some(json!({ "enable_copyright_detection": true })), ..extras_45() };
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("add sunglasses", id), &extras, &refs).await;
        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent[0].url.path(), "/v2/image/precise-edit/ideogram-4-6");
        let names: Vec<String> = form_parts(&sent[0]).into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["prompt", "quality", "async", "enable_copyright_detection", "image", "reference_images", "mask"]);
    }

    /// Remix (`POST /v2/image/remix/{model}`): the image to transform as
    /// `image`, others as `reference_images`; litegen's `strength` (0 stays
    /// closest) as `image_weight`, "How closely the result should follow the
    /// source image, from 1 to 100"; 4K as "source_4k", which "keeps [the
    /// source image's shape] at 4K"; an exact size as itself, never beside a
    /// tier; no seed or magic_prompt, which its body has not.
    #[tokio::test]
    async fn a_remix_follows_the_image_as_far_as_strength_lets_it() {
        let server = refusing().await;
        let p = make_provider(&server.uri());
        let refs = parts(&["reference_images", "image"]);
        let id = "ideogram/ideogram-4-6-remix";
        for (strength, resolution, size) in
            [(None, None, None), (Some(0.0), Some("4K"), None), (Some(0.25), Some("2K"), None), (Some(1.0), None, Some("1024x1536"))]
        {
            let extras = ImageExtras {
                strength,
                resolution: resolution.map(str::to_string),
                size: size.map(str::to_string),
                quality: Some("medium".into()),
                extra: Some(json!({ "enable_copyright_detection": true, "magic_prompt": "on" })),
                ..extras_45()
            };
            let _ = p.generate(&ref_schema(id), &make_base("as a woodcut", id), &extras, &refs).await;
        }
        let both = ImageExtras { resolution: Some("4K".into()), size: Some("1024x1024".into()), ..extras_45() };
        let err = p.generate(&ref_schema(id), &make_base("x", id), &both, &refs).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        let _ = p.generate(&ref_schema("ideogram/ideogram-4-5-remix"), &make_base("x", id), &extras_45(), &refs).await;

        let sent = server.received_requests().await.unwrap();
        let got: Vec<_> = sent[..4].iter().map(|r| (multipart_field(&r.body, "image_weight"), multipart_field(&r.body, "size"))).collect();
        let s = |v: &str| Some(v.to_string());
        assert_eq!(got, [(None, None), (s("100"), s("source_4k")), (s("75"), None), (s("1"), s("1024x1536"))]);
        assert!(sent[..4].iter().all(|r| r.url.path() == "/v2/image/remix/ideogram-4-6"));
        let names: Vec<String> = form_parts(&sent[0]).into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["prompt", "quality", "async", "enable_copyright_detection", "image", "reference_images"]);
        assert_eq!((sent.len(), sent[4].url.path()), (5, "/v2/image/remix/ideogram-4-5"));
    }

    /// Seedream 5.5 through Ideogram (`POST /v2/image/generate/seedream-5-5`,
    /// multipart): a ratio and a tier, or one exact `resolution` ("Cannot be
    /// combined with `aspect_ratio` or `resolution_tier`"). The tier always
    /// goes, so the price is the asked one. An edit that names no ratio asks
    /// for "auto" ("an edit follows its reference images"): the vendor's own
    /// default is "1:1" even then. No seed: its body has none.
    #[tokio::test]
    async fn seedream_5_5_takes_a_tier_and_ratio_or_an_exact_size() {
        let server = refusing().await;
        let p = make_provider(&server.uri());
        let id = "ideogram/seedream-5-5";
        let at = |aspect: Option<&str>, tier: Option<&str>, size: Option<&str>| ImageExtras {
            aspect_ratio: aspect.map(Into::into),
            resolution: tier.map(Into::into),
            size: size.map(Into::into),
            ..extras_45()
        };
        let edit = parts_45(&[("reference", "images", b"REF"), ("init", "images", b"INIT")]);
        let mut wide = at(Some("16:9"), Some("1.5K"), None);
        wide.background = Some("transparent".into());
        for (extras, refs) in [
            (at(None, None, None), &empty_materialized()),
            (wide, &empty_materialized()),
            (at(None, None, Some("2560x1440")), &empty_materialized()),
            (at(None, Some("1K"), None), &edit),
        ] {
            let _ = p.generate(&ref_schema(id), &make_base("a koi pond", id), &extras, refs).await;
        }
        for extras in [at(Some("1:1"), None, Some("2048x2048")), at(None, Some("2K"), Some("2048x2048"))] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &empty_materialized()).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        }
        let sent = server.received_requests().await.unwrap();
        assert!(sent.len() == 4 && sent.iter().all(|r| r.url.path() == "/v2/image/generate/seedream-5-5"));
        let sorted = |i: usize| {
            let mut parts = form_parts(&sent[i]);
            parts.sort();
            parts
        };
        assert_eq!(sorted(0), pairs(&[("num_images", "1"), ("prompt", "a koi pond"), ("resolution_tier", "2K")]));
        assert_eq!(
            sorted(1),
            pairs(&[("aspect_ratio", "16:9"), ("background", "transparent"), ("num_images", "1"), ("prompt", "a koi pond"), ("resolution_tier", "1.5K")])
        );
        assert_eq!(sorted(2), pairs(&[("num_images", "1"), ("prompt", "a koi pond"), ("resolution", "2560x1440")]));
        assert_eq!(
            form_parts(&sent[3]),
            pairs(&[("prompt", "a koi pond"), ("num_images", "1"), ("aspect_ratio", "auto"), ("resolution_tier", "1K"), ("images", "INIT"), ("images", "REF")])
        );
    }

    /// Transparent output (`POST /v2/image/generate/ideogram-{4,3}-transparent`,
    /// JSON): litegen's `quality` is `rendering_speed` ("turbo" | "default" |
    /// "quality"), 4.0's tier `output_resolution` "1k" … always sent, so the
    /// bill is the asked one; ratios as "16x9"; 3.0's `negative_prompt` and
    /// `upscale_factor`, which 4.0 has not.
    #[tokio::test]
    async fn transparent_images_send_their_json_fields() {
        let server = refusing().await;
        let p = make_provider(&server.uri());
        let (v4, v3) = ("ideogram/ideogram-4-transparent", "ideogram/ideogram-3-transparent");
        let _ = p.generate(&ref_schema(v4), &make_base("a sticker of a cat", v4), &extras_45(), &empty_materialized()).await;
        let mut base = make_base("a sticker of a cat", v4);
        base.seed = Some(7);
        let asked = ImageExtras {
            aspect_ratio: Some("4:1".into()),
            resolution: Some("4K".into()),
            quality: Some("turbo".into()),
            background: Some("transparent".into()),
            extra: Some(json!({ "magic_prompt": "off", "num_images": 4, "output_resolution": "8k" })),
            ..extras_45()
        };
        let _ = p.generate(&ref_schema(v4), &base, &asked, &empty_materialized()).await;
        base.negative_prompt = Some("text".into());
        let asked = ImageExtras { quality: Some("quality".into()), extra: Some(json!({ "upscale_factor": "x2" })), ..extras_45() };
        let _ = p.generate(&ref_schema(v3), &base, &asked, &empty_materialized()).await;
        let sent = server.received_requests().await.unwrap();
        let body = |i: usize| serde_json::from_slice::<Value>(&sent[i].body).expect("a JSON body");
        assert_eq!((sent[0].url.path(), sent[2].url.path()), ("/v2/image/generate/ideogram-4-transparent", "/v2/image/generate/ideogram-3-transparent"));
        assert_eq!(body(0), json!({ "prompt": "a sticker of a cat", "num_images": 1, "rendering_speed": "default", "output_resolution": "1k" }));
        assert_eq!(
            body(1),
            json!({
                "prompt": "a sticker of a cat", "num_images": 1, "rendering_speed": "turbo", "output_resolution": "4k", "aspect_ratio": "4x1", "seed": 7, "magic_prompt": "off"
            })
        );
        assert_eq!(
            body(2),
            json!({
                "prompt": "a sticker of a cat", "num_images": 1, "rendering_speed": "quality", "negative_prompt": "text", "seed": 7, "upscale_factor": "x2"
            })
        );
    }

    /// Ideogram Vector 1 (`POST /v2/svg/generate/ideogram-vector-1`) answers a
    /// `generation_id` ("Poll the shared generations endpoint for SVG
    /// results"): litegen notes it, polls, and hands over the SVG labelled as
    /// one. "The first image is the primary source; any others are additional
    /// references."
    #[tokio::test]
    async fn a_vector_is_a_job_polled_for_its_svg() {
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        let done = |uri: &str| {
            ResponseTemplate::new(200).set_body_json(json!({
                "generation_id": "gen_1", "status": "completed", "created": "2026-12-23T00:00:00Z", "response_type": "url",
                "data": [{ "object_type": "svg.generation", "asset_id": "a", "url": format!("{uri}/result"), "mime_type": "image/svg+xml", "width": 1024, "height": 1024 }]
            }))
        };
        let server = running_jobs(done, svg).await;
        let p = make_provider(&server.uri());
        let id = "ideogram/ideogram-vector-1";
        let mut base = make_base("a paper crane logo", id);
        base.seed = Some(7);
        let extras =
            ImageExtras { aspect_ratio: Some("4:1".into()), extra: Some(json!({ "use_gradient": false, "num_images": 4, "private": false })), ..extras_45() };
        let refs = parts_45(&[("reference", "images", b"REF"), ("init", "images", b"INIT")]);
        let out = p.generate(&ref_schema(id), &base, &extras, &refs).await.expect("an SVG");
        assert_eq!((out.data.as_slice(), out.content_type.as_str()), (&svg[..], "image/svg+xml"));
        assert_eq!(extras.vendor_job.get().as_deref(), Some("gen_1"), "a late SVG can still be delivered");

        let trace = "ideogram/ideogram-vector-1-vectorize";
        let mode = ImageExtras { extra: Some(json!({ "mode": "detailed", "shape_density": 15.5 })), ..extras_45() };
        let traced = p.generate(&ref_schema(trace), &make_base("", trace), &mode, &parts(&["image"])).await.expect("an SVG");
        assert_eq!(traced.content_type, "image/svg+xml");

        let posts: Vec<_> = server.received_requests().await.unwrap().into_iter().filter(|r| r.method == wiremock::http::Method::POST).collect();
        assert_eq!((posts[0].url.path(), posts[1].url.path()), ("/v2/svg/generate/ideogram-vector-1", "/v2/svg/vectorize/ideogram-vector-1"));
        assert_eq!(
            form_parts(&posts[0]),
            pairs(&[
                ("prompt", "a paper crane logo"),
                ("quality", "medium"),
                ("aspect_ratio", "4x1"),
                ("private", "true"),
                ("seed", "7"),
                ("use_gradient", "false"),
                ("images", "INIT"),
                ("images", "REF")
            ]),
            "never in Ideogram's public gallery"
        );
        let traced = form_parts(&posts[1]);
        assert_eq!(traced[0], ("private".to_string(), "true".to_string()));
        let names: Vec<&str> = traced.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["private", "mode", "shape_density", "image"], "the vectorizer takes no prompt");
    }

    /// Replace Background (`POST /v2/image/replace-background/ideogram-3`) is
    /// a job too: the new background as `prompt`, `quality` as
    /// `rendering_speed`, and the result kept out of Ideogram's public
    /// gallery whatever the plan's setting.
    #[tokio::test]
    async fn a_replaced_background_is_a_private_job() {
        let done = |uri: &str| {
            ResponseTemplate::new(200).set_body_json(json!({
                "generation_id": "gen_1", "status": "completed", "created": "x", "response_type": "url",
                "data": [{ "object_type": "image.generation", "url": format!("{uri}/result"), "prompt": "a beach", "resolution": "1024x1024", "is_image_safe": true, "seed": 9 }]
            }))
        };
        let server = running_jobs(done, b"SWAPPED").await;
        let id = "ideogram/ideogram-3-replace-background";
        let extras = extras_45();
        let out =
            make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a beach at dawn", id), &extras, &parts(&["image"])).await.expect("an image");
        assert_eq!((out.data.as_slice(), out.metadata.get("seed")), (&b"SWAPPED"[..], Some(&json!(9))));
        assert_eq!(extras.vendor_job.get().as_deref(), Some("gen_1"));
        let sent = &server.received_requests().await.unwrap()[0];
        assert_eq!(sent.url.path(), "/v2/image/replace-background/ideogram-3");
        let parts = form_parts(sent);
        assert_eq!(parts[..3], pairs(&[("prompt", "a beach at dawn"), ("rendering_speed", "default"), ("private", "true")]));
        assert_eq!((parts.len(), parts[3].0.as_str()), (4, "image"));
    }

    /// Remove Background (`POST /v2/image/remove-background/ideogram-1`)
    /// answers with the cut-out itself, private; "If a synchronous request
    /// fails after the response has started streaming, the HTTP status is
    /// already 200; the body contains `error` and `status_code` instead", so
    /// that answer is a failure in Ideogram's words.
    #[tokio::test]
    async fn a_removed_background_is_answered_at_once_or_fails_with_ideograms_reason() {
        let id = "ideogram/remove-background";
        for (answer, want) in [
            (None, Ok(())),
            (Some(json!({ "error": "The image could not be processed", "status_code": 422 })), Err(("could not be processed", Made::Nothing))),
            // "billed when it completes, including when an image is withheld".
            (Some(json!({ "generation_id": "gen_1", "data": [{ "url": null, "is_image_safe": false }] })), Err(("is_image_safe is false", Made::Maybe))),
        ] {
            let server = MockServer::start().await;
            let answer =
                answer.unwrap_or_else(|| json!({ "generation_id": "gen_1", "data": [{ "url": format!("{}/result", server.uri()), "is_image_safe": true }] }));
            Mock::given(method("POST"))
                .and(path("/v2/image/remove-background/ideogram-1"))
                .respond_with(ResponseTemplate::new(200).set_body_json(answer))
                .mount(&server)
                .await;
            Mock::given(method("GET")).and(path("/result")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"CUTOUT".to_vec())).mount(&server).await;
            let extras = extras_45();
            let got = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("", id), &extras, &parts(&["image"])).await;
            match (got, want) {
                (Ok(out), Ok(())) => assert_eq!(out.data, b"CUTOUT"),
                (Err(e), Err((words, made))) => assert!(e.to_string().contains(words) && !e.is_retryable() && e.made(true) == made, "{e:?}"),
                (got, want) => panic!("{got:?} for {want:?}"),
            }
            assert_eq!(extras.vendor_job.get(), None, "answered in the call: nothing to ask about later");
            let names: Vec<String> = form_parts(&server.received_requests().await.unwrap()[0]).into_iter().map(|(k, _)| k).collect();
            assert_eq!(names, ["private", "image"]);
        }
    }

    /// When Ideogram's wait for a synchronous request runs out, which it says in
    /// the body of a 200, "only your wait ends: the generation keeps running and
    /// is billed when it completes": the image may have been made, and is never
    /// asked for again. A generation that failed in the meantime isn't billed.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
    #[tokio::test]
    async fn a_wait_that_ran_out_leaves_a_generation_that_is_billed() {
        let id = "ideogram/remove-background";
        for (status_code, made) in [(503, Made::Maybe), (504, Made::Maybe), (500, Made::Nothing), (422, Made::Nothing)] {
            let server = MockServer::start().await;
            let answer = ResponseTemplate::new(200).set_body_json(json!({ "error": "The request took too long", "status_code": status_code }));
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let e = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("", id), &extras_45(), &parts(&["image"])).await.expect_err("no image");
            assert!(e.to_string().contains("took too long") && !e.is_retryable(), "{status_code}: {e:?}");
            assert_eq!(e.made(true), made, "{status_code}: {e:?}");
        }
    }

    /// A generation that fails isn't billed, but for one: where Ideogram runs it
    /// as a workflow, that "is charged when its work finishes", and an error of
    /// its own after that is told as `generation_failed`, "and the charge stays".
    /// Its answer to a poll doesn't say which a generation was; the endpoints
    /// that say it of theirs are the ones that may run one.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-26)
    #[tokio::test]
    async fn a_failed_workflow_may_have_been_billed() {
        use crate::providers::ImageJobPoll;
        for (id, reason, made) in [
            ("ideogram/ideogram-4-6", "generation_failed", Made::Maybe),
            ("ideogram/ideogram-4-5-precise-edit", "generation_failed", Made::Maybe),
            ("ideogram/ideogram-vector-1", "generation_failed", Made::Maybe),
            ("ideogram/ideogram-vector-1", "content_policy_violation", Made::Nothing),
            ("ideogram/ideogram-4-6-remix", "generation_failed", Made::Nothing),
            ("ideogram/ideogram-vector-1-vectorize", "generation_failed", Made::Nothing),
        ] {
            let server = MockServer::start().await;
            let failed = json!({ "generation_id": "gen_1", "status": "failed", "created": "x", "failure_reason": reason });
            Mock::given(method("GET")).and(path("/v2/generations/gen_1")).respond_with(ResponseTemplate::new(200).set_body_json(failed)).mount(&server).await;
            match make_provider(&server.uri()).poll_job(id, "gen_1", None).await {
                Ok(ImageJobPoll::Failed(why)) => assert_eq!((why.contains(reason), why.made()), (true, made), "{id}: {why}"),
                other => panic!("{id}, {reason}: {other:?}"),
            }
        }
    }

    /// Which of the two one was, the answer to its submit says, and "other
    /// generations aren't charged when they fail". So a plain one gives back
    /// what the operator lets an organization use, and a route goes on.
    #[tokio::test]
    async fn a_failed_generation_that_was_no_workflow_costs_nothing() {
        use crate::providers::ImageJobPoll;
        let id = "ideogram/ideogram-4-6";
        for (kind, made) in [("sampling", Made::Nothing), ("workflow", Made::Maybe)] {
            let server = MockServer::start().await;
            let taken = json!({ "generation_kind": kind, "generation_id": "gen_1" });
            let failed = json!({ "generation_id": "gen_1", "status": "failed", "created": "x", "failure_reason": "generation_failed" });
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(taken)).mount(&server).await;
            Mock::given(method("GET")).and(path("/v2/generations/gen_1")).respond_with(ResponseTemplate::new(200).set_body_json(failed)).mount(&server).await;
            let (p, extras) = (make_provider(&server.uri()), extras_45());
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &empty_materialized()).await.unwrap_err();
            let says_nothing_was_made = matches!(err, ProviderError::Verdict { .. });
            assert_eq!((says_nothing_was_made, err.is_retryable()), (made == Made::Nothing, false), "{kind}: {err:?}");
            // The same for whoever looks at it later, by what was kept of it.
            match p.poll_job(id, "gen_1", extras.vendor_job.resume().as_ref()).await {
                Ok(ImageJobPoll::Failed(why)) => assert_eq!(why.made(), made, "{kind}: {why}"),
                other => panic!("{kind}: {other:?}"),
            }
        }
    }

    /// `GET /v2/generations/{generation_id}`: "pending" is still running;
    /// "failed" carries its `failure_reason`; an output withheld for safety
    /// has no url; a state the docs don't name ends the job; a 503 or a 429
    /// ("a 429 response carries a `Retry-After` header") is asked again.
    #[tokio::test]
    async fn a_late_look_at_a_job_says_what_ideogram_said() {
        use crate::providers::ImageJobPoll;
        let ok = |body: Value| ResponseTemplate::new(200).set_body_json(body);
        #[derive(Debug)]
        enum Said {
            Running,
            Failed(&'static str),
            NothingYet,
        }
        for (reply, want) in [
            (ok(json!({ "generation_id": "gen_1", "status": "pending", "created": "x" })), Said::Running),
            (
                ok(json!({ "generation_id": "gen_1", "status": "failed", "created": "x", "failure_reason": "content_policy_violation" })),
                Said::Failed("content_policy_violation"),
            ),
            (
                ok(
                    json!({ "generation_id": "gen_1", "status": "completed", "data": [{ "object_type": "image.generation", "url": null, "is_image_safe": false }] }),
                ),
                Said::Failed("is_image_safe is false"),
            ),
            (ok(json!({ "generation_id": "gen_1", "status": "cancelled" })), Said::Failed("cancelled")),
            (ResponseTemplate::new(503).set_body_string("busy"), Said::NothingYet),
            (ResponseTemplate::new(429).insert_header("retry-after", "1").set_body_string("slow down"), Said::NothingYet),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).and(path("/v2/generations/gen_1")).respond_with(reply).mount(&server).await;
            match (make_provider(&server.uri()).poll_job("ideogram/ideogram-vector-1", "gen_1", None).await, want) {
                (Ok(ImageJobPoll::Running), Said::Running) => {}
                (Ok(ImageJobPoll::Failed(why)), Said::Failed(words)) => assert!(why.contains(words), "{why}"),
                (Err(e), Said::NothingYet) if e.is_retryable() => {}
                (got, want) => panic!("{got:?} for {want:?}"),
            }
        }
    }

    /// Ideogram 4.5 and 4.6 are asked to run as jobs ("send the request
    /// asynchronously (`async` …), record the `generation_id`, and poll"), so
    /// one that outlasts litegen's wait is still delivered; an answer that
    /// holds the image already needs no poll.
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-23)
    #[tokio::test]
    async fn a_4_6_image_is_a_job_unless_it_is_answered_at_once() {
        let id = "ideogram/ideogram-4-6";
        let image = |uri: &str| json!([{ "object_type": "image.generation", "url": format!("{uri}/result"), "is_image_safe": true, "seed": 9 }]);
        let server = running_jobs(
            |uri| ResponseTemplate::new(200).set_body_json(json!({ "generation_id": "gen_1", "status": "completed", "data": image(uri) })),
            b"JOB",
        )
        .await;
        let extras = extras_45();
        let out = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a lighthouse", id), &extras, &empty_materialized()).await.expect("a job");
        assert_eq!((out.data.as_slice(), extras.vendor_job.get().as_deref()), (&b"JOB"[..], Some("gen_1")));

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "created": "x", "data": image(&server.uri()) })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/result")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"NOW".to_vec())).mount(&server).await;
        let extras = extras_45();
        let out =
            make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a lighthouse", id), &extras, &empty_materialized()).await.expect("at once");
        assert_eq!((out.data.as_slice(), extras.vendor_job.get()), (&b"NOW"[..], None));
    }

    /// Only the jobs say a late result can be asked for; a job answer without
    /// a `generation_id` is final.
    #[tokio::test]
    async fn only_the_job_endpoints_are_resumable() {
        let jobs = [
            "ideogram/ideogram-3-replace-background",
            "ideogram/ideogram-4-5",
            "ideogram/ideogram-4-5-precise-edit",
            "ideogram/ideogram-4-5-remix",
            "ideogram/ideogram-4-6",
            "ideogram/ideogram-4-6-precise-edit",
            "ideogram/ideogram-4-6-remix",
            "ideogram/ideogram-vector-1",
            "ideogram/ideogram-vector-1-vectorize",
        ];
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let p = make_provider("http://127.0.0.1:1");
        let mut resumable: Vec<&str> = catalog
            .for_provider("ideogram")
            .filter(|m| m.media_type == crate::capabilities::MediaType::Image && p.resumable(m))
            .map(|m| m.id.as_str())
            .collect();
        resumable.sort();
        assert_eq!(resumable, jobs);
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "generation_kind": "workflow" }))).mount(&server).await;
        let id = "ideogram/ideogram-vector-1";
        let err = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &extras_45(), &empty_materialized()).await.unwrap_err();
        assert!(!err.is_retryable() && err.to_string().contains("generation_id"), "{err:?}");
    }

    /// Both Ideogram adapters check a key by listing the custom models it owns,
    /// which any key may ask ("Missing or invalid key | `401`"). The account
    /// endpoints answer only a billing admin's key, and a 403 is about the
    /// organization's access, not the key.
    /// @see <https://developer.ideogram.ai/openapi/ideogram-api-v1.json> (2026-12-23) — `GET /models`
    /// @see <https://developer.ideogram.ai/v2/ideogram-api/errors.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_listing_its_custom_models() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        reads(
            &[image::<IdeogramProvider>(), video::<crate::providers::video::ideogram::IdeogramVideoProvider>()],
            "GET /models?scope=owned",
            ("api-key", "the-key"),
            &[
                (answer(200, json!({ "models": [] })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (answer(401, json!({ "message": "Access denied. Please verify your API Token is valid." })), Refused, "Please verify your API Token is valid"),
                (answer(403, json!({ "error": "Your organization has no access." })), Accepted, "may not list custom models"),
                (answer(402, json!({ "error": "Insufficient funds", "reject_reason": "insufficient_funds" })), Accepted, "no credit: Insufficient funds"),
            ],
        )
        .await;
    }
}
