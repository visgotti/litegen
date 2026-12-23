use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, GenerationOutput, HealthCheckResult, ImageExtras,
    ImageProvider, ProviderError, ProviderInstanceConfig, build_cost_estimate,
};
use crate::types::*;

/// MiniMax image generation provider.
///
/// Synchronous, with the image inline. Bearer auth. Region split via api_base
/// (api.minimax.io international vs api.minimax.cn China: the platform.minimax.cn
/// specs say `servers: - url: https://api.minimax.cn`, 2026-11-09).
///
/// - `image-01` and `image-01-live`: `POST /v1/image_generation` returns
///   `{data: {image_base64: [..]}, base_resp: {status_code, status_msg}}` for
///   `response_format: "base64"`.
/// - `MiniMax-H3-Image` and its Highspeed twin: `POST /v1/images/generations`
///   from text, `POST /v1/images/edits` with reference images, both returning
///   `{data: [{b64_json, size, revised_prompt}]}` for `response_format:
///   "b64_json"`, and OpenAI-style errors behind a real HTTP status.
///
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-t2i.md> (2026-12-23)
///   Verbatim: "Response format for images. Default: url. Options: url, base64."
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
///   Verbatim: "`b64_json`: Base64-encoded image data, not supported with streaming"
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-edits.md> (2026-12-23)
pub struct MiniMaxImageProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

impl MiniMaxImageProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(180), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            auth: AuthSpec::bearer(),
            client: Self::api_client(&Default::default()),
        }
    }

    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or("https://api.minimax.io/v1")
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("minimax".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    fn resolve_model(model_id: &str) -> &str {
        model_id.strip_prefix("minimax/").unwrap_or(model_id)
    }

    /// Whether a catalog id is an H3-Image model, on `/v1/images/…`.
    fn is_h3(model_id: &str) -> bool {
        Self::resolve_model(model_id).starts_with("MiniMax-H3-Image")
    }

    /// One H3-Image call: text to `images/generations`, reference images to
    /// `images/edits`, in the order the prompt counts them.
    ///
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-edits.md> (2026-12-23)
    async fn generate_h3(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let creds = self.creds()?;
        let native = crate::providers::wire_model(self.config.as_ref(), &model.id, Self::resolve_model(&model.id));
        let images: Vec<Value> = materialized.refs.iter().filter_map(|r| ref_image(&r.form)).map(|url| json!({ "image_url": url })).collect();
        let edit = !images.is_empty();
        let mut body = json!({
            "model": native,
            "prompt": base.prompt,
            // No `n`: litegen returns and bills one image, MiniMax's default.
            "response_format": "b64_json",
        });
        if edit {
            body["images"] = Value::Array(images);
        }
        // "In this form, do not set `aspect_ratio` or `area` (not even to
        // `auto`)": an exact size goes alone. Else litegen's tier is MiniMax's
        // `area`, the row's own when none is named, so the image is the one it
        // was priced as.
        if let Some(size) = extras.size.as_deref() {
            body["size"] = Value::String(size.to_string());
        } else {
            if let Some(tier) = extras.resolution.as_deref().or(model.string_default("resolution")) {
                body["area"] = Value::String(tier.to_string());
            }
            if let Some(ar) = extras.aspect_ratio.as_deref() {
                body["aspect_ratio"] = Value::String(ar.to_string());
            }
        }
        if let Some(format) = extras.output_format.as_deref() {
            body["output_format"] = Value::String(format.to_string());
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11). images/edits has no `disable_prompt_enhanced`.
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| {
                matches!(k, "model" | "prompt" | "images" | "n" | "size" | "area" | "aspect_ratio" | "output_format" | "response_format" | "stream")
                    || (edit && k == PROMPT_AS_WRITTEN)
            };
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let url = format!("{}/images/{}", self.api_base(), if edit { "edits" } else { "generations" });
        let builder = crate::providers::auth::apply(
            &self.auth,
            &creds,
            // "The server waits up to 600 seconds; set the client timeout to at
            // least 600 seconds."; litegen's vendor timeout still ends the call
            // first where it is shorter.
            self.client.post(&url).timeout(std::time::Duration::from_secs(600)).header("Content-Type", "application/json").json(&body),
        )?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("MiniMax request failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                // "This endpoint is not idempotent": a call that timed out may
                // still run, and bill; only a connection that never opened is
                // sent again.
                retryable: e.is_connect(),
            })?;
        // "if all images fail, a 402, 422 or 500 error response is returned.
        // Only successful images are charged."
        let data = crate::providers::read_vendor_json(resp, "MiniMax").await?;
        let image = &data["data"][0];
        if let Some(b64) = image["b64_json"].as_str() {
            let mut out = output(native, b64)?;
            if let Some(prompt) = image["revised_prompt"].as_str() {
                out.metadata.insert("revised_prompt".to_string(), Value::String(prompt.to_string()));
            }
            return Ok(out);
        }
        let message = match (image["error"]["code"].as_str(), image["error"]["message"].as_str()) {
            (Some(code), Some(why)) => format!("MiniMax made no image ({code}): {why}"),
            _ => "MiniMax response missing data[0].b64_json".to_string(),
        };
        Err(ProviderError::RequestFailed { message, status_code: None, provider_error: Some(data), retryable: false })
    }
}

/// H3-Image's switch for sending the prompt as written: "When `true`, the
/// original `prompt` is used and the request must specify the aspect ratio".
/// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
const PROMPT_AS_WRITTEN: &str = "disable_prompt_enhanced";

/// A reference image as a public URL or a data URI of the bytes' own type.
fn ref_image(form: &MaterializedRefForm) -> Option<String> {
    match form {
        MaterializedRefForm::Url(u) => Some(u.clone()),
        MaterializedRefForm::Base64(b64) => Some(crate::proxy::materializer::base64_data_uri(b64, Some("image/png"))),
        _ => None,
    }
}

/// The image MiniMax answered with, typed by its own bytes.
fn output(native: &str, b64: &str) -> Result<GenerationOutput, ProviderError> {
    let data = B64.decode(b64).map_err(|e| ProviderError::RequestFailed {
        message: format!("Failed to decode MiniMax image: {e}"),
        status_code: None,
        provider_error: None,
        retryable: false,
    })?;
    let content_type = crate::proxy::materializer::sniff_image_mime(&data).unwrap_or("image/png").to_string();
    let metadata = HashMap::from([("model".to_string(), Value::String(native.to_string()))]);
    Ok(GenerationOutput { data, content_type, metadata, more: Vec::new() })
}

impl Default for MiniMaxImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for MiniMaxImageProvider {
    fn name(&self) -> &str {
        "minimax"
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

    /// What H3-Image can't take, refused before anything is quoted, reserved or
    /// sent; `generate` asks it first: an exact size beside a tier or a ratio,
    /// and the prompt as written without a shape or on an edit.
    /// @see <https://platform.minimax.io/docs/guides/image-generation.md> (2026-12-23)
    ///   "Setting `aspect_ratio` or `area` while `size` is `WIDTHxHEIGHT` returns 400."
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
    ///   "If `size` is not `WIDTHxHEIGHT` and `aspect_ratio` is omitted or `auto`, 400 is returned."
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if !Self::is_h3(&model.id) {
            return Ok(());
        }
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        if extras.size.is_some() && (extras.resolution.is_some() || extras.aspect_ratio.is_some()) {
            return refuse("send an exact size, or resolution and/or aspect_ratio, not both");
        }
        if extras.extra.as_ref().is_some_and(|e| e[PROMPT_AS_WRITTEN] == true) {
            if !roles.is_empty() {
                return refuse("disable_prompt_enhanced is for text-to-image only");
            }
            if extras.size.is_none() && extras.aspect_ratio.is_none() {
                return refuse("disable_prompt_enhanced needs a size or an aspect_ratio");
            }
        }
        Ok(())
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        if Self::is_h3(&model.id) {
            return self.generate_h3(model, base, extras, materialized).await;
        }
        let creds = self.creds()?;
        let native = crate::providers::wire_model(self.config.as_ref(), &model.id, Self::resolve_model(&model.id));
        let url = format!("{}/image_generation", self.api_base());

        let mut body = json!({
            "model": native,
            "prompt": base.prompt,
            // No `n`: MiniMax makes (and bills) up to 9 images, and litegen
            // returns and bills one; the default is 1.
            "response_format": "base64",
        });
        // "width … height … Range [512, 2048], must be divisible by 8. If both
        // `width/height` and `aspect_ratio` are provided, `aspect_ratio` takes
        // priority": an exact size goes alone, so the ratio cannot override it.
        // @see https://platform.minimax.io/docs/api-reference/image-generation-t2i.md (2026-11-03)
        let size = extras.size.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));
        if let Some((w, h)) = size {
            body["width"] = Value::Number(w.into());
            body["height"] = Value::Number(h.into());
        } else if let Some(ar) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = Value::String(ar.to_string());
        }
        // "seed … Using the same seed and parameters produces reproducible images."
        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }
        // subject_reference: [{type: "character", image_file: <url or data-uri>}]
        let subject_ref: Vec<Value> =
            materialized.refs.iter().filter_map(|r| ref_image(&r.form)).map(|f| json!({ "type": "character", "image_file": f })).collect();
        if !subject_ref.is_empty() {
            body["subject_reference"] = Value::Array(subject_ref);
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11).
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| matches!(k, "model" | "prompt" | "n" | "response_format" | "aspect_ratio" | "subject_reference" | "width" | "height" | "seed");
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let builder = crate::providers::auth::apply(
            &self.auth,
            &creds,
            self.client.post(&url).header("Content-Type", "application/json").json(&body),
        )?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("MiniMax request failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                // A call that timed out may still run, and bill: only a
                // connection that never opened is sent again.
                retryable: e.is_connect(),
            })?;

        let status = resp.status();
        let data = crate::providers::read_vendor_json(resp, "MiniMax").await?;

        // MiniMax returns HTTP 200 with base_resp.status_code != 0 on logical errors.
        let code = data["base_resp"]["status_code"].as_i64().unwrap_or(0);
        if code != 0 {
            let msg = data["base_resp"]["status_msg"].as_str().unwrap_or("Unknown error").to_string();
            return Err(ProviderError::RequestFailed {
                message: format!("MiniMax API error ({code}): {msg}"),
                status_code: Some(status.as_u16()),
                provider_error: Some(data),
                retryable: false,
            });
        }

        let b64 = data["data"]["image_base64"][0]
            .as_str()
            .or_else(|| data["data"]["image_base64"].as_str())
            .ok_or_else(|| ProviderError::RequestFailed {
                message: "MiniMax response missing data.image_base64".to_string(),
                status_code: None,
                provider_error: Some(data.clone()),
                retryable: false,
            })?;
        output(native, b64)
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

    async fn health_check(&self) -> HealthCheckResult {
        if !self.is_configured() {
            return HealthCheckResult {
                healthy: false,
                message: "MiniMax provider not configured".into(),
                latency_ms: None,
            };
        }
        HealthCheckResult { healthy: true, message: "MiniMax provider configured".into(), latency_ms: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::Cleanup;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> MiniMaxImageProvider {
        let mut p = MiniMaxImageProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "mm-key".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("mm-key".to_string());
        p.configure(cfg);
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(), model: model.to_string(), n: 1, negative_prompt: None,
            seed: None, reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None, resolution: None, aspect_ratio: Some("16:9".to_string()), quality: None, style: None,
            steps: None, guidance_scale: None, strength: None, response_format: "url".to_string(), extra: None,
            edit: None, views: Vec::new(),
            output_format: None, background: None,
            expand: None,
            layout: None, mask_prompt: None,
            preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        }
    }

    #[tokio::test]
    async fn generates_image_01() {
        let server = MockServer::start().await;
        let png = b"MINIMAXPNG";
        let b64 = B64.encode(png);
        Mock::given(method("POST"))
            .and(path("/image_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": { "image_base64": [b64] },
                "base_resp": { "status_code": 0, "status_msg": "success" }
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("minimax/image-01");
        let base = make_base("a koi pond at dusk", "minimax/image-01");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, png);

        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Bearer mm-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["model"], "image-01");
        assert_eq!(body["response_format"], "base64");
        assert_eq!(body["aspect_ratio"], "16:9");
    }

    // ─── ByteDance/MiniMax/Vidu audit, 2026-10-30: W6 ───────────────────────

    /// W6: `n` is never sent: MiniMax generates (and bills) up to 9 images,
    /// while litegen returns and bills one.
    #[tokio::test]
    async fn one_image_is_asked_for() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/image_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": { "image_base64": [B64.encode(b"IMG")] }, "base_resp": { "status_code": 0 } })))
            .mount(&server)
            .await;
        let mut base = make_base("a fox", "minimax/image-01");
        base.n = 4;
        make_provider(&server.uri()).generate(&ref_schema("minimax/image-01"), &base, &make_extras(), &crate::proxy::materializer::MaterializedRequest::default()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert!(body.get("n").is_none(), "{body}");
    }

    /// "width … height … Range [512, 2048], must be divisible by 8. If both
    /// `width/height` and `aspect_ratio` are provided, `aspect_ratio` takes
    /// priority": an exact size goes as width/height without the ratio that
    /// would override it, and `seed` goes as MiniMax's own; `extra` cannot
    /// replace any of them.
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-t2i.md> (2026-11-03)
    #[tokio::test]
    async fn a_size_goes_as_width_and_height_and_a_seed_goes_too() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/image_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": { "image_base64": [B64.encode(b"IMG")] }, "base_resp": { "status_code": 0 } })))
            .mount(&server)
            .await;
        let mut base = make_base("a fox", "minimax/image-01");
        base.seed = Some(42);
        let mut extras = make_extras();
        extras.size = Some("1024x768".into());
        extras.extra = Some(json!({ "width": 512, "height": 512, "seed": 1 }));
        make_provider(&server.uri()).generate(&ref_schema("minimax/image-01"), &base, &extras, &crate::proxy::materializer::MaterializedRequest::default()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["width"].as_u64(), body["height"].as_u64(), body["seed"].as_i64()), (Some(1024), Some(768), Some(42)), "{body}");
        assert!(body.get("aspect_ratio").is_none(), "the ratio would take priority over the size: {body}");
    }

    /// W14: a submit that timed out may still run, and bill, at the vendor:
    /// it is never sent again.
    #[tokio::test]
    async fn a_timed_out_submit_is_never_sent_again() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})).set_delay(std::time::Duration::from_secs(5)))
            .mount(&server)
            .await;
        let mut p = make_provider(&server.uri());
        p.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let err = p.generate(&ref_schema("minimax/image-01"), &make_base("x", "minimax/image-01"), &make_extras(), &crate::proxy::materializer::MaterializedRequest::default()).await.unwrap_err();
        assert!(matches!(err, ProviderError::RequestFailed { retryable: false, .. }), "{err:?}");
    }

    /// W14: a gateway's 5xx page is not JSON and a 429 turned the call away;
    /// both are judged by their status before any parse and may be sent again.
    #[tokio::test]
    async fn a_gateway_page_or_a_rate_limit_may_be_sent_again() {
        for (status, body) in [(502, "<html>bad gateway</html>"), (429, "too many requests")] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&server).await;
            let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
            let err = make_provider(&server.uri())
                .generate(&ref_schema("minimax/image-01"), &make_base("x", "minimax/image-01"), &make_extras(), &materialized)
                .await
                .unwrap_err();
            assert!(err.is_retryable(), "{status}: {err:?}");
        }
    }

    // ─── MiniMax-H3-Image, image-01-live (model-drift, 2026-12-23) ───────────

    const H3_IMAGE: [&str; 2] = ["minimax/MiniMax-H3-Image", "minimax/MiniMax-H3-Image-Highspeed"];

    fn png() -> Vec<u8> {
        let mut png = Vec::new();
        image::RgbaImage::new(8, 8).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    }

    async fn mount_h3(server: &MockServer, endpoint: &str, bytes: &[u8]) {
        Mock::given(method("POST"))
            .and(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1792308678,
                "data": [{ "b64_json": B64.encode(bytes), "size": "2720x1536", "revised_prompt": "Warm afternoon light" }],
                "output_format": "png",
                "usage": { "generated_images": 1, "output_tokens": 4080 },
                "request_id": "021792308678142a2c883cf675b9804d"
            })))
            .mount(server)
            .await;
    }

    async fn first_body(server: &MockServer) -> Value {
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap()
    }

    fn h3_extras() -> ImageExtras {
        ImageExtras { aspect_ratio: None, ..make_extras() }
    }

    /// Text goes to `POST /v1/images/generations` with litegen's tier as
    /// MiniMax's `area` (the row's own when none is asked, "default `4K`"),
    /// never an `n`, and the image comes back inline with the prompt MiniMax
    /// rewrote.
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
    #[tokio::test]
    async fn h3_image_makes_an_image_from_text_at_the_tier_asked() {
        for id in H3_IMAGE {
            for (tier, ratio, area) in [(Some("2K"), Some("16:9"), "2K"), (None, None, "4K")] {
                let server = MockServer::start().await;
                mount_h3(&server, "/images/generations", &png()).await;
                let mut extras = h3_extras();
                extras.resolution = tier.map(str::to_string);
                extras.aspect_ratio = ratio.map(str::to_string);
                extras.output_format = Some("png".into());
                let mut base = make_base("an orange cat on a windowsill", id);
                base.n = 3;
                let out = make_provider(&server.uri()).generate(&ref_schema(id), &base, &extras, &MaterializedRequest::default()).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
                assert_eq!((out.data, out.content_type.as_str()), (png(), "image/png"));
                assert_eq!(out.metadata.get("revised_prompt"), Some(&json!("Warm afternoon light")));
                let mut want = json!({
                    "model": id.trim_start_matches("minimax/"), "prompt": "an orange cat on a windowsill",
                    "area": area, "output_format": "png", "response_format": "b64_json",
                });
                if let Some(r) = ratio {
                    want["aspect_ratio"] = json!(r);
                }
                assert_eq!(first_body(&server).await, want, "{id}");
            }
        }
    }

    /// Reference images go to `POST /v1/images/edits` as `images[].image_url`
    /// ("a public URL … a `data:image/<format>;base64,<Base64>` data URI"),
    /// in the order the prompt counts them ("the cat in image 1").
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-edits.md> (2026-12-23)
    #[tokio::test]
    async fn h3_image_edits_send_every_image_in_order() {
        let id = "minimax/MiniMax-H3-Image";
        let server = MockServer::start().await;
        mount_h3(&server, "/images/edits", &png()).await;
        let refs = MaterializedRequest {
            refs: vec![
                crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url("https://img.test/cat.jpg".into()), time_s: None },
                crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(B64.encode(png())), time_s: None },
            ],
            cleanup: Cleanup::empty(),
        };
        make_provider(&server.uri()).generate(&ref_schema(id), &make_base("swap the cat in image 1 for the dog in image 2", id), &h3_extras(), &refs).await.unwrap();
        let body = first_body(&server).await;
        assert_eq!(
            body["images"],
            json!([{ "image_url": "https://img.test/cat.jpg" }, { "image_url": format!("data:image/png;base64,{}", B64.encode(png())) }]),
            "{body}"
        );
        assert!(body.get("subject_reference").is_none(), "image-01's field: {body}");
    }

    /// "Setting `aspect_ratio` or `area` while `size` is `WIDTHxHEIGHT` returns
    /// 400": an exact size goes alone, and beside a tier or a ratio it is
    /// refused before any call.
    /// @see <https://platform.minimax.io/docs/guides/image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn h3_image_takes_an_exact_size_alone() {
        let id = "minimax/MiniMax-H3-Image";
        let server = MockServer::start().await;
        mount_h3(&server, "/images/generations", &png()).await;
        let p = make_provider(&server.uri());
        let mut extras = h3_extras();
        extras.size = Some("2720x1536".into());
        for (tier, ratio) in [(Some("2K"), None), (None, Some("16:9"))] {
            let mixed = ImageExtras { resolution: tier.map(str::to_string), aspect_ratio: ratio.map(str::to_string), size: extras.size.clone(), ..make_extras() };
            let err = p.generate(&ref_schema(id), &make_base("x", id), &mixed, &MaterializedRequest::default()).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{tier:?} {ratio:?}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
        p.generate(&ref_schema(id), &make_base("x", id), &extras, &MaterializedRequest::default()).await.unwrap();
        let body = first_body(&server).await;
        assert_eq!(body["size"], "2720x1536", "{body}");
        assert!(body.get("area").is_none() && body.get("aspect_ratio").is_none(), "{body}");
    }

    /// `disable_prompt_enhanced`: "When `true`, the original `prompt` is used
    /// and the request must specify the aspect ratio", and "Image edits always
    /// apply prompt enhancement". Without a shape, or with an image, it is
    /// refused before any call.
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
    #[tokio::test]
    async fn turning_prompt_enhancement_off_needs_a_shape_and_no_image() {
        let id = "minimax/MiniMax-H3-Image";
        let server = MockServer::start().await;
        mount_h3(&server, "/images/generations", &png()).await;
        let p = make_provider(&server.uri());
        let off = |ratio: Option<&str>| ImageExtras { aspect_ratio: ratio.map(str::to_string), extra: Some(json!({ "disable_prompt_enhanced": true })), ..make_extras() };
        let image = || MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url("https://img.test/cat.jpg".into()), time_s: None }],
            cleanup: Cleanup::empty(),
        };
        for (extras, refs) in [(off(None), MaterializedRequest::default()), (off(Some("1:1")), image())] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
        p.generate(&ref_schema(id), &make_base("x", id), &off(Some("1:1")), &MaterializedRequest::default()).await.unwrap();
        assert_eq!(first_body(&server).await["disable_prompt_enhanced"], true);
    }

    /// An image MiniMax withheld is an error with its reason, never sent
    /// again: as HTTP 422 when no image was made, or as the item's `error`.
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-h3-generations.md> (2026-12-23)
    #[tokio::test]
    async fn an_image_h3_withholds_says_why() {
        let id = "minimax/MiniMax-H3-Image";
        let withheld = json!({ "error": { "code": "1027", "message": "output image failed content safety check" } });
        for (status, answer) in [
            (422, json!({ "type": "error", "error": { "type": "unprocessable_entity_error", "message": "output image failed content safety check (1027)", "http_code": "422" }, "data": [withheld.clone()] })),
            (200, json!({ "data": [withheld.clone()], "output_format": "jpeg", "usage": { "generated_images": 0 } })),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_json(answer)).mount(&server).await;
            let err = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &h3_extras(), &MaterializedRequest::default()).await.unwrap_err();
            assert!(!err.is_retryable() && err.to_string().contains("failed content safety check"), "{status}: {err:?}");
        }
    }

    /// `image-01-live` shares image-01's endpoint and body, by its own id.
    /// @see <https://platform.minimax.io/docs/api-reference/image-generation-t2i.md> (2026-12-23)
    #[tokio::test]
    async fn image_01_live_goes_to_image_01s_endpoint_by_its_own_id() {
        let id = "minimax/image-01-live";
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/image_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": { "image_base64": [B64.encode(png())] }, "base_resp": { "status_code": 0 } })))
            .mount(&server)
            .await;
        make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a cartoon fox", id), &make_extras(), &MaterializedRequest::default()).await.unwrap();
        let body = first_body(&server).await;
        assert_eq!((body["model"].as_str(), body["aspect_ratio"].as_str()), (Some("image-01-live"), Some("16:9")), "{body}");
    }
}
