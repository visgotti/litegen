use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::{ModelSchema, ParamSpec};
use crate::providers::auth::AuthSpec;
use crate::providers::image::bytedance::ark_model_id;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call};
use crate::providers::{
    BaseGenerationRequest, Failure, KeyCheck, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult,
    VideoProvider,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

/// ByteDance Seedance video provider (Volcengine Ark / BytePlus ModelArk).
///
/// Async, task-based (NOT OpenAI-compatible): `POST /api/v3/contents/generations/
/// tasks` with a `content` array (the prompt as a text block, plus optional
/// `image_url` blocks with a `first_frame`, `last_frame` or, on the 2.x
/// models, `reference_image` role) and
/// `resolution`/`ratio`/`duration`/`seed` as top-level body fields returns
/// `{id}`; poll `GET /api/v3/contents/generations/tasks/{id}` until `status ==
/// "succeeded"`, then read `content.video_url`. Bearer (Ark API key).
///
/// Body fields rather than `--rs/--rt/--dur` prompt flags: the flags are the
/// documented "legacy method" whose invalid values are silently ignored, while
/// body fields are strictly validated. (The long `--resolution` / `--ratio` /
/// `--duration` spellings this adapter used are no longer documented at all.)
///
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23) — create video task
///   Verbatim: "Conventional method (recommended): Pass parameters directly in the request body. This method uses strict validation"
///   Verbatim: "Image-to-video (first frame), image-to-video (first and last frames), and omni reference-to-video
///   (including reference images, videos, and audio) are mutually exclusive and cannot be combined."
/// @see <https://docs.byteplus.com/en/docs/modelark/get-video-generation-task-api> — retrieve task
///   (status ∈ queued|running|succeeded|failed|cancelled, and `expired` once
///   `execution_expires_after` passes; result at content.video_url)
///   Verbatim (create page, 2026-11-09): "POST https://ark.ap-southeast.bytepluses.com/api/v3/contents/generations/tasks"
///   Verbatim (retrieve page, 2026-11-09): "GET https://ark.ap-southeast.bytepluses.com/api/v3/contents/generations/tasks/{id}";
///   "This API supports only API Key authentication."
pub struct ByteDanceVideoProvider {
    api: VendorApi,
}

impl ByteDanceVideoProvider {
    pub fn new() -> Self {
        Self { api: VendorApi::new("bytedance", "https://ark.ap-southeast.bytepluses.com/api/v3", AuthSpec::bearer(), Duration::from_secs(120)) }
    }
}

impl Default for ByteDanceVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// The `role` an image goes to Ark with, by litegen's: "Set `role` to
/// `reference_image` for every reference image."
/// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
fn ark_role(role: &str) -> Option<&'static str> {
    match role {
        "first_frame" => Some("first_frame"),
        "last_frame" => Some("last_frame"),
        "reference" => Some("reference_image"),
        _ => None,
    }
}

/// Whether a frame image sets this row's shape (its `aspect_ratio` declares
/// `frames_set_shape`): Seedance 2.5 and 2.6's `ratio` "only supports
/// `adaptive`" with a first frame, so none is sent beside one.
fn frames_set_shape(model: &ModelSchema) -> bool {
    matches!(model.params.get("aspect_ratio"), Some(ParamSpec::AspectRatio(a)) if a.frames_set_shape.is_some())
}

#[async_trait]
impl VideoProvider for ByteDanceVideoProvider {
    fn name(&self) -> &str {
        "bytedance"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// The sets of images Ark can't take, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first. The rows say both rules
    /// too (`needs_first_frame`, `not_with`), so this is their backstop:
    /// first and last frames are "Provide two `image_url` objects.", and
    /// frames and reference images "are mutually exclusive and cannot be
    /// combined".
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, _extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let has = |role: &str| roles.contains(&role);
        if has("last_frame") && !has("first_frame") {
            return Err(ProviderError::InvalidRequest(format!("{} needs a first_frame to go with a last_frame", model.id)));
        }
        if has("reference") && (has("first_frame") || has("last_frame")) {
            return Err(ProviderError::InvalidRequest(format!("{} takes first/last frames or reference images, not both", model.id)));
        }
        Ok(())
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let native = ark_model_id(&model.id, self.api.base());
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        let framed = roles.iter().any(|r| matches!(*r, "first_frame" | "last_frame"));
        // "Text (optional) + image": no prompt, no text block.
        let mut content: Vec<Value> = Vec::new();
        if !base.prompt.trim().is_empty() {
            content.push(json!({ "type": "text", "text": base.prompt }));
        }
        for r in &materialized.refs {
            // "data:image/<image format>;base64,…": the bytes' own type.
            let mut block = json!({ "type": "image_url", "image_url": { "url": r.form.to_url() } });
            // First-and-last-frame i2v requires the role on BOTH images (a
            // lone first frame may carry it too), and so does every
            // reference image, which a prompt cites by its place here
            // ("Image n").
            if let Some(role) = ark_role(&r.role) {
                block["role"] = Value::String(role.to_string());
            }
            content.push(block);
        }

        let mut body = json!({ "model": self.api.wire_model(&model.id, &native), "content": content });
        // The row's default when none is asked (E10): the clip is made at the
        // resolution it was quoted and charged at, not at Seedance's own.
        if let Some(res) = extras.resolution.as_deref().or(model.string_default("resolution")) {
            body["resolution"] = Value::String(res.to_string());
        }
        if let (false, Some(ar)) = (framed && frames_set_shape(model), extras.aspect_ratio.as_deref()) {
            body["ratio"] = Value::String(ar.to_string());
        }
        if extras.duration_seconds > 0.0 {
            // "duration `integer`": the nearest whole second.
            body["duration"] = Value::Number((extras.duration_seconds.round() as i64).into());
        }
        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11).
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| matches!(k, "model" | "content" | "resolution" | "ratio" | "duration" | "seed");
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }
        // PixelGenie L10: a still camera, and audio where the model takes it.
        if let Some(camera) = extras.camera.as_deref() {
            body["camera_fixed"] = Value::Bool(camera == "fixed");
        }
        if let Some(audio) = extras.audio {
            body["generate_audio"] = Value::Bool(audio);
        }

        let builder = with_json(self.api.post("contents/generations/tasks")?, body);
        let data = send(builder, "ByteDance", Call::Billed).await?.json()?;
        Ok(VideoGenerationHandle { provider_job_id: job_id(&data, "/id", "ByteDance")?, provider: "bytedance".to_string(), model: model.id.clone() })
    }

    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let builder = self.api.get(&format!("contents/generations/tasks/{}", handle.provider_job_id))?;
        let data = send(builder, "ByteDance", Call::Free).await?.json()?;

        let status = match data["status"].as_str() {
            Some("succeeded") => GenerationStatus::Completed,
            // `expired`: the task outlived `execution_expires_after` and was
            // terminated — polling it further can never succeed.
            Some("failed") | Some("cancelled") | Some("expired") => GenerationStatus::Failed,
            Some("queued") | Some("running") => GenerationStatus::Processing,
            other => return Ok(super::unknown_state("bytedance", other)),
        };
        let video_url = data["content"]["video_url"].as_str().map(String::from);
        // Why a task ended, in BytePlus's words where it gave any: `cancelled`
        // and `expired` carry no `error`. A success with no video is a failure.
        // @see <https://docs.byteplus.com/en/docs/modelark/get-video-generation-task-api> — "`expired`:
        //   Task timed out."
        let (status, error) = match (data["status"].as_str(), status, &video_url) {
            (_, GenerationStatus::Completed, None) => (GenerationStatus::Failed, Some("BytePlus reported success without a video URL (no video)".into())),
            // "You are only charged for successfully generated videos", and
            // "Only tasks in the `queued` state can be canceled."
            // @see <https://docs.byteplus.com/en/docs/modelark/model-pricing> (2026-12-26)
            // @see <https://docs.byteplus.com/en/docs/modelark/get-video-generation-task-api> (2026-12-26)
            (Some(s @ ("cancelled" | "expired")), _, _) => {
                (status, Some(Failure::by_vendor(data["error"]["message"].as_str().map_or_else(|| format!("BytePlus task {s}"), String::from))))
            }
            (_, GenerationStatus::Failed, _) => (status, Some(Failure::by_vendor(data["error"]["message"].as_str().unwrap_or("BytePlus task failed")))),
            _ => (status, None),
        };

        Ok(VideoGenerationPollResult {
            status,
            progress: if status.is_terminal() { 100 } else { 50 },
            video_url: video_url.filter(|_| status == GenerationStatus::Completed),
            video_data: None,
            content_type: Some("video/mp4".into()),
            error,
            metadata: HashMap::new(),
        })
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&crate::providers::image::bytedance::KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::MaterializedRef;
    use crate::proxy::materializer::MaterializedRefForm;
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> ByteDanceVideoProvider {
        let mut p = ByteDanceVideoProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "ark-key".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("ark-key".to_string());
        p.configure(cfg);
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

    fn make_extras() -> VideoExtras {
        VideoExtras {
            duration_seconds: 5.0,
            aspect_ratio: Some("16:9".to_string()),
            resolution: Some("1080p".to_string()),
            fps: None,
            extra: None,
            camera: None,
            audio: None,
            r#loop: None,
            source: None,
            direction: None,
            time_range: None,
            replace: None,
        }
    }

    #[tokio::test]
    async fn submits_seedance_task_and_polls() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/contents/generations/tasks"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "sd-task-1" })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/contents/generations/tasks/sd-task-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "sd-task-1", "status": "succeeded", "content": { "video_url": "https://cdn.ark/v.mp4" }
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("bytedance/doubao-seedance-1-0-pro-250528");
        let base = make_base("a timelapse of city traffic", "bytedance/doubao-seedance-1-0-pro-250528");
        let mut extras = make_extras();
        extras.camera = Some("fixed".into());
        let materialized = MaterializedRequest { refs: vec![] };

        let handle = provider.generate(&schema, &base, &extras, &materialized).await.unwrap();
        assert_eq!(handle.provider_job_id, "sd-task-1");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Bearer ark-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["camera_fixed"], true, "PixelGenie L10: camera fixed");
        // BytePlus documents `seedance-1-0-pro-250528`; `doubao-…` is the
        // Volcengine (China) id. The public catalog id is unchanged.
        assert_eq!(body["model"], "seedance-1-0-pro-250528");
        // Output specs travel as strictly validated body fields; the prompt
        // text reaches the model untouched.
        assert_eq!(body["content"][0]["text"], "a timelapse of city traffic");
        assert_eq!(body["resolution"], "1080p");
        assert_eq!(body["duration"], 5);
        assert_eq!(body["ratio"], "16:9");

        let poll = provider.poll_status(&handle).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Completed);
        assert_eq!(poll.video_url.unwrap(), "https://cdn.ark/v.mp4");
    }

    /// "Image-to-video (first and last frames): Two image_url objects must be
    /// provided, and the role field is required." The first frame used to go
    /// out without a role. Seed is a documented Seedance 1.0 pro body field.
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api>
    #[tokio::test]
    async fn first_and_last_frames_both_carry_roles_and_seed_is_sent() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/contents/generations/tasks"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "sd-task-2" })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("bytedance/doubao-seedance-1-0-pro-250528");
        let mut base = make_base("a door swings open", "bytedance/doubao-seedance-1-0-pro-250528");
        base.seed = Some(42);
        let materialized = MaterializedRequest {
            refs: vec![
                MaterializedRef { role: "first_frame".into(), form: MaterializedRefForm::Url("https://cdn/first.png".into()), time_s: None },
                MaterializedRef { role: "last_frame".into(), form: MaterializedRefForm::Url("https://cdn/last.png".into()), time_s: None },
            ],
        };

        provider.generate(&schema, &base, &make_extras(), &materialized).await.unwrap();

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["content"][1]["image_url"]["url"], "https://cdn/first.png");
        assert_eq!(body["content"][1]["role"], "first_frame");
        assert_eq!(body["content"][2]["image_url"]["url"], "https://cdn/last.png");
        assert_eq!(body["content"][2]["role"], "last_frame");
        assert_eq!(body["seed"], 42);
    }

    /// E10: a clip asked without a `resolution` is quoted and charged at the
    /// row's default, so Seedance is sent that default ("Seedance 1.0 pro:
    /// Default `1080p`", "Dreamina Seedance 2.0 mini: Default `720p`")
    /// instead of being left to pick its own.
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (drift snapshot `bytedance/video-api.txt`, 2026-10-30)
    #[tokio::test]
    async fn an_unasked_resolution_is_sent_at_the_rows_default() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "cgt-1" }))).mount(&server).await;
        let provider = make_provider(&server.uri());
        let mut unasked = make_extras();
        unasked.resolution = None;
        let none = || MaterializedRequest { refs: vec![] };
        for id in ["bytedance/doubao-seedance-1-0-pro-250528", "bytedance/dreamina-seedance-2-0-mini-260615"] {
            provider.generate(&ref_schema(id), &make_base("x", id), &unasked, &none()).await.unwrap();
        }
        let sent: Vec<Value> =
            server.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice::<Value>(&r.body).unwrap()["resolution"].clone()).collect();
        assert_eq!(sent, [json!("1080p"), json!("720p")]);
    }

    /// E4a: where the result goes is litegen's (it polls, then fires the
    /// key's webhook), so Ark's `callback_url` is never sent; the task's own
    /// fields still are.
    #[tokio::test]
    async fn callback_url_is_never_sent() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "cgt-1" }))).mount(&server).await;
        let id = "bytedance/doubao-seedance-1-0-pro-250528";
        let mut extras = make_extras();
        extras.extra = Some(json!({ "callback_url": "https://attacker.example/cb", "watermark": false }));
        make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &extras, &MaterializedRequest { refs: vec![] }).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert!(body.get("callback_url").is_none(), "{body}");
        assert_eq!(body["watermark"], false, "{body}");
    }

    /// A task that outlives `execution_expires_after` is terminated and marked
    /// `expired`; treating that as still-processing polls until timeout.
    /// @see <https://docs.byteplus.com/en/docs/modelark/get-video-generation-task-api>
    #[tokio::test]
    async fn expired_task_reports_failed() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/contents/generations/tasks/sd-task-expired"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "sd-task-expired", "status": "expired"
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let handle = VideoGenerationHandle {
            provider_job_id: "sd-task-expired".to_string(),
            provider: "bytedance".to_string(),
            model: "bytedance/doubao-seedance-1-0-pro-250528".to_string(),
        };
        let poll = provider.poll_status(&handle).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
    }

    // ─── Seedance 2.x: references, shape and prompt, 2026-12-23 ─────────────

    fn images(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .enumerate()
                .map(|(i, role)| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Url(format!("https://cdn/{i}.png")), time_s: None })
                .collect(),
        }
    }

    async fn accepting() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/contents/generations/tasks"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "cgt-1" })))
            .mount(&server)
            .await;
        server
    }

    async fn first_body(server: &MockServer) -> Value {
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap()
    }

    /// Reference images go as `image_url` blocks in the caller's order, each
    /// with "Set `role` to `reference_image` for every reference image.", with
    /// a ratio of their own ("Reference-to-video … Supports `adaptive` or a
    /// specified aspect ratio"), up to 30 s and 4K on Seedance 2.6, a seed and
    /// the audio switch as body fields, under the id BytePlus lists.
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
    #[tokio::test]
    async fn reference_images_go_as_reference_image_blocks_in_order() {
        let server = accepting().await;
        let id = "bytedance/dreamina-seedance-2-6-261215";
        let mut base = make_base("the cat in Image 1 wears the hat in Image 2", id);
        base.seed = Some(7);
        let mut extras = make_extras();
        extras.resolution = Some("4k".into());
        extras.aspect_ratio = Some("21:9".into());
        extras.duration_seconds = 30.0;
        extras.audio = Some(false);
        make_provider(&server.uri()).generate(&ref_schema(id), &base, &extras, &images(&["reference", "reference"])).await.unwrap();
        assert_eq!(
            first_body(&server).await,
            json!({
                "model": "dreamina-seedance-2-6-261215",
                "content": [
                    { "type": "text", "text": "the cat in Image 1 wears the hat in Image 2" },
                    { "type": "image_url", "image_url": { "url": "https://cdn/0.png" }, "role": "reference_image" },
                    { "type": "image_url", "image_url": { "url": "https://cdn/1.png" }, "role": "reference_image" },
                ],
                "resolution": "4k", "ratio": "21:9", "duration": 30, "seed": 7, "generate_audio": false,
            })
        );
    }

    /// With a first frame, Seedance 2.5 and 2.6's `ratio` "only supports
    /// `adaptive`" (the vendor's default), so none is sent; the 2.0 series
    /// "Supports `adaptive` or a specified aspect ratio" there, and gets it.
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
    #[tokio::test]
    async fn a_first_frame_sets_the_shape_on_seedance_2_5_and_2_6() {
        for (id, ratio) in [
            ("bytedance/dreamina-seedance-2-6-261215", Value::Null),
            ("bytedance/dreamina-seedance-2-6-flash-261215", Value::Null),
            ("bytedance/dreamina-seedance-2-5-260628", Value::Null),
            ("bytedance/dreamina-seedance-2-5-flash-261115", Value::Null),
            ("bytedance/dreamina-seedance-2-0-260128", json!("16:9")),
            ("bytedance/dreamina-seedance-2-0-mini-260615", json!("16:9")),
        ] {
            let server = accepting().await;
            make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &make_extras(), &images(&["first_frame"])).await.unwrap();
            let body = first_body(&server).await;
            assert_eq!(body["ratio"], ratio, "{id}: {body}");
            assert_eq!(body["content"][1]["role"], "first_frame", "{id}: {body}");
        }
    }

    /// Frames and reference images "are mutually exclusive and cannot be
    /// combined": the mix is refused before any call, by the quote's preflight
    /// and by the submit in the same words.
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
    #[tokio::test]
    async fn frames_and_references_together_are_refused_before_any_call() {
        let server = accepting().await;
        let id = "bytedance/dreamina-seedance-2-5-260628";
        let p = make_provider(&server.uri());
        let (schema, base, extras) = (ref_schema(id), make_base("x", id), make_extras());
        for roles in [&["first_frame", "reference"][..], &["first_frame", "last_frame", "reference"]] {
            let quoted = p.preflight(&schema, &base, &extras, roles).unwrap_err().to_string();
            let sent = p.generate(&schema, &base, &extras, &images(roles)).await.unwrap_err();
            assert!(matches!(&sent, ProviderError::InvalidRequest(why) if why.contains("frames or reference images")), "{sent:?}");
            assert_eq!(sent.to_string(), quoted);
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// "Text (optional) + image": a frame alone is a request, sent with no
    /// empty text block.
    /// @see <https://docs.byteplus.com/en/docs/modelark/create-video-generation-task-api> (2026-12-23)
    #[tokio::test]
    async fn an_empty_prompt_sends_no_text_block() {
        let server = accepting().await;
        let id = "bytedance/doubao-seedance-1-0-pro-250528";
        make_provider(&server.uri()).generate(&ref_schema(id), &make_base(" ", id), &make_extras(), &images(&["first_frame"])).await.unwrap();
        let body = first_body(&server).await;
        assert_eq!(body["content"], json!([{ "type": "image_url", "image_url": { "url": "https://cdn/0.png" }, "role": "first_frame" }]), "{body}");
    }

    // ─── ByteDance/MiniMax/Vidu audit, 2026-10-30: W3, W13, W15 ─────────────

    /// W3: "Provide two `image_url` objects." for first and last frames — a
    /// last frame alone is refused, with nothing sent.
    #[tokio::test]
    async fn a_last_frame_without_a_first_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let materialized = MaterializedRequest {
            refs: vec![MaterializedRef { role: "last_frame".into(), form: MaterializedRefForm::Url("https://x/end.png".into()), time_s: None }],
        };
        let err = make_provider(&server.uri())
            .generate(
                &ref_schema("bytedance/doubao-seedance-1-0-pro-250528"),
                &make_base("x", "bytedance/doubao-seedance-1-0-pro-250528"),
                &make_extras(),
                &materialized,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// W13: a base64 frame goes as a data URI of its own type.
    #[tokio::test]
    async fn a_base64_frame_is_sent_with_its_own_type() {
        use base64::Engine;
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "cgt-1" }))).mount(&server).await;
        let jpeg = base64::engine::general_purpose::STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1]);
        let materialized =
            MaterializedRequest { refs: vec![MaterializedRef { role: "first_frame".into(), form: MaterializedRefForm::Base64(jpeg), time_s: None }] };
        make_provider(&server.uri())
            .generate(
                &ref_schema("bytedance/doubao-seedance-1-0-pro-250528"),
                &make_base("x", "bytedance/doubao-seedance-1-0-pro-250528"),
                &make_extras(),
                &materialized,
            )
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        let image = body["content"].as_array().unwrap().iter().find(|c| c["type"] == "image_url").unwrap();
        assert!(image["image_url"]["url"].as_str().unwrap().starts_with("data:image/jpeg;base64,"), "{body}");
    }

    /// W15: a finished job reads 100; `cancelled` and `expired` say so; a
    /// success with no video is a failure.
    #[tokio::test]
    async fn a_finished_task_reads_100_and_says_why_it_ended() {
        for (answer, says) in [
            (json!({ "id": "t", "status": "expired" }), "expired"),
            (json!({ "id": "t", "status": "cancelled" }), "cancelled"),
            (json!({ "id": "t", "status": "succeeded", "content": {} }), "no video"),
            (json!({ "id": "t", "status": "failed", "error": { "code": "OutputVideoSensitiveContentDetected", "message": "blocked" } }), "blocked"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(answer.clone())).mount(&server).await;
            let handle =
                VideoGenerationHandle { provider_job_id: "t".into(), provider: "bytedance".into(), model: "bytedance/doubao-seedance-1-0-pro-250528".into() };
            let poll = make_provider(&server.uri()).poll_status(&handle).await.unwrap();
            assert_eq!((poll.status, poll.progress), (GenerationStatus::Failed, 100), "{answer}");
            assert!(poll.error.as_deref().unwrap_or("").contains(says), "{says}: {:?}", poll.error);
        }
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
        p.api.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap();
        let err = p
            .generate(
                &ref_schema("bytedance/doubao-seedance-1-0-pro-250528"),
                &make_base("x", "bytedance/doubao-seedance-1-0-pro-250528"),
                &make_extras(),
                &MaterializedRequest { refs: vec![] },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Lost { .. }), "{err:?}");
    }

    /// W14: a gateway's 5xx page is not JSON and a 429 turned the call away;
    /// both are judged by their status before any parse and may be sent again.
    #[tokio::test]
    async fn a_gateway_page_or_a_rate_limit_may_be_sent_again() {
        for (status, body) in [(502, "<html>bad gateway</html>"), (429, "{\"code\":\"rate_limited\"}")] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&server).await;
            let materialized = MaterializedRequest { refs: vec![] };
            let err = make_provider(&server.uri())
                .generate(
                    &ref_schema("bytedance/doubao-seedance-1-0-pro-250528"),
                    &make_base("x", "bytedance/doubao-seedance-1-0-pro-250528"),
                    &make_extras(),
                    &materialized,
                )
                .await
                .unwrap_err();
            assert!(err.is_retryable(), "{status}: {err:?}");
        }
    }
}
