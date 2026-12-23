use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::image::xai::{image_input, vendor_model, KEY_QUESTION, XAI_API_BASE};
use crate::providers::key_check::KeyCheck;
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle,
    VideoGenerationPollResult, VideoProvider,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

/// Where one of a request's images goes in the clip.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spot {
    /// The clip starts on it: `image`.
    First,
    /// The clip shows it this many seconds in: `keyframes`.
    At(f64),
    /// The clip ends on it: `last_frame`.
    Last,
    /// The clip is guided by it: `reference_images`.
    Reference,
}

/// The least time between two pinned images: "Anchors snap to a 1/3-second
/// grid. Two keyframes that round to the same slot are rejected, so keep them
/// at least 1/3 s apart."
/// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
const APART_S: f64 = 1.0 / 3.0;

/// The body fields litegen sets, or keeps for itself: where the clip goes.
/// `seconds` and `input_reference` are xAI's other names for two of them.
/// `reference_audios` comes from `extra`, checked ([`XaiVideoProvider::voices`]).
const OWNED_FIELDS: &[&str] = &[
    "model", "prompt", "duration", "seconds", "resolution", "aspect_ratio", "image", "input_reference", "last_frame", "keyframes",
    "reference_images", "reference_audios", "generate_audio", "output", "storage_options", "video",
];

/// The endpoint of a row that works on a clip. One model does both, so the
/// rows are named for what they do.
/// @see <https://docs.grok.com/developers/model-capabilities/video/editing.md> (2026-12-23) — Verbatim:
///   "Output | Same duration, aspect ratio, and resolution as the source, capped at **720p**"
/// @see <https://docs.grok.com/developers/model-capabilities/video/extension.md> (2026-12-23) — Verbatim:
///   "The `duration` parameter controls the length of the **extended portion only**"
fn clip_endpoint(id: &str) -> Option<&'static str> {
    match id {
        "xai/grok-imagine-edit-video" => Some("edits"),
        "xai/grok-imagine-extend-video" => Some("extensions"),
        _ => None,
    }
}

/// The largest clip litegen sends inline. xAI states no limit of its own.
const CLIP_BYTES: usize = 50_000_000;

/// xAI (Grok Imagine) direct video provider.
///
/// `POST /v1/videos/generations` answers `{request_id}`; `GET
/// /v1/videos/{request_id}` is then asked until `status` leaves `pending`, and
/// a `done` job names a temporary MP4 URL anyone can fetch. The images a
/// request carries pick the mode: none is text-to-video, a first frame alone
/// image-to-video, anything else reference-to-video. Authenticated with a
/// bearer key.
///
/// A row that works on a clip goes to `/v1/videos/edits` or
/// `/v1/videos/extensions` instead, which answer and are asked the same way.
/// xAI has no way to cancel a job.
///
/// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
/// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
/// @see <https://docs.grok.com/openapi.json> (GenerateVideoRequest, VideoResponse, 2026-12-23)
pub struct XaiVideoProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

impl XaiVideoProvider {
    /// The client for xAI's API, carrying the operator's `extra_headers`. A
    /// submit can hold twenty images, so it has a while to upload.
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

    /// The clip an operation works on, as xAI takes one: `{url}`, here "a
    /// base64-encoded data URL", since a clip litegen stores isn't reachable from
    /// xAI in every deployment. What xAI wouldn't take is refused before any
    /// call: only the clip's bytes say it.
    /// @see <https://docs.grok.com/openapi.json> (VideoUrl, 2026-12-23)
    fn clip(model: &ModelSchema, extras: &VideoExtras) -> Result<Value, ProviderError> {
        use base64::Engine;
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        let Some(source) = extras.source.as_ref() else { return refuse("needs a source_video to work on".into()) };
        if !source.content_type.starts_with("video/mp4") {
            return refuse(format!("takes an MP4 source, not {}", source.content_type));
        }
        if source.bytes.len() > CLIP_BYTES {
            return refuse(format!("takes a source of at most 50 MB; this one is {} MB", source.bytes.len().div_ceil(1_000_000)));
        }
        Ok(json!({ "url": format!("data:video/mp4;base64,{}", base64::engine::general_purpose::STANDARD.encode(&source.bytes)) }))
    }

    /// The clip's resolution: the caller's, or the row's default.
    fn resolution<'a>(model: &'a ModelSchema, extras: &'a VideoExtras) -> Option<&'a str> {
        extras.resolution.as_deref().or(model.string_default("resolution"))
    }

    /// The request's `reference_audios`, when it has any: up to three of xAI's
    /// preset voices, each `{"voice_id": "eve"}`. A recording of the caller's
    /// own (`url`) is for "trusted partners", at no published price, so it is
    /// refused.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
    fn voices<'a>(model: &ModelSchema, extras: &'a VideoExtras) -> Result<Option<&'a Value>, ProviderError> {
        let Some(voices) = extras.extra.as_ref().map(|e| &e["reference_audios"]).filter(|v| !v.is_null() && **v != json!([])) else {
            return Ok(None);
        };
        let preset = |voice: &Value| {
            voice.as_object().is_some_and(|fields| fields.len() == 1) && voice["voice_id"].as_str().is_some_and(|id| !id.trim().is_empty())
        };
        match voices.as_array() {
            Some(list) if list.len() <= 3 && list.iter().all(preset) => Ok(Some(voices)),
            _ => Err(ProviderError::InvalidRequest(format!(
                "{}: reference_audios is a list of up to 3 of xAI's preset voices, each {{\"voice_id\": \"eve\"}}",
                model.id
            ))),
        }
    }

    /// Where the request's images go, in its order, or why xAI can't make the
    /// clip. One copy: the `preflight` the quote runs and the submit both ask
    /// it, so a request is refused at both or at neither, in the same words.
    /// `keyframe_times` are the keyframes' `time_s`, in the order the request
    /// lists them.
    fn spots(
        model: &ModelSchema,
        prompt: &str,
        extras: &VideoExtras,
        roles: &[&str],
        keyframe_times: &[Option<f64>],
    ) -> Result<Vec<Spot>, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        let seconds = extras.duration_seconds;
        let mut times = keyframe_times.iter();
        let mut spots = Vec::with_capacity(roles.len());
        for role in roles {
            spots.push(match *role {
                "first_frame" => Spot::First,
                "last_frame" => Spot::Last,
                // "strictly inside the clip (endpoints use `image` /
                // `last_frame`)". The validator keeps each time within the clip.
                "keyframe" => match times.next().copied().flatten() {
                    None => return refuse("every keyframe needs time_s".into()),
                    Some(t) if t <= 0.0 => Spot::First,
                    Some(t) if t >= seconds => Spot::Last,
                    Some(t) => Spot::At(t),
                },
                _ => Spot::Reference,
            });
        }
        let mut pinned: Vec<f64> = spots
            .iter()
            .filter_map(|spot| match spot {
                Spot::First => Some(0.0),
                Spot::At(t) => Some(*t),
                Spot::Last => Some(seconds),
                Spot::Reference => None,
            })
            .collect();
        pinned.sort_by(f64::total_cmp);
        if let Some(near) = pinned.windows(2).find(|w| w[1] - w[0] < APART_S - 1e-6) {
            return refuse(format!("images are pinned at {} s and {} s; keep them at least 1/3 s apart", near[0], near[1]));
        }

        let voices = Self::voices(model, extras)?.is_some();
        let from_one_frame = spots == [Spot::First] && !voices;
        let guided = voices || !(spots.is_empty() || from_one_frame);
        // "`grok-imagine-video-1.5` renders `1080p` natively for text-to-video
        // and image-to-video; reference-to-video goes up to `720p`."
        // @see https://docs.grok.com/developers/model-capabilities/video/generation.md (2026-12-23)
        if guided && Self::resolution(model, extras) == Some("1080p") {
            return refuse("makes at most 720p with reference images, voices, a last frame or keyframes".into());
        }
        // "Reference-to-video on `grok-imagine-video` allows up to 10 seconds."
        if vendor_model(&model.id) == "grok-imagine-video" && spots.contains(&Spot::Reference) && seconds > 10.0 {
            return refuse("makes at most 10 s with reference images".into());
        }
        // "Image-to-video output always matches the input image's aspect ratio;
        // `aspect_ratio` is ignored." The row says so of a `first_frame`; this
        // says it of a keyframe at 0 s.
        if from_one_frame && extras.aspect_ratio.is_some() {
            return refuse("the clip takes its first frame's shape: send no aspect_ratio".into());
        }
        if prompt.trim().is_empty() && pinned.is_empty() {
            return refuse("needs a prompt, or a frame to start from".into());
        }
        Ok(spots)
    }
}

impl Default for XaiVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for XaiVideoProvider {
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

    /// What xAI can't make, refused before anything is quoted, reserved or
    /// sent: [`XaiVideoProvider::spots`], which the submit asks too.
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let times: Vec<Option<f64>> =
            base.reference_images.iter().filter(|r| r.role.as_deref() == Some("keyframe")).map(|r| r.time_s).collect();
        Self::spots(model, &base.prompt, extras, roles, &times).map(drop)
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let creds = self.creds()?;
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        let times: Vec<Option<f64>> = materialized.refs.iter().filter(|r| r.role == "keyframe").map(|r| r.time_s).collect();
        let spots = Self::spots(model, &base.prompt, extras, &roles, &times)?;

        let on_a_clip = clip_endpoint(&model.id);
        let native = if on_a_clip.is_some() { "grok-imagine-video" } else { vendor_model(&model.id) };
        let mut body = json!({ "model": crate::providers::wire_model(self.config.as_ref(), &model.id, native) });
        // The length and the resolution are always named, so the clip is the
        // one that was priced. Whole seconds: every row's duration is
        // `kind: int`. An edit has none: it is as long as its source.
        if model.params.contains_key("duration_seconds") {
            body["duration"] = json!(extras.duration_seconds as u64);
        }
        if on_a_clip.is_some() {
            body["video"] = Self::clip(model, extras)?;
        }
        if let Some(resolution) = Self::resolution(model, extras) {
            body["resolution"] = json!(resolution);
        }
        // "when omitted, the model generates a video from the image alone."
        if !base.prompt.trim().is_empty() {
            body["prompt"] = json!(base.prompt);
        }
        if let Some(ratio) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = json!(ratio);
        }
        if let Some(audio) = extras.audio {
            body["generate_audio"] = json!(audio);
        }
        // Each image in the field for its place, a field's images in the
        // request's order, which the prompt counts them by (<IMAGE_0>…).
        let (mut keyframes, mut references) = (Vec::new(), Vec::new());
        for (image, spot) in materialized.refs.iter().zip(&spots) {
            let input = image_input(&model.id, image)?;
            match spot {
                Spot::First => body["image"] = input,
                Spot::Last => body["last_frame"] = input,
                Spot::At(t) => keyframes.push(json!({ "image": input, "timestamp_s": t })),
                Spot::Reference => references.push(input),
            }
        }
        if !keyframes.is_empty() {
            body["keyframes"] = Value::Array(keyframes);
        }
        if !references.is_empty() {
            body["reference_images"] = Value::Array(references);
        }
        if let Some(voices) = Self::voices(model, extras)? {
            body["reference_audios"] = voices.clone();
        }
        // `extra` adds xAI's own fields; it cannot replace one litegen sets
        // (rule 11).
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let url = format!("{}/videos/{}", self.api_base(), on_a_clip.unwrap_or("generations"));
        let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.post(&url).json(&body))?;
        let resp = crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("xAI video request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            retryable: crate::providers::may_resend_after(&e, true),
        })?;
        let submit = crate::providers::read_vendor_json(resp, "xAI").await?;
        let id = submit["request_id"].as_str().filter(|id| !id.is_empty()).ok_or_else(|| ProviderError::RequestFailed {
            message: "xAI accepted the video but named no request_id".to_string(),
            status_code: None,
            provider_error: Some(submit.clone()),
            retryable: false,
        })?;
        Ok(VideoGenerationHandle { provider_job_id: id.to_string(), provider: "xai".to_string(), model: model.id.clone() })
    }

    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let creds = self.creds()?;
        let url = format!("{}/videos/{}", self.api_base(), handle.provider_job_id);
        let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.get(&url))?;
        let resp = crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("xAI video poll failed: {e}"),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        // "Pending requests answer 202, with or without a JSON body." Every
        // other answer has one that names its status.
        // @see https://raw.githubusercontent.com/xai-org/xai-sdk-ts/main/src/resources/videos.ts (2026-12-23)
        let (job, unnamed) = match resp.status() {
            reqwest::StatusCode::ACCEPTED => (resp.json::<Value>().await.unwrap_or_default(), Some("pending")),
            _ => (super::read_poll_json(resp, "xAI").await?, None),
        };

        let clip = job["video"]["url"].as_str().filter(|url| !url.is_empty());
        let withheld = job["video"]["respect_moderation"] == false;
        let (status, error) = match job["status"].as_str().or(unnamed) {
            Some("pending") => (GenerationStatus::Processing, None),
            // "the video did not pass moderation and no URL is returned"
            Some("done") if withheld => (GenerationStatus::Failed, Some("xAI's moderation withheld the video it made".to_string())),
            Some("done") if clip.is_none() => (GenerationStatus::Failed, Some("xAI reported done without a video".to_string())),
            Some("done") => (GenerationStatus::Completed, None),
            Some("failed") => (GenerationStatus::Failed, Some(failure(&job["error"]))),
            Some("expired") => (GenerationStatus::Failed, Some("xAI let the job expire before its video was collected".to_string())),
            other => return Ok(super::unknown_state("xAI", other)),
        };
        Ok(VideoGenerationPollResult {
            status,
            progress: match job["progress"].as_f64() {
                _ if status.is_terminal() => 100,
                Some(percent) => percent.clamp(0.0, 99.0) as u8,
                None => 50,
            },
            video_url: clip.filter(|_| status == GenerationStatus::Completed).map(String::from),
            video_data: None,
            content_type: Some("video/mp4".into()),
            error,
            // What xAI charged, for the logs: the row priced the request.
            metadata: HashMap::from([("xai_usage".to_string(), job["usage"].clone())]),
        })
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &VideoGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, Some(json!({ "model": model.id }))))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}

/// Why a job failed, in xAI's words: `error: {code, message}`.
/// @see <https://docs.grok.com/openapi.json> (VideoError, 2026-12-23)
fn failure(error: &Value) -> String {
    match (error["code"].as_str(), error["message"].as_str().filter(|m| !m.is_empty())) {
        (Some(code), Some(message)) => format!("xAI could not make the video ({code}): {message}"),
        (None, Some(message)) => format!("xAI could not make the video: {message}"),
        (Some(code), None) => format!("xAI could not make the video ({code})"),
        (None, None) => "xAI could not make the video, and gave no reason".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm};
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const VIDEO_1_5: &str = "xai/grok-imagine-video-1.5";
    const LITE: &str = "xai/grok-imagine-video-1.5-lite";
    const VIDEO_1: &str = "xai/grok-imagine-video";

    type Images<'a> = &'a [(&'a str, Option<f64>)];

    fn ref_schema(id: &str) -> ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).unwrap_or_else(|| panic!("{id}")).clone()
    }

    fn make_provider(api_base: &str) -> XaiVideoProvider {
        let mut p = XaiVideoProvider::new();
        let mut cfg = ProviderInstanceConfig { api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("xai-key".to_string());
        p.configure(cfg);
        p
    }

    /// The request as the validator hands it on: `images` are (role, time_s).
    fn make_base(id: &str, images: Images) -> BaseGenerationRequest {
        serde_json::from_value(json!({
            "model": id, "prompt": "x",
            "reference_images": images
                .iter()
                .map(|(role, at)| json!({ "type": "base64", "value": "IMG", "role": role, "time_s": at }))
                .collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn make_extras(seconds: f64) -> VideoExtras {
        VideoExtras {
            source: None, direction: None, time_range: None, replace: None,
            duration_seconds: seconds, aspect_ratio: None, resolution: None, fps: None, extra: None,
            camera: None, audio: None, r#loop: None,
        }
    }

    /// The `i`th image's bytes: a PNG's first ones, `i` telling them apart.
    fn png(i: usize) -> String {
        B64.encode([0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, i as u8])
    }

    /// The `i`th image as xAI is sent it.
    fn image(i: usize) -> Value {
        json!({ "url": format!("data:image/png;base64,{}", png(i)) })
    }

    /// Images as the materializer hands them over, in order.
    fn materialized(images: Images) -> MaterializedRequest {
        MaterializedRequest {
            refs: images
                .iter()
                .enumerate()
                .map(|(i, (role, at))| MaterializedRef { role: (*role).into(), form: MaterializedRefForm::Base64(png(i)), time_s: *at })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// The body xAI is sent for `id`.
    async fn sent(id: &str, base: &BaseGenerationRequest, extras: &VideoExtras, images: Images<'_>) -> Value {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/videos/generations"))
            .and(header("authorization", "Bearer xai-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "job-1" })))
            .expect(1)
            .mount(&server)
            .await;
        let handle = make_provider(&server.uri())
            .generate(&ref_schema(id), base, extras, &materialized(images))
            .await
            .unwrap_or_else(|e| panic!("{id} {images:?}: {e:?}"));
        assert_eq!((handle.provider_job_id.as_str(), handle.provider.as_str(), handle.model.as_str()), ("job-1", "xai", id));
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap()
    }

    /// The words a request is refused with, at the quote and at submit alike,
    /// before xAI is called.
    async fn refused(id: &str, base: &BaseGenerationRequest, extras: &VideoExtras, images: Images<'_>) -> String {
        let server = MockServer::start().await;
        let provider = make_provider(&server.uri());
        let schema = ref_schema(id);
        let roles: Vec<&str> = images.iter().map(|(role, _)| *role).collect();
        let quoted = provider.preflight(&schema, base, extras, &roles).expect_err("the quote takes it");
        let submitted = provider.generate(&schema, base, extras, &materialized(images)).await.expect_err("the submit takes it");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
        match (quoted, submitted) {
            (ProviderError::InvalidRequest(q), ProviderError::InvalidRequest(s)) if q == s => q,
            other => panic!("refused in different words: {other:?}"),
        }
    }

    /// Text to video: the model, the prompt, whole seconds and the resolution,
    /// always named, so the clip is the one that was priced ("Set `duration`
    /// from 1 to 15 seconds; the default is 8", "`480p` … (default)").
    /// `generate_audio` only when asked ("Generated videos include an audio
    /// track by default … Pass `generate_audio=False` to request a silent
    /// video").
    /// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
    /// @see <https://docs.grok.com/openapi.json> (GenerateVideoRequest, 2026-12-23)
    #[tokio::test]
    async fn text_to_video_sends_xais_own_fields() {
        for (id, model) in [(VIDEO_1_5, "grok-imagine-video-1.5"), (LITE, "grok-imagine-video-1.5-lite"), (VIDEO_1, "grok-imagine-video")] {
            let mut extras = make_extras(8.0);
            assert_eq!(
                sent(id, &make_base(id, &[]), &extras, &[]).await,
                json!({ "model": model, "prompt": "x", "duration": 8, "resolution": "480p" })
            );
            extras.duration_seconds = 15.0;
            extras.resolution = Some("720p".into());
            extras.aspect_ratio = Some("21:9".into());
            extras.audio = Some(false);
            extras.extra = Some(json!({ "user": "end-user-7" }));
            assert_eq!(
                sent(id, &make_base(id, &[]), &extras, &[]).await,
                json!({
                    "model": model, "prompt": "x", "duration": 15, "resolution": "720p", "aspect_ratio": "21:9", "generate_audio": false,
                    "user": "end-user-7",
                })
            );
        }
    }

    /// "Sending `image` alone is image-to-video": the clip starts on it, on
    /// every model, and "the model generates a video from the image alone" when
    /// there is no prompt, which is then not sent.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/image-to-video.md> (2026-12-23)
    /// @see <https://docs.grok.com/openapi.json> (GenerateVideoRequest.prompt, 2026-12-23)
    #[tokio::test]
    async fn a_first_frame_starts_the_clip_with_or_without_a_prompt() {
        for id in [VIDEO_1_5, LITE, VIDEO_1] {
            let images = [("first_frame", None)];
            let mut base = make_base(id, &images);
            let body = sent(id, &base, &make_extras(8.0), &images).await;
            assert_eq!((&body["image"], body["prompt"].as_str()), (&image(0), Some("x")), "{id}: {body}");
            assert!(body.get("reference_images").is_none() && body.get("last_frame").is_none(), "{id}: {body}");
            base.prompt = " ".into();
            let body = sent(id, &base, &make_extras(8.0), &images).await;
            assert!(body.get("prompt").is_none(), "{id}: {body}");
        }
    }

    /// An edit and an extension each go to their own endpoint, on the one model
    /// that does both, with the clip inline. An edit names no length, ratio or
    /// resolution ("Not supported"); an extension names the seconds it adds.
    /// What only the clip says is refused before xAI is called.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/editing.md> (2026-12-23)
    /// @see <https://docs.grok.com/developers/model-capabilities/video/extension.md> (2026-12-23)
    #[tokio::test]
    async fn a_clip_is_edited_or_extended_at_its_own_endpoint() {
        let clip = |bytes: Vec<u8>, content_type: &str| crate::providers::VideoSource {
            bytes: bytes.into(), content_type: content_type.into(), duration_s: 6.4, fps: Some(24.0), width: Some(854), height: Some(480), vendor_job_id: None,
        };
        let on = |seconds: f64, source| VideoExtras { source: Some(source), ..make_extras(seconds) };
        for (id, at, seconds, extra, body) in [
            ("xai/grok-imagine-edit-video", "/videos/edits", 6.4, json!({ "user": "end-user-7", "video": "other" }), json!({ "user": "end-user-7" })),
            ("xai/grok-imagine-extend-video", "/videos/extensions", 10.0, Value::Null, json!({ "duration": 10 })),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path(at))
                .and(header("authorization", "Bearer xai-key"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "job-1" })))
                .expect(1)
                .mount(&server)
                .await;
            let mut extras = on(seconds, clip(b"MP4".to_vec(), "video/mp4"));
            extras.extra = Some(extra).filter(|e| !e.is_null());
            let handle = make_provider(&server.uri()).generate(&ref_schema(id), &make_base(id, &[]), &extras, &materialized(&[])).await.expect(id);
            assert_eq!((handle.provider_job_id.as_str(), handle.model.as_str()), ("job-1", id));
            let mut want = json!({ "model": "grok-imagine-video", "prompt": "x", "video": { "url": "data:video/mp4;base64,TVA0" } });
            want.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
            assert_eq!(serde_json::from_slice::<Value>(&server.received_requests().await.unwrap()[0].body).unwrap(), want, "{id}");

            for (extras, says) in [
                (make_extras(5.0), "needs a source_video to work on"),
                (on(5.0, clip(b"MOV".to_vec(), "video/quicktime")), "takes an MP4 source, not video/quicktime"),
                (on(5.0, clip(vec![0; CLIP_BYTES + 1], "video/mp4")), "takes a source of at most 50 MB; this one is 51 MB"),
            ] {
                let err = make_provider("http://127.0.0.1:9").generate(&ref_schema(id), &make_base(id, &[]), &extras, &materialized(&[])).await.expect_err(says);
                assert!(matches!(&err, ProviderError::InvalidRequest(why) if why == &format!("{id}: {says}")), "{err:?}");
            }
        }
    }

    /// Reference images go in the caller's order, which the prompt counts
    /// them by: "Refer to reference images in the prompt by their position in
    /// the list, starting at `<IMAGE_0>`". On 1.5 a first frame may go with
    /// them ("If you also set `image` to pin the first frame, it takes
    /// `<IMAGE_0>`"), and the ratio is sent, as in every reference-to-video
    /// example.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
    #[tokio::test]
    async fn references_keep_their_order_and_go_beside_a_first_frame_on_1_5() {
        let images = [("reference", None), ("reference", None)];
        let body = sent(VIDEO_1, &make_base(VIDEO_1, &images), &make_extras(10.0), &images).await;
        assert_eq!(body["reference_images"], json!([image(0), image(1)]), "{body}");
        assert!(body.get("image").is_none(), "{body}");
        let images = [("reference", None), ("first_frame", None), ("reference", None)];
        let mut extras = make_extras(15.0);
        extras.resolution = Some("720p".into());
        extras.aspect_ratio = Some("9:16".into());
        let body = sent(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &extras, &images).await;
        assert_eq!((&body["image"], &body["reference_images"]), (&image(1), &json!([image(0), image(2)])), "{body}");
        assert_eq!((body["duration"].as_u64(), body["aspect_ratio"].as_str()), (Some(15), Some("9:16")), "{body}");
    }

    /// `last_frame` "pins the exact last frame of the clip", alone or after a
    /// first; `keyframes` "pins images at chosen moments inside the clip", each
    /// `{image, timestamp_s}`, "greater than 0 and less than `duration`". The
    /// clip's two ends "keep their own fields", so a keyframe at 0 s is sent as
    /// the first frame and one at the clip's length as the last.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
    #[tokio::test]
    async fn pinned_images_go_to_the_field_for_their_time() {
        let at = |s: f64| ("keyframe", Some(s));
        for (images, first, last, keyframes) in [
            (vec![("last_frame", None)], None, Some(0), json!(null)),
            (vec![("last_frame", None), ("first_frame", None)], Some(1), Some(0), json!(null)),
            (vec![at(2.0), at(4.5)], None, None, json!([{ "image": image(0), "timestamp_s": 2.0 }, { "image": image(1), "timestamp_s": 4.5 }])),
            (
                vec![("first_frame", None), at(4.0), ("last_frame", None)],
                Some(0),
                Some(2),
                json!([{ "image": image(1), "timestamp_s": 4.0 }]),
            ),
            (vec![at(0.0), at(4.0), at(8.0)], Some(0), Some(2), json!([{ "image": image(1), "timestamp_s": 4.0 }])),
        ] {
            let body = sent(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &make_extras(8.0), &images).await;
            let field = |i: Option<usize>| i.map_or(Value::Null, image);
            assert_eq!((&body["image"], &body["last_frame"], &body["keyframes"]), (&field(first), &field(last), &keyframes), "{images:?}: {body}");
        }
    }

    /// "Anchors snap to a 1/3-second grid. Two keyframes that round to the same
    /// slot are rejected, so keep them at least 1/3 s apart.", the clip's ends
    /// included.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
    #[tokio::test]
    async fn images_pinned_closer_than_a_third_of_a_second_are_refused() {
        let at = |s: f64| ("keyframe", Some(s));
        for (images, a, b) in [
            (vec![at(2.0), at(2.3)], "2", "2.3"),
            (vec![("first_frame", None), at(0.0)], "0", "0"),
            (vec![at(7.8), ("last_frame", None)], "7.8", "8"),
        ] {
            assert_eq!(
                refused(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &make_extras(8.0), &images).await,
                format!("xai/grok-imagine-video-1.5: images are pinned at {a} s and {b} s; keep them at least 1/3 s apart"),
            );
        }
        let apart = [at(2.0), at(2.0 + 1.0 / 3.0)];
        sent(VIDEO_1_5, &make_base(VIDEO_1_5, &apart), &make_extras(8.0), &apart).await;
    }

    /// Reference-to-video, which references, voices, a last frame or a
    /// keyframe all make it, goes "Up to **720p**"; 1080p is for a prompt or a
    /// first frame alone. On `grok-imagine-video` it runs "up to **10 seconds**".
    /// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
    #[tokio::test]
    async fn a_guided_clip_is_720p_at_most_and_ten_seconds_on_the_first_model() {
        let mut full_hd = make_extras(8.0);
        full_hd.resolution = Some("1080p".into());
        for images in [vec![("reference", None)], vec![("last_frame", None)], vec![("keyframe", Some(4.0))], vec![("first_frame", None), ("reference", None)]] {
            assert_eq!(
                refused(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &full_hd, &images).await,
                "xai/grok-imagine-video-1.5: makes at most 720p with reference images, voices, a last frame or keyframes",
                "{images:?}"
            );
        }
        for images in [vec![], vec![("first_frame", None)], vec![("keyframe", Some(0.0))]] {
            assert_eq!(sent(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &full_hd, &images).await["resolution"], "1080p", "{images:?}");
        }
        full_hd.extra = Some(json!({ "reference_audios": [{ "voice_id": "eve" }] }));
        assert!(refused(VIDEO_1_5, &make_base(VIDEO_1_5, &[]), &full_hd, &[]).await.contains("at most 720p"));

        let guided = [("reference", None)];
        assert_eq!(
            refused(VIDEO_1, &make_base(VIDEO_1, &guided), &make_extras(11.0), &guided).await,
            "xai/grok-imagine-video: makes at most 10 s with reference images"
        );
        sent(VIDEO_1, &make_base(VIDEO_1, &guided), &make_extras(10.0), &guided).await;
        sent(VIDEO_1_5, &make_base(VIDEO_1_5, &guided), &make_extras(15.0), &guided).await;
    }

    /// "Image-to-video output always matches the input image's aspect ratio;
    /// `aspect_ratio` is ignored.": the validator drops or refuses the ratio
    /// beside a `first_frame`, and a keyframe at 0 s is the same request.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
    #[tokio::test]
    async fn a_clip_from_one_image_takes_no_ratio() {
        let mut extras = make_extras(8.0);
        extras.aspect_ratio = Some("1:1".into());
        for images in [[("first_frame", None)], [("keyframe", Some(0.0))]] {
            assert_eq!(
                refused(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &extras, &images).await,
                "xai/grok-imagine-video-1.5: the clip takes its first frame's shape: send no aspect_ratio"
            );
        }
        let images = [("first_frame", None), ("last_frame", None)];
        assert_eq!(sent(VIDEO_1_5, &make_base(VIDEO_1_5, &images), &extras, &images).await["aspect_ratio"], "1:1");
    }

    /// `reference_audios`: "up to **3** preset voices", each `{"voice_id":
    /// "eve"}`. A clip of the caller's own (`url`) is for "trusted partners", and
    /// only "Audio input (preset voices) is free", so it is refused.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md> (2026-12-23)
    /// @see <https://docs.grok.com/developers/models/grok-imagine-video-1.5> (2026-12-23)
    #[tokio::test]
    async fn voices_are_xais_presets_three_at_most() {
        let voices = json!([{ "voice_id": "eve" }, { "voice_id": "leo" }]);
        let mut extras = make_extras(8.0);
        extras.extra = Some(json!({ "reference_audios": voices }));
        assert_eq!(sent(VIDEO_1_5, &make_base(VIDEO_1_5, &[]), &extras, &[]).await["reference_audios"], voices);
        for none in [json!(null), json!([])] {
            extras.extra = Some(json!({ "reference_audios": none }));
            assert!(sent(VIDEO_1_5, &make_base(VIDEO_1_5, &[]), &extras, &[]).await.get("reference_audios").is_none());
        }
        for wrong in [
            json!("eve"),
            json!(["eve"]),
            json!([{ "voice_id": "" }]),
            json!([{ "url": "https://x/a.wav" }]),
            json!([{ "voice_id": "eve", "url": "https://x/a.wav" }]),
            json!([{ "voice_id": "a" }, { "voice_id": "b" }, { "voice_id": "c" }, { "voice_id": "d" }]),
        ] {
            extras.extra = Some(json!({ "reference_audios": wrong }));
            assert_eq!(
                refused(VIDEO_1_5, &make_base(VIDEO_1_5, &[]), &extras, &[]).await,
                "xai/grok-imagine-video-1.5: reference_audios is a list of up to 3 of xAI's preset voices, each {\"voice_id\": \"eve\"}",
                "{wrong}"
            );
        }
    }

    /// Only a pinned frame does without a prompt: the API reference calls it
    /// "Required for text-to-video (T2V) and reference-to-video (R2V)", though
    /// the guide has it optional with `reference_images` too.
    /// @see <https://docs.grok.com/openapi.json> (GenerateVideoRequest.prompt, 2026-12-23)
    /// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
    #[tokio::test]
    async fn a_clip_with_no_frame_needs_a_prompt() {
        for images in [vec![], vec![("reference", None)]] {
            let mut base = make_base(VIDEO_1_5, &images);
            base.prompt = String::new();
            assert_eq!(
                refused(VIDEO_1_5, &base, &make_extras(8.0), &images).await,
                "xai/grok-imagine-video-1.5: needs a prompt, or a frame to start from"
            );
        }
    }

    /// `extra` can't replace a field litegen sets, nor say where xAI puts the
    /// clip (`output`, `storage_options`).
    /// @see <https://docs.grok.com/openapi.json> (GenerateVideoRequest, 2026-12-23)
    #[tokio::test]
    async fn extra_replaces_nothing_litegen_sets() {
        let mut extras = make_extras(8.0);
        extras.audio = Some(true);
        extras.extra = Some(json!({
            "model": "dearer", "prompt": "other", "duration": 15, "seconds": 15, "resolution": "1080p", "aspect_ratio": "1:1",
            "image": { "url": "https://x" }, "input_reference": { "url": "https://x" }, "last_frame": { "url": "https://x" }, "keyframes": [],
            "reference_images": [], "generate_audio": false, "output": { "upload_url": "https://x" },
            "storage_options": { "filename": "a.mp4", "public_url": true }, "user": "u",
        }));
        assert_eq!(
            sent(VIDEO_1_5, &make_base(VIDEO_1_5, &[]), &extras, &[]).await,
            json!({ "model": "grok-imagine-video-1.5", "prompt": "x", "duration": 8, "resolution": "480p", "generate_audio": true, "user": "u" })
        );
    }

    /// A submit that timed out may be running, and billing: never sent again.
    /// xAI's refusal is its answer, in its words; an answer naming no job can't
    /// be polled, and may have made one.
    #[tokio::test]
    async fn a_submit_is_sent_again_only_when_it_was_turned_away() {
        let submit = |answer: ResponseTemplate| async move {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let mut p = make_provider(&server.uri());
            p.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(500)).build().unwrap();
            p.generate(&ref_schema(VIDEO_1_5), &make_base(VIDEO_1_5, &[]), &make_extras(8.0), &materialized(&[])).await.expect_err("an error")
        };
        let slow = ResponseTemplate::new(200).set_body_json(json!({ "request_id": "job-1" })).set_delay(std::time::Duration::from_secs(5));
        assert!(!submit(slow).await.is_retryable());
        let invalid = submit(ResponseTemplate::new(422).set_body_json(json!({ "code": "invalid-argument", "error": "duration too long" }))).await;
        assert!(!invalid.is_retryable() && invalid.to_string().contains("duration too long"), "{invalid:?}");
        assert!(submit(ResponseTemplate::new(503).set_body_string("<html>busy</html>")).await.is_retryable());
        let limited = submit(ResponseTemplate::new(429).insert_header("retry-after", "3").set_body_json(json!({ "code": "slow_down" }))).await;
        assert!(matches!(limited, ProviderError::RateLimited { retry_after_ms: 3000, .. }), "{limited:?}");
        for nameless in [json!({}), json!({ "request_id": "" })] {
            let err = submit(ResponseTemplate::new(200).set_body_json(nameless)).await;
            assert!(matches!(&err, ProviderError::RequestFailed { retryable: false, message, .. } if message.contains("no request_id")), "{err:?}");
        }
    }

    /// The key comes from the operator's pool when there is one, on the submit
    /// and on the poll.
    #[tokio::test]
    async fn a_pooled_key_is_the_bearer_key() {
        let server = MockServer::start().await;
        for (verb, at, body) in [
            ("POST", "/videos/generations", json!({ "request_id": "job-1" })),
            ("GET", "/videos/job-1", json!({ "status": "pending", "progress": 3 })),
        ] {
            Mock::given(method(verb))
                .and(path(at))
                .and(header("authorization", "Bearer pooled"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .expect(1)
                .mount(&server)
                .await;
        }
        let mut p = XaiVideoProvider::new();
        assert!(!p.is_configured());
        assert_eq!(p.api_base(), "https://api.grok.com/v1");
        p.configure(
            ProviderInstanceConfig { api_base: Some(server.uri()), ..Default::default() }
                .with_credentials(ProviderCredentials::from_json(&json!({ "api_keys": [{ "key": "pooled" }] }))),
        );
        assert!(p.is_configured());
        let handle = p.generate(&ref_schema(LITE), &make_base(LITE, &[]), &make_extras(8.0), &materialized(&[])).await.expect("submit");
        assert_eq!(p.poll_status(&handle).await.expect("poll").status, GenerationStatus::Processing);
    }

    // ─── Polling ────────────────────────────────────────────────────────────

    /// Poll job-1 once, from a handle rebuilt out of the row as the poller does.
    async fn poll(answer: ResponseTemplate) -> Result<VideoGenerationPollResult, ProviderError> {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/videos/job-1")).and(header("authorization", "Bearer xai-key")).respond_with(answer).mount(&server).await;
        let handle = VideoGenerationHandle { provider_job_id: "job-1".into(), provider: "xai".into(), model: VIDEO_1_5.into() };
        make_provider(&server.uri()).poll_status(&handle).await
    }

    fn says(status: u16, body: Value) -> ResponseTemplate {
        ResponseTemplate::new(status).set_body_json(body)
    }

    /// `pending`, "Video is still being generated", with "Approximate completion
    /// percentage … (0-100)". xAI answers it as HTTP 202, and "Pending requests
    /// answer 202, with or without a JSON body."
    /// @see <https://docs.grok.com/openapi.json> (GET /v1/videos/{request_id}, VideoResponse.progress, 2026-12-23)
    /// @see <https://raw.githubusercontent.com/xai-org/xai-sdk-ts/main/src/resources/videos.ts> (0.2.17, 2026-12-23)
    #[tokio::test]
    async fn a_pending_job_is_still_running_with_or_without_a_body() {
        for (answer, progress) in [
            (says(202, json!({ "status": "pending", "progress": 42 })), 42),
            (says(202, json!({ "progress": 7 })), 7),
            (ResponseTemplate::new(202), 50),
            (says(200, json!({ "status": "pending", "progress": 100 })), 99),
        ] {
            let p = poll(answer).await.expect("pending");
            assert_eq!((p.status, p.progress), (GenerationStatus::Processing, progress), "{p:?}");
            assert!(p.error.is_none() && p.video_url.is_none(), "{p:?}");
        }
    }

    /// `done` names the clip, a link anyone can fetch ("Videos are returned as
    /// temporary URLs"), and what it cost. "If `video.respect_moderation` is
    /// `false`, the video did not pass moderation and no URL is returned": a
    /// clip that can't be delivered is a failed one.
    /// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
    /// @see <https://docs.grok.com/developers/sdk/typescript/images-and-video.md> (2026-12-23)
    #[tokio::test]
    async fn a_finished_job_hands_over_its_clip_or_says_why_it_cant() {
        let url = "https://vidgen.x.ai/xai-vidgen-bucket/xai-video-job-1.mp4";
        let done = poll(says(
            200,
            json!({
                "status": "done", "progress": 100, "model": "grok-imagine-video-1.5",
                "video": { "url": url, "duration": 8, "respect_moderation": true }, "usage": { "cost_in_usd_ticks": 6_400_000_000_i64 },
            }),
        ))
        .await
        .unwrap();
        assert_eq!((done.status, done.progress, done.video_url.as_deref()), (GenerationStatus::Completed, 100, Some(url)));
        assert_eq!((done.content_type.as_deref(), done.error), (Some("video/mp4"), None));
        assert_eq!(done.metadata["xai_usage"]["cost_in_usd_ticks"], 6_400_000_000_i64);

        let withheld = poll(says(200, json!({ "status": "done", "video": { "url": "", "duration": 8, "respect_moderation": false } }))).await.unwrap();
        assert_eq!((withheld.status, withheld.progress, withheld.video_url), (GenerationStatus::Failed, 100, None));
        assert!(withheld.error.unwrap().contains("moderation"));
        let empty = poll(says(200, json!({ "status": "done", "video": null }))).await.unwrap();
        assert_eq!((empty.status, empty.video_url), (GenerationStatus::Failed, None));
        assert!(empty.error.unwrap().contains("without a video"));
    }

    /// "Both successful and failed completions return HTTP 200": `failed`
    /// carries `error: {code, message}`, and `expired` (the SDK's fourth
    /// status) is an ending too. A status xAI doesn't document ends the job by
    /// name.
    /// @see <https://docs.grok.com/openapi.json> (GET /v1/videos/{request_id}, VideoError, 2026-12-23)
    /// @see <https://docs.grok.com/developers/model-capabilities/video/generation.md> (2026-12-23)
    #[tokio::test]
    async fn a_job_that_ended_without_a_clip_says_why() {
        for (body, words) in [
            (
                json!({ "status": "failed", "error": { "code": "invalid_argument", "message": "Prompt cannot be empty. Please provide a prompt." } }),
                "xAI could not make the video (invalid_argument): Prompt cannot be empty. Please provide a prompt.",
            ),
            (json!({ "status": "failed" }), "xAI could not make the video, and gave no reason"),
            (json!({ "status": "expired" }), "xAI let the job expire before its video was collected"),
        ] {
            let p = poll(says(200, body.clone())).await.unwrap();
            assert_eq!((p.status, p.progress, p.error.as_deref()), (GenerationStatus::Failed, 100, Some(words)), "{body}");
        }
        for (body, names) in [(json!({ "status": "upscaling" }), "upscaling"), (json!({}), "without a job status")] {
            let p = poll(says(200, body.clone())).await.unwrap();
            assert_eq!(p.status, GenerationStatus::Failed, "{body}");
            assert!(p.error.as_deref().unwrap().contains(names), "{p:?}");
        }
    }

    /// An outage or a rate limit is asked again; a refused key ("400 … an
    /// invalid API key is provided") or a job xAI no longer has ("404 … No
    /// deferred video could be found with the given request_id") is not.
    /// @see <https://docs.grok.com/openapi.json> (GET /v1/videos/{request_id}, 2026-12-23)
    #[tokio::test]
    async fn an_outage_is_asked_again_and_a_refusal_is_not() {
        for (http, again) in [(503, true), (500, true), (429, true), (400, false), (401, false), (404, false)] {
            match poll(says(http, json!({ "code": "x", "error": "why" }))).await {
                Err(ProviderError::RequestFailed { retryable, status_code, message, .. }) => {
                    assert_eq!((retryable, status_code), (again, Some(http)), "HTTP {http}");
                    assert!(message.contains("why"), "{message}");
                }
                other => panic!("HTTP {http}: {other:?}"),
            }
        }
        assert!(poll(ResponseTemplate::new(200).set_body_string("<html>")).await.is_err(), "a page is no answer");
    }
}
