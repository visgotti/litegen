// Fal.ai video generation provider
// API Reference: https://fal.ai/docs/documentation/model-apis/inference/queue
// Queue API: POST https://queue.fal.run/{endpoint} → poll status → fetch result
// Carried models: LTX Video, LTX-2.3, LTX-2.5 (Pro, Fast), FLUX 3 video (standard, drafts, Max,
// extend) and FLUX 3.1 video (and its fast mode)

use crate::providers::auth::Authorize;
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::proxy::materializer::{MaterializedRef, MaterializedRequest, MaterializedRefForm};
use crate::providers::{
    ApiKeyPool, BaseGenerationRequest, HealthCheckResult, ProviderError, ProviderInstanceConfig,
    CancelOutcome, VideoExtras, VideoGenerationHandle, VideoGenerationPollResult, VideoProvider, build_cost_estimate,
};
use crate::providers::model3d::fal::{
    fal_error_message, needs_retry, platform_key_check, queue_app, same_origin_url, transient, QueueReply,
};
use crate::types::*;

/// What litegen itself sends in a submit body; `extra` cannot replace it.
const OWNED_FIELDS: &[&str] = &[
    "prompt", "duration", "resolution", "fps", "aspect_ratio", "seed", "image_url", "start_image_url", "end_image_url",
    "keyframes", "image_urls", "video_url",
];

/// FLUX 3's clip lengths: "duration … 5 … 20", in whole seconds.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/keyframes-to-video> (2026-11-04)
const FLUX_3_SECONDS: &[u32] = &[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20];

/// FLUX 3's keyframe clock.
/// @see <https://docs.bfl.ml/cookbook/video_start_from_images.md> — Verbatim: "`frame_index` is a
///   position at 24 fps, so frame 0 opens the clip" and "Every `frame_index` must fit within
///   `duration × 24`, and all must be unique." (2026-11-04)
const FLUX_3_FPS: u32 = 24;

/// Fal.ai video generation provider.
///
/// Routes to model-specific Fal endpoints for LTX Video, LTX-2.3, LTX-2.5,
/// FLUX 3 and FLUX 3.1.
///
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — Verbatim: "The request
///   moves through three states before completion" (`IN_QUEUE`, `IN_PROGRESS`, `COMPLETED`); an
///   `error` is "present only if the request failed (only when `COMPLETED`)"
/// @see <https://fal.ai/explore> — the model index (fal.ai/models 308-redirects here;
///   2026-11-09): per-model API pages documenting each endpoint's input schema
pub struct FalVideoProvider {
    config: Option<ProviderInstanceConfig>,
    key_pool: Option<ApiKeyPool>,
    client: Client,
    /// How every request to the vendor's API is authenticated.
    auth: crate::providers::auth::AuthSpec,
}

/// What a given fal endpoint's input schema actually accepts.
///
/// fal endpoints are per-model, and their schemas differ sharply — sending a
/// field the schema does not define is not harmless. LTX Video's base endpoint
/// takes no `duration` or `aspect_ratio`; LTX-2.3 and FLUX 3 take both, only
/// the LTX-2 models take `fps`, and FLUX 3's drafts take no `resolution`. FLUX
/// 3 also has first-last and keyframe endpoints, each with its own image
/// fields, FLUX 3.1 a reference endpoint, and FLUX 3 extend-video a clip to
/// continue.
///
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id={id}>
///   — each endpoint publishes its own OpenAPI document.
struct EndpointSpec {
    /// Endpoint used when no reference image is supplied: for a model that
    /// continues a clip (`source`), its one endpoint.
    text_to_video: &'static str,
    /// Endpoint used when a reference image is supplied, if the model has a
    /// distinct image-to-video variant.
    image_to_video: &'static str,
    /// The endpoint a first and a last frame go to, as `start_image_url` and
    /// `end_image_url`. `None` when the model has none.
    first_last_to_video: Option<&'static str>,
    /// Whether `image_to_video` takes a last frame, as `end_image_url`.
    end_image_on_image_to_video: bool,
    /// The endpoint keyframes go to, as `keyframes` `[{frame_index,
    /// image_url}]` counted at `keyframe_fps`. `None` when the model has none.
    keyframes_to_video: Option<&'static str>,
    /// The endpoint reference images go to, as one `image_urls` list. `None`
    /// when the model has none.
    reference_to_video: Option<&'static str>,
    /// The source clip an `extend` model continues, sent as `video_url`.
    source: Option<SourceClip>,
    keyframe_fps: u32,
    /// The resolutions fal prices on the first-last and keyframe endpoints,
    /// when fewer than on text and image. Empty when they are the same.
    framed_resolutions: &'static [&'static str],
    supports_prompt: bool,
    supports_duration: bool,
    supports_aspect_ratio: bool,
    /// The discrete `duration` values (seconds) the endpoint accepts, sent as
    /// an integer; any other value is rejected before submitting. Empty =
    /// forward `duration_seconds` unchanged (when `supports_duration`).
    duration_values: &'static [u32],
    /// Whether the endpoint takes `resolution` (forwarded as given).
    supports_resolution: bool,
    /// The `fps` values the endpoint accepts; any other value is rejected
    /// before submitting. Empty = the endpoint takes no `fps`.
    fps_values: &'static [u32],
    /// What a longer clip is limited to. `None` when length sets no limit.
    long_clips: Option<LongClips>,
}

/// A clip an endpoint continues: an MP4 of at most this many bytes. How long
/// it may be, where fal says, is the row's `max_duration_s`, checked before
/// anything is reserved.
struct SourceClip {
    max_bytes: u64,
}

/// The only resolutions and frame rates an endpoint makes a clip of more than
/// `over` seconds at.
struct LongClips {
    over: u32,
    resolutions: &'static [&'static str],
    fps: &'static [u32],
}

/// What the arms below leave out: no last frame, keyframes, references or
/// source clip, and no field but the prompt.
const PLAIN: EndpointSpec = EndpointSpec {
    text_to_video: "",
    image_to_video: "",
    first_last_to_video: None,
    end_image_on_image_to_video: false,
    keyframes_to_video: None,
    reference_to_video: None,
    source: None,
    keyframe_fps: 0,
    framed_resolutions: &[],
    supports_prompt: true,
    supports_duration: false,
    supports_aspect_ratio: false,
    duration_values: &[],
    supports_resolution: false,
    fps_values: &[],
    long_clips: None,
};

/// FLUX 3's and 3.1's shared fields: a length of 5 to 20 s, a resolution and
/// an aspect ratio.
const FLUX_3: EndpointSpec =
    EndpointSpec { supports_duration: true, supports_aspect_ratio: true, duration_values: FLUX_3_SECONDS, supports_resolution: true, ..PLAIN };

/// LTX-2.5's shared fields. The last frame goes to image-to-video as
/// `end_image_url`.
const LTX_2_5: EndpointSpec =
    EndpointSpec { end_image_on_image_to_video: true, supports_duration: true, supports_aspect_ratio: true, supports_resolution: true, ..PLAIN };

/// The endpoint shape a request's images choose ([`FalVideoProvider::route`]).
enum Shape {
    /// No image: text to video.
    Text,
    /// A start frame, and a last frame where image-to-video takes one.
    Image,
    /// A first and a last frame, on the first-last endpoint.
    FirstLast,
    /// Keyframes: each one's frame on the vendor's clock, in the order the
    /// request lists them.
    Keyframes(Vec<u32>),
    /// Reference images, on the reference endpoint.
    References,
}

/// The frames a request sends, as the fields of the endpoint it goes to.
enum Frames {
    None,
    /// `image_url`, plus `end_image_url` where image-to-video takes a last frame.
    Image { first: Option<String>, last: Option<String> },
    /// `start_image_url` and `end_image_url`.
    FirstLast { first: Option<String>, last: Option<String> },
    /// `keyframes`: `(frame_index, image_url)`, in frame order.
    Keyframes(Vec<(u32, String)>),
    /// `image_urls`: the references, in the order the request lists them (the
    /// prompt names them "image 1", "image 2").
    References(Vec<String>),
}

impl Frames {
    fn write(self, body: &mut Value) {
        fn set(body: &mut Value, field: &str, url: Option<String>) {
            if let Some(url) = url {
                body[field] = Value::String(url);
            }
        }
        match self {
            Frames::None => {}
            Frames::Image { first, last } => {
                set(body, "image_url", first);
                set(body, "end_image_url", last);
            }
            Frames::FirstLast { first, last } => {
                set(body, "start_image_url", first);
                set(body, "end_image_url", last);
            }
            Frames::Keyframes(pinned) => {
                body["keyframes"] = Value::Array(
                    pinned.into_iter().map(|(frame_index, image_url)| json!({ "frame_index": frame_index, "image_url": image_url })).collect(),
                );
            }
            Frames::References(urls) => body["image_urls"] = json!(urls),
        }
    }
}

impl FalVideoProvider {
    /// The client for the vendor's API, carrying the operator's `extra_headers`
    /// (result downloads use their own client and never carry them).
    fn api_client(extra_headers: &std::collections::HashMap<String, String>) -> Client {
        crate::providers::api_client(std::time::Duration::from_secs(600), extra_headers)
    }

    pub fn new() -> Self {
        Self {
            config: None,
            key_pool: None,
            client: Self::api_client(&Default::default()),
            auth: crate::providers::model3d::fal::fal_auth(),
        }
    }

    fn api_key(&self) -> Result<String, ProviderError> {
        if let Some(pool) = &self.key_pool {
            return Ok(pool.next().to_string());
        }
        self.config
            .as_ref()
            .map(|c| c.api_key.clone())
            .ok_or_else(|| ProviderError::NotConfigured("fal".into()))
    }

    /// The base URL (defaults to https://queue.fal.run, overridable for tests).
    fn api_base(&self) -> &str {
        self.config
            .as_ref()
            .and_then(|c| c.api_base.as_deref())
            .unwrap_or("https://queue.fal.run")
            .trim_end_matches('/')
    }


    /// A submitted job's status, result and cancel URLs: the ones fal answered
    /// with when they are on the configured base — the key travels with each
    /// call — else rebuilt from that base with the endpoint's app id, since a
    /// URL with the endpoint path answers 405.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — Verbatim: "A URL that
    ///   contains the endpoint path, for example `fal-ai/flux/schnell/requests/...`, returns `405`."
    fn queue_urls(&self, job: &Value) -> (String, String, String) {
        let base = self.api_base();
        let rebuilt = format!(
            "{base}/{}/requests/{}",
            queue_app(job["endpoint"].as_str().unwrap_or("")),
            job["request_id"].as_str().unwrap_or("")
        );
        let trusted = |k: &str| same_origin_url(base, job[k].as_str());
        let response = trusted("response_url").unwrap_or_else(|| rebuilt.clone());
        let status = trusted("status_url").unwrap_or_else(|| format!("{rebuilt}/status"));
        let cancel = format!("{response}/cancel");
        (status, response, cancel)
    }

    /// Resolve internal model ID to its fal endpoints and field support.
    /// `None` for an id with no arm: refused, not sent to LTX Video (L13).
    fn resolve_spec(model: &str) -> Option<EndpointSpec> {
        Some(match model {
            // LTX-2.3 (Pro). Text-to-video, or image-to-video (which requires
            // `image_url`) when a start frame is supplied. Both take prompt,
            // duration (integer enum 6 | 8 | 10), resolution (1080p | 1440p |
            // 2160p), aspect_ratio (16:9 | 9:16; i2v also `auto`), fps (24 |
            // 25 | 48 | 50) and generate_audio — no seed. Output: `video.url`.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/text-to-video>
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3/image-to-video>
            "fal/ltx-2.3" => EndpointSpec {
                text_to_video: "fal-ai/ltx-2.3/text-to-video",
                image_to_video: "fal-ai/ltx-2.3/image-to-video",
                supports_duration: true,
                supports_aspect_ratio: true,
                duration_values: &[6, 8, 10],
                supports_resolution: true,
                fps_values: &[24, 25, 48, 50],
                ..PLAIN
            },
            // LTX-2.5, in two tiers. Both take prompt, duration, resolution,
            // aspect_ratio, fps, generate_audio and camera_motion, and
            // image-to-video also `end_image_url`; no seed. Fast's lengths:
            // "At 720p and 1080p, 24 or 25 FPS supports up to 20 seconds,
            // while 48 or 50 FPS supports up to 10 seconds. At 1440p and 2160p,
            // all frame rates support up to 10 seconds."
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/text-to-video/pro> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/image-to-video/pro> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/text-to-video/fast> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=lightricks/ltx-2.5/image-to-video/fast> (2026-12-23)
            "fal/ltx-2.5-pro" => EndpointSpec {
                text_to_video: "lightricks/ltx-2.5/text-to-video/pro",
                image_to_video: "lightricks/ltx-2.5/image-to-video/pro",
                duration_values: &[6, 8, 10],
                fps_values: &[24, 25, 50],
                ..LTX_2_5
            },
            "fal/ltx-2.5-fast" => EndpointSpec {
                text_to_video: "lightricks/ltx-2.5/text-to-video/fast",
                image_to_video: "lightricks/ltx-2.5/image-to-video/fast",
                duration_values: &[6, 8, 10, 12, 14, 16, 18, 20],
                fps_values: &[24, 25, 48, 50],
                long_clips: Some(LongClips { over: 10, resolutions: &["720p", "1080p"], fps: &[24, 25] }),
                ..LTX_2_5
            },
            // LTX Video — the base endpoint is text-to-video only and has no
            // `image_url`; image-to-video is a separate endpoint.
            "fal/video" => EndpointSpec {
                text_to_video: "fal-ai/ltx-video",
                image_to_video: "fal-ai/ltx-video/image-to-video",
                ..PLAIN
            },
            // FLUX 3 video (Black Forest Labs). Text, a first frame, first and
            // last frames, and keyframes each have their own endpoint, and
            // every one takes prompt, duration (5-20), resolution,
            // aspect_ratio and generate_audio, with no seed. fal prices the
            // first-last and keyframe endpoints at "$0.17 per second … at
            // 720p, and $0.29 per second at 1080p" only.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-video> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/first-last-frame-to-video> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/keyframes-to-video> (2026-11-04)
            // @see <https://fal.ai/models/blackforestlabs/flux-3/first-last-frame-to-video/llms.txt> (2026-11-04)
            "fal/flux-3-video" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3/text-to-video",
                image_to_video: "blackforestlabs/flux-3/image-to-video",
                first_last_to_video: Some("blackforestlabs/flux-3/first-last-frame-to-video"),
                keyframes_to_video: Some("blackforestlabs/flux-3/keyframes-to-video"),
                keyframe_fps: FLUX_3_FPS,
                framed_resolutions: &["720p", "1080p"],
                ..FLUX_3
            },
            // FLUX 3 drafts: the same four endpoints' /draft twins, "draft
            // video (720p)", with no `resolution` field.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-video/draft> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/keyframes-to-video/draft> (2026-11-04)
            "fal/flux-3-video-draft" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3/text-to-video/draft",
                image_to_video: "blackforestlabs/flux-3/image-to-video/draft",
                first_last_to_video: Some("blackforestlabs/flux-3/first-last-frame-to-video/draft"),
                keyframes_to_video: Some("blackforestlabs/flux-3/keyframes-to-video/draft"),
                keyframe_fps: FLUX_3_FPS,
                supports_resolution: false,
                ..FLUX_3
            },
            // FLUX 3 Max has no first-last endpoint: image-to-video takes the
            // last frame as `end_image_url` ("string | null"). It is 720p |
            // 1080p | 2K | 4K, each priced on every endpoint, and takes a
            // `seed`.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3-max/image-to-video> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3-max/keyframes-to-video> (2026-12-23)
            "fal/flux-3-max-video" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3-max/text-to-video",
                image_to_video: "blackforestlabs/flux-3-max/image-to-video",
                end_image_on_image_to_video: true,
                keyframes_to_video: Some("blackforestlabs/flux-3-max/keyframes-to-video"),
                keyframe_fps: FLUX_3_FPS,
                ..FLUX_3
            },
            // FLUX 3.1 and its fast mode: text, an opening frame, or up to 8
            // reference images, each with its own endpoint and the same fields.
            // The reference endpoint also takes `video_urls` and `audio_urls`,
            // which litegen has no input for.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/text-to-video> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/image-to-video> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/reference-to-video> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/fast/reference-to-video> (2026-12-23)
            // @see <https://fal.ai/models/blackforestlabs/flux-3.1/reference-to-video/llms.txt> (2026-12-23)
            "fal/flux-3.1-video" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3.1/text-to-video",
                image_to_video: "blackforestlabs/flux-3.1/image-to-video",
                reference_to_video: Some("blackforestlabs/flux-3.1/reference-to-video"),
                ..FLUX_3
            },
            "fal/flux-3.1-video-fast" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3.1/fast/text-to-video",
                image_to_video: "blackforestlabs/flux-3.1/fast/image-to-video",
                reference_to_video: Some("blackforestlabs/flux-3.1/fast/reference-to-video"),
                ..FLUX_3
            },
            // FLUX 3 extend-video, litegen's `extend` task: "Extend a video,
            // continuing from the source clip's final frames". The source is
            // "MP4, under 50 MB and under 15 seconds"; the draft's, "at most 50
            // MiB". The draft takes no `resolution`.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video/draft> (2026-12-23)
            // @see <https://fal.ai/models/blackforestlabs/flux-3/extend-video/llms.txt> (2026-12-23)
            "fal/flux-3-extend-video" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3/extend-video",
                source: Some(SourceClip { max_bytes: 50_000_000 - 1 }),
                ..FLUX_3
            },
            "fal/flux-3-extend-video-draft" => EndpointSpec {
                text_to_video: "blackforestlabs/flux-3/extend-video/draft",
                source: Some(SourceClip { max_bytes: 50 * 1024 * 1024 }),
                supports_resolution: false,
                ..FLUX_3
            },
            _ => return None,
        })
    }

    /// A reference as a URL fal can fetch: its URL, or its bytes as a data URI.
    fn image_url(r: &MaterializedRef) -> Option<String> {
        match &r.form {
            MaterializedRefForm::Url(u) => Some(u.clone()),
            MaterializedRefForm::Base64(b64) => Some(format!("data:image/png;base64,{b64}")),
            _ => None,
        }
    }

    /// The clip an `extend` model continues, as a `data:` URI: fal takes one
    /// as a file input, and a clip litegen stores isn't reachable from fal in
    /// every deployment. A source the endpoint doesn't take is refused here,
    /// before any call: only its bytes say what it is.
    /// @see <https://fal.ai/docs/documentation/model-apis/fal-cdn> (2026-12-23) — Verbatim: "Models
    ///   also accept base64-encoded data URIs"
    fn source_uri(model: &str, takes: &SourceClip, extras: &VideoExtras) -> Result<String, ProviderError> {
        use base64::Engine;
        let refuse = |why: String| ProviderError::InvalidRequest(format!("{model}: {why}"));
        let source = extras.source.as_ref().ok_or_else(|| refuse("needs a source_video to continue".into()))?;
        if !source.content_type.starts_with("video/mp4") {
            return Err(refuse(format!("takes an MP4 source, not {}", source.content_type)));
        }
        if source.bytes.len() as u64 > takes.max_bytes {
            return Err(refuse(format!("takes a source of at most 50 MB; this one is {} MB", source.bytes.len() / 1_000_000)));
        }
        Ok(format!("data:video/mp4;base64,{}", base64::engine::general_purpose::STANDARD.encode(&source.bytes)))
    }

    /// The endpoint a request goes to, chosen by its images' roles:
    /// keyframes, references, a first and a last frame, one image, or none. What the
    /// model's endpoints can't take, or fal doesn't price, is refused here.
    /// One copy: the `preflight` the quote runs and the submit both ask it,
    /// so a request is refused at both or at neither, in the same words.
    /// `keyframe_times` are the keyframes' `time_s`, in the order the request
    /// lists them.
    fn route(model: &str, spec: &EndpointSpec, extras: &VideoExtras, roles: &[&str], keyframe_times: &[Option<f64>]) -> Result<(&'static str, Shape), ProviderError> {
        let refuse = |why: String| ProviderError::InvalidRequest(format!("{model}: {why}"));
        let keyframes = roles.contains(&"keyframe");
        let references = roles.contains(&"reference");
        let last = roles.contains(&"last_frame");
        // The start frame is any other image: `first_frame`, or `init` on the
        // rows that took one before first_frame existed.
        let first = roles.iter().any(|r| Self::starts_the_clip(r));
        // fal prices FLUX 3's first-last and keyframe endpoints at fewer
        // resolutions than text and image.
        let priced = |endpoint: &'static str| match extras.resolution.as_deref() {
            Some(r) if !spec.framed_resolutions.is_empty() && !spec.framed_resolutions.contains(&r) => Err(refuse(format!(
                "fal prices first-last and keyframe videos at {} only, not {r}",
                spec.framed_resolutions.join(" and ")
            ))),
            _ => Ok(endpoint),
        };
        let routed = if keyframes {
            let endpoint = spec.keyframes_to_video.ok_or_else(|| refuse("takes no keyframes".into()))?;
            if first || last {
                return Err(refuse("keyframes don't mix with a first or last frame: send those as keyframes at 0 s and at the end".into()));
            }
            let mut at = Vec::with_capacity(keyframe_times.len());
            for t in keyframe_times {
                let t = t.ok_or_else(|| refuse("every keyframe needs time_s".into()))?;
                // The nearest frame on the vendor's clock; the validator keeps
                // each time within the clip.
                at.push((t.max(0.0) * f64::from(spec.keyframe_fps)).round() as u32);
            }
            let mut sorted = at.clone();
            sorted.sort_unstable();
            if let Some(w) = sorted.windows(2).find(|w| w[0] == w[1]) {
                return Err(refuse(format!("two keyframes fall on frame {} at {} fps", w[0], spec.keyframe_fps)));
            }
            (priced(endpoint)?, Shape::Keyframes(at))
        } else if references {
            let endpoint = spec.reference_to_video.ok_or_else(|| refuse("takes no reference images".into()))?;
            if first || last {
                return Err(refuse("reference images don't mix with a first or last frame".into()));
            }
            (endpoint, Shape::References)
        } else if last {
            if !first {
                return Err(refuse("a last frame needs a first frame".into()));
            }
            if spec.end_image_on_image_to_video {
                (spec.image_to_video, Shape::Image)
            } else {
                let endpoint = spec.first_last_to_video.ok_or_else(|| refuse("takes no last frame".into()))?;
                (priced(endpoint)?, Shape::FirstLast)
            }
        } else if first {
            (spec.image_to_video, Shape::Image)
        } else {
            (spec.text_to_video, Shape::Text)
        };
        // The discrete values an endpoint takes (each row's `values`, or its
        // whole seconds, say them as well).
        if spec.supports_duration && extras.duration_seconds > 0.0 && !spec.duration_values.is_empty() {
            Self::one_of(model, "duration", extras.duration_seconds, spec.duration_values)?;
        }
        if let Some(fps) = extras.fps.filter(|_| !spec.fps_values.is_empty()) {
            Self::one_of(model, "fps", f64::from(fps), spec.fps_values)?;
        }
        // An unasked resolution or fps is the row's default, which long clips take.
        if let Some(long) = spec.long_clips.as_ref().filter(|long| extras.duration_seconds > f64::from(long.over)) {
            let resolution = extras.resolution.as_deref().is_none_or(|r| long.resolutions.contains(&r));
            if !resolution || !extras.fps.is_none_or(|fps| long.fps.contains(&fps)) {
                let fps: Vec<String> = long.fps.iter().map(u32::to_string).collect();
                return Err(refuse(format!("makes clips over {} s only at {} and {} fps", long.over, long.resolutions.join(" or "), fps.join(" or "))));
            }
        }
        Ok(routed)
    }

    /// Whether an image of this role opens the clip: `first_frame`, or `init`.
    fn starts_the_clip(role: &str) -> bool {
        !matches!(role, "keyframe" | "last_frame" | "reference")
    }

    /// The materialized images as the fields of the endpoint [`Self::route`]
    /// chose; it refuses nothing (`route` did).
    fn frames(shape: Shape, materialized: &MaterializedRequest) -> Frames {
        let url = |pick: fn(&str) -> bool| materialized.refs.iter().filter(|r| pick(&r.role)).find_map(Self::image_url);
        let first = || url(Self::starts_the_clip);
        let last = || url(|role| role == "last_frame");
        match shape {
            Shape::Text => Frames::None,
            Shape::Image => Frames::Image { first: first(), last: last() },
            Shape::FirstLast => Frames::FirstLast { first: first(), last: last() },
            Shape::References => Frames::References(materialized.refs.iter().filter(|r| r.role == "reference").filter_map(Self::image_url).collect()),
            Shape::Keyframes(at) => {
                let mut pinned: Vec<(u32, String)> = materialized
                    .refs
                    .iter()
                    .filter(|r| r.role == "keyframe")
                    .zip(at)
                    .filter_map(|(r, frame)| Some((frame, Self::image_url(r)?)))
                    .collect();
                pinned.sort_by_key(|(frame, _)| *frame);
                Frames::Keyframes(pinned)
            }
        }
    }

    /// `value` as one of an endpoint's discrete integer values, or an
    /// InvalidRequest naming the accepted set (the row's `values` refuse the
    /// rest first; this keeps the adapter right for a row that says less).
    fn one_of(model: &str, param: &str, value: f64, allowed: &[u32]) -> Result<u32, ProviderError> {
        allowed
            .iter()
            .copied()
            .find(|&v| f64::from(v) == value)
            .ok_or_else(|| {
                ProviderError::InvalidRequest(format!(
                    "{model} takes {param} one of {allowed:?}; got {value}"
                ))
            })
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
            .is_some_and(|c| !c.api_key.is_empty() || self.key_pool.is_some())
    }

    /// What fal would refuse, or doesn't price, on the endpoint the images
    /// choose: [`FalVideoProvider::route`], which the submit asks too. An id
    /// with no arm is the submit's `ModelNotSupported`, not this.
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &VideoExtras, roles: &[&str]) -> Result<(), ProviderError> {
        let Some(spec) = Self::resolve_spec(&model.id) else { return Ok(()) };
        let times: Vec<Option<f64>> =
            base.reference_images.iter().filter(|r| r.role.as_deref() == Some("keyframe")).map(|r| r.time_s).collect();
        Self::route(&model.id, &spec, extras, roles, &times).map(drop)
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
        let api_key = self.api_key()?;
        let spec = Self::resolve_spec(&model.id)
            .ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "fal".into() })?;

        // The endpoint the images' roles choose, refused as the quote refused
        // it, and the images as its fields.
        let roles: Vec<&str> = materialized.refs.iter().map(|r| r.role.as_str()).collect();
        let times: Vec<Option<f64>> = materialized.refs.iter().filter(|r| r.role == "keyframe").map(|r| r.time_s).collect();
        let (endpoint, shape) = Self::route(&model.id, &spec, extras, &roles, &times)?;
        let frames = Self::frames(shape, materialized);
        let source = spec.source.as_ref().map(|takes| Self::source_uri(&model.id, takes, extras)).transpose()?;
        // fal names the model by its endpoint: a mapping replaces the path.
        let endpoint = crate::providers::wire_model(self.config.as_ref(), &model.id, endpoint);
        let url = format!("{}/{}", self.api_base(), endpoint);

        let mut body = json!({});
        if spec.supports_prompt {
            body["prompt"] = Value::String(base.prompt.clone());
        }

        if spec.supports_duration && extras.duration_seconds > 0.0 {
            // An integer where the endpoint takes a list (`route` held it to one).
            body["duration"] = if spec.duration_values.is_empty() {
                json!(extras.duration_seconds)
            } else {
                json!(extras.duration_seconds as u32)
            };
        }

        if spec.supports_resolution {
            // The row's default when none is asked (E10): the clip is made at
            // the resolution it was quoted and charged at, not at fal's own.
            if let Some(r) = extras.resolution.as_deref().or(model.string_default("resolution")) {
                body["resolution"] = Value::String(r.to_string());
            }
        }

        if let Some(fps) = extras.fps.filter(|_| !spec.fps_values.is_empty()) {
            body["fps"] = json!(fps);
        }

        if spec.supports_aspect_ratio {
            if let Some(ar) = extras.aspect_ratio.as_deref() {
                body["aspect_ratio"] = Value::String(ar.to_string());
            }
        }

        if let Some(seed) = base.seed {
            body["seed"] = json!(seed);
        }

        frames.write(&mut body);
        if let Some(uri) = source {
            body["video_url"] = Value::String(uri);
        }

        // `extra` adds the endpoint's own knobs; it cannot replace a field
        // litegen sets (rule 11), which lax mode would otherwise let it.
        if let Some(body_obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                body_obj.insert(k.clone(), v.clone());
            }
        }
        // PixelGenie L10: audio on or off, where the endpoint takes it.
        if let Some(audio) = extras.audio {
            body["generate_audio"] = Value::Bool(audio);
        }

        let resp = crate::providers::inject_trace_headers(
            self.client
                .post(&url)
                .authorized(&self.auth, &api_key)?
                .header("Content-Type", "application/json")
                .json(&body),
        )
        .send()
        .await
        .map_err(|e| ProviderError::RequestFailed {
            message: format!("Fal video request failed: {e}"),
            status_code: None,
            provider_error: None,
            // Only a connection that never opened was surely not received.
            retryable: e.is_connect(),
        })?;

        let retry = needs_retry(resp.headers());
        let reply = QueueReply::read(resp).await.map_err(|e| ProviderError::RequestFailed {
            message: format!("Fal video response could not be read: {e}"),
            status_code: None,
            provider_error: None,
            retryable: false,
        })?;
        if !reply.status.is_success() {
            let message = format!("Fal video API error: {}", reply.describe());
            if let Some(e) = reply.rate_limited(&message) {
                return Err(e);
            }
            return Err(ProviderError::RequestFailed {
                message,
                status_code: Some(reply.status.as_u16()),
                retryable: retry.unwrap_or_else(|| transient(reply.status)),
                provider_error: reply.json,
            });
        }
        let resp_json = reply.json.unwrap_or(Value::Null);

        let request_id = resp_json["request_id"]
            .as_str()
            .ok_or_else(|| ProviderError::RequestFailed {
                message: "Fal video response missing request_id".to_string(),
                status_code: None,
                provider_error: Some(resp_json.clone()),
                retryable: false,
            })?
            .to_string();

        // Store request_id, endpoint, and optional status/response URLs for polling
        let job_data = json!({
            "request_id": request_id,
            "endpoint": endpoint,
            "status_url": resp_json["status_url"].as_str().unwrap_or(""),
            "response_url": resp_json["response_url"].as_str().unwrap_or(""),
        });

        Ok(VideoGenerationHandle {
            provider_job_id: job_data.to_string(),
            provider: "fal".to_string(),
            model: model.id.clone(),
        })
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
    async fn poll_status(
        &self,
        handle: &VideoGenerationHandle,
    ) -> Result<VideoGenerationPollResult, ProviderError> {
        let api_key = self.api_key()?;
        let job_data: Value = serde_json::from_str(&handle.provider_job_id).unwrap_or_default();
        let (status_url, response_url, _) = self.queue_urls(&job_data);
        let failed = |error: String| VideoGenerationPollResult {
            status: GenerationStatus::Failed,
            progress: 0,
            video_url: None,
            video_data: None,
            content_type: None,
            error: Some(error),
            metadata: HashMap::new(),
        };

        let resp = crate::providers::inject_trace_headers(
            self.client
                .get(&status_url)
                .authorized(&self.auth, &api_key)?,
        )
        .send()
        .await
        .map_err(|e| ProviderError::RequestFailed {
            message: e.to_string(),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        let data = super::read_poll_json(resp, "fal").await?;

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
            return Ok(failed(match data["error_type"].as_str() {
                Some(kind) => format!("{err} ({kind})"),
                None => err.to_string(),
            }));
        }

        let result_resp = crate::providers::inject_trace_headers(
            self.client
                .get(&response_url)
                .authorized(&self.auth, &api_key)?,
        )
        .send()
        .await
        .map_err(|e| ProviderError::RequestFailed {
            message: e.to_string(),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        let reply = QueueReply::read(result_resp).await.map_err(|e| ProviderError::RequestFailed {
            message: format!("fal video result could not be read: {e}"),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        if !reply.status.is_success() {
            let message = format!("fal video result answered HTTP {}: {}", reply.status.as_u16(), reply.describe());
            if reply.is_verdict() {
                return Ok(failed(message));
            }
            return Err(ProviderError::RequestFailed {
                message,
                status_code: Some(reply.status.as_u16()),
                provider_error: reply.json,
                retryable: true,
            });
        }
        let result = reply.json.unwrap_or(Value::Null);

        // Video URL is in various locations depending on the model
        let video_url = result["video"]["url"]
            .as_str()
            .or_else(|| result["video_url"].as_str())
            .or_else(|| result["videos"].as_array().and_then(|a| a.first()).and_then(|v| v["url"].as_str()))
            .or_else(|| result["output"]["url"].as_str())
            .map(String::from);
        let Some(video_url) = video_url else {
            let message = match result.get("detail") {
                Some(_) => fal_error_message(&result),
                None => format!("fal reported COMPLETED but the result has no video URL: {result}"),
            };
            return Ok(failed(message));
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

    /// Cancel a request (`PUT .../requests/{id}/cancel`, under the
    /// `response_url` the submit returned): a queued request is removed and
    /// never runs; a running one is signalled and may still finish.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (Cancel a Request:
    /// 200 `OK`, 202 `CANCELLATION_REQUESTED`, 400 `ALREADY_COMPLETED`, 404 `NOT_FOUND`)
    async fn cancel(&self, handle: &VideoGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        let api_key = self.api_key()?;
        let job: Value = serde_json::from_str(&handle.provider_job_id).unwrap_or_default();
        let (_, _, url) = self.queue_urls(&job);
        let resp = crate::providers::inject_trace_headers(
            self.client.put(&url).authorized(&self.auth, &api_key)?,
        )
        .send()
        .await
        .map_err(|e| ProviderError::RequestFailed {
            message: format!("fal video cancel failed: {e}"),
            status_code: None,
            provider_error: None,
            retryable: true,
        })?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        match (status.as_u16(), body["status"].as_str()) {
            (200..=299, _) => Ok(CancelOutcome::Requested),
            (400, Some("ALREADY_COMPLETED")) => Ok(CancelOutcome::AlreadyFinished),
            (404, _) => Ok(CancelOutcome::NotFound),
            _ => Err(ProviderError::RequestFailed {
                message: format!("fal video cancel answered {status}"),
                status_code: Some(status.as_u16()),
                provider_error: Some(body),
                retryable: status.is_server_error(),
            }),
        }
    }

    /// Check the key against fal's Platform API (`platform_key_check`).
    async fn health_check(&self) -> HealthCheckResult {
        if !self.is_configured() {
            return HealthCheckResult {
                healthy: false,
                message: "Fal Video provider not configured".into(),
                latency_ms: None,
            };
        }
        let Ok(api_key) = self.api_key() else {
            return HealthCheckResult { healthy: false, message: "No API key".into(), latency_ms: None };
        };
        platform_key_check(&self.client, crate::providers::model3d::fal::platform_base_for(self.config.as_ref()).as_deref(), self.api_base(), &api_key).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{MockServer, Mock, ResponseTemplate};
    use wiremock::matchers::{method, path};

    /// L13: every catalog row has its own arm, and an id with none is refused
    /// rather than billed as another model.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.pop();
        dir.push("models");
        let catalog = crate::capabilities::CapabilityRegistry::from_dir(&dir).unwrap();
        for m in catalog.for_provider("fal").filter(|m| m.media_type == crate::capabilities::MediaType::Video) {
            assert!(FalVideoProvider::resolve_spec(&m.id).map(|s| s.text_to_video).is_some(), "{} has no arm", m.id);
        }
        assert!(FalVideoProvider::resolve_spec("fal/not-a-model").map(|s| s.text_to_video).is_none());
    }

    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        let r = crate::capabilities::CapabilityRegistry::from_dir(&p).expect("load");
        r.get(id).expect("model").clone()
    }

    fn empty_materialized() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: vec![],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        }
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
            camera: None, audio: None, r#loop: None,
            source: None, direction: None, time_range: None, replace: None,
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
                form: crate::proxy::materializer::MaterializedRefForm::Url(
                    "https://example.com/frame.png".to_string(),
                ),
                time_s: None,
            }],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
        };

        provider
            .generate(&schema, &base, &make_extras(), &materialized)
            .await
            .expect("generate");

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

        provider
            .generate(&schema, &base, &extras, &empty_materialized())
            .await
            .expect("generate");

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
            camera: None, audio: None, r#loop: None,
            source: None, direction: None, time_range: None, replace: None,
        }
    }

    fn start_frame() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".to_string(),
                form: crate::proxy::materializer::MaterializedRefForm::Url(
                    "https://example.com/frame.png".to_string(),
                ),
                time_s: None,
            }],
            cleanup: crate::proxy::materializer::Cleanup::empty(),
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
        provider
            .generate(&ref_schema(LTX23), &make_base("the waves rise", LTX23), &ltx23_extras(), &start_frame())
            .await
            .expect("generate");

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
        let handle = provider
            .generate(&ref_schema(LTX23), &make_base("x", LTX23), &ltx23_extras(), &empty_materialized())
            .await
            .expect("generate");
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
        let failed = ltx23_poll(
            json!({ "status": "COMPLETED", "error": "Image could not be downloaded", "error_type": "image_load_error" }),
            None,
        )
        .await;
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
            (ResponseTemplate::new(200).set_body_json(serde_json::json!({ "status": "OK" })), CancelOutcome::Requested),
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
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED", "error": "prompt flagged", "error_type": "content_policy_violation" })))
            .mount(&server)
            .await;
        let job = json!({ "request_id": "r1", "endpoint": "fal-ai/ltx-video", "status_url": "", "response_url": "" });
        let poll = make_provider(&server.uri()).poll_status(&job_handle("fal/video", job)).await.unwrap();
        assert_eq!((poll.status, poll.error.as_deref()), (GenerationStatus::Failed, Some("prompt flagged (content_policy_violation)")));

        for (answer, verdict) in [
            (ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "loc": ["body", "prompt"], "msg": "field required", "type": "missing" }] })), Some("body.prompt: field required")),
            (ResponseTemplate::new(500).set_body_json(json!({ "detail": "the model crashed", "error_type": "internal_error" })), Some("the model crashed (internal_error)")),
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
                Some(says) => {
                    let poll = got.unwrap();
                    assert_eq!(poll.status, GenerationStatus::Failed, "{says}");
                    assert!(poll.error.as_deref().unwrap_or("").contains(says), "{says}: {:?}", poll.error);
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
        extras.extra = Some(json!({ "prompt": "something else", "duration": 10, "image_url": "https://elsewhere.example/a.png", "enable_prompt_expansion": false }));
        make_provider(&server.uri()).generate(&ref_schema("fal/ltx-2.3"), &make_base("a fox", "fal/ltx-2.3"), &extras, &empty_materialized()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["prompt"].as_str(), body["duration"].as_u64()), (Some("a fox"), Some(6)), "{body}");
        assert!(body.get("image_url").is_none(), "{body}");
        assert_eq!(body["enable_prompt_expansion"], false, "a knob litegen does not own still passes: {body}");
    }

    /// F07: the key is checked against fal's Platform API.
    #[tokio::test]
    async fn health_check_validates_the_key_against_the_platform_api() {
        use wiremock::matchers::query_param;
        for (status, healthy) in [(200, true), (401, false)] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/models/pricing"))
                .and(query_param("endpoint_id", "fal-ai/trellis"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({})))
                .expect(1)
                .mount(&server)
                .await;
            let mut p = FalVideoProvider::new();
            p.configure(ProviderInstanceConfig { api_key: "test-key".into(), options: Some(json!({ "platform_api_base": server.uri() })), ..Default::default() });
            assert_eq!(p.health_check().await.healthy, healthy, "{status}");
        }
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
        crate::proxy::materializer::MaterializedRequest { refs, cleanup: crate::proxy::materializer::Cleanup::empty() }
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
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &with_refs(vec![frame("last_frame", "https://cdn.example/z.png", None), first()])).await.expect("first-last");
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
        assert_eq!((flf["start_image_url"].as_str(), flf["end_image_url"].as_str()), (Some("https://cdn.example/a.png"), Some("https://cdn.example/z.png")), "{flf}");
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
            ("keyframes with a first frame", make_extras(), with_refs(vec![frame("first_frame", "https://cdn.example/a.png", None), frame("keyframe", "https://cdn.example/k.png", Some(2.0))])),
            ("two keyframes on one frame", make_extras(), with_refs(vec![frame("keyframe", "https://cdn.example/k1.png", Some(1.0)), frame("keyframe", "https://cdn.example/k2.png", Some(1.01))])),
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
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &with_refs(vec![frame("keyframe", "https://cdn.example/k.png", Some(0.0))])).await.expect("keyframes");
        p.generate(&schema, &make_base("a canyon", id), &make_extras(), &empty_materialized()).await.expect("text-to-video");
        let received = server.received_requests().await.unwrap();
        let i2v = body_at(&received, "/blackforestlabs/flux-3-max/image-to-video");
        assert_eq!((i2v["image_url"].as_str(), i2v["end_image_url"].as_str()), (Some("https://cdn.example/a.png"), Some("https://cdn.example/z.png")), "{i2v}");
        assert_eq!((&i2v["seed"], &i2v["reasoning_level"], &i2v["duration"]), (&json!(42), &json!("low"), &json!(5)), "{i2v}");
        assert_eq!(body_at(&received, "/blackforestlabs/flux-3-max/keyframes-to-video")["keyframes"], json!([{ "frame_index": 0, "image_url": "https://cdn.example/k.png" }]));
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
            let handle = p.generate(&schema, &make_base("image 1 meets image 2", id), &make_extras(), &two).await.unwrap_or_else(|err| panic!("{id} references: {err:?}"));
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
        crate::providers::VideoSource { bytes: bytes.into(), content_type: content_type.into(), duration_s: 6.0, fps: Some(24.0), vendor_job_id: None }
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

    /// "MP4, under 50 MB": a source of another kind, a larger one, and none at
    /// all are refused before any call.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/extend-video> (2026-12-23)
    #[tokio::test]
    async fn flux_3_extend_video_on_fal_refuses_a_source_it_does_not_take() {
        let server = MockServer::start().await;
        let p = make_provider(&server.uri());
        for id in ["fal/flux-3-extend-video", "fal/flux-3-extend-video-draft"] {
            for (source, says) in [
                (Some(clip(b"GIF".to_vec(), "image/gif")), "takes an MP4 source"),
                (Some(clip(vec![0; 52_428_801], "video/mp4")), "MB"),
                (None, "needs a source_video"),
            ] {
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
        for (resolution, fps, ok) in [(None, None, true), (Some("720p"), Some(24), true), (Some("1440p"), None, false), (Some("2160p"), Some(24), false), (Some("1080p"), Some(48), false)] {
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

    /// F10: no arm serves an endpoint the catalog does not carry.
    #[test]
    fn only_the_carried_endpoints_have_arms() {
        for gone in ["fal/kling", "fal-kling", "fal/kling-pro", "fal/minimax", "fal/minimax-hailuo", "fal/animate-diff", "fal/svd"] {
            assert!(FalVideoProvider::resolve_spec(gone).is_none(), "{gone}");
        }
    }
}
