// Fal.ai video generation provider
// API Reference: https://fal.ai/docs/documentation/model-apis/inference/queue
// Queue API: POST https://queue.fal.run/{endpoint} → poll status → fetch result
// Carried models: `MODELS` (fal/models.rs), one entry per catalog row: Lightricks' LTX, Black Forest Labs' FLUX 3 and 3.1, and the
// models fal resells from ByteDance, Kling, Google, Alibaba, MiniMax, PixVerse, Vidu, xAI, Meta, Luma, Sand AI,
// Kandinsky Lab, HeyGen and TBC.

use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::Duration;

use crate::capabilities::{ModelSchema, ParamSpec};
use crate::providers::model3d::fal::{
    fal_error_message, fal_refusal, fal_result_refusal, made_by_its_type, made_by_the_run, queue_app, queue_cancel, same_origin_url,
};
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Call, Refusal, Refused};
use crate::providers::{
    BaseGenerationRequest, CancelOutcome, Failure, ProviderError, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult,
    VideoProvider,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

mod models;
use models::{Endpoint, FalModel, Length, Loops, References, Resolution, SourceClip, Tiers, MODELS};

/// What litegen itself sends in a submit body; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] = &[
    "prompt",
    "negative_prompt",
    "duration",
    "num_frames",
    "frames_per_second",
    "resolution",
    "upscale_factor",
    "fps",
    "aspect_ratio",
    "seed",
    "loop",
    "image_url",
    "start_image_url",
    "first_frame_url",
    "first_image_url",
    "end_image_url",
    "last_frame_url",
    "keyframes",
    "image_urls",
    "reference_image_urls",
    "image_references",
    "video_url",
    "video_urls",
    "start_time",
    "retake_mode",
];

/// How far into its clip a retake may start, in seconds: LTX's `start_time` is
/// "0–20". Its longest window is the row's (`max_window_s`).
const RETAKE_STARTS_BY: f64 = 20.0;
/// How many frames of a clip LTX makes again: "at most 505 frames at the input
/// video's frame rate (about 21 seconds at 24fps)".
/// @see <https://docs.ltx.io/api-documentation/api-reference/async-video-generation/submit-retake.md> (2026-12-27)
const RETAKE_FRAMES: f64 = 505.0;

/// Fal.ai video generation provider: each catalog row's endpoints and fields
/// are its entry in [`MODELS`].
///
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — Verbatim: "The request
///   moves through three states before completion" (`IN_QUEUE`, `IN_PROGRESS`, `COMPLETED`); an
///   `error` is "present only if the request failed (only when `COMPLETED`)"
/// @see <https://fal.ai/explore> — the model index (fal.ai/models 308-redirects here;
///   2026-11-09): per-model API pages documenting each endpoint's input schema
pub struct FalVideoProvider {
    api: VendorApi,
}

/// What the images a request sends ask for, which chooses its endpoint
/// ([`FalVideoProvider::route`]).
enum Shape {
    /// No image: text to video.
    Text,
    First,
    FirstLast,
    /// A last frame with no first one.
    Last,
    /// Each keyframe's frame on the vendor's clock, in the order the request
    /// lists them.
    Keyframes(Vec<u32>),
    /// Reference images, with frames beside them where the endpoint takes both.
    References,
    /// A clip that runs on into its start, from a first frame or from none, at
    /// an endpoint of its own ([`Loops::Apart`]).
    Loop,
}

impl Shape {
    /// The images, in the words of a refusal.
    fn says(&self) -> &'static str {
        match self {
            Shape::Text => "no image",
            Shape::First => "a first frame alone",
            Shape::FirstLast => "a first and a last frame",
            Shape::Last => "a last frame alone",
            Shape::Keyframes(_) => "keyframes",
            Shape::References => "reference images",
            Shape::Loop => "a loop",
        }
    }
}

/// `a`, `a or b`, `a, b or c`.
fn any_of<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => items.concat(),
    }
}

impl FalVideoProvider {
    pub fn new() -> Self {
        Self { api: VendorApi::new("fal", "https://queue.fal.run", crate::providers::model3d::fal::fal_auth(), Duration::from_secs(600)) }
    }

    /// A submitted job's status, result and cancel URLs: the ones fal answered
    /// with when they are on the configured base — the key travels with each
    /// call — else rebuilt from that base with the endpoint's app id, since a
    /// URL with the endpoint path answers 405.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — Verbatim: "A URL that
    ///   contains the endpoint path, for example `fal-ai/flux/schnell/requests/...`, returns `405`."
    fn queue_urls(&self, job: &Value) -> (String, String, String) {
        let base = self.api.base();
        let rebuilt = format!("{base}/{}/requests/{}", queue_app(job["endpoint"].as_str().unwrap_or("")), job["request_id"].as_str().unwrap_or(""));
        let trusted = |k: &str| same_origin_url(base, job[k].as_str());
        let response = trusted("response_url").unwrap_or_else(|| rebuilt.clone());
        let status = trusted("status_url").unwrap_or_else(|| format!("{rebuilt}/status"));
        let cancel = format!("{response}/cancel");
        (status, response, cancel)
    }

    /// A catalog row's endpoints and fields. `None` for an id with no entry:
    /// refused, not sent to LTX Video (L13).
    fn resolve_spec(model: &str) -> Option<&'static FalModel> {
        MODELS.iter().find(|m| m.id == model)
    }

    /// The clip an operation works on, as a `data:` URI: fal takes one as a
    /// file input, and a clip litegen stores isn't reachable from fal in every
    /// deployment. A source the endpoint doesn't take is refused here, before
    /// any call: only its bytes say what it is, and a stored one its container.
    /// @see <https://fal.ai/docs/documentation/model-apis/fal-cdn> (2026-12-23) — Verbatim: "Models
    ///   also accept base64-encoded data URIs"
    fn source_uri(model: &ModelSchema, extras: &VideoExtras) -> Result<String, ProviderError> {
        let refuse = |why: String| ProviderError::InvalidRequest(format!("{}: {why}", model.id));
        let source = extras.source.as_ref().ok_or_else(|| refuse("needs a source_video to work on".into()))?;
        let formats: Vec<String> = match model.params.get("source_video") {
            Some(ParamSpec::SourceVideo(s)) => s.formats.iter().map(|f| f.to_uppercase()).collect(),
            _ => Vec::new(),
        };
        let mime = [("MP4", "video/mp4"), ("MOV", "video/quicktime")]
            .into_iter()
            .find(|(format, mime)| formats.iter().any(|f| f == format) && source.content_type.starts_with(mime))
            .map(|(_, mime)| mime)
            .ok_or_else(|| refuse(format!("takes an {} source, not {}", any_of(&formats), source.content_type)))?;
        Ok(crate::util::content::data_uri(mime, &source.bytes))
    }

    /// Refuse an edit whose length only cuts its source ("truncates from the
    /// start") more seconds than the source has: they would be charged for, and
    /// can't be made. And a retake of more frames than its model makes again.
    /// Known only once the clip has been read.
    fn check_length(model: &ModelSchema, spec: &FalModel, extras: &VideoExtras) -> Result<(), ProviderError> {
        if let (true, Some(window), Some(fps)) = (spec.retakes, extras.time_range, extras.source.as_ref().and_then(|clip| clip.fps)) {
            let seconds = window.end_s - window.start_s;
            // A frame's grace, for a window's ends and a rate that aren't whole.
            if seconds * fps > RETAKE_FRAMES + 1.0 {
                // Rounded down, so that the length it names is taken.
                let most = (RETAKE_FRAMES / fps * 10.0).floor() / 10.0;
                let [fps, seconds] = [fps, seconds].map(|n| (n * 100.0).round() / 100.0);
                return Err(ProviderError::InvalidRequest(format!(
                    "{}: makes at most {RETAKE_FRAMES} frames again: {most} s of a clip at {fps} frames a second, not {seconds} s",
                    model.id
                )));
            }
        }
        match (&spec.source, &extras.source) {
            (Some(SourceClip { cut_to_length: true, .. }), Some(source)) if extras.duration_seconds > source.duration_s.ceil() => {
                Err(ProviderError::InvalidRequest(format!(
                    "{}: edits no more than the source has: {} s asked of {} s",
                    model.id, extras.duration_seconds, source.duration_s
                )))
            }
            _ => Ok(()),
        }
    }

    /// The endpoint a request goes to, chosen by its images' roles, and what
    /// the images are. What the model's endpoints can't take, or fal doesn't
    /// price, is refused here. One copy: the `preflight` the quote runs and the
    /// submit both ask it, so a request is refused at both or at neither, in
    /// the same words. `keyframe_times` are the keyframes' `time_s`, in the
    /// order the request lists them.
    fn route(
        row: &ModelSchema,
        spec: &FalModel,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        roles: &[&str],
        keyframe_times: &[Option<f64>],
    ) -> Result<(Endpoint, Shape), ProviderError> {
        let refuse = |why: String| ProviderError::InvalidRequest(format!("{}: {why}", row.id));
        let looped = extras.r#loop == Some(true) && !matches!(spec.loops, Loops::None);
        let (endpoint, shape) = Self::by_images(spec, roles, keyframe_times, looped).map_err(refuse)?;
        Self::within_limits(row, spec, &endpoint, &shape, base, extras).map_err(refuse)?;
        Ok((endpoint, shape))
    }

    /// The endpoint for these images: keyframes, references, a first and a last
    /// frame, one frame, or none; or a loop's, where it has one of its own.
    fn by_images(spec: &FalModel, roles: &[&str], keyframe_times: &[Option<f64>], looped: bool) -> Result<(Endpoint, Shape), String> {
        // The start frame is any other image: `first_frame`, or `init` on the
        // rows that took one before first_frame existed.
        let first = roles.iter().any(|r| Self::starts_the_clip(r));
        let last = roles.contains(&"last_frame");
        if looped {
            if roles.iter().any(|r| !Self::starts_the_clip(r)) {
                return Err("a loop takes no image but a first frame".into());
            }
            if let Loops::Apart { text, image, .. } = spec.loops {
                return Ok((if first { *image } else { *text }, Shape::Loop));
            }
        }
        if roles.contains(&"keyframe") {
            let (endpoint, fps) = spec.keyframes.ok_or("takes no keyframes")?;
            if first || last {
                return Err("keyframes don't mix with a first or last frame: send those as keyframes at 0 s and at the end".into());
            }
            let mut at = Vec::with_capacity(keyframe_times.len());
            for t in keyframe_times {
                let t = t.ok_or("every keyframe needs time_s")?;
                // The nearest frame on the vendor's clock; the validator keeps
                // each time within the clip.
                at.push((t.max(0.0) * f64::from(fps)).round() as u32);
            }
            let mut sorted = at.clone();
            sorted.sort_unstable();
            if let Some(w) = sorted.windows(2).find(|w| w[0] == w[1]) {
                return Err(format!("two keyframes fall on frame {} at {fps} fps", w[0]));
            }
            return Ok((endpoint, Shape::Keyframes(at)));
        }
        if roles.contains(&"reference") {
            let endpoint = spec.references.ok_or("takes no reference images")?;
            if (first && endpoint.first.is_empty()) || (last && endpoint.last.is_empty()) {
                return Err("reference images don't mix with a first or last frame".into());
            }
            if last && !first {
                return Err("a last frame needs a first frame".into());
            }
            return Ok((endpoint, Shape::References));
        }
        if last {
            if !first && !spec.image.is_some_and(|e| e.last_alone) {
                return Err("a last frame needs a first frame".into());
            }
            let endpoint = spec.first_last.or(spec.image.filter(|e| !e.last.is_empty())).ok_or("takes no last frame")?;
            return Ok((endpoint, if first { Shape::FirstLast } else { Shape::Last }));
        }
        if first {
            return Ok((spec.image.ok_or("takes no first frame")?, Shape::First));
        }
        Ok((spec.text.ok_or("needs an image")?, Shape::Text))
    }

    /// Whether the request stays inside what the chosen endpoint takes and the
    /// model makes: fal's rules across two of a request's fields, which the
    /// catalog has no way to say.
    fn within_limits(
        row: &ModelSchema,
        spec: &FalModel,
        endpoint: &Endpoint,
        shape: &Shape,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
    ) -> Result<(), String> {
        let images = shape.says();
        let seconds = extras.duration_seconds;
        // An unasked resolution is the row's default, which is what is sent.
        let resolution = extras.resolution.as_deref().or(row.string_default("resolution"));
        match endpoint.tiers {
            Tiers::Prices(only) => {
                if let Some(r) = resolution.filter(|r| !only.contains(r)) {
                    return Err(format!("fal prices first-last and keyframe videos at {} only, not {r}", only.join(" and ")));
                }
            }
            Tiers::Makes(only) => {
                if let Some(r) = resolution.filter(|r| !only.contains(r)) {
                    return Err(format!("makes {} only with {images}, not {r}", any_of(only)));
                }
            }
            Tiers::All => {}
        }
        // The discrete values an endpoint takes (each row's `values`, or its
        // whole seconds, say them as well).
        match spec.length {
            Length::Whole(only) | Length::Text(only, _) if seconds > 0.0 && !only.is_empty() => Self::one_of("duration", seconds, only)?,
            Length::Whole(_) | Length::Text(..) | Length::Frames(_) if seconds.fract() != 0.0 => {
                return Err(format!("takes a duration in whole seconds; got {seconds}"));
            }
            _ => {}
        }
        if let Some((least, most)) = endpoint.seconds.filter(|(least, most)| seconds < f64::from(*least) || seconds > f64::from(*most)) {
            return Err(if least == most {
                format!("makes {most} s clips only with {images}, not {seconds} s")
            } else {
                format!("makes clips of {least} to {most} s with {images}, not {seconds} s")
            });
        }
        if let Some(fps) = extras.fps.filter(|_| !spec.fps_values.is_empty()) {
            Self::one_of("fps", f64::from(fps), spec.fps_values)?;
        }
        for long in spec.long_clips.iter().filter(|long| seconds > f64::from(long.over)) {
            // An unasked fps is the row's default, which long clips take.
            let fps = long.fps.is_empty() || extras.fps.is_none_or(|fps| long.fps.contains(&fps));
            if !fps || !resolution.is_none_or(|r| long.resolutions.contains(&r)) {
                let mut only = any_of(long.resolutions);
                if !long.fps.is_empty() {
                    only += &format!(" and {} fps", any_of(&long.fps.iter().map(u32::to_string).collect::<Vec<_>>()));
                }
                return Err(format!("makes clips over {} s only at {only}", long.over));
            }
        }
        for param in endpoint.lacks {
            let sent = match *param {
                "seed" => base.seed.is_some(),
                "negative_prompt" => base.negative_prompt.as_deref().is_some_and(|n| !n.is_empty()),
                "aspect_ratio" => extras.aspect_ratio.is_some(),
                "audio" => extras.audio.is_some(),
                other => other.strip_prefix("extra.").is_some_and(|key| extras.extra.as_ref().is_some_and(|e| !e[key].is_null())),
            };
            if sent {
                return Err(format!("takes no {} with {images}", param.trim_start_matches("extra.")));
            }
        }
        if spec.needs_ratio && extras.aspect_ratio.is_none() {
            return Err("needs an aspect_ratio: the shape to give the clip".into());
        }
        if endpoint.needs_prompt && base.prompt.trim().is_empty() {
            return Err(format!("{images} need a prompt"));
        }
        if let Some(most) = spec.prompt_bytes {
            for (name, text) in [("prompt", Some(&base.prompt)), ("negative_prompt", base.negative_prompt.as_ref())] {
                if let Some(text) = text.filter(|text| text.len() > most) {
                    return Err(format!("takes a {name} of at most {most} bytes in UTF-8; this one is {}", text.len()));
                }
            }
        }
        if !spec.hdr_at.is_empty() && extras.extra.as_ref().is_some_and(|e| e["hdr"] == Value::Bool(true)) {
            if let Some(r) = resolution.filter(|r| !spec.hdr_at.contains(r)) {
                return Err(format!("makes HDR at {} only, not {r}", any_of(spec.hdr_at)));
            }
        }
        if spec.retakes {
            let window = extras.time_range.ok_or("needs a time_range: the window to make again")?;
            if window.start_s > RETAKE_STARTS_BY {
                return Err(format!("a retake starts at most {RETAKE_STARTS_BY} s into the clip, not at {} s", window.start_s));
            }
        }
        if let (Loops::Apart { seconds: only, .. }, Shape::Loop) = (spec.loops, shape) {
            if !only.contains(&seconds) {
                return Err(format!("a loop lasts {} s, not {seconds} s", any_of(&only.iter().map(f64::to_string).collect::<Vec<_>>())));
            }
        }
        Ok(())
    }

    /// Whether an image of this role opens the clip: `first_frame`, or `init`.
    fn starts_the_clip(role: &str) -> bool {
        !matches!(role, "keyframe" | "last_frame" | "reference")
    }

    /// The materialized images as the fields of the endpoint [`Self::route`]
    /// chose; it refuses nothing (`route` did).
    fn images(endpoint: &Endpoint, shape: &Shape, materialized: &MaterializedRequest) -> Vec<(&'static str, Value)> {
        let of = |role: &'static str| materialized.refs.iter().filter(move |r| r.role == role);
        if let Shape::Keyframes(at) = shape {
            let mut pinned: Vec<(u32, String)> = of("keyframe").zip(at).map(|(r, frame)| (*frame, r.form.to_url())).collect();
            pinned.sort_by_key(|(frame, _)| *frame);
            let keyframes = pinned.into_iter().map(|(frame_index, image_url)| json!({ "frame_index": frame_index, "image_url": image_url })).collect();
            return vec![("keyframes", Value::Array(keyframes))];
        }
        let mut fields = Vec::new();
        let first = materialized.refs.iter().find(|r| Self::starts_the_clip(&r.role)).map(|r| r.form.to_url());
        let last = of("last_frame").next().map(|r| r.form.to_url());
        for (field, url) in [(endpoint.first, first), (endpoint.last, last)] {
            if let Some(url) = url.filter(|_| !field.is_empty()) {
                fields.push((field, Value::String(url)));
            }
        }
        let references: Vec<String> = of("reference").map(|r| r.form.to_url()).collect();
        if !references.is_empty() {
            match endpoint.references {
                References::None => {}
                References::Urls(field) => fields.push((field, json!(references))),
                References::Named { typed } => {
                    let named = references.into_iter().enumerate().map(|(i, url)| {
                        let mut reference = json!({ "image_url": url, "ref_name": format!("image{}", i + 1) });
                        if typed {
                            reference["type"] = json!("subject");
                        }
                        reference
                    });
                    fields.push(("image_references", Value::Array(named.collect())));
                }
            }
        }
        fields
    }

    /// The submit body for the endpoint [`Self::route`] chose, the source clip
    /// aside: every field under the name and in the form that endpoint takes.
    fn body(row: &ModelSchema, spec: &FalModel, base: &BaseGenerationRequest, extras: &VideoExtras, images: Vec<(&'static str, Value)>) -> Map<String, Value> {
        let mut body = Map::new();
        let mut set = |field: &str, value: Value| {
            body.insert(field.to_string(), value);
        };
        // Where a prompt is optional, an empty one is left out.
        if !base.prompt.is_empty() {
            set("prompt", json!(base.prompt));
        }
        let seconds = extras.duration_seconds;
        if seconds > 0.0 {
            match spec.length {
                Length::Fixed => {}
                Length::Whole(_) => set("duration", json!(seconds as u32)),
                Length::Text(_, unit) => set("duration", json!(format!("{}{unit}", seconds as u32))),
                Length::Number => set("duration", json!(seconds)),
                Length::Frames(fps) => {
                    set("num_frames", json!(seconds as u32 * fps + 1));
                    set("frames_per_second", json!(fps));
                }
            }
        }
        // The row's default when none is asked (E10): the clip is made at the
        // resolution it was quoted and charged at, not at fal's own.
        if let Some(resolution) = extras.resolution.as_deref().or(row.string_default("resolution")) {
            match spec.resolution {
                Resolution::None => {}
                Resolution::AsNamed => set("resolution", json!(resolution)),
                Resolution::Upscaled(factors) => {
                    if let Some((_, factor)) = factors.iter().find(|(made, _)| *made == resolution) {
                        set("upscale_factor", json!(factor));
                    }
                }
                Resolution::Sized(sizes) => {
                    let ratio = extras.aspect_ratio.as_deref().or(row.string_default("aspect_ratio"));
                    if let Some((_, _, width, height)) = sizes.iter().find(|(tier, shape, ..)| *tier == resolution && Some(*shape) == ratio) {
                        set("resolution", json!({ "width": width, "height": height }));
                    }
                }
            }
        }
        if let Some(fps) = extras.fps.filter(|_| !spec.fps_values.is_empty()) {
            set("fps", json!(fps));
        }
        if let Some(ratio) = extras.aspect_ratio.as_deref().filter(|_| spec.aspect_ratio) {
            set("aspect_ratio", json!(ratio));
        }
        if let Some(seed) = base.seed {
            set("seed", json!(seed));
        }
        if let Some(negative) = base.negative_prompt.as_deref().filter(|n| !n.is_empty()) {
            set("negative_prompt", json!(negative));
        }
        if let Some(looped) = extras.r#loop.filter(|_| matches!(spec.loops, Loops::Switch)) {
            set("loop", json!(looped));
        }
        if let Some(window) = extras.time_range.filter(|_| spec.retakes) {
            set("start_time", json!(window.start_s));
            // To the millisecond: 3.3 less 1.3 is a hair under the 2 s fal takes at least.
            set("duration", json!(((window.end_s - window.start_s) * 1000.0).round() / 1000.0));
            let track = match extras.replace.as_deref().or(row.string_default("replace")) {
                Some("video") => "replace_video",
                Some("audio") => "replace_audio",
                _ => "replace_audio_and_video",
            };
            set("retake_mode", json!(track));
        }
        for (field, value) in images {
            set(field, value);
        }
        // `extra` adds the endpoint's own knobs; it cannot replace a field
        // litegen sets (rule 11), which lax mode would otherwise let it.
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
            set(k, v.clone());
        }
        // PixelGenie L10: audio on or off, where the endpoint takes it. Where it
        // sets the price, the row's default is sent too.
        let default = match row.params.get("audio") {
            Some(ParamSpec::Bool(b)) if spec.audio_priced => b.default,
            _ => None,
        };
        if let Some(audio) = extras.audio.or(default) {
            set(spec.audio, json!(audio));
        }
        body
    }

    /// `value` as one of an endpoint's discrete integer values, or a refusal
    /// naming the accepted set (the row's `values` refuse the rest first; this
    /// keeps the adapter right for a row that says less).
    fn one_of(param: &str, value: f64, allowed: &[u32]) -> Result<(), String> {
        if allowed.iter().any(|&v| f64::from(v) == value) {
            return Ok(());
        }
        Err(format!("takes {param} one of {allowed:?}; got {value}"))
    }
}

impl Default for FalVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoProvider for FalVideoProvider {
    fn name(&self) -> &str {
        "fal"
    }

    fn inlines_source(&self) -> bool {
        true
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What fal would refuse, or doesn't price, on the endpoint the images
    /// choose: [`FalVideoProvider::route`], which the submit asks too. An id
    /// with no arm is the submit's `ModelNotSupported`, not this.
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some(spec) = Self::resolve_spec(&model.id) else { return Ok(()) };
        let times: Vec<Option<f64>> = base.reference_images.iter().filter(|r| r.role.as_deref() == Some("keyframe")).map(|r| r.time_s).collect();
        Self::check_length(model, spec, extras)?;
        Self::route(model, spec, base, extras, roles, &times).map(drop)
    }

    /// Submit a job to the Fal queue (`POST {queue.fal.run}/{endpoint}`),
    /// returning a `request_id` (plus `status_url`/`response_url`) to poll.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — submit a request: the
    ///   `Authorization: Key <token>` auth and the `request_id`/`status_url`/`response_url` response
    ///   fields. Verbatim: "Use the URLs from the submit response."
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &VideoExtras,
        materialized: &MaterializedRequest,
    ) -> Result<VideoGenerationHandle, ProviderError> {
        let spec = Self::resolve_spec(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "fal".into() })?;

        // The endpoint the images' roles choose, refused as the quote refused
        // it, and the images as its fields.
        let roles = materialized.roles();
        let times: Vec<Option<f64>> = materialized.refs.iter().filter(|r| r.role == "keyframe").map(|r| r.time_s).collect();
        Self::check_length(model, spec, extras)?;
        let (endpoint, shape) = Self::route(model, spec, base, extras, &roles, &times)?;
        let mut body = Self::body(model, spec, base, extras, Self::images(&endpoint, &shape, materialized));
        if let Some(takes) = &spec.source {
            let clip = Value::String(Self::source_uri(model, extras)?);
            let (field, clip) = if takes.listed { ("video_urls", json!([clip])) } else { ("video_url", clip) };
            body.insert(field.to_string(), clip);
        }
        // fal names the model by its endpoint: a mapping replaces the path.
        let endpoint = self.api.wire_model(&model.id, endpoint.path);
        let request = with_json(self.api.post(endpoint)?, Value::Object(body));
        let resp_json = send(request, "fal", Call::Billed).await?.json_unless(fal_refusal)?;
        let request_id = job_id(&resp_json, "/request_id", "fal")?;

        // Store request_id, endpoint, and optional status/response URLs for polling
        let job_data = json!({
            "request_id": request_id,
            "endpoint": endpoint,
            "status_url": resp_json["status_url"].as_str().unwrap_or(""),
            "response_url": resp_json["response_url"].as_str().unwrap_or(""),
        });

        Ok(VideoGenerationHandle { provider_job_id: job_data.to_string(), provider: "fal".to_string(), model: model.id.clone() })
    }

    /// Check queue status, then fetch the result when `COMPLETED`
    /// (`GET .../requests/{id}/status`, then `GET .../requests/{id}`).
    ///
    /// fal has no FAILED status: a failed run is `COMPLETED` with an `error`,
    /// or a result endpoint that answers the model's own error. Either is the
    /// job's verdict (`Ok(Failed)`); only a reply without fal's envelope on a
    /// transient code — a gateway's page — is worth asking again.
    ///
    /// @see <https://fal.ai/docs/api-reference/inference-api/queue/result.md> — Verbatim: "If the
    ///   model returned an error, this operation returns the same error."
    async fn poll_status(&self, handle: &VideoGenerationHandle) -> Result<VideoGenerationPollResult, ProviderError> {
        let job_data: Value = serde_json::from_str(&handle.provider_job_id).unwrap_or_default();
        let (status_url, response_url, _) = self.queue_urls(&job_data);
        let failed = |error: Failure| VideoGenerationPollResult {
            status: GenerationStatus::Failed,
            progress: 0,
            video_url: None,
            video_data: None,
            content_type: None,
            error: Some(error),
            metadata: HashMap::new(),
        };

        let request = self.api.request_to(reqwest::Method::GET, &status_url)?;
        let data = send(request, "fal", Call::Free).await?.json_unless(fal_refusal)?;

        let status = match data["status"].as_str() {
            Some("COMPLETED") => GenerationStatus::Completed,
            Some("IN_PROGRESS") => GenerationStatus::Processing,
            // fal's queue enum is closed: IN_QUEUE | IN_PROGRESS | COMPLETED.
            Some("IN_QUEUE") => GenerationStatus::Pending,
            other => return Ok(super::unknown_state("fal", other)),
        };
        if status != GenerationStatus::Completed {
            return Ok(VideoGenerationPollResult {
                status,
                progress: if status == GenerationStatus::Processing { 50 } else { 10 },
                video_url: None,
                video_data: None,
                content_type: Some("video/mp4".into()),
                error: None,
                metadata: HashMap::new(),
            });
        }
        if let Some(err) = data["error"].as_str() {
            let why = match data["error_type"].as_str() {
                Some(kind) => format!("{err} ({kind})"),
                None => err.to_string(),
            };
            return Ok(failed(Failure::new(why, made_by_its_type(&data))));
        }

        let answer = send(self.api.request_to(reqwest::Method::GET, &response_url)?, "fal", Call::Free).await?;
        if let Some(Refusal { why, refused: Refused::ForGood }) = fal_result_refusal(&answer) {
            return Ok(failed(Failure::new(format!("fal video result answered HTTP {}: {why}", answer.status.as_u16()), made_by_the_run(&answer))));
        }
        let result = answer.json_unless(fal_result_refusal)?;

        // Video URL is in various locations depending on the model
        let video_url = result["video"]["url"]
            .as_str()
            .or_else(|| result["video_url"].as_str())
            .or_else(|| result["videos"].as_array().and_then(|a| a.first()).and_then(|v| v["url"].as_str()))
            .or_else(|| result["output"]["url"].as_str())
            .map(String::from);
        let Some(video_url) = video_url else {
            return Ok(failed(match result.get("detail") {
                Some(_) => Failure::new(fal_error_message(&result), made_by_its_type(&result)),
                None => format!("fal reported COMPLETED but the result has no video URL: {result}").into(),
            }));
        };
        Ok(VideoGenerationPollResult {
            status: GenerationStatus::Completed,
            progress: 100,
            video_url: Some(video_url),
            video_data: None,
            content_type: Some("video/mp4".into()),
            error: None,
            metadata: HashMap::new(),
        })
    }

    /// Cancel a request (`PUT .../requests/{id}/cancel`, under the
    /// `response_url` the submit returned: [`queue_cancel`]).
    async fn cancel(&self, handle: &VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        let job: Value = serde_json::from_str(&handle.provider_job_id).unwrap_or_default();
        let (_, _, url) = self.queue_urls(&job);
        queue_cancel(self.api.request_to(reqwest::Method::PUT, url.as_str())?).await
    }

    async fn check_key(&self) -> crate::providers::KeyCheck {
        crate::providers::model3d::fal::check_key(&self.api).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// L13: every catalog row has its own entry, and an id with none is refused
    /// rather than billed as another model.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        for m in catalog.for_provider("fal").filter(|m| m.media_type == crate::capabilities::MediaType::Video) {
            assert!(FalVideoProvider::resolve_spec(&m.id).is_some(), "{} has no entry in MODELS", m.id);
        }
        assert!(FalVideoProvider::resolve_spec("fal/not-a-model").is_none());
        // Each entry is a row's, and no id is entered twice: the first would hide the second.
        let mut ids: Vec<&str> = MODELS.iter().map(|m| m.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), MODELS.len(), "an id is entered twice");
        let stale: Vec<&&str> = ids.iter().filter(|id| catalog.get(id).is_none()).collect();
        assert!(stale.is_empty(), "entries with no row: {stale:?}");
    }

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    fn empty_materialized() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest { refs: vec![] }
    }

    fn make_provider(api_base: &str) -> FalVideoProvider {
        let mut p = FalVideoProvider::new();
        p.configure(ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: "test-key".to_string(),
            api_keys: vec![],
            api_base: Some(api_base.to_string()),
            model_mapping: Default::default(),
            extra_headers: Default::default(),
            options: None,
        });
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

    #[tokio::test]
    async fn submits_fal_video_job_and_returns_handle() {
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/fal-ai/ltx-video"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "request_id": "fal_video_1",
                "status": "IN_QUEUE",
                "status_url": "",
                "response_url": ""
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("fal/video");
        let base = make_base("a robot walking through a city", "fal/video");
        let mut extras = make_extras();
        extras.audio = Some(false);
        let materialized = empty_materialized();

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        let handle = result.unwrap();

        // provider_job_id is JSON containing request_id
        let job_data: Value = serde_json::from_str(&handle.provider_job_id).unwrap();
        assert_eq!(job_data["request_id"], "fal_video_1");

        assert_eq!(handle.provider, "fal");
        assert_eq!(handle.model, "fal/video");

        // Verify outbound request body
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["prompt"], "a robot walking through a city");
        assert_eq!(body["generate_audio"], false, "PixelGenie L10: audio false");
    }

    /// `fal-ai/ltx-video`'s input schema is
    /// `[guidance_scale, seed, num_inference_steps, negative_prompt, prompt]`.
    /// There is no `image_url`; the image-to-video variant is a separate
    /// endpoint, `fal-ai/ltx-video/image-to-video`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-video>
    #[tokio::test]
    async fn reference_image_routes_to_the_image_to_video_endpoint() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fal-ai/ltx-video/image-to-video"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "request_id": "req-1"
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("fal/video");
        let base = make_base("pan across the valley", "fal/video");
        let materialized = crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".to_string(),
                form: crate::proxy::materializer::MaterializedRefForm::Url("https://example.com/frame.png".to_string()),
                time_s: None,
            }],
        };

        provider.generate(&schema, &base, &make_extras(), &materialized).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1, "should hit the i2v endpoint exactly once");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["image_url"], "https://example.com/frame.png");
    }

    /// None of the mapped fal video endpoints declare `aspect_ratio`, and only
    /// the Kling ones declare `duration`. Sending them to `fal-ai/ltx-video`
    /// puts fields in the body that its schema does not define.
    #[tokio::test]
    async fn does_not_send_duration_or_aspect_ratio_to_ltx_video() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fal-ai/ltx-video"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "request_id": "req-1"
            })))
            .mount(&server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("fal/video");
        let base = make_base("pan across the valley", "fal/video");
        // Set both fields explicitly so the assertions below are not vacuous.
        let mut extras = make_extras();
        extras.aspect_ratio = Some("16:9".to_string());
        assert!(extras.duration_seconds > 0.0, "duration must be set for this test to mean anything");

        provider.generate(&schema, &base, &extras, &empty_materialized()).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert!(body.get("aspect_ratio").is_none(), "ltx-video has no aspect_ratio: {body}");
        assert!(body.get("duration").is_none(), "ltx-video has no duration: {body}");
        assert_eq!(body["prompt"], "pan across the valley");
    }

    // ─── LTX-2.3: fal-ai/ltx-2.3/{text,image}-to-video ─────────────────────
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/text-to-video>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/image-to-video>

    const LTX23: &str = "fal/ltx-2.3";

    fn ltx23_extras() -> VideoExtras {
        VideoExtras {
            duration_seconds: 8.0,
            aspect_ratio: Some("9:16".to_string()),
            resolution: Some("1440p".to_string()),
            fps: Some(24),
            extra: Some(json!({ "generate_audio": false })),
            camera: None,
            audio: None,
            r#loop: None,
            source: None,
            direction: None,
            time_range: None,
            replace: None,
        }
    }

    fn start_frame() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".to_string(),
                form: crate::proxy::materializer::MaterializedRefForm::Url("https://example.com/frame.png".to_string()),
                time_s: None,
            }],
        }
    }

    /// Mount a submit response for `endpoint` whose status/response URLs point
    /// back at the mock server, so a later poll stays local.
    async fn mount_ltx23_submit(server: &MockServer, endpoint: &str) {
        let base = server.uri();
        Mock::given(method("POST"))
            .and(path(format!("/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "request_id": "ltx-1",
                "status": "IN_QUEUE",
                "status_url": format!("{base}/{endpoint}/requests/ltx-1/status"),
                "response_url": format!("{base}/{endpoint}/requests/ltx-1"),
            })))
            .mount(server)
            .await;
    }

    /// Text-only submit: the t2v endpoint, `Key` auth, and the fields its
    /// schema defines — duration and fps as integers from their enums.
    #[tokio::test]
    async fn ltx_2_3_text_only_submits_to_the_text_to_video_endpoint() {
        let server = MockServer::start().await;
        mount_ltx23_submit(&server, "fal-ai/ltx-2.3/text-to-video").await;

        let provider = make_provider(&server.uri());
        let handle = provider
            .generate(&ref_schema(LTX23), &make_base("a lighthouse in a storm", LTX23), &ltx23_extras(), &empty_materialized())
            .await
            .expect("generate");
        assert_eq!(handle.model, LTX23);
        let job: Value = serde_json::from_str(&handle.provider_job_id).unwrap();
        assert_eq!(job["endpoint"], "fal-ai/ltx-2.3/text-to-video");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].url.path(), "/fal-ai/ltx-2.3/text-to-video");
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Key test-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["prompt"], "a lighthouse in a storm");
        assert_eq!(body["duration"], json!(8));
        assert!(body["duration"].is_u64(), "duration is an integer enum: {body}");
        assert_eq!(body["resolution"], "1440p");
        assert_eq!(body["aspect_ratio"], "9:16");
        assert_eq!(body["fps"], json!(24));
        assert_eq!(body["generate_audio"], json!(false));
        assert!(body.get("image_url").is_none(), "t2v has no image_url: {body}");
        assert!(body.get("seed").is_none(), "ltx-2.3 has no seed: {body}");
    }

    /// A start frame routes to the i2v endpoint as `image_url` (required there).
    #[tokio::test]
    async fn ltx_2_3_start_frame_submits_to_the_image_to_video_endpoint() {
        let server = MockServer::start().await;
        mount_ltx23_submit(&server, "fal-ai/ltx-2.3/image-to-video").await;

        let provider = make_provider(&server.uri());
        provider.generate(&ref_schema(LTX23), &make_base("the waves rise", LTX23), &ltx23_extras(), &start_frame()).await.expect("generate");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].url.path(), "/fal-ai/ltx-2.3/image-to-video");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["image_url"], "https://example.com/frame.png");
        assert_eq!(body["prompt"], "the waves rise");
        assert_eq!(body["duration"], json!(8));
    }

    /// duration is 6 | 8 | 10 and fps 24 | 25 | 48 | 50: the row's `values`
    /// refuse the gaps first, and the adapter's `route` (its preflight and
    /// its submit) refuses them too, without calling fal.
    #[tokio::test]
    async fn ltx_2_3_rejects_duration_and_fps_outside_their_enums() {
        let server = MockServer::start().await;
        mount_ltx23_submit(&server, "fal-ai/ltx-2.3/text-to-video").await;
        let provider = make_provider(&server.uri());
        let schema = ref_schema(LTX23);

        let mut odd_duration = ltx23_extras();
        odd_duration.duration_seconds = 7.0;
        let mut odd_fps = ltx23_extras();
        odd_fps.fps = Some(30);
        for (extras, what) in [(odd_duration, "duration"), (odd_fps, "fps")] {
            match provider.generate(&schema, &make_base("x", LTX23), &extras, &empty_materialized()).await {
                Err(ProviderError::InvalidRequest(msg)) => assert!(msg.contains(what), "{msg}"),
                other => panic!("{what}: expected InvalidRequest, got {other:?}"),
            }
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing may be submitted");
    }

    /// Submit through the ltx-2.3 arm, then mount the given status (and,
    /// optionally, result) responses for the poll.
    async fn ltx23_poll(status: Value, result: Option<Value>) -> VideoGenerationPollResult {
        let server = MockServer::start().await;
        let endpoint = "fal-ai/ltx-2.3/text-to-video";
        mount_ltx23_submit(&server, endpoint).await;
        Mock::given(method("GET"))
            .and(path(format!("/{endpoint}/requests/ltx-1/status")))
            .respond_with(ResponseTemplate::new(200).set_body_json(status))
            .mount(&server)
            .await;
        if let Some(result) = result {
            Mock::given(method("GET"))
                .and(path(format!("/{endpoint}/requests/ltx-1")))
                .respond_with(ResponseTemplate::new(200).set_body_json(result))
                .mount(&server)
                .await;
        }
        let provider = make_provider(&server.uri());
        let handle = provider.generate(&ref_schema(LTX23), &make_base("x", LTX23), &ltx23_extras(), &empty_materialized()).await.expect("generate");
        provider.poll_status(&handle).await.expect("poll")
    }

    #[tokio::test]
    async fn ltx_2_3_queue_states_map_to_pending_and_processing() {
        let queued = ltx23_poll(json!({ "status": "IN_QUEUE", "queue_position": 2 }), None).await;
        assert_eq!(queued.status, GenerationStatus::Pending);
        let running = ltx23_poll(json!({ "status": "IN_PROGRESS" }), None).await;
        assert_eq!(running.status, GenerationStatus::Processing);
        assert!(running.video_url.is_none());
    }

    /// Success: COMPLETED, then the result's `video.url` (LTXV23…Response).
    #[tokio::test]
    async fn ltx_2_3_completed_returns_the_result_video_url() {
        let done = ltx23_poll(
            json!({ "status": "COMPLETED" }),
            Some(json!({ "video": { "url": "https://v3b.fal.media/files/out.mp4", "content_type": "video/mp4" } })),
        )
        .await;
        assert_eq!(done.status, GenerationStatus::Completed);
        assert_eq!(done.video_url.as_deref(), Some("https://v3b.fal.media/files/out.mp4"));
    }

    /// fal has no FAILED status: a failed request is COMPLETED with `error`
    /// (and `error_type`). That must surface as failed with fal's message.
    #[tokio::test]
    async fn ltx_2_3_completed_with_an_error_is_failed_with_the_vendor_message() {
        let failed = ltx23_poll(json!({ "status": "COMPLETED", "error": "Image could not be downloaded", "error_type": "image_load_error" }), None).await;
        assert_eq!(failed.status, GenerationStatus::Failed);
        let err = failed.error.expect("error message");
        assert!(err.contains("Image could not be downloaded"), "{err}");
        assert!(err.contains("image_load_error"), "{err}");
    }

    /// A COMPLETED result without a video URL is a failure, not an empty success.
    #[tokio::test]
    async fn ltx_2_3_completed_without_a_video_url_is_failed() {
        let empty = ltx23_poll(json!({ "status": "COMPLETED" }), Some(json!({ "video": {} }))).await;
        assert_eq!(empty.status, GenerationStatus::Failed);
        assert!(empty.video_url.is_none());
        assert!(empty.error.expect("error").contains("no video URL"));
    }

    // ─── Cancel (L18) ───────────────────────────────────────────────────────

    #[tokio::test]
    async fn cancel_puts_to_the_jobs_queue_url_and_maps_fals_four_answers() {
        use crate::providers::CancelOutcome;
        use wiremock::matchers::header;
        let cases = [
            (ResponseTemplate::new(200).set_body_json(serde_json::json!({ "status": "OK" })), CancelOutcome::NeverRan),
            (ResponseTemplate::new(200), CancelOutcome::Requested),
            (ResponseTemplate::new(202).set_body_json(serde_json::json!({ "status": "CANCELLATION_REQUESTED" })), CancelOutcome::Requested),
            (ResponseTemplate::new(400).set_body_json(serde_json::json!({ "status": "ALREADY_COMPLETED" })), CancelOutcome::AlreadyFinished),
            (ResponseTemplate::new(404).set_body_json(serde_json::json!({ "status": "NOT_FOUND" })), CancelOutcome::NotFound),
        ];
        for (answer, expected) in cases {
            let server = MockServer::start().await;
            // A sub-path endpoint's request lives under its app id: the
            // response_url fal returned at submit says where.
            Mock::given(method("PUT"))
                .and(path("/fal-ai/kling-video/requests/r1/cancel"))
                .and(header("authorization", "Key test-key"))
                .respond_with(answer)
                .expect(1)
                .mount(&server)
                .await;
            let job = serde_json::json!({
                "request_id": "r1",
                "endpoint": "fal-ai/kling-video/v2/master/text-to-video",
                "status_url": "",
                "response_url": format!("{}/fal-ai/kling-video/requests/r1", server.uri()),
            });
            let handle = VideoGenerationHandle { provider_job_id: job.to_string(), provider: "fal".into(), model: "fal/kling-video-v2-master".into() };
            assert_eq!(make_provider(&server.uri()).cancel(&handle).await.unwrap(), expected);
        }
    }

    // ─── fal audit, 2026-10-30: F02, F03, F05, F07, F10 ─────────────────────

    fn job_handle(model: &str, job: Value) -> VideoGenerationHandle {
        VideoGenerationHandle { provider_job_id: job.to_string(), provider: "fal".into(), model: model.into() }
    }

    /// F02: the key is never sent to a host fal names elsewhere, and a URL
    /// litegen builds names only the app — one with the endpoint path is a 405.
    #[tokio::test]
    async fn a_job_is_polled_and_cancelled_at_the_configured_base_by_its_app_id() {
        use wiremock::matchers::header;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/fal-ai/ltx-2.3/requests/r1/status"))
            .and(header("authorization", "Key test-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_PROGRESS" })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/fal-ai/ltx-2.3/requests/r1/cancel"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({ "status": "CANCELLATION_REQUESTED" })))
            .expect(1)
            .mount(&server)
            .await;
        let elsewhere = json!({
            "request_id": "r1", "endpoint": "fal-ai/ltx-2.3/text-to-video",
            "status_url": "https://elsewhere.example/fal-ai/ltx-2.3/requests/r1/status",
            "response_url": "https://elsewhere.example/fal-ai/ltx-2.3/requests/r1",
        });
        let p = make_provider(&server.uri());
        assert_eq!(p.poll_status(&job_handle("fal/ltx-2.3", elsewhere.clone())).await.unwrap().status, GenerationStatus::Processing);
        assert_eq!(p.cancel(&job_handle("fal/ltx-2.3", elsewhere)).await.unwrap(), CancelOutcome::Requested);
    }

    /// F03: fal has no FAILED status — a failure is COMPLETED with `error`, or
    /// a result that answers the model's own error, on every arm. Each is the
    /// job's verdict; only a gateway's page is worth asking again.
    #[tokio::test]
    async fn fals_verdicts_fail_the_job_and_a_gateway_page_is_asked_again() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/fal-ai/ltx-video/requests/r1/status"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED", "error": "prompt flagged", "error_type": "content_policy_violation" })),
            )
            .mount(&server)
            .await;
        let job = json!({ "request_id": "r1", "endpoint": "fal-ai/ltx-video", "status_url": "", "response_url": "" });
        let poll = make_provider(&server.uri()).poll_status(&job_handle("fal/video", job)).await.unwrap();
        assert_eq!((poll.status, poll.error.as_deref()), (GenerationStatus::Failed, Some("prompt flagged (content_policy_violation)")));
        use crate::providers::Made;
        assert_eq!(poll.error.unwrap().made(), Made::Maybe, "a runner may have been at work, and is billed then");

        let flagged = json!({ "detail": [{ "loc": ["body", "prompt"], "msg": "flagged", "type": "content_policy_violation" }] });
        for (answer, verdict) in [
            (
                ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "loc": ["body", "prompt"], "msg": "field required", "type": "missing" }] })),
                Some(("body.prompt: field required", Made::Nothing)),
            ),
            (ResponseTemplate::new(422).set_body_json(&flagged), Some(("body.prompt: flagged", Made::Maybe))),
            (ResponseTemplate::new(200).set_body_json(&flagged), Some(("body.prompt: flagged", Made::Maybe))),
            (
                ResponseTemplate::new(500).set_body_json(json!({ "detail": "the model crashed", "error_type": "internal_error" })),
                Some(("the model crashed (internal_error)", Made::Nothing)),
            ),
            (ResponseTemplate::new(502).set_body_string("<html>Bad Gateway</html>"), None),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/fal-ai/ltx-2.3/requests/r2/status"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" })))
                .mount(&server)
                .await;
            Mock::given(method("GET")).and(path("/fal-ai/ltx-2.3/requests/r2")).respond_with(answer).mount(&server).await;
            let job = json!({ "request_id": "r2", "endpoint": "fal-ai/ltx-2.3/text-to-video", "status_url": "", "response_url": "" });
            let got = make_provider(&server.uri()).poll_status(&job_handle("fal/ltx-2.3", job)).await;
            match verdict {
                Some((says, made)) => {
                    let poll = got.unwrap();
                    assert_eq!(poll.status, GenerationStatus::Failed, "{says}");
                    assert!(poll.error.as_deref().unwrap_or("").contains(says), "{says}: {:?}", poll.error);
                    assert_eq!(poll.error.unwrap().made(), made, "{says}");
                }
                None => assert!(matches!(got, Err(ProviderError::RequestFailed { retryable: true, .. })), "{got:?}"),
            }
        }
    }

    /// F05: `extra` cannot replace what litegen sends.
    #[tokio::test]
    async fn extra_cannot_replace_what_litegen_sends() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fal-ai/ltx-2.3/text-to-video"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r3", "status_url": "", "response_url": "" })))
            .mount(&server)
            .await;
        let mut extras = make_extras();
        extras.duration_seconds = 6.0;
        extras.extra =
            Some(json!({ "prompt": "something else", "duration": 10, "image_url": "https://elsewhere.example/a.png", "enable_prompt_expansion": false }));
        make_provider(&server.uri()).generate(&ref_schema("fal/ltx-2.3"), &make_base("a fox", "fal/ltx-2.3"), &extras, &empty_materialized()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["prompt"].as_str(), body["duration"].as_u64()), (Some("a fox"), Some(6)), "{body}");
        assert!(body.get("image_url").is_none(), "{body}");
        assert_eq!(body["enable_prompt_expansion"], false, "a knob litegen does not own still passes: {body}");
    }

    /// A reference of `role` by URL, at `time_s` for a keyframe.
    fn frame(role: &str, url: &str, time_s: Option<f64>) -> crate::proxy::materializer::MaterializedRef {
        crate::proxy::materializer::MaterializedRef {
            role: role.to_string(),
            form: crate::proxy::materializer::MaterializedRefForm::Url(url.to_string()),
            time_s,
        }
    }

    fn with_refs(refs: Vec<crate::proxy::materializer::MaterializedRef>) -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest { refs }
    }

    /// Each request's JSON body, by the path it was sent to.
    fn body_at(received: &[wiremock::Request], at: &str) -> Value {
        serde_json::from_slice(&received.iter().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
    }

    /// FLUX 3 video on fal picks its endpoint from the frames:
    /// - none: `…/text-to-video`;
    /// - a first frame: `…/image-to-video`, as `image_url`;
    /// - a first and a last frame: `…/first-last-frame-to-video`, as
    ///   `start_image_url` and `end_image_url`;
    /// - keyframes: `…/keyframes-to-video`, as `{frame_index, image_url}`
    ///   ("a position at 24 fps"), in time order.
    ///
    /// Duration goes as an integer and audio as `generate_audio`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/first-last-frame-to-video> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/keyframes-to-video> (2026-11-04)
    /// @see <https://docs.bfl.ml/cookbook/video_start_from_images.md> (2026-11-04)
    #[tokio::test]
    async fn flux_3_video_on_fal_picks_its_endpoint_from_the_frames() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-3-video";
        let schema = ref_schema(id);
        let mut e = make_extras();
        e.duration_seconds = 10.0;
        e.resolution = Some("1080p".into());
        e.aspect_ratio = Some("21:9".into());
        e.audio = Some(false);
        e.extra = Some(json!({ "safety_tolerance": 4 }));
        p.generate(&schema, &make_base("a canyon", id), &e, &empty_materialized()).await.expect("text-to-video");
        let first = || frame("first_frame", "https://cdn.example/a.png", None);
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &with_refs(vec![first()])).await.expect("image-to-video");
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &with_refs(vec![frame("last_frame", "https://cdn.example/z.png", None), first()]))
            .await
            .expect("first-last");
        let keyframes = vec![
            frame("keyframe", "https://cdn.example/k3.png", Some(5.0)),
            frame("keyframe", "https://cdn.example/k1.png", Some(0.0)),
            frame("keyframe", "https://cdn.example/k2.png", Some(2.5)),
        ];
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &with_refs(keyframes)).await.expect("keyframes");
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 4);
        let t2v = body_at(&received, "/blackforestlabs/flux-3/text-to-video");
        assert_eq!(t2v["duration"], json!(10), "an integer: {t2v}");
        assert_eq!((t2v["resolution"].as_str(), t2v["aspect_ratio"].as_str()), (Some("1080p"), Some("21:9")), "{t2v}");
        assert_eq!((&t2v["generate_audio"], &t2v["safety_tolerance"]), (&json!(false), &json!(4)), "{t2v}");
        assert!(t2v.get("seed").is_none() && t2v.get("image_url").is_none(), "{t2v}");
        assert_eq!(body_at(&received, "/blackforestlabs/flux-3/image-to-video")["image_url"], "https://cdn.example/a.png");
        let flf = body_at(&received, "/blackforestlabs/flux-3/first-last-frame-to-video");
        assert_eq!(
            (flf["start_image_url"].as_str(), flf["end_image_url"].as_str()),
            (Some("https://cdn.example/a.png"), Some("https://cdn.example/z.png")),
            "{flf}"
        );
        assert!(flf.get("image_url").is_none(), "{flf}");
        let kf = body_at(&received, "/blackforestlabs/flux-3/keyframes-to-video");
        assert_eq!(
            kf["keyframes"],
            json!([
                { "frame_index": 0, "image_url": "https://cdn.example/k1.png" },
                { "frame_index": 60, "image_url": "https://cdn.example/k2.png" },
                { "frame_index": 120, "image_url": "https://cdn.example/k3.png" },
            ]),
            "{kf}"
        );
        assert!(kf.get("image_url").is_none() && kf.get("start_image_url").is_none(), "{kf}");
    }

    /// Requests FLUX 3's endpoints don't take, or fal doesn't price, are
    /// refused before any call:
    /// - 1440p or 2160p with a last frame or keyframes (those endpoints price
    ///   "720p, and … 1080p" only);
    /// - a last frame without a first;
    /// - keyframes mixed with a first or last frame;
    /// - two keyframes on one frame;
    /// - a length that isn't a whole number of seconds.
    #[tokio::test]
    async fn flux_3_video_on_fal_refuses_what_its_endpoints_do_not_take() {
        let server = MockServer::start().await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-3-video";
        let schema = ref_schema(id);
        let at = |r: &str| {
            let mut e = make_extras();
            e.resolution = Some(r.into());
            e
        };
        let first_last = || with_refs(vec![frame("first_frame", "https://cdn.example/a.png", None), frame("last_frame", "https://cdn.example/z.png", None)]);
        let mut odd = make_extras();
        odd.duration_seconds = 7.5;
        let cases = vec![
            ("2160p with a last frame", at("2160p"), first_last()),
            ("1440p with keyframes", at("1440p"), with_refs(vec![frame("keyframe", "https://cdn.example/k.png", Some(0.0))])),
            ("a last frame alone", make_extras(), with_refs(vec![frame("last_frame", "https://cdn.example/z.png", None)])),
            (
                "keyframes with a first frame",
                make_extras(),
                with_refs(vec![frame("first_frame", "https://cdn.example/a.png", None), frame("keyframe", "https://cdn.example/k.png", Some(2.0))]),
            ),
            (
                "two keyframes on one frame",
                make_extras(),
                with_refs(vec![frame("keyframe", "https://cdn.example/k1.png", Some(1.0)), frame("keyframe", "https://cdn.example/k2.png", Some(1.01))]),
            ),
            ("7.5 s", odd, empty_materialized()),
        ];
        for (case, e, refs) in cases {
            let err = p.generate(&schema, &make_base("a canyon", id), &e, &refs).await.expect_err(case);
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{case}: {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
    }

    /// FLUX 3 Max on fal has no first-last endpoint. Its image-to-video takes
    /// the last frame as `end_image_url`, keyframes go to
    /// `…/flux-3-max/keyframes-to-video`, and it takes a `seed`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3-max/image-to-video> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3-max/keyframes-to-video> (2026-11-04)
    #[tokio::test]
    async fn flux_3_max_video_on_fal_sends_its_last_frame_to_image_to_video() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-3-max-video";
        let schema = ref_schema(id);
        let mut base = make_base("a canyon", id);
        base.seed = Some(42);
        let mut e = make_extras();
        e.extra = Some(json!({ "reasoning_level": "low" }));
        let ends = with_refs(vec![frame("first_frame", "https://cdn.example/a.png", None), frame("last_frame", "https://cdn.example/z.png", None)]);
        p.generate(&schema, &base, &e, &ends).await.expect("image-to-video");
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &with_refs(vec![frame("keyframe", "https://cdn.example/k.png", Some(0.0))]))
            .await
            .expect("keyframes");
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &empty_materialized()).await.expect("text-to-video");
        let received = server.received_requests().await.unwrap();
        let i2v = body_at(&received, "/blackforestlabs/flux-3-max/image-to-video");
        assert_eq!((i2v["image_url"].as_str(), i2v["end_image_url"].as_str()), (Some("https://cdn.example/a.png"), Some("https://cdn.example/z.png")), "{i2v}");
        assert_eq!((&i2v["seed"], &i2v["reasoning_level"], &i2v["duration"]), (&json!(42), &json!("low"), &json!(5)), "{i2v}");
        assert_eq!(
            body_at(&received, "/blackforestlabs/flux-3-max/keyframes-to-video")["keyframes"],
            json!([{ "frame_index": 0, "image_url": "https://cdn.example/k.png" }])
        );
        assert!(body_at(&received, "/blackforestlabs/flux-3-max/text-to-video").get("image_url").is_none());
    }

    /// E10: a clip asked without a `resolution` is quoted and charged at the
    /// row's default, so fal is sent that default (LTX-2.3's text-to-video:
    /// `"resolution": { "default": "1080p", "enum": ["1080p", "1440p", "2160p"] }`;
    /// FLUX 3 Video's row says 720p) instead of being left to pick its own.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/text-to-video> (drift snapshot `fal/carried-video.txt`, 2026-10-31)
    #[tokio::test]
    async fn an_unasked_resolution_is_sent_at_the_rows_default() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let mut ltx = ltx23_extras();
        ltx.resolution = None;
        p.generate(&ref_schema(LTX23), &make_base("a canyon", LTX23), &ltx, &empty_materialized()).await.expect("ltx-2.3");
        let flux = "fal/flux-3-video";
        p.generate(&ref_schema(flux), &make_base("a canyon", flux), &make_extras(), &empty_materialized()).await.expect("flux-3-video");
        let received = server.received_requests().await.unwrap();
        assert_eq!(body_at(&received, "/fal-ai/ltx-2.3/text-to-video")["resolution"], "1080p");
        assert_eq!(body_at(&received, "/blackforestlabs/flux-3/text-to-video")["resolution"], "720p");
    }

    /// FLUX 3 drafts on fal go to the four `/draft` twins, which take no
    /// `resolution` (a draft is 720p).
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-video/draft> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/first-last-frame-to-video/draft> (2026-11-04)
    #[tokio::test]
    async fn flux_3_video_drafts_on_fal_take_the_draft_endpoints() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-3-video-draft";
        let schema = ref_schema(id);
        let mut e = make_extras();
        e.resolution = Some("720p".into());
        p.generate(&schema, &make_base("a canyon", id), &e, &empty_materialized()).await.expect("text-to-video");
        let ends = with_refs(vec![frame("first_frame", "https://cdn.example/a.png", None), frame("last_frame", "https://cdn.example/z.png", None)]);
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &ends).await.expect("first-last");
        let received = server.received_requests().await.unwrap();
        let t2v = body_at(&received, "/blackforestlabs/flux-3/text-to-video/draft");
        assert!(t2v.get("resolution").is_none(), "{t2v}");
        assert_eq!(t2v["duration"], json!(5), "{t2v}");
        assert_eq!(body_at(&received, "/blackforestlabs/flux-3/first-last-frame-to-video/draft")["end_image_url"], "https://cdn.example/z.png");
    }

    /// FLUX 3.1 Video on fal and its fast mode pick their endpoint from the
    /// images: none is text-to-video, a first frame image-to-video (as
    /// `image_url`), references reference-to-video (as one `image_urls` list,
    /// in order). Every one takes duration, resolution, aspect_ratio and
    /// safety_tolerance; none takes a seed or an audio switch.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/text-to-video> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/image-to-video> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/fast/reference-to-video> (2026-12-23)
    #[tokio::test]
    async fn flux_3_1_video_on_fal_picks_its_endpoint_from_the_images() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        for (id, base) in [("fal/flux-3.1-video", "blackforestlabs/flux-3.1"), ("fal/flux-3.1-video-fast", "blackforestlabs/flux-3.1/fast")] {
            let schema = ref_schema(id);
            let mut e = make_extras();
            e.duration_seconds = 12.0;
            e.resolution = Some("2160p".into());
            e.aspect_ratio = Some("9:21".into());
            e.extra = Some(json!({ "safety_tolerance": 4, "image_urls": ["https://elsewhere.example/x.png"] }));
            p.generate(&schema, &make_base("a canyon", id), &e, &empty_materialized()).await.unwrap_or_else(|err| panic!("{id} text: {err:?}"));
            let first = with_refs(vec![frame("first_frame", "https://cdn.example/a.png", None)]);
            p.generate(&schema, &make_base("a canyon", id), &make_extras(), &first).await.unwrap_or_else(|err| panic!("{id} image: {err:?}"));
            let two = with_refs(vec![frame("reference", "https://cdn.example/r1.png", None), frame("reference", "https://cdn.example/r2.png", None)]);
            let handle = p
                .generate(&schema, &make_base("image 1 meets image 2", id), &make_extras(), &two)
                .await
                .unwrap_or_else(|err| panic!("{id} references: {err:?}"));
            assert_eq!(serde_json::from_str::<Value>(&handle.provider_job_id).unwrap()["endpoint"], format!("{base}/reference-to-video"), "{id}");
            let received = server.received_requests().await.unwrap();
            assert_eq!(
                body_at(&received, &format!("/{base}/text-to-video")),
                json!({ "prompt": "a canyon", "duration": 12, "resolution": "2160p", "aspect_ratio": "9:21", "safety_tolerance": 4 }),
                "{id}"
            );
            assert_eq!(
                body_at(&received, &format!("/{base}/image-to-video")),
                json!({ "prompt": "a canyon", "duration": 5, "resolution": "720p", "image_url": "https://cdn.example/a.png" }),
                "{id}"
            );
            assert_eq!(
                body_at(&received, &format!("/{base}/reference-to-video")),
                json!({ "prompt": "image 1 meets image 2", "duration": 5, "resolution": "720p", "image_urls": ["https://cdn.example/r1.png", "https://cdn.example/r2.png"] }),
                "{id}"
            );
        }
        // The validator keeps frames and references apart; so does the adapter, as a backstop, and a model
        // with no reference endpoint takes none.
        let sent = server.received_requests().await.unwrap().len();
        for (id, refs) in [
            ("fal/flux-3.1-video", vec![frame("first_frame", "https://cdn.example/a.png", None), frame("reference", "https://cdn.example/r.png", None)]),
            ("fal/flux-3.1-video", vec![frame("first_frame", "https://cdn.example/a.png", None), frame("last_frame", "https://cdn.example/z.png", None)]),
            ("fal/flux-3-video", vec![frame("reference", "https://cdn.example/r.png", None)]),
        ] {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &make_extras(), &with_refs(refs)).await.expect_err(id);
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert_eq!(server.received_requests().await.unwrap().len(), sent, "nothing more was sent");
    }

    fn clip(bytes: Vec<u8>, content_type: &str) -> crate::providers::VideoSource {
        crate::providers::VideoSource {
            bytes: bytes.into(),
            content_type: content_type.into(),
            duration_s: 6.0,
            width: Some(1280),
            height: Some(720),
            fps: Some(24.0),
        }
    }

    /// FLUX 3's extend-video on fal continues a source clip: the clip goes as
    /// `video_url`, a `data:` URI ("URL or data URI of the source MP4"), with
    /// the length, resolution, shape and audio of what is added. The draft twin
    /// has no `resolution`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video/draft> (2026-12-23)
    #[tokio::test]
    async fn flux_3_extend_video_on_fal_sends_the_source_clip_inline() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        let extras = || VideoExtras { source: Some(clip(b"MP4".to_vec(), "video/mp4")), direction: Some("forward".into()), ..make_extras() };
        let id = "fal/flux-3-extend-video";
        let mut e = extras();
        e.duration_seconds = 8.0;
        e.resolution = Some("1080p".into());
        e.aspect_ratio = Some("16:9".into());
        e.audio = Some(false);
        e.extra = Some(json!({ "safety_tolerance": 1, "video_url": "https://elsewhere.example/x.mp4" }));
        let handle = p.generate(&ref_schema(id), &make_base("the robot sits down", id), &e, &empty_materialized()).await.expect("extend");
        assert_eq!((handle.provider.as_str(), handle.model.as_str()), ("fal", id));
        let draft = "fal/flux-3-extend-video-draft";
        p.generate(&ref_schema(draft), &make_base("the robot sits down", draft), &extras(), &empty_materialized()).await.expect("draft");
        let received = server.received_requests().await.unwrap();
        assert_eq!(
            body_at(&received, "/blackforestlabs/flux-3/extend-video"),
            json!({
                "prompt": "the robot sits down", "video_url": "data:video/mp4;base64,TVA0", "duration": 8, "resolution": "1080p",
                "aspect_ratio": "16:9", "generate_audio": false, "safety_tolerance": 1,
            })
        );
        assert_eq!(
            body_at(&received, "/blackforestlabs/flux-3/extend-video/draft"),
            json!({ "prompt": "the robot sits down", "video_url": "data:video/mp4;base64,TVA0", "duration": 5 })
        );
    }

    /// "MP4, under 50 MB": a source of another kind, and none at all, are
    /// refused before any call (the core holds a larger one to the row's
    /// `max_bytes`).
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video> (2026-12-23)
    #[tokio::test]
    async fn flux_3_extend_video_on_fal_refuses_a_source_it_does_not_take() {
        let server = MockServer::start().await;
        let p = make_provider(&server.uri());
        for id in ["fal/flux-3-extend-video", "fal/flux-3-extend-video-draft"] {
            for (source, says) in [(Some(clip(b"GIF".to_vec(), "image/gif")), "takes an MP4 source"), (None, "needs a source_video")] {
                let e = VideoExtras { source, ..make_extras() };
                let err = p.generate(&ref_schema(id), &make_base("x", id), &e, &empty_materialized()).await.expect_err(says);
                assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains(says)), "{id} ({says}): {err:?}");
            }
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
    }

    /// LTX-2.5 on fal: text-to-video, or image-to-video with a start frame and
    /// a last frame as `end_image_url`, on the Pro or the Fast endpoint;
    /// integers for duration and fps. Fast makes clips over 10 s only "At 720p
    /// and 1080p, 24 or 25 FPS", so the rest is refused before any call.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/image-to-video/pro> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/text-to-video/fast> (2026-12-23)
    #[tokio::test]
    async fn ltx_2_5_on_fal_sends_its_frames_and_keeps_long_clips_small() {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let p = make_provider(&server.uri());
        for (id, tier) in [("fal/ltx-2.5-pro", "pro"), ("fal/ltx-2.5-fast", "fast")] {
            let mut e = make_extras();
            e.duration_seconds = 10.0;
            e.fps = Some(50);
            e.resolution = Some("720p".into());
            e.audio = Some(false);
            e.extra = Some(json!({ "camera_motion": "dolly_in" }));
            p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &empty_materialized()).await.unwrap_or_else(|err| panic!("{id} text: {err:?}"));
            let mut six = make_extras();
            six.duration_seconds = 6.0;
            let ends = with_refs(vec![frame("last_frame", "https://cdn.example/z.png", None), frame("first_frame", "https://cdn.example/a.png", None)]);
            p.generate(&ref_schema(id), &make_base("a canyon", id), &six, &ends).await.unwrap_or_else(|err| panic!("{id} image: {err:?}"));
            let received = server.received_requests().await.unwrap();
            assert_eq!(
                body_at(&received, &format!("/lightricks/ltx-2.5/text-to-video/{tier}")),
                json!({ "prompt": "a canyon", "duration": 10, "fps": 50, "resolution": "720p", "generate_audio": false, "camera_motion": "dolly_in" }),
                "{id}"
            );
            assert_eq!(
                body_at(&received, &format!("/lightricks/ltx-2.5/image-to-video/{tier}")),
                json!({ "prompt": "a canyon", "duration": 6, "resolution": "1080p", "image_url": "https://cdn.example/a.png", "end_image_url": "https://cdn.example/z.png" }),
                "{id}"
            );
        }
        let sent = server.received_requests().await.unwrap().len();
        let id = "fal/ltx-2.5-fast";
        for (resolution, fps, ok) in [
            (None, None, true),
            (Some("720p"), Some(24), true),
            (Some("1440p"), None, false),
            (Some("2160p"), Some(24), false),
            (Some("1080p"), Some(48), false),
        ] {
            let mut e = make_extras();
            e.duration_seconds = 20.0;
            e.resolution = resolution.map(str::to_string);
            e.fps = fps;
            let got = p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &empty_materialized()).await;
            match (got, ok) {
                (Ok(_), true) => {}
                (Err(ProviderError::InvalidRequest(why)), false) => assert!(why.contains("clips over 10 s only at 720p or 1080p and 24 or 25 fps"), "{why}"),
                (got, _) => panic!("20 s at {resolution:?} {fps:?}: {got:?}"),
            }
        }
        assert_eq!(server.received_requests().await.unwrap().len(), sent + 2, "only the two it makes were sent");
    }

    // ─── Models fal resells from other vendors, read 2026-12-23 ─────────────
    // Field names, types and values are each endpoint's own input schema
    // (https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<path>).
    // catalog_conformance.rs checks every request these rows take against the
    // schemas themselves; these pin what each choice of images sends, and where.

    const A: &str = "https://cdn.example/a.png";
    const Z: &str = "https://cdn.example/z.png";
    const R1: &str = "https://cdn.example/r1.png";
    const R2: &str = "https://cdn.example/r2.png";

    fn first() -> crate::proxy::materializer::MaterializedRequest {
        with_refs(vec![frame("first_frame", A, None)])
    }

    /// A first and a last frame, the last one listed first.
    fn both_ends() -> crate::proxy::materializer::MaterializedRequest {
        with_refs(vec![frame("last_frame", Z, None), frame("first_frame", A, None)])
    }

    fn two_references() -> crate::proxy::materializer::MaterializedRequest {
        with_refs(vec![frame("reference", R1, None), frame("reference", R2, None)])
    }

    /// Extras of `seconds`, and whatever else `more` sets.
    fn lasting(seconds: f64, more: impl FnOnce(&mut VideoExtras)) -> VideoExtras {
        let mut e = make_extras();
        e.duration_seconds = seconds;
        more(&mut e);
        e
    }

    /// Submit one request and return the path and body fal was sent; the
    /// handle must name the same endpoint.
    async fn submitted(id: &str, base: &BaseGenerationRequest, extras: &VideoExtras, refs: crate::proxy::materializer::MaterializedRequest) -> (String, Value) {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r" }))).mount(&server).await;
        let handle = make_provider(&server.uri()).generate(&ref_schema(id), base, extras, &refs).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1, "{id}");
        let path = received[0].url.path().trim_start_matches('/').to_string();
        assert_eq!(serde_json::from_str::<Value>(&handle.provider_job_id).unwrap()["endpoint"], path.as_str(), "{id}");
        (path, serde_json::from_slice(&received[0].body).unwrap())
    }

    /// An uploaded frame goes to fal as the type its bytes are, which a `data:`
    /// URI has to say: a JPEG and a WebP were both called PNGs.
    #[tokio::test]
    async fn an_uploaded_frame_is_labelled_by_its_own_bytes() {
        use base64::Engine;
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let (jpeg, webp) = (b64(b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01"), b64(b"RIFF\x00\x00\x00\x00WEBPVP8 "));
        let upload = |role: &str, b64: &str| crate::proxy::materializer::MaterializedRef {
            form: crate::proxy::materializer::MaterializedRefForm::Base64(b64.to_string()),
            ..frame(role, "", None)
        };
        let id = "fal/seedance-2.6";
        let (_, body) =
            submitted(id, &make_base("a canyon", id), &make_extras(), with_refs(vec![upload("first_frame", &jpeg), upload("last_frame", &webp)])).await;
        assert_eq!(body["image_url"], format!("data:image/jpeg;base64,{jpeg}"));
        assert_eq!(body["end_image_url"], format!("data:image/webp;base64,{webp}"));
    }

    /// `cases` of one row: the images, the path under `at` and the whole body.
    async fn sends(id: &str, prompt: &str, extras: &VideoExtras, cases: Vec<(crate::proxy::materializer::MaterializedRequest, &str, Value)>) {
        for (refs, path, body) in cases {
            assert_eq!(submitted(id, &make_base(prompt, id), extras, refs).await, (path.to_string(), body), "{id}");
        }
    }

    /// Seedance: `duration` as text, a first frame as `image_url` and a last
    /// one as `end_image_url`, references as `image_urls`.
    #[tokio::test]
    async fn seedance_on_fal_picks_its_endpoint_from_the_images() {
        for (id, at) in [
            ("fal/seedance-2.6", "bytedance/seedance-2.6"),
            ("fal/seedance-2.6-flash", "bytedance/seedance-2.6/flash"),
            ("fal/seedance-2.5", "bytedance/seedance-2.5"),
            ("fal/seedance-2.5-flash", "bytedance/seedance-2.5/flash"),
            ("fal/seedance-2.0", "bytedance/seedance-2.0"),
            ("fal/seedance-2.0-fast", "bytedance/seedance-2.0/fast"),
            ("fal/seedance-2.0-mini", "bytedance/seedance-2.0/mini"),
        ] {
            let e = lasting(9.0, |e| {
                e.resolution = Some("720p".into());
                e.audio = Some(false);
                e.extra = Some(json!({ "codec": "H265" }));
            });
            let body = |images: Value| {
                let mut b = json!({ "prompt": "a canyon", "duration": "9", "resolution": "720p", "generate_audio": false, "codec": "H265" });
                b.as_object_mut().unwrap().extend(images.as_object().unwrap().clone());
                b
            };
            sends(
                id,
                "a canyon",
                &e,
                vec![
                    (empty_materialized(), &format!("{at}/text-to-video"), body(json!({}))),
                    (first(), &format!("{at}/image-to-video"), body(json!({ "image_url": A }))),
                    (both_ends(), &format!("{at}/image-to-video"), body(json!({ "image_url": A, "end_image_url": Z }))),
                    (two_references(), &format!("{at}/reference-to-video"), body(json!({ "image_urls": [R1, R2] }))),
                ],
            )
            .await;
        }
        // An unasked resolution is the row's default, and an optional prompt left empty isn't sent.
        let (_, body) = submitted("fal/seedance-2.6", &make_base("", "fal/seedance-2.6"), &make_extras(), first()).await;
        assert_eq!(body, json!({ "duration": "5", "resolution": "720p", "image_url": A }));
    }

    /// Kling 4.0, its Flash and 4.5 Preview: `duration` as a number, frames as
    /// `start_image_url` and `end_image_url`, references beside them on
    /// reference-to-video.
    #[tokio::test]
    async fn kling_4_on_fal_picks_its_endpoint_from_the_images() {
        let e = lasting(12.0, |e| {
            e.resolution = Some("4k".into());
            e.extra = Some(json!({ "hdr": true }));
        });
        let framed = with_refs(vec![frame("reference", R1, None), frame("last_frame", Z, None), frame("first_frame", A, None), frame("reference", R2, None)]);
        sends(
            "fal/kling-video-v4",
            "x",
            &e,
            vec![
                (empty_materialized(), "kling/v4/text-to-video", json!({ "prompt": "x", "duration": 12, "resolution": "4k", "hdr": true })),
                (first(), "kling/v4/image-to-video", json!({ "prompt": "x", "duration": 12, "resolution": "4k", "hdr": true, "start_image_url": A })),
                (
                    both_ends(),
                    "kling/v4/image-to-video",
                    json!({ "prompt": "x", "duration": 12, "resolution": "4k", "hdr": true, "start_image_url": A, "end_image_url": Z }),
                ),
                (
                    two_references(),
                    "kling/v4/reference-to-video",
                    json!({ "prompt": "x", "duration": 12, "resolution": "4k", "hdr": true, "image_urls": [R1, R2] }),
                ),
                (
                    framed,
                    "kling/v4/reference-to-video",
                    json!({ "prompt": "x", "duration": 12, "resolution": "4k", "hdr": true, "start_image_url": A, "end_image_url": Z, "image_urls": [R1, R2] }),
                ),
            ],
        )
        .await;
        let five = make_extras();
        let framed = with_refs(vec![frame("reference", R1, None), frame("first_frame", A, None)]);
        sends(
            "fal/kling-video-v4-flash",
            "x",
            &five,
            vec![
                (empty_materialized(), "kling/v4/flash/text-to-video", json!({ "prompt": "x", "duration": 5, "resolution": "720p" })),
                (first(), "kling/v4/flash/image-to-video", json!({ "prompt": "x", "duration": 5, "resolution": "720p", "start_image_url": A })),
                (
                    framed,
                    "kling/v4/flash/reference-to-video",
                    json!({ "prompt": "x", "duration": 5, "resolution": "720p", "start_image_url": A, "image_urls": [R1] }),
                ),
            ],
        )
        .await;
        sends(
            "fal/kling-video-v4.5-preview",
            "x",
            &five,
            vec![
                (empty_materialized(), "kling/v4.5-preview/text-to-video", json!({ "prompt": "x", "duration": 5, "resolution": "1080p" })),
                (
                    both_ends(),
                    "kling/v4.5-preview/image-to-video",
                    json!({ "prompt": "x", "duration": 5, "resolution": "1080p", "start_image_url": A, "end_image_url": Z }),
                ),
                (
                    two_references(),
                    "kling/v4.5-preview/reference-to-video",
                    json!({ "prompt": "x", "duration": 5, "resolution": "1080p", "image_urls": [R1, R2] }),
                ),
            ],
        )
        .await;
    }

    /// Kling 3.0, its Turbo and O3: `duration` as text. Where audio sets the
    /// price the switch is always sent, at the row's default when unasked: on
    /// for 3.0, off for O3, as fal's own. O3's image-to-video names the first
    /// frame `image_url`, its reference-to-video `start_image_url`.
    #[tokio::test]
    async fn kling_3_and_o3_on_fal_always_send_the_audio_they_are_priced_at() {
        let e = make_extras();
        for tier in ["standard", "pro"] {
            let at = |mode: &str| format!("fal-ai/kling-video/v3/{tier}/{mode}");
            sends(
                &format!("fal/kling-video-v3-{tier}"),
                "x",
                &e,
                vec![
                    (empty_materialized(), &at("text-to-video"), json!({ "prompt": "x", "duration": "5", "generate_audio": true })),
                    (
                        both_ends(),
                        &at("image-to-video"),
                        json!({ "prompt": "x", "duration": "5", "generate_audio": true, "start_image_url": A, "end_image_url": Z }),
                    ),
                ],
            )
            .await;
            let at = |mode: &str| format!("fal-ai/kling-video/v3/turbo/{tier}/{mode}");
            sends(
                &format!("fal/kling-video-v3-turbo-{tier}"),
                "x",
                &e,
                vec![
                    (empty_materialized(), &at("text-to-video"), json!({ "prompt": "x", "duration": "5" })),
                    (first(), &at("image-to-video"), json!({ "prompt": "x", "duration": "5", "image_url": A })),
                ],
            )
            .await;
            let at = |mode: &str| format!("fal-ai/kling-video/o3/{tier}/{mode}");
            let framed = with_refs(vec![frame("reference", R1, None), frame("first_frame", A, None), frame("last_frame", Z, None)]);
            sends(
                &format!("fal/kling-video-o3-{tier}"),
                "x",
                &e,
                vec![
                    (empty_materialized(), &at("text-to-video"), json!({ "prompt": "x", "duration": "5", "generate_audio": false })),
                    (
                        both_ends(),
                        &at("image-to-video"),
                        json!({ "prompt": "x", "duration": "5", "generate_audio": false, "image_url": A, "end_image_url": Z }),
                    ),
                    (
                        framed,
                        &at("reference-to-video"),
                        json!({ "prompt": "x", "duration": "5", "generate_audio": false, "start_image_url": A, "end_image_url": Z, "image_urls": [R1] }),
                    ),
                ],
            )
            .await;
        }
        // 4K costs the same either way: the switch goes out only when named.
        let id = "fal/kling-video-v3-4k";
        let mut base = make_base("x", id);
        base.negative_prompt = Some("rain".into());
        let e = lasting(15.0, |e| {
            e.audio = Some(false);
            e.aspect_ratio = Some("9:16".into());
            e.extra = Some(json!({ "cfg_scale": 0.7, "shot_type": "intelligent" }));
        });
        assert_eq!(
            submitted(id, &base, &e, empty_materialized()).await,
            (
                "fal-ai/kling-video/v3/4k/text-to-video".to_string(),
                json!({ "prompt": "x", "negative_prompt": "rain", "duration": "15", "aspect_ratio": "9:16", "generate_audio": false, "cfg_scale": 0.7, "shot_type": "intelligent" })
            )
        );
        let (path, body) = submitted("fal/kling-video-o3-4k", &make_base("x", "fal/kling-video-o3-4k"), &make_extras(), first()).await;
        assert_eq!((path.as_str(), body), ("fal-ai/kling-video/o3/4k/image-to-video", json!({ "prompt": "x", "duration": "5", "image_url": A })));
    }

    /// Veo 3.1 takes `8s`, always with the audio switch, and names a pair of
    /// frames `first_frame_url` and `last_frame_url`; Omni Flash takes `8` and
    /// `end_image_url`.
    #[tokio::test]
    async fn google_on_fal_picks_its_endpoint_from_the_images() {
        let e = lasting(8.0, |e| e.aspect_ratio = Some("9:16".into()));
        let veo = |images: Value| {
            let mut b = json!({ "prompt": "x", "duration": "8s", "resolution": "720p", "aspect_ratio": "9:16", "generate_audio": true });
            b.as_object_mut().unwrap().extend(images.as_object().unwrap().clone());
            b
        };
        for (id, at, references) in
            [("fal/veo-3.1", "fal-ai/veo3.1", true), ("fal/veo-3.1-fast", "fal-ai/veo3.1/fast", true), ("fal/veo-3.1-lite", "fal-ai/veo3.1/lite", false)]
        {
            let (i2v, pair, r2v) = (format!("{at}/image-to-video"), format!("{at}/first-last-frame-to-video"), format!("{at}/reference-to-video"));
            let mut cases = vec![
                (empty_materialized(), at, veo(json!({}))),
                (first(), i2v.as_str(), veo(json!({ "image_url": A }))),
                (both_ends(), pair.as_str(), veo(json!({ "first_frame_url": A, "last_frame_url": Z }))),
            ];
            if references {
                cases.push((two_references(), r2v.as_str(), veo(json!({ "image_urls": [R1, R2] }))));
            }
            sends(id, "x", &e, cases).await;
        }
        let e = lasting(8.0, |e| e.resolution = Some("4k".into()));
        for (id, v) in [("fal/gemini-omni-flash-1.2", "v1.2"), ("fal/gemini-omni-flash-1.1", "v1.1")] {
            let at = |mode: &str| format!("google/gemini-omni-flash/{v}/{mode}");
            sends(
                id,
                "x",
                &e,
                vec![
                    (empty_materialized(), &at("text-to-video"), json!({ "prompt": "x", "duration": 8, "resolution": "4k" })),
                    (both_ends(), &at("image-to-video"), json!({ "prompt": "x", "duration": 8, "resolution": "4k", "image_url": A, "end_image_url": Z })),
                ],
            )
            .await;
        }
        let (path, body) = submitted("fal/gemini-omni-flash-1.1", &make_base("x", "fal/gemini-omni-flash-1.1"), &e, two_references()).await;
        assert_eq!((path.as_str(), &body["image_urls"]), ("google/gemini-omni-flash/v1.1/reference-to-video", &json!([R1, R2])));
    }

    /// Alibaba's models: the switch is `audio`, frames `start_image_url` and
    /// `end_image_url`, references `reference_image_urls`; Happy Horse and Wan
    /// 2.7 name them otherwise. HappyWan ends a clip on a last frame alone.
    #[tokio::test]
    async fn alibaba_on_fal_picks_its_endpoint_from_the_images() {
        for (id, at) in [
            ("fal/happy-wan", "alibaba/happy-wan"),
            ("fal/happy-wan-prime", "alibaba/happy-wan/prime"),
            ("fal/wan-3.0", "alibaba/wan-3.0"),
            ("fal/wan-3.0-prime", "alibaba/wan-3.0-prime"),
        ] {
            let e = lasting(7.0, |e| e.audio = Some(false));
            let body = |images: Value| {
                let mut b = json!({ "prompt": "x", "duration": 7, "resolution": "1080p", "audio": false });
                b.as_object_mut().unwrap().extend(images.as_object().unwrap().clone());
                b
            };
            let (t2v, i2v, r2v) = (format!("{at}/text-to-video"), format!("{at}/image-to-video"), format!("{at}/reference-to-video"));
            let mut cases = vec![
                (empty_materialized(), t2v.as_str(), body(json!({}))),
                (both_ends(), i2v.as_str(), body(json!({ "start_image_url": A, "end_image_url": Z }))),
                (two_references(), r2v.as_str(), body(json!({ "reference_image_urls": [R1, R2] }))),
            ];
            if id.starts_with("fal/happy-wan") {
                cases.push((with_refs(vec![frame("last_frame", Z, None)]), i2v.as_str(), body(json!({ "end_image_url": Z }))));
            }
            sends(id, "x", &e, cases).await;
        }
        let e = lasting(4.0, |e| e.resolution = Some("720p".into()));
        sends(
            "fal/happy-horse-1.1",
            "x",
            &e,
            vec![
                (first(), "alibaba/happy-horse/v1.1/image-to-video", json!({ "prompt": "x", "duration": 4, "resolution": "720p", "image_url": A })),
                (
                    two_references(),
                    "alibaba/happy-horse/v1.1/reference-to-video",
                    json!({ "prompt": "x", "duration": 4, "resolution": "720p", "image_urls": [R1, R2] }),
                ),
            ],
        )
        .await;
        sends(
            "fal/wan-2.7-video",
            "x",
            &e,
            vec![
                (empty_materialized(), "fal-ai/wan/v2.7/text-to-video", json!({ "prompt": "x", "duration": 4, "resolution": "720p" })),
                (
                    both_ends(),
                    "fal-ai/wan/v2.7/image-to-video",
                    json!({ "prompt": "x", "duration": 4, "resolution": "720p", "image_url": A, "end_image_url": Z }),
                ),
                (
                    two_references(),
                    "fal-ai/wan/v2.7/reference-to-video",
                    json!({ "prompt": "x", "duration": 4, "resolution": "720p", "reference_image_urls": [R1, R2] }),
                ),
            ],
        )
        .await;
        let hdr = lasting(5.0, |e| {
            e.resolution = Some("4k".into());
            e.extra = Some(json!({ "hdr": true }));
        });
        assert_eq!(
            submitted("fal/happy-wan-prime", &make_base("x", "fal/happy-wan-prime"), &hdr, empty_materialized()).await.1,
            json!({ "prompt": "x", "duration": 5, "resolution": "4k", "hdr": true })
        );
    }

    /// MiniMax: H3 takes a last frame alone; H3 Max a fraction of a second
    /// ("minimum": 0.92); Hailuo 2.3 `"6"` or `"10"` on Standard, no length on
    /// Pro, and never a resolution.
    #[tokio::test]
    async fn minimax_on_fal_picks_its_endpoint_from_the_images() {
        for (id, at, seconds, resolution) in [
            ("fal/minimax-h3", "minimax/h3", 6.0, "2K"),
            ("fal/minimax-h3-max", "minimax/h3-max", 2.5, "768P"),
            ("fal/minimax-h3-max-turbo", "minimax/h3-max-turbo", 2.5, "768P"),
        ] {
            let duration = if id == "fal/minimax-h3" { json!(6) } else { json!(2.5) };
            let body = |images: Value| {
                let mut b = json!({ "prompt": "x", "duration": duration, "resolution": resolution });
                b.as_object_mut().unwrap().extend(images.as_object().unwrap().clone());
                b
            };
            sends(
                id,
                "x",
                &lasting(seconds, |_| {}),
                vec![
                    (empty_materialized(), &format!("{at}/text-to-video"), body(json!({}))),
                    (both_ends(), &format!("{at}/image-to-video"), body(json!({ "image_url": A, "end_image_url": Z }))),
                    (with_refs(vec![frame("last_frame", Z, None)]), &format!("{at}/image-to-video"), body(json!({ "end_image_url": Z }))),
                    (two_references(), &format!("{at}/reference-to-video"), body(json!({ "reference_image_urls": [R1, R2] }))),
                ],
            )
            .await;
        }
        // H3 Max's loops have endpoints of their own; asked not to loop, it says nothing of it.
        let looped = lasting(8.5, |e| e.r#loop = Some(true));
        sends(
            "fal/minimax-h3-max",
            "x",
            &looped,
            vec![
                (empty_materialized(), "minimax/h3-max/text-to-video/loop", json!({ "prompt": "x", "duration": 8.5, "resolution": "768P" })),
                (first(), "minimax/h3-max/image-to-video/loop", json!({ "prompt": "x", "duration": 8.5, "resolution": "768P", "image_url": A })),
            ],
        )
        .await;
        let once = lasting(8.5, |e| e.r#loop = Some(false));
        sends(
            "fal/minimax-h3-max",
            "x",
            &once,
            vec![(first(), "minimax/h3-max/image-to-video", json!({ "prompt": "x", "duration": 8.5, "resolution": "768P", "image_url": A }))],
        )
        .await;
        let ten = lasting(10.0, |e| e.extra = Some(json!({ "prompt_optimizer": false })));
        sends(
            "fal/hailuo-2.3-standard",
            "x",
            &ten,
            vec![
                (
                    empty_materialized(),
                    "fal-ai/minimax/hailuo-2.3/standard/text-to-video",
                    json!({ "prompt": "x", "duration": "10", "prompt_optimizer": false }),
                ),
                (
                    first(),
                    "fal-ai/minimax/hailuo-2.3/standard/image-to-video",
                    json!({ "prompt": "x", "duration": "10", "prompt_optimizer": false, "image_url": A }),
                ),
            ],
        )
        .await;
        sends("fal/hailuo-2.3-pro", "x", &make_extras(), vec![(empty_materialized(), "fal-ai/minimax/hailuo-2.3/pro/text-to-video", json!({ "prompt": "x" }))])
            .await;
        sends(
            "fal/hailuo-2.3-fast-standard",
            "x",
            &lasting(6.0, |_| {}),
            vec![(first(), "fal-ai/minimax/hailuo-2.3-fast/standard/image-to-video", json!({ "prompt": "x", "duration": "6", "image_url": A }))],
        )
        .await;
        sends(
            "fal/hailuo-2.3-fast-pro",
            "x",
            &make_extras(),
            vec![(first(), "fal-ai/minimax/hailuo-2.3-fast/pro/image-to-video", json!({ "prompt": "x", "image_url": A }))],
        )
        .await;
    }

    /// PixVerse: the switch is `generate_audio_switch`, always sent where it
    /// sets the price (V6 and C1, not V7); two frames go to …/transition as
    /// `first_image_url` and `end_image_url`; references as named
    /// `image_references`, on C1 each a `subject`.
    #[tokio::test]
    async fn pixverse_on_fal_picks_its_endpoint_from_the_images() {
        let e = make_extras();
        sends("fal/pixverse-v7", "@image1 waves", &e, vec![
            (first(), "pixverse/v7/image-to-video", json!({ "prompt": "@image1 waves", "duration": 5, "resolution": "720p", "image_url": A })),
            (
                two_references(),
                "pixverse/v7/reference-to-video",
                json!({ "prompt": "@image1 waves", "duration": 5, "resolution": "720p", "image_references": [{ "image_url": R1, "ref_name": "image1" }, { "image_url": R2, "ref_name": "image2" }] }),
            ),
        ])
        .await;
        for v in ["v6", "c1"] {
            let id = format!("fal/pixverse-{v}");
            let at = |mode: &str| format!("fal-ai/pixverse/{v}/{mode}");
            sends(
                &id,
                "x",
                &e,
                vec![
                    (empty_materialized(), &at("text-to-video"), json!({ "prompt": "x", "duration": 5, "resolution": "720p", "generate_audio_switch": false })),
                    (
                        first(),
                        &at("image-to-video"),
                        json!({ "prompt": "x", "duration": 5, "resolution": "720p", "generate_audio_switch": false, "image_url": A }),
                    ),
                    (
                        both_ends(),
                        &at("transition"),
                        json!({ "prompt": "x", "duration": 5, "resolution": "720p", "generate_audio_switch": false, "first_image_url": A, "end_image_url": Z }),
                    ),
                ],
            )
            .await;
        }
        let (path, body) = submitted("fal/pixverse-c1", &make_base("x", "fal/pixverse-c1"), &e, two_references()).await;
        assert_eq!(path, "fal-ai/pixverse/c1/reference-to-video");
        assert_eq!(
            body["image_references"],
            json!([{ "image_url": R1, "ref_name": "image1", "type": "subject" }, { "image_url": R2, "ref_name": "image2", "type": "subject" }])
        );
        let loud = lasting(8.0, |e| {
            e.audio = Some(true);
            e.extra = Some(json!({ "style": "clay", "thinking_type": "auto", "generate_multi_clip_switch": true }));
        });
        sends("fal/pixverse-v6-max", "x", &loud, vec![(
            first(),
            "pixverse/v6/max/image-to-video",
            json!({ "prompt": "x", "duration": 8, "resolution": "720p", "generate_audio_switch": true, "style": "clay", "thinking_type": "auto", "generate_multi_clip_switch": true, "image_url": A }),
        )])
        .await;
    }

    /// Vidu (`reference_image_urls`, `audio`), xAI, Meta, Luma, Sand AI,
    /// Kandinsky, HeyGen and TBC.
    #[tokio::test]
    async fn the_other_resold_models_on_fal_pick_their_endpoint_from_the_images() {
        let e = make_extras();
        sends(
            "fal/vidu-q4",
            "x",
            &e,
            vec![(first(), "fal-ai/vidu/q4/image-to-video", json!({ "prompt": "x", "duration": 5, "resolution": "720p", "image_url": A }))],
        )
        .await;
        let quiet = lasting(5.0, |e| e.audio = Some(false));
        sends(
            "fal/vidu-q4",
            "x",
            &quiet,
            vec![(
                two_references(),
                "fal-ai/vidu/q4/reference-to-video",
                json!({ "prompt": "x", "duration": 5, "resolution": "720p", "audio": false, "reference_image_urls": [R1, R2] }),
            )],
        )
        .await;
        for (id, tail) in [("fal/vidu-q3", ""), ("fal/vidu-q3-turbo", "/turbo")] {
            sends(
                id,
                "x",
                &quiet,
                vec![
                    (
                        empty_materialized(),
                        &format!("fal-ai/vidu/q3/text-to-video{tail}"),
                        json!({ "prompt": "x", "duration": 5, "resolution": "720p", "audio": false }),
                    ),
                    (
                        both_ends(),
                        &format!("fal-ai/vidu/q3/image-to-video{tail}"),
                        json!({ "prompt": "x", "duration": 5, "resolution": "720p", "audio": false, "image_url": A, "end_image_url": Z }),
                    ),
                ],
            )
            .await;
        }
        sends(
            "fal/vidu-q3-mix",
            "x",
            &e,
            vec![(
                two_references(),
                "fal-ai/vidu/q3/reference-to-video/mix",
                json!({ "prompt": "x", "duration": 5, "resolution": "720p", "reference_image_urls": [R1, R2] }),
            )],
        )
        .await;

        let plain = json!({ "prompt": "x", "duration": 5, "resolution": "720p" });
        let with = |images: Value| {
            let mut b = plain.clone();
            b.as_object_mut().unwrap().extend(images.as_object().unwrap().clone());
            b
        };
        sends(
            "fal/grok-imagine-video-1.5",
            "x",
            &e,
            vec![
                (empty_materialized(), "xai/grok-imagine-video/v1.5/text-to-video", plain.clone()),
                (both_ends(), "xai/grok-imagine-video/v1.5/image-to-video", with(json!({ "image_url": A, "end_image_url": Z }))),
                (two_references(), "xai/grok-imagine-video/v1.5/reference-to-video", with(json!({ "reference_image_urls": [R1, R2] }))),
            ],
        )
        .await;
        sends(
            "fal/grok-imagine-video-1.5-lite",
            "x",
            &e,
            vec![
                (empty_materialized(), "xai/grok-imagine-video/v1.5/lite/text-to-video", plain.clone()),
                (first(), "xai/grok-imagine-video/v1.5/lite/image-to-video", with(json!({ "image_url": A }))),
            ],
        )
        .await;
        for (id, at) in [("fal/grok-imagine-video", "xai/grok-imagine-video"), ("fal/muse-video-2", "meta/muse-video-2")] {
            sends(
                id,
                "x",
                &e,
                vec![
                    (empty_materialized(), &format!("{at}/text-to-video"), plain.clone()),
                    (first(), &format!("{at}/image-to-video"), with(json!({ "image_url": A }))),
                    (two_references(), &format!("{at}/reference-to-video"), with(json!({ "reference_image_urls": [R1, R2] }))),
                ],
            )
            .await;
        }
        let looped = lasting(5.0, |e| e.r#loop = Some(true));
        sends(
            "fal/luma-ray-3.2",
            "x",
            &looped,
            vec![
                (empty_materialized(), "luma/agent/ray/v3.2/text-to-video", json!({ "prompt": "x", "duration": "5s", "resolution": "540p", "loop": true })),
                (first(), "luma/agent/ray/v3.2/image-to-video", json!({ "prompt": "x", "duration": "5s", "resolution": "540p", "loop": true, "image_url": A })),
            ],
        )
        .await;
        sends(
            "fal/luma-ray-3.2",
            "x",
            &e,
            vec![(
                both_ends(),
                "luma/agent/ray/v3.2/image-to-video",
                json!({ "prompt": "x", "duration": "5s", "resolution": "540p", "image_url": A, "end_image_url": Z }),
            )],
        )
        .await;
        sends(
            "fal/magi-2",
            "x",
            &e,
            vec![
                (both_ends(), "sand-ai/magi-2/image-to-video", json!({ "prompt": "x", "duration": 5, "image_url": A, "end_image_url": Z })),
                (two_references(), "sand-ai/magi-2/reference-to-video", json!({ "prompt": "x", "duration": 5, "reference_image_urls": [R1, R2] })),
            ],
        )
        .await;
        sends(
            "fal/heygen-video",
            "x",
            &e,
            vec![
                (first(), "heygen/heygen-video/image-to-video", json!({ "prompt": "x", "duration": 5, "resolution": "768p", "image_url": A })),
                (
                    two_references(),
                    "heygen/heygen-video/reference-to-video",
                    json!({ "prompt": "x", "duration": 5, "resolution": "768p", "reference_image_urls": [R1, R2] }),
                ),
            ],
        )
        .await;
        sends(
            "fal/mischief-2",
            "x",
            &quiet,
            vec![
                (empty_materialized(), "tbc/mischief/mischief-2/image-to-video", json!({ "prompt": "x", "duration": 5, "audio": false })),
                (
                    both_ends(),
                    "tbc/mischief/mischief-2/image-to-video",
                    json!({ "prompt": "x", "duration": 5, "audio": false, "image_url": A, "end_image_url": Z }),
                ),
            ],
        )
        .await;
        // Kandinsky makes 480p, and 1080p by its upscaler's factor.
        sends("fal/kandinsky-6-pro", "x", &e, vec![(empty_materialized(), "fal-ai/kandinsky6-pro/text-to-video", json!({ "prompt": "x" }))]).await;
        let sharp = lasting(5.0, |e| e.resolution = Some("1080p".into()));
        sends(
            "fal/kandinsky-6-pro",
            "x",
            &sharp,
            vec![(first(), "fal-ai/kandinsky6-pro/image-to-video", json!({ "prompt": "x", "upscale_factor": 2.25, "image_url": A }))],
        )
        .await;
    }

    /// LTX-2.3 Quality is asked in frames and pixels: 24 frames a second and
    /// one more, in sizes that are multiples of 32, one for every resolution and
    /// ratio the row offers.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3-quality/text-to-video> (2026-12-23)
    #[tokio::test]
    async fn ltx_2_3_quality_on_fal_is_asked_in_frames_and_pixels() {
        let id = "fal/ltx-2.3-quality";
        sends(
            id,
            "x",
            &make_extras(),
            vec![(
                empty_materialized(),
                "fal-ai/ltx-2.3-quality/text-to-video",
                json!({ "prompt": "x", "num_frames": 121, "frames_per_second": 24, "resolution": { "width": 1280, "height": 704 } }),
            )],
        )
        .await;
        let row = ref_schema(id);
        let Some(crate::capabilities::ParamSpec::AspectRatio(ratios)) = row.params.get("aspect_ratio") else { panic!("{id} aspect_ratio") };
        for (tier, seconds) in [("480p", 20.0), ("720p", 11.0), ("1080p", 5.0)] {
            for ratio in &ratios.allowed {
                let e = lasting(seconds, |e| {
                    e.resolution = Some(tier.into());
                    e.aspect_ratio = Some(ratio.clone());
                });
                let (_, body) = submitted(id, &make_base("x", id), &e, first()).await;
                let (w, h) = (body["resolution"]["width"].as_u64().unwrap(), body["resolution"]["height"].as_u64().unwrap());
                assert!(w % 32 == 0 && h % 32 == 0, "{tier} {ratio}: {w}x{h}");
                let (a, b) = ratio.split_once(':').unwrap();
                let asked = a.parse::<f64>().unwrap() / b.parse::<f64>().unwrap();
                assert!(((w as f64 / h as f64) / asked - 1.0).abs() < 0.03, "{tier} {ratio}: {w}x{h}");
                assert_eq!((body["num_frames"].as_u64(), body.get("aspect_ratio")), (Some(seconds as u64 * 24 + 1), None), "{tier} {ratio}: {body}");
            }
        }
    }

    /// What the endpoint a request's images choose takes less of than its row,
    /// and the vendors' rules across two fields, are refused before any call,
    /// in the words the quote uses.
    #[tokio::test]
    async fn resold_models_on_fal_refuse_what_the_chosen_endpoint_does_not_take() {
        let server = MockServer::start().await;
        let p = make_provider(&server.uri());
        let at = |resolution: &str| {
            let r = resolution.to_string();
            lasting(5.0, |e| e.resolution = Some(r))
        };
        let hdr_at = |resolution: &str| {
            let r = resolution.to_string();
            lasting(5.0, |e| {
                e.resolution = Some(r);
                e.extra = Some(json!({ "hdr": true }));
            })
        };
        let seeded = |id: &str| {
            let mut b = make_base("x", id);
            b.seed = Some(7);
            b
        };
        let ratio = || lasting(5.0, |e| e.aspect_ratio = Some("16:9".into()));
        let framed_reference = || with_refs(vec![frame("first_frame", A, None), frame("reference", R1, None)]);
        let last_alone = || with_refs(vec![frame("last_frame", Z, None)]);
        let base = |id: &str| make_base("x", id);
        let silent = |id: &str| make_base("", id);
        let long = |n: usize| {
            let mut b = make_base(&"é".repeat(n), "fal/pixverse-c1");
            b.negative_prompt = None;
            b
        };
        let cases: Vec<(&str, BaseGenerationRequest, VideoExtras, crate::proxy::materializer::MaterializedRequest, &str)> = vec![
            ("fal/kling-video-v4", base("fal/kling-video-v4"), hdr_at("720p"), empty_materialized(), "makes HDR at 1080p or 4k only, not 720p"),
            ("fal/kling-video-v4", silent("fal/kling-video-v4"), make_extras(), framed_reference(), "reference images need a prompt"),
            ("fal/kling-video-v4", base("fal/kling-video-v4"), ratio(), first(), "takes no aspect_ratio with a first frame alone"),
            ("fal/kling-video-v4", base("fal/kling-video-v4"), make_extras(), last_alone(), "a last frame needs a first frame"),
            ("fal/kling-video-v4-flash", base("fal/kling-video-v4-flash"), make_extras(), both_ends(), "takes no last frame"),
            ("fal/kling-video-v4.5-preview", silent("fal/kling-video-v4.5-preview"), make_extras(), both_ends(), "a first and a last frame need a prompt"),
            ("fal/seedance-2.6", base("fal/seedance-2.6"), make_extras(), framed_reference(), "reference images don't mix with a first or last frame"),
            ("fal/seedance-2.6", base("fal/seedance-2.6"), lasting(4.5, |_| {}), empty_materialized(), "takes a duration in whole seconds; got 4.5"),
            ("fal/veo-3.1", base("fal/veo-3.1"), lasting(4.0, |_| {}), two_references(), "makes 8 s clips only with reference images, not 4 s"),
            ("fal/veo-3.1-fast", seeded("fal/veo-3.1-fast"), lasting(8.0, |_| {}), two_references(), "takes no seed with reference images"),
            ("fal/veo-3.1", base("fal/veo-3.1"), lasting(5.0, |_| {}), empty_materialized(), "takes duration one of [4, 6, 8]; got 5"),
            (
                "fal/gemini-omni-flash-1.2",
                base("fal/gemini-omni-flash-1.2"),
                lasting(11.0, |_| {}),
                both_ends(),
                "makes clips of 3 to 10 s with a first and a last frame, not 11 s",
            ),
            ("fal/happy-wan-prime", base("fal/happy-wan-prime"), hdr_at("1080p"), empty_materialized(), "makes HDR at 4k only, not 1080p"),
            (
                "fal/wan-2.7-video",
                base("fal/wan-2.7-video"),
                lasting(11.0, |_| {}),
                two_references(),
                "makes clips of 2 to 10 s with reference images, not 11 s",
            ),
            (
                "fal/wan-2.7-video",
                base("fal/wan-2.7-video"),
                lasting(5.0, |e| e.extra = Some(json!({ "enable_prompt_expansion": false }))),
                two_references(),
                "takes no enable_prompt_expansion with reference images",
            ),
            ("fal/pixverse-v6", base("fal/pixverse-v6"), ratio(), first(), "takes no aspect_ratio with a first frame alone"),
            ("fal/pixverse-c1", long(1025), make_extras(), empty_materialized(), "takes a prompt of at most 2048 bytes in UTF-8; this one is 2050"),
            ("fal/vidu-q4", base("fal/vidu-q4"), lasting(5.0, |e| e.audio = Some(true)), first(), "takes no audio with a first frame alone"),
            ("fal/vidu-q4", silent("fal/vidu-q4"), make_extras(), two_references(), "reference images need a prompt"),
            ("fal/vidu-q4", base("fal/vidu-q4"), make_extras(), empty_materialized(), "needs an image"),
            ("fal/vidu-q3-turbo", base("fal/vidu-q3-turbo"), at("360p"), both_ends(), "makes 540p, 720p or 1080p only with a first and a last frame, not 360p"),
            (
                "fal/grok-imagine-video-1.5",
                base("fal/grok-imagine-video-1.5"),
                at("1080p"),
                two_references(),
                "makes 480p or 720p only with reference images, not 1080p",
            ),
            (
                "fal/grok-imagine-video",
                base("fal/grok-imagine-video"),
                lasting(11.0, |_| {}),
                two_references(),
                "makes clips of 1 to 10 s with reference images, not 11 s",
            ),
            ("fal/luma-ray-3.2", base("fal/luma-ray-3.2"), lasting(5.0, |e| e.r#loop = Some(true)), both_ends(), "a loop takes no image but a first frame"),
            (
                "fal/minimax-h3-max",
                base("fal/minimax-h3-max"),
                lasting(8.5, |e| e.r#loop = Some(true)),
                two_references(),
                "a loop takes no image but a first frame",
            ),
            (
                "fal/minimax-h3-max",
                base("fal/minimax-h3-max"),
                lasting(5.0, |e| e.r#loop = Some(true)),
                empty_materialized(),
                "a loop lasts 2.125, 4.25, 6.375, 8.5, 10.625 or 12.75 s, not 5 s",
            ),
            (
                "fal/minimax-h3-max",
                base("fal/minimax-h3-max"),
                lasting(8.5, |e| (e.r#loop, e.audio) = (Some(true), Some(false))),
                first(),
                "takes no audio with a loop",
            ),
            ("fal/ltx-2.3-quality", base("fal/ltx-2.3-quality"), lasting(12.0, |_| {}), empty_materialized(), "makes clips over 11 s only at 480p"),
            (
                "fal/ltx-2.3-quality",
                base("fal/ltx-2.3-quality"),
                lasting(6.0, |e| e.resolution = Some("1080p".into())),
                empty_materialized(),
                "makes clips over 5 s only at 480p or 720p",
            ),
        ];
        for (id, b, e, refs, says) in cases {
            let row = ref_schema(id);
            let roles: Vec<&str> = refs.refs.iter().map(|r| r.role.as_str()).collect();
            let quoted = p.preflight(&row, &b, &e, &roles).expect_err(says);
            assert!(matches!(&quoted, ProviderError::InvalidRequest(why) if why == &format!("{id}: {says}")), "{id} at the quote: {quoted:?} (want {says})");
            let sent = p.generate(&row, &b, &e, &refs).await.expect_err(says);
            assert_eq!(sent.to_string(), quoted.to_string(), "{id}");
        }
        // 1,024 two-byte characters are 2,048 bytes, which it takes.
        p.preflight(&ref_schema("fal/pixverse-c1"), &long(1024), &make_extras(), &[]).expect("2,048 bytes");
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
    }

    /// The resold operations on a clip send it inline as `video_url`, each with
    /// its own spelling of the length added: `7s` (Veo), `8` (Omni, PixVerse,
    /// Vidu), `2.5` (H3 Max Turbo), and `5s` for Luma's edit.
    #[tokio::test]
    async fn resold_operations_on_fal_send_the_source_clip_inline() {
        let on = |seconds: f64, more: fn(&mut VideoExtras)| {
            lasting(seconds, |e| {
                e.source = Some(clip(b"MP4".to_vec(), "video/mp4"));
                e.direction = Some("forward".into());
                more(e);
            })
        };
        let uri = "data:video/mp4;base64,TVA0";
        for (id, path, e, body) in [
            (
                "fal/veo-3.1-extend-video",
                "fal-ai/veo3.1/extend-video",
                on(7.0, |_| {}),
                json!({ "prompt": "x", "duration": "7s", "resolution": "720p", "generate_audio": true, "video_url": uri }),
            ),
            (
                "fal/veo-3.1-fast-extend-video",
                "fal-ai/veo3.1/fast/extend-video",
                on(7.0, |e| e.audio = Some(false)),
                json!({ "prompt": "x", "duration": "7s", "resolution": "720p", "generate_audio": false, "video_url": uri }),
            ),
            (
                "fal/gemini-omni-flash-1.2-extend-video",
                "google/gemini-omni-flash/v1.2/extend",
                on(8.0, |e| e.resolution = Some("1080p".into())),
                json!({ "prompt": "x", "duration": 8, "resolution": "1080p", "video_url": uri }),
            ),
            (
                "fal/minimax-h3-max-turbo-extend-video",
                "minimax/h3-max-turbo/extend-video",
                on(2.5, |e| e.aspect_ratio = Some("16:9".into())),
                json!({ "prompt": "x", "duration": 2.5, "resolution": "768P", "aspect_ratio": "16:9", "video_url": uri }),
            ),
            (
                "fal/pixverse-v6-extend-video",
                "fal-ai/pixverse/v6/extend",
                on(8.0, |_| {}),
                json!({ "prompt": "x", "duration": 8, "resolution": "720p", "generate_audio_switch": false, "video_url": uri }),
            ),
            (
                "fal/vidu-q2-extend-video",
                "fal-ai/vidu/q2/video-extension/pro",
                on(4.0, |_| {}),
                json!({ "prompt": "x", "duration": 4, "resolution": "720p", "video_url": uri }),
            ),
            (
                "fal/luma-ray-3.2-edit-video",
                "luma/agent/ray/v3.2/video-to-video",
                on(5.0, |e| e.extra = Some(json!({ "edit_strength": "flex_2" }))),
                json!({ "prompt": "x", "duration": "5s", "resolution": "540p", "edit_strength": "flex_2", "video_url": uri }),
            ),
            (
                "fal/wan-2.7-edit-video",
                "fal-ai/wan/v2.7/edit-video",
                on(5.0, |e| {
                    e.aspect_ratio = Some("1:1".into());
                    e.extra = Some(json!({ "audio_setting": "origin" }));
                }),
                json!({ "prompt": "x", "duration": 5, "resolution": "1080p", "aspect_ratio": "1:1", "audio_setting": "origin", "video_url": uri }),
            ),
        ] {
            assert_eq!(submitted(id, &make_base("x", id), &e, empty_materialized()).await, (path.to_string(), body), "{id}");
        }
        // Only the source's bytes say how long it is, so this is refused at submit.
        let lasts = |seconds: f64, source: f64| {
            let mut e = on(seconds, |_| {});
            e.source.as_mut().unwrap().duration_s = source;
            e
        };
        for (id, asked, source, why) in [
            // Its length only cuts the source: the rest would be charged and never made.
            ("fal/wan-2.7-edit-video", 5.0, 3.9, "edits no more than the source has: 5 s asked of 3.9 s"),
        ] {
            let e = lasts(asked, source);
            let err = make_provider("http://127.0.0.1:9").generate(&ref_schema(id), &make_base("x", id), &e, &empty_materialized()).await.expect_err(why);
            assert!(matches!(&err, ProviderError::InvalidRequest(said) if said == &format!("{id}: {why}")), "{err:?}");
        }
        // A clip a fraction short of the whole second asked for is cut nowhere.
        let id = "fal/wan-2.7-edit-video";
        let (_, body) = submitted(id, &make_base("x", id), &lasts(5.0, 4.96), empty_materialized()).await;
        assert_eq!(body["duration"], 5);
    }

    /// The edits and extensions fal bills by their clip. An edit sends no
    /// length, since what it makes is as long as its source; its resolution is
    /// always named, since the price is that resolution's (Grok's `auto` and
    /// Luma's 540p would be fal's own choice); and a model that takes images
    /// beside the clip gets them in the request's order.
    #[tokio::test]
    async fn clips_fal_bills_by_their_length_go_inline_with_no_length_of_their_own() {
        let with = |more: fn(&mut VideoExtras)| {
            let mut e = make_extras();
            e.source = Some(clip(b"MP4".to_vec(), "video/mp4"));
            e.duration_seconds = 6.0;
            more(&mut e);
            e
        };
        let uri = "data:video/mp4;base64,TVA0";
        let none = empty_materialized;
        for (id, path, e, refs, body) in [
            (
                "fal/flux-3-edit-video",
                "blackforestlabs/flux-3/edit-video",
                with(|e| e.extra = Some(json!({ "safety_tolerance": 4 }))),
                none(),
                json!({ "prompt": "x", "safety_tolerance": 4, "video_url": uri }),
            ),
            (
                "fal/kling-v4-edit-video",
                "kling/v4/video-to-video/edit",
                with(|e| {
                    e.aspect_ratio = Some("9:16".into());
                    e.extra = Some(json!({ "hdr": true, "keep_audio": true }));
                }),
                two_references(),
                json!({ "prompt": "x", "resolution": "1080p", "aspect_ratio": "9:16", "hdr": true, "keep_audio": true, "image_urls": [R1, R2], "video_url": uri }),
            ),
            ("fal/kling-v4-flash-edit-video", "kling/v4/flash/video-to-video", with(|_| {}), none(), json!({ "prompt": "x", "video_url": uri })),
            (
                "fal/kling-o3-standard-edit-video",
                "fal-ai/kling-video/o3/standard/video-to-video/edit",
                with(|_| {}),
                two_references(),
                json!({ "prompt": "x", "image_urls": [R1, R2], "video_url": uri }),
            ),
            (
                "fal/kling-o3-pro-edit-video",
                "fal-ai/kling-video/o3/pro/video-to-video/edit",
                with(|e| e.extra = Some(json!({ "keep_audio": false }))),
                none(),
                json!({ "prompt": "x", "keep_audio": false, "video_url": uri }),
            ),
            ("fal/kling-o3-4k-edit-video", "fal-ai/kling-video/o3/4k/video-to-video/edit", with(|_| {}), none(), json!({ "prompt": "x", "video_url": uri })),
            (
                "fal/gemini-omni-flash-1.1-edit-video",
                "google/gemini-omni-flash/v1.1/edit",
                with(|e| e.resolution = Some("4k".into())),
                none(),
                json!({ "prompt": "x", "resolution": "4k", "video_url": uri }),
            ),
            (
                "fal/gemini-omni-flash-1.2-edit-video",
                "google/gemini-omni-flash/v1.2/edit",
                with(|_| {}),
                none(),
                json!({ "prompt": "x", "resolution": "720p", "video_url": uri }),
            ),
            (
                "fal/happy-wan-edit-video",
                "alibaba/happy-wan/edit-video",
                with(|e| e.audio = Some(false)),
                two_references(),
                json!({ "prompt": "x", "resolution": "1080p", "audio": false, "reference_image_urls": [R1, R2], "video_url": uri }),
            ),
            (
                "fal/happy-wan-extend-video",
                "alibaba/happy-wan/extend-video",
                with(|e| e.duration_seconds = 45.0),
                none(),
                json!({ "prompt": "x", "duration": 45, "resolution": "1080p", "video_url": uri }),
            ),
            (
                "fal/happy-wan-prime-edit-video",
                "alibaba/happy-wan/prime/edit-video",
                with(|e| {
                    e.resolution = Some("4k".into());
                    e.extra = Some(json!({ "hdr": true }));
                }),
                none(),
                json!({ "prompt": "x", "resolution": "4k", "hdr": true, "video_url": uri }),
            ),
            (
                "fal/happy-wan-prime-extend-video",
                "alibaba/happy-wan/prime/extend-video",
                with(|e| e.duration_seconds = 2.0),
                none(),
                json!({ "prompt": "x", "duration": 2, "resolution": "1080p", "video_url": uri }),
            ),
            (
                "fal/happy-horse-edit-video",
                "alibaba/happy-horse/video-edit",
                with(|e| e.extra = Some(json!({ "audio_setting": "origin" }))),
                two_references(),
                json!({ "prompt": "x", "resolution": "1080p", "audio_setting": "origin", "reference_image_urls": [R1, R2], "video_url": uri }),
            ),
            (
                "fal/grok-imagine-edit-video",
                "xai/grok-imagine-video/edit-video",
                with(|_| {}),
                none(),
                json!({ "prompt": "x", "resolution": "480p", "video_url": uri }),
            ),
            (
                "fal/grok-imagine-extend-video",
                "xai/grok-imagine-video/extend-video",
                with(|e| e.duration_seconds = 10.0),
                none(),
                json!({ "prompt": "x", "duration": 10, "video_url": uri }),
            ),
            (
                "fal/muse-video-2-extend-video",
                "meta/muse-video-2/continue-video",
                with(|e| e.duration_seconds = 30.0),
                two_references(),
                json!({ "prompt": "x", "duration": 30, "reference_image_urls": [R1, R2], "video_url": uri }),
            ),
            // The one that takes several clips, and edits the first.
            (
                "fal/muse-video-2-edit-video",
                "meta/muse-video-2/video-to-video",
                with(|e| e.aspect_ratio = Some("1:1".into())),
                none(),
                json!({ "prompt": "x", "duration": 6, "aspect_ratio": "1:1", "video_urls": [uri] }),
            ),
            (
                "fal/luma-ray-3.2-reframe-video",
                "luma/agent/ray/v3.2/reframe",
                with(|e| e.aspect_ratio = Some("21:9".into())),
                none(),
                json!({ "prompt": "x", "resolution": "540p", "aspect_ratio": "21:9", "video_url": uri }),
            ),
            (
                "fal/bria-erase-video",
                "bria/video/erase/prompt",
                with(|e| e.extra = Some(json!({ "preserve_audio": false }))),
                none(),
                json!({ "prompt": "x", "preserve_audio": false, "video_url": uri }),
            ),
        ] {
            assert_eq!(submitted(id, &make_base("x", id), &e, refs).await, (path.to_string(), body), "{id}");
        }

        // A MOV goes as one where the vendor says it takes it, and only there.
        let mov = |e: &mut VideoExtras| e.source = Some(clip(b"MOV".to_vec(), "video/quicktime"));
        let id = "fal/kling-o3-pro-edit-video";
        let (_, body) = submitted(id, &make_base("x", id), &with(mov), none()).await;
        assert_eq!(body["video_url"], "data:video/quicktime;base64,TU9W");
        let nowhere = make_provider("http://127.0.0.1:9");
        for (id, e, says) in [
            ("fal/flux-3-edit-video", with(mov), "takes an MP4 source, not video/quicktime"),
            (id, with(|e| e.source = Some(clip(b"GIF8".to_vec(), "image/gif"))), "takes an MP4 or MOV source, not image/gif"),
            // Asked at the quote too, unlike what only the clip says.
            ("fal/luma-ray-3.2-reframe-video", with(|_| {}), "needs an aspect_ratio: the shape to give the clip"),
            (
                "fal/kling-v4-edit-video",
                with(|e| {
                    e.resolution = Some("720p".into());
                    e.extra = Some(json!({ "hdr": true }));
                }),
                "makes HDR at 1080p or 4k only, not 720p",
            ),
        ] {
            let err = nowhere.generate(&ref_schema(id), &make_base("x", id), &e, &none()).await.expect_err(says);
            assert!(matches!(&err, ProviderError::InvalidRequest(said) if said == &format!("{id}: {says}")), "{err:?}");
        }
    }

    /// LTX takes the window of a retake as its start and its length, and names
    /// the track in words of its own. A window of 2 s is one, whatever its ends'
    /// fractions leave of it in binary.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/retake-video> (2026-12-27)
    #[tokio::test]
    async fn a_retake_sends_its_window_and_the_track_it_makes_again() {
        let id = "fal/ltx-2.3-retake-video";
        let on = |start_s: f64, end_s: f64, replace: Option<&str>| {
            let mut e = make_extras();
            e.source = Some(clip(b"MP4".to_vec(), "video/mp4"));
            e.time_range = Some(crate::types::TimeRange { start_s, end_s });
            e.replace = replace.map(str::to_string);
            e
        };
        for (e, start, seconds, mode) in [
            (on(0.0, 5.0, None), 0.0, 5.0, "replace_audio_and_video"),
            (on(1.3, 3.3, Some("both")), 1.3, 2.0, "replace_audio_and_video"),
            (on(2.5, 6.0, Some("video")), 2.5, 3.5, "replace_video"),
            (on(20.0, 40.0, Some("audio")), 20.0, 20.0, "replace_audio"),
        ] {
            let (path, body) = submitted(id, &make_base("x", id), &e, empty_materialized()).await;
            assert_eq!(path, "fal-ai/ltx-2.3/retake-video");
            assert_eq!(
                body,
                json!({ "prompt": "x", "start_time": start, "duration": seconds, "retake_mode": mode, "video_url": "data:video/mp4;base64,TVA0" })
            );
        }
        // Asked at the quote too.
        let p = make_provider("http://127.0.0.1:9");
        let late = on(20.5, 23.0, None);
        let says = format!("{id}: a retake starts at most 20 s into the clip, not at 20.5 s");
        for err in [
            p.preflight(&ref_schema(id), &make_base("x", id), &late, &[]).expect_err("too late a start"),
            p.generate(&ref_schema(id), &make_base("x", id), &late, &empty_materialized()).await.expect_err("too late a start"),
        ] {
            assert!(matches!(&err, ProviderError::InvalidRequest(said) if *said == says), "{err:?}");
        }
    }

    /// "The edited section can be at most 505 frames at the input video's frame
    /// rate (about 21 seconds at 24fps)": of a clip at 30 frames a second, 16.8 s.
    /// The clip says how many it has, so this is refused once it has been read,
    /// which the quote does too.
    /// @see <https://docs.ltx.io/api-documentation/api-reference/async-video-generation/submit-retake.md> (2026-12-27)
    #[tokio::test]
    async fn a_retake_takes_no_more_frames_than_ltx_makes_again() {
        let id = "fal/ltx-2.3-retake-video";
        let on = |fps: Option<f64>, seconds: f64| {
            let mut e = make_extras();
            e.source = Some(crate::providers::VideoSource { fps, duration_s: 30.0, ..clip(b"MP4".to_vec(), "video/mp4") });
            e.time_range = Some(crate::types::TimeRange { start_s: 1.0, end_s: 1.0 + seconds });
            e
        };
        for (fps, seconds) in [(Some(24.0), 20.0), (Some(30.0), 16.8), (Some(60.0), 8.0), (None, 20.0)] {
            let (_, body) = submitted(id, &make_base("x", id), &on(fps, seconds), empty_materialized()).await;
            assert_eq!(body["duration"], json!(seconds), "{fps:?}");
        }
        let p = make_provider("http://127.0.0.1:9");
        for (fps, seconds, says) in [
            (30.0, 17.0, "makes at most 505 frames again: 16.8 s of a clip at 30 frames a second, not 17 s"),
            (59.94, 20.0, "makes at most 505 frames again: 8.4 s of a clip at 59.94 frames a second, not 20 s"),
            // NTSC's own rate, as a clip measures it. Its 505 frames last 16.85 s: 16.9 would be refused as well.
            (30_000.0 / 1001.0, 17.1, "makes at most 505 frames again: 16.8 s of a clip at 29.97 frames a second, not 17.1 s"),
        ] {
            let e = on(Some(fps), seconds);
            for err in [
                p.preflight(&ref_schema(id), &make_base("x", id), &e, &[]).expect_err(says),
                p.generate(&ref_schema(id), &make_base("x", id), &e, &empty_materialized()).await.expect_err(says),
            ] {
                assert!(matches!(&err, ProviderError::InvalidRequest(said) if *said == format!("{id}: {says}")), "{err:?}");
            }
        }
    }

    /// F10: no arm serves an endpoint the catalog does not carry.
    #[test]
    fn only_the_carried_endpoints_have_arms() {
        for gone in ["fal/kling", "fal-kling", "fal/kling-pro", "fal/minimax", "fal/minimax-hailuo", "fal/animate-diff", "fal/svd"] {
            assert!(FalVideoProvider::resolve_spec(gone).is_none(), "{gone}");
        }
    }
}
