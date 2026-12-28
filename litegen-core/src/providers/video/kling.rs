use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::ModelSchema;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Answer, Call, Refusal, Refused};
use crate::providers::{
    BaseGenerationRequest, Failure, KeyCheck, Made, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult,
    VideoProvider,
};
use crate::proxy::materializer::{MaterializedRefForm, MaterializedRequest};
use crate::types::*;

/// Kling (Kuaishou) video generation provider, on Kling's current API design:
/// the model in the path, an API key as the credential.
///
/// Submit: `POST /text-to-video/<model>` (`prompt`, `settings`),
/// `POST /image-to-video/<model>` (`contents`: the prompt and the frames, or
/// on 4.5 Preview reference images, `settings`) or `POST /omni-video/<model>`
/// (`contents` with frames and reference images; [`route`] picks); the task is
/// the answer's `data.id`. Poll:
/// `GET /tasks?task_ids=<id>` until `data[0].status` is `succeeded`, then read
/// the `outputs[]` entry of `type: video`. Auth: `Authorization: Bearer <API
/// key>` ([`AuthSpec::bearer`]) from the dashboard's `api_keys` pool. The
/// handle is the plain task id; a `text2video/<id>` or `image2video/<id>`
/// handle from a job submitted on the legacy design before 2026-11-03 is
/// still asked after on the legacy path.
///
/// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
///   Verbatim: "API Key (for all models) … API Key authentication must be used to call Kling AI API"
///   Verbatim: "Access Key / Secret Key (API only applicable to legacy version design standards)"
/// @see <https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md> (2026-11-03)
///   Verbatim: "- Method: `POST` - Path: `/text-to-video/kling-3.0` - Auth: `Authorization: Bearer <API_KEY>`"
///   Verbatim (Query Task): "- Method: `GET` - Path: `/tasks`", "`task_ids` … The task ID defined by the
///   system that needs to be queried", "Task status, Enum values: submitted, processing, succeeded, failed"
/// @see <https://kling.ai/document-api/api/video/3-0-omni/image-to-video.md> (2026-11-03)
///   Verbatim: "`contents[].type` … `prompt`, `first_frame`, `last_frame`, `element`"
/// @see <https://kling.ai/document-api/api/video/4-0/video-omni.md> (2026-12-23)
///   Verbatim: "- Method: `POST` - Path: `/omni-video/kling-4.0`"
///   Verbatim: "ensure that `first_frame` is the first image and `last_frame` is the last image in `contents`"
pub struct KlingVideoProvider {
    api: VendorApi,
}

/// "The API endpoint has been changed from https://api.klingai.com to
/// https://api-singapore.klingai.com."
/// @see <https://kling.ai/document-api/api/get-started/authentication.md>
const API_BASE: &str = "https://api-singapore.klingai.com";

/// The path model of each catalog row on the current design (rule 9: one arm
/// per row, never a guess).
/// @see <https://kling.ai/document-api/api/video/2-5-turbo/text-to-video.md> (2026-11-03) — "Path: `/text-to-video/kling-2.5-turbo`"
/// @see <https://kling.ai/document-api/api/video/2-6/text-to-video.md> (2026-11-03) — "Path: `/text-to-video/kling-2.6`"
/// @see <https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md> (2026-11-03) — "Path: `/text-to-video/kling-3.0`"
/// @see <https://kling.ai/document-api/api/video/3-0-turbo/text-to-video.md> (2026-11-03) — "Path: `/text-to-video/kling-3.0-turbo`"
/// @see <https://kling.ai/document-api/api/video/3-0-omni/video-omni.md> (2026-12-23) — "Path: `/omni-video/kling-3.0-omni`"
/// @see <https://kling.ai/document-api/api/video/o1/video-omni.md> (2026-12-23) — "Path: `/omni-video/kling-o1`"
/// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-11-03) — "Path: `/text-to-video/kling-4.0`"
/// @see <https://kling.ai/document-api/api/video/4-0-flash/text-to-video.md> (2026-12-23) — "Path: `/text-to-video/kling-4.0-flash`"
/// @see <https://kling.ai/document-api/api/video/4-5-preview/text-to-video.md> (2026-12-23) — "Path: `/text-to-video/kling-4.5-preview`"
/// Prices: <https://kling.ai/document-api/pricing/base/video.md>.
pub(crate) fn path_model(model_id: &str) -> Option<&'static str> {
    match model_id {
        "kling/video-kling-v2-5-turbo" => Some("kling-2.5-turbo"),
        "kling/video-kling-v2-6" => Some("kling-2.6"),
        "kling/video-kling-v3" => Some("kling-3.0"),
        "kling/video-kling-v3-turbo" => Some("kling-3.0-turbo"),
        "kling/video-kling-v3-omni" => Some("kling-3.0-omni"),
        "kling/video-kling-o1" => Some("kling-o1"),
        "kling/video-kling-v4" => Some("kling-4.0"),
        "kling/video-kling-v4-flash" => Some("kling-4.0-flash"),
        "kling/video-kling-v4-5-preview" => Some("kling-4.5-preview"),
        _ => None,
    }
}

/// The endpoint a request goes to, and what follows from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// `/text-to-video/<model>`: a top-level `prompt`.
    Text,
    /// `/image-to-video/<model>`: frames in `contents`, which set the clip's
    /// shape (`shaped`), or on 4.5 Preview reference images, which don't.
    Image { shaped: bool },
    /// `/omni-video/<model>`: `contents` with reference images. `shaped`: a
    /// first frame sets the clip's shape, so no ratio goes with it.
    Omni { shaped: bool },
}

/// Kling's endpoint for a model and its images. Kling 3.0 Omni and O1 have
/// only `/omni-video`; the others go there when a reference image does ("To
/// provide reference images, videos, or elements, use the Omni Reference
/// Generation endpoint."), but for 4.5 Preview, which has none and takes them on
/// `/image-to-video` ("This endpoint supports two scenarios: first/last frame
/// and multi-image reference."). On 3.0 Omni and O1 the ratio is for a request
/// with no first frame ("When there is no first frame or reference video, the
/// current parameter is required."); on Kling 4.0 it applies beside one.
/// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/3-0-omni/video-omni.md> (2026-12-23)
/// @see <https://kling.ai/document-api/api/video/4-5-preview/image-to-video.md> (2026-12-27)
fn route(native: &str, first: bool, references: bool) -> Route {
    match (native, references, first) {
        ("kling-3.0-omni" | "kling-o1", _, _) => Route::Omni { shaped: first },
        ("kling-4.5-preview", true, _) => Route::Image { shaped: false },
        (_, true, _) => Route::Omni { shaped: false },
        (_, false, true) => Route::Image { shaped: true },
        (_, false, false) => Route::Text,
    }
}

/// The `contents` that take reference images: the prompt, the first frame, the reference images in the
/// caller's order, the last frame ("ensure that `first_frame` is the first
/// image and `last_frame` is the last image in `contents`"). Each reference is
/// named `image_1`, `image_2`, … ("The id field is required when multiple
/// middle_frame or refer_image inputs are provided."), so a prompt can cite it
/// as `@image_1`. TokenHub's Kling routes send the same list.
/// @see <https://kling.ai/document-api/api/video/4-0/video-omni.md> (2026-12-23)
pub(crate) fn omni_contents(prompt: &str, first: Option<String>, references: Vec<String>, tail: Option<String>) -> Value {
    let mut contents = vec![json!({ "type": "prompt", "text": prompt })];
    contents.extend(first.map(|u| json!({ "type": "first_frame", "url": u })));
    contents.extend(references.into_iter().enumerate().map(|(i, u)| json!({ "type": "refer_image", "url": u, "id": format!("image_{}", i + 1) })));
    contents.extend(tail.map(|u| json!({ "type": "last_frame", "url": u })));
    Value::Array(contents)
}

/// Whether an image starts the clip: any but a last frame or a reference
/// (as [`kling_frames`] reads them).
fn starts_the_clip(role: &str) -> bool {
    !matches!(role, "last_frame" | "reference")
}

/// The error for a Kling credential without an API key. "API Key
/// authentication must be used to call Kling AI API"; an access / secret key
/// pair is "only applicable to legacy version design standards", so a
/// credential that is only such a pair (an org's stored pair, from before
/// 2026-11-03) says what to store instead.
/// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
fn no_api_key(creds: &ProviderCredentials) -> ProviderError {
    let pair = creds.key_id.is_some() || creds.key_secret.is_some() || !creds.credential_sets.is_empty();
    ProviderError::NotConfigured(if pair {
        "kling: this credential is an access/secret key pair, which works only on Kling's legacy API; store a Kling API key instead".into()
    } else {
        "kling: no API key".into()
    })
}

/// Kling's API, for a call of either of its adapters, or why there is no key to
/// make one with.
pub(crate) fn kling_api(api: &VendorApi) -> Result<&VendorApi, ProviderError> {
    match api.config() {
        Some(config) if !api.is_configured() => Err(no_api_key(&config.credentials)),
        _ => Ok(api),
    }
}

/// Whether Kling takes the key, for both its adapters.
pub(crate) async fn check_key(api: &VendorApi) -> KeyCheck {
    match kling_api(api) {
        Ok(api) => api.check_key(&crate::providers::image::kling::KEY_QUESTION).await,
        Err(e) => KeyCheck::unknown(format!("Kling can't be asked about the key: {e}")),
    }
}

impl KlingVideoProvider {
    pub fn new() -> Self {
        Self { api: VendorApi::new("kling", API_BASE, AuthSpec::bearer(), Duration::from_secs(120)) }
    }

    /// One poll. An error is an error, never a job still processing until the
    /// reaper.
    async fn poll(&self, request: reqwest::RequestBuilder) -> Result<Value, ProviderError> {
        send(request, "Kling", Call::Free).await?.json_unless(kling_refusal)
    }

    /// A job submitted on the legacy design before 2026-11-03
    /// (`GET /v1/videos/{kind}/{task_id}`; task_status submitted |
    /// processing | succeed | failed). Kling's API key is "for all models".
    async fn poll_legacy(&self, handle: &str) -> Result<VideoGenerationPollResult, ProviderError> {
        let data = self.poll(kling_api(&self.api)?.get(&format!("v1/videos/{handle}"))?).await?;
        let video_url = data["data"]["task_result"]["videos"][0]["url"].as_str().map(String::from);
        let status = match (data["data"]["task_status"].as_str(), &video_url) {
            (Some("succeed"), Some(_)) => GenerationStatus::Completed,
            (Some("succeed"), None) => return Ok(finished_without_a_video(&data)),
            (Some("failed"), _) => GenerationStatus::Failed,
            (Some("submitted"), _) => GenerationStatus::Pending,
            (Some("processing"), _) => GenerationStatus::Processing,
            (other, _) => return Ok(super::unknown_state("kling", other)),
        };
        Ok(VideoGenerationPollResult {
            status,
            progress: if status == GenerationStatus::Completed { 100 } else { 50 },
            video_url,
            video_data: None,
            content_type: Some("video/mp4".into()),
            error: (status == GenerationStatus::Failed).then(|| task_failure(&data["data"], &data["data"]["task_status_msg"])),
            metadata: HashMap::new(),
        })
    }
}

/// An image as Kling's `contents[].url` takes it: "The content of the input
/// can be provided via URL or Base64" — raw base64 on Kling's own API, a data
/// URI where a reseller asks for one (TokenHub: "Base64：…
/// 格式要求：data:image/<图片格式>;base64").
pub(crate) fn kling_image(form: &MaterializedRefForm, data_uri: bool) -> String {
    if data_uri {
        form.to_url()
    } else {
        form.to_base64()
    }
}

/// The first and last frames of a request, as [`kling_image`] sends them. A
/// `reference` image is neither.
pub(crate) fn kling_frames(materialized: &MaterializedRequest, data_uri: bool) -> (Option<String>, Option<String>) {
    let mut first = None;
    let mut tail = None;
    for r in &materialized.refs {
        let img = kling_image(&r.form, data_uri);
        if r.role == "last_frame" {
            tail = Some(img);
        } else if starts_the_clip(&r.role) {
            first = Some(img);
        }
    }
    (first, tail)
}

/// Kling's `settings`: "`settings.duration` | int", "`settings.resolution` …
/// `720p`, `1080p`[, `4k`]", "`settings.aspect_ratio`" (text-to-video only:
/// image-to-video takes the frames' shape), "`settings.audio` … `native`,
/// `off`" (only the rows that declare `audio`), and the endpoint's own
/// settings from `extra` (Kling 3.0's `multi_shot`), which cannot replace one
/// litegen sets (rule 11). The same shape on Kling's API and TokenHub's.
pub(crate) fn kling_settings(model: &ModelSchema, extras: &VideoExtras, image: bool) -> Value {
    let mut settings = json!({ "duration": extras.duration_seconds as i64 });
    if let (false, Some(ar)) = (image, extras.aspect_ratio.as_deref()) {
        settings["aspect_ratio"] = Value::String(ar.to_string());
    }
    // The row's default when none is asked (E10): the clip is made at the
    // resolution it was quoted and charged at, not at Kling's own default.
    if let Some(res) = extras.resolution.as_deref().or(model.string_default("resolution")) {
        settings["resolution"] = Value::String(res.to_string());
    }
    // PixelGenie L10: native audio is Kling's `settings.audio`, native or off.
    if let Some(audio) = extras.audio {
        settings["audio"] = Value::String(if audio { "native" } else { "off" }.to_string());
    }
    if let Some(obj) = settings.as_object_mut() {
        let owned = |k: &str| matches!(k, "duration" | "aspect_ratio" | "resolution" | "audio");
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
            obj.insert(k.clone(), v.clone());
        }
    }
    settings
}

/// Image-to-video's `contents`: the prompt and the frames, the first frame
/// before the last ("Required in the first_frame, optional in the last_frame").
pub(crate) fn kling_contents(prompt: &str, first: Option<String>, tail: Option<String>) -> Value {
    let mut contents = vec![json!({ "type": "prompt", "text": prompt })];
    contents.extend(first.map(|u| json!({ "type": "first_frame", "url": u })));
    contents.extend(tail.map(|u| json!({ "type": "last_frame", "url": u })));
    Value::Array(contents)
}

/// The poll answer of Kling's current design (`data[]`: "Task status, Enum
/// values: submitted, processing, succeeded, failed", `outputs[].url`), as a
/// job verdict. `vendor` names who answered (kling, or a reseller).
pub(crate) fn kling_task_result(data: &Value, job: &str, vendor: &str) -> Result<VideoGenerationPollResult, ProviderError> {
    // A task the answer does not list can never be learned: the poller reaps it.
    let tasks = data["data"].as_array().cloned().unwrap_or_default();
    let Some(task) = tasks.iter().find(|t| t["id"].as_str() == Some(job)).or(tasks.first()) else {
        return Err(ProviderError::RequestFailed {
            message: format!("{vendor} knows no Kling task {job}"),
            status_code: None,
            provider_error: Some(data.clone()),
            retryable: false,
        });
    };
    let video_url = task["outputs"].as_array().and_then(|outs| outs.iter().find(|o| o["type"] == "video")).and_then(|o| o["url"].as_str()).map(String::from);
    let status = match (task["status"].as_str(), &video_url) {
        (Some("succeeded"), Some(_)) => GenerationStatus::Completed,
        (Some("succeeded"), None) => return Ok(finished_without_a_video(task)),
        (Some("failed"), _) => GenerationStatus::Failed,
        (Some("submitted"), _) => GenerationStatus::Pending,
        (Some("processing"), _) => GenerationStatus::Processing,
        (other, _) => return Ok(super::unknown_state(vendor, other)),
    };
    Ok(VideoGenerationPollResult {
        status,
        progress: if status == GenerationStatus::Completed { 100 } else { 50 },
        video_url,
        video_data: None,
        content_type: Some("video/mp4".into()),
        // "Task status information, displaying the failure reason when the task fails".
        error: (status == GenerationStatus::Failed).then(|| task_failure(task, &task["message"])),
        metadata: HashMap::new(),
    })
}

/// Kling's word on a `task` it failed: its `reason`, where it gave one, and what
/// it deducted for the task all the same, which its answer says: `billing[]`
/// ("Deduction amount"), or on the older design "The deduction units of task" and
/// the "Balance deduction discount price".
/// @see <https://kling.ai/document-api/api/image/4-0/image-generation/query-image-generation-single.md> (2026-12-26)
/// @see <https://kling.ai/document-api/api/image/2-1/image-generation/query-image-generation-single.md> (2026-12-26)
pub(crate) fn task_failure(task: &Value, reason: &Value) -> Failure {
    let why = reason.as_str().filter(|m| !m.is_empty()).unwrap_or("Kling failed the task and gave no reason");
    let billing = task["billing"].as_array().into_iter().flatten().map(|account| &account["amount"]);
    let mut deducted = billing.chain([&task["final_unit_deduction"], &task["final_balance_deduction"]["quota"]]);
    let charged = deducted.any(|amount| amount.as_str().and_then(|a| a.trim().parse::<f64>().ok()).is_some_and(|a| a > 0.0));
    Failure::new(why, if charged { Made::Maybe } else { Made::Nothing })
}

/// A task Kling calls finished but that names no video: the job ends, with
/// Kling's answer, instead of a completed row with no result.
fn finished_without_a_video(answer: &Value) -> VideoGenerationPollResult {
    VideoGenerationPollResult {
        status: GenerationStatus::Failed,
        progress: 100,
        video_url: None,
        video_data: None,
        content_type: None,
        error: Some(format!("Kling finished the task with no video: {}", answer.to_string().chars().take(300).collect::<String>()).into()),
        metadata: HashMap::new(),
    }
}

/// Kling's own refusal, by the `code` in its answer's body, whatever the HTTP
/// status. A request that a rate limit (1302-1304) or maintenance (5001) turned
/// away was not accepted, and may be sent again. With an error or a time-out of
/// its server's (5000, 5002) Kling doesn't say whether it had accepted a submit.
/// Any other code is a verdict on the request (bad key 1000-1004, task not found
/// 1203, …). Every answer of Kling's own has a code, 0 when it took the call:
/// one without doesn't say whether a submit was taken either.
///
/// @see <https://kling.ai/document-api/api/get-started/error-codes.md> (2026-12-26) — "429 | 1302 | … Too many
///   requests; rate limit exceeded", "500 | 5000 | … Server internal error", "503 | 5001 | … Server temporarily
///   unavailable, usually due to maintenance", "504 | 5002 | … Server internal timeout, usually due to a backlog"
pub(crate) fn kling_refusal(answer: &Answer) -> Option<Refusal> {
    match answer.json.as_ref()?["code"].as_i64() {
        Some(0) => None,
        Some(code) => {
            let refused = match code {
                1302..=1304 | 5001 => Refused::ForNow,
                5000 | 5002 => Refused::Unsaid,
                _ => Refused::ForGood,
            };
            Some(Refusal { why: format!("{} (code {code})", answer.words()), refused })
        }
        None if answer.status.is_success() => {
            let refused = if answer.call == Call::Billed { Refused::Unsaid } else { Refused::ForGood };
            Some(Refusal { why: format!("no code in {}", answer.words()), refused })
        }
        None => None,
    }
}

impl Default for KlingVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for KlingVideoProvider {
    fn name(&self) -> &str {
        "kling"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What Kling cannot make, refused before anything is quoted, reserved
    /// or sent (it would bill, or reject, a request litegen can tell is
    /// wrong); `generate` asks it first.
    /// @see <https://kling.ai/document-api/guides/capability-map/video.md> (2026-11-03) — "First/Last Frame …
    ///   Kling 2.6: Supported: Only supports 1080P silent videos | Kling 2.5 Turbo: Supported: Only
    ///   supports 1080P"; "| Kling 2.6 | … | 5s, 10s |", "| Kling 2.5 Turbo | … | 5s, 10s |"
    /// @see <https://kling.ai/document-api/api/video/2-6/text-to-video.md> (2026-11-03) — "When generating
    ///   videos with native audio, only 1080P resolution is supported."
    /// @see <https://kling.ai/document-api/api/video/o1/video-omni.md> (2026-12-23) — "When using the first
    ///   frame to generate a video without any other reference images (refer_image) or videos …, only
    ///   5-second or 10-second videos can be generated."; "When using both the first and last frames, no
    ///   additional reference images can be added."
    /// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-12-23) — "hdr is supported
    ///   only when settings.resolution is 1080p or 4k."
    fn preflight(&self, model: &ModelSchema, _base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some(native) = path_model(&model.id) else { return Ok(()) };
        // As `kling_frames` reads them.
        let (first, tail) = (roles.iter().any(|r| starts_the_clip(r)), roles.contains(&"last_frame"));
        let references = roles.contains(&"reference");
        let refuse = |why: String| Err(ProviderError::InvalidRequest(format!("{}: {why}", model.id)));
        if tail && !first {
            return refuse("a last_frame needs a first_frame (last-frame-only video is not supported)".into());
        }
        let at_1080 = extras.resolution.as_deref() == Some("1080p");
        let audio_on = extras.audio == Some(true);
        if matches!(native, "kling-2.5-turbo" | "kling-2.6") {
            if tail && !at_1080 {
                return refuse("first and last frames need resolution 1080p".into());
            }
            if ![5.0, 10.0].contains(&extras.duration_seconds) {
                return refuse(format!("{} s is not a length it makes (5 or 10 s)", extras.duration_seconds));
            }
        }
        if native == "kling-2.6" && audio_on && (!at_1080 || tail) {
            return refuse("native audio needs resolution 1080p, and no last frame".into());
        }
        if native == "kling-o1" && first {
            if tail && references {
                return refuse("no reference images go with a first and last frame".into());
            }
            if !tail && !references && ![5.0, 10.0].contains(&extras.duration_seconds) {
                return refuse(format!("{} s is not a length it makes from a first frame alone (5 or 10 s)", extras.duration_seconds));
            }
        }
        let hdr = extras.extra.as_ref().and_then(|e| e["dynamic_range"].as_str()) == Some("hdr");
        if hdr && extras.resolution.as_deref().or(model.string_default("resolution")) == Some("720p") {
            return refuse("HDR (dynamic_range hdr) needs resolution 1080p or 4k".into());
        }
        if extras.duration_seconds.fract() != 0.0 {
            return refuse(format!("{} s is not a whole number of seconds", extras.duration_seconds));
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
        let native = path_model(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "kling".into() })?;
        // The quote asked the same before anything was reserved.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;

        // The frames and the reference images pick the endpoint.
        let (first, tail) = kling_frames(materialized, false);
        let references: Vec<String> = materialized.refs.iter().filter(|r| r.role == "reference").map(|r| kling_image(&r.form, false)).collect();
        let route = route(native, first.is_some(), !references.is_empty());

        // `settings`: "`settings.duration` | int", "`settings.resolution` …
        // `720p`, `1080p`[, `4k`]", "`settings.aspect_ratio`" (not where the
        // frames set the shape), "`settings.audio` … `native`, `off`" (2.6, 3.0
        // and 3.0 Omni; only their rows declare `audio`).
        let shaped = matches!(route, Route::Image { shaped: true } | Route::Omni { shaped: true });
        let mut settings = kling_settings(model, extras, shaped);
        // 3.0 Omni and O1: "When there is no first frame or reference video, the
        // current parameter is required.", so the row's default when none is
        // asked. Elsewhere it is optional.
        if let (Route::Omni { shaped: false }, "kling-3.0-omni" | "kling-o1", None, Some(ratio)) =
            (route, native, extras.aspect_ratio.as_deref(), model.string_default("aspect_ratio"))
        {
            settings["aspect_ratio"] = Value::String(ratio.to_string());
        }

        let wire = self.api.wire_model(&model.id, native);
        let (path, body) = match route {
            // The prompt and the images are `contents` items, the first frame
            // before the last ("Required in the first_frame, optional in the
            // last_frame").
            Route::Image { .. } | Route::Omni { .. } => {
                let endpoint = if matches!(route, Route::Image { .. }) { "image-to-video" } else { "omni-video" };
                let contents = omni_contents(&base.prompt, first, references, tail);
                (format!("{endpoint}/{wire}"), json!({ "contents": contents, "settings": settings }))
            }
            Route::Text => (format!("text-to-video/{wire}"), json!({ "prompt": base.prompt, "settings": settings })),
        };

        let request = with_json(kling_api(&self.api)?.post(&path)?, body);
        let submit = send(request, "Kling", Call::Billed).await?.json_unless(kling_refusal)?;

        // "data": { "id": "string", // The task ID generated by the system }
        Ok(VideoGenerationHandle { provider_job_id: job_id(&submit, "/data/id", "Kling")?, provider: "kling".to_string(), model: model.id.clone() })
    }

    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let job = handle.provider_job_id.as_str();
        if job.starts_with("text2video/") || job.starts_with("image2video/") {
            return self.poll_legacy(job).await;
        }
        let data = self.poll(kling_api(&self.api)?.get("tasks")?.query(&[("task_ids", job)])).await?;
        kling_task_result(&data, job, "kling")
    }

    async fn check_key(&self) -> KeyCheck {
        check_key(&self.api).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    /// "API Key authentication must be used to call Kling AI API": the
    /// dashboard's pool (`api_keys`), as a BYO credential arrives.
    fn make_provider(api_base: &str) -> KlingVideoProvider {
        let mut p = KlingVideoProvider::new();
        let cfg = ProviderInstanceConfig {
            api_base: Some(api_base.to_string()),
            api_keys: vec![crate::types::ApiKeyEntry { key: "kling-key".into(), weight: 1, label: None }],
            ..Default::default()
        };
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

    fn frame(role: &str) -> crate::proxy::materializer::MaterializedRef {
        crate::proxy::materializer::MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(format!("https://x/{role}.png")), time_s: None }
    }

    fn refs(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest { refs: roles.iter().map(|r| frame(r)).collect() }
    }

    /// Kling accepts every submit with the current design's envelope.
    async fn accepting() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "id": "t1", "status": "submitted" } })))
            .mount(&server)
            .await;
        server
    }

    async fn bodies(server: &MockServer) -> Vec<(String, Value)> {
        server.received_requests().await.unwrap().iter().map(|r| (r.url.path().to_string(), serde_json::from_slice::<Value>(&r.body).unwrap())).collect()
    }

    // ─── Kling's current API design, 2026-11-03 ─────────────────────────────

    /// Text-to-video on the current design: "- Path: `/text-to-video/kling-2.6`
    /// - Auth: `Authorization: Bearer <API_KEY>`", a top-level `prompt` and a
    /// `settings` object; the task comes back as `data.id` and is asked after
    /// at "`GET` … `/tasks`" with `task_ids`, finishing as `succeeded` with the
    /// video in `outputs`.
    /// @see <https://kling.ai/document-api/api/video/2-6/text-to-video.md> (2026-11-03)
    #[tokio::test]
    async fn text_to_video_goes_to_the_models_path_with_the_api_key_and_polls_tasks() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/text-to-video/kling-2.6"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "id": "kv-1", "status": "submitted" } })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/tasks"))
            .and(query_param("task_ids", "kv-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": 0, "data": [{ "id": "kv-1", "status": "succeeded",
                    "outputs": [{ "type": "video", "id": "v1", "url": "https://cdn.kling/v.mp4", "duration": "5" }] }]
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let id = "kling/video-kling-v2-6";
        let mut extras = make_extras();
        extras.audio = Some(false);
        let handle = provider.generate(&ref_schema(id), &make_base("a phoenix rising", id), &extras, &refs(&[])).await.unwrap();
        assert_eq!(handle.provider_job_id, "kv-1");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Bearer kling-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(
            body,
            json!({ "prompt": "a phoenix rising", "settings": { "duration": 5, "aspect_ratio": "16:9", "resolution": "720p", "audio": "off" } }),
            "no model_name, mode, sound or negative_prompt: the current body has none; the row's resolution when none is asked (E10)"
        );

        let poll = provider.poll_status(&handle).await.unwrap();
        assert_eq!((poll.status, poll.video_url.as_deref(), poll.progress), (GenerationStatus::Completed, Some("https://cdn.kling/v.mp4"), 100));
    }

    /// Image-to-video: "`contents[].type` … `prompt`, `first_frame`,
    /// `last_frame`", each frame as `{type, url}` ("The content of the input
    /// can be provided via URL or Base64"), in that order whatever order the
    /// caller listed them; the frames give the shape, so no aspect_ratio.
    /// @see <https://kling.ai/document-api/api/video/3-0-omni/image-to-video.md> (2026-11-03)
    #[tokio::test]
    async fn image_to_video_sends_contents_with_the_first_frame_first() {
        let server = accepting().await;
        let id = "kling/video-kling-v3";
        let mut extras = make_extras();
        extras.resolution = Some("1080p".into());
        make_provider(&server.uri())
            .generate(&ref_schema(id), &make_base("a lantern drifts", id), &extras, &refs(&["last_frame", "first_frame"]))
            .await
            .unwrap();
        let (route, body) = bodies(&server).await.remove(0);
        assert_eq!(route, "/image-to-video/kling-3.0");
        assert_eq!(
            body["contents"],
            json!([
                { "type": "prompt", "text": "a lantern drifts" },
                { "type": "first_frame", "url": "https://x/first_frame.png" },
                { "type": "last_frame", "url": "https://x/last_frame.png" },
            ]),
            "{body}"
        );
        assert_eq!(body["settings"], json!({ "duration": 5, "resolution": "1080p" }), "{body}");
        assert!(body.get("prompt").is_none(), "image-to-video's prompt is a contents item: {body}");
    }

    /// The canonical `resolution` goes as `settings.resolution` as it is
    /// ("`settings.resolution` … `720p`, `1080p`, `4k`"), `extra` cannot
    /// replace a setting litegen owns, and Kling 3.0's `multi_shot` ("Whether
    /// to generate multi-shot video") goes inside `settings`.
    /// @see <https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md> (2026-11-03)
    #[tokio::test]
    async fn resolution_and_multi_shot_go_in_settings() {
        let server = accepting().await;
        let id = "kling/video-kling-v3";
        let mut extras = make_extras();
        extras.resolution = Some("4k".into());
        extras.extra = Some(json!({ "multi_shot": false, "resolution": "720p", "duration": 15 }));
        make_provider(&server.uri()).generate(&ref_schema(id), &make_base("x", id), &extras, &refs(&[])).await.unwrap();
        let (route, body) = bodies(&server).await.remove(0);
        assert_eq!(route, "/text-to-video/kling-3.0");
        assert_eq!(body["settings"], json!({ "duration": 5, "aspect_ratio": "16:9", "resolution": "4k", "multi_shot": false }), "{body}");
        assert!(body.get("multi_shot").is_none() && body.get("mode").is_none(), "{body}");
    }

    /// E10: a clip asked without a `resolution` is quoted and charged at the
    /// row's default (`params.resolution.default`), so Kling is sent that
    /// default instead of being left to pick its own ("`settings.resolution`
    /// | string | No | `720p`"), on text and image alike; 4.0's row says 1080p.
    /// @see <https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md> (drift snapshot `kling/t2v-3-0.txt`, 2026-10-30)
    #[tokio::test]
    async fn an_unasked_resolution_is_sent_at_the_rows_default() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let (v3, v4) = ("kling/video-kling-v3", "kling/video-kling-v4");
        p.generate(&ref_schema(v3), &make_base("x", v3), &make_extras(), &refs(&[])).await.unwrap();
        p.generate(&ref_schema(v3), &make_base("x", v3), &make_extras(), &refs(&["first_frame"])).await.unwrap();
        p.generate(&ref_schema(v4), &make_base("x", v4), &make_extras(), &refs(&[])).await.unwrap();
        let sent: Vec<Value> = bodies(&server).await.into_iter().map(|(_, b)| b["settings"]["resolution"].clone()).collect();
        assert_eq!(sent, [json!("720p"), json!("720p"), json!("1080p")]);
    }

    /// Kling 4.0 goes to its own path ("Path: `/text-to-video/kling-4.0`")
    /// with what only it takes — `21:9` and up to 30 s — and 3.0 Turbo to
    /// `/image-to-video/kling-3.0-turbo` with no audio switch.
    /// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-11-03)
    /// @see <https://kling.ai/document-api/api/video/3-0-turbo/image-to-video.md> (2026-11-03)
    #[tokio::test]
    async fn the_new_models_go_to_their_own_paths() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let mut wide = make_extras();
        wide.aspect_ratio = Some("21:9".into());
        wide.duration_seconds = 30.0;
        wide.resolution = Some("720p".into());
        p.generate(&ref_schema("kling/video-kling-v4"), &make_base("x", "kling/video-kling-v4"), &wide, &refs(&[])).await.unwrap();
        p.generate(&ref_schema("kling/video-kling-v3-turbo"), &make_base("x", "kling/video-kling-v3-turbo"), &make_extras(), &refs(&["first_frame"]))
            .await
            .unwrap();
        let sent = bodies(&server).await;
        assert_eq!(sent[0].0, "/text-to-video/kling-4.0");
        assert_eq!(sent[0].1["settings"], json!({ "duration": 30, "aspect_ratio": "21:9", "resolution": "720p" }));
        assert_eq!(sent[1].0, "/image-to-video/kling-3.0-turbo");
        assert!(sent[1].1["settings"].get("audio").is_none(), "{}", sent[1].1);
    }

    // ─── Kling 4.0 Flash, 4.5 Preview, 3.0 Omni and O1, 2026-12-23 ──────────

    /// Kling 4.0 Flash and 4.5 Preview go to their own paths ("Path:
    /// `/text-to-video/kling-4.0-flash`", "Path:
    /// `/image-to-video/kling-4.5-preview`") at their own lengths and tiers,
    /// and 4.0 at 4k; 4.5's ratio, `adaptive` by default, goes only when asked.
    /// @see <https://kling.ai/document-api/api/video/4-0-flash/text-to-video.md> (2026-12-23)
    /// @see <https://kling.ai/document-api/api/video/4-5-preview/image-to-video.md> (2026-12-23)
    /// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-12-23)
    #[tokio::test]
    async fn kling_4_0_flash_and_4_5_preview_go_to_their_own_paths() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let (flash, preview, v4) = ("kling/video-kling-v4-flash", "kling/video-kling-v4-5-preview", "kling/video-kling-v4");
        let mut long = make_extras();
        long.duration_seconds = 20.0;
        p.generate(&ref_schema(flash), &make_base("x", flash), &long, &refs(&[])).await.unwrap();
        let mut draft = make_extras();
        draft.duration_seconds = 45.0;
        draft.resolution = Some("480p".into());
        p.generate(&ref_schema(preview), &make_base("x", preview), &draft, &refs(&["last_frame", "first_frame"])).await.unwrap();
        let mut shapeless = make_extras();
        shapeless.aspect_ratio = None;
        shapeless.duration_seconds = 30.0;
        p.generate(&ref_schema(preview), &make_base("x", preview), &shapeless, &refs(&[])).await.unwrap();
        let mut uhd = make_extras();
        uhd.resolution = Some("4k".into());
        p.generate(&ref_schema(v4), &make_base("x", v4), &uhd, &refs(&[])).await.unwrap();
        let sent = bodies(&server).await;
        assert_eq!(
            (sent[0].0.as_str(), &sent[0].1["settings"]),
            ("/text-to-video/kling-4.0-flash", &json!({ "duration": 20, "aspect_ratio": "16:9", "resolution": "720p" }))
        );
        assert_eq!((sent[1].0.as_str(), &sent[1].1["settings"]), ("/image-to-video/kling-4.5-preview", &json!({ "duration": 45, "resolution": "480p" })));
        assert_eq!(sent[1].1["contents"][1]["type"], "first_frame", "{}", sent[1].1);
        assert_eq!(sent[1].1["contents"][2]["type"], "last_frame", "{}", sent[1].1);
        assert_eq!((sent[2].0.as_str(), &sent[2].1["settings"]), ("/text-to-video/kling-4.5-preview", &json!({ "duration": 30, "resolution": "1080p" })));
        assert_eq!(sent[3].1["settings"]["resolution"], "4k", "{}", sent[3].1);
    }

    /// A reference image sends the request to `/omni-video/<model>`: "ensure
    /// that `first_frame` is the first image and `last_frame` is the last
    /// image in `contents`", each `refer_image` with the `id` a prompt cites
    /// ("The id field is required when multiple middle_frame or refer_image
    /// inputs are provided."), and a ratio that applies beside a frame there.
    /// @see <https://kling.ai/document-api/api/video/4-0/video-omni.md> (2026-12-23)
    #[tokio::test]
    async fn reference_images_go_to_omni_video_between_the_frames() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let id = "kling/video-kling-v4";
        let mut extras = make_extras();
        extras.aspect_ratio = Some("9:16".into());
        let materialized = refs(&["reference", "last_frame", "reference", "first_frame"]);
        p.generate(&ref_schema(id), &make_base("@image_1 meets @image_2", id), &extras, &materialized).await.unwrap();
        let (route, body) = bodies(&server).await.remove(0);
        assert_eq!(route, "/omni-video/kling-4.0");
        assert_eq!(
            body,
            json!({
                "contents": [
                    { "type": "prompt", "text": "@image_1 meets @image_2" },
                    { "type": "first_frame", "url": "https://x/first_frame.png" },
                    { "type": "refer_image", "url": "https://x/reference.png", "id": "image_1" },
                    { "type": "refer_image", "url": "https://x/reference.png", "id": "image_2" },
                    { "type": "last_frame", "url": "https://x/last_frame.png" },
                ],
                "settings": { "duration": 5, "aspect_ratio": "9:16", "resolution": "1080p" },
            })
        );
    }

    /// Kling 4.5 Preview has no `/omni-video`: its reference images go to
    /// `/image-to-video`, each with the `id` a prompt cites ("required for each
    /// image in the multi-image reference scenario"), and there alone a ratio
    /// goes with them ("Only effective in the multi-image reference scenario").
    /// @see <https://kling.ai/document-api/api/video/4-5-preview/image-to-video.md> (2026-12-27)
    #[tokio::test]
    async fn kling_4_5_preview_takes_its_reference_images_on_image_to_video() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let id = "kling/video-kling-v4-5-preview";
        let mut extras = make_extras();
        extras.aspect_ratio = Some("9:16".into());
        p.generate(&ref_schema(id), &make_base("@image_1 meets @image_2", id), &extras, &refs(&["reference", "reference"])).await.unwrap();
        let (route, body) = bodies(&server).await.remove(0);
        assert_eq!(route, "/image-to-video/kling-4.5-preview");
        assert_eq!(
            body,
            json!({
                "contents": [
                    { "type": "prompt", "text": "@image_1 meets @image_2" },
                    { "type": "refer_image", "url": "https://x/reference.png", "id": "image_1" },
                    { "type": "refer_image", "url": "https://x/reference.png", "id": "image_2" },
                ],
                "settings": { "duration": 5, "aspect_ratio": "9:16", "resolution": "1080p" },
            })
        );
    }

    /// Kling 3.0 Omni and O1 have one endpoint, `/omni-video/<model>`, for text
    /// too. "When there is no first frame or reference video, the current
    /// parameter [settings.aspect_ratio] is required.": the row's 16:9 when none
    /// is asked, and none beside a first frame. 3.0 Omni's audio and
    /// `multi_shot` go in `settings`.
    /// @see <https://kling.ai/document-api/api/video/3-0-omni/video-omni.md> (2026-12-23)
    /// @see <https://kling.ai/document-api/api/video/o1/video-omni.md> (2026-12-23)
    #[tokio::test]
    async fn omni_and_o1_always_go_to_omni_video_with_a_ratio_unless_a_frame_sets_it() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let (omni, o1) = ("kling/video-kling-v3-omni", "kling/video-kling-o1");
        let plain = VideoExtras { aspect_ratio: None, ..make_extras() };
        let loud = VideoExtras { aspect_ratio: None, audio: Some(true), extra: Some(json!({ "multi_shot": false })), ..make_extras() };
        p.generate(&ref_schema(omni), &make_base("x", omni), &loud, &refs(&[])).await.unwrap();
        p.generate(&ref_schema(o1), &make_base("x", o1), &plain, &refs(&["reference"])).await.unwrap();
        p.generate(&ref_schema(o1), &make_base("x", o1), &make_extras(), &refs(&["first_frame", "last_frame"])).await.unwrap();
        let sent = bodies(&server).await;
        assert_eq!(
            sent[0],
            (
                "/omni-video/kling-3.0-omni".to_string(),
                json!({ "contents": [{ "type": "prompt", "text": "x" }], "settings": { "duration": 5, "aspect_ratio": "16:9", "resolution": "720p", "audio": "native", "multi_shot": false } })
            )
        );
        assert_eq!(sent[1].0, "/omni-video/kling-o1");
        assert_eq!(sent[1].1["settings"], json!({ "duration": 5, "aspect_ratio": "16:9", "resolution": "720p" }), "{}", sent[1].1);
        assert_eq!(sent[2].1["settings"], json!({ "duration": 5, "resolution": "720p" }), "a frame sets the shape: {}", sent[2].1);
    }

    /// O1 makes 5 or 10 s from a first frame alone, and takes no reference
    /// image beside a first and last frame; HDR is for 1080p and 4k. Each is
    /// refused before any call, and what Kling makes still goes.
    /// @see <https://kling.ai/document-api/api/video/o1/video-omni.md> (2026-12-23)
    /// @see <https://kling.ai/document-api/api/video/4-0/text-to-video.md> (2026-12-23) — "hdr is supported only
    ///   when settings.resolution is 1080p or 4k."
    #[tokio::test]
    async fn o1_lengths_and_hdr_below_1080p_are_refused_before_any_call() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let (o1, v4) = ("kling/video-kling-o1", "kling/video-kling-v4");
        let seven = VideoExtras { aspect_ratio: None, duration_seconds: 7.0, ..make_extras() };
        let hdr = |resolution: Option<&str>| VideoExtras {
            resolution: resolution.map(String::from),
            extra: Some(json!({ "dynamic_range": "hdr" })),
            ..make_extras()
        };
        for (id, extras, roles) in
            [(o1, &seven, &["first_frame"][..]), (o1, &make_extras(), &["first_frame", "last_frame", "reference"]), (v4, &hdr(Some("720p")), &[])]
        {
            let err = p.generate(&ref_schema(id), &make_base("x", id), extras, &refs(roles)).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id} {roles:?}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");

        p.generate(&ref_schema(o1), &make_base("x", o1), &seven, &refs(&["first_frame", "reference"])).await.unwrap();
        p.generate(&ref_schema(o1), &make_base("x", o1), &seven, &refs(&["first_frame", "last_frame"])).await.unwrap();
        p.generate(&ref_schema(v4), &make_base("x", v4), &hdr(None), &refs(&[])).await.unwrap();
        let sent = bodies(&server).await;
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[2].1["settings"], json!({ "duration": 5, "aspect_ratio": "16:9", "resolution": "1080p", "dynamic_range": "hdr" }), "{}", sent[2].1);
    }

    /// Every Kling video row goes to its own path model ("Path:
    /// `/text-to-video/kling-2.6`"); an id outside the table is never guessed.
    #[test]
    fn every_kling_video_row_has_a_path_model() {
        let reg = crate::capabilities::CapabilityRegistry::shipped();
        let rows: Vec<_> = reg.for_provider("kling").filter(|m| m.media_type == crate::capabilities::MediaType::Video).collect();
        assert!(!rows.is_empty());
        for m in rows {
            let model = path_model(&m.id).unwrap_or_else(|| panic!("{} has no path model", m.id));
            assert!(model.starts_with("kling-"), "{} → {model}", m.id);
        }
        assert!(path_model("kling/video-kling-v9").is_none());
    }

    /// K1: "The API endpoint has been changed from https://api.klingai.com to
    /// https://api-singapore.klingai.com."
    #[test]
    fn the_default_host_is_kling_singapore() {
        let mut p = KlingVideoProvider::new();
        p.configure(ProviderInstanceConfig::default());
        assert_eq!(p.api.base(), "https://api-singapore.klingai.com");
    }

    /// K4, K5, K7: what Kling cannot make is refused before any call — a
    /// last frame alone ("last-frame-only video generation is not
    /// supported"), first and last frames (or native audio) on 2.5 Turbo and
    /// 2.6 below 1080p ("First/Last Frame … Only supports 1080P"), a length
    /// other than 5 or 10 s there, and a fractional length anywhere.
    /// @see <https://kling.ai/document-api/guides/capability-map/video.md> (2026-11-03)
    #[tokio::test]
    async fn what_a_model_cannot_make_is_refused_before_any_call() {
        let server = accepting().await;
        let p = make_provider(&server.uri());
        let v26 = ref_schema("kling/video-kling-v2-6");
        let base = make_base("x", "kling/video-kling-v2-6");
        let mut seven = make_extras();
        seven.duration_seconds = 7.0;
        let mut half = make_extras();
        half.duration_seconds = 5.5;
        let mut hd_audio_frames = make_extras();
        hd_audio_frames.resolution = Some("1080p".into());
        hd_audio_frames.audio = Some(true);
        let mut sd_audio = make_extras();
        sd_audio.audio = Some(true);
        for (extras, materialized) in [
            (make_extras(), refs(&["last_frame"])),
            (make_extras(), refs(&["first_frame", "last_frame"])),
            (hd_audio_frames, refs(&["first_frame", "last_frame"])),
            (sd_audio, refs(&[])),
            (seven, refs(&[])),
            (half, refs(&[])),
        ] {
            let err = p.generate(&v26, &base, &extras, &materialized).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");

        let mut hd = make_extras();
        hd.resolution = Some("1080p".into());
        p.generate(&v26, &base, &hd, &refs(&["first_frame", "last_frame"])).await.unwrap();
    }

    /// K6: image-to-video takes the image's shape; only text-to-video gets an
    /// aspect ratio ("`settings.aspect_ratio`" is on the text-to-video body
    /// only), and `extra` cannot add one.
    /// @see <https://kling.ai/document-api/api/video/2-6/image-to-video.md> (2026-11-03)
    #[tokio::test]
    async fn only_text_to_video_gets_an_aspect_ratio() {
        let server = accepting().await;
        let mut extras = make_extras();
        extras.extra = Some(json!({ "aspect_ratio": "1:1" }));
        make_provider(&server.uri())
            .generate(&ref_schema("kling/video-kling-v2-6"), &make_base("x", "kling/video-kling-v2-6"), &extras, &refs(&["first_frame"]))
            .await
            .unwrap();
        let (route, body) = bodies(&server).await.remove(0);
        assert_eq!(route, "/image-to-video/kling-2.6");
        assert!(body["settings"].get("aspect_ratio").is_none(), "{body}");
    }

    /// "Task status, Enum values: submitted, processing, succeeded, failed":
    /// each maps, a success with no video fails (never a completed job with
    /// no result), a failure carries Kling's `message`, and any other state
    /// fails the job naming it.
    /// @see <https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md> (Query Task, 2026-11-03)
    #[tokio::test]
    async fn every_documented_status_maps() {
        let handle = VideoGenerationHandle { provider_job_id: "t1".into(), provider: "kling".into(), model: "kling/video-kling-v3".into() };
        let task = |status: &str, extra: Value| {
            let mut t = json!({ "id": "t1", "status": status });
            if let (Some(t), Some(e)) = (t.as_object_mut(), extra.as_object()) {
                t.extend(e.clone());
            }
            json!({ "code": 0, "data": [t] })
        };
        for (answer, want, error) in [
            (task("submitted", json!({})), GenerationStatus::Pending, None),
            (task("processing", json!({})), GenerationStatus::Processing, None),
            (task("succeeded", json!({ "outputs": [{ "type": "video", "url": "https://cdn.kling/v.mp4" }] })), GenerationStatus::Completed, None),
            (task("succeeded", json!({ "outputs": [] })), GenerationStatus::Failed, Some("no video")),
            (task("failed", json!({ "message": "content risk control" })), GenerationStatus::Failed, Some("content risk control")),
            (task("sleeping", json!({})), GenerationStatus::Failed, Some("sleeping")),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).and(path("/tasks")).respond_with(ResponseTemplate::new(200).set_body_json(answer.clone())).mount(&server).await;
            let got = make_provider(&server.uri()).poll_status(&handle).await.unwrap_or_else(|e| panic!("{answer}: {e:?}"));
            assert_eq!(got.status, want, "{answer}");
            if let Some(why) = error {
                assert!(got.error.as_deref().unwrap_or("").contains(why), "{answer}: {:?}", got.error);
            }
        }
    }

    /// Kling says in the same answer what it deducted for a task, in units or in
    /// money: `billing[].amount` ("Deduction amount"), and on the older design
    /// `final_unit_deduction` and `final_balance_deduction.quota`. A failed one
    /// with a deduction was billed.
    /// @see <https://kling.ai/document-api/api/image/4-0/image-generation/query-image-generation-single.md> (2026-12-26)
    /// @see <https://kling.ai/document-api/api/image/2-1/image-generation/query-image-generation-single.md> (2026-12-26)
    #[tokio::test]
    async fn a_failed_task_that_names_a_deduction_was_billed() {
        use crate::providers::Made;
        for (deduction, made) in [
            (json!({}), Made::Nothing),
            (json!({ "billing": [] }), Made::Nothing),
            (json!({ "billing": [{ "charge_type": "unit", "amount": "0" }] }), Made::Nothing),
            (json!({ "billing": [{ "charge_type": "cash", "amount": "0" }, { "charge_type": "cash", "amount": "0.35" }] }), Made::Maybe),
            (json!({ "final_unit_deduction": "2.5" }), Made::Maybe),
            (json!({ "final_unit_deduction": "0", "final_balance_deduction": { "quota": "0.28" } }), Made::Maybe),
        ] {
            for (job, current) in [("t1", true), ("text2video/t1", false)] {
                let mut task = json!({ "id": "t1", "status": "failed", "task_status": "failed", "message": "no", "task_status_msg": "no" });
                task.as_object_mut().unwrap().extend(deduction.as_object().unwrap().clone());
                let answer = json!({ "code": 0, "data": if current { json!([task]) } else { task } });
                let server = MockServer::start().await;
                Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
                let handle = VideoGenerationHandle { provider_job_id: job.into(), provider: "kling".into(), model: "kling/video-kling-v3".into() };
                let failure = make_provider(&server.uri()).poll_status(&handle).await.unwrap().error.expect("it failed");
                assert_eq!((&*failure, failure.made()), ("no", made), "{job}: {deduction}");
            }
        }
    }

    /// K3: a poll error is an error — not a job still processing until the
    /// reaper — and says whether to ask again; a task Kling does not know
    /// (an empty `data`) can never be learned.
    #[tokio::test]
    async fn a_poll_error_is_an_error_that_says_whether_to_ask_again() {
        let handle = VideoGenerationHandle { provider_job_id: "t1".into(), provider: "kling".into(), model: "kling/video-kling-v2-6".into() };
        for (status, body, retryable) in [
            (401, json!({ "code": 1001, "message": "Authorization is empty" }), false),
            (200, json!({ "code": 1203, "message": "task not found" }), false),
            (200, json!({ "code": 0, "data": [] }), false),
            (429, json!({ "code": 1302, "message": "rate limited" }), true),
            (500, json!({ "code": 5000, "message": "internal error" }), true),
            (504, json!({ "code": 5002, "message": "internal timeout" }), true),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(status).set_body_json(body.clone())).mount(&server).await;
            let got = make_provider(&server.uri()).poll_status(&handle).await;
            match got {
                Err(ProviderError::RequestFailed { retryable: r, .. }) => assert_eq!(r, retryable, "{body}"),
                other => panic!("{body}: {other:?}"),
            }
        }
    }

    /// A job submitted before the switch carries a legacy handle
    /// (`text2video/<task_id>`): it is still asked after on the legacy path
    /// (`GET /v1/videos/text2video/<id>`, `task_status` … `succeed`) with the
    /// same API key — Kling's API key is "for all models".
    /// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
    #[tokio::test]
    async fn a_legacy_handle_still_polls_on_the_legacy_path() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/videos/text2video/kv-0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "code": 0, "data": { "task_status": "succeed", "task_result": { "videos": [{ "id": "v0", "url": "https://cdn.kling/old.mp4" }] } }
            })))
            .mount(&server)
            .await;
        let handle = VideoGenerationHandle { provider_job_id: "text2video/kv-0".into(), provider: "kling".into(), model: "kling/video-kling-v2-6".into() };
        let got = make_provider(&server.uri()).poll_status(&handle).await.unwrap();
        assert_eq!((got.status, got.video_url.as_deref()), (GenerationStatus::Completed, Some("https://cdn.kling/old.mp4")));
        assert_eq!(server.received_requests().await.unwrap()[0].headers.get("authorization").unwrap(), "Bearer kling-key");
    }

    /// A submit that Kling turned away for now ("Concurrency or QPS exceeds the
    /// prepaid resource package limit", "Server temporarily unavailable, usually
    /// due to maintenance") was never accepted, so it may be sent again. After a
    /// "Server internal error", or a "Server internal timeout, usually due to a
    /// backlog", nobody says whether it was: sent again, it could be a second
    /// clip, billed too.
    /// @see <https://kling.ai/document-api/api/get-started/error-codes.md> (2026-12-26)
    #[tokio::test]
    async fn only_a_submit_that_kling_turned_away_may_be_sent_again() {
        for (status, code, again) in [(429, 1303, true), (503, 5001, true), (500, 5000, false), (504, 5002, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({ "code": code, "message": "no" })))
                .mount(&server)
                .await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("kling/video-kling-v2-6"), &make_base("x", "kling/video-kling-v2-6"), &make_extras(), &refs(&[]))
                .await
                .unwrap_err();
            assert_eq!((err.is_retryable(), matches!(err, ProviderError::Lost { .. })), (again, !again), "{code}: {err:?}");
        }
    }

    /// An accepted submit with no task id is an error with the body attached,
    /// never a handle that polls nothing.
    #[tokio::test]
    async fn a_submit_without_a_task_id_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": {} }))).mount(&server).await;
        let err = make_provider(&server.uri())
            .generate(&ref_schema("kling/video-kling-v2-6"), &make_base("x", "kling/video-kling-v2-6"), &make_extras(), &refs(&[]))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Lost { provider_error: Some(_), .. }), "{err:?}");
    }

    /// "API Key authentication must be used to call Kling AI API"; an access /
    /// secret key pair is "only applicable to legacy version design
    /// standards". A credential that is only such a pair (an org's stored
    /// pair) is refused before any call, saying what to store instead.
    /// @see <https://kling.ai/document-api/api/get-started/authentication.md> (2026-11-03)
    #[tokio::test]
    async fn a_stored_key_pair_is_refused_naming_the_api_key_kling_needs() {
        let server = MockServer::start().await;
        let mut p = KlingVideoProvider::new();
        p.configure(ProviderInstanceConfig {
            api_base: Some(server.uri()),
            credentials: ProviderCredentials { key_id: Some("ak".into()), key_secret: Some("sk".into()), ..Default::default() },
            ..Default::default()
        });
        let id = "kling/video-kling-v2-6";
        let err = p.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &refs(&[])).await.unwrap_err();
        assert!(matches!(&err, ProviderError::NotConfigured(m) if m.contains("API key") && m.contains("access/secret key pair")), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
    }
}
