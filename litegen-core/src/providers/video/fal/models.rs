//! fal's video endpoints: which ones each catalog row reaches, and what each
//! calls the fields litegen fills. Data only; `super` routes a request and
//! writes its body from it.

/// FLUX 3's clip lengths: "duration … 5 … 20", in whole seconds.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/keyframes-to-video> (2026-11-04)
const FLUX_3_SECONDS: &[u32] = &[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20];

/// FLUX 3's keyframe clock.
/// @see <https://docs.bfl.ml/cookbook/video_start_from_images.md> — Verbatim: "`frame_index` is a
///   position at 24 fps, so frame 0 opens the clip" and "Every `frame_index` must fit within
///   `duration × 24`, and all must be unique." (2026-11-04)
const FLUX_3_FPS: u32 = 24;

/// One fal endpoint: its path, what its input schema calls the images, and
/// where it takes less than the catalog row does.
///
/// fal endpoints are per-model, and their schemas differ sharply: one takes
/// `duration` as `8`, another as `"8"` or `"8s"`; a first frame is `image_url`,
/// `start_image_url` or `first_frame_url`. Sending a field the schema does not
/// define is not harmless.
///
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id={path}> — each endpoint
///   publishes its own OpenAPI document. The drift check keeps their input
///   schemas (`scripts/model-drift/snapshots/fal/carried-video*.txt`), and
///   `every_request_a_fal_video_row_takes_fits_its_endpoints_schema`
///   (catalog_conformance.rs) checks what is sent against them.
#[derive(Clone, Copy)]
pub struct Endpoint {
    pub path: &'static str,
    /// Its field for the frame the clip opens on; empty when it takes none.
    pub first: &'static str,
    /// Its field for the frame the clip ends on; empty when it takes none.
    pub last: &'static str,
    /// It ends a clip on a last frame without a first one.
    pub last_alone: bool,
    pub references: References,
    /// Params the row takes and this endpoint has no field for (an extra as
    /// `extra.<key>`): a request that sends one is refused.
    pub lacks: &'static [&'static str],
    /// The shortest and longest clip it makes, when narrower than the row's.
    pub seconds: Option<(u32, u32)>,
    pub tiers: Tiers,
    /// It needs a prompt, where the row makes one optional.
    pub needs_prompt: bool,
}

/// How an endpoint takes reference images.
#[derive(Clone, Copy)]
pub enum References {
    /// It takes none.
    None,
    /// A list of URLs under this name, in the order the request lists them
    /// (the prompt names them by it: "image 1", "@Image1").
    Urls(&'static str),
    /// PixVerse's `image_references`: each an `image_url` with a `ref_name`,
    /// `image1`, `image2` and so on, for the prompt to cite as `@image1`; on C1
    /// (`typed`) also a `type`, always `subject`.
    Named { typed: bool },
}

/// The resolutions an endpoint makes.
#[derive(Clone, Copy)]
pub enum Tiers {
    /// Every one the row offers.
    All,
    /// Only these.
    Makes(&'static [&'static str]),
    /// It takes the rest too, but fal publishes a price for these only.
    Prices(&'static [&'static str]),
}

/// How a model's endpoints take the clip's length.
#[derive(Clone, Copy)]
pub enum Length {
    /// They don't: the model makes one length, or picks it.
    Fixed,
    /// `duration`, a number of whole seconds: one of these, or any when empty.
    Whole(&'static [u32]),
    /// `duration` as text, with this unit after the number (`"8"`, `"8s"`): one
    /// of these numbers, or any when empty.
    Text(&'static [u32], &'static str),
    /// `duration`, a number, fractions included.
    Number,
    /// `num_frames`, one more than the clip's seconds at this many
    /// `frames_per_second`.
    Frames(u32),
}

/// How a model's endpoints take the clip's resolution.
#[derive(Clone, Copy)]
pub enum Resolution {
    /// They don't.
    None,
    /// `resolution`, spelled as the row spells it.
    AsNamed,
    /// `upscale_factor`, by the resolution it makes; one not listed is the
    /// model's own and needs none.
    Upscaled(&'static [(&'static str, f64)]),
    /// `resolution` as `{width, height}`, by resolution and aspect ratio.
    Sized(&'static [(&'static str, &'static str, u32, u32)]),
}

/// A clip an endpoint works on. Its containers, its size and how long it may be
/// are the row's (`formats`, `max_bytes`, `min_duration_s`, `max_duration_s`),
/// checked before anything is reserved.
#[derive(Clone, Copy)]
pub struct SourceClip {
    /// The endpoint takes several, as `video_urls`, and works on the first;
    /// any other takes one, as `video_url`.
    pub listed: bool,
    /// Its length only cuts the source ("truncates from the start"), so a
    /// request for more seconds than the source has would be charged for ones
    /// it can't make.
    pub cut_to_length: bool,
}

/// How a model makes a loop, a clip that runs on from its end into its start.
/// It takes a first frame, no last one and no references.
#[derive(Clone, Copy)]
pub enum Loops {
    /// It makes none.
    None,
    /// Its endpoints' own switch, `loop`.
    Switch,
    /// Endpoints of their own, from text and from a first frame, which make one
    /// of these lengths, in seconds.
    Apart { text: &'static Endpoint, image: &'static Endpoint, seconds: &'static [f64] },
}

/// The only resolutions, and frame rates where any are listed, a model makes a
/// clip of more than `over` seconds at.
pub struct LongClips {
    pub over: u32,
    pub resolutions: &'static [&'static str],
    pub fps: &'static [u32],
}

/// A catalog row's fal endpoints, and the fields they share.
#[derive(Clone, Copy)]
pub struct FalModel {
    pub id: &'static str,
    /// No image: text to video. For a model that works on a clip (`source`), its
    /// one endpoint. `None`: the model needs an image.
    pub text: Option<Endpoint>,
    /// A first frame, and a last one with it where this endpoint takes it.
    pub image: Option<Endpoint>,
    /// A first and a last frame, where they go to another endpoint than a first
    /// frame alone, or get less from the same one.
    pub first_last: Option<Endpoint>,
    /// Reference images, beside frames where the endpoint has fields for both.
    pub references: Option<Endpoint>,
    /// Keyframes, as `keyframes` `[{frame_index, image_url}]`, and the frames a
    /// second they are counted at.
    pub keyframes: Option<(Endpoint, u32)>,
    /// The source clip an operation works on.
    pub source: Option<SourceClip>,
    /// It makes a window of its source again: `time_range` as `start_time` and
    /// `duration`, in seconds, and the track `replace` names as `retake_mode`.
    pub retakes: bool,
    pub length: Length,
    pub resolution: Resolution,
    pub aspect_ratio: bool,
    /// It makes nothing without an `aspect_ratio`, which a row can't say.
    pub needs_ratio: bool,
    /// The audio switch's field.
    pub audio: &'static str,
    /// The switch sets the price, so a request that doesn't name it is sent the
    /// row's default: what it was quoted at, never fal's own.
    pub audio_priced: bool,
    /// The `fps` values it accepts. Empty: it takes no `fps`.
    pub fps_values: &'static [u32],
    pub long_clips: &'static [LongClips],
    /// The resolutions its `hdr` extra goes with. Empty: it has none.
    pub hdr_at: &'static [&'static str],
    pub loops: Loops,
    /// The longest prompt, where fal counts UTF-8 bytes (the row's limit counts
    /// characters).
    pub prompt_bytes: Option<usize>,
}

/// An endpoint that takes no image.
const fn plain(path: &'static str) -> Endpoint {
    Endpoint { path, first: "", last: "", last_alone: false, references: References::None, lacks: &[], seconds: None, tiers: Tiers::All, needs_prompt: false }
}

/// One that opens the clip on a frame, `first`.
const fn opens(path: &'static str, first: &'static str) -> Endpoint {
    Endpoint { first, ..plain(path) }
}

/// One that can also end it on another, `last`.
const fn ends(path: &'static str, first: &'static str, last: &'static str) -> Endpoint {
    Endpoint { last, ..opens(path, first) }
}

/// One that takes reference images, as a list of URLs.
const fn refers(path: &'static str, list: &'static str) -> Endpoint {
    Endpoint { references: References::Urls(list), ..plain(path) }
}

/// The same endpoint, with no `aspect_ratio`: its frame sets the clip's shape.
const fn shaped(endpoint: Endpoint) -> Endpoint {
    Endpoint { lacks: &["aspect_ratio"], ..endpoint }
}

/// What the entries below leave out.
const MODEL: FalModel = FalModel {
    id: "",
    text: None,
    image: None,
    first_last: None,
    references: None,
    keyframes: None,
    source: None,
    retakes: false,
    length: Length::Fixed,
    resolution: Resolution::None,
    aspect_ratio: false,
    needs_ratio: false,
    audio: "generate_audio",
    audio_priced: false,
    fps_values: &[],
    long_clips: &[],
    hdr_at: &[],
    loops: Loops::None,
    prompt_bytes: None,
};

/// What most models share: a length in whole seconds, a resolution and an
/// aspect ratio.
const USUAL: FalModel = FalModel { length: Length::Whole(&[]), resolution: Resolution::AsNamed, aspect_ratio: true, ..MODEL };
/// FLUX 3's and 3.1's shared fields: a length of 5 to 20 s.
const FLUX_3: FalModel = FalModel { length: Length::Whole(FLUX_3_SECONDS), ..USUAL };
/// Seedance: `duration` as text.
const SEEDANCE: FalModel = FalModel { length: Length::Text(&[], ""), ..USUAL };
/// Kling 3.0 and O3: `duration` as text, and no resolution (each tier is its
/// own endpoint).
const KLING_3: FalModel = FalModel { length: Length::Text(&[], ""), aspect_ratio: true, ..MODEL };
/// Veo 3.1: `4s`, `6s` or `8s`, and a price that audio changes.
const VEO: FalModel = FalModel { length: Length::Text(&[4, 6, 8], "s"), audio_priced: true, ..USUAL };
/// PixVerse: its own name for the audio switch.
const PIXVERSE: FalModel = FalModel { audio: "generate_audio_switch", ..USUAL };
/// PixVerse V6 and C1: audio sets the price, and prompts are "Limited to 2048
/// UTF-8 encoded bytes."
const PIXVERSE_V6: FalModel = FalModel { audio_priced: true, prompt_bytes: Some(2048), ..PIXVERSE };
/// Alibaba's and Vidu's models: the audio switch is `audio`.
const AUDIO_NAMED: FalModel = FalModel { audio: "audio", ..USUAL };

/// What most endpoints take: one clip, as `video_url`.
const CLIP: SourceClip = SourceClip { listed: false, cut_to_length: false };

/// An operation on a clip: its one endpoint, whose field for reference images
/// beside the clip is `references` (empty when it takes none). It has no
/// length to ask for, so what it makes is as long as its source.
const fn on_a_clip(id: &'static str, path: &'static str, references: &'static str) -> FalModel {
    FalModel { id, text: Some(plain(path)), references: if references.is_empty() { None } else { Some(refers(path, references)) }, source: Some(CLIP), ..MODEL }
}

/// The resolutions fal prices FLUX 3's first-last and keyframe endpoints at:
/// "$0.17 per second … at 720p, and $0.29 per second at 1080p" only.
/// @see <https://fal.ai/models/blackforestlabs/flux-3/first-last-frame-to-video/llms.txt> (2026-11-04)
const FLUX_3_FRAMED: Tiers = Tiers::Prices(&["720p", "1080p"]);

/// LTX-2.3 Quality's sizes, multiples of 32 as fal delivers them ("Sizes are
/// 32px-aligned (e.g. 1920x1080 is delivered as 1888x1056)."), none with more
/// pixels than its resolution's rate in the catalog covers.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ltx-2.3-quality/extend-video> (2026-12-23)
const LTX_QUALITY_SIZES: &[(&str, &str, u32, u32)] = &[
    ("480p", "16:9", 864, 480),
    ("480p", "9:16", 480, 864),
    ("480p", "1:1", 640, 640),
    ("480p", "4:3", 736, 544),
    ("480p", "3:4", 544, 736),
    ("720p", "16:9", 1280, 704),
    ("720p", "9:16", 704, 1280),
    ("720p", "1:1", 960, 960),
    ("720p", "4:3", 1088, 832),
    ("720p", "3:4", 832, 1088),
    ("1080p", "16:9", 1888, 1056),
    ("1080p", "9:16", 1056, 1888),
    ("1080p", "1:1", 1408, 1408),
    ("1080p", "4:3", 1632, 1216),
    ("1080p", "3:4", 1216, 1632),
];

/// Every catalog row's endpoints and fields: `resolve_spec` finds one by its id,
/// and an id with none is refused (L13).
///
/// Each entry was read from its endpoints' own documents, on the dates its row
/// in `models/fal.yaml` cites: the input schema at
/// `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<path>`, the price
/// and limits at `https://fal.ai/models/<path>/llms.txt`.
pub const MODELS: &[FalModel] = &[
    // ─── Lightricks LTX ──────────────────────────────────────────────────
    // LTX Video — the base endpoint is text-to-video only and has no
    // `image_url`; image-to-video is a separate endpoint. Neither takes a
    // duration, a ratio or a resolution.
    FalModel { id: "fal/video", text: Some(plain("fal-ai/ltx-video")), image: Some(opens("fal-ai/ltx-video/image-to-video", "image_url")), ..MODEL },
    // LTX-2.3 (Pro): duration 6 | 8 | 10, resolution 1080p | 1440p | 2160p,
    // aspect_ratio 16:9 | 9:16 (image-to-video also `auto`), fps, generate_audio
    // — no seed.
    FalModel {
        id: "fal/ltx-2.3",
        text: Some(plain("fal-ai/ltx-2.3/text-to-video")),
        image: Some(opens("fal-ai/ltx-2.3/image-to-video", "image_url")),
        length: Length::Whole(&[6, 8, 10]),
        fps_values: &[24, 25, 48, 50],
        ..USUAL
    },
    // LTX-2.5, in two tiers. Fast's lengths: "At 720p and 1080p, 24 or 25 FPS
    // supports up to 20 seconds, while 48 or 50 FPS supports up to 10 seconds.
    // At 1440p and 2160p, all frame rates support up to 10 seconds."
    FalModel {
        id: "fal/ltx-2.5-pro",
        text: Some(plain("lightricks/ltx-2.5/text-to-video/pro")),
        image: Some(ends("lightricks/ltx-2.5/image-to-video/pro", "image_url", "end_image_url")),
        length: Length::Whole(&[6, 8, 10]),
        fps_values: &[24, 25, 50],
        ..USUAL
    },
    FalModel {
        id: "fal/ltx-2.5-fast",
        text: Some(plain("lightricks/ltx-2.5/text-to-video/fast")),
        image: Some(ends("lightricks/ltx-2.5/image-to-video/fast", "image_url", "end_image_url")),
        length: Length::Whole(&[6, 8, 10, 12, 14, 16, 18, 20]),
        fps_values: &[24, 25, 48, 50],
        long_clips: &[LongClips { over: 10, resolutions: &["720p", "1080p"], fps: &[24, 25] }],
        ..USUAL
    },
    // fal's own quality mode of LTX-2.3, by frames and pixels. "The stable
    // generation budget caps the resolution x frames volume: at 24 fps roughly
    // 20s at 480p-class, 11s at 720p-class and 5s at 1080p-class".
    FalModel {
        id: "fal/ltx-2.3-quality",
        text: Some(plain("fal-ai/ltx-2.3-quality/text-to-video")),
        image: Some(opens("fal-ai/ltx-2.3-quality/image-to-video", "image_url")),
        length: Length::Frames(24),
        resolution: Resolution::Sized(LTX_QUALITY_SIZES),
        long_clips: &[LongClips { over: 5, resolutions: &["480p", "720p"], fps: &[] }, LongClips { over: 11, resolutions: &["480p"], fps: &[] }],
        ..MODEL
    },
    // ─── Black Forest Labs FLUX 3 ────────────────────────────────────────
    // FLUX 3 video. Text, a first frame, first and last frames, and keyframes
    // each have their own endpoint, and none takes a seed.
    FalModel {
        id: "fal/flux-3-video",
        text: Some(plain("blackforestlabs/flux-3/text-to-video")),
        image: Some(opens("blackforestlabs/flux-3/image-to-video", "image_url")),
        first_last: Some(Endpoint { tiers: FLUX_3_FRAMED, ..ends("blackforestlabs/flux-3/first-last-frame-to-video", "start_image_url", "end_image_url") }),
        keyframes: Some((Endpoint { tiers: FLUX_3_FRAMED, ..plain("blackforestlabs/flux-3/keyframes-to-video") }, FLUX_3_FPS)),
        ..FLUX_3
    },
    // FLUX 3 drafts: the same four endpoints' /draft twins, "draft video
    // (720p)", with no `resolution` field.
    FalModel {
        id: "fal/flux-3-video-draft",
        text: Some(plain("blackforestlabs/flux-3/text-to-video/draft")),
        image: Some(opens("blackforestlabs/flux-3/image-to-video/draft", "image_url")),
        first_last: Some(ends("blackforestlabs/flux-3/first-last-frame-to-video/draft", "start_image_url", "end_image_url")),
        keyframes: Some((plain("blackforestlabs/flux-3/keyframes-to-video/draft"), FLUX_3_FPS)),
        resolution: Resolution::None,
        ..FLUX_3
    },
    // FLUX 3 Max has no first-last endpoint: image-to-video takes the last
    // frame as `end_image_url`. It takes a `seed`.
    FalModel {
        id: "fal/flux-3-max-video",
        text: Some(plain("blackforestlabs/flux-3-max/text-to-video")),
        image: Some(ends("blackforestlabs/flux-3-max/image-to-video", "image_url", "end_image_url")),
        keyframes: Some((plain("blackforestlabs/flux-3-max/keyframes-to-video"), FLUX_3_FPS)),
        ..FLUX_3
    },
    // FLUX 3.1 and its fast mode: text, an opening frame, or up to 8 reference
    // images.
    FalModel {
        id: "fal/flux-3.1-video",
        text: Some(plain("blackforestlabs/flux-3.1/text-to-video")),
        image: Some(opens("blackforestlabs/flux-3.1/image-to-video", "image_url")),
        references: Some(refers("blackforestlabs/flux-3.1/reference-to-video", "image_urls")),
        ..FLUX_3
    },
    FalModel {
        id: "fal/flux-3.1-video-fast",
        text: Some(plain("blackforestlabs/flux-3.1/fast/text-to-video")),
        image: Some(opens("blackforestlabs/flux-3.1/fast/image-to-video", "image_url")),
        references: Some(refers("blackforestlabs/flux-3.1/fast/reference-to-video", "image_urls")),
        ..FLUX_3
    },
    // FLUX 3 extend-video: "Extend a video, continuing from the source clip's
    // final frames". The draft takes no `resolution`.
    FalModel { id: "fal/flux-3-extend-video", text: Some(plain("blackforestlabs/flux-3/extend-video")), source: Some(CLIP), ..FLUX_3 },
    FalModel {
        id: "fal/flux-3-extend-video-draft",
        text: Some(plain("blackforestlabs/flux-3/extend-video/draft")),
        source: Some(CLIP),
        resolution: Resolution::None,
        ..FLUX_3
    },
    // ─── ByteDance Seedance ──────────────────────────────────────────────
    // 2.5 and 2.6 take `auto` alone as image-to-video's `aspect_ratio`; 2.0
    // takes every ratio there.
    FalModel {
        id: "fal/seedance-2.6",
        text: Some(plain("bytedance/seedance-2.6/text-to-video")),
        image: Some(shaped(ends("bytedance/seedance-2.6/image-to-video", "image_url", "end_image_url"))),
        references: Some(refers("bytedance/seedance-2.6/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    FalModel {
        id: "fal/seedance-2.6-flash",
        text: Some(plain("bytedance/seedance-2.6/flash/text-to-video")),
        image: Some(shaped(ends("bytedance/seedance-2.6/flash/image-to-video", "image_url", "end_image_url"))),
        references: Some(refers("bytedance/seedance-2.6/flash/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    FalModel {
        id: "fal/seedance-2.5",
        text: Some(plain("bytedance/seedance-2.5/text-to-video")),
        image: Some(shaped(ends("bytedance/seedance-2.5/image-to-video", "image_url", "end_image_url"))),
        references: Some(refers("bytedance/seedance-2.5/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    FalModel {
        id: "fal/seedance-2.5-flash",
        text: Some(plain("bytedance/seedance-2.5/flash/text-to-video")),
        image: Some(shaped(ends("bytedance/seedance-2.5/flash/image-to-video", "image_url", "end_image_url"))),
        references: Some(refers("bytedance/seedance-2.5/flash/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    FalModel {
        id: "fal/seedance-2.0",
        text: Some(plain("bytedance/seedance-2.0/text-to-video")),
        image: Some(ends("bytedance/seedance-2.0/image-to-video", "image_url", "end_image_url")),
        references: Some(refers("bytedance/seedance-2.0/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    FalModel {
        id: "fal/seedance-2.0-fast",
        text: Some(plain("bytedance/seedance-2.0/fast/text-to-video")),
        image: Some(ends("bytedance/seedance-2.0/fast/image-to-video", "image_url", "end_image_url")),
        references: Some(refers("bytedance/seedance-2.0/fast/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    FalModel {
        id: "fal/seedance-2.0-mini",
        text: Some(plain("bytedance/seedance-2.0/mini/text-to-video")),
        image: Some(ends("bytedance/seedance-2.0/mini/image-to-video", "image_url", "end_image_url")),
        references: Some(refers("bytedance/seedance-2.0/mini/reference-to-video", "image_urls")),
        ..SEEDANCE
    },
    // ─── Kling ───────────────────────────────────────────────────────────
    // 4.5 Preview's prompt is "Required when end_image_url is set, otherwise
    // optional." Its references take no frame, and without one the row asks for
    // a prompt itself.
    FalModel {
        id: "fal/kling-video-v4.5-preview",
        text: Some(plain("kling/v4.5-preview/text-to-video")),
        image: Some(shaped(opens("kling/v4.5-preview/image-to-video", "start_image_url"))),
        first_last: Some(Endpoint { needs_prompt: true, ..shaped(ends("kling/v4.5-preview/image-to-video", "start_image_url", "end_image_url")) }),
        references: Some(refers("kling/v4.5-preview/reference-to-video", "image_urls")),
        ..USUAL
    },
    // 4.0's reference-to-video takes a first and a last frame beside
    // `image_urls`, and "Either prompt or multi_prompt must be provided."
    FalModel {
        id: "fal/kling-video-v4",
        text: Some(plain("kling/v4/text-to-video")),
        image: Some(shaped(ends("kling/v4/image-to-video", "start_image_url", "end_image_url"))),
        references: Some(Endpoint {
            references: References::Urls("image_urls"),
            needs_prompt: true,
            ..ends("kling/v4/reference-to-video", "start_image_url", "end_image_url")
        }),
        hdr_at: &["1080p", "4k"],
        ..USUAL
    },
    FalModel {
        id: "fal/kling-video-v4-flash",
        text: Some(plain("kling/v4/flash/text-to-video")),
        image: Some(shaped(opens("kling/v4/flash/image-to-video", "start_image_url"))),
        references: Some(Endpoint {
            references: References::Urls("image_urls"),
            needs_prompt: true,
            ..opens("kling/v4/flash/reference-to-video", "start_image_url")
        }),
        ..USUAL
    },
    FalModel {
        id: "fal/kling-video-v3-standard",
        text: Some(plain("fal-ai/kling-video/v3/standard/text-to-video")),
        image: Some(shaped(ends("fal-ai/kling-video/v3/standard/image-to-video", "start_image_url", "end_image_url"))),
        audio_priced: true,
        ..KLING_3
    },
    FalModel {
        id: "fal/kling-video-v3-pro",
        text: Some(plain("fal-ai/kling-video/v3/pro/text-to-video")),
        image: Some(shaped(ends("fal-ai/kling-video/v3/pro/image-to-video", "start_image_url", "end_image_url"))),
        audio_priced: true,
        ..KLING_3
    },
    FalModel {
        id: "fal/kling-video-v3-4k",
        text: Some(plain("fal-ai/kling-video/v3/4k/text-to-video")),
        image: Some(shaped(ends("fal-ai/kling-video/v3/4k/image-to-video", "start_image_url", "end_image_url"))),
        ..KLING_3
    },
    FalModel {
        id: "fal/kling-video-v3-turbo-standard",
        text: Some(plain("fal-ai/kling-video/v3/turbo/standard/text-to-video")),
        image: Some(shaped(opens("fal-ai/kling-video/v3/turbo/standard/image-to-video", "image_url"))),
        ..KLING_3
    },
    FalModel {
        id: "fal/kling-video-v3-turbo-pro",
        text: Some(plain("fal-ai/kling-video/v3/turbo/pro/text-to-video")),
        image: Some(shaped(opens("fal-ai/kling-video/v3/turbo/pro/image-to-video", "image_url"))),
        ..KLING_3
    },
    // O3 names a first frame `image_url` on image-to-video and
    // `start_image_url` beside references.
    FalModel {
        id: "fal/kling-video-o3-standard",
        text: Some(plain("fal-ai/kling-video/o3/standard/text-to-video")),
        image: Some(shaped(ends("fal-ai/kling-video/o3/standard/image-to-video", "image_url", "end_image_url"))),
        references: Some(Endpoint {
            references: References::Urls("image_urls"),
            ..ends("fal-ai/kling-video/o3/standard/reference-to-video", "start_image_url", "end_image_url")
        }),
        audio_priced: true,
        ..KLING_3
    },
    FalModel {
        id: "fal/kling-video-o3-pro",
        text: Some(plain("fal-ai/kling-video/o3/pro/text-to-video")),
        image: Some(shaped(ends("fal-ai/kling-video/o3/pro/image-to-video", "image_url", "end_image_url"))),
        references: Some(Endpoint {
            references: References::Urls("image_urls"),
            ..ends("fal-ai/kling-video/o3/pro/reference-to-video", "start_image_url", "end_image_url")
        }),
        audio_priced: true,
        ..KLING_3
    },
    FalModel {
        id: "fal/kling-video-o3-4k",
        text: Some(plain("fal-ai/kling-video/o3/4k/text-to-video")),
        image: Some(shaped(ends("fal-ai/kling-video/o3/4k/image-to-video", "image_url", "end_image_url"))),
        references: Some(Endpoint {
            references: References::Urls("image_urls"),
            ..ends("fal-ai/kling-video/o3/4k/reference-to-video", "start_image_url", "end_image_url")
        }),
        ..KLING_3
    },
    // ─── Google ──────────────────────────────────────────────────────────
    // Veo 3.1's reference-to-video makes "8s" alone and has no seed or
    // negative prompt.
    FalModel {
        id: "fal/veo-3.1",
        text: Some(plain("fal-ai/veo3.1")),
        image: Some(opens("fal-ai/veo3.1/image-to-video", "image_url")),
        first_last: Some(ends("fal-ai/veo3.1/first-last-frame-to-video", "first_frame_url", "last_frame_url")),
        references: Some(Endpoint { seconds: Some((8, 8)), lacks: &["seed", "negative_prompt"], ..refers("fal-ai/veo3.1/reference-to-video", "image_urls") }),
        ..VEO
    },
    FalModel {
        id: "fal/veo-3.1-fast",
        text: Some(plain("fal-ai/veo3.1/fast")),
        image: Some(opens("fal-ai/veo3.1/fast/image-to-video", "image_url")),
        first_last: Some(ends("fal-ai/veo3.1/fast/first-last-frame-to-video", "first_frame_url", "last_frame_url")),
        references: Some(Endpoint {
            seconds: Some((8, 8)),
            lacks: &["seed", "negative_prompt"],
            ..refers("fal-ai/veo3.1/fast/reference-to-video", "image_urls")
        }),
        ..VEO
    },
    FalModel {
        id: "fal/veo-3.1-lite",
        text: Some(plain("fal-ai/veo3.1/lite")),
        image: Some(opens("fal-ai/veo3.1/lite/image-to-video", "image_url")),
        first_last: Some(ends("fal-ai/veo3.1/lite/first-last-frame-to-video", "first_frame_url", "last_frame_url")),
        ..VEO
    },
    FalModel { id: "fal/veo-3.1-extend-video", text: Some(plain("fal-ai/veo3.1/extend-video")), source: Some(CLIP), length: Length::Text(&[7], "s"), ..VEO },
    FalModel {
        id: "fal/veo-3.1-fast-extend-video",
        text: Some(plain("fal-ai/veo3.1/fast/extend-video")),
        source: Some(CLIP),
        length: Length::Text(&[7], "s"),
        ..VEO
    },
    // Omni Flash 1.2 with an end image: "the duration is capped at 10 seconds."
    FalModel {
        id: "fal/gemini-omni-flash-1.2",
        text: Some(plain("google/gemini-omni-flash/v1.2/text-to-video")),
        image: Some(opens("google/gemini-omni-flash/v1.2/image-to-video", "image_url")),
        first_last: Some(Endpoint { seconds: Some((3, 10)), ..ends("google/gemini-omni-flash/v1.2/image-to-video", "image_url", "end_image_url") }),
        ..USUAL
    },
    FalModel {
        id: "fal/gemini-omni-flash-1.2-extend-video",
        text: Some(plain("google/gemini-omni-flash/v1.2/extend")),
        source: Some(CLIP),
        aspect_ratio: false,
        ..USUAL
    },
    FalModel {
        id: "fal/gemini-omni-flash-1.1",
        text: Some(plain("google/gemini-omni-flash/v1.1/text-to-video")),
        image: Some(ends("google/gemini-omni-flash/v1.1/image-to-video", "image_url", "end_image_url")),
        references: Some(refers("google/gemini-omni-flash/v1.1/reference-to-video", "image_urls")),
        ..USUAL
    },
    // ─── Alibaba ─────────────────────────────────────────────────────────
    // HappyWan "generates video from a first frame, a last frame, or both".
    FalModel {
        id: "fal/happy-wan",
        text: Some(plain("alibaba/happy-wan/text-to-video")),
        image: Some(Endpoint { last_alone: true, ..ends("alibaba/happy-wan/image-to-video", "start_image_url", "end_image_url") }),
        references: Some(refers("alibaba/happy-wan/reference-to-video", "reference_image_urls")),
        ..AUDIO_NAMED
    },
    FalModel {
        id: "fal/happy-wan-prime",
        text: Some(plain("alibaba/happy-wan/prime/text-to-video")),
        image: Some(Endpoint { last_alone: true, ..ends("alibaba/happy-wan/prime/image-to-video", "start_image_url", "end_image_url") }),
        references: Some(refers("alibaba/happy-wan/prime/reference-to-video", "reference_image_urls")),
        hdr_at: &["4k"],
        ..AUDIO_NAMED
    },
    FalModel {
        id: "fal/wan-3.0",
        text: Some(plain("alibaba/wan-3.0/text-to-video")),
        image: Some(ends("alibaba/wan-3.0/image-to-video", "start_image_url", "end_image_url")),
        references: Some(refers("alibaba/wan-3.0/reference-to-video", "reference_image_urls")),
        ..AUDIO_NAMED
    },
    FalModel {
        id: "fal/wan-3.0-prime",
        text: Some(plain("alibaba/wan-3.0-prime/text-to-video")),
        image: Some(ends("alibaba/wan-3.0-prime/image-to-video", "start_image_url", "end_image_url")),
        references: Some(refers("alibaba/wan-3.0-prime/reference-to-video", "reference_image_urls")),
        ..AUDIO_NAMED
    },
    FalModel {
        id: "fal/happy-horse-1.1",
        text: Some(plain("alibaba/happy-horse/v1.1/text-to-video")),
        image: Some(shaped(opens("alibaba/happy-horse/v1.1/image-to-video", "image_url"))),
        references: Some(refers("alibaba/happy-horse/v1.1/reference-to-video", "image_urls")),
        ..USUAL
    },
    // Wan 2.7's reference-to-video makes "2-10" s, and has no
    // enable_prompt_expansion.
    FalModel {
        id: "fal/wan-2.7-video",
        text: Some(plain("fal-ai/wan/v2.7/text-to-video")),
        image: Some(shaped(ends("fal-ai/wan/v2.7/image-to-video", "image_url", "end_image_url"))),
        references: Some(Endpoint {
            seconds: Some((2, 10)),
            lacks: &["extra.enable_prompt_expansion"],
            ..refers("fal-ai/wan/v2.7/reference-to-video", "reference_image_urls")
        }),
        ..USUAL
    },
    // "Duration: 2-10s", and its `duration` "truncates from the start."
    FalModel {
        id: "fal/wan-2.7-edit-video",
        text: Some(plain("fal-ai/wan/v2.7/edit-video")),
        source: Some(SourceClip { cut_to_length: true, ..CLIP }),
        ..USUAL
    },
    // ─── MiniMax ─────────────────────────────────────────────────────────
    // H3's `end_image_url` "may be provided alone for end-only keyframe
    // generation"; the output follows the image's shape.
    FalModel {
        id: "fal/minimax-h3",
        text: Some(plain("minimax/h3/text-to-video")),
        image: Some(Endpoint { last_alone: true, ..shaped(ends("minimax/h3/image-to-video", "image_url", "end_image_url")) }),
        references: Some(refers("minimax/h3/reference-to-video", "reference_image_urls")),
        ..USUAL
    },
    FalModel {
        id: "fal/minimax-h3-max",
        text: Some(plain("minimax/h3-max/text-to-video")),
        image: Some(Endpoint { last_alone: true, ..shaped(ends("minimax/h3-max/image-to-video", "image_url", "end_image_url")) }),
        references: Some(refers("minimax/h3-max/reference-to-video", "reference_image_urls")),
        length: Length::Number,
        // "one shot whose last frame flows back into its first", with no
        // `generate_audio`.
        loops: Loops::Apart {
            text: &Endpoint { lacks: &["audio"], ..plain("minimax/h3-max/text-to-video/loop") },
            image: &Endpoint { lacks: &["audio", "aspect_ratio"], ..opens("minimax/h3-max/image-to-video/loop", "image_url") },
            seconds: &[2.125, 4.25, 6.375, 8.5, 10.625, 12.75],
        },
        ..USUAL
    },
    FalModel {
        id: "fal/minimax-h3-max-turbo",
        text: Some(plain("minimax/h3-max-turbo/text-to-video")),
        image: Some(Endpoint { last_alone: true, ..shaped(ends("minimax/h3-max-turbo/image-to-video", "image_url", "end_image_url")) }),
        references: Some(refers("minimax/h3-max-turbo/reference-to-video", "reference_image_urls")),
        length: Length::Number,
        ..USUAL
    },
    // "Must be 1.625 s to 60 s long, up to 50 MB".
    FalModel {
        id: "fal/minimax-h3-max-turbo-extend-video",
        text: Some(plain("minimax/h3-max-turbo/extend-video")),
        source: Some(CLIP),
        length: Length::Number,
        ..USUAL
    },
    // Hailuo 2.3: no resolution (Standard is 768p, Pro 1080p), and a length on
    // Standard alone.
    FalModel {
        id: "fal/hailuo-2.3-standard",
        text: Some(plain("fal-ai/minimax/hailuo-2.3/standard/text-to-video")),
        image: Some(opens("fal-ai/minimax/hailuo-2.3/standard/image-to-video", "image_url")),
        length: Length::Text(&[6, 10], ""),
        ..MODEL
    },
    FalModel {
        id: "fal/hailuo-2.3-pro",
        text: Some(plain("fal-ai/minimax/hailuo-2.3/pro/text-to-video")),
        image: Some(opens("fal-ai/minimax/hailuo-2.3/pro/image-to-video", "image_url")),
        ..MODEL
    },
    FalModel {
        id: "fal/hailuo-2.3-fast-standard",
        image: Some(opens("fal-ai/minimax/hailuo-2.3-fast/standard/image-to-video", "image_url")),
        length: Length::Text(&[6, 10], ""),
        ..MODEL
    },
    FalModel { id: "fal/hailuo-2.3-fast-pro", image: Some(opens("fal-ai/minimax/hailuo-2.3-fast/pro/image-to-video", "image_url")), ..MODEL },
    // ─── PixVerse ────────────────────────────────────────────────────────
    FalModel {
        id: "fal/pixverse-v7",
        text: Some(plain("pixverse/v7/text-to-video")),
        image: Some(shaped(opens("pixverse/v7/image-to-video", "image_url"))),
        references: Some(Endpoint { references: References::Named { typed: false }, ..plain("pixverse/v7/reference-to-video") }),
        ..PIXVERSE
    },
    // A first and a last frame go to …/transition, which takes a ratio (16:9
    // unless named); a first frame alone sets the clip's shape.
    FalModel {
        id: "fal/pixverse-v6",
        text: Some(plain("fal-ai/pixverse/v6/text-to-video")),
        image: Some(shaped(opens("fal-ai/pixverse/v6/image-to-video", "image_url"))),
        first_last: Some(ends("fal-ai/pixverse/v6/transition", "first_image_url", "end_image_url")),
        ..PIXVERSE_V6
    },
    FalModel { id: "fal/pixverse-v6-extend-video", text: Some(plain("fal-ai/pixverse/v6/extend")), source: Some(CLIP), aspect_ratio: false, ..PIXVERSE_V6 },
    FalModel {
        id: "fal/pixverse-v6-max",
        text: Some(plain("pixverse/v6/max/text-to-video")),
        image: Some(shaped(opens("pixverse/v6/max/image-to-video", "image_url"))),
        ..PIXVERSE_V6
    },
    FalModel {
        id: "fal/pixverse-c1",
        text: Some(plain("fal-ai/pixverse/c1/text-to-video")),
        image: Some(shaped(opens("fal-ai/pixverse/c1/image-to-video", "image_url"))),
        first_last: Some(ends("fal-ai/pixverse/c1/transition", "first_image_url", "end_image_url")),
        references: Some(Endpoint { references: References::Named { typed: true }, ..plain("fal-ai/pixverse/c1/reference-to-video") }),
        ..PIXVERSE_V6
    },
    // ─── Vidu ────────────────────────────────────────────────────────────
    // Q4 has no text-to-video. Its clip from a frame always has sound; with
    // references the switch is `audio`, and a prompt is required.
    FalModel {
        id: "fal/vidu-q4",
        image: Some(Endpoint { lacks: &["aspect_ratio", "audio"], ..opens("fal-ai/vidu/q4/image-to-video", "image_url") }),
        references: Some(Endpoint { needs_prompt: true, ..refers("fal-ai/vidu/q4/reference-to-video", "reference_image_urls") }),
        ..AUDIO_NAMED
    },
    // "360p is not available when end_image_url is provided."
    FalModel {
        id: "fal/vidu-q3",
        text: Some(plain("fal-ai/vidu/q3/text-to-video")),
        image: Some(shaped(opens("fal-ai/vidu/q3/image-to-video", "image_url"))),
        first_last: Some(Endpoint {
            tiers: Tiers::Makes(&["540p", "720p", "1080p"]),
            ..shaped(ends("fal-ai/vidu/q3/image-to-video", "image_url", "end_image_url"))
        }),
        ..AUDIO_NAMED
    },
    FalModel {
        id: "fal/vidu-q3-turbo",
        text: Some(plain("fal-ai/vidu/q3/text-to-video/turbo")),
        image: Some(shaped(opens("fal-ai/vidu/q3/image-to-video/turbo", "image_url"))),
        first_last: Some(Endpoint {
            tiers: Tiers::Makes(&["540p", "720p", "1080p"]),
            ..shaped(ends("fal-ai/vidu/q3/image-to-video/turbo", "image_url", "end_image_url"))
        }),
        ..AUDIO_NAMED
    },
    FalModel { id: "fal/vidu-q3-mix", references: Some(refers("fal-ai/vidu/q3/reference-to-video/mix", "reference_image_urls")), ..AUDIO_NAMED },
    FalModel { id: "fal/vidu-q2-extend-video", text: Some(plain("fal-ai/vidu/q2/video-extension/pro")), source: Some(CLIP), aspect_ratio: false, ..USUAL },
    // ─── xAI ─────────────────────────────────────────────────────────────
    // 1.5's reference-to-video makes 480p and 720p; 1.0's makes 1 to 10 s.
    FalModel {
        id: "fal/grok-imagine-video-1.5",
        text: Some(plain("xai/grok-imagine-video/v1.5/text-to-video")),
        image: Some(shaped(ends("xai/grok-imagine-video/v1.5/image-to-video", "image_url", "end_image_url"))),
        references: Some(Endpoint {
            tiers: Tiers::Makes(&["480p", "720p"]),
            ..refers("xai/grok-imagine-video/v1.5/reference-to-video", "reference_image_urls")
        }),
        ..USUAL
    },
    FalModel {
        id: "fal/grok-imagine-video-1.5-lite",
        text: Some(plain("xai/grok-imagine-video/v1.5/lite/text-to-video")),
        image: Some(shaped(opens("xai/grok-imagine-video/v1.5/lite/image-to-video", "image_url"))),
        ..USUAL
    },
    FalModel {
        id: "fal/grok-imagine-video",
        text: Some(plain("xai/grok-imagine-video/text-to-video")),
        image: Some(opens("xai/grok-imagine-video/image-to-video", "image_url")),
        references: Some(Endpoint { seconds: Some((1, 10)), ..refers("xai/grok-imagine-video/reference-to-video", "reference_image_urls") }),
        ..USUAL
    },
    // ─── Meta, Luma, Sand AI, Kandinsky Lab, HeyGen, TBC ─────────────────
    FalModel {
        id: "fal/muse-video-2",
        text: Some(plain("meta/muse-video-2/text-to-video")),
        image: Some(opens("meta/muse-video-2/image-to-video", "image_url")),
        references: Some(refers("meta/muse-video-2/reference-to-video", "reference_image_urls")),
        ..USUAL
    },
    // Ray 3.2 makes `10s` too, which fal publishes no price for. A loop is "Only
    // valid for 5s, standard-dynamic-range generations without an end frame."
    FalModel {
        id: "fal/luma-ray-3.2",
        text: Some(plain("luma/agent/ray/v3.2/text-to-video")),
        image: Some(ends("luma/agent/ray/v3.2/image-to-video", "image_url", "end_image_url")),
        length: Length::Text(&[5], "s"),
        loops: Loops::Switch,
        ..USUAL
    },
    FalModel {
        id: "fal/luma-ray-3.2-edit-video",
        text: Some(plain("luma/agent/ray/v3.2/video-to-video")),
        source: Some(CLIP),
        length: Length::Text(&[5, 10], "s"),
        aspect_ratio: false,
        ..USUAL
    },
    FalModel {
        id: "fal/magi-2",
        text: Some(plain("sand-ai/magi-2/text-to-video")),
        image: Some(ends("sand-ai/magi-2/image-to-video", "image_url", "end_image_url")),
        references: Some(refers("sand-ai/magi-2/reference-to-video", "reference_image_urls")),
        resolution: Resolution::None,
        ..USUAL
    },
    // Kandinsky 6.0 Pro makes 5 s at 480p; "2.25 turns the 480p output into
    // 1080p."
    FalModel {
        id: "fal/kandinsky-6-pro",
        text: Some(plain("fal-ai/kandinsky6-pro/text-to-video")),
        image: Some(opens("fal-ai/kandinsky6-pro/image-to-video", "image_url")),
        length: Length::Fixed,
        resolution: Resolution::Upscaled(&[("1080p", 2.25)]),
        ..USUAL
    },
    FalModel {
        id: "fal/heygen-video",
        text: Some(plain("heygen/heygen-video/text-to-video")),
        image: Some(shaped(opens("heygen/heygen-video/image-to-video", "image_url"))),
        references: Some(refers("heygen/heygen-video/reference-to-video", "reference_image_urls")),
        ..USUAL
    },
    // Mischief 2's one endpoint takes "an optional starting image" and a last
    // one with it.
    FalModel {
        id: "fal/mischief-2",
        text: Some(plain("tbc/mischief/mischief-2/image-to-video")),
        image: Some(ends("tbc/mischief/mischief-2/image-to-video", "image_url", "end_image_url")),
        length: Length::Whole(&[5, 10, 15]),
        resolution: Resolution::None,
        ..AUDIO_NAMED
    },
    // ─── Clips fal bills by their length ─────────────────────────────────
    // Each edit keeps its clip's length: Kling 4.0's and Luma's reframe have a
    // `duration` that would change it, which litegen doesn't send.
    on_a_clip("fal/flux-3-edit-video", "blackforestlabs/flux-3/edit-video", ""),
    FalModel {
        resolution: Resolution::AsNamed,
        aspect_ratio: true,
        hdr_at: &["1080p", "4k"],
        ..on_a_clip("fal/kling-v4-edit-video", "kling/v4/video-to-video/edit", "image_urls")
    },
    on_a_clip("fal/kling-v4-flash-edit-video", "kling/v4/flash/video-to-video", "image_urls"),
    on_a_clip("fal/kling-o3-standard-edit-video", "fal-ai/kling-video/o3/standard/video-to-video/edit", "image_urls"),
    on_a_clip("fal/kling-o3-pro-edit-video", "fal-ai/kling-video/o3/pro/video-to-video/edit", "image_urls"),
    on_a_clip("fal/kling-o3-4k-edit-video", "fal-ai/kling-video/o3/4k/video-to-video/edit", "image_urls"),
    FalModel { resolution: Resolution::AsNamed, ..on_a_clip("fal/gemini-omni-flash-1.1-edit-video", "google/gemini-omni-flash/v1.1/edit", "") },
    FalModel { resolution: Resolution::AsNamed, ..on_a_clip("fal/gemini-omni-flash-1.2-edit-video", "google/gemini-omni-flash/v1.2/edit", "") },
    FalModel {
        resolution: Resolution::AsNamed,
        audio: "audio",
        ..on_a_clip("fal/happy-wan-edit-video", "alibaba/happy-wan/edit-video", "reference_image_urls")
    },
    FalModel {
        length: Length::Whole(&[]),
        resolution: Resolution::AsNamed,
        audio: "audio",
        ..on_a_clip("fal/happy-wan-extend-video", "alibaba/happy-wan/extend-video", "")
    },
    FalModel {
        resolution: Resolution::AsNamed,
        audio: "audio",
        hdr_at: &["4k"],
        ..on_a_clip("fal/happy-wan-prime-edit-video", "alibaba/happy-wan/prime/edit-video", "reference_image_urls")
    },
    FalModel {
        length: Length::Whole(&[]),
        resolution: Resolution::AsNamed,
        audio: "audio",
        hdr_at: &["4k"],
        ..on_a_clip("fal/happy-wan-prime-extend-video", "alibaba/happy-wan/prime/extend-video", "")
    },
    FalModel { resolution: Resolution::AsNamed, ..on_a_clip("fal/happy-horse-edit-video", "alibaba/happy-horse/video-edit", "reference_image_urls") },
    FalModel { resolution: Resolution::AsNamed, ..on_a_clip("fal/grok-imagine-edit-video", "xai/grok-imagine-video/edit-video", "") },
    FalModel { length: Length::Whole(&[]), ..on_a_clip("fal/grok-imagine-extend-video", "xai/grok-imagine-video/extend-video", "") },
    FalModel {
        length: Length::Whole(&[]),
        aspect_ratio: true,
        ..on_a_clip("fal/muse-video-2-extend-video", "meta/muse-video-2/continue-video", "reference_image_urls")
    },
    FalModel {
        source: Some(SourceClip { listed: true, ..CLIP }),
        length: Length::Whole(&[]),
        aspect_ratio: true,
        ..on_a_clip("fal/muse-video-2-edit-video", "meta/muse-video-2/video-to-video", "reference_image_urls")
    },
    FalModel {
        resolution: Resolution::AsNamed,
        aspect_ratio: true,
        needs_ratio: true,
        ..on_a_clip("fal/luma-ray-3.2-reframe-video", "luma/agent/ray/v3.2/reframe", "")
    },
    on_a_clip("fal/bria-erase-video", "bria/video/erase/prompt", ""),
    // ─── A window of a clip made again ───────────────────────────────────
    // LTX-2.3: start_time "0–20", duration "2–20", retake_mode replace_audio |
    // replace_video | replace_audio_and_video.
    FalModel { retakes: true, ..on_a_clip("fal/ltx-2.3-retake-video", "fal-ai/ltx-2.3/retake-video", "") },
];
