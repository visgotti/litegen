use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};

use crate::capabilities::ModelSchema;
use crate::providers::auth::AuthSpec;
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{send, with_json, Call};
use crate::providers::{BaseGenerationRequest, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig};
use crate::proxy::materializer::MaterializedRequest;

/// Recraft's free question about a key: who it belongs to.
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-12-23) — `GET /users/me`: "Returns information of
///   the current user including credits balance."
/// @see <https://www.recraft.ai/docs/api-reference/error-handling.md> (2026-12-23) — "`401` | The `Authorization` header is
///   missing, or the token is invalid | `text/plain`: `request unauthorized`", which a made-up key got (2026-12-23)
pub(crate) const KEY_QUESTION: Question =
    Question::get("Recraft", "/users/me", |a| a.body["credits"].as_f64().is_some_and(|credits| credits <= 0.0).then(|| a.no_credit()));

/// One of Recraft's image tools: `POST /images/{path}` with the image it works
/// on in `image_url`.
/// @see <https://www.recraft.ai/docs/api-reference/image-inputs-and-results.md> (2026-12-23)
///   Verbatim: "a **[data URL]** (a `data:image/...;base64,...` string)", one of the
///   "two interchangeable formats" of "Every endpoint that takes an image (or mask) as input"
struct Tool {
    /// The catalog id after `recraft/`.
    id: &'static str,
    path: &'static str,
    /// What it does, for a refusal.
    what: &'static str,
    /// The `model` it names: "Inpainting, outpainting, and background operations
    /// use Recraft V3"; the others take none, or pick their own.
    model: Option<&'static str>,
    /// Works inside a mask (`mask_url`, white edits).
    mask: bool,
    /// A field only this row sends.
    fixed: Option<(&'static str, &'static str)>,
}

const V3: Option<&str> = Some("recraftv3");

/// @see <https://www.recraft.ai/docs/api-reference/pricing.md> (2026-12-23), one page a tool under `/docs/api-reference/tools/`
const TOOLS: &[Tool] = &[
    Tool { id: "remove-background", path: "removeBackground", what: "background removal", model: None, mask: false, fixed: None },
    Tool { id: "replace-background", path: "replaceBackground", what: "a background swap", model: V3, mask: false, fixed: None },
    Tool { id: "inpaint", path: "inpaint", what: "inpainting", model: V3, mask: true, fixed: None },
    Tool { id: "generate-background", path: "generateBackground", what: "generating a background", model: V3, mask: true, fixed: None },
    Tool { id: "outpaint", path: "outpaint", what: "outpainting", model: V3, mask: false, fixed: None },
    Tool { id: "erase-region", path: "eraseRegion", what: "erasing a region", model: None, mask: true, fixed: None },
    Tool { id: "vectorize", path: "vectorize", what: "vectorizing", model: None, mask: false, fixed: None },
    Tool { id: "vectorize-pro", path: "vectorize", what: "vectorizing", model: None, mask: false, fixed: Some(("version", "v1_pro")) },
    Tool { id: "upscale-crisp", path: "crispUpscale", what: "an upscale", model: None, mask: false, fixed: None },
    Tool { id: "upscale-creative", path: "creativeUpscale", what: "an upscale", model: None, mask: false, fixed: None },
    Tool { id: "enhance-details", path: "enhance", what: "enhancing details", model: None, mask: false, fixed: None },
    Tool { id: "remix", path: "variateImage", what: "a remix", model: None, mask: false, fixed: None },
];

/// Recraft image generation provider (raster + vector).
///
/// Synchronous, OpenAI-SDK-compatible: `POST /v1/images/generations` returns
/// `{created, data: [{url | b64_json}]}`. We request `b64_json` so the bytes
/// come back inline (Recraft result URLs expire). Bearer auth. Image-only. A
/// V3 row with an `init` image goes to `POST /v1/images/imageToImage`, and each
/// of Recraft's image tools to its own endpoint ([`Tool`]).
///
/// @see <https://www.recraft.ai/docs/api-reference/getting-started.md> — base + auth
///   Verbatim: "'https://external.api.recraft.ai/v1'"
///   Verbatim: "Authorization: Bearer RECRAFT_API_TOKEN"
/// @see <https://www.recraft.ai/docs/api-reference/endpoints.md>
///   Verbatim: "POST https://external.api.recraft.ai/v1/images/generations"
pub struct RecraftProvider {
    api: VendorApi,
    /// Result downloads ([`super::fetch_result`]).
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

impl RecraftProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("recraft", "https://external.api.recraft.ai/v1", AuthSpec::bearer(), super::LONGEST_CALL),
            asset_client: super::download_client(),
            public_assets_only: true,
        }
    }

    fn resolve_model(model_id: &str) -> &str {
        model_id.strip_prefix("recraft/").unwrap_or(model_id)
    }

    /// The tool a catalog id names, if it names one.
    fn tool(native: &str) -> Option<&'static Tool> {
        TOOLS.iter().find(|t| t.id == native)
    }
}

/// What litegen itself sends to Recraft; `extra` cannot replace it
/// (`extra.model` would run another model at this row's price).
const OWNED_FIELDS: &[&str] = &[
    "prompt",
    "model",
    "n",
    "response_format",
    "image_format",
    "size",
    "style",
    "negative_prompt",
    "random_seed",
    "text_layout",
    "image_url",
    "mask_url",
    "strength",
    "style_reference_urls",
    "expand_left",
    "expand_top",
    "expand_right",
    "expand_bottom",
    "version",
];

impl Default for RecraftProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for RecraftProvider {
    fn name(&self) -> &str {
        "recraft"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What Recraft can't take, refused before anything is quoted, reserved or
    /// sent; `generate` asks it first:
    /// - a tool works on an init image, and inside a mask (or a region litegen
    ///   draws as one) where it takes one; an outpaint grows some side;
    /// - "V4 Styles models **always** require a style", as images "**or**
    ///   `style_id`", and `zdr` "Can't be combined with style references";
    /// - image to image has no `size`: the result keeps its image's shape.
    ///
    /// @see <https://www.recraft.ai/docs/api-reference/models/recraft-v4-styles.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/tools/image-to-image.md> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let has = |role: &str| roles.contains(&role);
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("'{}': {why}", model.id)));
        let native = Self::resolve_model(&model.id);
        if let Some(tool) = Self::tool(native) {
            if !has("init") {
                return refuse(&format!("{} needs an init image", tool.what));
            }
            if tool.mask && !has("mask") {
                return refuse("send a mask, or a region to edit");
            }
            if tool.id == "outpaint" && !extras.expand.as_ref().is_some_and(|e| e.left + e.top + e.right + e.bottom > 0) {
                return refuse("say how many pixels to add to at least one side (`expand`)");
            }
            return Ok(());
        }
        if native.starts_with("recraftv4_styles") {
            let extra = |k: &str| extras.extra.as_ref().map_or(&Value::Null, |e| &e[k]);
            match (has("style"), extra("style_id").is_string()) {
                (false, false) => return refuse("needs a style: send 1 to 10 images with role style, or a style_id"),
                (true, true) => return refuse("takes style images or a style_id, not both"),
                (true, false) if extra("zdr") == &Value::Bool(true) => return refuse("zero data retention (zdr) can't go with style images"),
                _ => {}
            }
        }
        if model.capabilities.text_to_image && has("init") && (extras.size.is_some() || extras.aspect_ratio.is_some()) {
            return refuse("an image-to-image result keeps its image's shape: send no size or aspect_ratio");
        }
        Ok(())
    }

    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> — request fields
    ///   (`prompt`, `model`, `style`/`style_id`, `n`, `size`, `negative_prompt`,
    ///   `response_format`, `controls`) and the `data[].url`/`data[].b64_json` response.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        // The quote asked the same before anything was reserved.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        let native = Self::resolve_model(&model.id);
        let tool = Self::tool(native);
        let image = |role: &str| materialized.refs.iter().find(|r| r.role == role).map(|r| r.form.to_url());
        let init = image("init");
        // The endpoint, and the `model` it is sent.
        let (path, names) = match tool {
            Some(t) => (t.path, t.model),
            None if init.is_some() => ("imageToImage", Some(native)),
            None => ("generations", Some(native)),
        };
        let is_vector = native.contains("vector");

        let mut body = json!({ "response_format": "b64_json" });
        if model.prompt.max_length != Some(0) {
            body["prompt"] = Value::String(base.prompt.clone());
        }
        let wire = names.map(|native| self.api.wire_model(&model.id, native).to_string());
        if let Some(wire) = wire.as_ref() {
            body["model"] = Value::String(wire.clone());
        }
        if tool.is_none() {
            // litegen returns and bills one image.
            body["n"] = json!(1);
        }
        // A raster image comes back as webp unless asked ("`image_format` |
        // … default is `webp`"); vector models answer SVG and take no format.
        // @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-10-30)
        if !is_vector {
            body["image_format"] = json!(extras.output_format.as_deref().unwrap_or("png"));
        }
        if let Some(t) = tool {
            if t.mask {
                body["mask_url"] = json!(image("mask"));
            }
            if let Some((field, value)) = t.fixed {
                body[field] = json!(value);
            }
        } else if init.is_some() {
            // "`strength` | float, **required**": the row's default when none is asked.
            let default = match model.params.get("strength") {
                Some(crate::capabilities::ParamSpec::Float(f)) => f.default,
                _ => None,
            };
            body["strength"] = json!(extras.strength.or(default).unwrap_or(0.5));
        }
        if let Some(init) = init {
            body["image_url"] = Value::String(init);
        }
        // V4 Styles: "1 to 10 URLs or data URLs of reference images".
        let styles: Vec<String> = materialized.refs.iter().filter(|r| r.role == "style").map(|r| r.form.to_url()).collect();
        if !styles.is_empty() {
            body["style_reference_urls"] = json!(styles);
        }
        if let Some(e) = extras.expand.as_ref() {
            for (field, px) in [("expand_left", e.left), ("expand_top", e.top), ("expand_right", e.right), ("expand_bottom", e.bottom)] {
                body[field] = json!(px);
            }
        }
        // `size` takes an exact `WxH` or a `w:h` ratio ("Works with every
        // model. Prefer it."); an exact size the caller sent wins.
        // @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("Image sizes", 2026-11-03)
        // A remix must have one: its row defaults to 1:1.
        if let Some(size) = extras.size.as_deref().or(extras.aspect_ratio.as_deref()).or(model.string_default("aspect_ratio")) {
            body["size"] = Value::String(size.to_string());
        }
        // The curated `style` names are V2's and V3's; V4 and later reject one
        // with a 400 (their style is a `style_id` or reference images). So only
        // forward style for recraftv2/recraftv3* native ids.
        let supports_style = native.starts_with("recraftv2") || native.starts_with("recraftv3");
        if supports_style {
            if let Some(style) = extras.style.as_deref() {
                body["style"] = Value::String(style.to_string());
            }
        }
        if let Some(np) = base.negative_prompt.as_deref() {
            body["negative_prompt"] = Value::String(np.to_string());
        }
        // Recraft's seed parameter is `random_seed`, supported on all models.
        // @see <https://www.recraft.ai/docs/api-reference/endpoints.md>
        if let Some(seed) = base.seed {
            body["random_seed"] = Value::Number(seed.into());
        }
        if let Some(obj) = body.as_object_mut() {
            // The V3 tools take their `style` as an extra.
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k) && !(tool.is_some() && k == "style")) {
                obj.insert(k.clone(), v.clone());
            }
        }
        // PixelGenie L16: a palette as preferred colours, inside whatever
        // `controls` `extra` sent; a hint, never forced.
        // @see <https://www.recraft.ai/docs/api-reference/endpoints.md> — Controls, `colors`
        if let Some(palette) = extras.palette.as_ref() {
            let colours: Vec<Value> = palette
                .iter()
                .filter_map(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                .map(|v| json!({ "rgb": [(v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff] }))
                .collect();
            if !body["controls"].is_object() {
                body["controls"] = json!({});
            }
            body["controls"]["colors"] = Value::Array(colours);
        }
        // 3D doc §4: the layout's text boxes as Recraft's `text_layout`, one
        // word and four relative points each, clockwise from the top-left.
        // Written after `extra`, which cannot replace it.
        // @see <https://www.recraft.ai/docs/api-reference/endpoints.md> — Text Layout
        if let Some(layout) = extras.layout.as_ref() {
            let words: Vec<Value> = layout
                .iter()
                .filter(|item| item.kind == crate::capabilities::LayoutKind::Text)
                .map(|item| {
                    let b = item.bounds;
                    json!({
                        "text": item.text.clone().unwrap_or_default(),
                        "bbox": [[b.x, b.y], [b.x + b.w, b.y], [b.x + b.w, b.y + b.h], [b.x, b.y + b.h]],
                    })
                })
                .collect();
            body["text_layout"] = Value::Array(words);
        }

        let answer = send(with_json(self.api.post(&format!("images/{path}"))?, body), "Recraft", Call::Billed).await?.json()?;
        // `data[0]`, or the one `image` most tools answer ("The result is a
        // single `image`, not a `data` array"), as the base64 litegen asks
        // for, or by URL if the account forces url responses.
        let at = if answer["image"].is_object() { "/image" } else { "/data/0" };
        let bytes = super::image_at(&answer, at, &self.asset_client, self.public_assets_only, "Recraft").await?;
        let metadata = wire.map(|wire| ("model".to_string(), json!(wire))).into_iter().collect();
        // A remix's model "decides whether the output is raster or vector", and
        // litegen names none: an SVG says so itself.
        Ok(super::output(bytes, if is_vector { "image/svg+xml" } else { "image/png" }, metadata))
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> RecraftProvider {
        let mut p = RecraftProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "rc-token".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("rc-token".to_string());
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
            size: Some("1024x1024".to_string()),
            resolution: None,
            aspect_ratio: None,
            quality: None,
            style: Some("digital_illustration".to_string()),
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

    /// An aspect ratio goes as `size: "w:h"` ("Works with every model.
    /// Prefer it."); an exact `size` the caller also sent wins.
    /// @see <https://www.recraft.ai/docs/api-reference/appendix.md> ("Image sizes"), read 2026-11-03
    #[tokio::test]
    async fn an_aspect_ratio_goes_as_size_and_an_exact_size_wins() {
        for (size, ratio, want) in [(None, Some("16:9"), "16:9"), (Some("1024x1024"), Some("16:9"), "1024x1024")] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/images/generations"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "data": [{ "b64_json": "iVBORw0KGgo=" }] })))
                .mount(&server)
                .await;
            let extras =
                ImageExtras { size: size.map(str::to_string), resolution: None, aspect_ratio: ratio.map(str::to_string), style: None, ..make_extras() };
            let _ = make_provider(&server.uri())
                .generate(&ref_schema("recraft/recraftv4_1"), &make_base("a lighthouse", "recraft/recraftv4_1"), &extras, &MaterializedRequest { refs: vec![] })
                .await;
            let req = &server.received_requests().await.unwrap()[0];
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["size"], want, "{body}");
        }
    }

    #[tokio::test]
    async fn generates_recraftv3_image() {
        let server = MockServer::start().await;
        let fake_png = b"RECRAFTPNG";
        let b64 = B64.encode(fake_png);

        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1700000000,
                "data": [{ "b64_json": b64 }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("recraft/recraftv3");
        let base = make_base("a friendly robot mascot", "recraft/recraftv3");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![] };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, fake_png);

        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Bearer rc-token");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["model"], "recraftv3");
        assert_eq!(body["prompt"], "a friendly robot mascot");
        assert_eq!(body["size"], "1024x1024");
        assert_eq!(body["style"], "digital_illustration");
        assert_eq!(body["response_format"], "b64_json");
    }

    /// Recraft's seed parameter is `random_seed`, not `seed`.
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md>
    #[tokio::test]
    async fn seed_is_sent_as_random_seed() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{ "b64_json": B64.encode(b"png") }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("recraft/recraftv3");
        let mut base = make_base("a race car", "recraft/recraftv3");
        base.seed = Some(4242);

        provider.generate(&schema, &base, &make_extras(), &MaterializedRequest { refs: vec![] }).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["random_seed"], 4242);
        assert!(body.get("seed").is_none(), "Recraft has no `seed` field");
    }

    /// Text layout: one word per element, its bbox four relative points
    /// clockwise from the top-left; "supported by Recraft V3 and Recraft V3
    /// Vector models only".
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> — Text Layout
    #[tokio::test]
    async fn a_text_layout_is_sent_as_recrafts_four_point_boxes() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": B64.encode(b"png") }] })))
            .mount(&server)
            .await;
        let layout: Vec<crate::types::LayoutItem> = serde_json::from_value(json!([
            { "box": { "x": 0.3, "y": 0.45, "w": 0.3, "h": 0.1 }, "kind": "text", "text": "Recraft" },
        ]))
        .unwrap();
        let extras = ImageExtras { layout: Some(layout), extra: Some(json!({ "text_layout": [] })), ..make_extras() };
        make_provider(&server.uri())
            .generate(&ref_schema("recraft/recraftv3"), &make_base("a sign", "recraft/recraftv3"), &extras, &MaterializedRequest { refs: vec![] })
            .await
            .expect("generate");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        let bbox = &body["text_layout"][0]["bbox"];
        assert_eq!(body["text_layout"][0]["text"], "Recraft", "{body}");
        let pts: Vec<(f64, f64)> = bbox.as_array().unwrap().iter().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect();
        let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        for (got, want) in pts.iter().zip([(0.3, 0.45), (0.6, 0.45), (0.6, 0.55), (0.3, 0.55)]) {
            assert!(close(*got, want), "{pts:?}");
        }
    }

    /// A palette is a hint here (PixelGenie L16): Recraft's `controls.colors`,
    /// "An array of preferable colors", `{rgb: [r, g, b]}` each, at most 10;
    /// other `controls` sent in `extra` are kept.
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> — Controls
    #[tokio::test]
    async fn a_palette_is_sent_as_recrafts_preferred_colours() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": B64.encode(b"png") }] })))
            .mount(&server)
            .await;
        let extras =
            ImageExtras { palette: Some(vec!["#ff6432".into(), "#081820".into()]), extra: Some(json!({ "controls": { "no_text": true } })), ..make_extras() };
        make_provider(&server.uri())
            .generate(&ref_schema("recraft/recraftv3"), &make_base("a fox", "recraft/recraftv3"), &extras, &MaterializedRequest { refs: vec![] })
            .await
            .expect("generate");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["controls"], json!({ "no_text": true, "colors": [{ "rgb": [255, 100, 50] }, { "rgb": [8, 24, 32] }] }), "{body}");
    }

    // ─── Recraft audit, 2026-10-30 ──────────────────────────────────────────

    fn no_refs() -> MaterializedRequest {
        MaterializedRequest { refs: vec![] }
    }

    async fn refusing_server() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "code": "stop" }))).mount(&server).await;
        server
    }

    /// F1, F5: a raster image is asked for as PNG (Recraft's `image_format`
    /// defaults to webp), a vector one is not, and `extra` never replaces
    /// what litegen sends (`extra.model` on recraftv3 would run a $0.30 model).
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-10-30)
    #[tokio::test]
    async fn a_raster_image_is_asked_for_as_png_and_extra_cannot_replace_what_litegen_sends() {
        let server = refusing_server().await;
        let mut extras = make_extras();
        extras.extra = Some(json!({
            "model": "recraftv4_1_pro_vector", "response_format": "url", "image_format": "webp", "n": 4, "prompt": "other", "style_id": "abc"
        }));
        let _ =
            make_provider(&server.uri()).generate(&ref_schema("recraft/recraftv3"), &make_base("a lighthouse", "recraft/recraftv3"), &extras, &no_refs()).await;
        let mut vector = make_extras();
        vector.style = None;
        vector.size = None;
        let _ = make_provider(&server.uri())
            .generate(&ref_schema("recraft/recraftv4_1_vector"), &make_base("a lighthouse", "recraft/recraftv4_1_vector"), &vector, &no_refs())
            .await;
        let bodies: Vec<Value> = server.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice(&r.body).unwrap()).collect();
        let raster = &bodies[0];
        assert_eq!(raster["model"], "recraftv3");
        assert_eq!(raster["response_format"], "b64_json");
        assert_eq!(raster["image_format"], "png");
        assert_eq!(raster["n"], 1);
        assert_eq!(raster["prompt"], "a lighthouse");
        assert_eq!(raster["style_id"], "abc");
        assert!(bodies[1].get("image_format").is_none(), "{}", bodies[1]);
    }

    /// F10: "some errors return plain text, others JSON. Read the body as text
    /// first" — a plain-text 401 keeps Recraft's words, and a 429 or 5xx was
    /// turned away and may be sent again.
    /// @see <https://www.recraft.ai/docs/api-reference/error-handling.md> (2026-10-30)
    #[tokio::test]
    async fn an_error_says_what_recraft_said_in_whatever_form() {
        for (status, body, retryable) in [(401, "request unauthorized", false), (503, "upstream unavailable", true), (429, "Too many requests", true)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(status).set_body_string(body).insert_header("content-type", "text/plain"))
                .mount(&server)
                .await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("recraft/recraftv3"), &make_base("x", "recraft/recraftv3"), &make_extras(), &no_refs())
                .await
                .unwrap_err();
            assert!(
                matches!(&err, ProviderError::RequestFailed { status_code: Some(s), retryable: r, message, .. }
                    if *s == status && *r == retryable && message.contains(body)),
                "{status}: {err:?}"
            );
        }
    }

    /// Recraft answers in the same call, so one that timed out may have run
    /// and been billed: it is never sent again.
    #[tokio::test]
    async fn a_timed_out_call_is_never_sent_again() {
        let slow = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })).set_delay(std::time::Duration::from_secs(5)))
            .mount(&slow)
            .await;
        let mut p = make_provider(&slow.uri());
        p.api.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let err = p.generate(&ref_schema("recraft/recraftv3"), &make_base("x", "recraft/recraftv3"), &make_extras(), &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::Lost { .. }), "{err:?}");
    }

    /// F5: a result named by URL is fetched without the key, only from a
    /// public address, at most 64 MiB, and an error status is not an image.
    #[tokio::test]
    async fn a_url_result_is_fetched_only_from_a_public_address() {
        let server = MockServer::start().await;
        let cdn = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "url": format!("{}/r.png", cdn.uri()) }] })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\n".to_vec())).mount(&cdn).await;
        let mut provider = make_provider(&server.uri());
        provider.public_assets_only = true;
        let err = provider.generate(&ref_schema("recraft/recraftv3"), &make_base("x", "recraft/recraftv3"), &make_extras(), &no_refs()).await.unwrap_err();
        assert!(matches!(err, ProviderError::Lost { .. }), "{err:?}");
        assert!(cdn.received_requests().await.unwrap().is_empty(), "a private address was fetched");
    }

    // ─── V4 Styles, image to image and the image tools, 2026-12-23 ──────────

    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";

    /// A PNG (or a mask) of each role, as the base64 rows hand it over.
    fn images(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .map(|role| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Base64(B64.encode(PNG)), time_s: None })
                .collect(),
        }
    }

    fn png_url() -> String {
        format!("data:image/png;base64,{}", B64.encode(PNG))
    }

    fn plain() -> ImageExtras {
        ImageExtras { size: None, style: None, ..make_extras() }
    }

    /// The JSON bodies `server` received, each with its path.
    async fn bodies(server: &MockServer) -> Vec<(String, Value)> {
        server.received_requests().await.unwrap().iter().map(|r| (r.url.path().to_string(), serde_json::from_slice(&r.body).expect("a JSON body"))).collect()
    }

    /// V4 Styles go to Generate image with the style as "1 to 10 URLs or data
    /// URLs of reference images", or a saved `style_id`; "A request with
    /// neither is rejected", the two are alternatives ("Use this **or**
    /// `style_id`"), and `zdr` "Can't be combined with style references": each
    /// refused before any call.
    /// @see <https://www.recraft.ai/docs/api-reference/models/recraft-v4-styles.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-12-23)
    #[tokio::test]
    async fn a_v4_style_comes_from_its_reference_images_or_a_style_id() {
        let server = refusing_server().await;
        let p = make_provider(&server.uri());
        let id = "recraft/recraftv4_styles_pro";
        let with = |extra: Value| ImageExtras { extra: Some(extra), ..plain() };
        let _ = p.generate(&ref_schema(id), &make_base("a lighthouse", id), &with(json!({ "style_match": "precise" })), &images(&["style", "style"])).await;
        let _ = p.generate(&ref_schema(id), &make_base("a lighthouse", id), &with(json!({ "style_id": "abc", "zdr": true })), &no_refs()).await;
        let sent = bodies(&server).await;
        assert_eq!(sent[0].0, "/images/generations");
        assert_eq!(
            sent[0].1,
            json!({
                "prompt": "a lighthouse", "model": "recraftv4_styles_pro", "n": 1, "response_format": "b64_json", "image_format": "png",
                "style_reference_urls": [png_url(), png_url()], "style_match": "precise"
            })
        );
        assert_eq!((&sent[1].1["style_id"], &sent[1].1["zdr"]), (&json!("abc"), &json!(true)));
        assert!(sent[1].1.get("style_reference_urls").is_none());
        for (extras, refs, why) in [
            (plain(), no_refs(), "no style at all"),
            (with(json!({ "style_id": "abc" })), images(&["style"]), "both"),
            (with(json!({ "zdr": true })), images(&["style"]), "zdr with style images"),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{why}: {err:?}");
        }
        assert_eq!(bodies(&server).await.len(), 2, "nothing more was sent");
    }

    /// An init image on a V3 row goes to `POST /v1/images/imageToImage`:
    /// `strength` is "**required**" there ("`0` is almost identical, `1` is the
    /// least similar"), the V3 style, negative prompt and seed still go, and
    /// there is no `size` (one asked for is refused before any call).
    /// @see <https://www.recraft.ai/docs/api-reference/tools/image-to-image.md> (2026-12-23)
    #[tokio::test]
    async fn an_init_image_on_v3_goes_to_image_to_image() {
        let server = refusing_server().await;
        let p = make_provider(&server.uri());
        let id = "recraft/recraftv3";
        let mut base = make_base("winter", id);
        base.negative_prompt = Some("people".into());
        base.seed = Some(7);
        let extras = ImageExtras { strength: Some(0.2), style: Some("digital_illustration".into()), ..plain() };
        let _ = p.generate(&ref_schema(id), &base, &extras, &images(&["init"])).await;
        let vector = "recraft/recraftv3_vector";
        let _ = p.generate(&ref_schema(vector), &make_base("winter", vector), &plain(), &images(&["init"])).await;
        let sent = bodies(&server).await;
        assert!(sent.iter().all(|(path, _)| path == "/images/imageToImage"));
        assert_eq!(
            sent[0].1,
            json!({
                "prompt": "winter", "model": "recraftv3", "n": 1, "response_format": "b64_json", "image_format": "png", "image_url": png_url(),
                "strength": 0.2, "style": "digital_illustration", "negative_prompt": "people", "random_seed": 7
            })
        );
        assert_eq!((&sent[1].1["model"], &sent[1].1["strength"]), (&json!("recraftv3_vector"), &json!(0.5)), "the row's default strength");
        assert!(sent[1].1.get("image_format").is_none(), "an SVG has no raster format");
        for extras in [ImageExtras { size: Some("1024x1024".into()), ..plain() }, ImageExtras { aspect_ratio: Some("16:9".into()), ..plain() }] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &images(&["init"])).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        }
        assert_eq!(bodies(&server).await.len(), 2, "nothing more was sent");
    }

    /// Each tool is its own endpoint and sends only its own fields: the image
    /// in `image_url` (a mask in `mask_url`), and `recraftv3` where "Other
    /// models don't support" it.
    /// @see <https://www.recraft.ai/docs/api-reference/tools/inpainting.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/tools/outpainting.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/tools/vectorize.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/tools/remix.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/tools/remove-background.md> (2026-12-23)
    /// @see <https://www.recraft.ai/docs/api-reference/tools/background.md> (2026-12-23)
    #[tokio::test]
    async fn each_tool_sends_its_own_fields_to_its_own_endpoint() {
        let server = refusing_server().await;
        let p = make_provider(&server.uri());
        let masked = ["init", "mask"];
        let raster = json!({ "image_url": png_url(), "response_format": "b64_json", "image_format": "png" });
        let svg = json!({ "image_url": png_url(), "response_format": "b64_json" });
        let and = |body: &Value, more: Value| {
            let mut out = body.as_object().unwrap().clone();
            out.extend(more.as_object().unwrap().clone());
            Value::Object(out)
        };
        let v3 = and(&raster, json!({ "prompt": "a wooden bridge", "model": "recraftv3" }));
        let extra = |v: Value| ImageExtras { extra: Some(v), ..plain() };
        let cases: Vec<(&str, &str, ImageExtras, &[&str], Value)> = vec![
            (
                "inpaint",
                "inpaint",
                extra(json!({ "style": "Illustration", "model": "recraftv4_1_pro" })),
                &masked,
                and(&v3, json!({ "mask_url": png_url(), "style": "Illustration" })),
            ),
            ("generate-background", "generateBackground", plain(), &masked, and(&v3, json!({ "mask_url": png_url() }))),
            (
                "outpaint",
                "outpaint",
                ImageExtras { expand: Some(crate::types::Expand { left: 256, bottom: 64, ..Default::default() }), ..plain() },
                &["init"],
                and(&v3, json!({ "expand_left": 256, "expand_top": 0, "expand_right": 0, "expand_bottom": 64 })),
            ),
            (
                "erase-region",
                "eraseRegion",
                ImageExtras { output_format: Some("webp".into()), ..plain() },
                &masked,
                and(&raster, json!({ "mask_url": png_url(), "image_format": "webp" })),
            ),
            (
                "vectorize",
                "vectorize",
                extra(json!({ "shape_stacking": "cut_out", "version": "v1_pro" })),
                &["init"],
                and(&svg, json!({ "shape_stacking": "cut_out" })),
            ),
            ("vectorize-pro", "vectorize", plain(), &["init"], and(&svg, json!({ "version": "v1_pro" }))),
            ("upscale-crisp", "crispUpscale", plain(), &["init"], raster.clone()),
            ("upscale-creative", "creativeUpscale", extra(json!({ "zdr": true })), &["init"], and(&raster, json!({ "zdr": true }))),
            ("enhance-details", "enhance", extra(json!({ "refinement": "subtle" })), &["init"], and(&raster, json!({ "refinement": "subtle" }))),
            ("remix", "variateImage", plain(), &["init"], and(&raster, json!({ "size": "1:1" }))),
            ("remix", "variateImage", ImageExtras { aspect_ratio: Some("16:9".into()), ..plain() }, &["init"], and(&raster, json!({ "size": "16:9" }))),
            // These two uploaded their image as multipart, one of
            // them as `file`, which Recraft's OpenAPI names `image`.
            ("remove-background", "removeBackground", extra(json!({ "zdr": true })), &["init"], and(&raster, json!({ "zdr": true }))),
            (
                "replace-background",
                "replaceBackground",
                extra(json!({ "style": "Illustration", "zdr": true })),
                &["init"],
                and(&v3, json!({ "style": "Illustration", "zdr": true })),
            ),
        ];
        for (tool, _, extras, roles, _) in &cases {
            let id = format!("recraft/{tool}");
            let _ = p.generate(&ref_schema(&id), &make_base("a wooden bridge", &id), extras, &images(roles)).await;
        }
        for ((path, body), (tool, endpoint, _, _, want)) in bodies(&server).await.iter().zip(&cases) {
            assert_eq!((path.as_str(), body), (format!("/images/{endpoint}").as_str(), want), "{tool}");
        }
        assert_eq!(bodies(&server).await.len(), cases.len());
    }

    /// What a tool needs is refused before any call when it is missing: the
    /// image, the mask (or a region drawn as one), a side to grow.
    #[tokio::test]
    async fn a_tool_without_what_it_works_on_is_refused_before_any_call() {
        let server = refusing_server().await;
        let p = make_provider(&server.uri());
        let none = ImageExtras { expand: Some(crate::types::Expand::default()), ..plain() };
        for (id, extras, refs) in [
            ("recraft/upscale-crisp", plain(), no_refs()),
            ("recraft/remove-background", plain(), no_refs()),
            ("recraft/replace-background", plain(), no_refs()),
            ("recraft/inpaint", plain(), images(&["init"])),
            ("recraft/erase-region", plain(), images(&["init"])),
            ("recraft/outpaint", plain(), images(&["init"])),
            ("recraft/outpaint", none, images(&["init"])),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert!(bodies(&server).await.is_empty(), "nothing sent");
    }

    /// "The result is a single `image`, not a `data` array" on the tools that
    /// make one image; a vectorizer's is an SVG, and so is a remix that comes
    /// back as one.
    #[tokio::test]
    async fn a_tools_one_image_is_read_and_labelled() {
        for (id, answer, want) in [
            ("recraft/upscale-crisp", json!({ "created": 1, "credits": 4, "image": { "image_id": "i", "b64_json": B64.encode(b"BIGGER") } }), "image/png"),
            ("recraft/vectorize", json!({ "image": { "b64_json": B64.encode(b"<svg/>") } }), "image/svg+xml"),
            ("recraft/remix", json!({ "data": [{ "b64_json": B64.encode(b"<svg/>") }] }), "image/svg+xml"),
            ("recraft/remove-background", json!({ "created": 1, "credits": 10, "image": { "image_id": "i", "b64_json": B64.encode(b"CUTOUT") } }), "image/png"),
            ("recraft/replace-background", json!({ "created": 1, "credits": 40, "data": [{ "b64_json": B64.encode(b"SWAPPED") }] }), "image/png"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
            let out = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("", id), &plain(), &images(&["init"])).await.expect(id);
            assert_eq!(out.content_type, want, "{id}");
            assert!(!out.data.is_empty(), "{id}");
        }
    }

    /// A key is checked by asking who it belongs to: "information of the
    /// current user including credits balance". Recraft refuses in plain text.
    /// @see <https://www.recraft.ai/docs/api-reference/endpoints.md> (2026-12-23) — "Get user information"
    /// @see <https://www.recraft.ai/docs/api-reference/error-handling.md> (2026-12-23) — "`401` | The `Authorization`
    ///   header is missing, or the token is invalid | `text/plain`: `request unauthorized`"
    #[tokio::test]
    async fn a_key_is_checked_by_asking_who_it_belongs_to() {
        use crate::providers::key_check::testing::{answer, image, plain, reads};
        use crate::providers::KeyVerdict::*;
        let user =
            |credits: i64| json!({ "credits": credits, "email": "test@example.com", "id": "c18a1988-45e7-4c00-82c4-4ad7d3dbce3a", "name": "Recraft Test" });
        reads(
            &[image::<RecraftProvider>()],
            "GET /users/me",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, user(1000)), Accepted, ""),
                (answer(200, user(0)), Accepted, "no credit"),
                // What a made-up key got on 2026-12-23.
                (plain(401, "request unauthorized\n"), Refused, "Recraft refused the key (HTTP 401): request unauthorized"),
            ],
        )
        .await;
    }
}
