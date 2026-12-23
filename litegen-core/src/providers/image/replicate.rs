use crate::providers::key_check::Question;
use crate::providers::auth::Authorize;
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRequest, MaterializedRefForm};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, GenerationOutput, ImageExtras,
    ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig, build_cost_estimate,
};
use crate::types::*;

/// Replicate's free question about a token: whose it is.
/// @see <https://api.replicate.com/openapi.json> (2026-12-23) — `GET /account`: "Returns information about the user or
///   organization associated with the provided API token."; the docs don't say what a bad one gets, and a made-up one got
///   401 "You did not pass a valid authentication token" (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("Replicate", "/account", |_| None);

/// Replicate image generation provider.
///
/// Supports FLUX.1, FLUX.2, FLUX 3, SDXL and SD3 hosted on Replicate.
/// Uses two endpoint patterns:
///
/// - Versioned: POST /v1/predictions with version hash
/// - Official: POST /v1/models/{owner}/{name}/predictions
///
/// @see <https://replicate.com/docs/reference/http#predictions.create> — versioned create (`POST /v1/predictions`)
/// @see <https://replicate.com/docs/reference/http#models.predictions.create> — official create (`POST /v1/models/{owner}/{name}/predictions`)
/// @see <https://replicate.com/docs/reference/http#predictions.get> — poll (`GET /v1/predictions/{id}`)
/// What litegen itself sends in a prediction's `input`; `extra` cannot
/// replace it.
const OWNED_FIELDS: &[&str] = &[
    "prompt", "aspect_ratio", "width", "height", "seed", "negative_prompt", "guidance", "guidance_scale", "cfg",
    "steps", "num_inference_steps", "prompt_strength", "image", "images", "resolution", "output_format",
    "mask", "mode", "bounding_boxes", "input_image", "input_images", "image_prompt", "output_megapixels",
];

/// FLUX 3.1 Image, which takes BFL's own request (`image/bfl.rs` holds what the
/// two routes share), its `bounding_boxes` as a JSON string.
/// @see <https://replicate.com/black-forest-labs/flux-3.1-image/api/schema> (2026-12-23)
const FLUX_3_1_IMAGE: &str = "black-forest-labs/flux-3.1-image";

/// The input a model takes its images in: one image, or a list of them in
/// order.
enum ImageInput {
    One(&'static str),
    List(&'static str),
}

/// Each model's name for the images it takes (its `/api/schema` page). An
/// input a model doesn't declare never reaches it.
/// @see <https://replicate.com/black-forest-labs/flux-3-image/api/schema> (2026-11-03) — "images … Up to 10
///   reference images the prompt edits or draws from"
/// @see <https://replicate.com/black-forest-labs/flux-2-pro/api/schema> (2026-12-23) — `input_images`
/// @see <https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema> (2026-12-23) — `input_image`
/// @see <https://replicate.com/black-forest-labs/flux-1.1-pro-ultra/api/schema> (2026-12-23) — `image_prompt`
fn image_input(owner_name: &str) -> ImageInput {
    match owner_name.strip_prefix("black-forest-labs/").unwrap_or_default() {
        "flux-3-image" | "flux-3.1-image" | "flux-2-klein-9b" | "flux-2-klein-4b" => ImageInput::List("images"),
        "flux-2-pro" | "flux-2-max" | "flux-2-flex" | "flux-2-dev" => ImageInput::List("input_images"),
        "flux-kontext-pro" | "flux-kontext-max" => ImageInput::One("input_image"),
        "flux-1.1-pro-ultra" => ImageInput::One("image_prompt"),
        // FLUX.1 [dev], FLUX.1 Fill and SDXL.
        _ => ImageInput::One("image"),
    }
}

/// litegen's tier as the model's own input, its name and value: FLUX 3
/// Image's `resolution` ("768sq", "1k", "1.5k", "2k", "4k": "Resolution of the
/// output image"), FLUX 3.1's, FLUX.2's ("1 MP", "2 MP", "4 MP": "Resolution in
/// megapixels"), and FLUX.2 [klein]'s `output_megapixels` ("1", "2", "4").
/// @see <https://replicate.com/black-forest-labs/flux-3-image/api/schema> (2026-11-03)
/// @see <https://replicate.com/black-forest-labs/flux-2-pro/api/schema> (2026-12-23)
/// @see <https://replicate.com/black-forest-labs/flux-2-klein-9b/api/schema> (2026-12-23)
fn tier_input(owner_name: &str, tier: &str) -> Option<(&'static str, &'static str)> {
    let model = owner_name.strip_prefix("black-forest-labs/").unwrap_or_default();
    let named = match (model, tier) {
        ("flux-3.1-image", _) => super::bfl::flux_3_1_resolution(tier)?,
        ("flux-2-pro" | "flux-2-max" | "flux-2-flex", "1K") => "1 MP",
        ("flux-2-pro" | "flux-2-max" | "flux-2-flex", "1.5K") => "2 MP",
        ("flux-2-pro" | "flux-2-max" | "flux-2-flex", "2K") => "4 MP",
        ("flux-2-klein-9b" | "flux-2-klein-4b", "1K") => "1",
        ("flux-2-klein-9b" | "flux-2-klein-4b", "1.5K") => "2",
        ("flux-2-klein-9b" | "flux-2-klein-4b", "2K") => "4",
        ("flux-3-image", "0.75K") => "768sq",
        ("flux-3-image", "1K") => "1k",
        ("flux-3-image", "1.5K") => "1.5k",
        ("flux-3-image", "2K") => "2k",
        ("flux-3-image", "4K") => "4k",
        _ => return None,
    };
    Some((if model.starts_with("flux-2-klein-") { "output_megapixels" } else { "resolution" }, named))
}

/// BFL's limit on Replicate where a request carries an image: "2 is currently
/// the maximum allowed when input images are used" (Kontext), "Requests with
/// image or video inputs are limited to 2" (FLUX 3, video/replicate.rs).
/// @see <https://replicate.com/black-forest-labs/flux-kontext-pro/llms.txt> (2026-12-23)
/// @see <https://replicate.com/black-forest-labs/flux-3/llms.txt> (2026-12-23)
pub(crate) fn check_safety_with_an_image(model: &str, extra: Option<&Value>, roles: &[&str]) -> Result<(), ProviderError> {
    const WITH_AN_IMAGE: i64 = 2;
    let asked = extra.and_then(|e| e["safety_tolerance"].as_i64());
    if !roles.is_empty() && asked.is_some_and(|t| t > WITH_AN_IMAGE) {
        return Err(ProviderError::InvalidRequest(format!("{model}: safety_tolerance is at most {WITH_AN_IMAGE} with an image")));
    }
    Ok(())
}

pub struct ReplicateProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    client: Client,
    /// How every request to the vendor's API is authenticated.
    auth: crate::providers::auth::AuthSpec,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

impl ReplicateProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(300), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            client: Self::api_client(&Default::default()),
            auth: crate::providers::auth::AuthSpec::bearer(),
            asset_client: crate::util::ssrf::public_only_download_client(
                std::time::Duration::from_secs(120),
                std::time::Duration::from_secs(30),
            ),
            public_assets_only: true,
        }
    }

    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or("https://api.replicate.com/v1")
    }

    fn api_key(&self) -> Result<String, ProviderError> {
        if let Some(pool) = &self.key_pool {
            return Ok(pool.next().to_string());
        }
        self.config
            .as_ref()
            .map(|c| c.api_key.clone())
            .ok_or_else(|| ProviderError::NotConfigured("replicate".into()))
    }

    /// Strip provider prefix and resolve to the Replicate owner/name (and optional version).
    /// Returns (owner/name, optional_version_hash).
    fn resolve_model_version(&self, model_id: &str) -> (String, Option<String>) {
        if let Some(cfg) = &self.config {
            if let Some(mapped) = cfg.mapped_model(model_id) {
                let parts: Vec<&str> = mapped.splitn(2, ':').collect();
                if parts.len() == 2 {
                    return (parts[0].to_string(), Some(parts[1].to_string()));
                }
                return (mapped.to_string(), None);
            }
        }
        Self::native_model(model_id)
    }

    /// The row's own model at Replicate, whatever the operator maps it to: it
    /// says which input fields the row's request takes.
    fn native_model(model_id: &str) -> (String, Option<String>) {
        let native = model_id.strip_prefix("replicate/").unwrap_or(model_id);

        // Map litegen model names to Replicate owner/name pairs
        match native {
            "flux-pro" => ("black-forest-labs/flux-pro".into(), None),
            // Official model, addressed by owner/name with no version.
            // @see <https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema>
            "flux-1.1-pro" => ("black-forest-labs/flux-1.1-pro".into(), None),
            "flux-dev" => ("black-forest-labs/flux-dev".into(), None),
            "flux-schnell" => ("black-forest-labs/flux-schnell".into(), None),
            // Official, versionless: "POST /v1/models/black-forest-labs/flux-3-image/predictions".
            // @see <https://replicate.com/black-forest-labs/flux-3-image/api/schema> (2026-11-03)
            "flux-3-image" => ("black-forest-labs/flux-3-image".into(), None),
            // Official, versionless: "POST /v1/models/black-forest-labs/flux-3.1-image/predictions".
            // @see <https://replicate.com/black-forest-labs/flux-3.1-image/api/schema> (2026-12-23)
            "flux-3.1-image" => (FLUX_3_1_IMAGE.into(), None),
            // Official and versionless too, under BFL's own names.
            // @see <https://replicate.com/black-forest-labs> (2026-12-23)
            "flux-2-pro" | "flux-2-max" | "flux-2-flex" | "flux-2-dev" | "flux-2-klein-9b" | "flux-2-klein-4b" | "flux-kontext-pro"
            | "flux-kontext-max" | "flux-1.1-pro-ultra" | "flux-fill-pro" => (format!("black-forest-labs/{native}"), None),
            "sdxl" => (
                "stability-ai/sdxl".into(),
                Some("39ed52f2a78e934b3ba6e2a89f5b1c712de7dfea535525255b1aa35c5565e08b".into()),
            ),
            "sd3" => ("stability-ai/stable-diffusion-3".into(), None),
            _ => (native.to_string(), None),
        }
    }

    /// Build the POST URL for creating a prediction.
    /// Official models: /v1/models/{owner}/{name}/predictions
    /// Versioned models: /v1/predictions
    fn prediction_url(&self, owner_name: &str, version: &Option<String>) -> String {
        if version.is_some() {
            format!("{}/predictions", self.api_base())
        } else {
            format!("{}/models/{}/predictions", self.api_base(), owner_name)
        }
    }

    /// The `(guidance, steps)` input field names of a Replicate model. Models
    /// spell these controls differently, and an input key that a model's schema
    /// does not declare never reaches it — so the generic names silently dropped
    /// the caller's values on BFL's FLUX models and on SD3.
    ///
    /// @see <https://replicate.com/black-forest-labs/flux-dev/api/schema> — `guidance`, `num_inference_steps`
    /// @see <https://replicate.com/black-forest-labs/flux-pro/api/schema> — `guidance`, `steps` (deprecated)
    /// @see <https://replicate.com/black-forest-labs/flux-2-flex/api/schema> — `guidance`, `steps` (2026-12-23)
    /// @see <https://replicate.com/black-forest-labs/flux-fill-pro/api/schema> — `guidance`, `steps` (2026-12-23)
    /// @see <https://replicate.com/stability-ai/stable-diffusion-3/api/schema> — `cfg`, `steps`
    /// @see <https://replicate.com/stability-ai/sdxl/versions> — `guidance_scale`, `num_inference_steps`
    fn input_field_names(owner_name: &str) -> (&'static str, &'static str) {
        match owner_name {
            "black-forest-labs/flux-pro" | "black-forest-labs/flux-2-flex" | "black-forest-labs/flux-fill-pro" => ("guidance", "steps"),
            "black-forest-labs/flux-dev" => ("guidance", "num_inference_steps"),
            "stability-ai/stable-diffusion-3" => ("cfg", "steps"),
            // stability-ai/sdxl, and black-forest-labs/flux-schnell (whose
            // steps field is `num_inference_steps`; it has no guidance input).
            _ => ("guidance_scale", "num_inference_steps"),
        }
    }

    /// Poll a prediction to completion via `GET {api_base}/predictions/{id}`,
    /// reading the `status` field (`succeeded` / `failed` / `canceled`).
    ///
    /// @see <https://replicate.com/docs/reference/http#predictions.get> — Get a prediction
    async fn poll_prediction(
        &self,
        prediction_id: &str,
        api_key: &str,
    ) -> Result<Value, ProviderError> {
        let poll_url = format!("{}/predictions/{}", self.api_base(), prediction_id);
        // As long as litegen waits for this call (the vendor timeout,
        // docs/gateway-settings.md); 240 s when called directly.
        let started = std::time::Instant::now();
        let mut budget = crate::providers::PollBudget::new(std::time::Duration::from_secs(240), std::time::Duration::from_secs(2));
        while budget.next().await {

            let resp = match crate::providers::inject_trace_headers(
                self.client
                    .get(&poll_url)
                    .authorized(&self.auth, api_key)?,
            )
            .send()
            .await
            {
                Ok(resp) => resp,
                // The prediction is Replicate's now; a dropped poll is asked again.
                Err(_) => continue,
            };
            // A 5xx or 429 is asked again; any other error status is the answer.
            let result = match crate::providers::video::read_poll_json(resp, "replicate").await {
                Ok(result) => result,
                Err(ProviderError::RequestFailed { retryable: true, .. }) => continue,
                Err(e) => return Err(e),
            };

            match result["status"].as_str() {
                Some("succeeded") => return Ok(result),
                Some("starting") | Some("processing") => continue,
                // failed, canceled, aborted ("terminated before it started running").
                Some(status @ ("failed" | "canceled" | "aborted")) => {
                    let message = match result["error"].as_str().filter(|e| !e.is_empty()) {
                        Some(e) => format!("Replicate prediction {status}: {e}"),
                        None => format!("Replicate prediction {status}"),
                    };
                    return Err(ProviderError::RequestFailed {
                        message,
                        status_code: None,
                        provider_error: Some(result),
                        retryable: false,
                    });
                }
                other => return Err(super::unknown_state("replicate", other)),
            }
        }

        Err(ProviderError::Timeout { timeout_ms: budget.total_ms(started) })
    }

    /// Download the rendered image from the prediction `output` URL (a plain
    /// HTTPS GET of the Replicate-hosted asset, not a REST endpoint).
    ///
    /// @see <https://replicate.com/docs/reference/http#predictions.get> — `output` URL field
    async fn fetch_image_bytes(&self, url: &str) -> Result<Vec<u8>, ProviderError> {
        super::fetch_result(&self.asset_client, url, self.public_assets_only, "replicate image").await
    }
}

impl Default for ReplicateProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplicateProvider {
    /// A finished job's result, as `generate` returns it: its image
    /// downloaded, with the vendor's ids.
    async fn finish(&self, prediction_id: &str, final_result: Value) -> Result<GenerationOutput, ProviderError> {
        // Extract output URL — Replicate returns output as array of URLs or a single URL
        let image_url = match &final_result["output"] {
            Value::Array(arr) => arr
                .first()
                .and_then(|v| v.as_str())
                .map(str::to_string),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
        .ok_or_else(|| ProviderError::RequestFailed {
            message: "Replicate output missing image URL".to_string(),
            status_code: None,
            provider_error: Some(final_result.clone()),
            retryable: false,
        })?;

        let image_bytes = self.fetch_image_bytes(&image_url).await?;
        // Label the bytes as what they are: SDXL's schema has no
        // `output_format` to ask with.
        // @see <https://replicate.com/stability-ai/sdxl/versions> (2026-11-09)
        let content_type = crate::proxy::materializer::sniff_image_mime(&image_bytes).unwrap_or("image/png");

        let mut metadata = HashMap::new();
        metadata.insert("prediction_id".to_string(), Value::String(prediction_id.to_string()));
        metadata.insert("url".to_string(), Value::String(image_url));

        Ok(GenerationOutput {
            data: image_bytes,
            content_type: content_type.to_string(),
            metadata,
            more: Vec::new(),
        })
    }
}

#[async_trait]
impl ImageProvider for ReplicateProvider {
    fn name(&self) -> &str {
        "replicate"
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
            .is_some_and(|c| !c.api_key.is_empty() || self.key_pool.is_some())
    }

    /// What Replicate can't take, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first: a tier the model names,
    /// what FLUX 3.1 Image refuses on either route
    /// ([`flux_3_1_preflight`](super::bfl::flux_3_1_preflight)), FLUX.1 Fill
    /// without a mask ("Optional if you provide an alpha mask in the original
    /// image", which litegen doesn't read), and a Kontext edit past
    /// [`check_safety_with_an_image`].
    /// @see <https://replicate.com/black-forest-labs/flux-fill-pro/llms.txt> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let (native, _) = Self::native_model(&model.id);
        if let Some(tier) = extras.resolution.as_deref().filter(|t| tier_input(&native, t).is_none()) {
            return Err(ProviderError::InvalidRequest(format!("{}: Replicate has no resolution {tier}", model.id)));
        }
        match native.as_str() {
            FLUX_3_1_IMAGE => super::bfl::flux_3_1_preflight(&model.id, extras, roles),
            "black-forest-labs/flux-fill-pro" if !roles.contains(&"mask") => {
                Err(ProviderError::InvalidRequest(format!("{}: send a mask, or a region to edit", model.id)))
            }
            "black-forest-labs/flux-kontext-pro" | "black-forest-labs/flux-kontext-max" => {
                check_safety_with_an_image(&model.id, extras.extra.as_ref(), roles)
            }
            _ => Ok(()),
        }
    }

    /// Create a prediction (versioned `POST /v1/predictions` or official-model
    /// `POST /v1/models/{owner}/{name}/predictions`), then poll for the result.
    ///
    /// @see <https://replicate.com/docs/reference/http#predictions.create> — versioned create.
    ///   Proves the `{version, input}` body and the `id`/`status`/`output` response fields.
    /// @see <https://replicate.com/docs/reference/http#models.predictions.create> — official-model create (`{input}` body, no version)
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let api_key = self.api_key()?;
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        let (owner_name, version) = self.resolve_model_version(&model.id);
        let post_url = self.prediction_url(&owner_name, &version);
        // What the input takes is the row's, whatever model it is mapped to.
        let (native, _) = Self::native_model(&model.id);

        // Build input object. A layout goes in its own field, on the row that
        // declares one.
        let mut input = match extras.layout.as_deref().filter(|_| native == FLUX_3_1_IMAGE) {
            Some(layout) => {
                let (prompt, boxes) = super::bfl::flux_3_1_layout(&base.prompt, layout);
                json!({ "prompt": prompt, "bounding_boxes": boxes.to_string() })
            }
            None => json!({ "prompt": base.prompt }),
        };

        // An exact size, for the models that take one, or a ratio. A size wins
        // where a model takes both, as its price does: width and height
        // "overrides aspect_ratio and resolution" (FLUX 3.1 Image).
        let size = extras.size.as_deref().and_then(|s| s.split_once('x'));
        if let Some((Ok(w), Ok(h))) = size.map(|(w, h)| (w.parse::<u64>(), h.parse::<u64>())) {
            input["width"] = Value::Number(w.into());
            input["height"] = Value::Number(h.into());
        } else if let Some(ar) = extras.aspect_ratio.as_deref() {
            input["aspect_ratio"] = Value::String(ar.to_string());
        }

        if let Some(seed) = base.seed {
            input["seed"] = Value::Number(seed.into());
        }

        if let Some(np) = base.negative_prompt.as_deref() {
            input["negative_prompt"] = Value::String(np.to_string());
        }

        let (guidance_field, steps_field) = Self::input_field_names(&native);

        if let Some(gc) = extras.guidance_scale {
            input[guidance_field] = json!(gc);
        }

        if let Some(steps) = extras.steps {
            input[steps_field] = Value::Number(steps.into());
        }

        // img2img strength: "prompt_strength — Prompt strength when using img2img".
        // @see <https://replicate.com/black-forest-labs/flux-dev/api/schema> (2026-10-30)
        if let Some(strength) = extras.strength {
            input["prompt_strength"] = json!(strength);
        }

        // The tier asked for, or the row's own, which the request was priced
        // at; an exact size stands in for either.
        let own = || model.string_default("resolution").filter(|_| size.is_none());
        if let Some((field, tier)) = extras.resolution.as_deref().or_else(own).and_then(|t| tier_input(&native, t)) {
            input[field] = Value::String(tier.into());
        }

        // Reference image as a URL, or a data URI of its own type: in the
        // model's one image input, or every reference in order where it takes
        // a list, with a mask in its own field.
        let image_input = image_input(&native);
        let mut images = Vec::new();
        for r in &materialized.refs {
            let image = match &r.form {
                MaterializedRefForm::Url(url) => url.clone(),
                MaterializedRefForm::Base64(b64) => crate::proxy::materializer::base64_data_uri(b64, Some("image/png")),
                _ => continue,
            };
            match image_input {
                _ if r.role == "mask" => input["mask"] = Value::String(image),
                ImageInput::One(field) => input[field] = Value::String(image),
                ImageInput::List(_) => images.push(Value::String(image)),
            }
        }
        if let (ImageInput::List(field), false) = (&image_input, images.is_empty()) {
            input[*field] = Value::Array(images);
            // FLUX.2 makes a square unless told otherwise; an edit that names no
            // ratio keeps its first image's: "Use 'match_input_image' to match
            // the first input image's aspect ratio."
            // @see <https://replicate.com/black-forest-labs/flux-2-pro/llms.txt> (2026-12-23)
            if native.starts_with("black-forest-labs/flux-2-") && input.get("aspect_ratio").is_none() {
                input["aspect_ratio"] = Value::String("match_input_image".into());
            }
        }
        if native == FLUX_3_1_IMAGE {
            super::bfl::flux_3_1_defaults(&mut input, model, extras);
        }

        // Shallow-merge extra, never over what litegen sends.
        if let Some(input_obj) = input.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                input_obj.insert(k.clone(), v.clone());
            }
        }
        // PixelGenie L9: the asked container, in Replicate's spelling
        // ("webp", "jpg", "png"), or the one the row says a caller gets: it
        // isn't Replicate's own default on every row (FLUX 3's says png).
        if let Some(f) = extras.output_format.as_deref().or_else(|| model.string_default("output_format")) {
            input["output_format"] = Value::String(if f == "jpeg" { "jpg" } else { f }.to_string());
        }

        // Build the prediction request body
        let body = if let Some(ver) = &version {
            json!({
                "version": ver,
                "input": input
            })
        } else {
            json!({
                "input": input
            })
        };

        let resp = crate::providers::inject_trace_headers(
            self.client
                .post(&post_url)
                .authorized(&self.auth, &api_key)?
                .header("Content-Type", "application/json")
                .json(&body),
        )
        .send()
        .await
        .map_err(|e| ProviderError::RequestFailed {
            message: format!("Replicate request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            // Only a connection that never opened is safe to retry: a request
            // that timed out may have created, and billed, a prediction.
            retryable: e.is_connect(),
        })?;

        let status = resp.status();
        let retry_after = crate::providers::retry_after_ms(resp.headers());
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let prediction: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let err = prediction["detail"].as_str().map(str::to_string).unwrap_or_else(|| text.chars().take(200).collect());
            if let Some(e) = crate::providers::rate_limited("replicate", status, retry_after, &format!("Replicate API error: {err}"), Some(&prediction)) {
                return Err(e);
            }
            return Err(ProviderError::RequestFailed {
                message: format!("Replicate API error: {err}"),
                status_code: Some(status.as_u16()),
                provider_error: Some(prediction),
                // Turned away, not run: "If you hit a limit, you will receive a
                // response with status `429`".
                // @see <https://replicate.com/docs/topics/predictions/rate-limits>
                retryable: status.as_u16() == 429 || status.is_server_error(),
            });
        }
        let prediction: Value = serde_json::from_str(&text).map_err(|e| ProviderError::RequestFailed {
            message: format!("Failed to parse Replicate response: {e}"),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: false,
        })?;

        // Get prediction ID and poll for result
        let prediction_id = prediction["id"]
            .as_str()
            .ok_or_else(|| ProviderError::RequestFailed {
                message: "Replicate prediction missing ID".to_string(),
                status_code: None,
                provider_error: Some(prediction.clone()),
                retryable: false,
            })?
            .to_string();
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(prediction_id.clone());

        // If already succeeded (webhooks / fast models), skip polling
        let final_result = if prediction["status"].as_str() == Some("succeeded") {
            prediction
        } else {
            self.poll_prediction(&prediction_id, &api_key).await?
        };
        self.finish(&prediction_id, final_result).await
    }

    fn resumable(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// One look at an accepted job, read as `generate`'s own poll loop reads it.
    async fn poll_job(&self, _model: &str, job: &str, _resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        let api_key = self.api_key()?;
        match super::poll_once(self.poll_prediction(job, &api_key)).await {
            Ok(Some(result)) => self.finish(job, result).await.map(crate::providers::ImageJobPoll::Done),
            Ok(None) => Ok(crate::providers::ImageJobPoll::Running),
            Err(e) => super::job_failed(e),
        }
    }

    async fn estimate_cost(
        &self,
        model: &ModelSchema,
        _request: &ImageGenerationRequest,
    ) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(
            model.pricing.base_cost_usd,
            0.0,
            CostSource::Estimated,
            Some(json!({ "model": model.id })),
        ))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.api_key()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{MockServer, Mock, ResponseTemplate};
    use wiremock::matchers::{method, path};

    #[cfg(test)]
    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    #[cfg(test)]
    fn empty_materialized() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: vec![],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        }
    }

    fn make_provider(api_base: &str) -> ReplicateProvider {
        let mut p = ReplicateProvider::new();
        p.configure(ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: "test-token".to_string(),
            api_keys: vec![],
            api_base: Some(api_base.to_string()),
            model_mapping: Default::default(),
            extra_headers: Default::default(),
            options: None,
        });
        p.public_assets_only = false;
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(),
            model: model.to_string(),
            n: 1,
            negative_prompt: None,
            seed: Some(123),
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
            resolution: None, aspect_ratio: Some("1:1".to_string()),
            quality: None,
            style: None,
            steps: Some(28),
            guidance_scale: Some(3.5),
            strength: None,
            response_format: "url".to_string(),
            edit: None, views: Vec::new(),
            extra: None,
            output_format: None, background: None,
            expand: None,
            layout: None, mask_prompt: None,
            preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        }
    }

    #[tokio::test]
    async fn generates_flux_dev_via_polling() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;

        let image_url = format!("{}/img.png", image_server.uri());

        // Mock POST /v1/models/black-forest-labs/flux-dev/predictions → prediction starting
        Mock::given(method("POST"))
            .and(path("/v1/models/black-forest-labs/flux-dev/predictions"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": "pred123",
                "status": "starting",
                "input": {}
            })))
            .mount(&server)
            .await;

        // Mock GET /v1/predictions/pred123 → succeeded
        Mock::given(method("GET"))
            .and(path("/v1/predictions/pred123"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "pred123",
                "status": "succeeded",
                "output": [image_url.clone()]
            })))
            .mount(&server)
            .await;

        // Mock GET to image URL
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(b"FAKEPNGDATA".to_vec())
                    .insert_header("content-type", "image/png"),
            )
            .mount(&image_server)
            .await;

        let provider = make_provider(&format!("{}/v1", server.uri()));
        let schema = ref_schema("replicate/flux-dev");
        let base = make_base("a futuristic city", "replicate/flux-dev");
        let mut extras = make_extras();
        extras.output_format = Some("jpeg".into());
        let materialized = empty_materialized();

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        // The vendor accepted the job before the poll: the router must never re-send it.
        assert_eq!(extras.vendor_job.get().as_deref(), Some("pred123"));
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        let output = result.unwrap();
        assert_eq!(output.data, b"FAKEPNGDATA");

        // Verify the POST body had correct input structure
        let received = server.received_requests().await.unwrap();
        assert!(!received.is_empty());

        // Find the POST request
        let post_req = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        let body: Value = serde_json::from_slice(&post_req.body).unwrap();

        assert_eq!(body["input"]["prompt"], "a futuristic city");
        assert_eq!(body["input"]["aspect_ratio"], "1:1");
        assert_eq!(body["input"]["seed"], 123);
        assert_eq!(body["input"]["output_format"], "jpg", "PixelGenie L9: Replicate spells jpeg jpg");
        // flux-dev's guidance field is `guidance`, not `guidance_scale`.
        assert_eq!(body["input"]["guidance"], 3.5);
        assert!(body["input"].get("guidance_scale").is_none());
        assert_eq!(body["input"]["num_inference_steps"], 28);
    }

    /// Replicate models name guidance and step count differently, and an input
    /// key a model's schema does not declare never reaches it. The generic
    /// `guidance_scale` / `num_inference_steps` therefore dropped the caller's
    /// values on FLUX (`guidance`) and on SD3 (`cfg`, `steps`).
    /// @see <https://replicate.com/black-forest-labs/flux-dev/api/schema>
    /// @see <https://replicate.com/black-forest-labs/flux-pro/api/schema>
    /// @see <https://replicate.com/stability-ai/stable-diffusion-3/api/schema>
    #[tokio::test]
    async fn guidance_and_steps_use_each_models_own_input_names() {
        for (catalog_id, slug, guidance_key, steps_key) in [
            (
                "replicate/flux-dev",
                "black-forest-labs/flux-dev",
                "guidance",
                "num_inference_steps",
            ),
            (
                "replicate/flux-pro",
                "black-forest-labs/flux-pro",
                "guidance",
                "steps",
            ),
            (
                "replicate/sd3",
                "stability-ai/stable-diffusion-3",
                "cfg",
                "steps",
            ),
        ] {
            let server = MockServer::start().await;
            // An already-succeeded prediction skips the 2s polling loop.
            Mock::given(method("POST"))
                .and(path(format!("/v1/models/{slug}/predictions")))
                .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                    "id": "pred-1",
                    "status": "succeeded",
                    "output": [format!("{}/img.png", server.uri())]
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/img.png"))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(b"PNG".to_vec()))
                .mount(&server)
                .await;

            let provider = make_provider(&format!("{}/v1", server.uri()));
            let schema = ref_schema(catalog_id);
            let base = make_base("a lighthouse at dusk", catalog_id);
            provider
                .generate(&schema, &base, &make_extras(), &empty_materialized())
                .await
                .expect("generate");

            let received = server.received_requests().await.unwrap();
            let post = received
                .iter()
                .find(|r| r.method == wiremock::http::Method::POST)
                .unwrap();
            let body: Value = serde_json::from_slice(&post.body).unwrap();
            let input = &body["input"];
            assert_eq!(
                input[guidance_key], 3.5,
                "{catalog_id}: guidance belongs in `{guidance_key}`: {input}"
            );
            assert_eq!(
                input[steps_key], 28,
                "{catalog_id}: steps belong in `{steps_key}`: {input}"
            );
            for generic in ["guidance_scale", "num_inference_steps"] {
                if generic != guidance_key && generic != steps_key {
                    assert!(
                        input.get(generic).is_none(),
                        "{catalog_id} declares no `{generic}` input: {input}"
                    );
                }
            }
        }
    }

    /// `replicate/flux-1.1-pro` is BFL's official `black-forest-labs/flux-1.1-pro`
    /// model. Without its own arm the bare `flux-1.1-pro` fell through as the
    /// owner/name, so the prediction went to `/v1/models/flux-1.1-pro/predictions`,
    /// which does not exist.
    /// @see <https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema>
    #[tokio::test]
    async fn flux_1_1_pro_posts_to_the_official_black_forest_labs_model() {
        let provider = ReplicateProvider::new();
        assert_eq!(
            provider.resolve_model_version("replicate/flux-1.1-pro"),
            ("black-forest-labs/flux-1.1-pro".to_string(), None),
        );

        let server = MockServer::start().await;
        // An already-succeeded prediction skips the 2s polling loop.
        Mock::given(method("POST"))
            .and(path(
                "/v1/models/black-forest-labs/flux-1.1-pro/predictions",
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": "pred-1",
                "status": "succeeded",
                "output": format!("{}/img.webp", server.uri())
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/img.webp"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"WEBP".to_vec()))
            .mount(&server)
            .await;

        let provider = make_provider(&format!("{}/v1", server.uri()));
        let schema = ref_schema("replicate/flux-1.1-pro");
        let base = make_base("a lighthouse at dusk", "replicate/flux-1.1-pro");
        let extras = ImageExtras {
            vendor_job: Default::default(),
            steps: None,
            guidance_scale: None,
            ..make_extras()
        };
        provider
            .generate(&schema, &base, &extras, &empty_materialized())
            .await
            .expect("generate");

        let received = server.received_requests().await.unwrap();
        let post = received
            .iter()
            .find(|r| r.method == wiremock::http::Method::POST)
            .unwrap();
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert!(
            body.get("version").is_none(),
            "official models take no version: {body}"
        );
        assert_eq!(body["input"]["prompt"], "a lighthouse at dusk");
        assert_eq!(body["input"]["aspect_ratio"], "1:1");
    }

    // ─── Replicate audit, 2026-10-30 ────────────────────────────────────────

    /// Replicate answers every create with a 422, so only the outbound body matters.
    async fn refusing_server() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(422).set_body_json(json!({ "detail": "stop" })))
            .mount(&server)
            .await;
        server
    }

    async fn sent_input(server: &MockServer) -> Value {
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        body["input"].clone()
    }

    /// #24: img2img strength is `prompt_strength` ("Prompt strength when using
    /// img2img"); a base64 reference goes with its own type; `extra` never
    /// replaces what litegen sends.
    /// @see <https://replicate.com/black-forest-labs/flux-dev/api/schema> (2026-10-30)
    #[tokio::test]
    async fn the_input_says_what_each_model_takes_and_extra_cannot_replace_it() {
        use base64::Engine;
        let server = refusing_server().await;
        let mut extras = make_extras();
        extras.strength = Some(0.6);
        extras.extra = Some(json!({ "prompt": "other", "image": "https://x/y.png", "seed": 9, "output_quality": 90 }));
        let refs = crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 16])),
                time_s: None,
            }],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        };
        let _ = make_provider(&server.uri())
            .generate(&ref_schema("replicate/flux-dev"), &make_base("a red kite", "replicate/flux-dev"), &extras, &refs)
            .await;
        let input = sent_input(&server).await;
        assert_eq!(input["prompt_strength"], 0.6);
        assert!(input.get("strength").is_none(), "{input}");
        assert!(input["image"].as_str().unwrap().starts_with("data:image/jpeg;base64,"), "{input}");
        assert_eq!(input["prompt"], "a red kite");
        assert_eq!(input["seed"], 123);
        assert_eq!(input["output_quality"], 90);
    }

    /// #17, #18: a create that timed out may have been accepted and billed, so
    /// it is never sent again; a 429 ("Request was throttled") may be.
    /// @see <https://replicate.com/docs/topics/predictions/rate-limits> (2026-10-30)
    #[tokio::test]
    async fn a_timed_out_create_is_never_sent_again_and_a_throttled_one_may_be() {
        let slow = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": "p" })).set_delay(std::time::Duration::from_secs(5)))
            .mount(&slow)
            .await;
        let mut p = make_provider(&slow.uri());
        p.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let schema = ref_schema("replicate/flux-dev");
        let base = make_base("x", "replicate/flux-dev");
        let err = p.generate(&schema, &base, &make_extras(), &empty_materialized()).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: false, .. }), "{err:?}");

        let throttled = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(429).set_body_json(json!({ "detail": "Request was throttled. Your rate limit resets in ~30s." })))
            .mount(&throttled)
            .await;
        let err = make_provider(&throttled.uri()).generate(&schema, &base, &make_extras(), &empty_materialized()).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: true, status_code: Some(429), .. }), "{err:?}");
    }

    /// #7: "`aborted` means the prediction was terminated before it started
    /// running" — an ending, not a prediction still to come.
    /// @see <https://api.replicate.com/openapi.json> (2026-10-30)
    #[tokio::test]
    async fn an_aborted_prediction_is_an_ending() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": "p1", "status": "starting" })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/predictions/p1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "p1", "status": "aborted" })))
            .mount(&server)
            .await;
        let started = std::time::Instant::now();
        let err = make_provider(&server.uri())
            .generate(&ref_schema("replicate/flux-dev"), &make_base("x", "replicate/flux-dev"), &make_extras(), &empty_materialized())
            .await
            .unwrap_err();
        assert!(matches!(&err, ProviderError::RequestFailed { retryable: false, message, .. } if message.contains("aborted")), "{err:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "polled past an aborted prediction");
    }

    /// #23: the result is fetched without the key, only from a public address,
    /// and at most 64 MiB.
    #[tokio::test]
    async fn a_result_is_fetched_only_from_a_public_address() {
        let server = MockServer::start().await;
        let cdn = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": "p1", "status": "succeeded", "output": [format!("{}/out-0.webp", cdn.uri())]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"RIFF\x24\x00\x00\x00WEBP".to_vec())).mount(&cdn).await;
        let mut provider = make_provider(&server.uri());
        provider.public_assets_only = true;
        let err = provider
            .generate(&ref_schema("replicate/flux-dev"), &make_base("x", "replicate/flux-dev"), &make_extras(), &empty_materialized())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: false, .. }), "{err:?}");
        assert!(cdn.received_requests().await.unwrap().is_empty(), "a private address was fetched");
    }

    /// The result is labelled by its own bytes, not as png: a row may take a
    /// webp or a jpeg, and SDXL's schema has no `output_format` to ask with.
    /// @see <https://replicate.com/black-forest-labs/flux-dev/api/schema> (2026-11-09)
    #[tokio::test]
    async fn a_result_is_labelled_with_the_type_its_bytes_are() {
        for (bytes, want) in [
            (b"RIFF\x24\x00\x00\x00WEBPVP8 ".to_vec(), "image/webp"),
            (b"\xFF\xD8\xFF\xE0\x00\x10JFIF".to_vec(), "image/jpeg"),
            (b"\x89PNG\r\n\x1a\n\x00\x00".to_vec(), "image/png"),
        ] {
            let server = MockServer::start().await;
            let cdn = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                    "id": "p1", "status": "succeeded", "output": [format!("{}/out-0", cdn.uri())]
                })))
                .mount(&server)
                .await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&cdn).await;
            let out = make_provider(&server.uri())
                .generate(&ref_schema("replicate/flux-dev"), &make_base("x", "replicate/flux-dev"), &make_extras(), &empty_materialized())
                .await
                .expect("generate");
            assert_eq!(out.content_type, want);
        }
    }

    /// As bfl: polling ends at litegen's deadline for the call.
    #[tokio::test]
    async fn an_endless_pending_ends_at_litegens_deadline() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": "p-slow", "status": "starting" })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/predictions/p-slow"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "p-slow", "status": "processing" })))
            .mount(&server)
            .await;
        let started = std::time::Instant::now();
        // Bounded, so an adapter that ignores the deadline fails here rather than polling for minutes.
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            crate::providers::with_deadline(
                std::time::Instant::now() + std::time::Duration::from_secs(3),
                make_provider(&server.uri()).generate(&ref_schema("replicate/flux-dev"), &make_base("x", "replicate/flux-dev"), &make_extras(), &empty_materialized()),
            ),
        )
        .await
        .expect("the adapter polled past litegen's deadline");
        assert!(result.is_err());
        let took = started.elapsed();
        assert!(took >= std::time::Duration::from_secs(2) && took < std::time::Duration::from_secs(6), "{took:?}");
    }

    /// FLUX 3 Image on Replicate (an official model, versionless): "images …
    /// Up to 10 reference images the prompt edits or draws from", the tier as
    /// `resolution` (`768sq`, `1k`, `1.5k`, `2k`, `4k`). Every reference goes in
    /// that list, never as `image`, and `extra` replaces neither.
    /// @see <https://replicate.com/black-forest-labs/flux-3-image/api/schema> (2026-11-03)
    #[tokio::test]
    async fn flux_3_image_sends_its_references_as_images_and_its_tier_as_resolution() {
        let server = refusing_server().await;
        let mut extras = make_extras();
        extras.steps = None;
        extras.guidance_scale = None;
        extras.aspect_ratio = Some("16:9".into());
        extras.resolution = Some("1.5K".into());
        extras.extra = Some(json!({ "images": ["other"], "resolution": "4k", "grounding": false }));
        let refs = crate::proxy::materializer::MaterializedRequest {
            refs: ["https://x/a.png", "https://x/b.png"]
                .iter()
                .map(|u| crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url((*u).into()), time_s: None })
                .collect(),
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        };
        let mut base = make_base("a red kite", "replicate/flux-3-image");
        base.seed = None;
        let _ = make_provider(&server.uri()).generate(&ref_schema("replicate/flux-3-image"), &base, &extras, &refs).await;
        let path = server.received_requests().await.unwrap()[0].url.path().to_string();
        // The base is `https://api.replicate.com/v1` in production.
        assert_eq!(path, "/models/black-forest-labs/flux-3-image/predictions", "official: no version");
        let input = sent_input(&server).await;
        assert_eq!(input["images"], json!(["https://x/a.png", "https://x/b.png"]), "{input}");
        assert!(input.get("image").is_none(), "{input}");
        assert_eq!((input["resolution"].as_str(), input["aspect_ratio"].as_str()), (Some("1.5k"), Some("16:9")), "{input}");
        assert_eq!(input["grounding"], false, "{input}");
    }

    // ─── FLUX 3.1 Image, 2026-12-23 ─────────────────────────────────────────

    /// The `input` Replicate is sent for `id`, seedless, posted to `slug`.
    async fn input_sent_to(slug: &str, id: &str, extras: &ImageExtras, refs: &crate::proxy::materializer::MaterializedRequest) -> Value {
        let server = refusing_server().await;
        let mut base = make_base("x", id);
        base.seed = None;
        let _ = make_provider(&server.uri()).generate(&ref_schema(id), &base, extras, refs).await;
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.first().expect("nothing was sent").url.path(), format!("/models/{slug}/predictions"), "official: no version");
        sent_input(&server).await
    }

    async fn flux_3_1_input(extras: &ImageExtras, refs: &crate::proxy::materializer::MaterializedRequest) -> Value {
        input_sent_to("black-forest-labs/flux-3.1-image", "replicate/flux-3.1-image", extras, refs).await
    }

    fn bare_extras() -> ImageExtras {
        let mut extras = make_extras();
        (extras.steps, extras.guidance_scale, extras.aspect_ratio) = (None, None, None);
        extras
    }

    fn url_refs(roles: &[&str]) -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: roles
                .iter()
                .enumerate()
                .map(|(i, role)| crate::proxy::materializer::MaterializedRef {
                    role: (*role).into(),
                    form: MaterializedRefForm::Url(format!("https://x/{i}.png")),
                    time_s: None,
                })
                .collect(),
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        }
    }

    /// FLUX 3.1 Image on Replicate (an official model, versionless): litegen's
    /// quality as `mode`, the tier as `resolution`, jpeg as "jpg". A request
    /// naming no size and no tier runs at the row's 1K, which it was priced
    /// at, not at Replicate's default ("'auto' picks from the prompt"). An
    /// exact size goes alone: it "overrides aspect_ratio and resolution".
    /// @see <https://replicate.com/black-forest-labs/flux-3.1-image/api/schema> (2026-12-23)
    #[tokio::test]
    async fn flux_3_1_image_gets_its_own_fields_in_replicates_spelling() {
        let mut asked = bare_extras();
        asked.aspect_ratio = Some("16:9".into());
        asked.resolution = Some("2K".into());
        asked.quality = Some("fast".into());
        asked.output_format = Some("jpeg".into());
        asked.extra = Some(json!({ "grounding": "auto", "mode": "quality", "mask": "other", "bounding_boxes": "[]", "resolution": "16MP" }));
        assert_eq!(
            flux_3_1_input(&asked, &empty_materialized()).await,
            json!({ "prompt": "x", "aspect_ratio": "16:9", "resolution": "2k", "mode": "fast", "output_format": "jpg", "grounding": "auto" })
        );
        assert_eq!(
            flux_3_1_input(&bare_extras(), &empty_materialized()).await,
            json!({ "prompt": "x", "resolution": "1k", "mode": "quality", "output_format": "png" })
        );
        let mut sized = bare_extras();
        sized.size = Some("1920x1080".into());
        assert_eq!(
            flux_3_1_input(&sized, &empty_materialized()).await,
            json!({ "prompt": "x", "width": 1920, "height": 1080, "mode": "quality", "output_format": "png" })
        );
        // "Quality 2MP (1.5K)": the tier Replicate prices as 1.5K is `2MP`.
        let mut tiered = bare_extras();
        tiered.resolution = Some("1.5K".into());
        assert_eq!(flux_3_1_input(&tiered, &empty_materialized()).await["resolution"], "2MP");
    }

    /// The mask beside the images it edits ("Black-and-white mask for a local
    /// edit of the first input image: white areas may change, black areas are
    /// kept. Must have the same aspect ratio as the first image."), the output
    /// keeping that image's shape, and litegen's layout as `bounding_boxes`:
    /// the same boxes BFL takes, here a JSON string. What BFL's own row
    /// refuses is refused here too: more than 9 images beside a mask ("9 when
    /// you also pass a mask"), more than 1000 characters a box.
    /// @see <https://replicate.com/black-forest-labs/flux-3.1-image/api/schema> (2026-12-23)
    #[tokio::test]
    async fn flux_3_1_image_sends_its_mask_and_its_boxes() {
        let input = flux_3_1_input(&bare_extras(), &url_refs(&["init", "init", "mask"])).await;
        assert_eq!(input["images"], json!(["https://x/0.png", "https://x/1.png"]), "{input}");
        assert_eq!((input["mask"].as_str(), input["aspect_ratio"].as_str()), (Some("https://x/2.png"), Some("match_first_image")), "{input}");
        assert!(input.get("image").is_none(), "{input}");

        let mut extras = bare_extras();
        let object = |prompt: String| -> Vec<crate::types::LayoutItem> {
            serde_json::from_value(json!([{ "box": { "x": 0.15, "y": 0.1, "w": 0.7, "h": 0.5 }, "kind": "object", "prompt": prompt }])).unwrap()
        };
        extras.layout = Some(object("a red fox".into()));
        let input = flux_3_1_input(&extras, &empty_materialized()).await;
        assert_eq!(input["prompt"], "x It shows a red fox <object_1>.");
        let boxes: Value = serde_json::from_str(input["bounding_boxes"].as_str().expect("a JSON string")).unwrap();
        assert_eq!(boxes, json!([{ "id": "object_1", "bbox": [0.1, 0.15, 0.6, 0.85], "desc": "a red fox" }]));

        let schema = ref_schema("replicate/flux-3.1-image");
        let ask = |extras: &ImageExtras, roles: &[&str]| make_provider("https://api.replicate.com/v1").preflight(&schema, &make_base("x", &schema.id), extras, roles);
        let mut ten = vec!["init"; 10];
        assert!(ask(&bare_extras(), &ten).is_ok());
        ten.push("mask");
        assert!(matches!(ask(&bare_extras(), &ten), Err(ProviderError::InvalidRequest(m)) if m.contains("at most 9 images beside a mask")));
        extras.layout = Some(object("x".repeat(1001)));
        assert!(matches!(ask(&extras, &[]), Err(ProviderError::InvalidRequest(m)) if m.contains("1001 characters")));
    }

    /// A row's `output_format` default is what the caller gets: FLUX 3 Image's
    /// row says png, where Replicate's own default is webp.
    /// @see <https://replicate.com/black-forest-labs/flux-3-image/api/schema> (2026-12-23)
    #[tokio::test]
    async fn an_unnamed_container_is_the_one_the_row_declares() {
        for (id, slug, want) in [
            ("replicate/flux-3-image", "black-forest-labs/flux-3-image", "png"),
            ("replicate/flux-dev", "black-forest-labs/flux-dev", "webp"),
        ] {
            let input = input_sent_to(slug, id, &bare_extras(), &empty_materialized()).await;
            assert_eq!(input["output_format"], want, "{id}: {input}");
        }
    }

    // ─── BFL's other models on Replicate, 2026-12-23 ────────────────────────

    /// Each of BFL's official models names its inputs its own way, and one it
    /// doesn't declare never reaches it: FLUX.2 [pro], [max], [flex] and [dev]
    /// take `input_images`, [klein] `images`, Kontext one `input_image`,
    /// FLUX1.1 ultra an `image_prompt`, Fill an `image` and a `mask`; a tier is
    /// a `resolution` ("2 MP") or `output_megapixels` ("2"). An edit that names
    /// no ratio keeps its first image's (`match_input_image`) where Replicate's
    /// own default would be 1:1; Kontext's own default is already that.
    /// @see <https://replicate.com/black-forest-labs/flux-2-pro/api/schema> (2026-12-23)
    /// @see <https://replicate.com/black-forest-labs/flux-2-klein-9b/api/schema> (2026-12-23)
    /// @see <https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema> (2026-12-23)
    /// @see <https://replicate.com/black-forest-labs/flux-1.1-pro-ultra/api/schema> (2026-12-23)
    /// @see <https://replicate.com/black-forest-labs/flux-fill-pro/api/schema> (2026-12-23)
    #[tokio::test]
    async fn each_bfl_route_is_sent_its_own_input_names() {
        let u = |i: usize| format!("https://x/{i}.png");
        let two = &["init", "init"][..];
        for (name, roles, tier, fields) in [
            ("flux-2-pro", two, Some("1.5K"), json!({ "input_images": [u(0), u(1)], "aspect_ratio": "match_input_image", "resolution": "2 MP", "output_format": "webp" })),
            ("flux-2-max", two, Some("2K"), json!({ "input_images": [u(0), u(1)], "aspect_ratio": "match_input_image", "resolution": "4 MP", "output_format": "webp" })),
            ("flux-2-flex", two, None, json!({ "input_images": [u(0), u(1)], "aspect_ratio": "match_input_image", "resolution": "1 MP", "output_format": "webp" })),
            ("flux-2-dev", two, None, json!({ "input_images": [u(0), u(1)], "aspect_ratio": "match_input_image", "output_format": "webp" })),
            ("flux-2-klein-9b", two, Some("1.5K"), json!({ "images": [u(0), u(1)], "aspect_ratio": "match_input_image", "output_megapixels": "2", "output_format": "jpg" })),
            ("flux-2-klein-4b", two, None, json!({ "images": [u(0), u(1)], "aspect_ratio": "match_input_image", "output_megapixels": "1", "output_format": "jpg" })),
            ("flux-kontext-pro", &["init"][..], None, json!({ "input_image": u(0), "output_format": "png" })),
            ("flux-kontext-max", &["init"][..], None, json!({ "input_image": u(0), "output_format": "png" })),
            ("flux-1.1-pro-ultra", &["redux"][..], None, json!({ "image_prompt": u(0), "output_format": "jpg" })),
            ("flux-fill-pro", &["mask", "init"][..], None, json!({ "mask": u(0), "image": u(1), "output_format": "jpg" })),
        ] {
            let id = format!("replicate/{name}");
            let slug = format!("black-forest-labs/{name}");
            let mut extras = bare_extras();
            extras.resolution = tier.map(str::to_string);
            let mut want = fields;
            want["prompt"] = json!("x");
            assert_eq!(input_sent_to(&slug, &id, &extras, &url_refs(roles)).await, want, "{id}");
            if name == "flux-fill-pro" {
                continue;
            }
            // From text alone nothing stands in for a ratio; a ratio asked for goes.
            let text = input_sent_to(&slug, &id, &extras, &empty_materialized()).await;
            assert!(text.get("aspect_ratio").is_none(), "{id}: {text}");
            extras.aspect_ratio = Some("16:9".into());
            assert_eq!(input_sent_to(&slug, &id, &extras, &url_refs(roles)).await["aspect_ratio"], "16:9", "{id}");
        }
    }

    /// FLUX.2 [flex] and Fill take `steps` and `guidance`; `extra` stands in
    /// for no input litegen names, whichever name the model has for it.
    #[tokio::test]
    async fn flex_and_fill_take_steps_and_guidance() {
        for (name, roles) in [("flux-2-flex", &[][..]), ("flux-fill-pro", &["init", "mask"][..])] {
            let mut extras = bare_extras();
            (extras.steps, extras.guidance_scale) = (Some(20), Some(6.0));
            extras.extra = Some(json!({
                "steps": 1, "guidance": 1.5, "input_image": "other", "input_images": ["other"], "image_prompt": "other", "output_megapixels": "4",
                "prompt_upsampling": false
            }));
            let id = format!("replicate/{name}");
            let input = input_sent_to(&format!("black-forest-labs/{name}"), &id, &extras, &url_refs(roles)).await;
            assert_eq!((input["steps"].as_i64(), input["guidance"].as_f64()), (Some(20), Some(6.0)), "{id}: {input}");
            assert_eq!(input["prompt_upsampling"], false, "{id}: {input}");
            for k in ["input_image", "input_images", "image_prompt", "output_megapixels", "guidance_scale", "num_inference_steps"] {
                assert!(input.get(k).is_none(), "{id} {k}: {input}");
            }
        }
    }

    /// Fill needs a mask ("Optional if you provide an alpha mask in the
    /// original image", which litegen doesn't read), and Kontext takes a
    /// `safety_tolerance` of at most 2 with an image ("2 is currently the
    /// maximum allowed when input images are used"): both refused at the quote,
    /// in the submit's words.
    /// @see <https://replicate.com/black-forest-labs/flux-fill-pro/llms.txt> (2026-12-23)
    /// @see <https://replicate.com/black-forest-labs/flux-kontext-pro/llms.txt> (2026-12-23)
    #[tokio::test]
    async fn fill_without_a_mask_and_a_lenient_kontext_edit_are_refused_at_the_quote() {
        let server = refusing_server().await;
        let provider = make_provider(&server.uri());
        let mut lenient = bare_extras();
        lenient.extra = Some(json!({ "safety_tolerance": 3 }));
        for (id, extras, words) in [
            ("replicate/flux-fill-pro", &bare_extras(), "replicate/flux-fill-pro: send a mask, or a region to edit"),
            ("replicate/flux-kontext-max", &lenient, "replicate/flux-kontext-max: safety_tolerance is at most 2 with an image"),
        ] {
            let (schema, base) = (ref_schema(id), make_base("x", id));
            let quoted = provider.preflight(&schema, &base, extras, &["init"]);
            let submitted = provider.generate(&schema, &base, extras, &url_refs(&["init"])).await.map(drop);
            for refused in [quoted, submitted] {
                assert!(matches!(&refused, Err(ProviderError::InvalidRequest(m)) if m == words), "{id}: {refused:?}");
            }
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
        // Without an image it may be as high as 6.
        let id = "replicate/flux-kontext-max";
        assert!(provider.preflight(&ref_schema(id), &make_base("x", id), &lenient, &[]).is_ok());
    }

    /// The operator's `model_mapping` renames the model on the wire and
    /// nothing else: the request is still the row's, so FLUX 3's references
    /// still go as `images`, and FLUX 3.1's quality as `mode`. A mapped row
    /// used to send what the mapped name takes: one `image`, the last.
    #[tokio::test]
    async fn a_mapped_row_keeps_its_own_fields() {
        for (id, field) in [("replicate/flux-3-image", None), ("replicate/flux-3.1-image", Some("mode"))] {
            let server = refusing_server().await;
            let mut provider = make_provider(&server.uri());
            let mut cfg = provider.config.clone().unwrap();
            cfg.model_mapping = [(id.to_string(), "acme/tuned-flux".to_string())].into_iter().collect();
            provider.configure(cfg);
            let _ = provider.generate(&ref_schema(id), &make_base("x", id), &bare_extras(), &url_refs(&["init", "init"])).await;
            assert_eq!(server.received_requests().await.unwrap()[0].url.path(), "/models/acme/tuned-flux/predictions", "{id}");
            let input = sent_input(&server).await;
            assert_eq!(input["images"], json!(["https://x/0.png", "https://x/1.png"]), "{id}: {input}");
            assert!(input.get("image").is_none() && field.is_none_or(|f| input.get(f).is_some()), "{id}: {input}");
        }
    }

    /// Both Replicate adapters check a token by asking whose it is: "information
    /// about the user or organization associated with the provided API token".
    /// @see <https://api.replicate.com/openapi.json> (2026-12-23) — `GET /account`
    #[tokio::test]
    async fn a_key_is_checked_by_asking_whose_it_is() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        reads(
            &[image::<ReplicateProvider>(), video::<crate::providers::video::replicate::ReplicateVideoProvider>()],
            "GET /account",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "type": "organization", "username": "acme", "name": "Acme Corp, Inc.", "github_url": "https://github.com/acme" })), Accepted, ""),
                // What a made-up token got on 2026-12-23; the docs don't say.
                (answer(401, json!({ "title": "Unauthenticated", "detail": "You did not pass a valid authentication token", "status": 401 })), Refused, "You did not pass a valid authentication token"),
            ],
        )
        .await;
    }
}
