use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::providers::key_check::Question;
use crate::providers::auth::{AuthSpec, ProviderCredentials};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, KeyCheck, ProviderError, ProviderInstanceConfig,
    VideoExtras, VideoGenerationHandle, VideoGenerationPollResult, VideoProvider, build_cost_estimate,
};
use crate::types::*;

/// PixVerse's free question about a key: the account's balance. It answers a
/// bad key 200, so only `ErrCode: 0` accepts one.
/// @see <https://docs.platform.pixverse.ai/get-account-balance-13778057e0.md> (2026-12-23) — Verbatim: "This read-only request
///   does not create a generation task."; "Check `ErrCode` even when HTTP status is 200."
/// @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-23) — `10001` to `10005`, the key's own codes; a
///   made-up key got 200, 10005 "apiKey is not registered" (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("PixVerse", "/openapi/v2/account/balance", |a| match a.body["ErrCode"].as_i64() {
    Some(0) => {
        let left = |k: &str| a.body["Resp"][k].as_i64().unwrap_or(0);
        Some(if left("credit_monthly") + left("credit_package") > 0 { a.accepted() } else { a.no_credit() })
    }
    Some(10001..=10005) => Some(a.refused()),
    _ => (a.status == 200).then(|| a.unclear()),
})
.with(|request| request.header("Ai-trace-id", Uuid::new_v4().to_string()));

/// PixVerse video generation provider.
///
/// Reference images use a two-step upload: `POST /openapi/v2/image/upload`
/// (multipart) returns an integer `img_id`, which is then referenced in the
/// generate call. Generate is async: `POST /openapi/v2/video/{text,img,
/// transition,fusion,multi_transition}/generate` returns `Resp.video_id`; poll
/// `GET /openapi/v2/video/result/{video_id}` until `Resp.status == 1`. Auth:
/// `API-KEY` header plus a fresh `Ai-trace-id` (UUID) per request. All
/// responses use an `{ErrCode, ErrMsg, Resp}` envelope. Video-only.
///
/// @see <https://docs.platform.pixverse.ai/start-here-2394989m0.md> (2026-10-30)
///   Verbatim: "Use a new UUID v4 value for `Ai-trace-id` with every request."
/// @see <https://docs.platform.pixverse.ai/first-and-last-frame-video-43051213e0.md> (2026-10-30)
///   Verbatim: "required: - model - prompt - duration - quality - first_frame_img - last_frame_img"
pub struct PixverseProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    auth: AuthSpec,
    client: Client,
}

impl PixverseProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(120), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            auth: AuthSpec::raw_header("API-KEY"),
            client: Self::api_client(&Default::default()),
        }
    }

    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or("https://app-api.pixverse.ai")
    }

    fn creds(&self) -> Result<ProviderCredentials, ProviderError> {
        let base = self
            .config
            .as_ref()
            .map(|c| c.credentials.clone())
            .ok_or_else(|| ProviderError::NotConfigured("pixverse".into()))?;
        if let Some(pool) = &self.key_pool {
            return Ok(base.with_api_key(pool.next().to_string()));
        }
        Ok(base)
    }

    fn resolve_model(model_id: &str) -> &str {
        match model_id {
            "pixverse/v5-multi-transition" => "v5",
            _ => model_id.strip_prefix("pixverse/").unwrap_or(model_id),
        }
    }

    /// Timed keyframes (3D doc §5) as Multi-Transition items: uploaded in time
    /// order, each `duration` the whole seconds to the next keyframe and the
    /// last 0, every transition carrying the prompt. What PixVerse cannot make
    /// of them ([`transitions`]) is refused before any call.
    ///
    /// @see <https://docs.platform.pixverse.ai/multi-transition-video-43051215e0.md> (2026-12-23)
    ///   "Non-final items require positive duration; the final item must omit duration or use 0."
    async fn multi_transition(
        &self,
        model: &ModelSchema,
        creds: &ProviderCredentials,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Value, ProviderError> {
        let mut keyframes: Vec<(f64, &MaterializedRef)> = materialized
            .refs
            .iter()
            .filter(|r| r.role == "keyframe")
            .map(|r| r.time_s.map(|t| (t, r)).ok_or_else(|| refusal(model, "every keyframe needs time_s")))
            .collect::<Result<_, _>>()?;
        keyframes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let times: Vec<f64> = keyframes.iter().map(|(t, _)| *t).collect();
        let durations = transitions(&times).map_err(|why| refusal(model, &why))?;
        let mut items = Vec::with_capacity(keyframes.len());
        for (i, (_, r)) in keyframes.iter().enumerate() {
            let img_id = self.upload(creds, r).await?;
            let (duration, prompt) = durations.get(i).map_or((0, ""), |d| (*d, base.prompt.as_str()));
            items.push(json!({ "img_id": img_id, "duration": duration, "prompt": prompt }));
        }
        Ok(json!({ "quality": quality(model, extras), "multi_transition": items }))
    }

    /// Text-, image-, first/last-frame- and reference-to-video: one request each.
    async fn single_shot(
        &self,
        model: &ModelSchema,
        creds: &ProviderCredentials,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<(&'static str, Value), ProviderError> {
        // What PixVerse cannot make was refused by `preflight`, before
        // anything is uploaded (an upload counts against the account's quota).
        // Upload any images first (-> img_id), telling them apart by role.
        let (mut first_img, mut last_img, mut references) = (None, None, Vec::new());
        for r in &materialized.refs {
            let img_id = self.upload(creds, r).await?;
            match r.role.as_str() {
                "last_frame" => last_img = Some(img_id),
                "reference" => references.push(json!({ "img_id": img_id })),
                _ => first_img = Some(img_id),
            }
        }

        // Choose endpoint by what was uploaded.
        let (path, mut body) = if !references.is_empty() {
            (FUSION_PATH, json!({ "image_references": references }))
        } else if first_img.is_some() && last_img.is_some() {
            (TRANSITION_PATH, json!({ "first_frame_img": first_img, "last_frame_img": last_img }))
        } else if let Some(id) = first_img {
            (IMAGE_TO_VIDEO_PATH, json!({ "img_id": id }))
        } else {
            (TEXT_TO_VIDEO_PATH, json!({}))
        };
        // V7 animates an image without one ("Optional for V7; required for
        // other models"); the validator asks for it everywhere else.
        if !base.prompt.trim().is_empty() {
            body["prompt"] = Value::String(base.prompt.clone());
        }
        body["quality"] = Value::String(quality(model, extras).to_string());
        if extras.duration_seconds > 0.0 {
            body["duration"] = Value::Number((extras.duration_seconds as i64).into());
        }
        // text/ and fusion/ require an aspect ratio; img/ and transition/ take
        // the image's shape ("Do not send `aspect_ratio` to this endpoint").
        if matches!(path, TEXT_TO_VIDEO_PATH | FUSION_PATH) {
            body["aspect_ratio"] = Value::String(extras.aspect_ratio.as_deref().unwrap_or(DEFAULT_ASPECT_RATIO).to_string());
        }
        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }
        // `extra` adds the endpoint's own fields; it cannot replace one litegen
        // sets (rule 11). transition/ and fusion/ have no multi-clip switch.
        let clip_switch = matches!(path, TEXT_TO_VIDEO_PATH | IMAGE_TO_VIDEO_PATH);
        if let Some(obj) = body.as_object_mut() {
            let owned = |k: &str| {
                matches!(
                    k,
                    "model" | "prompt" | "quality" | "duration" | "aspect_ratio" | "seed" | "img_id" | "first_frame_img" | "last_frame_img"
                        | "image_references" | "generate_audio_switch"
                ) || (!clip_switch && k == "generate_multi_clip_switch")
            };
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), owned) {
                obj.insert(k.clone(), v.clone());
            }
        }
        // PixelGenie L10: audio on or off.
        if let Some(audio) = extras.audio {
            body["generate_audio_switch"] = Value::Bool(audio);
        }
        Ok((path, body))
    }

    /// Submit a generate call and read the job id out of PixVerse's envelope.
    async fn submit(
        &self,
        model: &ModelSchema,
        creds: &ProviderCredentials,
        path: &str,
        body: &Value,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let url = format!("{}{path}", self.api_base());
        let builder = self.auth_builder(creds, self.client.post(&url).header("Content-Type", "application/json").json(body))?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("Pixverse request failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                // A call that timed out may still run, and bill.
                retryable: e.is_connect(),
            })?;

        let status = resp.status();
        let retry_after = crate::providers::retry_after_ms(resp.headers());
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            // The status first: a gateway's 5xx page or a 429 never reached
            // PixVerse's own `ErrCode` answer, so it may be sent again.
            let body: Option<Value> = serde_json::from_str(&text).ok();
            let message = format!("Pixverse answered HTTP {}: {}", status.as_u16(), text.chars().take(200).collect::<String>());
            if let Some(e) = crate::providers::rate_limited("pixverse", status, retry_after, &message, body.as_ref()) {
                return Err(e);
            }
            return Err(ProviderError::RequestFailed {
                message,
                status_code: Some(status.as_u16()),
                provider_error: body,
                retryable: status.is_server_error() || matches!(status.as_u16(), 408 | 429),
            });
        }
        let data: Value = serde_json::from_str(&text).map_err(|e| ProviderError::RequestFailed {
            message: format!("Failed to parse Pixverse response: {e}"),
            status_code: Some(status.as_u16()),
            provider_error: None,
            retryable: false,
        })?;
        let code = data["ErrCode"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(ProviderError::RequestFailed {
                message: format!("Pixverse API error {code}: {}", error_message(&data)),
                status_code: Some(status.as_u16()),
                provider_error: Some(data),
                // Turned away at a limit, so never accepted: "500044 | Reached
                // the limit for concurrent generations", "500069 | The system is
                // experiencing high load", "712008 | Request too fast. Please
                // try again later."
                // @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-23)
                retryable: matches!(code, 500010 | 500044 | 500069 | 712008),
            });
        }

        let video_id = data["Resp"]["video_id"].as_i64().ok_or_else(|| ProviderError::RequestFailed {
            message: "Pixverse response missing Resp.video_id".to_string(),
            status_code: None,
            provider_error: Some(data.clone()),
            retryable: false,
        })?;

        Ok(VideoGenerationHandle {
            provider_job_id: video_id.to_string(),
            provider: "pixverse".to_string(),
            model: model.id.clone(),
        })
    }

    /// Apply API-KEY auth + a fresh per-request Ai-trace-id.
    fn auth_builder(
        &self,
        creds: &ProviderCredentials,
        builder: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, ProviderError> {
        let traced = builder.header("Ai-trace-id", Uuid::new_v4().to_string());
        crate::providers::auth::apply(&self.auth, creds, traced)
    }

    /// Upload one of the request's images, returning the id a generate call
    /// names it by.
    async fn upload(&self, creds: &ProviderCredentials, r: &MaterializedRef) -> Result<i64, ProviderError> {
        let MaterializedRefForm::MultipartField { bytes, content_type, .. } = &r.form else {
            return Err(ProviderError::InvalidRequest("PixVerse images are uploaded: the catalog must declare multipart".into()));
        };
        self.upload_image(creds, bytes, content_type).await
    }

    /// Upload reference bytes, returning the integer img_id.
    async fn upload_image(&self, creds: &ProviderCredentials, bytes: &[u8], content_type: &str) -> Result<i64, ProviderError> {
        let url = format!("{}/openapi/v2/image/upload", self.api_base());
        let part = Part::bytes(bytes.to_vec())
            .file_name("ref.png")
            .mime_str(content_type)
            .map_err(|e| ProviderError::InvalidRequest(format!("pixverse ref mime: {e}")))?;
        let form = Form::new().part("image", part);
        let builder = self.auth_builder(creds, self.client.post(&url).multipart(form))?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: format!("Pixverse upload failed: {e}"),
                status_code: e.status().map(|s| s.as_u16()),
                provider_error: None,
                retryable: true,
            })?;
        let data: Value = resp.json().await.unwrap_or_default();
        if data["ErrCode"].as_i64().unwrap_or(-1) != 0 {
            return Err(ProviderError::RequestFailed {
                message: format!("Pixverse upload error: {}", error_message(&data)),
                status_code: None,
                provider_error: Some(data),
                retryable: false,
            });
        }
        data["Resp"]["img_id"].as_i64().ok_or_else(|| ProviderError::RequestFailed {
            message: "Pixverse upload missing Resp.img_id".to_string(),
            status_code: None,
            provider_error: Some(data),
            retryable: false,
        })
    }
}

impl Default for PixverseProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// `quality` sent when the request leaves `resolution` unset and the row names
/// no default. Every generate endpoint requires it and PixVerse has no
/// server-side default (the schemas' example is 720p); 540p is, with 360p, the
/// cheapest priced v5 tier ("45 Credits" per 5 s clip) — the price
/// `base_cost_usd` assumes for v4.5/v5. A model without a 540p (V7) declares
/// its own default.
/// @see <https://docs.platform.pixverse.ai/text-to-video-13016634e0.md> (2026-11-09)
///   (`required: - model - prompt - duration - quality - aspect_ratio`; `quality … examples: - 720p`)
/// @see <https://docs.platform.pixverse.ai/pixverse-api-pricing-2394995m0.md> (2026-11-09)
const DEFAULT_QUALITY: &str = "540p";

/// `aspect_ratio` sent to text/ and fusion/generate, which require it, when the
/// request leaves it unset. img/ and transition/ take their shape from the
/// image and have no such field.
const DEFAULT_ASPECT_RATIO: &str = "16:9";

const TEXT_TO_VIDEO_PATH: &str = "/openapi/v2/video/text/generate";
const IMAGE_TO_VIDEO_PATH: &str = "/openapi/v2/video/img/generate";
/// First and last frame.
const TRANSITION_PATH: &str = "/openapi/v2/video/transition/generate";
/// Reference images. `model` is "v7, v4.5, v5, v5.5, v5.6, v6, c1"; v4.5 and v5
/// need each image's `type` (subject or background), so their rows take none.
/// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
const FUSION_PATH: &str = "/openapi/v2/video/fusion/generate";
const MULTI_TRANSITION_PATH: &str = "/openapi/v2/video/multi_transition/generate";

/// The `quality` a request goes out at.
fn quality<'a>(model: &'a ModelSchema, extras: &'a VideoExtras) -> &'a str {
    extras.resolution.as_deref().or(model.string_default("resolution")).unwrap_or(DEFAULT_QUALITY)
}

/// A request PixVerse cannot make, refused before any call.
fn refusal(model: &ModelSchema, why: &str) -> ProviderError {
    ProviderError::InvalidRequest(format!("{}: {why}", model.id))
}

/// The whole seconds of each transition of a clip whose keyframes sit at
/// `times`, or why PixVerse makes no such clip. The clip starts at its first
/// keyframe, so one sits at 0 s.
///
/// @see <https://docs.platform.pixverse.ai/multi-transition-video-43051215e0.md> (2026-12-23)
///   "With 2 images use 1-8 seconds; with 3-7 images use 1-5 seconds per transition."
fn transitions(times: &[f64]) -> Result<Vec<i64>, String> {
    let mut at = times.to_vec();
    at.sort_by(f64::total_cmp);
    if let Some(first) = at.first().filter(|t| t.abs() > 1e-3) {
        return Err(format!("the clip starts at its first keyframe: put one at 0 s, not {first} s"));
    }
    let most = if at.len() > 2 { 5 } else { 8 };
    at.windows(2)
        .map(|w| match (w[1] - w[0]).round() as i64 {
            secs if (1..=most).contains(&secs) => Ok(secs),
            secs => Err(format!("{secs} s between two keyframes is not a transition it makes (1 to {most} s with {} keyframes)", at.len())),
        })
        .collect()
}

/// PixVerse's reason for an error: `Error.Message` when it sends one, else
/// `ErrMsg`.
/// @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-23)
///   "`ErrMsg` gives a brief error description; `Error.Message` gives the specific cause and suggested change."
fn error_message(data: &Value) -> &str {
    data["Error"]["Message"]
        .as_str()
        .filter(|m| !m.trim().is_empty())
        .or_else(|| data["ErrMsg"].as_str())
        .unwrap_or("unknown")
}

#[async_trait]
impl VideoProvider for PixverseProvider {
    fn name(&self) -> &str {
        "pixverse"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        if !config.api_keys.is_empty() {
            self.key_pool = Some(ApiKeyPool::shared(config.api_keys.clone()));
        }
        self.client = Self::api_client(&config.extra_headers);
        self.config = Some(config);
    }

    fn is_configured(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| self.auth.is_satisfied_by(&c.credentials) || self.key_pool.is_some())
    }

    /// What PixVerse cannot make, refused before anything is quoted, reserved,
    /// uploaded or sent; `generate` asks it first.
    /// @see <https://docs.platform.pixverse.ai/first-and-last-frame-video-43051213e0.md> — the
    ///   transition `model` enum is "- c1 - v6 - v5.6 - v5"; it needs "first_frame_img" and
    ///   "last_frame_img"
    /// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23) —
    ///   "V6 Max is not supported by this endpoint."; its body holds no frame; V5.5: "Cannot
    ///   enable audio through this field."
    /// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23) —
    ///   "V3.5/V4/V4.5: 5 or 8 (8 seconds unavailable at 1080p). V5/V5 Fast: 5 or 8.";
    ///   `v5.5` and `v5.6`: "10 seconds is unavailable at 1080p"
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let refuse = |why: &str| Err(refusal(model, why));
        let has_role = |role: &str| roles.contains(&role);
        if has_role("keyframe") {
            // The validator asked for each keyframe's time.
            let times: Vec<f64> = base
                .reference_images
                .iter()
                .filter(|r| r.role.as_deref() == Some("keyframe"))
                .filter_map(|r| r.time_s)
                .collect();
            return transitions(&times).map(drop).map_err(|why| refusal(model, &why));
        }
        let native = Self::resolve_model(&model.id);
        if has_role("last_frame") && !has_role("first_frame") {
            return refuse("a last_frame needs a first_frame");
        }
        if has_role("last_frame") && !matches!(native, "c1" | "v6" | "v5.6" | "v5") {
            return refuse("first and last frames are not a mode it has");
        }
        if has_role("reference") {
            if !matches!(native, "v7" | "v6" | "c1" | "v5.6" | "v5.5") {
                return refuse("reference images are not a mode it has");
            }
            if has_role("first_frame") {
                return refuse("reference images do not go with a frame");
            }
            if native == "v5.5" && extras.audio == Some(true) {
                return refuse("it makes no sound with reference images");
            }
            // Fusion has no such field, and V5.5's price adds 30 credits for it.
            if native == "v5.5" && extras.extra.as_ref().is_some_and(|e| e["generate_multi_clip_switch"] == true) {
                return refuse("it makes no multi-clip with reference images");
            }
        }
        let secs = extras.duration_seconds;
        let lengths: Option<(&[f64], &str)> = match native {
            "v3.5" | "v4.5" | "v5" => Some((&[5.0, 8.0], "5 or 8 s")),
            "v5.5" | "v5.6" => Some((&[5.0, 8.0, 10.0], "5, 8 or 10 s")),
            _ => None,
        };
        if let Some((_, makes)) = lengths.filter(|(l, _)| !l.contains(&secs)) {
            return refuse(&format!("{secs} s is not a length it makes ({makes})"));
        }
        // The catalog cannot pair two params, so the longest clip, which these
        // models lose at 1080p, is refused here.
        let lost_at_1080p = match native {
            "v3.5" | "v4.5" => Some((8.0, "5 s is")),
            "v5.5" | "v5.6" => Some((10.0, "5 and 8 s are")),
            _ => None,
        };
        if let Some((_, makes)) = lost_at_1080p.filter(|(lost, _)| *lost == secs && quality(model, extras) == "1080p") {
            return refuse(&format!("{secs} s is not a length it makes at 1080p ({makes})"));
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
        let creds = self.creds()?;
        let native = Self::resolve_model(&model.id);
        // The quote asked the same before anything was reserved.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        self.preflight(model, base, extras, &roles)?;

        let (path, mut body) = if roles.contains(&"keyframe") {
            (MULTI_TRANSITION_PATH, self.multi_transition(model, &creds, base, extras, materialized).await?)
        } else {
            self.single_shot(model, &creds, base, extras, materialized).await?
        };
        // The operator's mapping names the model on the wire; the row's own id
        // still decides what it may send.
        body["model"] = Value::String(crate::providers::wire_model(self.config.as_ref(), &model.id, native).to_string());
        self.submit(model, &creds, path, &body).await
    }

    async fn poll_status(
        &self,
        handle: &VideoGenerationHandle,
    ) -> Result<VideoGenerationPollResult, ProviderError> {
        let creds = self.creds()?;
        let url = format!("{}/openapi/v2/video/result/{}", self.api_base(), handle.provider_job_id);
        let builder = self.auth_builder(&creds, self.client.get(&url))?;
        let resp = crate::providers::inject_trace_headers(builder)
            .send()
            .await
            .map_err(|e| ProviderError::RequestFailed {
                message: e.to_string(),
                status_code: None,
                provider_error: None,
                retryable: true,
            })?;
        let data = super::read_poll_json(resp, "pixverse").await?;
        // "ErrCode is the numeric business error code in the response body …
        // Do not rely on the HTTP status alone": an error is an error, never
        // a job still processing until the reaper.
        // @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md>
        let code = data["ErrCode"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(ProviderError::RequestFailed {
                message: format!("Pixverse poll error {code}: {}", error_message(&data)),
                status_code: None,
                provider_error: Some(data.clone()),
                retryable: matches!(code, 500 | 500069 | 712008 | 99999),
            });
        }

        // Resp.status: 1=success, 5=processing, 7=moderation fail, 8=failed;
        // `Resp` has no failure reason, so the status says which.
        // @see <https://docs.platform.pixverse.ai/query-task-status-43051212e0.md>
        let url = data["Resp"]["url"].as_str().map(String::from);
        let (status, video_url, error) = match data["Resp"]["status"].as_i64() {
            Some(1) if url.is_some() => (GenerationStatus::Completed, url, None),
            Some(1) => (GenerationStatus::Failed, None, Some("PixVerse reported success without a video URL".to_string())),
            Some(7) => (GenerationStatus::Failed, None, Some("content moderation failed (status 7)".to_string())),
            Some(8) => (GenerationStatus::Failed, None, Some("generation failed (status 8)".to_string())),
            Some(5) => (GenerationStatus::Processing, None, None),
            other => return Ok(super::unknown_state("pixverse", other.map(|n| n.to_string()).as_deref())),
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

    async fn estimate_cost(
        &self,
        model: &ModelSchema,
        _request: &VideoGenerationRequest,
    ) -> Result<CostEstimate, ProviderError> {
        Ok(build_cost_estimate(
            model.pricing.base_cost_usd,
            0.0,
            CostSource::Estimated,
            Some(json!({ "model": model.id })),
        ))
    }

    async fn check_key(&self) -> KeyCheck {
        KEY_QUESTION.ask(&self.client, self.api_base(), &self.auth, self.creds()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef};
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    fn make_provider(api_base: &str) -> PixverseProvider {
        let mut p = PixverseProvider::new();
        let mut cfg = ProviderInstanceConfig { api_key: "pv-key".to_string(), api_base: Some(api_base.to_string()), ..Default::default() };
        cfg.credentials.api_key = Some("pv-key".to_string());
        p.configure(cfg);
        p
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(), model: model.to_string(), n: 1, negative_prompt: None,
            seed: None, reference_images: vec![], strict: true, extra: None, metadata: None,
        }
    }

    fn make_extras() -> VideoExtras {
        VideoExtras { duration_seconds: 5.0, aspect_ratio: Some("16:9".to_string()), resolution: Some("720p".to_string()), fps: None, extra: None, camera: None, audio: None, r#loop: None, source: None, direction: None, time_range: None, replace: None }
    }

    #[tokio::test]
    async fn submits_text_to_video_and_polls() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/openapi/v2/video/text/generate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ErrCode": 0, "ErrMsg": "success", "Resp": { "video_id": 12345 }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/openapi/v2/video/result/12345"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ErrCode": 0, "Resp": { "status": 1, "url": "https://cdn.pixverse/v.mp4" }
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("pixverse/v4.5");
        let base = make_base("a paper airplane gliding", "pixverse/v4.5");
        let mut extras = make_extras();
        extras.audio = Some(true);
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };

        let handle = provider.generate(&schema, &base, &extras, &materialized).await.unwrap();
        assert_eq!(handle.provider_job_id, "12345");

        let received = server.received_requests().await.unwrap();
        let post = received.iter().find(|r| r.method == wiremock::http::Method::POST).unwrap();
        assert_eq!(post.headers.get("api-key").unwrap(), "pv-key");
        assert!(post.headers.get("ai-trace-id").is_some(), "Ai-trace-id header must be present");
        let body: Value = serde_json::from_slice(&post.body).unwrap();
        assert_eq!(body["generate_audio_switch"], true, "PixelGenie L10: audio true");
        assert_eq!(body["model"], "v4.5");
        assert_eq!(body["quality"], "720p");

        let poll = provider.poll_status(&handle).await.unwrap();
        assert_eq!(poll.status, GenerationStatus::Completed);
        assert_eq!(poll.video_url.unwrap(), "https://cdn.pixverse/v.mp4");
    }

    fn extras_without_quality_or_ratio() -> VideoExtras {
        VideoExtras { duration_seconds: 5.0, aspect_ratio: None, resolution: None, fps: None, extra: None, camera: None, audio: None, r#loop: None, source: None, direction: None, time_range: None, replace: None }
    }

    async fn mount_ok(server: &MockServer, endpoint: &str, resp: Value) {
        Mock::given(method("POST"))
            .and(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ErrCode": 0, "ErrMsg": "success", "Resp": resp
            })))
            .mount(server)
            .await;
    }

    fn keyframes(times: &[f64]) -> MaterializedRequest {
        MaterializedRequest {
            refs: times
                .iter()
                .map(|t| MaterializedRef {
                    role: "keyframe".to_string(),
                    form: MaterializedRefForm::MultipartField {
                        field_name: "image".to_string(),
                        bytes: bytes::Bytes::from(format!("keyframe-at-{t}s").into_bytes()),
                        content_type: "image/png".to_string(),
                    },
                    time_s: Some(*t),
                })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// Timed keyframes reach Multi-Transition in time order, each `duration`
    /// the whole seconds to the next keyframe and the last 0, every segment
    /// carrying the prompt.
    /// @see <https://docs.platform.pixverse.ai/multi-transition-video-43051215e0.md>
    ///   "Supply frames in order; each duration describes the segment leading to the next frame. For the final item, omit duration or set it to 0."
    #[tokio::test]
    async fn timed_keyframes_reach_multi_transition_as_segment_durations() {
        let server = MockServer::start().await;
        for (priority, id) in [(1u8, 11), (2, 12), (3, 13)] {
            Mock::given(method("POST"))
                .and(path("/openapi/v2/image/upload"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ErrCode": 0, "ErrMsg": "success", "Resp": { "img_id": id } })))
                .up_to_n_times(1)
                .with_priority(priority)
                .mount(&server)
                .await;
        }
        mount_ok(&server, "/openapi/v2/video/multi_transition/generate", json!({ "video_id": 9 })).await;
        let id = "pixverse/v5-multi-transition";
        make_provider(&server.uri())
            .generate(&ref_schema(id), &make_base("the knight swings", id), &extras_without_quality_or_ratio(), &keyframes(&[0.0, 2.0, 5.0]))
            .await
            .expect("generate");
        let received = server.received_requests().await.unwrap();
        let uploads: Vec<bool> = received.iter().filter(|r| r.url.path() == "/openapi/v2/image/upload").map(|r| r.body.windows(14).any(|w| w == b"keyframe-at-0s")).collect();
        assert_eq!(uploads, [true, false, false], "uploaded in time order");
        let submit = received.iter().find(|r| r.url.path() == "/openapi/v2/video/multi_transition/generate").expect("a submit");
        let body: Value = serde_json::from_slice(&submit.body).unwrap();
        assert_eq!(body, json!({
            "model": "v5",
            "quality": "540p",
            "multi_transition": [
                { "img_id": 11, "duration": 2, "prompt": "the knight swings" },
                { "img_id": 12, "duration": 3, "prompt": "the knight swings" },
                { "img_id": 13, "duration": 0, "prompt": "" },
            ],
        }));
    }

    #[tokio::test]
    async fn a_multi_transition_starts_at_its_first_keyframe() {
        let server = MockServer::start().await;
        let id = "pixverse/v5-multi-transition";
        let err = make_provider(&server.uri())
            .generate(&ref_schema(id), &make_base("x", id), &extras_without_quality_or_ratio(), &keyframes(&[1.0, 3.0]))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing reached PixVerse");
    }

    /// text/generate requires `aspect_ratio` and `quality`, with no server-side
    /// default, so a request that leaves resolution/aspect_ratio unset must still
    /// carry both.
    /// @see <https://docs.platform.pixverse.ai/text-to-video-13016634e0.md> (2026-11-09)
    #[tokio::test]
    async fn text_to_video_fills_required_quality_and_aspect_ratio() {
        let server = MockServer::start().await;
        mount_ok(&server, "/openapi/v2/video/text/generate", json!({ "video_id": 7 })).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("pixverse/v5");
        let base = make_base("a paper airplane gliding", "pixverse/v5");
        let materialized = MaterializedRequest { refs: vec![], cleanup: Cleanup::empty() };
        provider
            .generate(&schema, &base, &extras_without_quality_or_ratio(), &materialized)
            .await
            .expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["quality"], "540p");
        assert_eq!(body["aspect_ratio"], "16:9");
    }

    /// img/generate requires `quality` too, but has no `aspect_ratio` field (the
    /// image sets the shape), so none is invented for it.
    /// @see <https://docs.platform.pixverse.ai/image-to-video-and-video-templates-13016633e0.md> (2026-11-09)
    #[tokio::test]
    async fn image_to_video_fills_quality_but_invents_no_aspect_ratio() {
        let server = MockServer::start().await;
        mount_ok(&server, "/openapi/v2/image/upload", json!({ "img_id": 99 })).await;
        mount_ok(&server, "/openapi/v2/video/img/generate", json!({ "video_id": 8 })).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("pixverse/v4.5");
        let base = make_base("the kite lifts off", "pixverse/v4.5");
        let materialized = MaterializedRequest {
            refs: vec![MaterializedRef {
                role: "first_frame".to_string(),
                form: MaterializedRefForm::MultipartField {
                    field_name: "image".to_string(),
                    bytes: bytes::Bytes::from_static(b"PNG"),
                    content_type: "image/png".to_string(),
                },
                time_s: None,
            }],
            cleanup: Cleanup::empty(),
        };
        provider
            .generate(&schema, &base, &extras_without_quality_or_ratio(), &materialized)
            .await
            .expect("generate");

        let received = server.received_requests().await.unwrap();
        let submit = received
            .iter()
            .find(|r| r.url.path() == "/openapi/v2/video/img/generate")
            .expect("img/generate was called");
        let body: Value = serde_json::from_slice(&submit.body).unwrap();
        assert_eq!(body["img_id"], 99);
        assert_eq!(body["quality"], "540p");
        assert!(body.get("aspect_ratio").is_none(), "img/generate has no aspect_ratio field");
    }

    // ─── PixVerse audit, 2026-10-30: P1, P5–P11 ─────────────────────────────

    fn uploaded(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .map(|role| MaterializedRef {
                    role: role.to_string(),
                    form: MaterializedRefForm::MultipartField { field_name: "image".into(), bytes: bytes::Bytes::from_static(b"PNG"), content_type: "image/png".into() },
                    time_s: None,
                })
                .collect(),
            cleanup: Cleanup::empty(),
        }
    }

    /// P1, P6, P10: what PixVerse cannot make is refused before anything is
    /// uploaded — a last frame alone, first and last frames on a model the
    /// transition endpoint does not take ("- c1 - v6 - v5.6 - v5"), and a
    /// length v3.5 / v4.5 / v5 does not make (5 or 8 s).
    #[tokio::test]
    async fn what_a_model_cannot_make_is_refused_before_any_upload() {
        let server = MockServer::start().await;
        let p = make_provider(&server.uri());
        let mut six = make_extras();
        six.duration_seconds = 6.0;
        for (id, extras, refs) in [
            ("pixverse/v6", make_extras(), uploaded(&["last_frame"])),
            ("pixverse/v4.5", make_extras(), uploaded(&["first_frame", "last_frame"])),
            ("pixverse/v5", six, uploaded(&[])),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &refs).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing uploaded or sent");
    }

    /// img/'s schema forbids 8 s at 1080p in a branch naming no model ("not:
    /// properties: duration: enum: - 8 quality: enum: - 1080p", 2026-11-09);
    /// the text/ and transition/ `duration` descriptions that pinned it to v3.5
    /// ("v3.5 1080p cannot use 8", read 2026-10-31) are bare enums now.
    /// Refused before anything is sent; 8 s at 720p and 5 s at 1080p still go.
    #[tokio::test]
    async fn v3_5_makes_no_8_s_clip_at_1080p() {
        let server = MockServer::start().await;
        mount_ok(&server, TEXT_TO_VIDEO_PATH, json!({ "video_id": 9 })).await;
        let p = make_provider(&server.uri());
        let id = "pixverse/v3.5";
        let mut extras = make_extras();
        extras.duration_seconds = 8.0;
        extras.resolution = Some("1080p".to_string());
        let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &uploaded(&[])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing sent");
        for (secs, quality) in [(8.0, "720p"), (5.0, "1080p")] {
            let mut ok = make_extras();
            ok.duration_seconds = secs;
            ok.resolution = Some(quality.to_string());
            p.generate(&ref_schema(id), &make_base("x", id), &ok, &uploaded(&[])).await.unwrap_or_else(|e| panic!("{secs} s at {quality}: {e:?}"));
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    /// V6 Max goes to text/ and img/ by its own id ("V6 MAX (v6-max) Only
    /// support text-to-video/image-to-video now"), with its audio switch, and
    /// a last frame (transition/, whose model enum lacks v6-max) is refused
    /// before anything is uploaded.
    /// @see <https://docs.platform.pixverse.ai/pixverse-api-pricing-2394995m0.md> (2026-11-03)
    #[tokio::test]
    async fn v6_max_goes_to_text_and_img_by_its_own_id() {
        let server = MockServer::start().await;
        mount_ok(&server, TEXT_TO_VIDEO_PATH, json!({ "video_id": 9 })).await;
        let p = make_provider(&server.uri());
        let id = "pixverse/v6-max";
        let mut extras = make_extras();
        extras.audio = Some(true);
        p.generate(&ref_schema(id), &make_base("a heron lands", id), &extras, &uploaded(&[])).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["model"].as_str(), body["generate_audio_switch"].as_bool()), (Some("v6-max"), Some(true)), "{body}");
        let err = p.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &uploaded(&["first_frame", "last_frame"])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert_eq!(server.received_requests().await.unwrap().len(), 1, "nothing more uploaded or sent");
    }

    /// P5, P11: img/ and transition/ take the image's shape, and transition/
    /// has no multi-clip switch; `extra` cannot replace the model.
    #[tokio::test]
    async fn the_transition_body_has_only_what_transition_takes() {
        let server = MockServer::start().await;
        mount_ok(&server, "/openapi/v2/image/upload", json!({ "img_id": 7 })).await;
        mount_ok(&server, "/openapi/v2/video/transition/generate", json!({ "video_id": 9 })).await;
        let mut extras = make_extras();
        extras.extra = Some(json!({ "generate_multi_clip_switch": true, "model": "c1" }));
        make_provider(&server.uri())
            .generate(&ref_schema("pixverse/v6"), &make_base("x", "pixverse/v6"), &extras, &uploaded(&["first_frame", "last_frame"]))
            .await
            .unwrap();
        let sent = server.received_requests().await.unwrap();
        let submit = sent.iter().find(|r| r.url.path() == "/openapi/v2/video/transition/generate").unwrap();
        let body: Value = serde_json::from_slice(&submit.body).unwrap();
        assert!(body.get("aspect_ratio").is_none() && body.get("generate_multi_clip_switch").is_none(), "{body}");
        assert_eq!(body["model"], "v6", "{body}");
    }

    /// P7, P8: a poll whose ErrCode is not 0 is an error, never a job still
    /// processing; a failed job says which failure it was.
    #[tokio::test]
    async fn a_poll_error_is_an_error_and_a_failure_says_which() {
        let handle = VideoGenerationHandle { provider_job_id: "9".into(), provider: "pixverse".into(), model: "pixverse/v6".into() };
        for (body, retryable) in [(json!({ "ErrCode": 500008, "ErrMsg": "Requested data not found" }), false), (json!({ "ErrCode": 500069, "ErrMsg": "high load" }), true)] {
            let server = MockServer::start().await;
            Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(body.clone())).mount(&server).await;
            match make_provider(&server.uri()).poll_status(&handle).await {
                Err(ProviderError::RequestFailed { retryable: r, .. }) => assert_eq!(r, retryable, "{body}"),
                other => panic!("{body}: {other:?}"),
            }
        }
        for (code, says) in [(7, "content moderation"), (8, "generation failed")] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ErrCode": 0, "ErrMsg": "success", "Resp": { "id": 9, "status": code } })))
                .mount(&server)
                .await;
            let poll = make_provider(&server.uri()).poll_status(&handle).await.unwrap();
            assert_eq!((poll.status, poll.progress), (GenerationStatus::Failed, 100));
            assert!(poll.error.as_deref().unwrap_or("").contains(says), "{code}: {:?}", poll.error);
        }
    }

    /// P9: a submit PixVerse turned away at its limits was never accepted,
    /// so it may be sent again ("712008 | Request too fast. Please try again
    /// later.").
    /// @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-23)
    #[tokio::test]
    async fn a_submit_turned_away_at_the_limit_may_be_sent_again() {
        for (code, retryable) in [(500044, true), (500069, true), (712008, true), (400017, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ErrCode": code, "ErrMsg": "no" })))
                .mount(&server)
                .await;
            let err = make_provider(&server.uri()).generate(&ref_schema("pixverse/v6"), &make_base("x", "pixverse/v6"), &make_extras(), &uploaded(&[])).await.unwrap_err();
            assert!(matches!(err, ProviderError::RequestFailed { retryable: r, .. } if r == retryable), "{code}: {err:?}");
        }
    }

    // ─── V7, V5.6, V5.5 and reference images (model-drift, 2026-12-23) ───────

    async fn mount_uploads(server: &MockServer, ids: &[i64]) {
        for (i, id) in ids.iter().enumerate() {
            Mock::given(method("POST"))
                .and(path("/openapi/v2/image/upload"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ErrCode": 0, "ErrMsg": "success", "Resp": { "img_id": id } })))
                .up_to_n_times(1)
                .with_priority(i as u8 + 1)
                .mount(server)
                .await;
        }
    }

    async fn sent_to(server: &MockServer, endpoint: &str) -> Value {
        let received = server.received_requests().await.unwrap();
        let submit = received.iter().find(|r| r.url.path() == endpoint).unwrap_or_else(|| {
            panic!("nothing reached {endpoint}: {:?}", received.iter().map(|r| r.url.path().to_string()).collect::<Vec<_>>())
        });
        serde_json::from_slice(&submit.body).unwrap()
    }

    /// V7 goes to text/ by its own id, at the row's default quality (it makes
    /// 480p, 720p, 1080p and 2k, never the 540p older rows default to), and
    /// to img/ without a prompt when none is given: "Generation prompt.
    /// Optional for V7; required for other models."
    /// @see <https://docs.platform.pixverse.ai/text-to-video-13016634e0.md> (2026-12-23)
    /// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
    #[tokio::test]
    async fn v7_goes_out_at_its_own_default_quality_and_needs_no_prompt_with_an_image() {
        let id = "pixverse/v7";
        let server = MockServer::start().await;
        mount_ok(&server, TEXT_TO_VIDEO_PATH, json!({ "video_id": 1 })).await;
        mount_uploads(&server, &[31]).await;
        mount_ok(&server, "/openapi/v2/video/img/generate", json!({ "video_id": 2 })).await;
        let p = make_provider(&server.uri());
        let mut extras = extras_without_quality_or_ratio();
        extras.duration_seconds = 60.0;
        extras.audio = Some(true);
        p.generate(&ref_schema(id), &make_base("a tram crosses the city at night", id), &extras, &uploaded(&[])).await.unwrap();
        assert_eq!(
            sent_to(&server, TEXT_TO_VIDEO_PATH).await,
            json!({ "model": "v7", "prompt": "a tram crosses the city at night", "quality": "720p", "duration": 60, "aspect_ratio": "16:9", "generate_audio_switch": true })
        );
        p.generate(&ref_schema(id), &make_base("", id), &extras_without_quality_or_ratio(), &uploaded(&["first_frame"])).await.unwrap();
        assert_eq!(
            sent_to(&server, "/openapi/v2/video/img/generate").await,
            json!({ "model": "v7", "img_id": 31, "quality": "720p", "duration": 5 }),
            "no empty prompt, and no aspect_ratio"
        );
    }

    /// Reference images go to Fusion as `image_references`, each uploaded and
    /// named by its id, in the order the request lists them, with the ratio
    /// Fusion requires and without the multi-clip switch its schema lacks.
    /// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
    #[tokio::test]
    async fn reference_images_go_to_fusion_in_the_order_they_were_sent() {
        for (id, native) in [("pixverse/v7", "v7"), ("pixverse/v6", "v6"), ("pixverse/c1", "c1"), ("pixverse/v5.6", "v5.6"), ("pixverse/v5.5", "v5.5")] {
            let server = MockServer::start().await;
            mount_uploads(&server, &[41, 42, 43]).await;
            mount_ok(&server, "/openapi/v2/video/fusion/generate", json!({ "video_id": 3 })).await;
            let mut extras = extras_without_quality_or_ratio();
            extras.resolution = Some("720p".into());
            extras.extra = Some(json!({ "generate_multi_clip_switch": false }));
            let refs = MaterializedRequest {
                refs: ["a", "b", "c"]
                    .iter()
                    .map(|name| MaterializedRef {
                        role: "reference".into(),
                        form: MaterializedRefForm::MultipartField { field_name: "image".into(), bytes: bytes::Bytes::from(format!("PNG-{name}").into_bytes()), content_type: "image/png".into() },
                        time_s: None,
                    })
                    .collect(),
                cleanup: Cleanup::empty(),
            };
            let handle = make_provider(&server.uri()).generate(&ref_schema(id), &make_base("a dog plays in a room", id), &extras, &refs).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
            assert_eq!(handle.provider_job_id, "3");
            assert_eq!(
                sent_to(&server, "/openapi/v2/video/fusion/generate").await,
                json!({
                    "model": native, "prompt": "a dog plays in a room", "quality": "720p", "duration": 5, "aspect_ratio": "16:9",
                    "image_references": [{ "img_id": 41 }, { "img_id": 42 }, { "img_id": 43 }],
                }),
                "{id}"
            );
            let uploads: Vec<usize> = server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .filter(|r| r.url.path() == "/openapi/v2/image/upload")
                .filter_map(|r| ["PNG-a", "PNG-b", "PNG-c"].iter().position(|n| r.body.windows(5).any(|w| w == n.as_bytes())))
                .collect();
            assert_eq!(uploads, [0, 1, 2], "{id}: uploaded in the request's order");
        }
    }

    /// What Fusion does not take is refused before anything is uploaded:
    /// references on a model whose row has none ("V6 Max is not supported by
    /// this endpoint"), beside a frame, and on V5.5 with sound ("Cannot enable
    /// audio through this field") or the multi-clip switch its price adds.
    /// @see <https://docs.platform.pixverse.ai/reference-to-video-fusion-43051214e0.md> (2026-12-23)
    #[tokio::test]
    async fn references_pixverse_does_not_take_are_refused_before_any_upload() {
        let server = MockServer::start().await;
        let p = make_provider(&server.uri());
        let mut sound = extras_without_quality_or_ratio();
        sound.audio = Some(true);
        let mut multi = extras_without_quality_or_ratio();
        multi.extra = Some(json!({ "generate_multi_clip_switch": true }));
        for (id, extras, roles) in [
            ("pixverse/v6-max", extras_without_quality_or_ratio(), &["reference"][..]),
            ("pixverse/v5", extras_without_quality_or_ratio(), &["reference"][..]),
            ("pixverse/v6", extras_without_quality_or_ratio(), &["first_frame", "reference"][..]),
            ("pixverse/v7", extras_without_quality_or_ratio(), &["first_frame", "last_frame"][..]),
            ("pixverse/v5.5", sound, &["reference"][..]),
            ("pixverse/v5.5", multi, &["reference"][..]),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &uploaded(roles)).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id} {roles:?}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing uploaded or sent");
    }

    /// The lengths a model loses at 1080p: "`v3.5`, `v4`, `v4.5` | 5 or 8
    /// seconds | …; 8 seconds is unavailable at 1080p" and "`v5.5`, `v5.6` |
    /// 5, 8, or 10 seconds | …; 10 seconds is unavailable at 1080p". Refused
    /// before anything is sent; the same length a tier down still goes.
    /// @see <https://docs.platform.pixverse.ai/image-to-video-13016633e0.md> (2026-12-23)
    #[tokio::test]
    async fn a_length_a_model_does_not_make_at_1080p_is_refused() {
        for (id, secs) in [("pixverse/v3.5", 8.0), ("pixverse/v4.5", 8.0), ("pixverse/v5.5", 10.0), ("pixverse/v5.6", 10.0)] {
            let server = MockServer::start().await;
            mount_ok(&server, TEXT_TO_VIDEO_PATH, json!({ "video_id": 9 })).await;
            let p = make_provider(&server.uri());
            let mut extras = make_extras();
            extras.duration_seconds = secs;
            extras.resolution = Some("1080p".into());
            let err = p.generate(&ref_schema(id), &make_base("x", id), &extras, &uploaded(&[])).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
            assert!(server.received_requests().await.unwrap().is_empty(), "{id}: nothing sent");
            extras.resolution = Some("720p".into());
            p.generate(&ref_schema(id), &make_base("x", id), &extras, &uploaded(&[])).await.unwrap_or_else(|e| panic!("{id}: {secs} s at 720p: {e:?}"));
            let mut short = make_extras();
            short.resolution = Some("1080p".into());
            p.generate(&ref_schema(id), &make_base("x", id), &short, &uploaded(&[])).await.unwrap_or_else(|e| panic!("{id}: 5 s at 1080p: {e:?}"));
        }
    }

    /// Multi-Transition: "With 2 images use 1-8 seconds; with 3-7 images use
    /// 1-5 seconds per transition." A longer segment is refused by the
    /// preflight the quote runs, and by the submit, before any upload.
    /// @see <https://docs.platform.pixverse.ai/multi-transition-video-43051215e0.md> (2026-12-23)
    #[tokio::test]
    async fn a_multi_transition_segment_past_pixverses_limit_is_refused() {
        let id = "pixverse/v5-multi-transition";
        let schema = ref_schema(id);
        let asked = |times: &[f64]| {
            let refs: Vec<Value> = times.iter().map(|t| json!({ "type": "url", "value": "https://x/k.png", "role": "keyframe", "time_s": t })).collect();
            serde_json::from_value::<BaseGenerationRequest>(json!({ "model": id, "prompt": "x", "reference_images": refs })).unwrap()
        };
        let p = make_provider("http://127.0.0.1:9");
        for (times, ok) in [
            (&[0.0, 8.0][..], true),
            (&[0.0, 9.0][..], false),
            (&[0.0, 5.0, 10.0][..], true),
            (&[10.0, 0.0, 5.0][..], true),
            (&[0.0, 6.0, 7.0][..], false),
            (&[1.0, 3.0][..], false),
        ] {
            let roles = vec!["keyframe"; times.len()];
            let quoted = p.preflight(&schema, &asked(times), &extras_without_quality_or_ratio(), &roles);
            assert_eq!(quoted.is_ok(), ok, "{times:?}: {quoted:?}");
            if !ok {
                let server = MockServer::start().await;
                let sent = make_provider(&server.uri()).generate(&schema, &asked(times), &extras_without_quality_or_ratio(), &keyframes(times)).await.unwrap_err();
                assert_eq!(sent.to_string(), quoted.unwrap_err().to_string(), "{times:?}");
                assert!(server.received_requests().await.unwrap().is_empty(), "{times:?}: nothing uploaded");
            }
        }
    }

    /// "`ErrMsg` gives a brief error description; `Error.Message` gives the
    /// specific cause and suggested change", so the caller reads the second
    /// when PixVerse sends it.
    /// @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-23)
    #[tokio::test]
    async fn an_error_gives_pixverses_specific_cause() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ErrCode": 400017, "ErrMsg": "Invalid parameter", "Resp": null,
                "Error": { "Type": "FIELD_VALUE_INVALID", "Message": "Field 'quality' has an unsupported value for text-to-video generation.", "Param": { "Fields": ["quality"] } }
            })))
            .mount(&server)
            .await;
        let err = make_provider(&server.uri()).generate(&ref_schema("pixverse/v6"), &make_base("x", "pixverse/v6"), &make_extras(), &uploaded(&[])).await.unwrap_err();
        assert!(err.to_string().contains("Field 'quality' has an unsupported value"), "{err}");
    }

    /// A key is checked by asking for the account's balance: "This read-only
    /// request does not create a generation task." PixVerse answers a bad key
    /// 200 with an `ErrCode`, so only `ErrCode: 0` accepts one: "Check
    /// `ErrCode` even when HTTP status is 200."
    /// @see <https://docs.platform.pixverse.ai/get-account-balance-13778057e0.md> (2026-12-23)
    /// @see <https://docs.platform.pixverse.ai/error-codes-2394992m0.md> (2026-12-23)
    #[tokio::test]
    async fn a_key_is_checked_by_asking_for_the_balance() {
        use crate::providers::key_check::testing::{answer, reads, video};
        use crate::providers::KeyVerdict::*;
        let balance = |monthly: i64, package: i64| json!({ "ErrCode": 0, "ErrMsg": "success", "Resp": { "account_id": 1, "credit_monthly": monthly, "credit_package": package } });
        let sent = reads(
            &[video::<PixverseProvider>()],
            "GET /openapi/v2/account/balance",
            ("api-key", "the-key"),
            &[
                (answer(200, balance(0, 10000)), Accepted, ""),
                (answer(200, balance(0, 0)), Accepted, "no credit"),
                // What a made-up key got on 2026-12-23.
                (answer(200, json!({ "ErrCode": 10005, "ErrMsg": "apiKey is not registered" })), Refused, "PixVerse refused the key: apiKey is not registered"),
                (answer(200, json!({ "ErrCode": 99999, "ErrMsg": "Unknown error" })), Unknown, "Unknown error"),
            ],
        )
        .await;
        // "A unique UUID for this request."
        let ids: std::collections::HashSet<_> = sent.iter().map(|r| r.headers.get("ai-trace-id").expect("Ai-trace-id").clone()).collect();
        assert_eq!(ids.len(), sent.len());
    }
}
