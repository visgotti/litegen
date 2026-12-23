use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{strip_data_prefix, MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::providers::key_check::Question;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, ProviderError,
    ProviderInstanceConfig, build_cost_estimate,
};
use crate::types::*;

/// PixelLab's free question about a key: the balance, in USD and in the
/// subscription's generations, either of which pays.
/// @see <https://api.pixellab.ai/v2/openapi.json> (2026-12-23) — `GET /balance`; "'401': Invalid API token", which a made-up
///   token got (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("PixelLab", "/balance", |a| {
    let usd = a.body["credits"]["usd"].as_f64()?;
    let generations = a.body["subscription"]["generations"].as_f64().unwrap_or(0.0);
    (usd <= 0.0 && generations <= 0.0).then(|| a.no_credit())
});

/// The PixelLab operation a catalog id runs: each is its own endpoint, and
/// answers in the same call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    /// `POST /create-image-pixflux`: 16–400 px a side.
    Pixflux,
    /// `POST /create-image-pixen`: sides divisible by 4, to 512x512 in area.
    Pixen,
    /// `POST /create-image-bitforge`: 16–200 px a side, in a reference's style.
    Bitforge,
    /// `POST /inpaint`: redraws the white of a mask, at the image's own size.
    Inpaint,
    /// `POST /remove-background`: a transparent PNG at the image's own size.
    RemoveBackground,
    /// `POST /image-to-pixelart`: redraws a picture as pixel art.
    ImageToPixelart,
}

impl Operation {
    fn of(model_id: &str) -> Option<Self> {
        Some(match model_id {
            "pixellab/pixflux" => Self::Pixflux,
            "pixellab/pixen" => Self::Pixen,
            "pixellab/bitforge" => Self::Bitforge,
            "pixellab/inpaint" => Self::Inpaint,
            "pixellab/remove-background" => Self::RemoveBackground,
            "pixellab/image-to-pixelart" => Self::ImageToPixelart,
            _ => return None,
        })
    }

    fn path(self) -> &'static str {
        match self {
            Self::Pixflux => "create-image-pixflux",
            Self::Pixen => "create-image-pixen",
            Self::Bitforge => "create-image-bitforge",
            Self::Inpaint => "inpaint",
            Self::RemoveBackground => "remove-background",
            Self::ImageToPixelart => "image-to-pixelart",
        }
    }
}

/// What litegen itself sends to PixelLab; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] = &[
    "description", "negative_description", "image_size", "output_size", "image", "init_image", "style_image", "inpainting_image", "mask_image",
    "color_image", "no_background", "seed", "text_guidance_scale",
];

/// The size a request asks for, `None` when it names none.
fn asked_size(extras: &ImageExtras) -> Option<(u32, u32)> {
    let (w, h) = extras.size.as_deref()?.split_once(['x', 'X'])?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// PixelLab v2: native pixel art (PixelGenie L16). Every operation carried
/// answers at once with the image at native size; a forced palette goes as
/// `color_image`, an image of the colours.
///
/// @see <https://api.pixellab.ai/v2/llms.txt> — base URL, `Authorization: Bearer`, the endpoint list
/// @see <https://api.pixellab.ai/v2/openapi.json> (2026-12-23) — each endpoint's request; all answer
///   `{usage, image: {type, base64, format}}`
pub struct PixelLabProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

impl PixelLabProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(110), extra_headers)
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
        self.config.as_ref().and_then(|c| c.api_base.as_deref()).unwrap_or("https://api.pixellab.ai/v2")
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("pixellab".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    /// A palette as PixelLab's `color_image`: a strip one pixel per colour.
    fn palette_image(palette: &[String]) -> Result<Value, ProviderError> {
        let colours: Vec<[u8; 4]> = palette
            .iter()
            .filter_map(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
            .map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8, 0xff])
            .collect();
        let strip = image::RgbaImage::from_fn(colours.len().max(1) as u32, 1, |x, _| image::Rgba(colours.get(x as usize).copied().unwrap_or([0, 0, 0, 0xff])));
        let mut png = Vec::new();
        strip
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| ProviderError::InvalidRequest(format!("the palette could not be drawn: {e}")))?;
        Ok(json!({ "type": "base64", "base64": B64.encode(png), "format": "png" }))
    }

    /// An image as PixelLab's `Base64Image`, and its size in pixels, which the
    /// operations on an image ask for beside it.
    fn image(r: &MaterializedRef) -> Result<(Value, (u32, u32)), ProviderError> {
        let bytes = match &r.form {
            MaterializedRefForm::Base64(b64) => B64.decode(strip_data_prefix(b64)).ok(),
            MaterializedRefForm::MultipartField { bytes, .. } => Some(bytes.to_vec()),
            MaterializedRefForm::Url(_) => None,
        };
        let unreadable = || ProviderError::InvalidRequest(format!("the {} image could not be read", r.role));
        let bytes = bytes.ok_or_else(unreadable)?;
        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|_| unreadable())?;
        let format = reader.format().map_or("png", |f| f.extensions_str().first().copied().unwrap_or("png"));
        let size = reader.into_dimensions().map_err(|_| unreadable())?;
        let format = if format == "jpg" { "jpeg" } else { format };
        Ok((json!({ "type": "base64", "base64": B64.encode(&bytes), "format": format }), size))
    }

    /// The request body of `operation`, over `extra`'s style hints: litegen's
    /// own fields replace any `extra` names.
    fn body(operation: Operation, base: &BaseGenerationRequest, extras: &ImageExtras, materialized: &MaterializedRequest) -> Result<Value, ProviderError> {
        let size = |(width, height): (u32, u32)| json!({ "width": width, "height": height });
        let find = |role: &str| materialized.refs.iter().find(|r| r.role == role).map(Self::image).transpose();
        let mut body = Value::Object(crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)).map(|(k, v)| (k.clone(), v.clone())).collect());
        let init = find("init")?;
        match operation {
            Operation::Pixflux | Operation::Pixen | Operation::Bitforge => {
                body["description"] = json!(base.prompt);
                body["image_size"] = size(asked_size(extras).unwrap_or((64, 64)));
                if let Some((image, _)) = init {
                    body["init_image"] = image;
                }
                if let Some((image, _)) = find("style")? {
                    body["style_image"] = image;
                }
            }
            Operation::Inpaint => {
                body["description"] = json!(base.prompt);
                if let Some((image, own)) = init {
                    body["inpainting_image"] = image;
                    body["image_size"] = size(own);
                }
                if let Some((mask, _)) = find("mask")? {
                    body["mask_image"] = mask;
                }
            }
            Operation::RemoveBackground => {
                if let Some((image, own)) = init {
                    body["image"] = image;
                    body["image_size"] = size(own);
                }
            }
            Operation::ImageToPixelart => {
                if let Some((image, (w, h))) = init {
                    body["image"] = image;
                    body["image_size"] = size((w, h));
                    // "Recommended output sizes is 1/4 of the input size", "Keep
                    // the same aspect ratio as the input image": that, within
                    // the 16 to 256 px a side the row prices.
                    let longest = (w.max(h) as f64 / 4.0).clamp(16.0, 256.0);
                    let side = |px: u32| ((px as f64 / w.max(h) as f64 * longest).round() as u32).max(16);
                    body["output_size"] = size(asked_size(extras).unwrap_or((side(w), side(h))));
                }
            }
        }
        if let Some(palette) = extras.palette.as_deref() {
            body["color_image"] = Self::palette_image(palette)?;
        }
        if extras.background.as_deref() == Some("transparent") {
            body["no_background"] = json!(true);
        }
        if let Some(np) = base.negative_prompt.as_deref() {
            body["negative_description"] = json!(np);
        }
        if let Some(seed) = base.seed {
            body["seed"] = json!(seed);
        }
        if let Some(g) = extras.guidance_scale {
            body["text_guidance_scale"] = json!(g);
        }
        Ok(body)
    }
}

impl Default for PixelLabProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for PixelLabProvider {
    fn name(&self) -> &str {
        "pixellab"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        if !config.api_keys.is_empty() {
            self.key_pool = Some(ApiKeyPool::shared(config.api_keys.clone()));
        }
        self.client = Self::api_client(&config.extra_headers);
        self.config = Some(config);
    }

    fn is_configured(&self) -> bool {
        self.config.as_ref().is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.key_pool.is_some())
    }

    /// What PixelLab can't make, refused before anything is quoted, reserved
    /// or sent; `generate` asks it first. Pixen: "Must be square when either
    /// side is below 32", and `no_background` "Up to 65,536 px of area …;
    /// larger canvases are refused with it on." Inpaint redraws inside a mask.
    /// @see <https://api.pixellab.ai/v2/openapi.json> (/create-image-pixen, /inpaint, 2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("'{}': {why}", model.id)));
        match Operation::of(&model.id) {
            Some(Operation::Pixen) => {
                let (w, h) = asked_size(extras).unwrap_or((64, 64));
                if w.min(h) < 32 && w != h {
                    return refuse("an image with a side under 32 px must be square");
                }
                if extras.background.as_deref() == Some("transparent") && w as u64 * h as u64 > 65_536 {
                    return refuse("a transparent image has at most 65536 pixels");
                }
            }
            Some(Operation::Inpaint) if !roles.contains(&"mask") => return refuse("send a mask, or a region to edit"),
            _ => {}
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
        let Some(operation) = Operation::of(&model.id) else {
            return Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "pixellab".into() });
        };
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        let creds = self.creds()?;
        let body = Self::body(operation, base, extras, materialized)?;
        let url = format!("{}/{}", self.api_base(), operation.path());
        let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.post(&url).json(&body))?;
        let resp = crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("PixelLab request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            retryable: crate::providers::may_resend_after(&e, true),
        })?;
        let status = resp.status();
        let retry_after = crate::providers::retry_after_ms(resp.headers());
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            // The status first: a gateway's 5xx page is a passing failure.
            let answer: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let detail = answer["detail"]
                .as_str()
                .map(str::to_string)
                .or_else(|| answer["detail"][0]["msg"].as_str().map(str::to_string))
                .unwrap_or_else(|| if answer.is_null() { text.chars().take(200).collect() } else { answer.to_string() });
            if let Some(e) = crate::providers::rate_limited("pixellab", status, retry_after, &format!("PixelLab API error: {detail}"), Some(&answer)) {
                return Err(e);
            }
            return Err(ProviderError::RequestFailed {
                message: format!("PixelLab API error: {detail}"),
                status_code: Some(status.as_u16()),
                provider_error: Some(answer),
                retryable: status.as_u16() >= 500 || status.as_u16() == 429,
            });
        }
        let answer: Value = serde_json::from_str(&text).map_err(|e| ProviderError::RequestFailed {
            message: format!("Failed to parse PixelLab response: {e}"),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: false,
        })?;
        let b64 = answer["image"]["base64"].as_str().ok_or_else(|| ProviderError::RequestFailed {
            message: "PixelLab response has no image".into(),
            status_code: None,
            provider_error: Some(answer.clone()),
            retryable: false,
        })?;
        // The docs' own example answers a data URL ("data:image/png;base64,…").
        let data = B64.decode(strip_data_prefix(b64)).map_err(|e| ProviderError::RequestFailed {
            message: format!("PixelLab image is not base64: {e}"),
            status_code: None,
            provider_error: None,
            retryable: false,
        })?;
        let mut metadata = HashMap::new();
        if let Some(usd) = answer["usage"]["usd"].as_f64() {
            metadata.insert("vendor_usd".to_string(), json!(usd));
        }
        Ok(GenerationOutput { data, content_type: "image/png".into(), metadata, more: Vec::new() })
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &ImageGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, Some(json!({ "model": model.id }))))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::Cleanup;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load").get(id).expect("model").clone()
    }

    fn provider(api_base: &str) -> PixelLabProvider {
        let mut p = PixelLabProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "pl-key".into(), api_base: Some(api_base.into()), ..Default::default() };
        cfg.credentials.api_key = Some("pl-key".into());
        p.configure(cfg);
        p
    }

    fn base(prompt: &str) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "model": "pixellab/pixflux", "prompt": prompt, "seed": 7 })).unwrap()
    }

    fn extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
            palette: Some(vec!["#081820".into(), "#346856".into(), "#88c070".into(), "#e0f8d0".into()]),
            directions: None,
            size: Some("64x48".into()),
            resolution: None, aspect_ratio: None, quality: None, style: None, steps: None,
            guidance_scale: Some(9.5),
            strength: None,
            response_format: "b64_json".into(),
            edit: None, views: Vec::new(),
            extra: Some(json!({ "outline": "single color black outline" })),
            output_format: None,
            background: Some("transparent".into()),
        }
    }

    /// The palette goes as `color_image`, a PNG of its colours; transparency
    /// as `no_background`; the image comes back at native size.
    /// @see <https://api.pixellab.ai/v2/openapi.json> — `create-image-pixflux`
    #[tokio::test]
    async fn pixflux_takes_the_palette_as_a_colour_image_and_answers_native_pixels() {
        let server = MockServer::start().await;
        let art = {
            let mut out = Vec::new();
            image::RgbaImage::from_pixel(64, 48, image::Rgba([8, 24, 32, 255])).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        Mock::given(method("POST"))
            .and(path("/create-image-pixflux"))
            .and(header("authorization", "Bearer pl-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "usage": { "type": "usd", "usd": 0.009 }, "image": { "type": "base64", "base64": B64.encode(&art), "format": "png" } })))
            .mount(&server)
            .await;
        let out = provider(&server.uri())
            .generate(&ref_schema("pixellab/pixflux"), &base("a knight"), &extras(), &MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() })
            .await
            .expect("generate");
        assert_eq!(out.data, art);
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(
            (&body["description"], &body["image_size"], &body["no_background"], &body["seed"], &body["text_guidance_scale"], &body["outline"]),
            (&json!("a knight"), &json!({ "width": 64, "height": 48 }), &json!(true), &json!(7), &json!(9.5), &json!("single color black outline"))
        );
        assert_eq!(body["color_image"]["type"], "base64");
        let swatch = image::load_from_memory(&B64.decode(body["color_image"]["base64"].as_str().unwrap()).unwrap()).unwrap().to_rgba8();
        let colours: Vec<[u8; 4]> = swatch.pixels().map(|p| p.0).collect();
        assert_eq!(colours, [[0x08, 0x18, 0x20, 255], [0x34, 0x68, 0x56, 255], [0x88, 0xc0, 0x70, 255], [0xe0, 0xf8, 0xd0, 255]], "one pixel per colour");
    }

    #[tokio::test]
    async fn a_refusal_is_pixellabs_own_answer() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/create-image-pixflux"))
            .respond_with(ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "msg": "image_size.width must be at most 400" }] })))
            .mount(&server)
            .await;
        let err = provider(&server.uri())
            .generate(&ref_schema("pixellab/pixflux"), &base("x"), &extras(), &MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() })
            .await
            .unwrap_err();
        assert!(matches!(&err, ProviderError::RequestFailed { status_code: Some(422), retryable: false, .. }), "{err:?}");
        assert!(err.to_string().contains("at most 400"), "{err}");
    }

    // ─── Pixen, Bitforge and the operations on an image, 2026-12-23 ─────────
    // @see <https://api.pixellab.ai/v2/openapi.json> (2026-12-23)

    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::new(w, h).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    /// An image of each role, `w` by `h`, as the base64 rows hand it over.
    fn images(roles: &[&str], w: u32, h: u32) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles.iter().map(|role| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Base64(B64.encode(png(w, h))), time_s: None }).collect(),
            cleanup: Cleanup::empty(),
        }
    }

    fn plain() -> ImageExtras {
        ImageExtras { palette: None, size: None, guidance_scale: None, extra: None, background: None, ..extras() }
    }

    fn request(id: &str, prompt: &str) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "model": id, "prompt": prompt })).unwrap()
    }

    /// A PixelLab that answers every call with one image, as its docs show it:
    /// a data URL.
    async fn answering() -> MockServer {
        let server = MockServer::start().await;
        let data_url = format!("data:image/png;base64,{}", B64.encode(b"PIXELS"));
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "usage": { "type": "usd", "usd": 0.007 }, "image": { "type": "base64", "base64": data_url } })))
            .mount(&server)
            .await;
        server
    }

    /// Every operation is its own endpoint and sends its own fields: the size
    /// asked for (64x64 when none is), or the image's own for the operations
    /// on one, and each image as a `Base64Image`. The answer's `base64` is
    /// read with or without a data URL's prefix.
    #[tokio::test]
    async fn each_operation_sends_its_own_fields_to_its_own_endpoint() {
        let server = answering().await;
        let p = provider(&server.uri());
        let sized = |size: &str| ImageExtras { size: Some(size.into()), ..plain() };
        let b64 = |w, h| json!({ "type": "base64", "base64": B64.encode(png(w, h)), "format": "png" });
        let wh = |w: u32, h: u32| json!({ "width": w, "height": h });
        let cases: Vec<(&str, ImageExtras, MaterializedRequest, Value)> = vec![
            (
                "pixen",
                ImageExtras { background: Some("transparent".into()), extra: Some(json!({ "detail": "low detail", "description": "other" })), ..sized("256x128") },
                images(&[], 1, 1),
                json!({ "description": "a knight", "image_size": wh(256, 128), "no_background": true, "detail": "low detail" }),
            ),
            (
                "bitforge",
                ImageExtras { extra: Some(json!({ "style_strength": 50 })), ..plain() },
                images(&["init", "style"], 32, 32),
                json!({ "description": "a knight", "image_size": wh(64, 64), "init_image": b64(32, 32), "style_image": b64(32, 32), "style_strength": 50 }),
            ),
            ("pixflux", sized("32x64"), images(&["init"], 32, 64), json!({ "description": "a knight", "image_size": wh(32, 64), "init_image": b64(32, 64) })),
            (
                "inpaint",
                ImageExtras { guidance_scale: Some(4.0), ..plain() },
                images(&["mask", "init"], 48, 40),
                json!({ "description": "a knight", "image_size": wh(48, 40), "inpainting_image": b64(48, 40), "mask_image": b64(48, 40), "text_guidance_scale": 4.0 }),
            ),
            (
                "remove-background",
                ImageExtras { extra: Some(json!({ "text": "the knight" })), ..plain() },
                images(&["init"], 48, 40),
                json!({ "text": "the knight", "image": b64(48, 40), "image_size": wh(48, 40) }),
            ),
            ("image-to-pixelart", sized("64x64"), images(&["init"], 256, 256), json!({ "image": b64(256, 256), "image_size": wh(256, 256), "output_size": wh(64, 64) })),
            // "Recommended output sizes is 1/4 of the input size", same shape.
            (
                "image-to-pixelart",
                ImageExtras { extra: Some(json!({ "fixer": true, "init_image_strength": 200 })), ..plain() },
                images(&["init"], 512, 256),
                json!({ "image": b64(512, 256), "image_size": wh(512, 256), "output_size": wh(128, 64), "fixer": true, "init_image_strength": 200 }),
            ),
        ];
        for (op, extras, refs, want) in cases {
            let id = format!("pixellab/{op}");
            let out = p.generate(&ref_schema(&id), &request(&id, "a knight"), &extras, &refs).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
            assert_eq!((out.data.as_slice(), out.metadata.get("vendor_usd")), (&b"PIXELS"[..], Some(&json!(0.007))), "{id}");
            let sent = server.received_requests().await.unwrap().pop().unwrap();
            let path = match op {
                "pixen" | "bitforge" | "pixflux" => format!("/create-image-{op}"),
                op => format!("/{op}"),
            };
            assert_eq!(sent.url.path(), path, "{id}");
            assert_eq!(serde_json::from_slice::<Value>(&sent.body).unwrap(), want, "{id}");
        }
    }

    /// Pixen "Must be square when either side is below 32", and with
    /// `no_background` "larger canvases [than 65,536 px] are refused"; an
    /// inpaint needs its mask: each refused before any call.
    #[tokio::test]
    async fn what_pixellab_cannot_make_is_refused_before_any_call() {
        let server = answering().await;
        let p = provider(&server.uri());
        let transparent = |size: &str| ImageExtras { size: Some(size.into()), background: Some("transparent".into()), ..plain() };
        for (id, extras, refs) in [
            ("pixellab/pixen", ImageExtras { size: Some("16x32".into()), ..plain() }, images(&[], 1, 1)),
            ("pixellab/pixen", transparent("512x256"), images(&[], 1, 1)),
            ("pixellab/inpaint", plain(), images(&["init"], 32, 32)),
        ] {
            let err = p.generate(&ref_schema(id), &request(id, "x"), &extras, &refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
        for size in ["256x256", "512x128"] {
            let id = "pixellab/pixen";
            p.generate(&ref_schema(id), &request(id, "x"), &transparent(size), &images(&[], 1, 1)).await.unwrap_or_else(|e| panic!("{size}: {e:?}"));
        }
    }

    /// An id with no endpoint is refused, and every catalog row has one.
    #[test]
    fn every_catalog_row_has_its_own_endpoint() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        let catalog = crate::capabilities::CapabilityRegistry::from_dir(&dir).unwrap();
        let mut ids: Vec<&str> = catalog.for_provider("pixellab").map(|m| m.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["pixellab/bitforge", "pixellab/image-to-pixelart", "pixellab/inpaint", "pixellab/pixen", "pixellab/pixflux", "pixellab/remove-background"]);
    }

    /// A key is checked by asking for the balance: "both USD credits and
    /// remaining subscription generations", either of which pays.
    /// @see <https://api.pixellab.ai/v2/openapi.json> (2026-12-23) — `GET /balance`
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_the_balance() {
        use crate::providers::key_check::testing::{answer, image, reads};
        use crate::providers::KeyVerdict::*;
        let balance = |usd: f64, left: i64| json!({ "credits": { "type": "usd", "usd": usd }, "subscription": { "type": "generations", "status": "active", "plan": "Tier 2: Pixel Artisan", "generations": left, "total": 2000 } });
        reads(
            &[image::<PixelLabProvider>()],
            "GET /balance",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, balance(10.5, 450)), Accepted, ""),
                (answer(200, balance(0.0, 450)), Accepted, ""),
                (answer(200, balance(0.0, 0)), Accepted, "no credit"),
                // What a made-up token got on 2026-12-23.
                (answer(401, json!({ "detail": "Invalid API token" })), Refused, "Invalid API token"),
            ],
        )
        .await;
    }
}
