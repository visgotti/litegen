use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::{ModelSchema, ModelTask, ParamSpec};
use crate::providers::image::alibaba::{task_state, vendor_fields, ModelStudio, TaskState, GONE};
use crate::providers::key_check::KeyCheck;
use crate::providers::{
    BaseGenerationRequest, CancelOutcome, Failure, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult,
    VideoProvider, VideoSource,
};
use crate::proxy::materializer::{MaterializedRef, MaterializedRequest};
use crate::types::*;

/// Every video model's one endpoint. "HTTP requests support only asynchronous
/// calls."
const VIDEO_TASK: &str = "/services/aigc/video-generation/video-synthesis";

/// The `parameters` litegen sends itself; `extra` can't replace them.
const OWNED: &[&str] = &["resolution", "size", "ratio", "duration", "seed", "audio", "reference_task_type", "output_format", "return_last_frame"];

/// The ids a row sends: to make a video from text, from a first frame, from a
/// first and last one, and from reference images. HappyHorse 1.1, Wan 2.7 and
/// PixVerse V6 have a model for each; every other row is one model by one id.
/// Wan 2.7's are dated because the plain `wan2.7-t2v` and `wan2.7-r2v` go
/// offline on March 1, 2027 and the dated ones don't.
///
/// @see <https://www.alibabacloud.com/help/en/model-studio/happyhorse-text-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/happyhorse-image-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/happyhorse-reference-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/text-to-video-api-reference> (2026-12-23) — Wan 2.7
/// @see <https://www.alibabacloud.com/help/en/model-studio/image-to-video-general-api-reference> (2026-12-23) — Wan 2.7
/// @see <https://www.alibabacloud.com/help/en/model-studio/wan-video-to-video-api-reference> (2026-12-23) — Wan 2.7
/// @see <https://www.alibabacloud.com/help/en/model-studio/model-depreciation> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-text-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-image-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-keyframe-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-reference-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-reference-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-to-video-api-reference> (2026-12-23)
fn vendor_models(row: &str) -> [&str; 4] {
    match row.strip_prefix("alibaba/").unwrap_or(row) {
        "happywan-edit-video" | "happywan-extend-video" => ["happywan"; 4],
        "happywan-prime-edit-video" | "happywan-prime-extend-video" => ["happywan-prime"; 4],
        "happyhorse-1.1" => ["happyhorse-1.1-t2v", "happyhorse-1.1-i2v", "happyhorse-1.1-i2v", "happyhorse-1.1-r2v"],
        "wan2.7-video" => ["wan2.7-t2v-2026-06-12", "wan2.7-i2v-2026-04-25", "wan2.7-i2v-2026-04-25", "wan2.7-r2v-2026-06-12"],
        "pixverse-v6" => ["pixverse/pixverse-v6-t2v", "pixverse/pixverse-v6-it2v", "pixverse/pixverse-v6-kf2v", "pixverse/pixverse-v6-r2v"],
        "viduq3-mix" => ["vidu/viduq3-mix_reference2video"; 4],
        "viduq3-ad" => ["vidu/viduq3-ad_reference2video"; 4],
        "viduq2-pro-fast" => ["vidu/viduq2-pro-fast_img2video"; 4],
        id => [id; 4],
    }
}

/// HappyWan, standard and Prime: "The HappyWan series models can only be called
/// through the workspace-specific domain (`{WorkspaceId}.{region}.maas.aliyuncs.com`)."
/// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
fn is_happywan(row: &str) -> bool {
    row.starts_with("alibaba/happywan")
}

/// The `type` an image goes to `native` with, by litegen's role for it. A model
/// of PixVerse's or Vidu's that takes images of one kind has one type for them;
/// PixVerse's of two frames names each, as Alibaba's own do.
fn media_type(native: &str, role: &str) -> Option<&'static str> {
    match role {
        "first_frame" | "last_frame" | "reference" if native.starts_with("vidu/") => Some("image"),
        "first_frame" | "reference" if native.starts_with("pixverse/") && !native.ends_with("-kf2v") => Some("image_url"),
        "first_frame" => Some("first_frame"),
        "last_frame" => Some("last_frame"),
        "reference" => Some("reference_image"),
        _ => None,
    }
}

/// The `size` PixVerse V6 (from text or references, where it stands in for
/// `resolution`) and Vidu Q3 (beside it) take for a tier and a ratio, as their
/// pages list them.
/// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-text-to-video-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-reference-to-video-api-reference> (2026-12-23)
fn listed_size(native: &str, tier: &str, ratio: &str) -> Option<&'static str> {
    if native.starts_with("pixverse/") && (native.ends_with("-t2v") || native.ends_with("-r2v")) {
        let sizes = match ratio {
            "16:9" => ["640*360", "1024*576", "1280*720", "1920*1080"],
            "4:3" => ["640*480", "1024*768", "1108*832", "1664*1248"],
            "1:1" => ["640*640", "1024*1024", "960*960", "1440*1440"],
            "3:4" => ["480*640", "768*1024", "832*1108", "1248*1664"],
            "9:16" => ["360*640", "576*1024", "720*1280", "1080*1920"],
            "3:2" => ["640*432", "1024*688", "1200*800", "1776*1184"],
            "2:3" => ["432*640", "688*1024", "800*1200", "1184*1776"],
            "21:9" => ["640*288", "1024*448", "1280*560", "1920*832"],
            _ => return None,
        };
        return ["360P", "540P", "720P", "1080P"].iter().position(|t| *t == tier).map(|i| sizes[i]);
    }
    if native.starts_with("vidu/viduq3-") {
        let sizes = match ratio {
            "16:9" => ["1024*576", "1280*720", "1920*1080"],
            "4:3" => ["1024*768", "1280*960", "1920*1440"],
            "1:1" => ["1024*1024", "1280*1280", "1808*1808"],
            "3:4" => ["768*1024", "960*1280", "1440*1920"],
            "9:16" => ["576*1024", "720*1280", "1080*1920"],
            _ => return None,
        };
        return ["540P", "720P", "1080P"].iter().position(|t| *t == tier).map(|i| sizes[i]);
    }
    None
}

/// Whether a frame sets the clip's shape on this row whatever ratio is asked
/// (its `aspect_ratio` declares `frames_set_shape`), so none is sent beside one.
fn frames_set_shape(model: &ModelSchema) -> bool {
    matches!(model.params.get("aspect_ratio"), Some(ParamSpec::AspectRatio(a)) if a.frames_set_shape.is_some())
}

/// Whether `prompt` names its `n`th reference image, `@image1` say: not
/// `@image12`, and not the end of an address. Chinese puts no space before one.
fn says_image(prompt: &str, n: usize) -> bool {
    let name = format!("@image{n}");
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    prompt.match_indices(&name).any(|(at, _)| !prompt[..at].ends_with(word) && !prompt[at + name.len()..].starts_with(word))
}

/// Alibaba's video models: HappyWan, Wan 3.0 and 2.7 and HappyHorse 1.1, and
/// the PixVerse and Vidu models it resells.
///
/// Verbatim: "POST https://{WorkspaceId}.ap-southeast-1.maas.aliyuncs.com/api/v1/services/aigc/video-generation/video-synthesis"
/// Verbatim: "GET https://{WorkspaceId}.ap-southeast-1.maas.aliyuncs.com/api/v1/tasks/{task_id}"
/// Verbatim: "On success, the API returns a video URL that is valid for 24 hours."
/// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
/// @see <https://www.alibabacloud.com/help/en/model-studio/wan3-video-generation-api-reference> (2026-12-23)
pub struct AlibabaVideoProvider {
    pub(crate) studio: ModelStudio,
}

impl AlibabaVideoProvider {
    pub fn new() -> Self {
        Self { studio: ModelStudio::new(Duration::from_secs(120)) }
    }

    /// The clip an operation works on, once it is one HappyWan takes: "mp4 and
    /// mov". Only its bytes say so, so it is refused at submit, before any call.
    fn clip<'a>(model: &ModelSchema, extras: &'a VideoExtras) -> Result<&'a VideoSource, ProviderError> {
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        let Some(source) = extras.source.as_ref() else { return refuse("needs a source_video to work on".into()) };
        if !["video/mp4", "video/quicktime"].iter().any(|kind| source.content_type.starts_with(kind)) {
            return refuse(format!("takes an MP4 or MOV source, not {}", source.content_type));
        }
        Ok(source)
    }

    /// The body of a task. `clip` is the address of the one an operation works
    /// on: "Video 1" in the prompt.
    ///
    /// An edit is `reference_task_type: edit`: "`ratio` must be `adaptive`, and
    /// `duration` must be `-1`", which makes it as long as the clip. An extension
    /// is `extend`, where `duration` is the new segment's; "The prompt describes
    /// the extension direction", so litegen says it first, in the words of
    /// Alibaba's prompt guide.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-prompt-guide> (2026-12-23) — Verbatim:
    ///   "Extend @Video1 forward", "Extend @Video1 backward"
    fn body(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, images: &[MaterializedRef], clip: Option<&str>) -> Value {
        let has = |role: &str| images.iter().any(|i| i.role == role);
        let framed = has("first_frame") || has("last_frame");
        let [text, first, both, references] = vendor_models(&model.id);
        let native = match (has("reference"), has("last_frame"), has("first_frame")) {
            (true, ..) => references,
            (_, true, _) => both,
            (_, _, true) => first,
            _ => text,
        };

        let mut input = Map::new();
        if model.task == ModelTask::Extend {
            let direction = extras.direction.as_deref().or(model.string_default("direction")).unwrap_or("forward");
            input.insert("prompt".into(), json!(format!("Extend @Video1 {direction}. {}", base.prompt)));
        } else if !base.prompt.trim().is_empty() {
            input.insert("prompt".into(), json!(base.prompt));
        }
        if let Some(negative) = base.negative_prompt.as_deref() {
            input.insert("negative_prompt".into(), json!(negative));
        }
        // In the request's order: a prompt calls the references "Image 1",
        // "Image 2" and so on by it, and PixVerse's `@image1`, `@image2`.
        let mut nth = 0;
        let pictures = images.iter().filter_map(|i| {
            let mut item = json!({ "type": media_type(native, &i.role)?, "url": i.form.to_url() });
            nth += usize::from(i.role == "reference");
            if native.starts_with("pixverse/") && i.role == "reference" && says_image(&base.prompt, nth) {
                item["ref_name"] = json!(format!("image{nth}"));
            }
            Some(item)
        });
        // Each kind is numbered on its own, so the clip's place among the
        // pictures says nothing.
        let media: Vec<Value> = clip.map(|url| json!({ "type": "reference_video", "url": url })).into_iter().chain(pictures).collect();
        if !media.is_empty() {
            input.insert("media".into(), json!(media));
        }

        let mut parameters = vendor_fields(model, extras.extra.as_ref(), OWNED);
        // The row's default when none is asked (E10): the clip is made at the
        // resolution and length it was quoted at. Alibaba's own length can be
        // "-1", as long as the model likes.
        let resolution = extras.resolution.as_deref().or(model.string_default("resolution"));
        let size =
            resolution.zip(extras.aspect_ratio.as_deref().or(model.string_default("aspect_ratio"))).and_then(|(tier, ratio)| listed_size(native, tier, ratio));
        if let Some(size) = size {
            parameters.insert("size".into(), json!(size));
        }
        if let Some(resolution) = resolution.filter(|_| size.is_none() || native.starts_with("vidu/")) {
            parameters.insert("resolution".into(), json!(resolution));
        }
        parameters.insert("duration".into(), json!(extras.duration_seconds.round() as i64));
        if let (None, false, Some(ratio)) = (size, framed && frames_set_shape(model), extras.aspect_ratio.as_deref()) {
            // "At 4K resolution, both `UHD` and `16:9` produce a 16:9 video", and of the two only `UHD` "overrides the
            // aspect ratio of the source image".
            let ratio = if resolution == Some("4K") && ratio == "16:9" { "UHD" } else { ratio };
            parameters.insert("ratio".into(), json!(ratio));
        }
        if let Some(seed) = base.seed {
            parameters.insert("seed".into(), json!(seed));
        }
        if let Some(audio) = extras.audio {
            parameters.insert("audio".into(), json!(audio));
        }
        // "Supported models: pixverse/pixverse-v6-t2v" and `-it2v`, no other.
        if native.ends_with("-kf2v") || native.ends_with("-r2v") {
            parameters.remove("shot_type");
        }
        // Left at `auto`, HappyWan decides for itself what the clip and the
        // images are for. "`reference`: A reference-to-video task."
        let task = match model.task {
            ModelTask::VideoEdit => Some("edit"),
            ModelTask::Extend => Some("extend"),
            _ if is_happywan(&model.id) && has("reference") => Some("reference"),
            _ => None,
        };
        if let Some(task) = task {
            parameters.insert("reference_task_type".into(), json!(task));
        }
        if clip.is_some() {
            parameters.insert("ratio".into(), json!("adaptive"));
        }
        if model.task == ModelTask::VideoEdit {
            parameters.insert("duration".into(), json!(-1));
        }
        json!({ "model": self.studio.api.wire_model(&model.id, native), "input": input, "parameters": parameters })
    }
}

impl Default for AlibabaVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for AlibabaVideoProvider {
    fn name(&self) -> &str {
        "alibaba"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.studio.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.studio.api.is_configured()
    }

    fn settings_fault(&self) -> Option<String> {
        self.studio.settings_fault()
    }

    /// What Alibaba can't make of a request its row takes, refused before
    /// anything is quoted, reserved or sent; `generate` asks it first.
    ///
    /// - HappyWan Prime: "You can select `hdr` only when `resolution` is set to
    ///   `4K`".
    /// - Wan 2.7's reference-to-video takes a first frame beside its images but
    ///   no last one, and its `prompt` is "(Required)".
    /// - HappyHorse: "The length must not exceed 5,000 non-Chinese characters or
    ///   2,500 Chinese characters; any excess will be automatically truncated."
    ///   Refused here rather than cut short.
    ///
    /// - PixVerse's models of two frames and of references each need a prompt,
    ///   and the second takes "no more than 2048 characters", cutting off the rest.
    ///
    /// The rows say the rest (`needs_first_frame`, `not_with`).
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-27)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan-video-to-video-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happyhorse-text-to-video-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-reference-to-video-api-reference> (2026-12-23)
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let refuse = |why: &str| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        let has = |role: &str| roles.contains(&role);
        let resolution = extras.resolution.as_deref().or(model.string_default("resolution"));
        if extras.extra.as_ref().is_some_and(|e| e["dynamic_range"] == "hdr") && resolution != Some("4K") {
            return refuse("dynamic_range hdr needs resolution 4K");
        }
        match model.id.as_str() {
            "alibaba/wan2.7-video" if has("reference") && has("last_frame") => {
                return refuse("reference images go with a first frame, not a last one");
            }
            "alibaba/wan2.7-video" if has("reference") && base.prompt.trim().is_empty() => return refuse("reference images need a prompt"),
            "alibaba/pixverse-v6" if (has("reference") || has("last_frame")) && base.prompt.trim().is_empty() => {
                return refuse("a last frame or reference images need a prompt");
            }
            "alibaba/pixverse-v6" if has("reference") && base.prompt.chars().count() > 2048 => {
                return refuse("with reference images a prompt has at most 2048 characters");
            }
            "alibaba/happyhorse-1.1" => {
                let chinese = |c: char| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}');
                if base.prompt.chars().map(|c| if chinese(c) { 2 } else { 1 }).sum::<usize>() > 5000 {
                    return refuse("a prompt has at most 5000 characters, and a Chinese one counts as two");
                }
            }
            _ => {}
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
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        if is_happywan(&model.id) {
            self.studio.needs_workspace("HappyWan")?;
        }
        let provider_job_id = if model.task == ModelTask::Generate {
            self.studio.submit(VIDEO_TASK, self.body(model, base, extras, &materialized.refs, None)).await?
        } else {
            let clip = Self::clip(model, extras)?;
            let native = self.studio.api.wire_model(&model.id, vendor_models(&model.id)[0]);
            self.studio.submit_on_clip(VIDEO_TASK, native, clip, |address| self.body(model, base, extras, &materialized.refs, Some(address))).await?
        };
        Ok(VideoGenerationHandle { provider_job_id, provider: "alibaba".to_string(), model: model.id.clone() })
    }

    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let answer = self.studio.task(&handle.provider_job_id).await?;
        let video_url = answer["output"]["video_url"].as_str().filter(|u| !u.is_empty()).map(String::from);
        let (status, error) = match (task_state(&answer), &video_url) {
            (TaskState::Queued, _) => (GenerationStatus::Pending, None),
            (TaskState::Running, _) => (GenerationStatus::Processing, None),
            (TaskState::Succeeded, Some(_)) => (GenerationStatus::Completed, None),
            (TaskState::Succeeded, None) => (GenerationStatus::Failed, Some("Alibaba reported success without a video URL (no video)".into())),
            (TaskState::Over(why), _) => (GenerationStatus::Failed, Some(Failure::by_vendor(why))),
            (TaskState::Gone, _) => (GenerationStatus::Failed, Some(GONE.into())),
            (TaskState::Undocumented(state), _) => return Ok(super::unknown_state("alibaba", state.as_deref())),
        };
        // "`served_model`: The model that actually provides the service, used for
        // metering and billing": a Prime task run as the standard model.
        // @see <https://www.alibabacloud.com/help/en/model-studio/wan3-video-generation-api-reference> (2026-12-23)
        let metadata: HashMap<String, Value> = answer["usage"]["served_model"].as_str().map(|m| ("served_model".to_string(), json!(m))).into_iter().collect();
        Ok(VideoGenerationPollResult {
            status,
            progress: match status {
                GenerationStatus::Pending => 0,
                GenerationStatus::Processing => 50,
                _ => 100,
            },
            video_url: video_url.filter(|_| status == GenerationStatus::Completed),
            video_data: None,
            content_type: Some("video/mp4".into()),
            error,
            metadata,
        })
    }

    async fn cancel(&self, handle: &VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        self.studio.cancel(&handle.provider_job_id).await
    }

    async fn check_key(&self) -> KeyCheck {
        self.studio.check_key().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{CapabilityRegistry, MediaType};
    use crate::providers::ProviderCredentials;
    use crate::proxy::materializer::MaterializedRefForm;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    fn catalog() -> CapabilityRegistry {
        CapabilityRegistry::shipped()
    }

    /// HappyWan runs on the key's own workspace alone, and each of its rows
    /// says so: a new one that didn't would be listed and quoted on a key that
    /// names none, and refused at the generation.
    #[test]
    fn every_happywan_row_says_it_needs_a_workspace_and_no_other_does() {
        let catalog = catalog();
        let rows: Vec<_> = catalog.for_provider("alibaba").filter(|m| m.media_type == MediaType::Video).collect();
        assert!(rows.iter().any(|m| is_happywan(&m.id)) && rows.iter().any(|m| !is_happywan(&m.id)));
        for row in rows {
            assert_eq!(row.needs_setting.as_deref(), is_happywan(&row.id).then_some("workspace_id"), "{}", row.id);
        }
    }

    fn row(id: &str) -> ModelSchema {
        catalog().get(id).unwrap_or_else(|| panic!("no row {id}")).clone()
    }

    fn configured(config: ProviderInstanceConfig, credential: Value) -> AlibabaVideoProvider {
        let mut p = AlibabaVideoProvider::new();
        p.configure(config.with_credentials(ProviderCredentials::from_json(&credential)));
        p
    }

    /// Configured as a dashboard or BYO credential arrives: a pool, no single
    /// key.
    fn make_provider(api_base: &str) -> AlibabaVideoProvider {
        let config = ProviderInstanceConfig { api_base: Some(api_base.to_string()), ..Default::default() };
        configured(config, json!({ "api_keys": [{ "key": "sk-pooled" }] }))
    }

    fn base(model: &str, prompt: &str) -> BaseGenerationRequest {
        serde_json::from_value(json!({ "model": model, "prompt": prompt })).unwrap()
    }

    /// What a request that names nothing gets: its row's own length.
    fn extras(model: &ModelSchema) -> VideoExtras {
        VideoExtras {
            duration_seconds: crate::capabilities::resolve_duration_seconds(model, None),
            aspect_ratio: None,
            resolution: None,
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

    /// One image a role, each a link named after its place.
    fn images(roles: &[&str]) -> MaterializedRequest {
        let refs = roles
            .iter()
            .enumerate()
            .map(|(i, role)| MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Url(format!("https://cdn/{i}.png")), time_s: None })
            .collect();
        MaterializedRequest { refs }
    }

    async fn accepting() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(VIDEO_TASK))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "output": { "task_status": "PENDING", "task_id": "t-1" }, "request_id": "r" })))
            .mount(&server)
            .await;
        server
    }

    async fn sent(server: &MockServer) -> Vec<Request> {
        server.received_requests().await.unwrap()
    }

    /// The body `id` is sent for `prompt`, images in `roles`, and `asked`.
    async fn body(id: &str, prompt: &str, roles: &[&str], asked: impl FnOnce(&mut BaseGenerationRequest, &mut VideoExtras)) -> Value {
        let server = accepting().await;
        let model = row(id);
        let (mut request, mut extras) = (base(id, prompt), extras(&model));
        asked(&mut request, &mut extras);
        let handle = make_provider(&server.uri()).generate(&model, &request, &extras, &images(roles)).await.unwrap();
        assert_eq!((handle.provider_job_id.as_str(), handle.provider.as_str(), handle.model.as_str()), ("t-1", "alibaba", id));
        let requests = sent(&server).await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].headers["x-dashscope-async"], "enable", "\"Must be `enable`\"");
        assert_eq!(requests[0].headers["authorization"], "Bearer sk-pooled");
        serde_json::from_slice(&requests[0].body).unwrap()
    }

    /// HappyWan from text: the whole body, at the row's own resolution and
    /// length when none is asked, since those are what it was quoted at.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn happywan_makes_a_clip_from_text() {
        assert_eq!(
            body("alibaba/happywan", "a kitten on a roof", &[], |_, _| {}).await,
            json!({
                "model": "happywan",
                "input": { "prompt": "a kitten on a roof" },
                "parameters": { "resolution": "1080P", "duration": 5, "watermark": false },
            })
        );
        let asked = body("alibaba/happywan-prime", "a kitten", &[], |_, e| {
            (e.resolution, e.aspect_ratio, e.duration_seconds) = (Some("4K".into()), Some("16:9".into()), 45.0);
            (e.audio, e.extra) = (Some(false), Some(json!({ "dynamic_range": "hdr", "watermark": true, "duration": -1, "output_format": "mov" })));
        });
        assert_eq!(
            asked.await["parameters"],
            json!({ "resolution": "4K", "ratio": "UHD", "duration": 45, "audio": false, "dynamic_range": "hdr", "watermark": true })
        );
    }

    /// Frames go by their type, a last one alone included, and an image needs no
    /// prompt; references keep the request's order, which is how a prompt names
    /// them ("Image 1"), under the task type that says what they are.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn happywan_takes_frames_or_references() {
        let frames = body("alibaba/happywan", " ", &["last_frame", "first_frame"], |_, _| {}).await;
        assert_eq!(
            frames["input"],
            json!({ "media": [{ "type": "last_frame", "url": "https://cdn/0.png" }, { "type": "first_frame", "url": "https://cdn/1.png" }] })
        );
        assert!(frames["parameters"].get("reference_task_type").is_none(), "\"must be `auto`\", its default: {frames}");
        let last = body("alibaba/happywan", "x", &["last_frame"], |_, _| {}).await;
        assert_eq!(last["input"]["media"], json!([{ "type": "last_frame", "url": "https://cdn/0.png" }]));

        let references = body("alibaba/happywan-prime", "Image 2 waves at Image 1", &["reference", "reference"], |_, _| {}).await;
        assert_eq!(
            references["input"]["media"],
            json!([{ "type": "reference_image", "url": "https://cdn/0.png" }, { "type": "reference_image", "url": "https://cdn/1.png" }])
        );
        assert_eq!(references["parameters"]["reference_task_type"], "reference");
    }

    /// A clip of `bytes`, typed.
    fn clip(bytes: &[u8], content_type: &str) -> VideoSource {
        VideoSource { bytes: bytes.to_vec().into(), content_type: content_type.into(), duration_s: 5.0, fps: Some(24.0), width: Some(1280), height: Some(720) }
    }

    /// Alibaba, answering the upload form its page shows, storing at its own
    /// address, and taking the task.
    async fn storing() -> MockServer {
        let server = accepting().await;
        Mock::given(method("GET"))
            .and(path("/uploads"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r", "data": {
                "policy": "eyJl", "signature": "sig-secret", "upload_dir": "dashscope-instant/acct/2026-12-23/d1", "upload_host": format!("{}/storage", server.uri()),
                "expire_in_seconds": 300, "max_file_size_mb": 100, "capacity_limit_mb": 999999999, "oss_access_key_id": "LTA1",
                "x_oss_object_acl": "private", "x_oss_forbid_overwrite": "true",
            } })))
            .mount(&server)
            .await;
        Mock::given(method("POST")).and(path("/storage")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        server
    }

    /// HappyWan takes a clip by its address alone, so litegen stores it with
    /// Alibaba first, for the one model and under the same key, and names it in
    /// the task: an edit as long as the clip, or an extension whose direction
    /// the prompt says first.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/get-temporary-file-url> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn happywan_edits_or_extends_a_clip_it_stored_first() {
        for (id, native, asked, prompt, media, parameters) in [
            (
                "alibaba/happywan-edit-video",
                "happywan",
                (None, None, Some(false), None),
                "make it night",
                json!([{ "type": "reference_image", "url": "https://cdn/0.png" }]),
                json!({ "reference_task_type": "edit", "resolution": "1080P", "ratio": "adaptive", "duration": -1, "audio": false, "watermark": false }),
            ),
            (
                "alibaba/happywan-prime-edit-video",
                "happywan-prime",
                (Some("4K"), None, None, Some(json!({ "dynamic_range": "hdr", "duration": 45, "ratio": "16:9", "reference_task_type": "reference" }))),
                "make it night",
                json!([]),
                json!({ "reference_task_type": "edit", "resolution": "4K", "ratio": "adaptive", "duration": -1, "dynamic_range": "hdr", "watermark": false }),
            ),
            (
                "alibaba/happywan-extend-video",
                "happywan",
                (Some("480P"), None, None, None),
                "Extend @Video1 forward. make it night",
                json!([]),
                json!({ "reference_task_type": "extend", "resolution": "480P", "ratio": "adaptive", "duration": 5, "watermark": false }),
            ),
            (
                "alibaba/happywan-prime-extend-video",
                "happywan-prime",
                (None, Some("backward"), None, None),
                "Extend @Video1 backward. make it night",
                json!([]),
                json!({ "reference_task_type": "extend", "resolution": "1080P", "ratio": "adaptive", "duration": 5, "dynamic_range": "sdr", "watermark": false }),
            ),
        ] {
            let server = storing().await;
            let model = row(id);
            let mut extras = extras(&model);
            extras.source = Some(clip(b"MOV", "video/quicktime"));
            (extras.resolution, extras.direction, extras.audio, extras.extra) = (asked.0.map(String::from), asked.1.map(String::from), asked.2, asked.3);
            // Two keys: whichever stored the clip must be the one that names it.
            let config = ProviderInstanceConfig { api_base: Some(server.uri()), ..Default::default() };
            let mut p = configured(config, json!({ "api_keys": [{ "key": "sk-a" }, { "key": "sk-b" }] }));
            p.studio.public_uploads_only = false;
            p.studio.uploads = reqwest::Client::new();
            let refs: &[&str] = if media == json!([]) { &[] } else { &["reference"] };
            let handle = crate::providers::JobKey::default().scope(p.generate(&model, &base(id, "make it night"), &extras, &images(refs))).await.expect(id);
            assert_eq!((handle.provider_job_id.as_str(), handle.model.as_str()), ("t-1", id));

            let requests = sent(&server).await;
            let [form, stored, task] = &requests[..] else { panic!("{id}: {} calls", requests.len()) };
            assert_eq!((form.url.path(), form.url.query()), ("/uploads", Some(format!("action=getPolicy&model={native}").as_str())));
            assert_eq!(form.headers["authorization"], task.headers["authorization"], "one key does both");
            assert!(!stored.headers.contains_key("authorization"), "storage is not the API: no key");
            let sent_form = String::from_utf8_lossy(&stored.body);
            let key = sent_form.split("name=\"key\"\r\n\r\n").nth(1).and_then(|rest| rest.split("\r\n").next()).expect("a key").to_string();
            assert!(key.starts_with("dashscope-instant/acct/2026-12-23/d1/") && key.ends_with(".mov"), "{key}");
            for (name, value) in [
                ("OSSAccessKeyId", "LTA1"),
                ("Signature", "sig-secret"),
                ("policy", "eyJl"),
                ("x-oss-object-acl", "private"),
                ("x-oss-forbid-overwrite", "true"),
                ("success_action_status", "200"),
            ] {
                assert!(sent_form.contains(&format!("name=\"{name}\"\r\n\r\n{value}\r\n")), "{name}: {sent_form}");
            }
            assert!(
                sent_form.split("; name=\"file\"").nth(1).is_some_and(|file| file.contains("MOV") && !file.contains("; name=")),
                "the file goes last: {sent_form}"
            );

            assert_eq!(
                (&task.headers["x-dashscope-async"], &task.headers["x-dashscope-ossresourceresolve"]),
                (&"enable".parse().unwrap(), &"enable".parse().unwrap())
            );
            let mut all = vec![json!({ "type": "reference_video", "url": format!("oss://{key}") })];
            all.extend(media.as_array().unwrap().clone());
            assert_eq!(
                serde_json::from_slice::<Value>(&task.body).unwrap(),
                json!({ "model": native, "input": { "prompt": prompt, "media": all }, "parameters": parameters }),
                "{id}"
            );
        }
    }

    /// What can't be stored is refused or failed in words that name no part of
    /// the upload form, and no task is queued for it.
    #[tokio::test]
    async fn a_clip_alibaba_cant_store_queues_nothing() {
        let id = "alibaba/happywan-edit-video";
        let model = row(id);
        let ask = |p: AlibabaVideoProvider, source: Option<VideoSource>| {
            let model = model.clone();
            async move {
                let extras = VideoExtras { source, ..extras(&model) };
                p.generate(&model, &base(id, "x"), &extras, &images(&[])).await.unwrap_err()
            }
        };
        let mp4 = || Some(clip(b"MP4", "video/mp4"));
        for (source, says) in [(None, "needs a source_video to work on"), (Some(clip(b"GIF8", "image/gif")), "takes an MP4 or MOV source, not image/gif")] {
            let err = ask(make_provider("http://127.0.0.1:9"), source).await;
            assert!(matches!(&err, ProviderError::InvalidRequest(why) if why == &format!("{id}: {says}")), "{err:?}");
        }
        // A region that stores nothing, before any call.
        let tokyo = configured(Default::default(), json!({ "api_key": "sk-1", "workspace_id": "llm-1", "region": "ap-northeast-1" }));
        let err = ask(tokyo, mp4()).await;
        assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains("ap-southeast-1 and cn-beijing only, not ap-northeast-1")), "{err:?}");

        // An address that isn't public is sent nothing, and the form stays secret.
        let server = storing().await;
        let err = ask(make_provider(&server.uri()), mp4()).await;
        assert!(matches!(&err, ProviderError::RequestFailed { message, retryable: false, .. } if message.contains("not a public one")), "{err:?}");
        assert!(!format!("{err:?}").contains("sig-secret"), "{err:?}");
        assert_eq!(sent(&server).await.iter().map(|r| r.url.path().to_string()).collect::<Vec<_>>(), ["/uploads"]);

        // Larger than this key's form allows.
        let server = storing().await;
        let err = ask(make_provider(&server.uri()), Some(clip(&vec![0; 100_000_001], "video/mp4"))).await;
        assert!(
            matches!(&err, ProviderError::RequestFailed { message, .. } if message.contains("at most 100 MB for a request; this one is 101 MB")),
            "{err:?}"
        );
        assert_eq!(sent(&server).await.len(), 1, "only the form was asked for");
    }

    /// HappyWan runs on a workspace's own host and nowhere else, so a key with
    /// no workspace is told what to name, and nothing is sent.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn happywan_asks_for_the_keys_workspace() {
        for id in ["alibaba/happywan", "alibaba/happywan-prime"] {
            let model = row(id);
            let p = configured(Default::default(), json!({ "api_key": "sk-1" }));
            let err = p.generate(&model, &base(id, "x"), &extras(&model), &images(&[])).await.unwrap_err();
            assert!(matches!(&err, ProviderError::NotConfigured(why) if why.contains("DASHSCOPE_WORKSPACE") && why.contains("workspace_id")), "{err:?}");
        }
        let named = configured(Default::default(), json!({ "api_key": "sk-1", "workspace_id": "llm-1" }));
        assert!(named.studio.needs_workspace("HappyWan").is_ok());
    }

    /// 16:9 at 4K goes by Alibaba's other name for it, the one that holds over a
    /// frame of another shape: "For image-to-video tasks, setting `ratio` to `UHD`
    /// or `DCI` overrides the aspect ratio of the source image."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happywan-video-generation-api-reference> (2026-12-27)
    #[tokio::test]
    async fn happywan_prime_makes_16_9_at_4k_whatever_shape_its_frame_has() {
        for (roles, resolution, ratio, sent_as) in [
            (&["first_frame"][..], "4K", "16:9", "UHD"),
            (&["first_frame", "last_frame"], "4K", "16:9", "UHD"),
            (&[], "4K", "16:9", "UHD"),
            (&["first_frame"], "4K", "9:16", "9:16"),
            (&["first_frame"], "1080P", "16:9", "16:9"),
        ] {
            let sent = body("alibaba/happywan-prime", "x", roles, |_, e| (e.resolution, e.aspect_ratio) = (Some(resolution.into()), Some(ratio.into()))).await;
            assert_eq!((&sent["parameters"]["resolution"], &sent["parameters"]["ratio"]), (&json!(resolution), &json!(sent_as)), "{roles:?}: {sent}");
        }
    }

    /// Wan 3.0 rewrites prompts unless told not to: the row's `false` goes out,
    /// and a caller's `true` over it.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan3-video-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn wan_3_gets_the_prompt_as_written() {
        let plain = body("alibaba/wan3.0-video-prime", "x", &["first_frame", "last_frame"], |b, e| {
            b.seed = Some(3);
            e.aspect_ratio = Some("9:16".into());
        });
        let plain = plain.await;
        assert_eq!(plain["model"], "wan3.0-video-prime");
        assert_eq!(
            plain["parameters"],
            json!({ "resolution": "1080P", "duration": 5, "ratio": "9:16", "seed": 3, "prompt_extend": false, "watermark": false })
        );
        let rewritten = body("alibaba/wan3.0-video", "x", &[], |_, e| e.extra = Some(json!({ "prompt_extend": true, "watermark": null })));
        assert_eq!(rewritten.await["parameters"], json!({ "resolution": "1080P", "duration": 5, "prompt_extend": true, "watermark": false }));
    }

    /// HappyHorse 1.1's three models by what the request brings, each told not to
    /// sign the clip ("`true`: Default value, add watermark"), and a frame's
    /// request without a ratio, which that model has no field for.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/happyhorse-image-to-video-api-reference> (2026-12-23)
    #[tokio::test]
    async fn happyhorse_picks_its_model_and_signs_nothing() {
        for (roles, model, ratio) in [
            (&[][..], "happyhorse-1.1-t2v", json!("9:21")),
            (&["first_frame"], "happyhorse-1.1-i2v", Value::Null),
            (&["reference", "reference"], "happyhorse-1.1-r2v", json!("9:21")),
        ] {
            let sent = body("alibaba/happyhorse-1.1", "x", roles, |_, e| e.aspect_ratio = Some("9:21".into())).await;
            assert_eq!((&sent["model"], &sent["parameters"]["ratio"], &sent["parameters"]["watermark"]), (&json!(model), &ratio, &json!(false)), "{sent}");
        }
    }

    /// Wan 2.7's three models: references may come beside a first frame, and what
    /// it must not show goes in `input`.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan-video-to-video-api-reference> (2026-12-23)
    #[tokio::test]
    async fn wan_2_7_picks_its_model() {
        for (roles, model) in [
            (&[][..], "wan2.7-t2v-2026-06-12"),
            (&["first_frame"], "wan2.7-i2v-2026-04-25"),
            (&["first_frame", "last_frame"], "wan2.7-i2v-2026-04-25"),
            (&["reference"], "wan2.7-r2v-2026-06-12"),
            (&["first_frame", "reference", "reference"], "wan2.7-r2v-2026-06-12"),
        ] {
            let sent = body("alibaba/wan2.7-video", "x", roles, |b, _| b.negative_prompt = Some("blurry".into())).await;
            assert_eq!(sent["model"], model, "{roles:?}");
            assert_eq!(sent["input"]["negative_prompt"], "blurry");
            assert_eq!(sent["input"]["media"].as_array().map_or(0, Vec::len), roles.len());
            assert_eq!(sent["parameters"]["prompt_extend"], false);
        }
    }

    /// PixVerse V6, resold: one of its four models by what the request brings, a
    /// tier and ratio as the `size` it lists where a clip has no frame, and each
    /// image under that model's own type.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-text-to-video-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-keyframe-to-video-api-reference> (2026-12-23)
    #[tokio::test]
    async fn pixverse_picks_its_model_and_its_size() {
        let id = "alibaba/pixverse-v6";
        let ask = |ratio: Option<&'static str>| {
            move |_: &mut BaseGenerationRequest, e: &mut VideoExtras| {
                (e.resolution, e.aspect_ratio, e.audio) = (Some("720P".into()), ratio.map(String::from), Some(true));
                e.extra = Some(json!({ "shot_type": "multi", "size": "1920*1080", "resolution": "1080P" }));
            }
        };
        let text = body(id, "x", &[], ask(Some("4:3"))).await;
        assert_eq!(text["model"], "pixverse/pixverse-v6-t2v");
        assert_eq!(text["parameters"], json!({ "size": "1108*832", "duration": 5, "audio": true, "shot_type": "multi", "watermark": false }));
        // The row's own tier and ratio, when none is asked.
        assert_eq!(body(id, "x", &[], |_, _| {}).await["parameters"]["size"], "1024*576");

        let first = body(id, "", &["first_frame"], ask(None)).await;
        assert_eq!(
            first,
            json!({
                "model": "pixverse/pixverse-v6-it2v",
                "input": { "media": [{ "type": "image_url", "url": "https://cdn/0.png" }] },
                "parameters": { "resolution": "720P", "duration": 5, "audio": true, "shot_type": "multi", "watermark": false },
            })
        );
        let both = body(id, "x", &["first_frame", "last_frame"], ask(None)).await;
        assert_eq!(both["model"], "pixverse/pixverse-v6-kf2v");
        assert_eq!(
            both["input"]["media"],
            json!([{ "type": "first_frame", "url": "https://cdn/0.png" }, { "type": "last_frame", "url": "https://cdn/1.png" }])
        );
        assert_eq!(both["parameters"], json!({ "resolution": "720P", "duration": 5, "audio": true, "watermark": false }));

        let references = body(id, "x", &["reference", "reference"], ask(Some("9:16"))).await;
        assert_eq!(references["model"], "pixverse/pixverse-v6-r2v");
        assert_eq!(references["input"]["media"][1], json!({ "type": "image_url", "url": "https://cdn/1.png" }));
        assert_eq!(references["parameters"], json!({ "size": "720*1280", "duration": 5, "audio": true, "watermark": false }));
    }

    /// A PixVerse prompt names a reference as `@image1`, `@image2`, in the order
    /// sent, as on fal's route. Only those it names are named: "The ref_name set
    /// in media must … correspond one-to-one with the references in the prompt."
    /// @see <https://www.alibabacloud.com/help/en/model-studio/pixverse-reference-to-video-api-reference> (2026-12-23)
    #[tokio::test]
    async fn pixverse_names_the_references_its_prompt_does() {
        let named = |prompt: &'static str| async move {
            let sent = body("alibaba/pixverse-v6", prompt, &["reference"; 3], |_, _| {}).await;
            assert_eq!(sent["input"]["prompt"], prompt);
            sent["input"]["media"].as_array().unwrap().iter().map(|m| m["ref_name"].as_str().map(String::from)).collect::<Vec<_>>()
        };
        assert_eq!(named("a man plays a guitar by the window").await, [None, None, None]);
        assert_eq!(named("@image3 hands a cup to @image1 , smiling").await, [Some("image1".into()), None, Some("image3".into())]);
        assert_eq!(named("让@image2 挥手").await, [None, Some("image2".into()), None]);
        assert_eq!(named("write to me@image1.example or @image12 ").await, [None, None, None]);
    }

    /// Vidu's models, resold: every image is an `image`, and Q3's tier goes with
    /// the size it stands for.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-reference-to-video-api-reference> (2026-12-23)
    /// @see <https://www.alibabacloud.com/help/en/model-studio/vidu-image-to-video-api-reference> (2026-12-23)
    #[tokio::test]
    async fn vidus_models_go_by_their_long_ids() {
        for (id, native, tier, size) in [
            ("alibaba/viduq3-mix", "vidu/viduq3-mix_reference2video", "540P", "1024*1024"),
            ("alibaba/viduq3-ad", "vidu/viduq3-ad_reference2video", "1080P", "1808*1808"),
        ] {
            let sent = body(id, "x", &["reference"], |_, e| (e.resolution, e.aspect_ratio) = (Some(tier.into()), Some("1:1".into()))).await;
            assert_eq!(sent["model"], native);
            assert_eq!(sent["input"]["media"], json!([{ "type": "image", "url": "https://cdn/0.png" }]));
            assert_eq!(sent["parameters"], json!({ "resolution": tier, "size": size, "duration": 5, "watermark": false }));
        }
        assert_eq!(
            body("alibaba/viduq2-pro-fast", "", &["first_frame"], |_, e| e.duration_seconds = 10.0).await,
            json!({
                "model": "vidu/viduq2-pro-fast_img2video",
                "input": { "media": [{ "type": "image", "url": "https://cdn/0.png" }] },
                "parameters": { "resolution": "720P", "duration": 10, "watermark": false },
            })
        );
    }

    /// Every tier and ratio a resold row offers has a listed size, of that shape.
    #[test]
    fn every_resold_tier_and_ratio_has_a_size() {
        let reg = catalog();
        let mut seen = 0;
        for m in reg.for_provider("alibaba").filter(|m| m.media_type == MediaType::Video) {
            let native = vendor_models(&m.id)[3];
            let (Some(ParamSpec::String(tiers)), Some(ParamSpec::AspectRatio(ratios))) = (m.params.get("resolution"), m.params.get("aspect_ratio")) else {
                continue;
            };
            for (tier, ratio) in tiers.enum_values.iter().flat_map(|t| ratios.allowed.iter().map(move |r| (t, r))) {
                let Some(size) = listed_size(native, tier, ratio) else {
                    assert!(!native.contains('/'), "{} {tier} {ratio}", m.id);
                    continue;
                };
                let shape = |s: &str, by: char| s.split_once(by).map(|(w, h)| w.parse::<f64>().unwrap() / h.parse::<f64>().unwrap()).unwrap();
                assert!((0.93..1.07).contains(&(shape(size, '*') / shape(ratio, ':'))), "{} {tier} {ratio}: {size}", m.id);
                seen += 1;
            }
        }
        assert_eq!(seen, 4 * 8 + 3 * 5 + 2 * 5);
    }

    /// Every video row reaches a model of its own for each thing it says it
    /// makes, and no two rows share one, but for a clip's rows, which run the
    /// model they are named after.
    #[test]
    fn every_video_row_sends_its_own_ids() {
        let reg = catalog();
        let rows: Vec<&ModelSchema> = reg.for_provider("alibaba").filter(|m| m.media_type == MediaType::Video).collect();
        assert!(rows.len() >= 10, "{} rows", rows.len());
        let mut seen = std::collections::BTreeSet::new();
        for m in rows {
            let ids: std::collections::BTreeSet<&str> = vendor_models(&m.id).into_iter().collect();
            if m.task != ModelTask::Generate {
                assert!(ids.iter().all(|id| m.id.starts_with(&format!("alibaba/{id}-"))), "{}: {ids:?}", m.id);
                continue;
            }
            for id in ids {
                assert!(!id.is_empty() && !id.starts_with("alibaba/") && seen.insert(id.to_string()), "{}: {id}", m.id);
            }
        }
    }

    /// An image sent as bytes goes as a data URI of its own type.
    #[tokio::test]
    async fn an_image_goes_as_a_data_uri_of_its_type() {
        use base64::Engine;
        let server = accepting().await;
        let jpeg = base64::engine::general_purpose::STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1]);
        let refs = vec![MaterializedRef { role: "first_frame".into(), form: MaterializedRefForm::Base64(jpeg), time_s: None }];
        let id = "alibaba/wan3.0-video";
        let model = row(id);
        make_provider(&server.uri()).generate(&model, &base(id, "x"), &extras(&model), &MaterializedRequest { refs }).await.unwrap();
        let sent: Value = serde_json::from_slice(&sent(&server).await[0].body).unwrap();
        assert!(sent["input"]["media"][0]["url"].as_str().unwrap().starts_with("data:image/jpeg;base64,"), "{sent}");
    }

    /// What Alibaba can't make of a request its row takes is refused in the
    /// quote's words before any call.
    #[tokio::test]
    async fn what_alibaba_cannot_make_is_refused_before_any_call() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let hdr = json!({ "dynamic_range": "hdr" });
        let long = "a".repeat(5000);
        let chinese = "猫".repeat(2501);
        let past_2048 = "a".repeat(2049);
        for (id, prompt, roles, resolution, ratio, extra, says) in [
            ("alibaba/happywan-prime", "x", &[][..], None, None, Some(hdr), Some("dynamic_range hdr needs resolution 4K")),
            ("alibaba/happywan-prime", "x", &["first_frame"], Some("4K"), Some("16:9"), None, None),
            ("alibaba/wan2.7-video", "x", &["first_frame", "last_frame", "reference"], None, None, None, Some("not a last one")),
            ("alibaba/wan2.7-video", " ", &["first_frame", "reference"], None, None, None, Some("need a prompt")),
            ("alibaba/pixverse-v6", " ", &["first_frame", "last_frame"], None, None, None, Some("need a prompt")),
            ("alibaba/pixverse-v6", " ", &["first_frame"], None, None, None, None),
            ("alibaba/pixverse-v6", &past_2048, &["reference"], None, None, None, Some("at most 2048 characters")),
            ("alibaba/pixverse-v6", &past_2048, &[], None, None, None, None),
            ("alibaba/happyhorse-1.1", &long, &[], None, None, None, None),
            ("alibaba/happyhorse-1.1", &chinese, &[], None, None, None, Some("a Chinese one counts as two")),
        ] {
            let model = row(id);
            let mut asked = extras(&model);
            (asked.resolution, asked.aspect_ratio, asked.extra) = (resolution.map(String::from), ratio.map(String::from), extra);
            let quoted = p.preflight(&model, &base(id, prompt), &asked, roles).map_err(|e| e.to_string());
            assert_eq!(quoted.is_err(), says.is_some(), "{id} {roles:?}: {quoted:?}");
            let Some(says) = says else { continue };
            assert!(quoted.as_ref().unwrap_err().contains(says), "{quoted:?}");
            let refused = p.generate(&model, &base(id, prompt), &asked, &images(roles)).await.unwrap_err();
            assert!(matches!(refused, ProviderError::InvalidRequest(_)), "{refused:?}");
            assert_eq!(refused.to_string(), quoted.unwrap_err());
        }
        assert!(sent(&server).await.is_empty(), "nothing was sent");
    }

    fn handle() -> VideoGenerationHandle {
        // All the poller keeps of a job.
        VideoGenerationHandle { provider_job_id: "t-1".into(), provider: "alibaba".into(), model: "alibaba/wan3.0-video-prime".into() }
    }

    async fn polled(answer: ResponseTemplate) -> Result<VideoGenerationPollResult, ProviderError> {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/tasks/t-1")).respond_with(answer).mount(&server).await;
        make_provider(&server.uri()).poll_status(&handle()).await
    }

    /// Every status Alibaba documents, and one it doesn't; a success with no
    /// video is a failure, and a task it forgot after 24 hours ends.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/wan3-video-generation-api-reference> (2026-12-23)
    #[tokio::test]
    async fn every_status_maps() {
        use GenerationStatus::*;
        let url = "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/xxx/video.mp4";
        for (output, status, progress, says) in [
            (json!({ "task_status": "PENDING" }), Pending, 0, None),
            (json!({ "task_status": "RUNNING" }), Processing, 50, None),
            (json!({ "task_status": "SUCCEEDED", "video_url": url }), Completed, 100, None),
            (json!({ "task_status": "SUCCEEDED" }), Failed, 100, Some("no video")),
            (
                json!({ "task_status": "FAILED", "code": "DataInspectionFailed", "message": "Output data may contain inappropriate content." }),
                Failed,
                100,
                Some("inappropriate content"),
            ),
            (json!({ "task_status": "CANCELED" }), Failed, 100, Some("canceled")),
            (json!({ "task_status": "UNKNOWN" }), Failed, 100, Some("24 hours")),
            (json!({ "task_status": "SUSPENDED" }), Failed, 0, Some("SUSPENDED")),
        ] {
            let poll = polled(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r", "output": output }))).await.unwrap();
            assert_eq!((poll.status, poll.progress), (status, progress), "{output}");
            assert_eq!(poll.video_url.as_deref(), (status == Completed).then_some(url), "{output}");
            assert_eq!(poll.error.is_some(), says.is_some(), "{output}: {:?}", poll.error);
            assert!(says.is_none_or(|s| poll.error.as_deref().unwrap().contains(s)), "{output}: {:?}", poll.error);
        }
    }

    /// Prime's tasks may run, and bill, as the standard model; the answer says.
    #[tokio::test]
    async fn a_downgraded_prime_task_says_which_model_served_it() {
        let answer =
            json!({ "output": { "task_status": "SUCCEEDED", "video_url": "https://cdn/v.mp4" }, "usage": { "served_model": "wan3.0-video", "duration": 5.0 } });
        let poll = polled(ResponseTemplate::new(200).set_body_json(answer)).await.unwrap();
        assert_eq!(poll.metadata["served_model"], "wan3.0-video");
    }

    #[tokio::test]
    async fn a_revoked_key_ends_the_polling_and_a_busy_host_does_not() {
        for (status, retryable) in [(401, false), (404, false), (429, true), (503, true)] {
            assert_eq!(polled(ResponseTemplate::new(status)).await.unwrap_err().is_retryable(), retryable, "{status}");
        }
        assert!(polled(ResponseTemplate::new(200).set_body_string("<html>a proxy's page</html>")).await.is_err());
    }

    /// "Only tasks in `PENDING` state (queued, not started) can be canceled": a
    /// running one can't be, and a finished or forgotten one needn't.
    /// @see <https://www.alibabacloud.com/help/en/model-studio/manage-asynchronous-tasks> (2026-12-23)
    #[tokio::test]
    async fn only_a_queued_task_can_be_cancelled() {
        let no = json!({ "code": "UnsupportedOperation", "message": "Failed to cancel the task. Confirm that the task is in PENDING status." });
        for (answer, state, outcome) in [
            (ResponseTemplate::new(200).set_body_json(json!("45ac7f13")), "PENDING", CancelOutcome::NeverRan),
            (ResponseTemplate::new(400).set_body_json(&no), "RUNNING", CancelOutcome::Unsupported),
            (ResponseTemplate::new(400).set_body_json(&no), "SUCCEEDED", CancelOutcome::AlreadyFinished),
            (ResponseTemplate::new(400).set_body_json(&no), "CANCELED", CancelOutcome::AlreadyFinished),
            (ResponseTemplate::new(400).set_body_json(&no), "UNKNOWN", CancelOutcome::NotFound),
            (ResponseTemplate::new(404), "UNKNOWN", CancelOutcome::NotFound),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).and(path("/tasks/t-1/cancel")).respond_with(answer).expect(1).mount(&server).await;
            Mock::given(method("GET"))
                .and(path("/tasks/t-1"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "output": { "task_status": state } })))
                .mount(&server)
                .await;
            assert_eq!(make_provider(&server.uri()).cancel(&handle()).await.unwrap(), outcome, "{state}");
        }
    }

    /// A submit Alibaba accepted without naming a task can't be polled, and one
    /// that failed is judged by what failed.
    #[tokio::test]
    async fn a_submit_is_only_sent_again_when_nothing_was_queued() {
        for (answer, retryable, says) in [
            (ResponseTemplate::new(200).set_body_json(json!({ "output": {} })), false, "names no job"),
            (
                ResponseTemplate::new(400).set_body_json(json!({ "code": "InvalidParameter", "message": "duration must be within [2, 45]" })),
                false,
                "duration must be",
            ),
            (ResponseTemplate::new(429).set_body_json(json!({ "code": "Throttling.RateQuota", "message": "too many" })), true, "too many"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(answer).mount(&server).await;
            let id = "alibaba/wan3.0-video";
            let model = row(id);
            let err = make_provider(&server.uri()).generate(&model, &base(id, "x"), &extras(&model), &images(&[])).await.unwrap_err();
            assert_eq!(err.is_retryable(), retryable, "{err}");
            assert!(err.to_string().contains(says), "{err}");
        }
    }
}
