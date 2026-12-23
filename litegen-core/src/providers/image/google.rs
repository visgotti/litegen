use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRequest, MaterializedRefForm};
use crate::providers::key_check::Question;
use crate::providers::auth::AuthSpec;
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, GenerationOutput, ImageExtras,
    ImageProvider, KeyCheck, ProviderCredentials, ProviderError, ProviderInstanceConfig, build_cost_estimate,
};
use crate::types::*;

/// Google's free question about a key: one model of its list. It turns a bad
/// key down with a 400, as it does a bad request, so the error's `reason` is
/// read.
/// @see <https://aistudio.google.com/api-reference/models/list-models.md> (2026-12-23) — `GET /v1beta/models`
/// @see <https://raw.githubusercontent.com/googleapis/googleapis/master/google/api/error_reason.proto> (2026-12-23) —
///   `API_KEY_INVALID`: "The request is denied because the provided API key is invalid. It may be in a bad format, cannot be
///   found, or has been expired"; the other `API_KEY_…` reasons are the key's own restrictions
/// A made-up key got 400 `INVALID_ARGUMENT`, reason `API_KEY_INVALID` (2026-12-23), where
/// <https://aistudio.google.com/docs/api-errors.md> documents a 401 (for the Interactions API).
pub(crate) const KEY_QUESTION: Question = Question::get("Google", "/models?pageSize=1", |a| {
    let mut reasons = a.body["error"]["details"].as_array().into_iter().flatten().filter_map(|d| d["reason"].as_str());
    reasons.any(|r| r.starts_with("API_KEY_")).then(|| a.refused())
});

/// Google Imagen / Gemini image generation provider.
///
/// Routes through the Gemini `generateContent` API with image response modality.
///
/// @see <https://aistudio.google.com/api-reference/generate-content> — `POST /v1beta/models/{model}:generateContent` REST reference
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> — image-generation guide,
///   generateContent variant (`responseModalities: ["image"]` and the `inlineData` image part
///   shape); the plain page documents the Interactions API (2026-12-23)
///
/// Authenticated with the `x-goog-api-key` header, as every REST sample in the
/// image guide does (`-H "x-goog-api-key: $GEMINI_API_KEY"`). Never the `?key=`
/// query parameter: reqwest writes the request URL into its error text, and
/// that text reaches the caller's error body, the logs and the database.
pub struct GoogleProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

/// The longest this adapter's client waits for an answer, past any vendor
/// timeout litegen sets on the call (`vendor_timeout_seconds`: 120 s, and 3600 s
/// at most), so that one ends a slow image and an operator who raises it gets
/// the time. Google: "Complex multi-layer decompositions, as well as `4K` and
/// `8K` outputs at the `HIGH` thinking level, can take several minutes.
/// Configure a client timeout of 300 seconds or higher."
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#limitations> (2026-12-23)
const CLIENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3600);

impl GoogleProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(CLIENT_TIMEOUT, extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            auth: AuthSpec::raw_header("x-goog-api-key"),
            client: Self::api_client(&Default::default()),
        }
    }

    fn api_key(&self) -> Result<String, ProviderError> {
        if let Some(pool) = &self.key_pool {
            return Ok(pool.next().to_string());
        }
        self.config
            .as_ref()
            .map(|c| c.api_key.clone())
            .ok_or_else(|| ProviderError::NotConfigured("google".into()))
    }

    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or("https://generativelanguage.googleapis.com/v1beta")
    }

    /// The credentials to sign one request with: the configured ones, with the
    /// key the weighted pool picked.
    fn creds(&self, api_key: String) -> ProviderCredentials {
        self.config
            .as_ref()
            .map(|c| c.credentials.clone())
            .unwrap_or_default()
            .with_api_key(api_key)
    }

    /// Build the request URL. Imagen models use the `:predict` surface
    /// (`instances`/`parameters` body), while Gemini native image models use
    /// `:generateContent`.
    ///
    /// Google's Imagen reference page is gone (Imagen 4 was shut down
    /// 2026-08-17: "Imagen models are shut down."); the `:predict` surface
    /// survives only as `models.predict` in the v1beta discovery document.
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-12-23)
    /// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — `models.predict` (2026-12-23)
    /// `native` (the row's model) picks the verb; `wire` is the id sent.
    fn api_url(&self, native: &str, wire: &str) -> String {
        let model = wire;
        let verb = if Self::is_imagen_model(native) {
            "predict"
        } else {
            "generateContent"
        };
        format!("{}/models/{model}:{verb}", self.api_base())
    }

    /// True if the resolved native model id belongs to the Imagen family,
    /// which is served on the `:predict` endpoint (distinct from Gemini).
    fn is_imagen_model(model: &str) -> bool {
        model.starts_with("imagen")
    }

    /// Map internal litegen model IDs to actual Gemini/Imagen API model names.
    /// `None` for an id with no arm: refused rather than billed as another
    /// model (L13).
    fn resolve_model(model_id: &str) -> Option<&'static str> {
        // Strip provider prefix first
        let native = if let Some(rest) = model_id.strip_prefix("google/") {
            rest
        } else {
            model_id
        };

        Some(match native {
            "gemini-2.5-flash-image" | "gemini-2.5-flash" => "gemini-2.5-flash-image",
            // GA since 2026-05-28. The `-preview` alias we used to append was
            // shut down on 2026-06-25.
            // @see <https://aistudio.google.com/docs/changelog> (2026-11-09)
            "gemini-3-pro-image" | "gemini-3-pro" => "gemini-3-pro-image",
            "gemini-3.1-flash-image" => "gemini-3.1-flash-image",
            "gemini-3.1-flash-lite-image" => "gemini-3.1-flash-lite-image",
            "gemini-nano-banana-2.1" => "gemini-nano-banana-2.1",
            // GA 2026-12-08: the same body, plus `imageConfig.background` and an
            // image part's `imageMetadata` (both v1beta only, as `api_base` is).
            // @see <https://aistudio.google.com/docs/models/gemini-nano-banana-3> (2026-12-23)
            // @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-12-23)
            // @see <https://aistudio.google.com/docs/pricing#gemini-nano-banana-3> (2026-12-23)
            "gemini-nano-banana-3" => "gemini-nano-banana-3",
            // The same model asked to upscale (`image_task`).
            // @see <https://aistudio.google.com/docs/image-generation?generate-content=true#direct-upsampling> (2026-12-23)
            "gemini-nano-banana-3-upscale" => "gemini-nano-banana-3",
            _ => return None,
        })
    }

    /// The `ImageConfig.task` a row stands for: "UPSCALE", which "Upscales the
    /// input images to `image_size` without changing their content". `None`
    /// leaves the model to "decide[s] what to do from the prompt and input
    /// images", as every other row does.
    /// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — `ImageConfig.task` (2026-12-23)
    fn image_task(model_id: &str) -> Option<&'static str> {
        (model_id == "google/gemini-nano-banana-3-upscale").then_some("UPSCALE")
    }
}

impl Default for GoogleProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// litegen's tier as Google's `imageSize`: "Supported values are `512`, `1K`,
/// `2K`, `4K`. If not specified, the model will use default value `1K`." Each
/// row declares the ones its model takes (3.1 Flash Image "adds the smaller
/// 512px (0.5K) resolution").
/// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — `ImageConfig` (2026-11-03)
fn image_size(resolution: &str) -> Option<&'static str> {
    match resolution {
        "0.5K" => Some("512"),
        "1K" => Some("1K"),
        "2K" => Some("2K"),
        "4K" => Some("4K"),
        _ => None,
    }
}

/// litegen's `background` as Google's `ImageConfig.background` (Nano Banana 3
/// only): "`"TRANSPARENT"` | Forces a transparent RGBA PNG background",
/// "`"OPAQUE"` | Forces an opaque background, even when editing an RGBA input".
/// Left out it is "AUTO": Google decides.
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#native-alpha-transparency> (2026-12-23)
fn image_background(background: &str) -> Option<&'static str> {
    match background {
        "transparent" => Some("TRANSPARENT"),
        "opaque" => Some("OPAQUE"),
        _ => None,
    }
}

#[async_trait]
impl ImageProvider for GoogleProvider {
    fn name(&self) -> &str {
        "google"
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

    /// What Gemini's image models can't take, refused before anything is
    /// quoted, reserved or sent; `generate` asks it first: a tier Google
    /// names (`imageConfig.imageSize`). An id with no arm is the submit's
    /// `ModelNotSupported`, not this.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, _roles: &[&str]) -> Result<(), ProviderError> {
        let Some(gemini_model) = Self::resolve_model(&model.id) else { return Ok(()) };
        match extras.resolution.as_deref().filter(|t| !Self::is_imagen_model(gemini_model) && image_size(t).is_none()) {
            Some(tier) => Err(ProviderError::InvalidRequest(format!("{}: Google has no image size {tier}", model.id))),
            None => Ok(()),
        }
    }

    /// Generate an image. Imagen models route through `POST
    /// {api_base}/models/{model}:predict` (`instances`/`parameters` body,
    /// `predictions[].bytesBase64Encoded` response); Gemini native image models
    /// route through `POST {api_base}/models/{model}:generateContent`.
    ///
    /// @see <https://aistudio.google.com/api-reference/generate-content> — `POST /v1beta/models/{model}:generateContent`.
    ///   Proves the `contents[].parts[]` request structure (text + `inlineData`/`fileData`),
    ///   the `generationConfig` (`responseModalities`, `seed`, nested
    ///   `imageConfig.aspectRatio`) and the `candidates[].content.parts[].inlineData`
    ///   response this method reads. The `x-goog-api-key` header is how every
    ///   REST sample in the image guide authenticates (the reference's own
    ///   samples use `?key=`).
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-11-09)
    /// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — `models.predict`
    ///   (`PredictRequest.instances`/`parameters`, `PredictResponse.predictions`) for Imagen,
    ///   whose reference page is gone (2026-11-09).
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
        let gemini_model = Self::resolve_model(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "google".into() })?;
        let url = self.api_url(gemini_model, crate::providers::wire_model(self.config.as_ref(), &model.id, gemini_model));
        let is_imagen = Self::is_imagen_model(gemini_model);

        // The requested aspect ratio. No Google row declares `size`, so none
        // reaches here to derive one from.
        let aspect_ratio: Option<String> = extras.aspect_ratio.clone();

        let body = if is_imagen {
            // ── Imagen :predict surface ───────────────────────────────────
            // {"instances":[{"prompt":...}],"parameters":{"sampleCount":...,
            //  "aspectRatio":...}}
            // @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — models.predict (PredictRequest, 2026-11-09)
            let mut instance = json!({ "prompt": base.prompt });
            if let Some(np) = base.negative_prompt.as_deref() {
                instance["negativePrompt"] = Value::String(np.to_string());
            }

            let mut parameters = json!({
                "sampleCount": base.n.max(1)
            });
            if let Some(ar) = &aspect_ratio {
                parameters["aspectRatio"] = Value::String(ar.clone());
            }
            if let Some(seed) = base.seed {
                parameters["seed"] = Value::Number(seed.into());
            }

            // `extra` adds Imagen's own parameters (personGeneration); it
            // cannot replace what litegen sets, nor ask for more images than
            // litegen returns and bills (rule 11, N1).
            if let Some(p_obj) = parameters.as_object_mut() {
                for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| matches!(k, "sampleCount" | "aspectRatio" | "seed")) {
                    p_obj.insert(k.clone(), v.clone());
                }
            }

            json!({
                "instances": [instance],
                "parameters": parameters
            })
        } else {
            // ── Gemini :generateContent surface ───────────────────────────
            // Build the parts array for the content. An upscale takes no text:
            // "Including user text returns a `400 INVALID_ARGUMENT` error."
            let task = Self::image_task(&model.id);
            let mut parts: Vec<Value> = Vec::new();
            if task.is_none() {
                parts.push(json!({ "text": base.prompt }));
            }

            // A mask names the image it edits: "Tag one input image part with
            // `imageMetadata.referenceType: "BASE_IMAGE"` … and a matching-size
            // binary PNG with `"MASK"`." That image is the first `init`, the
            // one litegen checked the mask against; the others go unnamed.
            // @see <https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing> (2026-12-23)
            let masked = materialized.refs.iter().any(|r| r.role == "mask");
            let base_image = materialized.refs.iter().position(|r| r.role == "init").filter(|_| masked);

            // Append reference images as inlineData parts
            for (i, r) in materialized.refs.iter().enumerate() {
                let mut part = match &r.form {
                    MaterializedRefForm::Base64(b64) => {
                        // The type the bytes are: `Blob.mimeType` is "the IANA
                        // standard MIME type of the source data".
                        let head = B64.decode(b64.get(..b64.len().min(64)).unwrap_or("")).unwrap_or_default();
                        let mime = crate::proxy::materializer::sniff_image_mime(&head).unwrap_or("image/png");
                        json!({ "inlineData": { "mimeType": mime, "data": b64 } })
                    }
                    // Gemini can handle file URIs — include as fileData
                    MaterializedRefForm::Url(url) => json!({ "fileData": { "fileUri": url, "mimeType": "image/png" } }),
                    _ => continue,
                };
                if r.role == "mask" {
                    part["imageMetadata"] = json!({ "referenceType": "MASK" });
                } else if base_image == Some(i) {
                    part["imageMetadata"] = json!({ "referenceType": "BASE_IMAGE" });
                }
                parts.push(part);
            }

            // Gemini doesn't have a direct negative_prompt; append as a text part
            if let Some(np) = base.negative_prompt.as_deref() {
                parts.push(json!({ "text": format!("Do not include: {np}") }));
            }

            // Build generationConfig
            // The wire value is the proto enum name — `Modality.IMAGE` in the
            // Google GenAI SDK. Lowercase is undocumented.
            let mut gen_config = json!({
                "responseModalities": ["IMAGE"]
            });

            // The ratio, the tier and the background are nested in imageConfig;
            // Google ignores a top-level generationConfig.aspectRatio key.
            // @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — `ImageConfig` (2026-12-23)
            let mut image_config = serde_json::Map::new();
            if let Some(ar) = &aspect_ratio {
                image_config.insert("aspectRatio".into(), Value::String(ar.clone()));
            }
            // An upscale always names its tier, the one the request is priced at.
            let tier = extras.resolution.as_deref().or_else(|| task.and_then(|_| model.string_default("resolution")));
            if let Some(size) = tier.and_then(image_size) {
                image_config.insert("imageSize".into(), Value::String(size.into()));
            }
            if let Some(task) = task {
                image_config.insert("task".into(), Value::String(task.into()));
            }
            if let Some(background) = extras.background.as_deref().and_then(image_background) {
                image_config.insert("background".into(), Value::String(background.into()));
            }
            if !image_config.is_empty() {
                gen_config["imageConfig"] = Value::Object(image_config);
            }

            if let Some(seed) = base.seed {
                gen_config["seed"] = Value::Number(seed.into());
            }

            // No `candidateCount`: it defaults to 1, and litegen returns (and
            // bills) one image.

            // Merge extra fields; nothing litegen sets is replaced, the tier
            // (`imageSize`, from `resolution`) included.
            const OWNED: [&str; 5] = ["responseModalities", "candidateCount", "seed", "imageConfig", "imageSize"];
            if let Some(cfg_obj) = gen_config.as_object_mut() {
                for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED.contains(&k)) {
                    cfg_obj.insert(k.clone(), v.clone());
                }
            }

            json!({
                "contents": [{
                    "parts": parts
                }],
                "generationConfig": gen_config
            })
        };

        let builder = crate::providers::auth::apply(
            &self.auth,
            &self.creds(api_key),
            self.client.post(&url).header("Content-Type", "application/json").json(&body),
        )?;
        let resp = crate::providers::inject_trace_headers(builder)
        .send()
        .await
        .map_err(|e| {
            let status_code = e.status().map(|s| s.as_u16());
            // Only a connection that never opened was surely not received:
            // a call that timed out may still run, and bill, at Google.
            let retryable = e.is_connect();
            ProviderError::RequestFailed {
                // No URL in the text, whatever it carries: errors reach callers.
                message: format!("Google request failed: {}", e.without_url()),
                status_code,
                provider_error: None,
                retryable,
            }
        })?;

        // The status before the body (read_vendor_json): a 429, a 408 or a
        // 5xx turned the call away and is retried, after any `Retry-After`
        // (docs/gateway-settings.md); any other error status is Google's refusal.
        let resp_json = crate::providers::read_vendor_json(resp, "Google").await?;

        let mut metadata = HashMap::new();
        metadata.insert("model".to_string(), Value::String(gemini_model.to_string()));

        let (b64_data, mime_type): (String, String) = if is_imagen {
            // Imagen :predict returns:
            //   predictions[0].{bytesBase64Encoded, mimeType}
            // @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> — PredictResponse.predictions (2026-11-09)
            let predictions = resp_json["predictions"].as_array().ok_or_else(|| {
                ProviderError::RequestFailed {
                    message: "Google response missing predictions".to_string(),
                    status_code: None,
                    provider_error: Some(resp_json.clone()),
                    retryable: false,
                }
            })?;

            let first = predictions.first().ok_or_else(|| ProviderError::RequestFailed {
                message: "Google response has empty predictions".to_string(),
                status_code: None,
                provider_error: None,
                retryable: false,
            })?;

            let data = first["bytesBase64Encoded"].as_str().ok_or_else(|| {
                ProviderError::RequestFailed {
                    message: "Google prediction missing bytesBase64Encoded".to_string(),
                    status_code: None,
                    provider_error: Some(resp_json.clone()),
                    retryable: false,
                }
            })?;

            let mime = first["mimeType"].as_str().unwrap_or("image/png").to_string();
            (data.to_string(), mime)
        } else {
            // Gemini returns:
            //   candidates[0].content.parts[{inlineData.data, inlineData.mimeType}]
            let candidates = resp_json["candidates"].as_array().ok_or_else(|| {
                ProviderError::RequestFailed {
                    message: "Google response missing candidates".to_string(),
                    status_code: None,
                    provider_error: Some(resp_json.clone()),
                    retryable: false,
                }
            })?;

            let first_candidate = candidates.first().ok_or_else(|| {
                ProviderError::RequestFailed {
                    message: "Google response has empty candidates".to_string(),
                    status_code: None,
                    provider_error: None,
                    retryable: false,
                }
            })?;

            // A refused image may come with no content at all; the search
            // below then answers with Google's reason.
            let no_parts = Vec::new();
            let parts_arr = first_candidate["content"]["parts"].as_array().unwrap_or(&no_parts);

            // Include any text parts (e.g. revised prompt)
            for part in parts_arr {
                if let Some(text) = part["text"].as_str() {
                    metadata.insert("text".to_string(), Value::String(text.to_string()));
                    break;
                }
            }

            // The final image is the last one that is not a thought: "The
            // model generates up to two interim images to test composition
            // and logic. The last image within Thinking is also the final
            // rendered image." With none, Google's reason is the error.
            // @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (2026-11-09)
            let image_part = parts_arr
                .iter()
                .rev()
                .find(|p| p["inlineData"].is_object() && p["thought"] != Value::Bool(true))
                .ok_or_else(|| {
                    let why = first_candidate["finishReason"]
                        .as_str()
                        .or_else(|| resp_json["promptFeedback"]["blockReason"].as_str())
                        .unwrap_or("no reason given");
                    ProviderError::RequestFailed {
                        message: format!("Google returned no image ({why})"),
                        status_code: None,
                        provider_error: Some(resp_json.clone()),
                        retryable: false,
                    }
                })?;

            let mime = image_part["inlineData"]["mimeType"]
                .as_str()
                .unwrap_or("image/png")
                .to_string();

            let data = image_part["inlineData"]["data"].as_str().ok_or_else(|| {
                ProviderError::RequestFailed {
                    message: "Google inlineData missing data".to_string(),
                    status_code: None,
                    provider_error: None,
                    retryable: false,
                }
            })?;

            (data.to_string(), mime)
        };

        let image_bytes = B64.decode(&b64_data).map_err(|e| ProviderError::RequestFailed {
            message: format!("Failed to decode Google image data: {e}"),
            status_code: None,
            provider_error: None,
            retryable: false,
        })?;

        Ok(GenerationOutput {
            data: image_bytes,
            content_type: mime_type,
            metadata,
            more: Vec::new(),
        })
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
    use wiremock::matchers::{method, path_regex};

    /// L13: every catalog row has its own arm, and an id with none is refused
    /// rather than billed as another model.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        let catalog = crate::capabilities::CapabilityRegistry::from_dir(&dir).unwrap();
        for m in catalog.for_provider("google").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            assert!(GoogleProvider::resolve_model(&m.id).is_some(), "{} has no arm", m.id);
        }
        assert!(GoogleProvider::resolve_model("google/not-a-model").is_none());
    }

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

    fn make_provider(api_base: &str) -> GoogleProvider {
        let mut p = GoogleProvider::new();
        p.configure(ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: "test-api-key".to_string(),
            api_keys: vec![],
            api_base: Some(api_base.to_string()),
            model_mapping: Default::default(),
            extra_headers: Default::default(),
            options: None,
        });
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
            resolution: None, aspect_ratio: Some("1:1".to_string()),
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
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

    /// The key goes in the `x-goog-api-key` header, as every image sample in
    /// Google's docs sends it. In the URL query it rode along in reqwest's
    /// error text ("… for url (…?key=…)") into the 502 body, logs and the DB.
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true> (`-H "x-goog-api-key: $GEMINI_API_KEY"`, 2026-11-09)
    #[tokio::test]
    async fn the_api_key_travels_in_a_header_never_in_the_url() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex("/models/gemini-2.5-flash-image:generateContent"))
            .and(wiremock::matchers::header("x-goog-api-key", "test-api-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "candidates": [{ "content": { "parts": [
                    { "inlineData": { "mimeType": "image/png", "data": B64.encode(b"png") } }
                ] } }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("google/gemini-2.5-flash-image");
        let base = make_base("a lighthouse", "google/gemini-2.5-flash-image");
        provider.generate(&schema, &base, &make_extras(), &empty_materialized()).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert!(received[0].url.query().is_none_or(|q| !q.contains("key")), "{}", received[0].url);
    }

    #[tokio::test]
    async fn a_transport_error_never_carries_the_api_key() {
        // Nothing listens on port 1: a connect error, the case whose text used
        // to include the full URL.
        let mut provider = GoogleProvider::new();
        provider.configure(ProviderInstanceConfig {
            api_key: "AIza-SECRET-TEST-KEY".to_string(),
            api_base: Some("http://127.0.0.1:1/v1beta".to_string()),
            ..Default::default()
        });
        let schema = ref_schema("google/gemini-2.5-flash-image");
        let base = make_base("a lighthouse", "google/gemini-2.5-flash-image");
        let err = provider
            .generate(&schema, &base, &make_extras(), &empty_materialized())
            .await
            .expect_err("nothing listens there");
        assert!(!format!("{err} {err:?}").contains("AIza-SECRET-TEST-KEY"), "{err:?}");

        let check = provider.check_key().await;
        assert_eq!(check.verdict, crate::providers::KeyVerdict::Unknown);
        assert!(!check.message.contains("AIza-SECRET-TEST-KEY"), "{}", check.message);
    }

    #[tokio::test]
    async fn generates_gemini_flash_image() {
        let server = MockServer::start().await;
        let fake_png = b"FAKEPNGDATA";
        let fake_b64 = B64.encode(fake_png);

        Mock::given(method("POST"))
            .and(path_regex("/models/gemini-2.5-flash-image:generateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "candidates": [{
                    "content": {
                        "parts": [
                            {
                                "inlineData": {
                                    "mimeType": "image/png",
                                    "data": fake_b64
                                }
                            }
                        ]
                    }
                }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("google/gemini-2.5-flash-image");
        let base = make_base("a beautiful mountain landscape", "google/gemini-2.5-flash-image");
        let extras = make_extras();
        let materialized = empty_materialized();

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        let output = result.unwrap();
        assert_eq!(output.data, fake_png);

        // Verify outbound request shape
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["contents"][0]["parts"][0]["text"], "a beautiful mountain landscape");
        assert!(body["generationConfig"]["responseModalities"].as_array().is_some());
    }

    fn registry() -> crate::capabilities::CapabilityRegistry {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load")
    }

    /// `gemini-3-pro-image-preview` was shut down on 2026-06-25 when
    /// `gemini-3-pro-image` went GA. Appending `-preview` targets the dead id.
    /// @see <https://aistudio.google.com/docs/changelog> (2026-11-09)
    #[test]
    fn gemini_3_pro_image_is_not_rewritten_to_the_retired_preview_id() {
        let resolved = GoogleProvider::resolve_model("google/gemini-3-pro-image");
        assert_eq!(resolved, Some("gemini-3-pro-image"));
    }

    /// Imagen 3 was shut down 2025-11-10; the whole Imagen surface (Imagen 4)
    /// on 2026-08-17. @see <https://aistudio.google.com/docs/deprecations> (2026-11-09)
    #[test]
    fn catalog_ships_no_imagen_models() {
        let r = registry();
        assert!(
            r.get("google/imagen-3").is_none(),
            "imagen-3.0-generate-002 was shut down on 2025-11-10"
        );
    }

    #[test]
    fn catalog_ships_the_current_nano_banana_2_model() {
        let r = registry();
        assert!(
            r.get("google/gemini-3.1-flash-image").is_some(),
            "gemini-3.1-flash-image (GA 2026-05-28) is the migration target for \
             both gemini-2.5-flash-image and Imagen"
        );
    }

    /// The canonical wire value is the proto enum name. `Modality.IMAGE` in the
    /// Google GenAI SDK serialises as `"IMAGE"`; lowercase is undocumented.
    #[tokio::test]
    async fn response_modalities_uses_the_canonical_uppercase_enum_name() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex("/models/.*:generateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "candidates": [{ "content": { "parts": [
                    { "inlineData": { "mimeType": "image/png", "data": B64.encode(b"x") } }
                ] } }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("google/gemini-3.1-flash-image");
        let base = make_base("a fern", "google/gemini-3.1-flash-image");
        provider
            .generate(&schema, &base, &make_extras(), &empty_materialized())
            .await
            .expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(
            body["generationConfig"]["responseModalities"],
            json!(["IMAGE"])
        );
    }

    /// `imageSize` is a member of `generationConfig.imageConfig`, not of
    /// `generationConfig` itself; the REST `ImageConfig` has `aspectRatio`,
    /// `imageSize`, `background` and `task` (no `personGeneration`).
    /// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> (2026-12-23)
    #[tokio::test]
    async fn image_config_keys_are_nested_under_image_config() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex("/models/.*:generateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "candidates": [{ "content": { "parts": [
                    { "inlineData": { "mimeType": "image/png", "data": B64.encode(b"x") } }
                ] } }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("google/gemini-3-pro-image");
        let base = make_base("a lighthouse", "google/gemini-3-pro-image");
        let mut extras = make_extras();
        extras.resolution = Some("2K".into());

        provider
            .generate(&schema, &base, &extras, &empty_materialized())
            .await
            .expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        let cfg = &body["generationConfig"];
        assert_eq!(cfg["imageConfig"]["imageSize"], "2K");
        assert!(cfg.get("imageSize").is_none(), "imageSize must not be top-level");
        // The aspect ratio still nests under imageConfig alongside them.
        assert_eq!(cfg["imageConfig"]["aspectRatio"], "1:1");
    }

    // ─── Google audit, 2026-10-30: W3–W7 ────────────────────────────────────

    fn gemini_answer(parts: Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({ "candidates": [{ "content": { "parts": parts } }] }))
    }

    async fn sent_body(server: &MockServer) -> Value {
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap()
    }

    /// W3, W4: `candidateCount` is never sent (litegen returns and bills one
    /// image), and `extra` cannot replace what litegen sets, nor put a key of
    /// its own in `imageConfig`.
    #[tokio::test]
    async fn one_image_is_asked_for_and_extra_cannot_replace_what_litegen_sets() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(gemini_answer(json!([{ "inlineData": { "mimeType": "image/png", "data": B64.encode(b"PNG") } }])))
            .mount(&server)
            .await;
        let mut base = make_base("a fox", "google/gemini-3.1-flash-image");
        base.n = 4;
        let mut extras = make_extras();
        // The tier is litegen's (`resolution`): an `extra.imageSize` neither
        // replaces it nor goes anywhere else.
        extras.resolution = Some("2K".into());
        extras.extra = Some(json!({ "responseModalities": ["TEXT"], "candidateCount": 3, "imageSize": "4K", "personGeneration": "allow_all" }));
        make_provider(&server.uri()).generate(&ref_schema("google/gemini-3.1-flash-image"), &base, &extras, &empty_materialized()).await.unwrap();
        let cfg = sent_body(&server).await["generationConfig"].clone();
        assert_eq!(cfg["responseModalities"], json!(["IMAGE"]), "{cfg}");
        assert!(cfg.get("candidateCount").is_none(), "{cfg}");
        assert_eq!(cfg["imageConfig"], json!({ "aspectRatio": "1:1", "imageSize": "2K" }), "{cfg}");
        assert!(cfg.get("imageSize").is_none(), "{cfg}");
    }

    /// W5: the final image is the last non-thought one, and a reply with none
    /// says why, with Google's own answer.
    #[tokio::test]
    async fn the_last_finished_image_is_kept_and_a_refusal_says_why() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(gemini_answer(json!([
                { "thought": true, "inlineData": { "mimeType": "image/png", "data": B64.encode(b"DRAFT") } },
                { "inlineData": { "mimeType": "image/png", "data": B64.encode(b"FIRST") } },
                { "inlineData": { "mimeType": "image/png", "data": B64.encode(b"FINAL") } },
            ])))
            .mount(&server)
            .await;
        let schema = ref_schema("google/gemini-3.1-flash-image");
        let out = make_provider(&server.uri())
            .generate(&schema, &make_base("x", "google/gemini-3.1-flash-image"), &make_extras(), &empty_materialized())
            .await
            .unwrap();
        assert_eq!(out.data, b"FINAL");

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "candidates": [{ "finishReason": "IMAGE_SAFETY", "content": { "parts": [] } }] })))
            .mount(&server)
            .await;
        let err = make_provider(&server.uri())
            .generate(&schema, &make_base("x", "google/gemini-3.1-flash-image"), &make_extras(), &empty_materialized())
            .await
            .unwrap_err();
        match err {
            ProviderError::RequestFailed { message, provider_error, retryable, .. } => {
                assert!(message.contains("IMAGE_SAFETY"), "{message}");
                assert!(provider_error.is_some() && !retryable);
            }
            other => panic!("{other:?}"),
        }
    }

    /// W6: a reference goes with the type its bytes are.
    #[tokio::test]
    async fn a_reference_is_labelled_with_its_real_type() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(gemini_answer(json!([{ "inlineData": { "mimeType": "image/png", "data": B64.encode(b"PNG") } }])))
            .mount(&server)
            .await;
        let jpeg = B64.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1]);
        let materialized = crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Base64(jpeg),
                time_s: None,
            }],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        };
        make_provider(&server.uri())
            .generate(&ref_schema("google/gemini-3.1-flash-image"), &make_base("x", "google/gemini-3.1-flash-image"), &make_extras(), &materialized)
            .await
            .unwrap();
        assert_eq!(sent_body(&server).await["contents"][0]["parts"][1]["inlineData"]["mimeType"], "image/jpeg");
    }

    /// W7: a call that timed out may still have run, and been billed, at
    /// Google: it is never sent again.
    #[tokio::test]
    async fn a_timed_out_call_is_never_sent_again() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(gemini_answer(json!([])).set_delay(std::time::Duration::from_secs(5)))
            .mount(&server)
            .await;
        let mut p = make_provider(&server.uri());
        p.client = Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let err = p
            .generate(&ref_schema("google/gemini-3.1-flash-image"), &make_base("x", "google/gemini-3.1-flash-image"), &make_extras(), &empty_materialized())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: false, .. }), "{err:?}");
    }

    /// A 429 turned the call away and is retried, after the `Retry-After`
    /// Google asked for when it sent one (docs/gateway-settings.md).
    #[tokio::test]
    async fn a_429_is_retryable() {
        let body = json!({ "error": { "code": 429, "message": "Resource has been exhausted (e.g. check quota).", "status": "RESOURCE_EXHAUSTED" } });
        for (answer, wait_ms) in [
            (ResponseTemplate::new(429).insert_header("retry-after", "2").set_body_json(body.clone()), Some(2000)),
            (ResponseTemplate::new(429).set_body_json(body.clone()), None),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("google/gemini-3.1-flash-image"), &make_base("x", "google/gemini-3.1-flash-image"), &make_extras(), &empty_materialized())
                .await
                .unwrap_err();
            match wait_ms {
                Some(ms) => assert!(matches!(&err, ProviderError::RateLimited { retry_after_ms, provider_error: Some(_), .. } if *retry_after_ms == ms), "{err:?}"),
                None => assert!(matches!(&err, ProviderError::RequestFailed { retryable: true, status_code: Some(429), .. }), "{err:?}"),
            }
        }
    }

    /// A gateway's 5xx page is not JSON: the status decides, and the call is
    /// retried rather than failed as an unreadable answer.
    #[tokio::test]
    async fn a_5xx_page_that_is_not_json_is_retryable() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(503).set_body_string("<html>Service Unavailable</html>")).mount(&server).await;
        let err = make_provider(&server.uri())
                .generate(&ref_schema("google/gemini-3.1-flash-image"), &make_base("x", "google/gemini-3.1-flash-image"), &make_extras(), &empty_materialized())
                .await
                .unwrap_err();
        assert!(matches!(&err, ProviderError::RequestFailed { retryable: true, status_code: Some(503), .. }), "{err:?}");
    }

    /// litegen's tier goes as `imageConfig.imageSize`: "Supported values are
    /// `512`, `1K`, `2K`, `4K`" — litegen's `0.5K` is Google's `512`. Every
    /// tier a Google row declares maps; nothing else does.
    /// @see <https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta> (ImageConfig, 2026-11-03)
    #[test]
    fn every_declared_resolution_is_one_of_googles_image_sizes() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        let reg = crate::capabilities::CapabilityRegistry::from_dir(&dir).expect("load");
        let mut seen = 0;
        for m in reg.for_provider("google") {
            if let Some(crate::capabilities::ParamSpec::String(s)) = m.params.get("resolution") {
                for v in &s.enum_values {
                    seen += 1;
                    assert!(matches!(image_size(v), Some("512" | "1K" | "2K" | "4K")), "{}: {v}", m.id);
                }
            }
        }
        assert!(seen > 0, "no Google row declares a resolution");
        assert_eq!((image_size("0.5K"), image_size("1.5K"), image_size("2k")), (Some("512"), None, None));
    }

    // ─── Gemini Nano Banana 3, 2026-12-23 ───────────────────────────────────

    const NB3: &str = "google/gemini-nano-banana-3";

    fn image_ref(role: &str, bytes: &[u8]) -> crate::proxy::materializer::MaterializedRef {
        crate::proxy::materializer::MaterializedRef { role: role.into(), form: MaterializedRefForm::Base64(B64.encode(bytes)), time_s: None }
    }

    /// `background` goes as `imageConfig.background`, in Google's enum, beside
    /// the ratio and the tier; a request that names none sends none, and Google
    /// chooses. An opaque image comes back a JPEG unless asked otherwise, and
    /// keeps the type Google gives it.
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#native-alpha-transparency> (2026-12-23)
    #[tokio::test]
    async fn a_background_goes_in_image_config_in_googles_words() {
        for (asked, sent, mime) in [
            (Some("transparent"), json!({ "aspectRatio": "1:1", "imageSize": "2K", "background": "TRANSPARENT" }), "image/png"),
            (Some("opaque"), json!({ "aspectRatio": "1:1", "imageSize": "2K", "background": "OPAQUE" }), "image/jpeg"),
            (None, json!({ "aspectRatio": "1:1", "imageSize": "2K" }), "image/jpeg"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path_regex("/models/gemini-nano-banana-3:generateContent$"))
                .respond_with(gemini_answer(json!([{ "inlineData": { "mimeType": mime, "data": B64.encode(b"IMG") } }])))
                .mount(&server)
                .await;
            let mut extras = make_extras();
            extras.resolution = Some("2K".into());
            extras.background = asked.map(str::to_string);
            let out = make_provider(&server.uri())
                .generate(&ref_schema(NB3), &make_base("a brass compass", NB3), &extras, &empty_materialized())
                .await
                .unwrap();
            let cfg = sent_body(&server).await["generationConfig"].clone();
            assert_eq!(cfg["imageConfig"], sent, "{asked:?}: {cfg}");
            assert!(cfg.get("background").is_none(), "{cfg}");
            assert_eq!(out.content_type, mime, "{asked:?}");
        }
    }

    /// A hard mask: `Part.imageMetadata.referenceType` names the image to edit
    /// ("BASE_IMAGE": "At most one per turn") and the mask ("MASK"). The image
    /// to edit is the first `init`, the one litegen checks the mask against;
    /// any other goes unnamed, as every image does without a mask.
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing> (2026-12-23)
    #[tokio::test]
    async fn a_mask_names_the_first_init_as_the_base_image() {
        let named = |body: &Value| -> Vec<(String, Value)> {
            body["contents"][0]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["inlineData"].is_object())
                .map(|p| (String::from_utf8(B64.decode(p["inlineData"]["data"].as_str().unwrap()).unwrap()).unwrap(), p["imageMetadata"].clone()))
                .collect()
        };
        for (refs, want) in [
            (
                vec![image_ref("mask", b"MASK"), image_ref("init", b"EDITED"), image_ref("init", b"OTHER")],
                vec![
                    ("MASK".to_string(), json!({ "referenceType": "MASK" })),
                    ("EDITED".to_string(), json!({ "referenceType": "BASE_IMAGE" })),
                    ("OTHER".to_string(), Value::Null),
                ],
            ),
            (vec![image_ref("init", b"EDITED"), image_ref("init", b"OTHER")], vec![("EDITED".to_string(), Value::Null), ("OTHER".to_string(), Value::Null)]),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(gemini_answer(json!([{ "inlineData": { "mimeType": "image/jpeg", "data": B64.encode(b"IMG") } }])))
                .mount(&server)
                .await;
            let materialized = crate::proxy::materializer::MaterializedRequest { refs, cleanup: crate::proxy::materializer::Cleanup::empty() };
            make_provider(&server.uri())
                .generate(&ref_schema(NB3), &make_base("a terracotta mug", NB3), &make_extras(), &materialized)
                .await
                .unwrap();
            assert_eq!(named(&sent_body(&server).await), want);
        }
    }

    /// Direct upsampling is the model with `imageConfig.task: "UPSCALE"` and a
    /// tier, and the image alone in `contents`: "Including user text returns a
    /// `400 INVALID_ARGUMENT` error", and so does an `aspectRatio`. A request
    /// that names no tier is sent the row's, the one it is priced at.
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#direct-upsampling> (2026-12-23)
    #[tokio::test]
    async fn an_upscale_sends_the_image_alone_with_its_task_and_tier() {
        let id = "google/gemini-nano-banana-3-upscale";
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path_regex("/models/gemini-nano-banana-3:generateContent$"))
            .respond_with(gemini_answer(json!([{ "inlineData": { "mimeType": "image/jpeg", "data": B64.encode(b"BIG") } }])))
            .mount(&server)
            .await;
        let mut extras = make_extras();
        extras.aspect_ratio = None;
        let materialized = crate::proxy::materializer::MaterializedRequest {
            refs: vec![image_ref("init", b"SMALL")],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        };
        let out = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("", id), &extras, &materialized).await.unwrap();
        assert_eq!(out.data, b"BIG");
        let body = sent_body(&server).await;
        assert_eq!(body["contents"][0]["parts"], json!([{ "inlineData": { "mimeType": "image/png", "data": B64.encode(b"SMALL") } }]), "{body}");
        assert_eq!(body["generationConfig"]["imageConfig"], json!({ "task": "UPSCALE", "imageSize": "2K" }), "{body}");
    }

    /// "4K and 8K outputs at the HIGH thinking level, can take several minutes.
    /// Configure a client timeout of 300 seconds or higher.": the vendor timeout
    /// (`vendor_timeout_seconds`, 120 s unless an operator raises it) ends a
    /// call, not this client, which used to stop at 120 s whatever it said.
    /// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#limitations> (2026-12-23)
    #[test]
    fn the_client_outlasts_any_vendor_timeout() {
        let client = format!("{:?}", GoogleProvider::new().client);
        assert!(client.contains("3600s"), "{client}");
    }

    /// Both Google adapters check a key by listing one model. Google turns a
    /// bad key down with a 400, as it does a bad request: the reason tells
    /// them apart ("The request is denied because the provided API key is
    /// invalid. It may be in a bad format, cannot be found, or has been
    /// expired").
    /// @see <https://aistudio.google.com/api-reference/models/list-models.md> (2026-12-23)
    /// @see <https://raw.githubusercontent.com/googleapis/googleapis/master/google/api/error_reason.proto> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_listing_one_model() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        reads(
            &[image::<GoogleProvider>(), video::<crate::providers::video::google::GoogleVideoProvider>()],
            "GET /models?pageSize=1",
            ("x-goog-api-key", "the-key"),
            &[
                (answer(200, json!({ "models": [{ "name": "models/gemini-2.5-flash-image" }], "nextPageToken": "n" })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (
                    answer(400, json!({ "error": {
                        "code": 400, "message": "API key not valid. Please pass a valid API key.", "status": "INVALID_ARGUMENT",
                        "details": [
                            { "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "API_KEY_INVALID", "domain": "googleapis.com", "metadata": { "service": "generativelanguage.googleapis.com" } },
                            { "@type": "type.googleapis.com/google.rpc.LocalizedMessage", "locale": "en-US", "message": "API key not valid. Please pass a valid API key." }
                        ]
                    } })),
                    Refused,
                    "Google refused the key (HTTP 400): API key not valid",
                ),
                (answer(400, json!({ "error": { "code": 400, "message": "Request contains an invalid argument.", "status": "INVALID_ARGUMENT" } })), Unknown, "HTTP 400"),
                // "`permission_denied` | 403 Forbidden | Your API key lacks permission for this resource, or your project is restricted".
                (answer(403, json!({ "error": { "code": 403, "message": "Your project has been denied access.", "status": "PERMISSION_DENIED" } })), Refused, "denied access"),
                // "`payment_required` | 402 Payment Required | Your Prepay credit balance is depleted."
                (answer(402, json!({ "error": { "code": 402, "message": "Your Prepay credit balance is depleted." } })), Accepted, "no credit"),
            ],
        )
        .await;
    }
}
