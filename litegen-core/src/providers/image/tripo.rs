//! Tripo (VAST AI) images: image-to-multiview (PixelGenie 3D doc §3E).
//!
//! ```text
//! POST {base}/files                           multipart `file` → data.file_token
//! POST {base}/generation/image-to-multiview   {input} → data.task_id
//! GET  {base}/tasks/{task_id}                 output.generate_multiview_image.{front,left,back,right}_view_url
//! ```
//!
//! The same vendor, key and client as the 3D adapter (`model3d::tripo`).
//!
//! # References (read 2026-10-30)
//!
//! - Image to multiview — Verbatim: "On success, this object contains URLs
//!   for available views, such as front_view_url, left_view_url,
//!   back_view_url and right_view_url.":
//!   <https://developers.tripo3d.ai/en/docs/generation-image-to-multiview>
//! - Price (read 2026-12-23) — "| Image to Multiview | $0.10 |":
//!   <https://developers.tripo3d.ai/en/pricing>

use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::model3d::tripo::TripoModel3dProvider;
use crate::providers::vendor_call::{job_id, with_json, Call};
use crate::providers::{
    BaseGenerationRequest, Failure, GenerationOutput, ImageExtras, ImageJobPoll, ImageProvider, KeyCheck, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

/// The litegen models served here.
pub const MODELS: &[&str] = &["tripo/multiview"];

/// A multiview request without its init image (the preflight's words).
fn needs_init(model: &ModelSchema) -> ProviderError {
    ProviderError::InvalidRequest(format!("'{}' turns an init image into views; send one", model.id))
}

/// Tripo's result field for each view it makes.
const VIEW_FIELDS: [(&str, &str); 4] = [("front", "front_view_url"), ("left", "left_view_url"), ("back", "back_view_url"), ("right", "right_view_url")];

/// The views to deliver, each with its result field, in the order `asked`
/// names them; all of them when it names none.
fn asked_views(asked: &[String]) -> Vec<(&'static str, &'static str)> {
    let named: Vec<_> = asked.iter().filter_map(|view| VIEW_FIELDS.iter().find(|(v, _)| v == view).copied()).collect();
    if named.is_empty() {
        VIEW_FIELDS.to_vec()
    } else {
        named
    }
}

/// The extension Tripo's upload names for an image: "Formats: `PNG`, `JPEG`,
/// `WebP`". Anything else is refused before any call.
pub(crate) fn upload_ext(bytes: &[u8]) -> Result<&'static str, ProviderError> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Ok("jpg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Ok("webp")
    } else {
        Err(ProviderError::InvalidRequest("Tripo takes PNG, JPEG or WebP images".into()))
    }
}

pub struct TripoImageProvider {
    inner: TripoModel3dProvider,
    asset_client: reqwest::Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose stand-in Tripo runs on loopback, turn it off.
    public_assets_only: bool,
}

impl Default for TripoImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TripoImageProvider {
    pub fn new() -> Self {
        Self { inner: TripoModel3dProvider::new(), asset_client: super::download_client(), public_assets_only: true }
    }

    /// Ask about a task: its answer once it has succeeded. It can be queued,
    /// running, success, failed, cancelled, banned, expired, or unknown, which
    /// the 3D adapter waits on too.
    async fn look(&self, id: &str) -> Result<Option<Value>, ProviderError> {
        let question = self.inner.api.get(&format!("tasks/{id}"))?.timeout(super::ANSWER_WITHIN);
        let task = self.inner.call(question, Call::Free).await?;
        match task["status"].as_str() {
            Some("success") => Ok(Some(task)),
            Some("queued" | "running" | "unknown") => Ok(None),
            Some(ending @ ("failed" | "cancelled" | "banned" | "expired")) => {
                let why = task["error_message"].as_str().unwrap_or("no reason given");
                Err(super::failed(Failure::by_vendor(format!("tripo multiview task {id} {ending}: {why}")), &task))
            }
            other => Err(super::unknown_state("tripo", other)),
        }
    }

    /// A finished task's `views` ([`asked_views`]), each downloaded.
    async fn finish(&self, id: &str, task: Value, views: Vec<(&str, &str)>) -> Result<GenerationOutput, super::NoImage> {
        let made = &task["output"]["generate_multiview_image"];
        let mut images = Vec::with_capacity(views.len());
        for (view, field) in views {
            let url = made[field].as_str().filter(|u| !u.is_empty()).ok_or_else(|| super::failed(format!("tripo returned no {field}"), &task))?;
            let bytes = super::fetch_result(&self.asset_client, url, self.public_assets_only, &format!("tripo {view} view")).await?;
            let mut metadata = HashMap::from([("view".to_string(), json!(view)), ("task_id".to_string(), json!(id))]);
            if let Some(yaw) = ImageView::parse(view).and_then(|v| v.yaw_deg()) {
                metadata.insert("yaw_deg".to_string(), json!(yaw));
            }
            images.push(super::output(bytes, "image/png", metadata));
        }
        let mut images = images.into_iter();
        let mut first = images.next().ok_or_else(|| super::failed("tripo was asked for no view", &task))?;
        first.more = images.collect();
        Ok(first)
    }
}

#[async_trait]
impl ImageProvider for TripoImageProvider {
    fn name(&self) -> &str {
        "tripo"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        crate::providers::Model3dProvider::configure(&mut self.inner, config);
    }

    fn is_configured(&self) -> bool {
        crate::providers::Model3dProvider::is_configured(&self.inner)
    }

    /// What Tripo's multiview can't take, refused before anything is
    /// quoted, reserved, uploaded or sent; `generate` asks it first: an init
    /// image, and only the four views it makes.
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        if !MODELS.contains(&model.id.as_str()) {
            return Ok(());
        }
        if !roles.contains(&"init") {
            return Err(needs_init(model));
        }
        match extras.views.iter().find(|view| !VIEW_FIELDS.iter().any(|(v, _)| v == view)) {
            Some(view) => Err(ProviderError::InvalidRequest(format!("Tripo makes no '{view}' view"))),
            None => Ok(()),
        }
    }

    /// Upload the init image, ask for its views, wait for the task and
    /// download the views the request named, in its order.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        if !MODELS.contains(&model.id.as_str()) {
            return Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "tripo".into() });
        }
        // The quote asked the same before anything was reserved.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        let init = materialized.refs.iter().find(|r| r.role == "init").ok_or_else(|| needs_init(model))?;
        let input = if init.form.is_link() {
            init.form.to_url()
        } else {
            let bytes = init.form.bytes().ok_or_else(|| ProviderError::InvalidRequest("the init image is not base64".into()))?;
            self.inner.upload_bytes(&bytes, upload_ext(&bytes)?).await?
        };
        let created = self.inner.call(with_json(self.inner.api.post("generation/image-to-multiview")?, json!({ "input": input })), Call::Billed).await?;
        let task = job_id(&created, "/task_id", "Tripo")?;
        // Accepted, so billable: from here on a failure must not re-send the
        // task. A later look delivers the views this call asked for.
        let views = asked_views(&extras.views);
        extras.vendor_job.record_resumable(&task, json!({ "views": views.iter().map(|(view, _)| *view).collect::<Vec<_>>() }));
        super::wait_for(self.inner.poll_interval(), || self.look(&task), |done| self.finish(&task, done, views)).await
    }

    fn resumable(&self, model: &ModelSchema) -> bool {
        MODELS.contains(&model.id.as_str())
    }

    /// One look at an accepted task, read as `generate` reads it.
    async fn poll_job(&self, _model: &str, job: &str, resume: Option<&Value>) -> Result<ImageJobPoll, ProviderError> {
        let asked: Vec<String> = resume.and_then(|r| serde_json::from_value(r["views"].clone()).ok()).unwrap_or_default();
        super::look_again(self.look(job), |done| self.finish(job, done, asked_views(&asked))).await
    }

    async fn check_key(&self) -> KeyCheck {
        crate::providers::Model3dProvider::check_key(&self.inner).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::MaterializedRef;
    use crate::proxy::materializer::MaterializedRefForm;
    use std::time::{Duration, Instant};
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> ModelSchema {
        crate::capabilities::CapabilityRegistry::shipped().get(id).unwrap().clone()
    }

    fn provider(server: &MockServer) -> TripoImageProvider {
        let mut p = TripoImageProvider::new();
        p.configure(ProviderInstanceConfig {
            api_keys: vec![ApiKeyEntry { key: "tsk_pooled".into(), weight: 1, label: None }],
            api_base: Some(format!("{}/v3", server.uri())),
            ..Default::default()
        });
        p.inner.on_loopback_for_tests();
        p.public_assets_only = false;
        p
    }

    fn extras(views: &[&str]) -> ImageExtras {
        ImageExtras {
            size: None,
            resolution: None,
            aspect_ratio: None,
            quality: None,
            style: None,
            steps: None,
            guidance_scale: None,
            strength: None,
            response_format: "b64_json".into(),
            extra: None,
            edit: None,
            views: views.iter().map(|v| v.to_string()).collect(),
            vendor_job: Default::default(),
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

    fn init() -> MaterializedRequest {
        use base64::Engine;
        MaterializedRequest {
            refs: vec![MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Base64(
                    base64::engine::general_purpose::STANDARD.encode(crate::providers::image::visual_mock::generate_visual_image_png("a knight")),
                ),
                time_s: None,
            }],
        }
    }

    fn base() -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: "a knight".into(),
            model: "tripo/multiview".into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    async fn mount(server: &MockServer, status: Value) {
        Mock::given(method("POST"))
            .and(path("/v3/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "file_token": "file_1" } })))
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v3/generation/image-to-multiview"))
            .and(body_json(json!({ "input": "file_1" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "task_id": "mv-1" } })))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v3/tasks/mv-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": status })))
            .mount(server)
            .await;
        for v in ["front", "left", "back", "right"] {
            Mock::given(method("GET"))
                .and(path(format!("/cdn/{v}.png")))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(format!("{v}-bytes").into_bytes()).insert_header("content-type", "image/png"))
                .mount(server)
                .await;
        }
    }

    fn success(server: &MockServer) -> Value {
        let u = |v: &str| format!("{}/cdn/{v}.png", server.uri());
        json!({ "task_id": "mv-1", "type": "image_to_multiview", "status": "success", "output": { "generate_multiview_image": {
            "front_view_url": u("front"), "left_view_url": u("left"), "back_view_url": u("back"), "right_view_url": u("right"),
        } } })
    }

    #[tokio::test]
    async fn one_upload_one_task_and_one_image_per_asked_view_in_order() {
        let server = MockServer::start().await;
        mount(&server, success(&server)).await;
        let out = provider(&server).generate(&ref_schema("tripo/multiview"), &base(), &extras(&["back", "front", "left"]), &init()).await.unwrap();
        let all: Vec<(String, f64, Vec<u8>)> = std::iter::once(&out)
            .chain(out.more.iter())
            .map(|o| (o.metadata["view"].as_str().unwrap().to_string(), o.metadata["yaw_deg"].as_f64().unwrap(), o.data.clone()))
            .collect();
        assert_eq!(
            all,
            [
                ("back".to_string(), 180.0, b"back-bytes".to_vec()),
                ("front".to_string(), 0.0, b"front-bytes".to_vec()),
                ("left".to_string(), 90.0, b"left-bytes".to_vec()),
            ]
        );
    }

    #[tokio::test]
    async fn a_failed_task_reports_tripos_reason_and_is_never_resent() {
        let server = MockServer::start().await;
        mount(&server, json!({ "task_id": "mv-1", "status": "failed", "error_message": "content policy" })).await;
        let x = extras(&["front"]);
        let err = provider(&server).generate(&ref_schema("tripo/multiview"), &base(), &x, &init()).await.unwrap_err();
        assert!(!err.is_retryable() && err.to_string().contains("content policy"), "{err}");
        // What stops the router resubmitting after a timeout of its own.
        assert_eq!(x.vendor_job.get().as_deref(), Some("mv-1"), "the accepted task is recorded");
    }

    /// Tripo's views are waited for as long as litegen lets the call
    /// run, and a task still running then is delivered later, with the views
    /// that were asked for. The call gave up at 100 s of its own, whatever the
    /// vendor timeout, and nothing ever fetched the views Tripo had billed.
    #[tokio::test]
    async fn a_slow_task_is_delivered_later_with_the_views_asked_for() {
        let server = MockServer::start().await;
        mount(&server, json!({ "task_id": "mv-1", "status": "running", "progress": 40 })).await;
        let (p, row, x) = (provider(&server), ref_schema("tripo/multiview"), extras(&["back", "front"]));
        let deadline = Instant::now() + Duration::from_millis(300);
        let err = tokio::time::timeout(Duration::from_secs(5), crate::providers::with_deadline(deadline, p.generate(&row, &base(), &x, &init())))
            .await
            .expect("it waits for litegen's deadline, not its own")
            .unwrap_err();
        assert!(matches!(err, ProviderError::Timeout { .. }), "{err:?}");
        assert!(p.resumable(&row), "the poller may ask about it again");
        assert_eq!(x.vendor_job.get().as_deref(), Some("mv-1"));
        let resume = x.vendor_job.resume();
        let look = p.poll_job("tripo/multiview", "mv-1", resume.as_ref()).await;
        assert!(matches!(look, Ok(crate::providers::ImageJobPoll::Running)), "{look:?}");

        server.reset().await;
        mount(&server, success(&server)).await;
        let look = p.poll_job("tripo/multiview", "mv-1", resume.as_ref()).await;
        let Ok(crate::providers::ImageJobPoll::Done(out)) = look else { panic!("{look:?}") };
        let views: Vec<&str> = std::iter::once(&out).chain(&out.more).map(|o| o.metadata["view"].as_str().unwrap()).collect();
        assert_eq!(views, ["back", "front"]);
    }

    /// A state Tripo doesn't document ends the call at once, naming it, as it
    /// does for every adapter that polls; it was asked about to the end.
    #[tokio::test]
    async fn an_undocumented_state_ends_the_call_at_once() {
        let server = MockServer::start().await;
        mount(&server, json!({ "task_id": "mv-1", "status": "on_vacation" })).await;
        let (p, row, x) = (provider(&server), ref_schema("tripo/multiview"), extras(&["front"]));
        let call = tokio::time::timeout(Duration::from_secs(5), p.generate(&row, &base(), &x, &init())).await.expect("its first look ends it");
        assert!(matches!(&call, Err(e) if !e.is_retryable() && e.to_string().contains("on_vacation")), "{:?}", call.err());
    }

    #[tokio::test]
    async fn an_image_tripo_cannot_read_is_refused_before_any_call() {
        let server = MockServer::start().await;
        use base64::Engine;
        let gif = MaterializedRequest {
            refs: vec![MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(b"GIF89a....")),
                time_s: None,
            }],
        };
        let err = provider(&server).generate(&ref_schema("tripo/multiview"), &base(), &extras(&["front"]), &gif).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing reached Tripo");
    }

    #[test]
    fn every_tripo_image_row_is_served_here() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let rows: Vec<String> = catalog.for_provider("tripo").filter(|m| m.media_type == crate::capabilities::MediaType::Image).map(|m| m.id.clone()).collect();
        assert_eq!(rows, MODELS);
    }
}
