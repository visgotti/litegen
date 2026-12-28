use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call};
use crate::providers::video::vidu::{token_auth, API_BASE};
use crate::providers::{BaseGenerationRequest, Failure, GenerationOutput, ImageExtras, ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig};
use crate::proxy::materializer::MaterializedRequest;

/// What litegen itself sends to `POST /ent/v2/reference2image`; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] = &["model", "images", "prompt", "seed", "aspect_ratio", "resolution"];

/// litegen's tiers in Vidu's words: "`viduq2`: Default `1080p`, options:
/// `1080p`, `2K`, `4K`".
/// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
const TIERS: [(&str, &str); 3] = [("1K", "1080p"), ("2K", "2K"), ("4K", "4K")];

/// Vidu image generation provider.
///
/// Shares Vidu's host, key and task queue with its videos: `POST
/// /ent/v2/reference2image` (text-to-image and reference images alike) returns
/// `{task_id, state}`; poll `GET /ent/v2/tasks/{id}/creations` until `state ==
/// "success"`, then download `creations[0].url` ("valid for 24 hours").
///
/// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
///   Verbatim: "`viduq2`: Supports text-to-image, image editing, and reference-to-image `viduq1`: Supports reference-to-image"
pub struct ViduImageProvider {
    api: VendorApi,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
}

impl ViduImageProvider {
    pub fn new() -> Self {
        Self { api: VendorApi::new("vidu", API_BASE, token_auth(), super::LONGEST_CALL), asset_client: super::download_client(), public_assets_only: true }
    }

    /// Vidu's id for a row (`vidu/viduq2` is the video model of the same
    /// name). `None` for an id with no arm: refused, not billed as another
    /// model.
    fn resolve_model(model_id: &str) -> Option<&'static str> {
        match model_id.strip_prefix("vidu/").unwrap_or(model_id) {
            "image-viduq2" => Some("viduq2"),
            "image-viduq1" => Some("viduq1"),
            _ => None,
        }
    }

    /// Ask about a task: its answer once it is done. "`created` … `queueing` …
    /// `processing` … `success` … `failed`".
    /// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
    async fn look(&self, id: &str) -> Result<Option<Value>, ProviderError> {
        let task = super::ask(self.api.get(&format!("ent/v2/tasks/{id}/creations"))?, "Vidu").await?.json()?;
        match task["state"].as_str() {
            Some("success") => Ok(Some(task)),
            Some("created" | "queueing" | "processing") => Ok(None),
            Some("failed") => {
                // Whatever failed it, it isn't billed: `video/vidu.rs` quotes Vidu.
                let why = task["err_code"].as_str().filter(|s| !s.is_empty()).unwrap_or("no reason given");
                Err(super::failed(Failure::by_vendor(format!("Vidu image task failed: {why}")), &task))
            }
            other => Err(super::unknown_state("vidu", other)),
        }
    }

    /// A finished task's result, as `generate` returns it: its image
    /// downloaded, with the vendor's ids.
    async fn finish(&self, id: &str, task: Value) -> Result<GenerationOutput, super::NoImage> {
        let url = task["creations"][0]["url"].as_str().filter(|u| !u.is_empty());
        let url = url.ok_or_else(|| super::failed("Vidu reported success without a creation URL", &task))?;
        let bytes = super::fetch_result(&self.asset_client, url, self.public_assets_only, "vidu image").await?;
        let metadata = HashMap::from([("id".to_string(), json!(id)), ("url".to_string(), json!(url))]);
        Ok(super::output(bytes, "image/png", metadata))
    }
}

impl Default for ViduImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for ViduImageProvider {
    fn name(&self) -> &str {
        "vidu"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What Vidu's image task can't make, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first: an image from text alone on
    /// a model that only takes references (`viduq1`: "1–7 images").
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, _extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if roles.is_empty() && !model.capabilities.text_to_image {
            return Err(ProviderError::InvalidRequest(format!("{} makes an image from reference images: send at least one", model.id)));
        }
        Ok(())
    }

    /// Submit `POST /ent/v2/reference2image`, poll to completion, fetch the bytes.
    ///
    /// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23) —
    ///   the body (`model`, `images`, `prompt`, `seed`, `aspect_ratio`, `resolution`)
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
        let native = Self::resolve_model(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "vidu".into() })?;

        let mut body = json!({
            "model": self.api.wire_model(&model.id, native),
            "prompt": base.prompt,
        });
        // In the request's order.
        let images: Vec<String> = materialized.refs.iter().map(|r| r.form.to_url()).collect();
        if !images.is_empty() {
            body["images"] = json!(images);
        }
        // The row's tier when none is named, so the image is the one it was
        // priced as; viduq1 has a single resolution and no tier.
        let tier = extras.resolution.as_deref().or(model.string_default("resolution"));
        if let Some((_, resolution)) = TIERS.iter().find(|(ours, _)| Some(*ours) == tier) {
            body["resolution"] = Value::String(resolution.to_string());
        }
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = Value::String(ar.to_string());
        }
        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }
        // Rule 11: `extra` never replaces what litegen sends.
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let submit = send(with_json(self.api.post("ent/v2/reference2image")?, body), "Vidu", Call::Billed).await?.json()?;
        let id = job_id(&submit, "/task_id", "Vidu")?;
        // Accepted: from here on a failure must not re-send the job (L1).
        extras.vendor_job.record(&id);
        super::wait_for(super::ASK_EVERY, || self.look(&id), |task| self.finish(&id, task)).await
    }

    fn resumable(&self, _model: &ModelSchema) -> bool {
        true
    }

    /// One look at an accepted job, read as `generate` reads it.
    async fn poll_job(&self, _model: &str, job: &str, _resume: Option<&Value>) -> Result<crate::providers::ImageJobPoll, ProviderError> {
        super::look_again(self.look(job), |task| self.finish(job, task)).await
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&crate::providers::video::vidu::KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    use crate::types::*;
    use serde_json::{json, Value};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const Q2: &str = "vidu/image-viduq2";
    const Q1: &str = "vidu/image-viduq1";

    fn catalog() -> crate::capabilities::CapabilityRegistry {
        crate::capabilities::CapabilityRegistry::shipped()
    }

    fn ref_schema(id: &str) -> ModelSchema {
        catalog().get(id).expect("model").clone()
    }

    /// Configured as a dashboard or BYO credential arrives: a pool, no single key.
    fn make_provider(api_base: &str) -> ViduImageProvider {
        let mut p = ViduImageProvider::new();
        p.configure(ProviderInstanceConfig {
            api_base: Some(api_base.to_string()),
            api_keys: vec![crate::types::ApiKeyEntry { key: "vidu-pooled".into(), weight: 1, label: None }],
            ..Default::default()
        });
        // The mock vendor serves results from loopback.
        p.public_assets_only = false;
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "prompt": prompt, "model": model })).unwrap()
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: None,
            resolution: None,
            aspect_ratio: None,
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "url".to_string(),
            extra: None,
            edit: None,
            views: Vec::new(),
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

    fn images(urls: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: urls.iter().map(|u| MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url(u.to_string()), time_s: None }).collect(),
        }
    }

    fn png() -> Vec<u8> {
        let mut png = Vec::new();
        image::RgbaImage::new(8, 8).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    }

    /// A Vidu that takes the job and answers its polls with `states` in turn.
    async fn vidu(states: &[Value]) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/ent/v2/reference2image"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "task_id": "vi-1", "state": "created", "credits": 6 })))
            .mount(&server)
            .await;
        for (i, state) in states.iter().enumerate() {
            Mock::given(method("GET"))
                .and(path("/ent/v2/tasks/vi-1/creations"))
                .respond_with(ResponseTemplate::new(200).set_body_json(state.clone()))
                .up_to_n_times(1)
                .with_priority(i as u8 + 1)
                .mount(&server)
                .await;
        }
        Mock::given(method("GET")).and(path("/result.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(png())).mount(&server).await;
        server
    }

    async fn submitted(server: &MockServer) -> (Value, String) {
        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).expect("a submit");
        (serde_json::from_slice(&post.body).unwrap(), post.headers.get("authorization").unwrap().to_str().unwrap().to_string())
    }

    /// Every Vidu image row has its own arm, by the id Vidu's page names, and
    /// an id with none is refused rather than billed as another model.
    #[test]
    fn every_vidu_image_row_resolves_and_an_unknown_id_does_not() {
        let rows: Vec<String> =
            catalog().for_provider("vidu").filter(|m| m.media_type == crate::capabilities::MediaType::Image).map(|m| m.id.clone()).collect();
        assert!(rows.len() >= 2, "{rows:?}");
        for id in &rows {
            assert_eq!(ViduImageProvider::resolve_model(id), id.strip_prefix("vidu/image-"), "{id}");
        }
        assert!(ViduImageProvider::resolve_model("vidu/viduq2").is_none(), "the video row");
    }

    /// Text to image: "POST /ent/v2/reference2image" with litegen's 1K tier
    /// as Vidu's "1080p", then "GET /ent/v2/tasks/{id}/creations" until
    /// `success`, and the image at `creations[0].url` downloaded.
    /// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn an_image_is_submitted_polled_and_downloaded() {
        let server = vidu(&[json!({ "id": "vi-1", "state": "queueing" })]).await;
        let done = json!({ "id": "vi-1", "state": "success", "err_code": "", "creations": [{ "id": "c1", "url": format!("{}/result.png", server.uri()) }] });
        Mock::given(method("GET"))
            .and(path("/ent/v2/tasks/vi-1/creations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(done))
            .with_priority(9)
            .mount(&server)
            .await;
        let mut base = make_base("a lantern festival", Q2);
        base.seed = Some(9);
        base.n = 4;
        let extras = make_extras();
        let out = make_provider(&server.uri()).generate(&ref_schema(Q2), &base, &extras, &images(&[])).await.expect("generated");
        assert_eq!((out.data, out.content_type.as_str()), (png(), "image/png"));
        assert_eq!(extras.vendor_job.get().as_deref(), Some("vi-1"), "recorded before the first poll");
        let (body, auth) = submitted(&server).await;
        assert_eq!(auth, "Token vidu-pooled");
        assert_eq!(body, json!({ "model": "viduq2", "prompt": "a lantern festival", "resolution": "1080p", "seed": 9 }), "no `images`, and never an `n`");
    }

    /// References go as `images`, in the request's order; the ratio and the
    /// tier in Vidu's words.
    /// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn references_go_as_images_in_order_with_the_ratio_and_the_tier() {
        let server = vidu(&[]).await;
        let done = json!({ "state": "success", "creations": [{ "url": format!("{}/result.png", server.uri()) }] });
        Mock::given(method("GET")).and(path("/ent/v2/tasks/vi-1/creations")).respond_with(ResponseTemplate::new(200).set_body_json(done)).mount(&server).await;
        let mut extras = make_extras();
        extras.resolution = Some("4K".into());
        extras.aspect_ratio = Some("21:9".into());
        extras.extra = Some(json!({ "model": "viduq1", "callback_url": "https://attacker.example/cb" }));
        make_provider(&server.uri())
            .generate(
                &ref_schema(Q2),
                &make_base("the first in the second's room", Q2),
                &extras,
                &images(&["https://img.test/a.png", "https://img.test/b.png"]),
            )
            .await
            .expect("generated");
        assert_eq!(
            submitted(&server).await.0,
            json!({
                "model": "viduq2", "prompt": "the first in the second's room", "resolution": "4K", "aspect_ratio": "21:9",
                "images": ["https://img.test/a.png", "https://img.test/b.png"],
            })
        );
    }

    /// "`viduq1`: Supports reference-to-image" ("1–7 images"): without one it
    /// is refused before any call.
    /// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn vidu_q1_images_need_a_reference() {
        let server = vidu(&[]).await;
        let err = make_provider(&server.uri()).generate(&ref_schema(Q1), &make_base("x", Q1), &make_extras(), &images(&[])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
    }

    /// A task Vidu fails ends with its `err_code`, and one that finished with
    /// no image is a failure too; the job was accepted, so neither is sent
    /// again.
    /// @see <https://platform.vidu.com/docs/api-reference/image-generation.md> (2026-12-23)
    #[tokio::test]
    async fn a_failed_task_says_why_and_is_not_sent_again() {
        use crate::providers::Made;
        for (answer, says, made) in [
            // "Currently, we will return the credit cost after moderate generations."
            (json!({ "state": "failed", "err_code": "CreationPolicyViolation" }), "CreationPolicyViolation", Made::Nothing),
            (json!({ "state": "success", "creations": [] }), "creation URL", Made::Maybe),
        ] {
            let server = vidu(&[answer]).await;
            let err = make_provider(&server.uri()).generate(&ref_schema(Q2), &make_base("x", Q2), &make_extras(), &images(&[])).await.unwrap_err();
            assert!(!err.is_retryable() && err.to_string().contains(says), "{err:?}");
            assert_eq!(err.made(true), made, "{err:?}");
        }
    }

    /// A gateway's 5xx page and a 429 turned the submit away, so it may be
    /// sent again; a refusal (400) may not.
    #[tokio::test]
    async fn only_a_submit_turned_away_may_be_sent_again() {
        for (status, body, retryable) in [(502, "<html>bad gateway</html>", true), (429, "{}", true), (400, "{\"reason\":\"FieldInvalid\"}", false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&server).await;
            let err = make_provider(&server.uri()).generate(&ref_schema(Q2), &make_base("x", Q2), &make_extras(), &images(&[])).await.unwrap_err();
            assert_eq!(err.is_retryable(), retryable, "{status}: {err:?}");
        }
    }
}
