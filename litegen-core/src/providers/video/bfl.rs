use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::image::bfl::{ending_message, read_poll, BflProvider, ENDINGS, KEY_QUESTION, RUNNING};
use crate::providers::{
    build_cost_estimate, ApiKeyPool, BaseGenerationRequest, KeyCheck, ProviderError, ProviderInstanceConfig, VideoExtras,
    VideoGenerationHandle, VideoGenerationPollResult, VideoProvider,
};
use crate::proxy::materializer::{base64_data_uri, MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::types::*;

/// BFL's video endpoints, one path per model.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Endpoint {
    /// `POST /v1/flux-3.1-video`: `start_frame` or `references`, and a `mode`
    /// that trades speed for quality.
    /// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3-1.md> (2026-12-23)
    Flux31,
    /// `POST /v1/flux-3-video`: a `mode` that names the task, and `keyframes`.
    /// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3.md> (2026-12-23)
    Flux3,
    /// The same path, continuing a clip (litegen's `extend`): `mode: "v2v"`
    /// with `start_video`.
    Flux3Extend,
    /// `POST /v1/flux-tools/video-edit-v1`: a `video`, a `prompt` and nothing
    /// that would change the clip's length or shape, which "come from the
    /// source".
    /// @see <https://docs.bfl.ml/flux_tools/flux_video_edit.md> (2026-12-23)
    VideoEdit,
}

impl Endpoint {
    /// The endpoint a catalog model is, with its path segment.
    fn of(model_id: &str) -> Option<(Self, &'static str)> {
        match model_id.strip_prefix("bfl/").unwrap_or(model_id) {
            "flux-3.1-video" => Some((Self::Flux31, "flux-3.1-video")),
            "flux-3-video" => Some((Self::Flux3, "flux-3-video")),
            "flux-3-extend-video" => Some((Self::Flux3Extend, "flux-3-video")),
            "flux-3-edit-video" => Some((Self::VideoEdit, "flux-tools/video-edit-v1")),
            _ => None,
        }
    }

    /// Whether litegen sets `field` itself, so `extra` can't: every field the
    /// request's own params, prompt and images fill. `mode` is one of FLUX
    /// 3.1's extras, and FLUX 3's word for what the images are for.
    fn owns(self, field: &str) -> bool {
        match field {
            "prompt" | "duration" | "resolution" | "aspect_ratio" => true,
            "start_frame" | "references" => self == Self::Flux31,
            "mode" | "keyframes" | "start_video" | "draft_cache" | "generate_audio" => self != Self::Flux31,
            "video" => self == Self::VideoEdit,
            _ => false,
        }
    }
}

/// Where a request's images go.
enum Media {
    /// Text to video.
    None,
    /// One first frame: FLUX 3.1's `start_frame`, FLUX 3's one image that
    /// "starts the video".
    Start,
    /// FLUX 3: "two start and end it".
    StartEnd,
    /// FLUX 3: "`[seconds, image]` pairs in time order"; the second each image
    /// goes at, in the request's order.
    Pinned(Vec<f64>),
    /// FLUX 3.1: `references`, in the request's order.
    References,
}

/// The largest clip BFL continues: "mp4 as a public URL or base64, ≤ 50 MB".
/// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23)
const SOURCE_BYTES: usize = 50_000_000;

/// FLUX 3's frame rate: "Every mode outputs 24 fps at `hd`, `fhd`, `qhd`, or
/// `uhd`".
/// @see <https://docs.bfl.ml/flux_3/flux3_overview.md> (2026-12-23)
const FPS: f64 = 24.0;

/// Black Forest Labs (FLUX) direct video provider: FLUX 3.1 Video and FLUX 3
/// Video.
///
/// A job as BFL's images are ([`BflProvider`]): `POST /v1/{model}` answers
/// `{id, polling_url}`; the polling URL is asked with the key until `status`
/// is `Ready`, and `result.sample` is then a signed MP4 URL, fetched without
/// it. Authenticated with the `x-key` header.
///
/// @see <https://docs.bfl.ml/flux_3_1/flux31_video_overview.md> (2026-12-23)
/// @see <https://docs.bfl.ml/flux_3/flux3_video.md> (2026-12-23) — submit and poll
pub struct BflVideoProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

impl BflVideoProvider {
    /// The client for BFL's API, carrying the operator's `extra_headers`.
    fn api_client(extra_headers: &HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(180), extra_headers)
    }

    pub fn new() -> Self {
        Self { config: None, key_pool: None, auth: AuthSpec::raw_header("x-key"), client: Self::api_client(&Default::default()) }
    }

    fn api_base(&self) -> &str {
        self.config.as_ref().and_then(|c| c.api_base.as_deref()).unwrap_or("https://api.bfl.ai")
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self.config.as_ref().map(|c| c.credentials.clone()).ok_or_else(|| ProviderError::NotConfigured("bfl".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    /// Where the request's images go, or why BFL can't make the clip. One
    /// copy: the `preflight` the quote runs and the submit both ask it, so a
    /// request is refused at both or at neither, in the same words.
    /// `keyframe_times` are the keyframes' `time_s`, in the order the request
    /// lists them.
    fn route(model: &str, endpoint: Endpoint, extras: &VideoExtras, roles: &[&str], keyframe_times: &[Option<f64>]) -> Result<Media, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{model}: {why}")));
        let (first, last) = (roles.contains(&"first_frame"), roles.contains(&"last_frame"));
        if endpoint == Endpoint::Flux31 {
            // "Cannot be sent together with `start_frame`." The row's
            // `not_with` says it first.
            return match (first, roles.contains(&"reference")) {
                (true, true) => refuse("FLUX 3.1 Video takes a first frame or references, not both".into()),
                (true, false) => Ok(Media::Start),
                (false, true) => Ok(Media::References),
                (false, false) => Ok(Media::None),
            };
        }
        // "Drafts always render at `hd`: sending `draft: true` with any other
        // resolution is rejected."
        // @see https://docs.bfl.ml/flux_3/flux3_video.md (2026-12-23)
        let draft = extras.extra.as_ref().is_some_and(|e| e["draft"] == true);
        if let Some(resolution) = extras.resolution.as_deref().filter(|r| draft && *r != "hd") {
            return refuse(format!("a draft renders at hd only, not {resolution}"));
        }
        match (roles.contains(&"keyframe"), first, last) {
            (false, false, false) => return Ok(Media::None),
            (false, true, false) => return Ok(Media::Start),
            (false, true, true) => return Ok(Media::StartEnd),
            // A last frame alone, or keyframes: only a pair says when.
            _ => {}
        }
        let mut times = keyframe_times.iter();
        let mut at = Vec::with_capacity(roles.len());
        for role in roles {
            at.push(match *role {
                "first_frame" => 0.0,
                "last_frame" => extras.duration_seconds,
                // The validator keeps each time within the clip.
                _ => match times.next().copied().flatten() {
                    Some(t) => t.max(0.0),
                    None => return refuse("every keyframe needs time_s".into()),
                },
            });
        }
        // "each image becomes the frame at that second": one image a frame.
        let mut frames: Vec<u64> = at.iter().map(|s| (s * FPS).round() as u64).collect();
        frames.sort_unstable();
        if let Some(w) = frames.windows(2).find(|w| w[0] == w[1]) {
            return refuse(format!("two images fall on frame {} at {FPS} fps", w[0]));
        }
        Ok(Media::Pinned(at))
    }

    /// The clip an operation works on, as the data URI BFL's own example
    /// sends: a clip litegen stores isn't reachable from BFL in every
    /// deployment. What BFL wouldn't take is refused here, before any call:
    /// only the bytes say what it is.
    /// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23)
    fn source_uri(model: &str, extras: &VideoExtras) -> Result<String, ProviderError> {
        use base64::Engine;
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{model}: {why}")));
        let Some(source) = extras.source.as_ref() else {
            return refuse("needs a source_video to work on".into());
        };
        if !source.content_type.starts_with("video/mp4") {
            return refuse(format!("BFL takes an MP4, not {}", source.content_type));
        }
        if source.bytes.len() > SOURCE_BYTES {
            let mb = source.bytes.len().div_ceil(1_000_000);
            return refuse(format!("BFL takes a source of at most {} MB; this one is {mb} MB", SOURCE_BYTES / 1_000_000));
        }
        Ok(format!("data:video/mp4;base64,{}", base64::engine::general_purpose::STANDARD.encode(&source.bytes)))
    }

    /// An image as BFL takes one: "an http(s) URL or base64", as the data URI
    /// its examples send.
    fn image(r: &MaterializedRef) -> Option<String> {
        match &r.form {
            MaterializedRefForm::Url(u) => Some(u.clone()),
            MaterializedRefForm::Base64(b64) => Some(base64_data_uri(b64, Some("image/png"))),
            _ => None,
        }
    }

    /// The images as the endpoint's own fields.
    fn write_media(body: &mut Value, endpoint: Endpoint, media: &Media, refs: &[MaterializedRef]) {
        let of = |role: &str| refs.iter().filter(|r| r.role == role).find_map(Self::image);
        // "Each `/v1/flux-3-video` request names a `mode`." FLUX 3.1's is a speed.
        let mode = match (endpoint, media) {
            (Endpoint::Flux31 | Endpoint::VideoEdit, _) => None,
            (Endpoint::Flux3Extend, _) => Some("v2v"),
            (Endpoint::Flux3, Media::None) => Some("t2v"),
            (Endpoint::Flux3, _) => Some("i2v"),
        };
        if let Some(mode) = mode {
            body["mode"] = json!(mode);
        }
        match media {
            Media::None => {}
            Media::Start if endpoint == Endpoint::Flux31 => body["start_frame"] = json!(of("first_frame")),
            Media::Start => body["keyframes"] = json!(of("first_frame")),
            Media::StartEnd => body["keyframes"] = json!([of("first_frame"), of("last_frame")]),
            Media::Pinned(at) => {
                let mut pairs: Vec<(f64, String)> = refs.iter().zip(at).filter_map(|(r, s)| Some((*s, Self::image(r)?))).collect();
                pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
                body["keyframes"] = json!(pairs);
            }
            Media::References => {
                body["references"] = refs
                    .iter()
                    .filter_map(|r| match &r.form {
                        MaterializedRefForm::Url(u) => Some(json!({ "type": "image", "url": u })),
                        _ => Self::image(r).map(|image| json!({ "type": "image", "base64": image })),
                    })
                    .collect();
            }
        }
    }
}

impl Default for BflVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for BflVideoProvider {
    fn name(&self) -> &str {
        "bfl"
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

    /// What BFL can't make, refused before anything is quoted, reserved or
    /// sent: [`BflVideoProvider::route`], which the submit asks too. An id
    /// with no endpoint is the submit's `ModelNotSupported`, not this.
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some((endpoint, _)) = Endpoint::of(&model.id) else { return Ok(()) };
        let times: Vec<Option<f64>> =
            base.reference_images.iter().filter(|r| r.role.as_deref() == Some("keyframe")).map(|r| r.time_s).collect();
        Self::route(&model.id, endpoint, extras, roles, &times).map(drop)
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let creds = self.creds()?;
        let (endpoint, native) =
            Endpoint::of(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "bfl".into() })?;
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        let times: Vec<Option<f64>> = materialized.refs.iter().filter(|r| r.role == "keyframe").map(|r| r.time_s).collect();
        let media = Self::route(&model.id, endpoint, extras, &roles, &times)?;
        let source = match endpoint {
            Endpoint::Flux3Extend => Some(("start_video", Self::source_uri(&model.id, extras)?)),
            Endpoint::VideoEdit => Some(("video", Self::source_uri(&model.id, extras)?)),
            Endpoint::Flux31 | Endpoint::Flux3 => None,
        };
        let url = format!("{}/v1/{}", self.api_base(), crate::providers::wire_model(self.config.as_ref(), &model.id, native));

        let mut body = json!({ "prompt": base.prompt });
        // The length and the resolution are always named, the row's defaults
        // when the caller names none: the clip is the one that was priced, not
        // the length BFL's `auto` would pick. An edit has neither.
        if model.params.contains_key("duration_seconds") {
            // Whole seconds: every row's duration is `kind: int`.
            body["duration"] = json!(extras.duration_seconds as u64);
        }
        if let Some(resolution) = extras.resolution.as_deref().or_else(|| model.string_default("resolution")) {
            body["resolution"] = json!(resolution);
        }
        if let Some(ratio) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = json!(ratio);
        }
        Self::write_media(&mut body, endpoint, &media, &materialized.refs);
        if let Some((field, clip)) = source {
            body[field] = json!(clip);
        }
        match endpoint {
            // Priced by its mode, so named too; the caller's own replaces it.
            Endpoint::Flux31 => body["mode"] = json!("quality"),
            Endpoint::VideoEdit => {}
            // PixelGenie L10: audio on or off. FLUX 3.1 has no switch: "every
            // video renders with synchronized audio".
            Endpoint::Flux3 | Endpoint::Flux3Extend => {
                if let Some(audio) = extras.audio {
                    body["generate_audio"] = json!(audio);
                }
            }
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11).
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| endpoint.owns(k)) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let builder = crate::providers::auth::apply(
            &self.auth,
            &creds,
            self.client.post(&url).header("Content-Type", "application/json").json(&body),
        )?;
        let resp = crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("BFL video request failed: {e}"),
            status_code: e.status().map(|s| s.as_u16()),
            provider_error: None,
            // A call that timed out may still run, and bill: only a connection
            // that never opened is sent again.
            retryable: e.is_connect(),
        })?;
        let submit = crate::providers::read_vendor_json(resp, "BFL").await?;
        let id = submit["id"].as_str().filter(|id| !id.is_empty()).ok_or_else(|| ProviderError::RequestFailed {
            message: "BFL accepted the video but named no job id".to_string(),
            status_code: None,
            provider_error: Some(submit.clone()),
            retryable: false,
        })?;
        Ok(VideoGenerationHandle {
            // The polling URL names the region holding the job: "you **must**
            // use the `polling_url` returned in the initial request response".
            // @see https://docs.bfl.ml/api_integration/integration_guidelines.md (2026-12-23)
            provider_job_id: json!({ "id": id, "polling_url": submit["polling_url"] }).to_string(),
            provider: "bfl".to_string(),
            model: model.id.clone(),
        })
    }

    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let creds = self.creds()?;
        let job: Value = serde_json::from_str(&handle.provider_job_id)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({ "id": handle.provider_job_id }));
        // The poll carries the key, so it goes only to BFL; for a URL anywhere
        // else, or none, the job is asked for by its id.
        // @see https://docs.bfl.ml/api-reference/utility/get-result.md (2026-12-23)
        let url = match job["polling_url"].as_str().filter(|u| BflProvider::trusted_polling_url(self.api_base(), u)) {
            Some(url) => url.to_string(),
            None => format!("{}/v1/get_result?id={}", self.api_base(), job["id"].as_str().unwrap_or_default()),
        };
        let builder = crate::providers::auth::apply(&self.auth, &creds, self.client.get(&url))?;
        let resp = crate::providers::inject_trace_headers(builder).send().await.map_err(|e| ProviderError::RequestFailed {
            message: format!("BFL video poll failed: {e}"),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        let data = read_poll(resp).await?;

        let sample = data["result"]["sample"].as_str().filter(|u| !u.is_empty());
        let (status, error) = match data["status"].as_str() {
            // Nothing can be delivered from a success that names no video.
            Some("Ready") if sample.is_none() => (GenerationStatus::Failed, Some("BFL reported Ready without a video".to_string())),
            Some("Ready") => (GenerationStatus::Completed, None),
            Some(running) if RUNNING.contains(&running) => (GenerationStatus::Processing, None),
            Some(ending) if ENDINGS.contains(&ending) => (GenerationStatus::Failed, Some(ending_message(&data, ending))),
            other => return Ok(super::unknown_state("bfl", other)),
        };
        Ok(VideoGenerationPollResult {
            status,
            progress: if status.is_terminal() { 100 } else { 50 },
            video_url: sample.filter(|_| status == GenerationStatus::Completed).map(String::from),
            video_data: None,
            content_type: Some("video/mp4".into()),
            error,
            metadata: HashMap::new(),
        })
    }

    async fn estimate_cost(&self, model: &ModelSchema, _request: &VideoGenerationRequest) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(model.pricing.base_cost_usd, 0.0, CostSource::Estimated, Some(json!({ "model": model.id }))))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm};
    use serde_json::Value;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const FLUX_3: &str = "bfl/flux-3-video";
    const FLUX_3_1: &str = "bfl/flux-3.1-video";

    fn ref_schema(id: &str) -> ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> BflVideoProvider {
        let mut p = BflVideoProvider::new();
        let mut cfg = ProviderInstanceConfig { api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("bfl-key".to_string());
        p.configure(cfg);
        p
    }

    /// The request as the validator hands it on: `images` are (role, time_s).
    fn make_base(id: &str, images: &[(&str, Option<f64>)]) -> BaseGenerationRequest {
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
            source: None,
            direction: None,
            time_range: None,
            replace: None,
            duration_seconds: seconds,
            aspect_ratio: None,
            resolution: None,
            fps: None,
            extra: None,
            camera: None,
            audio: None,
            r#loop: None,
        }
    }

    /// Images as the materializer hands them over: `IMG0`, `IMG1` … in order.
    fn materialized(images: &[(&str, Option<f64>)]) -> MaterializedRequest {
        MaterializedRequest {
            refs: images
                .iter()
                .enumerate()
                .map(|(i, (role, at))| MaterializedRef {
                    role: (*role).into(),
                    form: MaterializedRefForm::Base64(format!("IMG{i}")),
                    time_s: *at,
                })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    fn uri(i: usize) -> String {
        format!("data:image/png;base64,IMG{i}")
    }

    /// The body BFL is sent for `id`, on the path the model has.
    async fn sent(id: &str, extras: &VideoExtras, images: &[(&str, Option<f64>)]) -> Value {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "j1" })))
            .mount(&server)
            .await;
        make_provider(&server.uri())
            .generate(&ref_schema(id), &make_base(id, images), extras, &materialized(images))
            .await
            .unwrap_or_else(|e| panic!("{id} {images:?}: {e:?}"));
        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].url.path(), format!("/v1/{}", id.trim_start_matches("bfl/")));
        assert_eq!(received[0].headers.get("x-key").unwrap(), "bfl-key");
        serde_json::from_slice(&received[0].body).unwrap()
    }

    /// The words a request is refused with, at the quote and at submit alike,
    /// before BFL is called.
    async fn refused(id: &str, extras: &VideoExtras, images: &[(&str, Option<f64>)]) -> String {
        let server = MockServer::start().await;
        let provider = make_provider(&server.uri());
        let (schema, base) = (ref_schema(id), make_base(id, images));
        let roles: Vec<&str> = images.iter().map(|(role, _)| *role).collect();
        let quoted = provider.preflight(&schema, &base, extras, &roles).expect_err("the quote takes it");
        let submitted = provider.generate(&schema, &base, extras, &materialized(images)).await.expect_err("the submit takes it");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
        match (quoted, submitted) {
            (ProviderError::InvalidRequest(q), ProviderError::InvalidRequest(s)) if q == s => q,
            other => panic!("refused in different words: {other:?}"),
        }
    }

    /// FLUX 3.1 Video refuses a field it lacks (`additionalProperties:
    /// false`): text to video sends the prompt, the length in whole seconds
    /// ("`5` to `20`"), the resolution and the mode, both of them the row's
    /// defaults when none is named, so the clip is the one that was priced.
    /// `mode` is one of the row's own extras ("Speed and quality trade-off").
    /// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3-1.md> (2026-12-23)
    #[tokio::test]
    async fn flux_3_1_video_gets_exactly_its_own_fields() {
        assert_eq!(
            sent(FLUX_3_1, &make_extras(5.0), &[]).await,
            json!({ "prompt": "x", "duration": 5, "resolution": "hd", "mode": "quality" })
        );
        let mut asked = make_extras(8.0);
        asked.aspect_ratio = Some("9:16".into());
        asked.resolution = Some("uhd".into());
        asked.extra = Some(json!({ "mode": "fast", "safety_tolerance": 1 }));
        assert_eq!(
            sent(FLUX_3_1, &asked, &[]).await,
            json!({ "prompt": "x", "duration": 8, "resolution": "uhd", "aspect_ratio": "9:16", "mode": "fast", "safety_tolerance": 1 })
        );
    }

    /// `start_frame`: "the first frame of the video, an http(s) URL or
    /// base64"; `references`: "each {type: image | video | audio, url
    /// (http(s)) or base64}", in the order given ("Labelled IMAGE_n … by their
    /// order within a type, for the prompt to refer to").
    /// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3-1.md> (2026-12-23)
    #[tokio::test]
    async fn flux_3_1_video_starts_from_a_frame_or_draws_on_references() {
        let framed = sent(FLUX_3_1, &make_extras(5.0), &[("first_frame", None)]).await;
        assert_eq!(framed["start_frame"], uri(0), "{framed}");
        assert!(framed.get("references").is_none(), "{framed}");
        let referenced = sent(FLUX_3_1, &make_extras(5.0), &[("reference", None), ("reference", None)]).await;
        assert_eq!(
            referenced["references"],
            json!([{ "type": "image", "base64": uri(0) }, { "type": "image", "base64": uri(1) }]),
            "{referenced}"
        );
        assert!(referenced.get("start_frame").is_none(), "{referenced}");
        // The row refuses the two together (`not_with`); so does the adapter.
        assert_eq!(
            refused(FLUX_3_1, &make_extras(5.0), &[("first_frame", None), ("reference", None)]).await,
            "bfl/flux-3.1-video: FLUX 3.1 Video takes a first frame or references, not both"
        );
    }

    /// FLUX 3 Video names its mode: `t2v`, "prompt only", or `i2v` with
    /// `keyframes`: "one starts the video, two start and end it", or
    /// "`[seconds, image]` pairs in time order". One first frame, or a first
    /// and a last, go as plain images; anything else as pairs, a first frame
    /// at 0 and a last one at the clip's length, whatever order the caller
    /// lists them in.
    /// @see <https://docs.bfl.ml/api-reference/utility/generate-a-video-with-flux-3.md> (2026-12-23)
    /// @see <https://docs.bfl.ml/flux_3/flux3_video.md> (2026-12-23)
    #[tokio::test]
    async fn flux_3_video_picks_its_mode_and_keyframes_from_the_images() {
        let at = |s: f64| ("keyframe", Some(s));
        assert_eq!(
            sent(FLUX_3, &make_extras(5.0), &[]).await,
            json!({ "mode": "t2v", "prompt": "x", "duration": 5, "resolution": "hd" })
        );
        for (images, keyframes) in [
            (vec![("first_frame", None)], json!(uri(0))),
            (vec![("last_frame", None), ("first_frame", None)], json!([uri(1), uri(0)])),
            (vec![("last_frame", None)], json!([[10.0, uri(0)]])),
            (vec![at(4.5), at(0.0)], json!([[0.0, uri(1)], [4.5, uri(0)]])),
            (vec![at(2.0)], json!([[2.0, uri(0)]])),
            (vec![("last_frame", None), at(3.5), ("first_frame", None)], json!([[0.0, uri(2)], [3.5, uri(1)], [10.0, uri(0)]])),
        ] {
            let body = sent(FLUX_3, &make_extras(10.0), &images).await;
            assert_eq!((body["mode"].as_str(), &body["keyframes"]), (Some("i2v"), &keyframes), "{images:?}: {body}");
        }
    }

    /// "each image becomes the frame at that second", at 24 frames a second:
    /// two images can't be one frame, so a request that puts them there is
    /// refused before anything is quoted. A first frame is frame 0, a last one
    /// the clip's end.
    /// @see <https://api.bfl.ai/openapi.json> (`Flux3VideoI2VInputs`, 2026-12-23)
    #[tokio::test]
    async fn flux_3_video_refuses_two_images_on_one_frame() {
        let at = |s: f64| ("keyframe", Some(s));
        for (images, frame) in [
            (vec![("first_frame", None), at(0.01)], 0),
            (vec![at(2.0), at(2.02)], 48),
            (vec![at(5.0), ("last_frame", None)], 120),
        ] {
            assert_eq!(
                refused(FLUX_3, &make_extras(5.0), &images).await,
                format!("bfl/flux-3-video: two images fall on frame {frame} at 24 fps"),
                "{images:?}"
            );
        }
        sent(FLUX_3, &make_extras(5.0), &[at(0.0), at(0.05)]).await;
    }

    /// "Drafts always render at `hd`: sending `draft: true` with any other
    /// resolution is rejected."
    /// @see <https://docs.bfl.ml/flux_3/flux3_video.md> (2026-12-23)
    #[tokio::test]
    async fn a_flux_3_draft_renders_at_hd_only() {
        let mut draft = make_extras(5.0);
        draft.extra = Some(json!({ "draft": true }));
        let body = sent(FLUX_3, &draft, &[]).await;
        assert_eq!((body["draft"].as_bool(), body["resolution"].as_str()), (Some(true), Some("hd")), "{body}");
        draft.resolution = Some("fhd".into());
        assert_eq!(refused(FLUX_3, &draft, &[]).await, "bfl/flux-3-video: a draft renders at hd only, not fhd");
        // A clip that is no draft renders at any.
        draft.extra = Some(json!({ "draft": false }));
        assert_eq!(sent(FLUX_3, &draft, &[]).await["resolution"], "fhd");
    }

    /// litegen's audio switch is FLUX 3's `generate_audio` ("On by default.
    /// Set `false` for a silent clip"). `extra` replaces nothing litegen sets,
    /// `mode` included: FLUX 3's names the task, not a speed.
    /// @see <https://docs.bfl.ml/flux_3/flux3_video.md> (2026-12-23)
    #[tokio::test]
    async fn audio_is_generate_audio_and_extra_replaces_nothing() {
        let mut extras = make_extras(5.0);
        extras.audio = Some(false);
        extras.extra = Some(json!({
            "mode": "v2v", "prompt": "other", "keyframes": "other", "start_video": "other", "draft_cache": "other", "duration": 20,
            "resolution": "uhd", "aspect_ratio": "1:1", "generate_audio": true, "webhook_url": "https://x"
        }));
        assert_eq!(
            sent(FLUX_3, &extras, &[]).await,
            json!({ "mode": "t2v", "prompt": "x", "duration": 5, "resolution": "hd", "generate_audio": false })
        );
        let mut extras = make_extras(5.0);
        extras.extra = Some(json!({ "start_frame": "other", "references": [], "duration": 20, "webhook_secret": "s" }));
        assert_eq!(
            sent(FLUX_3_1, &extras, &[]).await,
            json!({ "prompt": "x", "duration": 5, "resolution": "hd", "mode": "quality" })
        );
    }

    // ─── Continuing a clip (`task: extend`) ─────────────────────────────────

    const EXTEND: &str = "bfl/flux-3-extend-video";

    fn clip(bytes: Vec<u8>, content_type: &str) -> crate::providers::VideoSource {
        crate::providers::VideoSource { bytes: bytes.into(), content_type: content_type.into(), duration_s: 6.0, width: Some(1280), height: Some(720), fps: Some(24.0), vendor_job_id: None }
    }

    /// Video continuation is the same endpoint in `mode: "v2v"`: `start_video`
    /// is "an http(s) URL or base64 mp4", sent as the data URI BFL's own
    /// example sends, and "`duration` here is the length of the **new**
    /// segment, not source plus new". `extra` can't stand in for the clip.
    /// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23)
    #[tokio::test]
    async fn flux_3_continues_a_clip_sent_inline() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/flux-3-video"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "j1" })))
            .mount(&server)
            .await;
        let mut extras = make_extras(8.0);
        extras.source = Some(clip(b"MP4".to_vec(), "video/mp4"));
        extras.direction = Some("forward".into());
        extras.resolution = Some("fhd".into());
        extras.aspect_ratio = Some("16:9".into());
        extras.audio = Some(false);
        extras.extra = Some(json!({ "safety_tolerance": 1, "start_video": "https://elsewhere.example/x.mp4", "mode": "t2v" }));
        let handle = make_provider(&server.uri())
            .generate(&ref_schema(EXTEND), &make_base(EXTEND, &[]), &extras, &materialized(&[]))
            .await
            .expect("extend");
        assert_eq!((handle.provider.as_str(), handle.model.as_str()), ("bfl", EXTEND));
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(
            body,
            json!({
                "mode": "v2v", "prompt": "x", "start_video": "data:video/mp4;base64,TVA0", "duration": 8, "resolution": "fhd",
                "aspect_ratio": "16:9", "generate_audio": false, "safety_tolerance": 1
            })
        );
    }

    /// FLUX Video Edit takes the clip, the prompt and `safety_tolerance`:
    /// "Nothing else is accepted: `mode`, `version`, `seed`, `duration`,
    /// `resolution`, `aspect_ratio` and `generate_audio` return HTTP 422."
    /// @see <https://docs.bfl.ml/flux_tools/flux_video_edit.md> (2026-12-23)
    #[tokio::test]
    async fn flux_video_edit_is_sent_the_clip_and_the_prompt_alone() {
        const EDIT: &str = "bfl/flux-3-edit-video";
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/flux-tools/video-edit-v1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "j1" })))
            .mount(&server)
            .await;
        let mut extras = make_extras(6.0);
        extras.source = Some(clip(b"MP4".to_vec(), "video/mp4"));
        extras.extra = Some(json!({ "safety_tolerance": 1, "video": "https://elsewhere.example/x.mp4" }));
        let provider = make_provider(&server.uri());
        let handle = provider.generate(&ref_schema(EDIT), &make_base(EDIT, &[]), &extras, &materialized(&[])).await.expect("edit");
        assert_eq!((handle.provider.as_str(), handle.model.as_str()), ("bfl", EDIT));
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body, json!({ "prompt": "x", "video": "data:video/mp4;base64,TVA0", "safety_tolerance": 1 }));
        extras.source = None;
        let err = provider.generate(&ref_schema(EDIT), &make_base(EDIT, &[]), &extras, &materialized(&[])).await.unwrap_err();
        assert!(matches!(&err, ProviderError::InvalidRequest(why) if why == "bfl/flux-3-edit-video: needs a source_video to work on"), "{err:?}");
    }

    /// "mp4 as a public URL or base64, ≤ 50 MB, ≤ 15s": a source of another
    /// kind, a larger one, or none is refused before any call (the core holds
    /// a longer one to the row's `max_duration_s`), and a draft above hd at the
    /// quote, as for a clip from text.
    /// @see <https://docs.bfl.ml/cookbook/video_edit_recast_continue.md> (2026-12-23)
    #[tokio::test]
    async fn a_clip_flux_3_cannot_continue_is_refused_before_it_is_sent() {
        let server = MockServer::start().await;
        let provider = make_provider(&server.uri());
        for (source, words) in [
            (Some(clip(b"WEBM".to_vec(), "video/webm")), "bfl/flux-3-extend-video: BFL takes an MP4, not video/webm"),
            (Some(clip(vec![0; 50_000_001], "video/mp4")), "bfl/flux-3-extend-video: BFL takes a source of at most 50 MB; this one is 51 MB"),
            (None, "bfl/flux-3-extend-video: needs a source_video to work on"),
        ] {
            let mut extras = make_extras(5.0);
            extras.source = source;
            let err = provider.generate(&ref_schema(EXTEND), &make_base(EXTEND, &[]), &extras, &materialized(&[])).await.expect_err(words);
            assert!(matches!(&err, ProviderError::InvalidRequest(m) if m == words), "{words}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
        let mut draft = make_extras(5.0);
        draft.extra = Some(json!({ "draft": true }));
        draft.resolution = Some("uhd".into());
        assert_eq!(refused(EXTEND, &draft, &[]).await, "bfl/flux-3-extend-video: a draft renders at hd only, not uhd");
    }

    /// An id this adapter has no endpoint for is refused, never sent: BFL has
    /// one path per model, and an image model's path would take the prompt.
    #[tokio::test]
    async fn only_the_video_models_are_sent() {
        let server = MockServer::start().await;
        let mut schema = ref_schema(FLUX_3);
        schema.id = "bfl/flux-3-image".into();
        let err = make_provider(&server.uri())
            .generate(&schema, &make_base("bfl/flux-3-image", &[]), &make_extras(5.0), &materialized(&[]))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::ModelNotSupported { .. }), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// The key comes from the operator's pool when there is one.
    #[tokio::test]
    async fn a_pooled_key_is_the_x_key() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/flux-3-video"))
            .and(header("x-key", "pooled"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "j1" })))
            .expect(1)
            .mount(&server)
            .await;
        let mut p = BflVideoProvider::new();
        assert!(!p.is_configured());
        p.configure(ProviderInstanceConfig {
            api_base: Some(server.uri()),
            api_keys: vec![crate::types::ApiKeyEntry { key: "pooled".into(), weight: 1, label: None }],
            ..Default::default()
        });
        assert!(p.is_configured());
        p.generate(&ref_schema(FLUX_3), &make_base(FLUX_3, &[]), &make_extras(5.0), &materialized(&[])).await.expect("generate");
    }

    /// A submit that timed out may be running, and billing: never sent again.
    /// BFL's own refusal is its answer, with what it said; a 5xx turned the
    /// call away.
    #[tokio::test]
    async fn a_submit_is_sent_again_only_when_it_was_turned_away() {
        let submit = |answer: ResponseTemplate| async move {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let mut p = make_provider(&server.uri());
            p.client = reqwest::Client::builder().timeout(std::time::Duration::from_millis(500)).build().unwrap();
            p.generate(&ref_schema(FLUX_3), &make_base(FLUX_3, &[]), &make_extras(5.0), &materialized(&[])).await.map(drop)
        };
        let slow = ResponseTemplate::new(200).set_body_json(json!({ "id": "j1" })).set_delay(std::time::Duration::from_secs(5));
        assert!(matches!(submit(slow).await, Err(ProviderError::RequestFailed { retryable: false, .. })));
        let invalid = ResponseTemplate::new(422).set_body_json(json!({ "detail": "duration too long" }));
        assert!(matches!(
            submit(invalid).await,
            Err(ProviderError::RequestFailed { retryable: false, status_code: Some(422), message, .. }) if message.contains("duration too long")
        ));
        let down = ResponseTemplate::new(503).set_body_string("<html>busy</html>");
        assert!(matches!(submit(down).await, Err(ProviderError::RequestFailed { retryable: true, status_code: Some(503), .. })));
        // An answer naming no job can't be polled, and may have made one.
        let nameless = ResponseTemplate::new(200).set_body_json(json!({ "polling_url": "https://api.bfl.ai/v1/get_result?id=j1" }));
        assert!(matches!(submit(nameless).await, Err(ProviderError::RequestFailed { retryable: false, .. })));
    }

    // ─── Polling ────────────────────────────────────────────────────────────

    /// Submit to a mock BFL that names `polling_url` (or none), then poll the
    /// handle once, after `mount` has said what the poll answers.
    async fn submit_naming(server: &MockServer, polling_url: Option<String>) -> VideoGenerationHandle {
        let mut answer = json!({ "id": "j1" });
        if let Some(url) = polling_url {
            answer["polling_url"] = json!(url);
        }
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(server).await;
        make_provider(&server.uri())
            .generate(&ref_schema(FLUX_3_1), &make_base(FLUX_3_1, &[]), &make_extras(5.0), &materialized(&[]))
            .await
            .expect("submit")
    }

    async fn poll(status: u16, body: Value) -> Result<VideoGenerationPollResult, ProviderError> {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/eu/get_result"))
            .and(query_param("id", "j1"))
            .and(header("x-key", "bfl-key"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        // Another region's path, on the base's own origin: the URL BFL names
        // is the one polled, not one litegen builds.
        let handle = submit_naming(&server, Some(format!("{}/eu/get_result?id=j1", server.uri()))).await;
        assert_eq!((handle.provider.as_str(), handle.model.as_str()), ("bfl", FLUX_3_1));
        make_provider(&server.uri()).poll_status(&handle).await
    }

    /// "`Pending`, `Reasoning`, `Generating` | In progress | Keep polling";
    /// `Ready` names the clip, "a signed .mp4 URL", in `result.sample`.
    /// @see <https://docs.bfl.ml/flux_3/flux3_video.md> (2026-12-23)
    /// @see <https://docs.bfl.ml/flux_3/flux3_image_generate.md> (2026-12-23)
    #[tokio::test]
    async fn a_job_is_polled_where_bfl_says_until_it_is_ready() {
        for running in ["Pending", "Reasoning", "Generating"] {
            let p = poll(200, json!({ "id": "j1", "status": running })).await.expect(running);
            assert!(p.status == GenerationStatus::Processing && p.progress < 100 && p.error.is_none() && p.video_url.is_none(), "{running}: {p:?}");
        }
        let ready = poll(200, json!({ "id": "j1", "status": "Ready", "result": { "sample": "https://delivery-us1.bfl.ai/a.mp4?sig=1" } })).await.unwrap();
        assert_eq!((ready.status, ready.progress), (GenerationStatus::Completed, 100));
        assert_eq!(ready.video_url.as_deref(), Some("https://delivery-us1.bfl.ai/a.mp4?sig=1"));
        assert_eq!(ready.content_type.as_deref(), Some("video/mp4"));
        // Nothing can be delivered from a success that names no clip.
        let empty = poll(200, json!({ "id": "j1", "status": "Ready", "result": null })).await.unwrap();
        assert_eq!((empty.status, empty.video_url), (GenerationStatus::Failed, None));
        assert!(empty.error.unwrap().contains("without a video"));
    }

    /// The endings, with why: "`details` … includes a `Moderation Reasons`
    /// array naming the categories that triggered the filter". "failed tasks
    /// can return HTTP `503`": one naming a status BFL documents is the job's
    /// answer. A status BFL does not document ends the job too, by name.
    /// @see <https://docs.bfl.ml/api_integration/errors.md> (2026-12-23)
    /// @see <https://docs.bfl.ml/flux_3_1/flux31_video_overview.md> (2026-12-23)
    #[tokio::test]
    async fn a_job_that_ended_without_a_clip_says_why() {
        for ending in ["Error", "Content Moderated", "Request Moderated", "Task not found", "No Card Generated"] {
            for http in [200, 503] {
                let p = poll(http, json!({ "id": "j1", "status": ending, "result": null })).await.unwrap_or_else(|e| panic!("{ending} as {http}: {e:?}"));
                assert_eq!(p.status, GenerationStatus::Failed, "{ending} as {http}");
                assert_eq!(p.error.as_deref(), Some(format!("BFL generation failed: {ending}").as_str()), "{http}");
            }
        }
        let moderated = poll(200, json!({ "status": "Request Moderated", "details": { "Moderation Reasons": ["Violence", "Self Harm"] } })).await.unwrap();
        assert_eq!(moderated.error.as_deref(), Some("BFL generation failed: Request Moderated (Violence, Self Harm)"));
        let failed = poll(503, json!({ "status": "Error", "details": { "error": "references exceed the request budget" } })).await.unwrap();
        assert_eq!(failed.error.as_deref(), Some("BFL generation failed: Error (references exceed the request budget)"));
        let unknown = poll(200, json!({ "status": "Upsampling" })).await.unwrap();
        assert_eq!(unknown.status, GenerationStatus::Failed);
        assert!(unknown.error.unwrap().contains("Upsampling"));
    }

    /// A gateway's 503 and any other 5xx are asked again; a refused key or a
    /// missing job ends the polling.
    #[tokio::test]
    async fn an_outage_is_asked_again_and_a_refusal_is_not() {
        for (http, body, again) in [
            (503, json!({ "status": "overloaded" }), true),
            (500, json!({ "detail": "boom" }), true),
            (429, json!({ "detail": "slow down" }), true),
            (401, json!({ "detail": "invalid key" }), false),
            (404, json!({ "detail": "not found" }), false),
        ] {
            match poll(http, body).await {
                Err(ProviderError::RequestFailed { retryable, status_code, .. }) => {
                    assert_eq!((retryable, status_code), (again, Some(http)), "HTTP {http}");
                }
                other => panic!("HTTP {http}: {other:?}"),
            }
        }
    }

    /// The poll carries the key, so it goes only to BFL: a `polling_url` on
    /// any other host is not followed, and the job is asked for on the
    /// configured base ("`GET /v1/get_result`", `id`), as it is for a submit
    /// that names no URL, and for a handle that is a plain job id.
    /// @see <https://docs.bfl.ml/api-reference/utility/get-result.md> (2026-12-23)
    #[tokio::test]
    async fn the_key_is_polled_only_at_bfl() {
        let elsewhere = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "Pending" }))).mount(&elsewhere).await;
        for named in [Some(format!("{}/v1/get_result?id=j1", elsewhere.uri())), None] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/v1/get_result"))
                .and(query_param("id", "j1"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "Generating" })))
                .expect(2)
                .mount(&server)
                .await;
            let handle = submit_naming(&server, named).await;
            let provider = make_provider(&server.uri());
            assert_eq!(provider.poll_status(&handle).await.unwrap().status, GenerationStatus::Processing);
            let plain = VideoGenerationHandle { provider_job_id: "j1".into(), ..handle };
            assert_eq!(provider.poll_status(&plain).await.unwrap().status, GenerationStatus::Processing);
        }
        assert!(elsewhere.received_requests().await.unwrap().is_empty(), "the key went to another host");
    }
}
