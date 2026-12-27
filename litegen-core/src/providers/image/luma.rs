use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::MaterializedRequest;
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call};
use crate::providers::auth::AuthSpec;
use crate::providers::{
    BaseGenerationRequest, Failure, GenerationOutput, ImageExtras,
    ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig,
};

/// Luma's free question about a key: the account's credits.
/// @see <https://docs.lumalabs.ai/reference/getcredits.md> (2026-12-23) — `GET /credits`, `credit_balance`: "Available
///   credits balance in USD cents"; its example of an error is "Invalid API key is provided", with no status, and a
///   made-up key got 403 `{"detail":"Not authenticated"}` (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("Luma", "/credits", |a| match a.body["credit_balance"].as_f64() {
    Some(cents) => (cents <= 0.0).then(|| a.no_credit()),
    None => a.words().is_some_and(|w| w.contains("Invalid API key")).then(|| a.refused()),
});

/// What litegen itself sends to `POST /generations/image`; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] =
    &["model", "prompt", "aspect_ratio", "image_ref", "style_ref", "modify_image_ref", "character_ref", "format"];

/// Luma's spelling of each container litegen offers: "ImageFormat … `jpg`,
/// `png`" ("default": "jpg").
/// @see <https://docs.lumalabs.ai/reference/generateimage.md> (2026-11-03)
pub(crate) const LUMA_IMAGE_FORMATS: [(&str, &str); 2] = [("jpeg", "jpg"), ("png", "png")];

/// Luma Photon image generation provider (Dream Machine API).
///
/// Shares the Luma Dream Machine host and Bearer auth with the Luma video
/// provider. Generation is asynchronous: `POST /generations/image` returns a
/// job id; poll `GET /generations/{id}` until `state == completed`, then read
/// `assets.image` (a CDN URL) and download the bytes.
///
/// Reference images are passed as CDN URLs only (no base64/multipart) — the
/// materializer uploads any base64/blob refs to storage first.
///
/// @see <https://docs.lumalabs.ai/reference/generateimage> — `POST /generations/image`
///   Verbatim: "post https://api.lumalabs.ai/dream-machine/v1/generations/image"
/// @see <https://docs.lumalabs.ai/docs/image-generation> — models + ref roles
///   Verbatim: "You can choose from our two model versions: photon-1 (default) photon-flash-1"
///   Verbatim: "You should upload and use your own cdn image urls, currently this is the only way to pass an image"
pub struct LumaImageProvider {
    api: VendorApi,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

impl LumaImageProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("luma", "https://api.lumalabs.ai/dream-machine/v1", AuthSpec::bearer(), super::LONGEST_CALL),
            asset_client: super::download_client(),
            public_assets_only: true,
        }
    }

    /// `None` for an id with no arm: refused, not billed as photon-1 (L13).
    fn resolve_model(model_id: &str) -> Option<&'static str> {
        match model_id.strip_prefix("luma/").unwrap_or(model_id) {
            "photon-flash-1" => Some("photon-flash-1"),
            "photon-1" => Some("photon-1"),
            _ => None,
        }
    }

    /// Ask about a generation: its answer once it is completed. A state is
    /// queued, dreaming, completed or failed.
    async fn look(&self, id: &str) -> Result<Option<Value>, ProviderError> {
        let data = super::ask(self.api.get(&format!("generations/{id}"))?, "Luma").await?.json()?;
        match data["state"].as_str() {
            Some("completed") => Ok(Some(data)),
            Some("queued" | "dreaming") => Ok(None),
            Some("failed") => {
                let why = data["failure_reason"].as_str().unwrap_or("Unknown error");
                Err(super::failed(Failure::by_vendor(format!("Luma image generation failed: {why}")), &data))
            }
            other => Err(super::unknown_state("luma", other)),
        }
    }
}

impl Default for LumaImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl LumaImageProvider {
    /// A finished job's result, as `generate` returns it: its image
    /// downloaded, with the vendor's ids.
    async fn finish(&self, id: &str, result: Value) -> Result<GenerationOutput, super::NoImage> {
        let url = result["assets"]["image"].as_str().ok_or_else(|| super::failed("Luma completed result missing assets.image", &result))?;
        let bytes = super::fetch_result(&self.asset_client, url, self.public_assets_only, "luma image").await?;
        let metadata = HashMap::from([("id".to_string(), json!(id)), ("url".to_string(), json!(url))]);
        Ok(super::output(bytes, "image/jpeg", metadata))
    }
}

#[async_trait]
impl ImageProvider for LumaImageProvider {
    fn name(&self) -> &str {
        "luma"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What Luma's image API can't make, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first: a container other than
    /// its jpeg or png.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, _roles: &[&str]) -> Result<(), ProviderError> {
        match extras.output_format.as_deref().filter(|asked| !LUMA_IMAGE_FORMATS.iter().any(|(ours, _)| ours.eq_ignore_ascii_case(asked))) {
            Some(asked) => Err(ProviderError::InvalidRequest(format!("{}: Luma returns jpeg or png, not {asked}", model.id))),
            None => Ok(()),
        }
    }

    /// Submit `POST /generations/image`, poll to completion, fetch the bytes.
    ///
    /// @see <https://docs.lumalabs.ai/reference/generateimage> — request body
    ///   (`model`, `prompt`, `aspect_ratio`, `image_ref`/`style_ref`/`character_ref`/
    ///   `modify_image_ref`) and the `assets.image` result field.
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
        let native = Self::resolve_model(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "luma".into() })?;

        let mut body = json!({
            "model": self.api.wire_model(&model.id, native),
            "prompt": base.prompt,
        });
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = Value::String(ar.to_string());
        }
        // The asked container (PixelGenie L9) in Luma's spelling; none asked,
        // none sent (Luma's default is jpg).
        if let Some(format) = extras.output_format.as_deref().and_then(|asked| LUMA_IMAGE_FORMATS.iter().find(|(ours, _)| ours.eq_ignore_ascii_case(asked))) {
            body["format"] = Value::String(format.1.to_string());
        }

        // Reference images (CDN URLs only). Map roles to Luma's ref fields.
        let mut image_ref: Vec<Value> = Vec::new();
        let mut style_ref: Vec<Value> = Vec::new();
        let mut character_images: Vec<Value> = Vec::new();
        for r in &materialized.refs {
            let url = r.form.to_url();
            match r.role.as_str() {
                "style" | "style_ref" => style_ref.push(json!({ "url": url })),
                "modify" | "modify_image_ref" => body["modify_image_ref"] = json!({ "url": url }),
                "character" | "character_ref" => character_images.push(Value::String(url)),
                _ => image_ref.push(json!({ "url": url })),
            }
        }
        if !image_ref.is_empty() {
            body["image_ref"] = Value::Array(image_ref);
        }
        if !style_ref.is_empty() {
            body["style_ref"] = Value::Array(style_ref);
        }
        // "you can use up to 4 images of the same person to build one
        // identity" — every character ref goes into the one identity.
        // @see <https://docs.lumalabs.ai/docs/image-generation>
        if !character_images.is_empty() {
            body["character_ref"] = json!({ "identity0": { "images": character_images } });
        }

        // Rule 11: `extra` never replaces what litegen sends — an
        // `extra.model` would run a model other than the one billed.
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let submit = send(with_json(self.api.post("generations/image")?, body), "Luma", Call::Billed).await?.json()?;
        let id = job_id(&submit, "/id", "Luma")?;
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(&id);
        super::wait_for(super::ASK_EVERY, || self.look(&id), |result| self.finish(&id, result)).await
    }

    fn resumable(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// One look at an accepted job, read as `generate` reads it.
    async fn poll_job(&self, _model: &str, job: &str, _resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        super::look_again(self.look(job), |result| self.finish(job, result)).await
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use crate::proxy::materializer::MaterializedRefForm;
    use crate::proxy::materializer::MaterializedRef;
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// L13: every catalog row has its own arm, and an id with none is refused
    /// rather than billed as another model.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        for m in catalog.for_provider("luma").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            assert!(LumaImageProvider::resolve_model(&m.id).is_some(), "{} has no arm", m.id);
        }
        assert!(LumaImageProvider::resolve_model("luma/not-a-model").is_none());
    }

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> LumaImageProvider {
        let mut p = LumaImageProvider::new();
        let mut cfg = ProviderInstanceConfig {
            api_key: "test-key".to_string(),
            api_base: Some(api_base.to_string()),
            ..Default::default()
        };
        cfg.credentials.api_key = Some("test-key".to_string());
        p.configure(cfg);
        // The mock vendor serves results from loopback.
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
            resolution: None, aspect_ratio: Some("16:9".to_string()),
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

    #[tokio::test]
    async fn generates_photon_image_via_polling() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/img.jpg", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/generations/image"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": "luma_img_1", "state": "queued"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/generations/luma_img_1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "luma_img_1", "state": "completed", "assets": { "image": image_url.clone() }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"LUMAJPEG".to_vec()).insert_header("content-type", "image/jpeg"))
            .mount(&image_server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("luma/photon-1");
        let base = make_base("a serene alpine lake", "luma/photon-1");
        let extras = make_extras();
        let materialized = MaterializedRequest {
            refs: vec![MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url("https://cdn/x.jpg".into()), time_s: None }],
        };

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        // The vendor accepted the job before the poll: the router must never re-send it.
        assert_eq!(extras.vendor_job.get().as_deref(), Some("luma_img_1"));
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        assert_eq!(result.unwrap().data, b"LUMAJPEG");

        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        assert_eq!(post.headers.get("authorization").unwrap(), "Bearer test-key");
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(body["model"], "photon-1");
        assert_eq!(body["prompt"], "a serene alpine lake");
        assert_eq!(body["aspect_ratio"], "16:9");
        assert_eq!(body["image_ref"][0]["url"], "https://cdn/x.jpg");
    }

    /// The catalog allows up to 4 `character` refs and Luma builds one identity
    /// from "up to 4 images of the same person" — but each ref used to
    /// overwrite `character_ref`, so only the last image was ever sent.
    /// @see <https://docs.lumalabs.ai/docs/image-generation>
    #[tokio::test]
    async fn all_character_refs_go_into_one_identity() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/img.jpg", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/generations/image"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": "luma_img_2", "state": "queued"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/generations/luma_img_2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "luma_img_2", "state": "completed", "assets": { "image": image_url.clone() }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"LUMAJPEG".to_vec()))
            .mount(&image_server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("luma/photon-1");
        let base = make_base("the same man as a knight", "luma/photon-1");
        let materialized = MaterializedRequest {
            refs: vec![
                MaterializedRef { role: "character".into(), form: MaterializedRefForm::Url("https://cdn/face1.jpg".into()), time_s: None },
                MaterializedRef { role: "character".into(), form: MaterializedRefForm::Url("https://cdn/face2.jpg".into()), time_s: None },
            ],
        };

        provider.generate(&schema, &base, &make_extras(), &materialized).await.unwrap();

        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(
            body["character_ref"]["identity0"]["images"],
            json!(["https://cdn/face1.jpg", "https://cdn/face2.jpg"])
        );
    }

    /// A 429 turned the call away and is retried, after the `Retry-After`
    /// Luma asked for when it sent one (docs/gateway-settings.md).
    #[tokio::test]
    async fn a_429_is_retryable() {
        let body = json!({ "detail": "Too many requests" });
        for (answer, wait_ms) in [
            (ResponseTemplate::new(429).insert_header("retry-after", "2").set_body_json(body.clone()), Some(2000)),
            (ResponseTemplate::new(429).set_body_json(body.clone()), None),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("luma/photon-1"), &make_base("x", "luma/photon-1"), &make_extras(), &MaterializedRequest { refs: vec![] })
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
                .generate(&ref_schema("luma/photon-1"), &make_base("x", "luma/photon-1"), &make_extras(), &MaterializedRequest { refs: vec![] })
                .await
                .unwrap_err();
        assert!(matches!(&err, ProviderError::RequestFailed { retryable: true, status_code: Some(503), .. }), "{err:?}");
    }

    /// `extra` passes vendor knobs through, never over a field litegen sets.
    #[tokio::test]
    async fn extra_never_overwrites_an_owned_field() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "detail": "stop" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let mut extras = make_extras();
        extras.aspect_ratio = Some("16:9".into());
        extras.extra = Some(json!({ "model": "photon-flash-1", "prompt": "overwritten", "aspect_ratio": "1:1", "sync_timeout": 30 }));
        let _ = p.generate(&ref_schema("luma/photon-1"), &make_base("a lighthouse", "luma/photon-1"), &extras, &MaterializedRequest::default()).await;
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(
            (body["model"].as_str(), body["prompt"].as_str(), body["aspect_ratio"].as_str()),
            (Some("photon-1"), Some("a lighthouse"), Some("16:9")),
            "{body}"
        );
        assert_eq!(body["sync_timeout"], 30, "a knob litegen doesn't set still passes: {body}");
    }

    /// "format … The format of the image": ImageFormat `jpg | png` ("default":
    /// "jpg"). The asked container goes as Luma's own spelling (jpeg → jpg),
    /// `extra` cannot replace it, and none is sent when none is asked.
    /// @see <https://docs.lumalabs.ai/reference/generateimage.md> (2026-11-03)
    #[tokio::test]
    async fn the_output_format_goes_as_lumas_format() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(400).set_body_json(json!({ "detail": "stop" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let id = "luma/photon-1";
        for (asked, extra) in [(Some("jpeg"), json!({ "format": "png" })), (Some("png"), json!({})), (None, json!({}))] {
            let mut extras = make_extras();
            extras.output_format = asked.map(str::to_string);
            extras.extra = Some(extra);
            let _ = p.generate(&ref_schema(id), &make_base("x", id), &extras, &MaterializedRequest::default()).await;
        }
        let formats: Vec<Value> = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|r| serde_json::from_slice::<Value>(&r.body).unwrap()["format"].clone())
            .collect();
        assert_eq!(formats, [json!("jpg"), json!("png"), Value::Null]);
        for (ours, luma) in LUMA_IMAGE_FORMATS {
            assert!(["jpg", "png"].contains(&luma), "{ours} → {luma}");
        }
    }

    /// Both Luma adapters check a key by asking for the account's credits:
    /// "Available credits balance in USD cents".
    /// @see <https://docs.lumalabs.ai/reference/getcredits.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_the_accounts_credits() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        reads(
            &[image::<LumaImageProvider>(), video::<crate::providers::video::luma::LumaProvider>()],
            "GET /credits",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "credit_balance": 12500.0 })), Accepted, ""),
                (answer(200, json!({ "credit_balance": 0.0 })), Accepted, "no credit"),
                // What a made-up key got on 2026-12-23.
                (answer(403, json!({ "detail": "Not authenticated" })), Refused, "Not authenticated"),
                // The reference's own example of an error, whose status it doesn't give.
                (answer(400, json!({ "detail": "Invalid API key is provided" })), Refused, "Invalid API key is provided"),
            ],
        )
        .await;
    }
}
