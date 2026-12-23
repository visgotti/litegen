use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::key_check::{KeyCheck, Question};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, GenerationOutput, ImageExtras, ImageProvider, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::{base64_data_uri, sniff_image_mime, strip_data_prefix, MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::types::*;

/// xAI's API, by the name its docs and SDK use since 2026-12-18
/// ("`https://api.x.ai/v1` keeps working").
/// @see <https://raw.githubusercontent.com/xai-org/xai-sdk-ts/main/CHANGELOG.md> (0.2.17, 2026-12-23)
pub(crate) const XAI_API_BASE: &str = "https://api.grok.com/v1";

/// `GET /v1/api-key` describes the key it is sent with, for nothing. A wrong
/// key is a 400, "The request is invalid or an invalid API key is provided.",
/// and a request with no field to get wrong has only the key to blame. A key
/// xAI knows can still be one it serves nothing to.
/// @see <https://docs.grok.com/openapi.json> (GET /v1/api-key, ApiKey, 2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("xAI", "/api-key", |answer| {
    let is = |flag: &str| answer.body[flag] == true;
    match answer.status {
        200 if is("api_key_disabled") => Some(KeyCheck::refused("xAI knows the key, but it is disabled")),
        200 if is("api_key_blocked") => Some(KeyCheck::refused("xAI knows the key, but it is blocked")),
        200 if is("team_blocked") => Some(KeyCheck::refused("xAI knows the key, but its team is blocked")),
        400 => Some(answer.refused()),
        _ => None,
    }
});

/// The body fields litegen sets, or keeps for itself: how many images a call
/// makes (it bills one), when it answers and where the image goes.
const OWNED_FIELDS: &[&str] = &[
    "model", "prompt", "image", "images", "n", "aspect_ratio", "resolution", "quality", "response_format", "deferred", "output",
    "storage_options",
];

/// xAI's name for a catalog id: what follows `xai/`.
pub(crate) fn vendor_model(id: &str) -> &str {
    id.strip_prefix("xai/").unwrap_or(id)
}

/// An image as xAI takes one: `{url}`, a public URL or a data URL. "The file
/// must be an image (JPEG, PNG, or WebP)", and "The API rejects image data URLs
/// that are not typed as one of those formats", so the bytes say which it is,
/// and any other kind is refused here, before xAI is called.
/// @see <https://docs.grok.com/openapi.json> (ImageUrl, 2026-12-23)
/// @see <https://docs.grok.com/developers/sdk/typescript/images-and-video.md> (2026-12-23)
pub(crate) fn image_input(model: &str, image: &MaterializedRef) -> Result<Value, ProviderError> {
    let url = match &image.form {
        MaterializedRefForm::Url(url) => url.clone(),
        MaterializedRefForm::Base64(data) => base64_data_uri(strip_data_prefix(data), None),
        MaterializedRefForm::MultipartField { bytes, .. } => base64_data_uri(&B64.encode(bytes), None),
    };
    if let Some((kind, _)) = url.strip_prefix("data:").and_then(|data| data.split_once(';')) {
        if !["image/jpeg", "image/png", "image/webp"].contains(&kind) {
            let what = if kind.starts_with("image/") { kind } else { "none of them" };
            let an = if image.role == "init" { "an" } else { "a" };
            return Err(ProviderError::InvalidRequest(format!(
                "{model}: xAI reads JPEG, PNG and WebP images; {an} {} image is {what}",
                image.role
            )));
        }
    }
    Ok(json!({ "url": url }))
}

/// A size tier by xAI's name for it (`ImageResolution`).
/// @see <https://docs.grok.com/openapi.json> (2026-12-23)
fn vendor_tier(tier: &str) -> Option<&'static str> {
    match tier {
        "1K" => Some("1k"),
        "1.5K" => Some("1.5k"),
        "2K" => Some("2k"),
        _ => None,
    }
}

/// xAI (Grok Imagine) direct image provider.
///
/// One call makes the image: `POST /v1/images/generations` from text, `POST
/// /v1/images/edits` from images, JSON both ways, authenticated with a bearer
/// key. The bytes come back in the answer (`b64_json`): xAI's links are
/// temporary. Its guide also has a deferred mode (`deferred: true`, then
/// polling `GET /v1/images/{request_id}`), which by its own SDK "isn't live
/// yet".
///
/// @see <https://docs.grok.com/developers/model-capabilities/images/generation.md> (2026-12-23)
/// @see <https://raw.githubusercontent.com/xai-org/xai-sdk-ts/main/src/types.ts> (2026-12-23)
/// @see <https://docs.grok.com/developers/model-capabilities/images/editing.md> (2026-12-23)
/// @see <https://docs.grok.com/openapi.json> (GenerateImageRequest, EditImageRequest, 2026-12-23)
pub struct XaiImageProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

impl XaiImageProvider {
    /// The client for xAI's API, carrying the operator's `extra_headers`. The
    /// image is made while the call is open.
    fn api_client(extra_headers: &HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(300), extra_headers)
    }

    pub fn new() -> Self {
        Self { config: None, key_pool: None, auth: AuthSpec::bearer(), client: Self::api_client(&Default::default()) }
    }

    fn api_base(&self) -> &str {
        self.config.as_ref().and_then(|c| c.api_base.as_deref()).unwrap_or(XAI_API_BASE)
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self.config.as_ref().map(|c| c.credentials.clone()).ok_or_else(|| ProviderError::NotConfigured("xai".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    /// The image in xAI's answer, typed by its own bytes, with what xAI charged
    /// for it (`usage`) beside it. An answer without one was made, and charged
    /// ("we will still charge for the generation of the request"), so its
    /// failure is final.
    /// @see <https://docs.grok.com/developers/pricing.md> (2026-12-23)
    fn image_of(model: &str, answer: &Value) -> Result<GenerationOutput, ProviderError> {
        let failed = |message: String| ProviderError::RequestFailed { message, status_code: None, provider_error: None, retryable: false };
        let made = &answer["data"][0];
        let encoded = made["b64_json"].as_str().map(strip_data_prefix).unwrap_or_default();
        if encoded.is_empty() {
            // The flag is the SDK's; the REST schema has none.
            return Err(failed(if made["respect_moderation"] == false {
                "xAI's moderation withheld the image it made".to_string()
            } else {
                "xAI answered with no image; its moderation may have withheld it".to_string()
            }));
        }
        let data = B64.decode(encoded).map_err(|e| failed(format!("xAI's image could not be decoded: {e}")))?;
        let content_type = sniff_image_mime(&data).or(made["mime_type"].as_str()).unwrap_or("image/jpeg").to_string();
        let metadata = HashMap::from([("model".to_string(), json!(model)), ("xai_usage".to_string(), answer["usage"].clone())]);
        Ok(GenerationOutput { data, content_type, metadata, more: Vec::new() })
    }
}

impl Default for XaiImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for XaiImageProvider {
    fn name(&self) -> &str {
        "xai"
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

    /// What xAI's image endpoints can't make, refused before anything is
    /// quoted, reserved or sent; `generate` asks it first: a tier xAI doesn't
    /// have, and a ratio for the edit of one image ("For single image editing,
    /// do not set this. It will always auto-detect from the input image.").
    /// @see <https://docs.grok.com/openapi.json> (EditImageRequest.aspect_ratio, 2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if let Some(tier) = extras.resolution.as_deref().filter(|tier| vendor_tier(tier).is_none()) {
            return Err(ProviderError::InvalidRequest(format!("{}: xAI makes no {tier} image", model.id)));
        }
        if extras.aspect_ratio.is_some() && roles.len() == 1 {
            return Err(ProviderError::InvalidRequest(format!(
                "{} keeps a single image's framing: an aspect_ratio needs at least 2 images",
                model.id
            )));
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
        let creds = self.creds()?;
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;
        // In the request's order, which the prompt counts them by (<IMAGE_0>…).
        let mut images = materialized.refs.iter().map(|r| image_input(&model.id, r)).collect::<Result<Vec<_>, _>>()?;

        let mut body = json!({
            "model": crate::providers::wire_model(self.config.as_ref(), &model.id, vendor_model(&model.id)),
            "prompt": base.prompt,
            "response_format": "b64_json",
        });
        // The tier and the quality are always named, the row's defaults when
        // the caller names none: the image is the one that was priced, not the
        // one xAI's `auto` would pick. Image 1.0 has no quality.
        if let Some(tier) = extras.resolution.as_deref().or(model.string_default("resolution")).and_then(vendor_tier) {
            body["resolution"] = json!(tier);
        }
        if let Some(quality) = extras.quality.as_deref().or(model.string_default("quality")) {
            body["quality"] = json!(quality);
        }
        if let Some(ratio) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = json!(ratio);
        }
        let endpoint = if images.is_empty() { "generations" } else { "edits" };
        match images.len() {
            0 => {}
            1 => body["image"] = images.remove(0),
            _ => body["images"] = Value::Array(images),
        }
        // `extra` adds xAI's own fields; it cannot replace one litegen sets
        // (rule 11).
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let url = format!("{}/images/{endpoint}", self.api_base());
        let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.post(&url).json(&body))?;
        let resp = crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("xAI image request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            retryable: crate::providers::may_resend_after(&e, true),
        })?;
        Self::image_of(&model.id, &crate::providers::read_vendor_json(resp, "xAI").await?)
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
    use crate::capabilities::ParamSpec;
    use crate::providers::key_check::{testing, KeyVerdict};
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm};
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const IMAGE_2: &str = "xai/grok-imagine-image-2.0";
    const IMAGE_1: &str = "xai/grok-imagine-image";

    fn catalog() -> crate::capabilities::CapabilityRegistry {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load")
    }

    fn ref_schema(id: &str) -> ModelSchema {
        catalog().get(id).unwrap_or_else(|| panic!("{id}")).clone()
    }

    fn make_provider(api_base: &str) -> XaiImageProvider {
        let mut p = XaiImageProvider::new();
        let mut cfg = ProviderInstanceConfig { api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("xai-key".to_string());
        p.configure(cfg);
        p
    }

    fn make_base(id: &str) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "model": id, "prompt": "x" })).unwrap()
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None, resolution: None, aspect_ratio: None, quality: None, style: None, steps: None,
            guidance_scale: None, strength: None, response_format: "url".to_string(), extra: None,
            edit: None, views: Vec::new(), output_format: None, background: None,
            expand: None, layout: None, mask_prompt: None, preserve_unmasked: None, feather_px: None,
            palette: None, directions: None,
        }
    }

    // The first bytes of each kind of file; `n` tells two of a kind apart.
    fn png(n: u8) -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, n]
    }
    fn jpeg(n: u8) -> Vec<u8> {
        vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, n]
    }
    fn webp(n: u8) -> Vec<u8> {
        [b"RIFF\x1a\0\0\0WEBPVP8 ".as_slice(), &[n]].concat()
    }

    fn uri(mime: &str, bytes: &[u8]) -> String {
        format!("data:{mime};base64,{}", B64.encode(bytes))
    }

    /// Init images as the materializer hands them over, in order.
    fn inits(images: &[Vec<u8>]) -> MaterializedRequest {
        MaterializedRequest {
            refs: images
                .iter()
                .map(|bytes| MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(B64.encode(bytes)), time_s: None })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// xAI's answer for `response_format: "b64_json"`.
    fn answer(bytes: &[u8]) -> Value {
        json!({ "data": [{ "b64_json": B64.encode(bytes), "mime_type": "image/jpeg" }], "usage": { "cost_in_usd_ticks": 400_000_000 } })
    }

    /// What xAI is sent for `id`: the path and the body.
    async fn sent(id: &str, base: &BaseGenerationRequest, extras: &ImageExtras, images: &[Vec<u8>]) -> (String, Value) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(header("authorization", "Bearer xai-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer(&jpeg(0))))
            .mount(&server)
            .await;
        make_provider(&server.uri())
            .generate(&ref_schema(id), base, extras, &inits(images))
            .await
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1, "one call makes the image");
        (received[0].url.path().to_string(), serde_json::from_slice(&received[0].body).unwrap())
    }

    /// The words a request is refused with, at the quote and at submit alike,
    /// before xAI is called.
    async fn refused(id: &str, extras: &ImageExtras, images: &[Vec<u8>]) -> String {
        let server = MockServer::start().await;
        let provider = make_provider(&server.uri());
        let (schema, base) = (ref_schema(id), make_base(id));
        let quoted = provider.preflight(&schema, &base, extras, &vec!["init"; images.len()]).expect_err("the quote takes it");
        let submitted = provider.generate(&schema, &base, extras, &inits(images)).await.expect_err("the submit takes it");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
        match (quoted, submitted) {
            (ProviderError::InvalidRequest(q), ProviderError::InvalidRequest(s)) if q == s => q,
            other => panic!("refused in different words: {other:?}"),
        }
    }

    /// The docs and xAI's SDK name the API `https://api.grok.com/v1` since
    /// 2026-12-18, and "`https://api.x.ai/v1` keeps working".
    /// @see <https://raw.githubusercontent.com/xai-org/xai-sdk-ts/main/CHANGELOG.md> (0.2.17, 2026-12-23)
    #[test]
    fn the_default_base_is_the_one_xai_documents() {
        assert_eq!(XaiImageProvider::new().api_base(), "https://api.grok.com/v1");
    }

    /// Text goes to `POST /v1/images/generations`. The resolution is always
    /// named ("`1k` (default when omitted)"), and so is Image 2.0's quality:
    /// xAI's own default, `auto`, "lets the service choose the quality for each
    /// request" and "Images are billed at the quality they are served at".
    /// Image 1.0 has no quality ("The parameter is only supported for
    /// `grok-imagine-image-2.0`").
    /// @see <https://docs.grok.com/developers/model-capabilities/images/generation.md> (2026-12-23)
    /// @see <https://docs.grok.com/openapi.json> (GenerateImageRequest, 2026-12-23)
    #[tokio::test]
    async fn text_goes_to_generations_with_the_tier_and_quality_it_is_priced_at() {
        let (at, body) = sent(IMAGE_2, &make_base(IMAGE_2), &make_extras(), &[]).await;
        assert_eq!(at, "/images/generations");
        assert_eq!(
            body,
            json!({ "model": "grok-imagine-image-2.0", "prompt": "x", "resolution": "1k", "quality": "low", "response_format": "b64_json" })
        );
        let (_, body) = sent(IMAGE_1, &make_base(IMAGE_1), &make_extras(), &[]).await;
        assert_eq!(body, json!({ "model": "grok-imagine-image", "prompt": "x", "resolution": "1k", "response_format": "b64_json" }));

        let mut asked = make_extras();
        asked.aspect_ratio = Some("19.5:9".into());
        asked.resolution = Some("1.5K".into());
        asked.quality = Some("medium".into());
        asked.extra = Some(json!({ "user": "end-user-7" }));
        let (_, body) = sent(IMAGE_2, &make_base(IMAGE_2), &asked, &[]).await;
        assert_eq!(
            body,
            json!({
                "model": "grok-imagine-image-2.0", "prompt": "x", "aspect_ratio": "19.5:9", "resolution": "1.5k", "quality": "medium",
                "response_format": "b64_json", "user": "end-user-7",
            })
        );
    }

    /// `ImageResolution` is "1k" | "2k" | "1.5k": every tier a row offers has
    /// xAI's name, and one it doesn't have is refused, never sent as another.
    /// @see <https://docs.grok.com/openapi.json> (ImageResolution, 2026-12-23)
    #[tokio::test]
    async fn every_tier_a_row_offers_is_one_of_xais() {
        let mut checked = 0;
        for row in catalog().for_provider("xai").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            let Some(ParamSpec::String(spec)) = row.params.get("resolution") else { panic!("{}: no resolution", row.id) };
            for tier in &spec.enum_values {
                let extras = ImageExtras { resolution: Some(tier.clone()), ..make_extras() };
                let (_, body) = sent(&row.id, &make_base(&row.id), &extras, &[]).await;
                assert_eq!(body["resolution"], tier.to_lowercase(), "{}", row.id);
                assert!(["1k", "1.5k", "2k"].contains(&body["resolution"].as_str().unwrap()), "{}: {body}", row.id);
                checked += 1;
            }
        }
        assert_eq!(checked, 5, "three tiers on 2.0, two on 1.0");
        let four_k = ImageExtras { resolution: Some("4K".into()), ..make_extras() };
        assert_eq!(refused(IMAGE_2, &four_k, &[]).await, "xai/grok-imagine-image-2.0: xAI makes no 4K image");
    }

    /// Images go to `POST /v1/images/edits`: one as `image`, several as
    /// `images` ("Mutually exclusive with `image`"), in the order the prompt
    /// names them ("refer to them as <IMAGE_0>, <IMAGE_1>"). Each data URL
    /// says what its bytes are: "The API rejects image data URLs that are not
    /// typed as one of those formats" (JPEG, PNG, WebP).
    /// @see <https://docs.grok.com/openapi.json> (EditImageRequest, 2026-12-23)
    /// @see <https://docs.grok.com/developers/sdk/typescript/images-and-video.md> (2026-12-23)
    #[tokio::test]
    async fn one_image_is_edited_alone_and_several_in_their_order() {
        let (at, body) = sent(IMAGE_2, &make_base(IMAGE_2), &make_extras(), &[png(1)]).await;
        assert_eq!(at, "/images/edits");
        assert_eq!(
            body,
            json!({
                "model": "grok-imagine-image-2.0", "prompt": "x", "image": { "url": uri("image/png", &png(1)) },
                "resolution": "1k", "quality": "low", "response_format": "b64_json",
            })
        );
        let asked = ImageExtras { aspect_ratio: Some("16:9".into()), ..make_extras() };
        let (at, body) = sent(IMAGE_1, &make_base(IMAGE_1), &asked, &[jpeg(1), webp(2), png(3)]).await;
        assert_eq!(at, "/images/edits");
        assert_eq!(
            body,
            json!({
                "model": "grok-imagine-image", "prompt": "x", "aspect_ratio": "16:9", "resolution": "1k", "response_format": "b64_json",
                "images": [
                    { "url": uri("image/jpeg", &jpeg(1)) }, { "url": uri("image/webp", &webp(2)) }, { "url": uri("image/png", &png(3)) },
                ],
            })
        );
    }

    /// "Aspect ratio of the output image for image editing with multiple
    /// images. For single image editing, do not set this. It will always
    /// auto-detect from the input image.": a ratio beside one image is refused
    /// at the quote, not sent and ignored.
    /// @see <https://docs.grok.com/openapi.json> (EditImageRequest.aspect_ratio, 2026-12-23)
    #[tokio::test]
    async fn an_edit_of_one_image_keeps_its_shape() {
        for id in [IMAGE_2, IMAGE_1] {
            let asked = ImageExtras { aspect_ratio: Some("16:9".into()), ..make_extras() };
            assert_eq!(
                refused(id, &asked, &[png(1)]).await,
                format!("{id} keeps a single image's framing: an aspect_ratio needs at least 2 images")
            );
        }
    }

    /// "The file must be an image (JPEG, PNG, or WebP)": bytes of another kind
    /// are refused before any call, since a data URL has to name one of the three.
    /// @see <https://docs.grok.com/openapi.json> (ImageUrl, 2026-12-23)
    #[tokio::test]
    async fn an_image_xai_cannot_read_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let provider = make_provider(&server.uri());
        for (bytes, what) in [(b"GIF89a\0\0\0\0\0\0".to_vec(), "image/gif"), (b"not an image".to_vec(), "none of them")] {
            let err = provider
                .generate(&ref_schema(IMAGE_2), &make_base(IMAGE_2), &make_extras(), &inits(&[png(1), bytes]))
                .await
                .expect_err(what);
            let words = format!("xai/grok-imagine-image-2.0: xAI reads JPEG, PNG and WebP images; an init image is {what}");
            assert!(matches!(&err, ProviderError::InvalidRequest(m) if *m == words), "{err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// xAI makes, and bills, up to 10 images for `n`; litegen returns and bills
    /// one, so `n` is never sent. `extra` can't replace a field litegen sets,
    /// nor say where xAI puts the image (`output`, `storage_options`) or when
    /// it answers (`deferred`).
    /// @see <https://docs.grok.com/openapi.json> (GenerateImageRequest, 2026-12-23)
    #[tokio::test]
    async fn n_and_the_fields_litegen_owns_never_come_from_the_caller() {
        let mut base = make_base(IMAGE_2);
        base.n = 4;
        let mut extras = make_extras();
        extras.extra = Some(json!({
            "model": "dearer", "prompt": "other", "n": 10, "aspect_ratio": "1:1", "resolution": "2k", "quality": "medium",
            "response_format": "url", "image": { "url": "https://x/a.png" }, "images": [], "deferred": true,
            "output": { "upload_urls": ["https://x"] }, "storage_options": { "filename": "a.jpg", "public_url": true }, "user": "u",
        }));
        let (at, body) = sent(IMAGE_2, &base, &extras, &[]).await;
        assert_eq!(at, "/images/generations");
        assert_eq!(
            body,
            json!({
                "model": "grok-imagine-image-2.0", "prompt": "x", "resolution": "1k", "quality": "low", "response_format": "b64_json", "user": "u",
            })
        );
    }

    /// The image is typed by its own bytes ("`image/jpeg` unless the requested
    /// quality produces PNG"), and what xAI charged is kept for the logs
    /// ("The cost of this request expressed in USD ticks").
    /// @see <https://docs.grok.com/openapi.json> (GeneratedImage, MediaUsage, 2026-12-23)
    #[tokio::test]
    async fn the_image_is_typed_by_its_bytes_and_its_cost_is_kept() {
        for (bytes, mime) in [(jpeg(9), "image/jpeg"), (png(9), "image/png")] {
            let server = MockServer::start().await;
            Mock::given(path("/images/generations")).respond_with(ResponseTemplate::new(200).set_body_json(answer(&bytes))).mount(&server).await;
            let out = make_provider(&server.uri())
                .generate(&ref_schema(IMAGE_2), &make_base(IMAGE_2), &make_extras(), &inits(&[]))
                .await
                .expect("generate");
            assert_eq!((out.data, out.content_type.as_str()), (bytes, mime));
            assert_eq!(out.metadata["xai_usage"]["cost_in_usd_ticks"], 400_000_000_i64);
            assert!(out.more.is_empty());
        }
    }

    /// An answer with no image in it was made, and charged: "When your request
    /// is deemed to be in violation of our usage guideline by our system, we
    /// will still charge for the generation of the request." So it fails, and is
    /// never sent again.
    /// @see <https://docs.grok.com/developers/pricing.md> (2026-12-23)
    #[tokio::test]
    async fn an_answer_without_an_image_fails_for_good() {
        for (body, says) in [
            (json!({ "data": [] }), "no image"),
            (json!({ "data": [{ "b64_json": "" }] }), "no image"),
            (json!({ "data": [{ "respect_moderation": false }] }), "moderation"),
            (json!({ "data": [{ "b64_json": "%%%" }] }), "could not be decoded"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(body.clone())).mount(&server).await;
            match make_provider(&server.uri()).generate(&ref_schema(IMAGE_2), &make_base(IMAGE_2), &make_extras(), &inits(&[])).await {
                Err(ProviderError::RequestFailed { message, retryable: false, .. }) => assert!(message.contains(says), "{body}: {message}"),
                other => panic!("{body}: {other:?}"),
            }
        }
    }

    /// xAI's own words reach the caller (its envelope is `{code, error}`), a
    /// 429's `Retry-After` reaches the retry ("wait at least the number of
    /// seconds in the `retry-after` header"), and a call that timed out, which
    /// xAI may have made and billed, is not sent again.
    /// @see <https://docs.grok.com/developers/advanced-api-usage/regions.md> (2026-12-23)
    /// @see <https://docs.grok.com/developers/rate-limits.md> (2026-12-23)
    #[tokio::test]
    async fn a_refusal_keeps_xais_words_and_only_a_turned_away_call_is_sent_again() {
        let ask = |answer: ResponseTemplate| async move {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let mut p = make_provider(&server.uri());
            p.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(500)).build().unwrap();
            p.generate(&ref_schema(IMAGE_2), &make_base(IMAGE_2), &make_extras(), &inits(&[])).await.expect_err("an error")
        };
        let missing = ask(ResponseTemplate::new(404).set_body_json(json!({ "code": "not-found", "error": "The model grok-imagine-image-2.0 does not exist" }))).await;
        assert!(!missing.is_retryable() && missing.to_string().contains("does not exist"), "{missing:?}");
        let slow_down = ask(ResponseTemplate::new(429).insert_header("retry-after", "7").set_body_json(json!({ "code": "slow_down", "error": "ramp" }))).await;
        assert!(matches!(slow_down, ProviderError::RateLimited { retry_after_ms: 7000, .. }), "{slow_down:?}");
        assert!(ask(ResponseTemplate::new(503)).await.is_retryable(), "an outage turned the call away");
        let slow = ResponseTemplate::new(200).set_body_json(answer(&jpeg(0))).set_delay(std::time::Duration::from_secs(5));
        assert!(!ask(slow).await.is_retryable(), "a call that timed out may have made the image");
    }

    /// The operator's pool is where the key comes from when there is one, the
    /// shape a key saved in the dashboard arrives in.
    #[tokio::test]
    async fn a_pooled_key_is_the_bearer_key() {
        let server = MockServer::start().await;
        Mock::given(path("/images/generations"))
            .and(header("authorization", "Bearer pooled"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer(&jpeg(0))))
            .expect(1)
            .mount(&server)
            .await;
        let mut p = XaiImageProvider::new();
        assert!(!p.is_configured());
        p.configure(
            ProviderInstanceConfig { api_base: Some(server.uri()), ..Default::default() }
                .with_credentials(ProviderCredentials::from_json(&json!({ "api_keys": [{ "key": "pooled" }] }))),
        );
        assert!(p.is_configured());
        p.generate(&ref_schema(IMAGE_2), &make_base(IMAGE_2), &make_extras(), &inits(&[])).await.expect("generate");
    }

    /// `GET /v1/api-key`, "Get information about an API key, including name,
    /// status, permissions", is free and says whether xAI takes the key, for
    /// both adapters. A wrong key is a 400: "The request is invalid or an
    /// invalid API key is provided." A key xAI knows can still be one it
    /// doesn't serve: `api_key_disabled`, `api_key_blocked`, `team_blocked`.
    /// @see <https://docs.grok.com/openapi.json> (GET /v1/api-key, ApiKey, 2026-12-23)
    /// @see <https://docs.grok.com/developers/debugging.md> ("An incorrect API key was supplied.", 2026-12-23)
    #[tokio::test]
    async fn xai_says_whether_it_takes_the_key() {
        use testing::answer;
        use KeyVerdict::*;
        let info = |flag: Option<&str>| {
            let mut key = json!({
                "redacted_api_key": "xai-...b14o", "name": "My API Key", "acls": ["api-key:model:*", "api-key:endpoint:*"],
                "team_blocked": false, "api_key_blocked": false, "api_key_disabled": false,
            });
            if let Some(flag) = flag {
                key[flag] = json!(true);
            }
            answer(200, key)
        };
        testing::reads(
            &[testing::image::<XaiImageProvider>(), testing::video::<crate::providers::video::xai::XaiVideoProvider>()],
            "GET /api-key",
            ("authorization", &format!("Bearer {}", testing::KEY)),
            &[
                (info(None), Accepted, ""),
                (info(Some("api_key_disabled")), Refused, "disabled"),
                (info(Some("api_key_blocked")), Refused, "blocked"),
                (info(Some("team_blocked")), Refused, "team"),
                (answer(400, json!({ "code": "invalid-argument", "error": "Incorrect API key provided" })), Refused, "Incorrect API key provided"),
                (answer(401, json!({ "code": "unauthenticated", "error": "No credentials" })), Refused, "No credentials"),
                (answer(429, json!({ "code": "slow_down", "error": "ramp" })), Unknown, "HTTP 429"),
                (answer(503, json!({ "error": "overloaded" })), Unknown, "HTTP 503"),
            ],
        )
        .await;
    }
}
