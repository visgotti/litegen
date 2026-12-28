use crate::providers::auth::AuthSpec;
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{send, with_json, Answer, Call, Refusal, Refused};
use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::{BaseGenerationRequest, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig};
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};

/// OpenAI's refusal of a generation that its moderation blocked. Unless it says
/// that this was for the `input`, it may have blocked an image it had made:
/// "`output`: The block came from a generated image or downstream output
/// moderation stage". Its documents don't say that this isn't billed.
/// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-12-26)
fn withheld(answer: &Answer) -> Option<Refusal> {
    let error = &answer.json.as_ref()?["error"];
    let made = error["code"] == "moderation_blocked" && error["moderation_details"]["moderation_stage"] != "input";
    made.then(|| Refusal { why: answer.words(), refused: Refused::Taken })
}

/// OpenAI's free question about a key: the models it may use. A restricted
/// key can lack the permission to list them, which isn't a bad key.
/// @see <https://developers.openai.com/api/reference/resources/models/methods/list.md> (2026-12-23)
/// @see <https://developers.openai.com/api/docs/guides/error-codes.md> (2026-12-23) — "401 - Incorrect API key provided";
///   a made-up key got 401 `invalid_api_key` (2026-12-23)
/// @see <https://developers.openai.com/api/docs/guides/rbac.md> (2026-12-23) — Verbatim: "if requesting /v1/models, the
///   API key must have api.model.read assigned to it". Its users quote the refusal as "Missing scopes: …", as a 401
///   and as a 403 (<https://community.openai.com/t/1378804>, <https://community.openai.com/t/1426885>)
pub(crate) const KEY_QUESTION: Question =
    Question::get("OpenAI", "/models", |a| a.words().is_some_and(|w| w.contains("Missing scopes")).then(|| a.not_permitted("list models (api.model.read)")));

/// What litegen itself sends in an Images API body; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] =
    &["model", "prompt", "n", "size", "quality", "style", "response_format", "image", "image[]", "mask", "output_format", "background"];

/// OpenAI image generation provider (GPT Image family).
///
/// Text-to-image goes to `POST /v1/images/generations`; a request carrying a
/// reference image (and optional mask) goes to `POST /v1/images/edits`. Either
/// makes the image while the call is open. What a model takes is its row's to
/// say, and `model_mapping` changes only the name OpenAI reads.
///
/// @see <https://developers.openai.com/api/reference/resources/images/methods/generate> — Images API "create" reference
///   (the request body and response object this provider conforms to).
pub struct OpenAiProvider {
    api: VendorApi,
    /// Result downloads ([`super::fetch_result`]).
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

impl OpenAiProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("openai", "https://api.openai.com/v1", AuthSpec::bearer(), super::LONGEST_CALL),
            asset_client: super::download_client(),
            public_assets_only: true,
        }
    }

    /// The API root, `https://api.openai.com/v1` unless `api_base` says
    /// otherwise; every URL is built from it. A base set to the generations
    /// URL itself, as configs used to, names the same root.
    fn api_root(&self) -> &str {
        let base = self.api.base();
        base.strip_suffix("/images/generations").unwrap_or(base)
    }

    /// True for the GPT image family, which does not accept `response_format`
    /// and always returns base64.
    fn is_gpt_image(native: &str) -> bool {
        native.starts_with("gpt-image") || native == "chatgpt-image-latest"
    }

    /// The model's own name at OpenAI (`openai/gpt-image-2` → `gpt-image-2`).
    /// One the catalog doesn't carry, a row an operator added, goes as it is.
    fn native_model_id(model_id: &str) -> &str {
        model_id.strip_prefix("openai/").unwrap_or(model_id)
    }

    /// What either endpoint is asked. One image: litegen reads `data[0]` and
    /// bills one.
    ///
    /// `extra` adds the endpoint's own fields (output_compression, moderation,
    /// user, safety_identifier); it cannot replace one litegen sets:
    /// `extra.model` would run a dearer model than the one billed.
    /// @see <https://raw.githubusercontent.com/openai/openai-openapi/main/openapi.json> — `CreateImageRequest`, `CreateImageEditRequest` (2026-12-23)
    fn body(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras) -> Map<String, Value> {
        let native = Self::native_model_id(&model.id);
        let mut body: Map<String, Value> =
            crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        body.insert("n".into(), json!(1));
        for (field, value) in [
            ("model", Some(self.api.wire_model(&model.id, native))),
            ("prompt", Some(base.prompt.as_str())),
            // Always named, so the image is the one that was priced: left out,
            // the size is `auto`, which OpenAI picks.
            ("size", Some(extras.size.as_deref().unwrap_or("1024x1024"))),
            ("quality", extras.quality.as_deref()),
            ("style", extras.style.as_deref()),
            // PixelGenie L9: the canonical container and background.
            ("output_format", extras.output_format.as_deref()),
            ("background", extras.background.as_deref()),
            // "Legacy response format parameter for retired image models.
            // Unsupported for GPT image models, which always return
            // base64-encoded images."
            // @see <https://developers.openai.com/api/reference/resources/images/methods/generate> `response_format` (2026-11-09)
            ("response_format", (!Self::is_gpt_image(native)).then_some("b64_json")),
        ] {
            if let Some(value) = value {
                body.insert(field.into(), json!(value));
            }
        }
        body
    }

    /// The images of an edit, and its mask, as multipart parts; none for text
    /// alone.
    ///
    /// The catalog maps `init` and `reference` → `image`, and `mask` → `mask`.
    /// "You can use one or more images as a reference" — several go as repeated
    /// `image[]` parts, the edited one (`init`) first, since "If you provide
    /// multiple input images, the mask will be applied to the first image"; one
    /// goes as `image`.
    /// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-11-03)
    fn image_parts(materialized: &MaterializedRequest) -> Result<Vec<(&'static str, Part)>, ProviderError> {
        let named = |name: &'static str| {
            materialized.refs.iter().filter(move |r| matches!(&r.form, MaterializedRefForm::MultipartField { field_name, .. } if field_name == name))
        };
        let mut images: Vec<_> = named("image").collect();
        images.sort_by_key(|r| r.role != "init");
        let field = match images.len() {
            0 => return Ok(Vec::new()),
            1 => "image",
            _ => "image[]",
        };
        let images = images.into_iter().map(|r| r.form.to_part("image").map(|part| (field, part)));
        images.chain(named("mask").map(|r| r.form.to_part("mask").map(|part| ("mask", part)))).collect()
    }
}

impl Default for OpenAiProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for OpenAiProvider {
    fn name(&self) -> &str {
        "openai"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// `POST {api_base}/images/generations`, or `/images/edits` when the
    /// request brings an image: the generations endpoint has no image input at
    /// all.
    ///
    /// @see <https://developers.openai.com/api/reference/resources/images/methods/generate> — Images: create.
    ///   Proves the request fields used here and the `data[].b64_json` / `data[].revised_prompt` response fields.
    /// @see <https://developers.openai.com/api/reference> — `POST /v1/images/edits`, `CreateImageEditRequest`
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let body = self.body(model, base, extras);
        let images = Self::image_parts(materialized)?;
        let post = |path: &str| self.api.request_to(Method::POST, &format!("{}/images/{path}", self.api_root()));
        let request = if images.is_empty() {
            with_json(post("generations")?, Value::Object(body))
        } else {
            let mut form = Form::new();
            for (field, value) in body {
                form = form.text(field, value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string()));
            }
            for (field, part) in images {
                form = form.part(field, part);
            }
            post("edits")?.multipart(form)
        };
        let answer = send(request, "OpenAI", Call::Billed).await?.json_unless(withheld)?;
        let bytes = super::image_at(&answer, "/data/0", &self.asset_client, self.public_assets_only, "OpenAI").await?;
        let mut metadata = HashMap::new();
        if let Some(revised) = answer["data"][0]["revised_prompt"].as_str() {
            metadata.insert("revised_prompt".to_string(), json!(revised));
        }
        Ok(super::output(bytes, "image/png", metadata))
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key_at(self.api_root(), &KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// OpenAI says at which stage its moderation blocked a request. One blocked
    /// for its `input` is a refusal like any other. "`output`: The block came
    /// from a generated image or downstream output moderation stage", and
    /// "`unknown`: A rare fallback when provenance is hard to determine": nobody
    /// says that it made nothing, or that this isn't billed.
    /// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-12-26)
    #[tokio::test]
    async fn an_image_its_moderation_blocked_was_made() {
        use crate::providers::Made;
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let blocked = |details: Value| json!({ "error": { "type": "image_generation_user_error", "code": "moderation_blocked", "message": "Your request was rejected by the safety system", "moderation_details": details } });
        for (body, made) in [
            (blocked(json!({ "moderation_stage": "input", "categories": ["violence"] })), Made::Nothing),
            (blocked(json!({ "moderation_stage": "output", "categories": ["violence"] })), Made::Maybe),
            (blocked(json!({ "moderation_stage": "unknown" })), Made::Maybe),
            (blocked(Value::Null), Made::Maybe),
            (json!({ "error": { "code": "invalid_value", "message": "size: rejected" } }), Made::Nothing),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(&body)).mount(&server).await;
            let (provider, taken) = (make_provider_with_base(&server.uri()), std::sync::Arc::new(AtomicBool::new(false)));
            let (model, base, extras, no_images) =
                (ref_schema("openai/gpt-image-2"), make_base("x", "openai/gpt-image-2"), make_extras(None, None, None), empty_materialized());
            let e = crate::providers::noting_taken_work(taken.clone(), provider.generate(&model, &base, &extras, &no_images)).await.expect_err("no image");
            assert!(
                matches!(&e, ProviderError::RequestFailed { status_code: Some(400), retryable: false, message, .. } if message.contains("rejected")),
                "{body}: {e:?}"
            );
            assert_eq!(e.made(taken.load(SeqCst)), made, "{body}: {e:?}");
        }
    }

    #[cfg(test)]
    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    #[cfg(test)]
    fn empty_materialized() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest { refs: vec![] }
    }

    /// A provider against a mock OpenAI; result URLs are on loopback, so the
    /// public-address check is off (`a_result_url_is_fetched_only_from_a_public_address`).
    fn make_provider_with_base(base_url: &str) -> OpenAiProvider {
        let mut p = OpenAiProvider::new();
        p.configure(ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: "test-key".to_string(),
            api_keys: vec![],
            api_base: Some(base_url.to_string()),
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
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn make_extras(size: Option<&str>, quality: Option<&str>, style: Option<&str>) -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: size.map(|s| s.to_string()),
            resolution: None,
            aspect_ratio: None,
            quality: quality.map(|s| s.to_string()),
            style: style.map(|s| s.to_string()),
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "b64_json".to_string(),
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

    #[tokio::test]
    async fn text_is_made_into_an_image_with_the_fields_asked() {
        let server = MockServer::start().await;
        let fake_b64 = B64.encode(b"fake-png-bytes");

        // Mock the POST /v1/images/generations endpoint
        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1234567890,
                "data": [{
                    "b64_json": fake_b64,
                    "revised_prompt": "A beautiful landscape revised"
                }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let schema = ref_schema("openai/gpt-image-2");
        let base = make_base("a beautiful landscape", "openai/gpt-image-2");
        let mut extras = make_extras(Some("1024x1024"), Some("high"), None);
        extras.output_format = Some("webp".into());
        extras.background = Some("transparent".into());
        let materialized = empty_materialized();

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        let output = result.unwrap();

        assert_eq!(output.data, b"fake-png-bytes");
        assert_eq!(output.metadata.get("revised_prompt").and_then(|v| v.as_str()), Some("A beautiful landscape revised"));

        // Verify the request body contained the right fields
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["model"], "gpt-image-2");
        assert_eq!(body["prompt"], "a beautiful landscape");
        // PixelGenie L9: the canonical container and background.
        assert_eq!((&body["output_format"], &body["background"]), (&json!("webp"), &json!("transparent")));
        assert_eq!(body["size"], "1024x1024");
        assert_eq!(body["quality"], "high");
        assert_eq!(body["n"], 1);
        assert!(body.get("style").is_none(), "none asked, none sent");
    }

    // ─── Key-pool wiring (configure → api_key) ──────────────────────────
    // These characterize the already-shipped multi-key path end to end within
    // a real provider: configure() must build the pool, is_configured() must
    // honor a pool-only setup, and api_key() must draw from the pool.

    fn cfg_with_keys(keys: Vec<crate::types::ApiKeyEntry>) -> ProviderInstanceConfig {
        ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: String::new(),
            api_keys: keys,
            api_base: None,
            model_mapping: Default::default(),
            extra_headers: Default::default(),
            options: None,
        }
    }

    fn key(k: &str, weight: u32) -> crate::types::ApiKeyEntry {
        crate::types::ApiKeyEntry { key: k.to_string(), weight, label: None }
    }

    #[test]
    fn configure_with_pool_cycles_keys() {
        let mut p = OpenAiProvider::new();
        // No single api_key — only a pool.
        p.configure(cfg_with_keys(vec![key("sk-a", 1), key("sk-b", 1)]));
        assert!(p.is_configured(), "a key pool alone makes the provider configured");

        let k1 = p.api.creds().unwrap().api_key.unwrap();
        let k2 = p.api.creds().unwrap().api_key.unwrap();
        let k3 = p.api.creds().unwrap().api_key.unwrap();
        assert_ne!(k1, k2, "consecutive picks differ");
        assert_eq!(k1, k3, "round-robin wraps back to the first key");
    }

    #[test]
    fn configure_with_weighted_pool_respects_weights() {
        let mut p = OpenAiProvider::new();
        p.configure(cfg_with_keys(vec![key("sk-a", 3), key("sk-b", 1)]));

        let mut a = 0;
        let mut b = 0;
        for _ in 0..8 {
            match p.api.creds().unwrap().api_key.unwrap().as_str() {
                "sk-a" => a += 1,
                "sk-b" => b += 1,
                other => panic!("unexpected key {other}"),
            }
        }
        assert_eq!(a, 6, "weight 3 of 4 over 8 calls");
        assert_eq!(b, 2, "weight 1 of 4 over 8 calls");
    }

    #[test]
    fn configure_without_key_or_pool_is_not_configured() {
        let mut p = OpenAiProvider::new();
        p.configure(cfg_with_keys(vec![]));
        assert!(!p.is_configured(), "no api_key and no pool → not configured");
    }

    // ── Post-DALL·E model line ────────────────────────────────────────────
    // OpenAI shut `dall-e-2` and `dall-e-3` down on 2026-05-12, naming
    // "gpt-image-2, gpt-image-1, or gpt-image-1-mini" as the replacements.
    // @see <https://developers.openai.com/api/docs/deprecations>

    fn registry() -> crate::capabilities::CapabilityRegistry {
        crate::capabilities::CapabilityRegistry::shipped()
    }

    #[test]
    fn catalog_ships_no_retired_dalle_models() {
        let r = registry();
        for dead in ["openai/dall-e-2", "openai/dall-e-3"] {
            assert!(r.get(dead).is_none(), "{dead} was shut down on 2026-05-12 and must not be advertised");
        }
    }

    /// A row an operator added is asked by its own name and what its row
    /// offers, whatever the size; it isn't a GPT image model, so it is told to
    /// answer inline. It was refused every size but three.
    #[tokio::test]
    async fn a_model_the_catalog_does_not_carry_is_asked_by_its_own_name() {
        let server = MockServer::start().await;
        answered(&server, "/v1/images/generations").await;
        let id = "openai/some-future-model";
        let added = ModelSchema { id: id.into(), ..ref_schema("openai/gpt-image-2") };
        let p = make_provider_with_base(&format!("{}/v1", server.uri()));
        p.generate(&added, &make_base("x", id), &make_extras(Some("512x512"), None, Some("vivid")), &empty_materialized()).await.expect("generate");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body, json!({ "model": "some-future-model", "prompt": "x", "n": 1, "size": "512x512", "style": "vivid", "response_format": "b64_json" }));
    }

    /// Every row's `size` is what the guide lets a GPT Image 2, 2.5 or 2.6
    /// make: edges at most 3840 and multiples of 16, long to short at most 3:1,
    /// and 655,360 to 8,294,400 pixels. The validator refuses the rest before
    /// anything is quoted (L13: never snapped to a size nobody asked for).
    /// @see <https://developers.openai.com/api/docs/guides/image-generation> ("GPT Image 2 settings", "Size and quality options", 2026-12-23)
    #[test]
    fn every_row_offers_the_sizes_openai_documents() {
        let r = registry();
        let mut rows = 0;
        for row in r.for_provider("openai").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            let Some(crate::capabilities::ParamSpec::Size(size)) = row.params.get("size") else { panic!("{}: no size", row.id) };
            for (w, h) in [(1024, 1024), (1536, 1024), (1024, 1536), (2048, 2048), (2048, 1152), (3840, 2160), (2160, 3840)] {
                assert_eq!(size.makes(w, h), Ok(()), "{}: {w}x{h} is a listed size", row.id);
            }
            for (w, h) in [(512, 512), (3840, 3840), (3840, 1024), (1000, 1000)] {
                assert!(size.makes(w, h).is_err(), "{}: {w}x{h} breaks OpenAI's limits", row.id);
            }
            rows += 1;
        }
        assert_eq!(rows, 5);
    }

    #[tokio::test]
    async fn sends_gpt_image_2_model_id() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1, "data": [{ "b64_json": B64.encode(b"png") }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let schema = ref_schema("openai/gpt-image-2");
        let base = make_base("a tide pool at dawn", "openai/gpt-image-2");
        let extras = make_extras(Some("1024x1024"), None, None);
        provider.generate(&schema, &base, &extras, &empty_materialized()).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["model"], "gpt-image-2");
    }

    /// "This parameter isn't supported for the GPT image models, which always
    /// return base64-encoded images." — `CreateImageRequest.response_format`
    #[tokio::test]
    async fn omits_response_format_for_gpt_image_models() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1, "data": [{ "b64_json": B64.encode(b"png") }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let schema = ref_schema("openai/gpt-image-2");
        let base = make_base("a tide pool at dawn", "openai/gpt-image-2");
        let extras = make_extras(Some("1024x1024"), None, None);
        provider.generate(&schema, &base, &extras, &empty_materialized()).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert!(body.get("response_format").is_none(), "response_format must not be sent to GPT image models, got {body}");
    }

    /// GPT image models always return base64, with no `url` variant — so the
    /// adapter must decode `data[0].b64_json` even though the caller did not
    /// ask for `b64_json`.
    #[tokio::test]
    async fn decodes_b64_json_for_gpt_image_even_when_caller_asked_for_url() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/images/generations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1, "data": [{ "b64_json": B64.encode(b"gpt-image-bytes") }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let schema = ref_schema("openai/gpt-image-2");
        let base = make_base("a tide pool at dawn", "openai/gpt-image-2");
        let mut extras = make_extras(Some("1024x1024"), None, None);
        extras.response_format = "url".to_string();

        let out = provider.generate(&schema, &base, &extras, &empty_materialized()).await.expect("generate");
        assert_eq!(out.data, b"gpt-image-bytes");
    }

    #[test]
    fn catalog_quality_values_match_the_gpt_image_enum() {
        let r = registry();
        for id in ["openai/gpt-image-2"] {
            let schema = r.get(id).unwrap_or_else(|| panic!("{id} missing from catalog"));
            let values = match schema.params.get("quality") {
                Some(crate::capabilities::schema::ParamSpec::String(s)) => s.enum_values.clone(),
                None => continue,
                other => panic!("{id} quality param is {other:?}"),
            };
            for v in values {
                assert!(["auto", "low", "medium", "high"].contains(&v.as_str()), "{id} allows quality {v:?}; `standard`/`hd` are dall-e-3-only");
            }
        }
    }

    /// A reference image means an edit, which is a different endpoint
    /// (`POST /v1/images/edits`, multipart). Previously the ref was dropped and
    /// the request silently ran as text-to-image.
    #[tokio::test]
    async fn reference_image_routes_to_the_edits_endpoint() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/images/edits"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1, "data": [{ "b64_json": B64.encode(b"edited") }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let schema = ref_schema("openai/gpt-image-2");
        let base = make_base("put a hat on the cat", "openai/gpt-image-2");
        let extras = make_extras(Some("1024x1024"), None, None);
        let materialized = crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".to_string(),
                form: crate::proxy::materializer::MaterializedRefForm::MultipartField {
                    field_name: "image".to_string(),
                    bytes: bytes::Bytes::from_static(b"source-png"),
                    content_type: "image/png".to_string(),
                },
                time_s: None,
            }],
        };

        let out = provider.generate(&schema, &base, &extras, &materialized).await.expect("generate");
        assert_eq!(out.data, b"edited");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1, "exactly one call, to /images/edits");
        let body = String::from_utf8_lossy(&received[0].body);
        assert!(body.contains("name=\"image\""), "missing image part: {body}");
        assert!(body.contains("name=\"prompt\""), "missing prompt part");
        assert!(body.contains("put a hat on the cat"));
    }

    /// "You can use one or more images as a reference to generate a new
    /// image" — `image` takes "an array of images" (maxItems 16), sent as
    /// repeated `image[]` parts — and "If you provide multiple input images,
    /// the mask will be applied to the first image": several images go as
    /// `image[]`, the edited one (`init`) first whatever order they came in;
    /// one image still goes as `image`.
    /// @see <https://developers.openai.com/api/docs/guides/image-generation.md> (2026-11-03)
    #[tokio::test]
    async fn several_images_go_as_an_image_array_with_the_edited_one_first() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/images/edits"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "created": 1, "data": [{ "b64_json": B64.encode(b"edited") }]
            })))
            .mount(&server)
            .await;
        let provider = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let id = "openai/gpt-image-2.5-sunburst";
        let part = |role: &str, field: &str, bytes: &'static [u8]| crate::proxy::materializer::MaterializedRef {
            role: role.to_string(),
            form: crate::proxy::materializer::MaterializedRefForm::MultipartField {
                field_name: field.to_string(),
                bytes: bytes::Bytes::from_static(bytes),
                content_type: "image/png".to_string(),
            },
            time_s: None,
        };
        let refs = |parts| crate::proxy::materializer::MaterializedRequest { refs: parts };
        let extras = make_extras(Some("1024x1024"), None, None);
        provider
            .generate(
                &ref_schema(id),
                &make_base("a gift basket", id),
                &extras,
                &refs(vec![
                    part("reference", "image", b"REF-A"),
                    part("init", "image", b"INIT-B"),
                    part("mask", "mask", b"MASK"),
                    part("reference", "image", b"REF-C"),
                ]),
            )
            .await
            .expect("generate");
        provider.generate(&ref_schema(id), &make_base("a hat", id), &extras, &refs(vec![part("init", "image", b"ONLY")])).await.expect("generate");
        let received = server.received_requests().await.unwrap();
        let many = String::from_utf8_lossy(&received[0].body).to_string();
        assert_eq!(many.matches("name=\"image[]\"").count(), 3, "{many}");
        assert!(!many.contains("name=\"image\""), "no bare image part beside the array: {many}");
        let (b, a, c) = (many.find("INIT-B").unwrap(), many.find("REF-A").unwrap(), many.find("REF-C").unwrap());
        assert!(b < a && a < c, "the edited image goes first, the rest in order: {many}");
        assert_eq!(many.matches("name=\"mask\"").count(), 1, "{many}");
        let one = String::from_utf8_lossy(&received[1].body).to_string();
        assert!(one.contains("name=\"image\"") && !one.contains("image[]"), "{one}");
    }

    // ─── OpenAI audit, 2026-10-30: W7–W9, W12–W14 ───────────────────────────

    fn edit_refs() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".to_string(),
                form: crate::proxy::materializer::MaterializedRefForm::MultipartField {
                    field_name: "image".to_string(),
                    bytes: bytes::Bytes::from_static(b"source-png"),
                    content_type: "image/png".to_string(),
                },
                time_s: None,
            }],
        }
    }

    async fn answered(server: &MockServer, at: &str) {
        Mock::given(method("POST"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": B64.encode(b"img") }] })))
            .mount(server)
            .await;
    }

    /// W8, W9: one image is asked for (litegen reads `data[0]` and bills
    /// one), and `extra` cannot replace what litegen sends — `extra.model`
    /// would run a dearer model than the one billed.
    #[tokio::test]
    async fn one_image_is_asked_for_and_extra_cannot_replace_what_litegen_sends() {
        let server = MockServer::start().await;
        answered(&server, "/v1/images/generations").await;
        let p = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        let schema = ref_schema("openai/gpt-image-2");
        let mut base = make_base("a lighthouse", "openai/gpt-image-2");
        base.n = 4;
        let mut extras = make_extras(Some("1024x1024"), Some("low"), None);
        extras.extra = Some(json!({ "model": "gpt-image-2.5-sunburst", "prompt": "other", "n": 8, "size": "1536x1024", "quality": "high", "user": "u1" }));
        p.generate(&schema, &base, &extras, &empty_materialized()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(
            (body["model"].as_str(), body["prompt"].as_str(), body["n"].as_u64(), body["size"].as_str(), body["quality"].as_str(), body["user"].as_str()),
            (Some("gpt-image-2"), Some("a lighthouse"), Some(1), Some("1024x1024"), Some("low"), Some("u1")),
            "{body}"
        );

        // The multipart edit path: one part each, `moderation` too, which the
        // edits endpoint takes since 2026-12 ("Controls content filtering for
        // GPT Image edits").
        // @see <https://raw.githubusercontent.com/openai/openai-openapi/main/openapi.json> (CreateImageEditRequest.moderation, 2026-12-23)
        let server = MockServer::start().await;
        answered(&server, "/v1/images/edits").await;
        let p = make_provider_with_base(&format!("{}/v1/images/generations", server.uri()));
        extras.extra = Some(json!({ "model": "gpt-image-2.5-sunburst", "n": 8, "moderation": "low", "user": "u1" }));
        p.generate(&schema, &base, &extras, &edit_refs()).await.unwrap();
        let form = String::from_utf8_lossy(&server.received_requests().await.unwrap()[0].body).to_string();
        for part in ["model", "n", "moderation", "user"] {
            assert_eq!(form.matches(&format!("name=\"{part}\"")).count(), 1, "{part}: {form}");
        }
        assert!(form.contains("name=\"moderation\"\r\n\r\nlow\r\n"), "{form}");
        assert!(form.contains("gpt-image-2\r\n") && !form.contains("gpt-image-2.5-sunburst"), "{form}");
    }

    /// A mapping changes the name OpenAI reads and nothing else
    /// (docs/provider-config.md, whose example maps gpt-image-2 to a
    /// deployment's name). The mapped name also decided what the model was, so
    /// the deployment was sent `response_format`, which GPT image models
    /// refuse, and could make only three sizes.
    #[tokio::test]
    async fn a_mapped_model_is_still_asked_as_its_own_row() {
        let server = MockServer::start().await;
        answered(&server, "/v1/images/generations").await;
        answered(&server, "/v1/images/edits").await;
        let mut p = OpenAiProvider::new();
        p.configure(ProviderInstanceConfig {
            api_key: "test-key".into(),
            api_base: Some(format!("{}/v1", server.uri())),
            model_mapping: [("openai/gpt-image-2".to_string(), "my-gpt-image-deployment".to_string())].into_iter().collect(),
            ..Default::default()
        });
        let schema = ref_schema("openai/gpt-image-2");
        let mut extras = make_extras(Some("2048x2048"), None, None);
        extras.response_format = "url".into();
        for refs in [empty_materialized(), edit_refs()] {
            p.generate(&schema, &make_base("x", "openai/gpt-image-2"), &extras, &refs).await.expect("a size the row offers");
        }
        let sent = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
        assert_eq!((&body["model"], &body["size"]), (&json!("my-gpt-image-deployment"), &json!("2048x2048")), "{body}");
        assert!(body.get("response_format").is_none(), "{body}");
        let form = String::from_utf8_lossy(&sent[1].body).to_string();
        assert!(form.contains("my-gpt-image-deployment\r\n") && form.contains("2048x2048\r\n"), "{form}");
    }

    /// W13: `api_base` names the API root (`https://api.openai.com/v1`), from
    /// which generations, edits and the key check's `/models` are built;
    /// a base set to the generations URL itself still works.
    #[tokio::test]
    async fn every_url_is_built_from_the_configured_root() {
        for base in ["/v1", "/v1/images/generations"] {
            let server = MockServer::start().await;
            answered(&server, "/v1/images/generations").await;
            answered(&server, "/v1/images/edits").await;
            Mock::given(method("GET"))
                .and(path("/v1/models"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })))
                .expect(1)
                .mount(&server)
                .await;
            let p = make_provider_with_base(&format!("{}{base}", server.uri()));
            let schema = ref_schema("openai/gpt-image-2");
            let extras = make_extras(Some("1024x1024"), None, None);
            p.generate(&schema, &make_base("x", "openai/gpt-image-2"), &extras, &empty_materialized()).await.unwrap();
            p.generate(&schema, &make_base("x", "openai/gpt-image-2"), &extras, &edit_refs()).await.unwrap();
            assert_eq!(p.check_key().await.verdict, crate::providers::KeyVerdict::Accepted, "{base}");
        }
    }

    /// W7: a call that timed out may still have run, and been billed: it is
    /// never sent again.
    #[tokio::test]
    async fn a_timed_out_call_is_never_sent_again() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })).set_delay(std::time::Duration::from_secs(5)))
            .mount(&server)
            .await;
        let mut p = make_provider_with_base(&format!("{}/v1", server.uri()));
        p.api.client = Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let err = p
            .generate(
                &ref_schema("openai/gpt-image-2"),
                &make_base("x", "openai/gpt-image-2"),
                &make_extras(Some("1024x1024"), None, None),
                &empty_materialized(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Lost { .. }), "{err:?}");
    }

    /// W14: a result URL is fetched only from a public address. OpenAI answers
    /// inline; a server that speaks its API, behind `api_base`, may not.
    #[tokio::test]
    async fn a_result_url_is_fetched_only_from_a_public_address() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "url": "http://169.254.169.254/latest/meta-data" }] })))
            .mount(&server)
            .await;
        let mut p = make_provider_with_base(&format!("{}/v1", server.uri()));
        p.public_assets_only = true;
        let mut extras = make_extras(Some("1024x1024"), None, None);
        extras.response_format = "url".into();
        let err = p.generate(&ref_schema("openai/gpt-image-2"), &make_base("x", "openai/gpt-image-2"), &extras, &empty_materialized()).await.unwrap_err();
        assert!(matches!(&err, ProviderError::Lost { message, .. } if message.contains("refused")), "{err:?}");
    }

    /// A 429 turned the call away and is retried, after the `Retry-After`
    /// OpenAI asked for when it sent one (docs/gateway-settings.md).
    #[tokio::test]
    async fn a_429_is_retryable() {
        let body = json!({ "error": { "message": "Rate limit reached for requests", "type": "requests", "param": null, "code": "rate_limit_exceeded" } });
        for (answer, wait_ms) in [
            (ResponseTemplate::new(429).insert_header("retry-after", "2").set_body_json(body.clone()), Some(2000)),
            (ResponseTemplate::new(429).set_body_json(body.clone()), None),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let err = make_provider_with_base(&format!("{}/v1", server.uri()))
                .generate(
                    &ref_schema("openai/gpt-image-2"),
                    &make_base("x", "openai/gpt-image-2"),
                    &make_extras(Some("1024x1024"), None, None),
                    &empty_materialized(),
                )
                .await
                .unwrap_err();
            match wait_ms {
                Some(ms) => {
                    assert!(matches!(&err, ProviderError::RateLimited { retry_after_ms, provider_error: Some(_), .. } if *retry_after_ms == ms), "{err:?}")
                }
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
        let err = make_provider_with_base(&format!("{}/v1", server.uri()))
            .generate(
                &ref_schema("openai/gpt-image-2"),
                &make_base("x", "openai/gpt-image-2"),
                &make_extras(Some("1024x1024"), None, None),
                &empty_materialized(),
            )
            .await
            .unwrap_err();
        assert!(matches!(&err, ProviderError::RequestFailed { retryable: true, status_code: Some(503), .. }), "{err:?}");
    }

    /// A key is checked by listing the models it may use. A restricted key can
    /// lack `api.model.read`, which isn't a bad key: "if requesting /v1/models,
    /// the API key must have api.model.read assigned to it".
    /// @see <https://developers.openai.com/api/reference/resources/models/methods/list.md> (2026-12-23)
    /// @see <https://developers.openai.com/api/docs/guides/rbac.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_listing_models() {
        use crate::providers::key_check::testing::{answer, image, reads};
        use crate::providers::KeyVerdict::*;
        let incorrect = "Incorrect API key provided: sk-proj-*******************************************0000. You can find your API key at https://platform.openai.com/account/api-keys.";
        let scoped = "You have insufficient permissions for this operation. Missing scopes: api.model.read. Check that you have the correct role in your organization (Reader, Writer, Owner) and project (Member, Owner), and if you're using a restricted API key, that it has the necessary scopes.";
        reads(
            &[image::<OpenAiProvider>()],
            "GET /models",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "object": "list", "data": [{ "id": "gpt-image-2", "object": "model" }] })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (
                    answer(401, json!({ "error": { "message": incorrect, "type": "invalid_request_error", "param": null, "code": "invalid_api_key" } })),
                    Refused,
                    "Incorrect API key provided",
                ),
                (
                    answer(403, json!({ "error": { "message": scoped, "type": "invalid_request_error", "param": null, "code": null } })),
                    Accepted,
                    "api.model.read",
                ),
                (
                    answer(401, json!({ "error": { "message": scoped, "type": "invalid_request_error", "param": null, "code": null } })),
                    Accepted,
                    "api.model.read",
                ),
                (
                    answer(403, json!({ "error": { "message": "Country, region, or territory not supported" } })),
                    Refused,
                    "Country, region, or territory not supported",
                ),
            ],
        )
        .await;
    }
}
