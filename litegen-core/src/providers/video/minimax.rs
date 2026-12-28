use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::{ModelSchema, ParamSpec};
use crate::providers::auth::AuthSpec;
use crate::providers::key_check::Question;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Answer, Call, Refusal, Refused};
use crate::providers::{
    BaseGenerationRequest, Failure, KeyCheck, Made, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult,
    VideoProvider,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

/// MiniMax's free question about a key: one of the account's video tasks, on
/// the v2 API, whose HTTP status is "the real error code". The balance
/// endpoint takes only an Admin Key.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-list.md> (2026-12-23) — "Authentication failed",
///   401 `authorized_error`, whose words are those for a missing key; a made-up key got them (2026-12-23)
/// @see <https://platform.minimax.io/docs/api-reference/admin/overview.md> (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("MiniMax", "/query/video_generation?page_num=1&page_size=1", |_| None);

/// V2 sits beside v1 on the same host (`https://api.minimax.io/v2/...`).
/// `api_base` carries the `/v1` suffix the v1 paths are relative to, so
/// swap it for `/v2`; a base without one (a proxy, a test server) gets
/// `/v2` appended.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md>
///   Verbatim: "servers: - url: https://api.minimax.io" / "/v2/video_generation"
pub(crate) fn v2_base(api_base: &str) -> String {
    let base = api_base.trim_end_matches('/');
    format!("{}/v2", base.strip_suffix("/v1").unwrap_or(base))
}

/// Vendor model ids served only by the V2 video API. Routing is by id so the
/// v1 models' requests are untouched.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
///   Verbatim: "Currently available: `MiniMax-H3`, `MiniMax-H3-Highspeed`, `MiniMax-H3-Lite`,
///   `MiniMax-H3-Max`, `MiniMax-H3-Max-Turbo`, `MiniMax-H3-MG`, `MiniMax-H3-NC`." — all seven
///   are carried (a new one needs its id here, or it is sent to v1).
const V2_MODELS: &[&str] =
    &["MiniMax-H3", "MiniMax-H3-Highspeed", "MiniMax-H3-Lite", "MiniMax-H3-Max", "MiniMax-H3-Max-Turbo", "MiniMax-H3-MG", "MiniMax-H3-NC"];

/// The V2 models with no `adaptive` ratio, which a reference request that names
/// none would ride on.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
///   Verbatim: "`MiniMax-H3-Lite` and `MiniMax-H3-NC` do not support `adaptive` yet; specify a concrete ratio."
const NO_ADAPTIVE_RATIO: &[&str] = &["MiniMax-H3-Lite", "MiniMax-H3-NC"];

/// The one key of MiniMax's own `extra` object, on H3-Max and H3-Max-Turbo.
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
///   Verbatim: "Additional generation options for `MiniMax-H3-Max` and `MiniMax-H3-Max-Turbo`. Currently
///   only `prompt_expansion_mode` is supported."
const PROMPT_EXPANSION: &str = "prompt_expansion_mode";

/// MiniMax (Hailuo) video generation provider.
///
/// Async, three-step: `POST /v1/video_generation` -> `task_id`; poll
/// `GET /v1/query/video_generation?task_id=` until `status == "Success"` (yields
/// `file_id`); then `GET /v1/files/retrieve?file_id=` -> `file.download_url`.
/// Bearer auth; region split via api_base.
///
/// The H3 family (`V2_MODELS`) exists only on the V2 video API, on the same
/// host: `POST /v2/video_generation` with a multimodal `content` array ->
/// `task_id`; poll `GET /v2/query/video_generation/{task_id}` until
/// `task.status == "succeeded"`, which carries the video at `task.content.url`
/// (no file-retrieve step). Every other model stays on v1.
///
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-query.md> (v1, 2026-11-09)
///   Verbatim: "`Success` – Completed successfully"; `file_id`: "Returned when the task succeeds."
/// @see <https://platform.minimax.io/docs/api-reference/video-generation-download.md> (v1, 2026-11-09)
///   Verbatim: `GET /v1/files/retrieve`; `download_url`: "The URL address for downloading the file, valid for 1 hour."
/// @see <https://platform.minimax.io/docs/guides/video-generation.md> (V2, 2026-09-11)
///   Verbatim: "url = f\"{BASE_URL}/v2/query/video_generation/{task_id}\""
///   Verbatim: "if status == \"succeeded\": return task[\"content\"][\"url\"]"
pub struct MiniMaxVideoProvider {
    api: VendorApi,
}

impl MiniMaxVideoProvider {
    pub fn new() -> Self {
        Self { api: VendorApi::new("minimax", "https://api.minimax.io/v1", AuthSpec::bearer(), Duration::from_secs(120)) }
    }

    fn resolve_model(model_id: &str) -> &str {
        model_id.strip_prefix("minimax/").unwrap_or(model_id)
    }

    /// Whether a catalog (or vendor) id is served by the V2 video API.
    pub(crate) fn is_v2(model_id: &str) -> bool {
        V2_MODELS.contains(&Self::resolve_model(model_id))
    }

    /// The v2 API beside the configured v1 base ([`v2_base`]).
    fn v2_base(&self) -> String {
        v2_base(self.api.base())
    }

    /// A param's catalog default, for V2 body fields that are required
    /// upstream but optional in a litegen request (`resolution`, `duration`,
    /// and `ratio` for text-to-video).
    fn param_default(model: &ModelSchema, key: &str) -> Option<Value> {
        match model.params.get(key)? {
            ParamSpec::String(s) => s.default.clone().map(Value::String),
            ParamSpec::AspectRatio(a) => a.default.clone().map(Value::String),
            ParamSpec::Int(i) => i.default.map(|d| Value::Number(d.into())),
            _ => None,
        }
    }

    /// V2 submit: `POST /v2/video_generation` with the prompt as a `text`
    /// content item and each image as an `image_url` item tagged with its
    /// role. `resolution` and `duration` are required; `ratio` is required
    /// (and may not be `adaptive`) for text-only requests, ignored for
    /// first/last-frame requests and optional for reference requests, so the
    /// catalog default is sent when the request is text-only, and for the
    /// models without `adaptive` ([`NO_ADAPTIVE_RATIO`]).
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
    ///   Verbatim: "required: - model - content - resolution - duration"
    ///   Verbatim: "Text-to-video (t2va, content contains only `text`)**: `ratio` is required and cannot be `adaptive`"
    async fn generate_v2(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let mut content: Vec<Value> = vec![json!({ "type": "text", "text": base.prompt })];
        for r in &materialized.refs {
            // ContentItem.role enum: first_frame | last_frame | reference_image
            // (reference_video / reference_audio are not image inputs).
            let role = match r.role.as_str() {
                "last_frame" => "last_frame",
                "reference" | "reference_image" | "subject" => "reference_image",
                _ => "first_frame",
            };
            content.push(json!({ "type": "image_url", "image_url": { "url": r.form.to_url() }, "role": role }));
        }
        let text_only = content.len() == 1;

        let mut body = json!({ "model": self.api.wire_model(&model.id, Self::resolve_model(&model.id)), "content": content });
        let duration = if extras.duration_seconds > 0.0 {
            Some(Value::Number((extras.duration_seconds.round() as i64).into()))
        } else {
            Self::param_default(model, "duration_seconds")
        };
        if let Some(d) = duration {
            body["duration"] = d;
        }
        let resolution = extras.resolution.clone().map(Value::String).or_else(|| Self::param_default(model, "resolution"));
        if let Some(r) = resolution {
            body["resolution"] = r;
        }
        // Reference-to-video: "`ratio` is optional and defaults to `adaptive`",
        // where the model has one. On first/last-frame requests a ratio "does
        // not error but is ignored and treated as `adaptive`".
        // @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
        let needs_ratio = text_only || NO_ADAPTIVE_RATIO.contains(&Self::resolve_model(&model.id));
        let ratio = extras.aspect_ratio.clone().map(Value::String).or_else(|| if needs_ratio { Self::param_default(model, "aspect_ratio") } else { None });
        if let Some(r) = ratio {
            body["ratio"] = r;
        }
        // PixelGenie L10: audio on or off: "`true` (default) outputs a video with
        // audio; `false` outputs a silent video".
        if let Some(audio) = extras.audio {
            body["generate_audio"] = Value::Bool(audio);
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11). `response_format` would flatten the answer the poll
        // reads, and the expansion mode goes inside MiniMax's own `extra`.
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| {
                matches!(k, "model" | "content" | "duration" | "resolution" | "ratio" | "generate_audio" | "response_format" | "extra" | PROMPT_EXPANSION)
            };
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }
        if let Some(mode) = extras.extra.as_ref().and_then(|e| e.get(PROMPT_EXPANSION)).filter(|m| !m.is_null()) {
            body["extra"] = json!({ PROMPT_EXPANSION: mode });
        }

        let request = with_json(self.api.request_to(reqwest::Method::POST, &format!("{}/video_generation", self.v2_base()))?, body);
        // Errors are OpenAI-style: the real HTTP status, and
        // `{type: "error", error: {type, message, http_code}, request_id}`.
        let data = send(request, "MiniMax", Call::Billed).await?.json()?;
        Ok(VideoGenerationHandle { provider_job_id: job_id(&data, "/task_id", "MiniMax")?, provider: "minimax".to_string(), model: model.id.clone() })
    }

    /// V2 poll: `GET /v2/query/video_generation/{task_id}` -> `{task}`.
    /// `queued` / `running` -> processing; `failed` / `cancelled` -> failed
    /// with `task.error.message`; `succeeded` -> completed with
    /// `task.content.url`. A success without a URL can never produce one, so
    /// it fails rather than polling forever; a body with no `task` is an error.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-query.md> (2026-09-11)
    ///   Verbatim: "enum: - queued - running - succeeded - failed - cancelled"
    ///   Verbatim: "Once the task succeeds (`status=succeeded`), retrieve video output from `content.url`"
    async fn poll_status_v2(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let url = format!("{}/query/video_generation/{}", self.v2_base(), handle.provider_job_id);
        let data = send(self.api.request_to(reqwest::Method::GET, &url)?, "MiniMax", Call::Free).await?.json()?;

        let task = &data["task"];
        if !task.is_object() {
            return Err(ProviderError::RequestFailed {
                message: "MiniMax V2 query response missing task".to_string(),
                status_code: None,
                provider_error: Some(data.clone()),
                retryable: false,
            });
        }
        let video_url = task["content"]["url"].as_str().filter(|u| !u.is_empty()).map(String::from);
        let (status, error) = match task["status"].as_str() {
            Some("succeeded") if video_url.is_some() => (GenerationStatus::Completed, None),
            Some("succeeded") => (GenerationStatus::Failed, Some("MiniMax V2 task succeeded but returned no content.url".into())),
            Some(s @ ("failed" | "cancelled")) => {
                let msg = task["error"]["message"]
                    .as_str()
                    .filter(|m| !m.is_empty())
                    .or_else(|| task["error"]["code"].as_str())
                    .map(String::from)
                    .unwrap_or_else(|| format!("MiniMax V2 task {s}"));
                // Of a queued task that is cancelled: "processing has not
                // started, no charge", and no other can be.
                // @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-delete.md> (2026-12-26)
                (GenerationStatus::Failed, Some(Failure::new(msg, made_of(task))))
            }
            Some("queued") | Some("running") => (GenerationStatus::Processing, None),
            other => return Ok(super::unknown_state("minimax", other)),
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

    /// Resolve the `file.download_url` for a completed task's file.
    async fn retrieve_file_url(&self, file_id: &str) -> Result<String, ProviderError> {
        let builder = self.api.get(&format!("files/retrieve?file_id={}", file_id))?;
        let data = send(builder, "MiniMax", Call::Free).await?.json_unless(minimax_refusal)?;
        data["file"]["download_url"].as_str().map(String::from).ok_or_else(|| ProviderError::RequestFailed {
            message: "MiniMax files/retrieve missing file.download_url".to_string(),
            status_code: None,
            provider_error: Some(data),
            retryable: false,
        })
    }
}

/// What MiniMax made of a `task` it failed, by its code: V1's
/// `base_resp.status_code`, V2's `error.code`. With "1027 | output content
/// flagged as sensitive" it had made something, and its documents don't say that
/// this isn't billed.
/// @see <https://platform.minimax.io/docs/api-reference/errorcode.md> (2026-12-26)
pub(crate) fn made_of(task: &Value) -> Made {
    let withheld = task["base_resp"]["status_code"] == 1027 || task["error"]["code"] == "1027";
    if withheld {
        Made::Maybe
    } else {
        Made::Nothing
    }
}

/// MiniMax's own refusal, by `base_resp.status_code` in its answer's body; 0 is
/// a call it took. An answer that names its task's status is no refusal: a
/// task that failed says why in the same place (1026, 1027).
///
/// A limit ("1002 | rate limit", "1041 | conn limit", "1045 | rate limit
/// exceeded(task concurrency)", "2045 | rate growth limit", "2046 | token growth
/// limit", "2047 | conn growth limit") and "2064 | The server cluster is currently
/// under high load" turned the call away, so it may be sent again. An error of MiniMax's
/// own ("1000 | unknown error", "1001 | request timeout", "1024 | internal error",
/// "1033 | system error / mysql failed", "2066 | The request timed out while
/// processing", and "1039 | token limit") doesn't say whether a submit was taken.
/// @see <https://platform.minimax.io/docs/api-reference/errorcode.md> (2026-12-26)
pub(crate) fn minimax_refusal(answer: &Answer) -> Option<Refusal> {
    let json = answer.json.as_ref()?;
    let code = json["base_resp"]["status_code"].as_i64().filter(|code| *code != 0)?;
    if json["status"].as_str().is_some_and(|status| !status.is_empty()) {
        return None;
    }
    let refused = match code {
        1002 | 1041 | 1045 | 2045..=2047 | 2064 => Refused::ForNow,
        1000 | 1001 | 1024 | 1033 | 1039 | 2066 => Refused::Unsaid,
        _ => Refused::by(answer.status),
    };
    Some(Refusal { why: format!("{} (code {code})", answer.words()), refused })
}

impl Default for MiniMaxVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for MiniMaxVideoProvider {
    fn name(&self) -> &str {
        "minimax"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What Hailuo cannot make, refused before anything is quoted, reserved
    /// or sent; `generate` asks it first. Hailuo makes 6 or 10 s, and only
    /// 6 s at 1080P: "| MiniMax-Hailuo-02 | `6` or `10` | `6` or `10` | `6` |"
    /// (512P / 768P / 1080P).
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md>
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &VideoExtras, _roles: &[&str]) -> Result<(), ProviderError> {
        let native = Self::resolve_model(&model.id);
        if Self::is_v2(&model.id) || !native.starts_with("MiniMax-Hailuo") || extras.duration_seconds <= 0.0 {
            return Ok(());
        }
        let secs = extras.duration_seconds.round() as i64;
        let at_1080 = extras.resolution.as_deref() == Some("1080P");
        if !(secs == 6 || (secs == 10 && !at_1080)) {
            return Err(ProviderError::InvalidRequest(format!("{} makes 6 or 10 s, and only 6 s at 1080P; asked for {secs} s", model.id)));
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
        if Self::is_v2(&model.id) {
            return self.generate_v2(model, base, extras, materialized).await;
        }
        // The quote asked the same before anything was reserved.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        let native = Self::resolve_model(&model.id);
        let mut body = json!({ "model": self.api.wire_model(&model.id, native) });
        // Text-to-video requires a prompt (the validator asks for it); image-to-
        // video ("required: - model - first_frame_image") and S2V-01 do not.
        // @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
        if !base.prompt.trim().is_empty() {
            body["prompt"] = Value::String(base.prompt.clone());
        }
        // S2V-01's request has no duration or resolution: "required: - model
        // - subject_reference".
        // @see <https://platform.minimax.io/docs/api-reference/video-generation-s2v.md> (2026-12-23)
        if native != "S2V-01" {
            if extras.duration_seconds > 0.0 {
                let secs = extras.duration_seconds.round() as i64;
                body["duration"] = Value::Number(secs.into());
            }
            // The row's own default when none is named (MiniMax's: "`768P`
            // (default)", "Other models | `720P` (default)"), so the clip is
            // the one it was priced as.
            // @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
            if let Some(res) = extras.resolution.as_deref().or(model.string_default("resolution")) {
                body["resolution"] = Value::String(res.to_string());
            }
        }
        // first/last frame images (URL or base64 data URL).
        for r in &materialized.refs {
            let image = r.form.to_url();
            match r.role.as_str() {
                "last_frame" => body["last_frame_image"] = Value::String(image),
                // The video `SubjectReference` is `{type, image: [..]}`, both
                // required. `image_file` is the *image* API's field; the
                // video schema has no such property.
                // @see <https://platform.minimax.io/docs/api-reference/video-generation-s2v.md>
                "subject" | "reference" => body["subject_reference"] = json!([{ "type": "character", "image": [image] }]),
                _ => body["first_frame_image"] = Value::String(image),
            }
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11). First-and-last-frame requests take no
        // `fast_pretreatment` ("Applies only to" text- and image-to-video).
        let with_last = body.get("last_frame_image").is_some();
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| {
                matches!(k, "model" | "prompt" | "duration" | "resolution" | "first_frame_image" | "last_frame_image" | "subject_reference")
                    || (with_last && k == "fast_pretreatment")
            };
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }

        let builder = with_json(self.api.post("video_generation")?, body);
        let data = send(builder, "MiniMax", Call::Billed).await?.json_unless(minimax_refusal)?;
        Ok(VideoGenerationHandle { provider_job_id: job_id(&data, "/task_id", "MiniMax")?, provider: "minimax".to_string(), model: model.id.clone() })
    }

    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        if Self::is_v2(&handle.model) {
            return self.poll_status_v2(handle).await;
        }
        let builder = self.api.get(&format!("query/video_generation?task_id={}", handle.provider_job_id))?;
        // A query MiniMax turned away has a code and no status; a task that
        // failed (`Fail`) keeps its status and reason, read below.
        let data = send(builder, "MiniMax", Call::Free).await?.json_unless(minimax_refusal)?;

        let status_str = data["status"].as_str().unwrap_or("");
        // `file_id` is "Returned when the task succeeds": a Success without one
        // can never be delivered. A file lookup that fails transiently is
        // asked again next tick; one that fails for good (the file is gone)
        // ends the job now, naming why, and its webhook fires. MiniMax made the
        // clip all the same.
        // @see <https://platform.minimax.io/docs/api-reference/video-generation-query.md>
        let (status, video_url, error) = match status_str {
            "Success" => match data["file_id"].as_str().filter(|f| !f.is_empty()) {
                Some(file_id) => match self.retrieve_file_url(file_id).await {
                    Ok(url) => (GenerationStatus::Completed, Some(url), None),
                    Err(ProviderError::RequestFailed { retryable: false, message, .. }) => {
                        (GenerationStatus::Failed, None, Some(format!("MiniMax finished the job, but its file could not be fetched: {message}").into()))
                    }
                    Err(e) => return Err(e),
                },
                None => (GenerationStatus::Failed, None, Some("MiniMax reported Success without a file_id".into())),
            },
            "Fail" => (GenerationStatus::Failed, None, Some(Failure::new(data["base_resp"]["status_msg"].as_str().unwrap_or("failed"), made_of(&data)))),
            // "Preparing", "Queueing", "Processing", "Success", "Fail".
            "Preparing" | "Queueing" | "Processing" => (GenerationStatus::Processing, None, None),
            other => return Ok(super::unknown_state("minimax", Some(other).filter(|s| !s.is_empty()))),
        };

        Ok(VideoGenerationPollResult {
            status,
            progress: if status.is_terminal() { 100 } else { 50 },
            video_url,
            video_data: None,
            content_type: Some("video/mp4".into()),
            error,
            metadata: HashMap::new(),
        })
    }

    async fn check_key(&self) -> KeyCheck {
        self.api.check_key_at(&self.v2_base(), &KEY_QUESTION).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::MaterializedRef;
    use crate::proxy::materializer::MaterializedRefForm;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> MiniMaxVideoProvider {
        let mut p = MiniMaxVideoProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "mm-key".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("mm-key".to_string());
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
            duration_seconds: 6.0,
            aspect_ratio: None,
            resolution: Some("1080P".to_string()),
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
    async fn submits_video_and_polls_to_download_url() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/video_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "task_id": "mm-task-1", "base_resp": { "status_code": 0, "status_msg": "success" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/query/video_generation"))
            .and(query_param("task_id", "mm-task-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "Success", "file_id": "file-99", "base_resp": { "status_code": 0 }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/files/retrieve"))
            .and(query_param("file_id", "file-99"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "file": { "download_url": "https://cdn.minimax/video.mp4" }
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("minimax/MiniMax-Hailuo-02");
        let base = make_base("a drone shot over a canyon", "minimax/MiniMax-Hailuo-02");
        let extras = make_extras();
        let materialized = MaterializedRequest { refs: vec![] };

        let handle = provider.generate(&schema, &base, &extras, &materialized).await.unwrap();
        assert_eq!(handle.provider_job_id, "mm-task-1");

        let poll = provider.poll_status(&handle).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Completed);
        assert_eq!(poll.video_url.unwrap(), "https://cdn.minimax/video.mp4");
    }

    /// S2V-01's `subject_reference` items are `SubjectReference`
    /// `{type, image: [string]}` with both fields required; `image_file` is the
    /// image API's `ImageSubjectReference` field, not the video one.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-s2v.md> (2026-09-11)
    #[tokio::test]
    async fn s2v_sends_subject_reference_as_an_image_array() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/video_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "task_id": "mm-task-2", "base_resp": { "status_code": 0, "status_msg": "success" }
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("minimax/S2V-01");
        let base = make_base("the same character waves", "minimax/S2V-01");
        let extras = VideoExtras {
            duration_seconds: 6.0,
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
        };
        let materialized = MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "subject".to_string(),
                form: MaterializedRefForm::Url("https://example.test/face.png".to_string()),
                time_s: None,
            }],
        };

        provider.generate(&schema, &base, &extras, &materialized).await.unwrap();

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        let subject = &body["subject_reference"][0];
        assert_eq!(subject["type"], "character");
        assert_eq!(subject["image"], json!(["https://example.test/face.png"]));
        assert!(subject.get("image_file").is_none(), "image_file is the image API's field");
    }

    // ─── V2 (MiniMax-H3 / MiniMax-H3-Max) ──────────────────────────────────
    // @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-09-11)
    // @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-query.md> (2026-09-11)

    /// The production base carries `/v1`; V2 must swap it for `/v2`.
    fn make_v2_provider(server: &MockServer) -> MiniMaxVideoProvider {
        make_provider(&format!("{}/v1", server.uri()))
    }

    async fn mount_v2_submit(server: &MockServer, task_id: &str) {
        Mock::given(method("POST"))
            .and(path("/v2/video_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "task_id": task_id })))
            .mount(server)
            .await;
    }

    fn url_ref(role: &str, url: &str) -> crate::proxy::materializer::MaterializedRef {
        crate::proxy::materializer::MaterializedRef { role: role.to_string(), form: MaterializedRefForm::Url(url.to_string()), time_s: None }
    }

    fn default_extras() -> VideoExtras {
        // The gateway's default duration (5 s); no resolution or ratio given.
        VideoExtras {
            duration_seconds: 5.0,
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

    async fn sent_body(server: &MockServer) -> Value {
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1, "exactly one submit");
        assert_eq!(received[0].url.path(), "/v2/video_generation");
        serde_json::from_slice(&received[0].body).unwrap()
    }

    fn v2_handle(task_id: &str, model: &str) -> VideoGenerationHandle {
        VideoGenerationHandle { provider_job_id: task_id.to_string(), provider: "minimax".to_string(), model: model.to_string() }
    }

    #[tokio::test]
    async fn h3_text_only_submits_a_v2_content_array_with_the_required_fields() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/video_generation"))
            .and(wiremock::matchers::header("Authorization", "Bearer mm-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "task_id": "h3-task-1" })))
            .mount(&server)
            .await;

        let provider = make_v2_provider(&server);
        let schema = ref_schema("minimax/MiniMax-H3");
        let base = make_base("a boy playing basketball by the sea", "minimax/MiniMax-H3");
        let materialized = MaterializedRequest { refs: vec![] };

        let handle = provider.generate(&schema, &base, &default_extras(), &materialized).await.unwrap();
        assert_eq!(handle.provider_job_id, "h3-task-1");

        let body = sent_body(&server).await;
        assert_eq!(body["model"], "MiniMax-H3");
        assert_eq!(body["content"], json!([{ "type": "text", "text": "a boy playing basketball by the sea" }]));
        assert_eq!(body["duration"], 5);
        // resolution is required upstream: the catalog default fills it.
        assert_eq!(body["resolution"], "768P");
        // text-to-video requires a concrete ratio (not adaptive).
        assert_eq!(body["ratio"], "16:9");
        assert!(body.get("prompt").is_none(), "V2 carries the prompt in content, not a prompt field");
    }

    /// MiniMax-H3-Highspeed and MiniMax-H3-Lite exist only on the V2 video
    /// API ("Currently available: `MiniMax-H3`, `MiniMax-H3-Highspeed`,
    /// `MiniMax-H3-Lite`, `MiniMax-H3-Max`"): each goes there, by its own id.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-11-03)
    #[tokio::test]
    async fn the_new_h3_variants_go_to_the_v2_api() {
        for id in ["minimax/MiniMax-H3-Highspeed", "minimax/MiniMax-H3-Lite"] {
            let server = MockServer::start().await;
            mount_v2_submit(&server, "h3-variant").await;
            let materialized = MaterializedRequest { refs: vec![] };
            make_v2_provider(&server)
                .generate(&ref_schema(id), &make_base("a lighthouse", id), &default_extras(), &materialized)
                .await
                .unwrap_or_else(|e| panic!("{id}: {e:?}"));
            let body = sent_body(&server).await;
            assert_eq!(body["model"], id.trim_start_matches("minimax/"), "{body}");
            assert_eq!(body["resolution"], "768P", "{body}");
        }
    }

    /// Reference-to-video: "`ratio` is optional and defaults to `adaptive` …
    /// `MiniMax-H3-Lite` and `MiniMax-H3-NC` do not support `adaptive` yet;
    /// specify a concrete ratio." So a reference request to either that names
    /// no ratio goes with the row's default; the others still send none, so
    /// `adaptive` applies.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
    #[tokio::test]
    async fn h3_lite_references_never_ride_on_the_adaptive_default() {
        for (id, want) in [
            ("minimax/MiniMax-H3-Lite", Some("16:9")),
            ("minimax/MiniMax-H3-NC", Some("16:9")),
            ("minimax/MiniMax-H3", None),
            ("minimax/MiniMax-H3-MG", None),
            ("minimax/MiniMax-H3-Max-Turbo", None),
        ] {
            let server = MockServer::start().await;
            mount_v2_submit(&server, "h3-ref").await;
            let materialized = MaterializedRequest { refs: vec![url_ref("reference", "https://img.test/r.png")] };
            make_v2_provider(&server)
                .generate(&ref_schema(id), &make_base("a lighthouse", id), &default_extras(), &materialized)
                .await
                .unwrap_or_else(|e| panic!("{id}: {e:?}"));
            let body = sent_body(&server).await;
            assert_eq!(body["ratio"].as_str(), want, "{id}: {body}");
        }
    }

    #[tokio::test]
    async fn h3_max_sends_first_and_last_frames_as_roled_image_items() {
        let server = MockServer::start().await;
        mount_v2_submit(&server, "h3max-task-1").await;

        let provider = make_v2_provider(&server);
        let schema = ref_schema("minimax/MiniMax-H3-Max");
        let base = make_base("a little girl grows up", "minimax/MiniMax-H3-Max");
        let extras = VideoExtras {
            duration_seconds: 6.0,
            aspect_ratio: None,
            resolution: Some("480P".to_string()),
            fps: None,
            extra: None,
            camera: None,
            audio: None,
            r#loop: None,
            source: None,
            direction: None,
            time_range: None,
            replace: None,
        };
        let materialized = MaterializedRequest {
            refs: vec![
                url_ref("first_frame", "https://img.test/start.png"),
                crate::proxy::materializer::MaterializedRef {
                    role: "last_frame".to_string(),
                    form: MaterializedRefForm::Base64("QUJD".to_string()),
                    time_s: None,
                },
            ],
        };

        provider.generate(&schema, &base, &extras, &materialized).await.unwrap();

        let body = sent_body(&server).await;
        assert_eq!(body["model"], "MiniMax-H3-Max");
        assert_eq!(
            body["content"],
            json!([
                { "type": "text", "text": "a little girl grows up" },
                { "type": "image_url", "image_url": { "url": "https://img.test/start.png" }, "role": "first_frame" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,QUJD" }, "role": "last_frame" },
            ])
        );
        assert_eq!(body["duration"], 6);
        assert_eq!(body["resolution"], "480P");
        // image-to-video ignores ratio (always adaptive): none is invented.
        assert!(body.get("ratio").is_none());
        assert!(body.get("first_frame_image").is_none() && body.get("last_frame_image").is_none());
    }

    #[tokio::test]
    async fn h3_sends_reference_images_with_the_reference_image_role() {
        let server = MockServer::start().await;
        mount_v2_submit(&server, "h3-task-ref").await;

        let provider = make_v2_provider(&server);
        let schema = ref_schema("minimax/MiniMax-H3");
        let base = make_base("the character follows reference image 1", "minimax/MiniMax-H3");
        let materialized = MaterializedRequest { refs: vec![url_ref("reference", "https://img.test/a.png"), url_ref("reference", "https://img.test/b.png")] };

        provider.generate(&schema, &base, &default_extras(), &materialized).await.unwrap();

        let body = sent_body(&server).await;
        let content = body["content"].as_array().unwrap();
        assert_eq!(content.len(), 3);
        for item in &content[1..] {
            assert_eq!(item["type"], "image_url");
            assert_eq!(item["role"], "reference_image");
        }
        // reference-to-video defaults ratio to adaptive: none is invented.
        assert!(body.get("ratio").is_none());
        assert!(body.get("subject_reference").is_none());
    }

    #[tokio::test]
    async fn h3_submit_error_surfaces_the_vendor_message() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/video_generation"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "type": "error",
                "error": {
                    "type": "bad_request_error",
                    "message": "invalid params, content must include a non-empty text item (prompt is required) (2013)",
                    "http_code": "400"
                },
                "request_id": "021785229015510a2c883cf675b9804d"
            })))
            .mount(&server)
            .await;

        let provider = make_v2_provider(&server);
        let schema = ref_schema("minimax/MiniMax-H3");
        let base = make_base("x", "minimax/MiniMax-H3");
        let materialized = MaterializedRequest { refs: vec![] };
        let err = provider.generate(&schema, &base, &default_extras(), &materialized).await.unwrap_err();
        match err {
            ProviderError::RequestFailed { message, status_code, retryable, .. } => {
                assert!(message.contains("content must include a non-empty text item"), "{message}");
                assert_eq!(status_code, Some(400));
                assert!(!retryable);
            }
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[tokio::test]
    async fn h3_submit_success_without_a_task_id_is_an_error() {
        let server = MockServer::start().await;
        mount_v2_submit(&server, "").await;

        let provider = make_v2_provider(&server);
        let schema = ref_schema("minimax/MiniMax-H3");
        let base = make_base("x", "minimax/MiniMax-H3");
        let materialized = MaterializedRequest { refs: vec![] };
        let err = provider.generate(&schema, &base, &default_extras(), &materialized).await.unwrap_err();
        assert!(err.to_string().contains("task_id"), "{err}");
        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].url.path(), "/v2/video_generation");
    }

    #[tokio::test]
    async fn h3_poll_maps_the_v2_task_statuses() {
        let server = MockServer::start().await;
        let tasks = [
            ("t-queued", json!({ "task": { "id": "t-queued", "model": "MiniMax-H3", "status": "queued" } })),
            ("t-running", json!({ "task": { "id": "t-running", "model": "MiniMax-H3", "status": "running" } })),
            (
                "t-failed",
                json!({ "task": {
                "id": "t-failed", "model": "MiniMax-H3", "status": "failed",
                "error": { "code": "1026", "message": "video description contains sensitive content" }
            } }),
            ),
            (
                "t-done",
                json!({ "task": {
                "id": "t-done", "model": "MiniMax-H3", "status": "succeeded",
                "content": { "url": "https://cdn.minimax/h3.mp4" }, "task_type": "generation", "modality": "video"
            } }),
            ),
        ];
        for (id, resp) in &tasks {
            Mock::given(method("GET"))
                .and(path(format!("/v2/query/video_generation/{id}")))
                .and(wiremock::matchers::header("Authorization", "Bearer mm-key"))
                .respond_with(ResponseTemplate::new(200).set_body_json(resp.clone()))
                .mount(&server)
                .await;
        }
        let provider = make_v2_provider(&server);

        for id in ["t-queued", "t-running"] {
            let poll = provider.poll_status(&v2_handle(id, "minimax/MiniMax-H3")).await.unwrap();
            assert_eq!(poll.status, GenerationStatus::Processing, "{id}");
            assert!(poll.video_url.is_none());
        }

        let failed = provider.poll_status(&v2_handle("t-failed", "minimax/MiniMax-H3")).await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        assert_eq!(failed.error.as_deref(), Some("video description contains sensitive content"));
        assert_eq!(failed.progress, 100, "W15: a terminal poll is done");

        let done = provider.poll_status(&v2_handle("t-done", "minimax/MiniMax-H3-Max")).await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed);
        assert_eq!(done.video_url.as_deref(), Some("https://cdn.minimax/h3.mp4"));
    }

    /// W14: v1 rate limiting comes as HTTP 200 with "`1002`, Rate limit
    /// triggered, please try again later", or as a plain 429; a gateway's 5xx
    /// page is not JSON. Each turned the call away and may be sent again.
    #[tokio::test]
    async fn a_turned_away_v1_submit_may_be_sent_again() {
        let cases = [
            (200, json!({ "base_resp": { "status_code": 1002, "status_msg": "Rate limit triggered, please try again later" } }).to_string()),
            (429, "too many requests".to_string()),
            (502, "<html>bad gateway</html>".to_string()),
        ];
        for (status, body) in cases {
            let server = MockServer::start().await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(status).set_body_string(body.clone())).mount(&server).await;
            let materialized = MaterializedRequest { refs: vec![] };
            let err = make_provider(&server.uri())
                .generate(&ref_schema("minimax/MiniMax-Hailuo-02"), &make_base("x", "minimax/MiniMax-Hailuo-02"), &make_extras(), &materialized)
                .await
                .unwrap_err();
            assert!(err.is_retryable(), "{status} {body}: {err:?}");
        }
    }

    /// "1024 | internal error", "1033 | system error / mysql failed" and "2066 |
    /// The request timed out while processing" don't say whether a submit was
    /// taken, so it isn't sent again; one refused at a limit or under high load
    /// wasn't, and is.
    /// @see <https://platform.minimax.io/docs/api-reference/errorcode.md> (2026-12-26)
    #[tokio::test]
    async fn a_submit_that_ended_in_an_error_of_minimaxs_own_may_have_been_taken() {
        for (code, lost) in [
            (1001, true),
            (1024, true),
            (1033, true),
            (2066, true),
            (1002, false),
            (1045, false),
            (2045, false),
            (2064, false),
            (1041, false),
            (2046, false),
            (2047, false),
        ] {
            let server = MockServer::start().await;
            let answer = json!({ "base_resp": { "status_code": code, "status_msg": "no" } });
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
            let id = "minimax/MiniMax-Hailuo-02";
            let err = make_provider(&server.uri())
                .generate(&ref_schema(id), &make_base("x", id), &make_extras(), &MaterializedRequest { refs: vec![] })
                .await
                .unwrap_err();
            assert_eq!((matches!(err, ProviderError::Lost { .. }), err.is_retryable()), (lost, !lost), "{code}: {err:?}");
        }
    }

    #[tokio::test]
    async fn h3_succeeded_without_a_content_url_fails_instead_of_polling_forever() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v2/query/video_generation/t-empty"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "task": { "id": "t-empty", "model": "MiniMax-H3", "status": "succeeded", "content": {} }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v2/query/video_generation/t-notask"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&server)
            .await;
        let provider = make_v2_provider(&server);

        let poll = provider.poll_status(&v2_handle("t-empty", "minimax/MiniMax-H3")).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert!(poll.error.unwrap().contains("content.url"));
        assert!(poll.video_url.is_none());

        let err = provider.poll_status(&v2_handle("t-notask", "minimax/MiniMax-H3")).await.unwrap_err();
        assert!(err.to_string().contains("missing task"), "{err}");
    }

    // ─── ByteDance/MiniMax/Vidu audit, 2026-10-30: W7, W11–W13, C6 ──────────

    fn v1_handle(id: &str, model: &str) -> VideoGenerationHandle {
        VideoGenerationHandle { provider_job_id: id.into(), provider: "minimax".into(), model: model.into() }
    }

    /// W7: a Success with no file to fetch is a failure; a file lookup that
    /// fails is asked again next tick, never stored as a video with no URL.
    #[tokio::test]
    async fn a_success_without_a_file_fails_and_a_failed_lookup_is_retried() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/query/video_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "Success", "file_id": "", "base_resp": { "status_code": 0 } })))
            .mount(&server)
            .await;
        let poll = make_provider(&server.uri()).poll_status(&v1_handle("t1", "minimax/MiniMax-Hailuo-02")).await.unwrap();
        assert_eq!((poll.status, poll.progress), (GenerationStatus::Failed, 100));

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/query/video_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "Success", "file_id": "f1", "base_resp": { "status_code": 0 } })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/files/retrieve")).respond_with(ResponseTemplate::new(503)).mount(&server).await;
        let got = make_provider(&server.uri()).poll_status(&v1_handle("t2", "minimax/MiniMax-Hailuo-02")).await;
        assert!(matches!(got, Err(ProviderError::RequestFailed { retryable: true, .. })), "{got:?}");
    }

    /// A job that finished but whose file is gone is a verdict: it fails now,
    /// naming why, so its webhook fires (not a row reaped in silence).
    #[tokio::test]
    async fn a_finished_job_whose_file_is_gone_fails_with_the_reason() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/query/video_generation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "Success", "file_id": "f1", "base_resp": { "status_code": 0 } })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/files/retrieve")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
        let poll = make_provider(&server.uri()).poll_status(&v1_handle("t3", "minimax/MiniMax-Hailuo-02")).await.expect("a verdict");
        assert_eq!(poll.status, GenerationStatus::Failed);
        assert!(poll.error.as_deref().is_some_and(|e| e.contains("file")), "{:?}", poll.error);
    }

    async fn submitted(server: &MockServer) -> Value {
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap()
    }

    async fn accept(server: &MockServer) {
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "task_id": "t", "base_resp": { "status_code": 0, "status_msg": "success" } })))
            .mount(server)
            .await;
    }

    /// W11: S2V-01's request has no `duration` or `resolution`.
    #[tokio::test]
    async fn subject_to_video_sends_no_duration() {
        let server = MockServer::start().await;
        accept(&server).await;
        let refs = MaterializedRequest {
            refs: vec![MaterializedRef { role: "subject".into(), form: MaterializedRefForm::Url("https://x/face.png".into()), time_s: None }],
        };
        make_provider(&server.uri()).generate(&ref_schema("minimax/S2V-01"), &make_base("x", "minimax/S2V-01"), &make_extras(), &refs).await.unwrap();
        let body = submitted(&server).await;
        assert!(body.get("duration").is_none() && body.get("resolution").is_none(), "{body}");
    }

    /// W12: Hailuo takes 6 or 10 s, and only 6 s at 1080P.
    #[tokio::test]
    async fn a_hailuo_length_it_cannot_make_is_refused() {
        let server = MockServer::start().await;
        accept(&server).await;
        let none = MaterializedRequest { refs: vec![] };
        let schema = ref_schema("minimax/MiniMax-Hailuo-02");
        for (secs, res, ok) in [(6.0, "1080P", true), (10.0, "768P", true), (7.0, "768P", false), (10.0, "1080P", false)] {
            let mut extras = make_extras();
            extras.duration_seconds = secs;
            extras.resolution = Some(res.into());
            let got = make_provider(&server.uri()).generate(&schema, &make_base("x", "minimax/MiniMax-Hailuo-02"), &extras, &none).await;
            assert_eq!(got.is_ok(), ok, "{secs} s at {res}: {got:?}");
            if !ok {
                assert!(matches!(got, Err(ProviderError::InvalidRequest(_))), "{got:?}");
            }
        }
    }

    /// W13, C6: a base64 frame goes as a data URI of its own type, and
    /// `fast_pretreatment`, which first-and-last-frame requests do not take,
    /// is not sent with a last frame.
    #[tokio::test]
    async fn frames_go_with_their_own_type_and_only_the_fields_their_mode_takes() {
        use base64::Engine;
        let server = MockServer::start().await;
        accept(&server).await;
        let jpeg = base64::engine::general_purpose::STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1]);
        let refs = MaterializedRequest {
            refs: vec![
                MaterializedRef { role: "first_frame".into(), form: MaterializedRefForm::Base64(jpeg.clone()), time_s: None },
                MaterializedRef { role: "last_frame".into(), form: MaterializedRefForm::Base64(jpeg), time_s: None },
            ],
        };
        let mut extras = make_extras();
        extras.extra = Some(json!({ "fast_pretreatment": true }));
        make_provider(&server.uri())
            .generate(&ref_schema("minimax/MiniMax-Hailuo-02"), &make_base("x", "minimax/MiniMax-Hailuo-02"), &extras, &refs)
            .await
            .unwrap();
        let body = submitted(&server).await;
        assert!(body["first_frame_image"].as_str().unwrap().starts_with("data:image/jpeg;base64,"), "{body}");
        assert!(body.get("fast_pretreatment").is_none(), "{body}");
    }

    /// E4a: where the result goes is litegen's (it polls, then fires the
    /// key's webhook), so MiniMax's `callback_url` is never sent, on either
    /// endpoint; the endpoint's own fields still are.
    #[tokio::test]
    async fn callback_url_is_never_sent_on_either_endpoint() {
        let none = || MaterializedRequest { refs: vec![] };
        let extra = Some(json!({ "callback_url": "https://attacker.example/cb", "prompt_optimizer": false }));
        let v1 = MockServer::start().await;
        accept(&v1).await;
        let mut extras = make_extras();
        extras.extra = extra.clone();
        make_provider(&v1.uri())
            .generate(&ref_schema("minimax/MiniMax-Hailuo-2.3"), &make_base("x", "minimax/MiniMax-Hailuo-2.3"), &extras, &none())
            .await
            .unwrap();
        let v2 = MockServer::start().await;
        mount_v2_submit(&v2, "t").await;
        let mut extras = default_extras();
        extras.extra = extra;
        make_v2_provider(&v2).generate(&ref_schema("minimax/MiniMax-H3"), &make_base("x", "minimax/MiniMax-H3"), &extras, &none()).await.unwrap();
        for body in [submitted(&v1).await, sent_body(&v2).await] {
            assert!(body.get("callback_url").is_none(), "{body}");
            assert_eq!(body["prompt_optimizer"], false, "{body}");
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
                &ref_schema("minimax/MiniMax-Hailuo-02"),
                &make_base("x", "minimax/MiniMax-Hailuo-02"),
                &make_extras(),
                &MaterializedRequest { refs: vec![] },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Lost { .. }), "{err:?}");
    }

    /// MiniMax answers a query it turned away with HTTP 200 and a non-zero
    /// `base_resp.status_code`, no `status`: a passing code (a limit, a timeout,
    /// an internal error, high load) is asked again, never a failed job; any
    /// other code is final. The code is read before the state.
    /// @see <https://platform.minimax.io/docs/api-reference/errorcode.md> (2026-12-26)
    #[tokio::test]
    async fn a_query_turned_away_is_asked_again_not_failed() {
        for (code, retryable) in [
            (1002, true),
            (1001, true),
            (1024, true),
            (1033, true),
            (2066, true),
            (2064, true),
            (1045, true),
            (2045, true),
            (1004, false),
            (2013, false),
            (1041, true),
            (2046, true),
            (2047, true),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "base_resp": { "status_code": code, "status_msg": "turned away" } })))
                .mount(&server)
                .await;
            let handle = VideoGenerationHandle { provider_job_id: "t1".into(), provider: "minimax".into(), model: "minimax/MiniMax-Hailuo-02".into() };
            match make_provider(&server.uri()).poll_status(&handle).await {
                Err(e) => assert_eq!(e.is_retryable(), retryable, "{code}: {e}"),
                Ok(r) => panic!("{code}: a turned-away query is an error, got {:?} {:?}", r.status, r.error),
            }
        }
        // A failed task says why in the same field, and stays a failure.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "Fail", "base_resp": { "status_code": 1027, "status_msg": "sensitive content in the generated video" }
            })))
            .mount(&server)
            .await;
        let handle = VideoGenerationHandle { provider_job_id: "t1".into(), provider: "minimax".into(), model: "minimax/MiniMax-Hailuo-02".into() };
        let r = make_provider(&server.uri()).poll_status(&handle).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Failed);
        assert!(r.error.as_deref().is_some_and(|e| e.contains("sensitive")), "{:?}", r.error);
    }

    // ─── H3 variants, generate_audio, the 01 series (model-drift, 2026-12-23) ─

    /// "This video generation V2 endpoint" serves every H3 model ("Currently
    /// available: `MiniMax-H3`, `MiniMax-H3-Highspeed`, `MiniMax-H3-Lite`,
    /// `MiniMax-H3-Max`, `MiniMax-H3-Max-Turbo`, `MiniMax-H3-MG`,
    /// `MiniMax-H3-NC`"), and the v1 endpoint every other video row: each
    /// catalog row goes to its own, by its own id.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
    #[tokio::test]
    async fn every_video_row_goes_to_the_api_that_serves_it() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let mut v2 = Vec::new();
        for m in catalog.for_provider("minimax").filter(|m| m.media_type == crate::capabilities::MediaType::Video) {
            let native = m.id.trim_start_matches("minimax/");
            assert_eq!(MiniMaxVideoProvider::is_v2(&m.id), native.starts_with("MiniMax-H3"), "{}", m.id);
            if !MiniMaxVideoProvider::is_v2(&m.id) {
                continue;
            }
            let server = MockServer::start().await;
            mount_v2_submit(&server, "h3").await;
            let none = MaterializedRequest { refs: vec![] };
            make_v2_provider(&server)
                .generate(m, &make_base("a lighthouse", &m.id), &default_extras(), &none)
                .await
                .unwrap_or_else(|e| panic!("{}: {e:?}", m.id));
            let body = sent_body(&server).await;
            assert_eq!((body["model"].as_str(), body["resolution"].as_str()), (Some(native), Some("768P")), "{body}");
            v2.push(native.to_string());
        }
        v2.sort();
        assert_eq!(v2, ["MiniMax-H3", "MiniMax-H3-Highspeed", "MiniMax-H3-Lite", "MiniMax-H3-MG", "MiniMax-H3-Max", "MiniMax-H3-Max-Turbo", "MiniMax-H3-NC"]);
    }

    /// "Use the optional `generate_audio` parameter to control whether the
    /// video includes audio: `true` (default) outputs a video with audio;
    /// `false` outputs a silent video." litegen's `audio` goes as it, and
    /// nothing is sent when the caller names none.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
    #[tokio::test]
    async fn audio_goes_as_minimaxs_generate_audio() {
        let id = "minimax/MiniMax-H3";
        for audio in [Some(false), Some(true), None] {
            let server = MockServer::start().await;
            mount_v2_submit(&server, "h3-audio").await;
            let mut extras = default_extras();
            extras.audio = audio;
            extras.extra = Some(json!({ "generate_audio": true, "response_format": "flat" }));
            let none = MaterializedRequest { refs: vec![] };
            make_v2_provider(&server).generate(&ref_schema(id), &make_base("a paper boat", id), &extras, &none).await.unwrap();
            let body = sent_body(&server).await;
            assert_eq!(body["generate_audio"].as_bool(), audio, "{audio:?}: {body}");
            assert!(body.get("audio").is_none(), "MiniMax's field is generate_audio: {body}");
            assert!(body.get("response_format").is_none(), "the poll reads the nested task: {body}");
        }
    }

    /// "Additional generation options for `MiniMax-H3-Max` and
    /// `MiniMax-H3-Max-Turbo`. Currently only `prompt_expansion_mode` is
    /// supported": the key goes inside MiniMax's own `extra` object.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-create.md> (2026-12-23)
    #[tokio::test]
    async fn prompt_expansion_mode_goes_inside_minimaxs_extra() {
        for id in ["minimax/MiniMax-H3-Max", "minimax/MiniMax-H3-Max-Turbo"] {
            let server = MockServer::start().await;
            mount_v2_submit(&server, "h3-expand").await;
            let mut extras = default_extras();
            extras.extra = Some(json!({ "prompt_expansion_mode": "disabled" }));
            let none = MaterializedRequest { refs: vec![] };
            make_v2_provider(&server).generate(&ref_schema(id), &make_base("a paper boat", id), &extras, &none).await.unwrap();
            let body = sent_body(&server).await;
            assert_eq!(body["extra"], json!({ "prompt_expansion_mode": "disabled" }), "{id}: {body}");
            assert!(body.get("prompt_expansion_mode").is_none(), "{id}: {body}");
        }
    }

    /// The v1 pages document each model's default resolution ("`768P`
    /// (default)", and "Other models | `720P` (default)"): a request that
    /// names none sends the row's, so the clip is the one it was priced as.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-t2v.md> (2026-12-23)
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
    #[tokio::test]
    async fn a_v1_clip_with_no_resolution_named_goes_at_the_rows_default() {
        for (id, role, want) in [
            ("minimax/MiniMax-Hailuo-02", None, "768P"),
            ("minimax/MiniMax-Hailuo-2.3", None, "768P"),
            ("minimax/MiniMax-Hailuo-2.3-Fast", Some("first_frame"), "768P"),
            ("minimax/T2V-01", None, "720P"),
            ("minimax/T2V-01-Director", None, "720P"),
            ("minimax/I2V-01", Some("first_frame"), "720P"),
        ] {
            let server = MockServer::start().await;
            accept(&server).await;
            let mut extras = default_extras();
            extras.duration_seconds = 6.0;
            let refs = MaterializedRequest { refs: role.map(|r| url_ref(r, "https://img.test/a.png")).into_iter().collect() };
            make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &extras, &refs).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
            let body = submitted(&server).await;
            assert_eq!((body["resolution"].as_str(), body["duration"].as_i64()), (Some(want), Some(6)), "{id}: {body}");
        }
    }

    /// The 01 series on the v1 endpoint, each by its own id: image-to-video
    /// requires only "- model - first_frame_image", so a request without a
    /// prompt sends none.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-i2v.md> (2026-12-23)
    #[tokio::test]
    async fn the_01_series_goes_to_the_v1_api_with_only_what_each_takes() {
        for id in ["minimax/I2V-01", "minimax/I2V-01-live", "minimax/I2V-01-Director"] {
            let server = MockServer::start().await;
            accept(&server).await;
            let mut extras = default_extras();
            extras.duration_seconds = 6.0;
            extras.extra = Some(json!({ "prompt_optimizer": false }));
            let refs = MaterializedRequest { refs: vec![url_ref("first_frame", "https://img.test/a.png")] };
            make_provider(&server.uri()).generate(&ref_schema(id), &make_base("", id), &extras, &refs).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
            assert_eq!(server.received_requests().await.unwrap()[0].url.path(), "/video_generation", "{id}");
            assert_eq!(
                submitted(&server).await,
                json!({ "model": id.trim_start_matches("minimax/"), "first_frame_image": "https://img.test/a.png", "duration": 6, "resolution": "720P", "prompt_optimizer": false }),
                "{id}"
            );
        }
    }

    /// Both MiniMax adapters check a key by listing one of the account's video
    /// tasks, on the v2 API whose HTTP status is "the real error code"; the
    /// balance endpoint takes only an Admin Key.
    /// @see <https://platform.minimax.io/docs/api-reference/video-generation-v2-list.md> (2026-12-23)
    /// @see <https://platform.minimax.io/docs/api-reference/admin/overview.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_listing_one_video_task() {
        use crate::providers::key_check::testing::{answer, image, reads, video};
        use crate::providers::KeyVerdict::*;
        let error = |kind: &str, message: &str, status: &str| json!({ "type": "error", "error": { "type": kind, "message": message, "http_code": status }, "request_id": "r" });
        reads(
            &[image::<crate::providers::image::minimax::MiniMaxImageProvider>(), video::<MiniMaxVideoProvider>()],
            "GET /v2/query/video_generation?page_num=1&page_size=1",
            ("authorization", "Bearer the-key"),
            &[
                (answer(200, json!({ "items": [], "total": 0 })), Accepted, ""),
                // What a made-up key got on 2026-12-23: the words for a missing one.
                (
                    answer(
                        401,
                        error(
                            "authorized_error",
                            "login fail: Please carry the API secret key in the 'Authorization' field of the request header (1004)",
                            "401",
                        ),
                    ),
                    Refused,
                    "login fail",
                ),
                (answer(402, error("insufficient_balance_error", "insufficient balance (1008)", "402")), Accepted, "no credit: insufficient balance"),
                (answer(429, error("rate_limit_error", "rate limit, please retry later (1002)", "429")), Unknown, "HTTP 429"),
            ],
        )
        .await;
    }
}
