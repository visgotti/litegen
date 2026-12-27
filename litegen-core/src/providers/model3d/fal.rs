//! fal.ai 3D (mesh) generation — litegen's first real `Model3dProvider`.
//!
//! fal hosts each 3D model as its own queue endpoint with its own input schema;
//! there is no shared 3D vocabulary between them (see `EndpointSpec`). Every
//! endpoint is driven through fal's queue API, authenticated with
//! `Authorization: Key <FAL_KEY>` — not `Bearer`, the single most common mistake
//! against this API:
//!
//! ```text
//! POST {queue}/{endpoint}                   submit → request_id, status_url, response_url, cancel_url
//! GET  {queue}/{app}/requests/{id}/status   IN_QUEUE | IN_PROGRESS | COMPLETED (+ error, error_type)
//! GET  {queue}/{app}/requests/{id}          the stored result: model_mesh or model_glb (+ textures, on Rodin)
//! PUT  {queue}/{app}/requests/{id}/cancel   202 CANCELLATION_REQUESTED | 400 ALREADY_COMPLETED | 404 NOT_FOUND
//! ```
//!
//! `{app}` is the endpoint's owner and app only (`fal-ai/hyper3d` for
//! `fal-ai/hyper3d/rodin`): "These URLs use only the owner and the app
//! (`fal-ai/flux`), not the full model ID. A URL that contains the endpoint
//! path, for example `fal-ai/flux/schnell/requests/...`, returns `405`."
//!
//! # References (re-read 2026-10-12)
//!
//! - Queue API — submit, the status fields (a failed run is `COMPLETED` with
//!   `error` and `error_type`; there is no FAILED status), result, cancel:
//!   <https://fal.ai/docs/documentation/model-apis/inference/queue>
//! - Model errors — `detail` is an array of `{loc, msg, type, url, ctx}`, and
//!   `X-Fal-Needs-Retry` says whether resubmitting can help:
//!   <https://fal.ai/docs/documentation/model-apis/errors>
//! - Request errors — `detail` is a string beside `error_type`, which is also
//!   sent as the `X-Fal-Error-Type` header:
//!   <https://fal.ai/docs/documentation/model-apis/request-errors>
//! - Authentication: <https://fal.ai/docs/documentation/setting-up/authentication>
//! - File inputs, including base64 `data:` URIs:
//!   <https://fal.ai/docs/documentation/model-apis/fal-cdn>
//! - Retention — output media on the CDN expires per the account's lifecycle
//!   settings; request payloads (and so the stored result) are kept 90 days
//!   ("Request inputs and outputs are stored in the platform for 90 days by
//!   default", 2026-11-09):
//!   <https://fal.ai/docs/documentation/model-apis/media-expiration>
//! - Key check behind `check_key` (Platform API; free, read-only):
//!   <https://fal.ai/docs/platform-apis/v1/models/pricing>
//! - Each endpoint's input/output schema, the source of every field in
//!   `resolve_spec`: `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id={endpoint}`
//! - Each endpoint's price: `https://fal.ai/models/{endpoint}/llms.txt`
//!
//! How each canonical param lands on each endpoint is tabled in the
//! `providers::model3d` module docs.

use crate::providers::key_check::{Answer, Question};
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{self, job_id, passing, send, with_json, Call, Refusal, Refused};
use async_trait::async_trait;
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use super::download::{turn, Part, ResultFile, ResultFiles};
use crate::capabilities::ModelSchema;
use crate::providers::{
    BaseGenerationRequest, CancelOutcome, Failure, KeyCheck, Made, Model3dExtras, Model3dGenerationHandle,
    Model3dGenerationPollResult, Model3dProvider, ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::proxy::model3d_convert;
use crate::types::*;

/// fal's queue API. `api_base` in the provider config overrides it, which is
/// how the tests point the adapter at a local mock.
pub(crate) const DEFAULT_QUEUE_BASE: &str = "https://queue.fal.run";

/// fal's Platform API, used only to check a key. `options.platform_api_base`
/// overrides it.
pub(crate) const DEFAULT_PLATFORM_BASE: &str = "https://api.fal.ai/v1";

/// fal's auth on every queue, platform and cancel call: `Authorization: Key <key>`.
/// @see <https://fal.ai/docs/documentation/setting-up/authentication> — Verbatim:
///   "Authorization: Key $FAL_KEY" (2026-11-09)
pub(crate) fn fal_auth() -> crate::providers::auth::AuthSpec {
    crate::providers::auth::AuthSpec::Header { name: "Authorization".to_string(), value_prefix: "Key ".to_string() }
}

/// fal reports queue position, never percent complete, and inventing a curve
/// from it would be a lie with a number attached. Two honest steps instead.
const PROGRESS_QUEUED: u8 = 5;
const PROGRESS_RUNNING: u8 = 50;

/// Every litegen model id this adapter serves — the arms of `resolve_spec`. A
/// test ties it to the catalog in both directions, so a fal 3D row cannot
/// reach `models/fal.yaml` without an endpoint here, or the reverse.
pub const MODELS: &[&str] = &[
    "fal/hyper3d-rodin",
    "fal/trellis",
    "fal/hunyuan3d-v2",
    "fal/tripo-h3.1-multiview",
    "fal/hunyuan3d-v3.1-pro",
    "fal/hunyuan3d-v3.6",
    "fal/meshy-v7.5",
    "fal/meshy-v7.1",
    "fal/meshy-t3-preview",
    "fal/meshy-t2.5",
    "fal/meshy-t2",
    "fal/tripo-h3.5",
    "fal/tripo-p2",
    "fal/tripo-h3.1",
    "fal/tripo-p1",
    "fal/hyper3d-rodin-v2.5",
    "fal/hyper3d-rodin-v2.5-fast",
    "fal/hyper3d-lowpoly",
    "fal/seed3d-v3",
    "fal/trellis-2",
    "fal/hi3d-v3",
    "fal/idol-max",
    "fal/idol-max-turbo",
];

/// What one fal 3D endpoint's input schema accepts.
///
/// Declared per endpoint because fal has no shared 3D vocabulary: the format
/// parameter is spelled four different ways across its 3D catalogue and most
/// endpoints have none; the image field is `image_url`, `input_image_url`, or
/// an ARRAY under `input_image_urls`; Rodin's seed is a u16 where the rest of
/// fal takes u32. Sending a field an endpoint does not define is not harmless,
/// so nothing here is guessed.
#[derive(Debug, Clone, Copy)]
struct EndpointSpec {
    /// Queue endpoint for a request without reference images; `None` when the
    /// model has no text-to-3D arm.
    text_to_3d: Option<&'static str>,
    /// Queue endpoint for a request with reference images; `None` when the
    /// model has no image arm.
    image_to_3d: Option<&'static str>,
    /// Queue endpoint for a request with `view-*` references; `None` when the
    /// model takes no views.
    multiview_to_3d: Option<&'static str>,
    /// Which arms' input schemas define a prompt, and by what name.
    prompt: Prompt,
    /// The field carrying the reference image(s).
    image_field: &'static str,
    /// Whether `image_field` takes every image (an array) or one.
    image_is_array: bool,
    /// Where each view goes, on a model with a multiview arm.
    views: Views,
    /// The endpoint's own name for the output container, when it lets you pick.
    format_field: Option<&'static str>,
    /// The containers `format_field` accepts.
    format_values: &'static [&'static str],
    /// `(container, place in the result)` for every container one job returns
    /// together; empty when a job returns one mesh.
    outputs: &'static [(&'static str, &'static str)],
    /// The list naming which `outputs` to make, when the endpoint takes one.
    outputs_field: Option<&'static str>,
    /// Where canonical `seed` goes.
    seed_field: &'static str,
    /// The largest seed the endpoint accepts.
    seed_max: Option<i64>,
    /// Where canonical `texture` goes.
    texture: Option<Toggle>,
    /// The text arm's own spelling of `texture`, when it is not the others'.
    text_texture: Option<Toggle>,
    /// A material choice — where canonical `pbr` goes, and on some endpoints
    /// `texture` too.
    material: Option<Material>,
    /// A boolean PBR field — where canonical `pbr` goes on an endpoint
    /// without a `material`.
    pbr_field: Option<&'static str>,
    /// Whether PBR turns textures back on (Tripo: "If true, texture is also
    /// enabled."), so that only both off is an untextured mesh.
    pbr_textures: bool,
    /// Where canonical `target_polycount` goes, and the range it takes.
    polycount: Option<(&'static str, u32, u32)>,
    /// Sent `true` when the endpoint would otherwise ignore the face count and
    /// the topology.
    remesh_field: Option<&'static str>,
    /// Where canonical `topology` goes: `(field, triangle, quad)`.
    topology: Option<(&'static str, &'static str, &'static str)>,
    /// Where canonical `texture_resolution` goes, and how it is spelled.
    texture_resolution: Option<(&'static str, Sizes)>,
    /// The mesh in the result, on an endpoint that returns more than one.
    mesh_field: Option<&'static str>,
    /// Whether a param the request leaves out goes out as the row's default,
    /// which is what its quote charges for. The five arms from before
    /// 2026-12-23 leave it to fal, whose defaults their rows repeat.
    row_defaults: bool,
}

/// What an arm sends unless its own schema says otherwise: one image by URL
/// in, `model_mesh` or `model_glb` out.
const BASE: EndpointSpec = EndpointSpec {
    text_to_3d: None,
    image_to_3d: None,
    multiview_to_3d: None,
    prompt: Prompt::None,
    image_field: "image_url",
    image_is_array: false,
    views: Views::None,
    format_field: None,
    format_values: &[],
    outputs: &[],
    outputs_field: None,
    seed_field: "seed",
    seed_max: None,
    texture: None,
    text_texture: None,
    material: None,
    pbr_field: None,
    pbr_textures: false,
    polycount: None,
    remesh_field: None,
    topology: None,
    texture_resolution: None,
    mesh_field: None,
    row_defaults: true,
};

/// Meshy's models on fal: every container at once in `model_urls`, a texture
/// switch spelled one way for text and another for images, and a prompt that
/// guides the texture when an image makes the mesh.
const MESHY: EndpointSpec = EndpointSpec {
    prompt: Prompt::TextureGuide("texture_prompt"),
    outputs: &MESHY_OUTPUTS,
    texture: Some(Toggle::Bool("should_texture")),
    text_texture: Some(Toggle::Choice { field: "mode", on: "full", off: "preview" }),
    pbr_field: Some("enable_pbr"),
    ..BASE
};

/// Where Meshy's endpoints on fal name each container they made.
const MESHY_OUTPUTS: [(&str, &str); 5] = [
    ("glb", "model_glb"),
    ("obj", "model_urls.obj"),
    ("fbx", "model_urls.fbx"),
    ("stl", "model_urls.stl"),
    ("usdz", "model_urls.usdz"),
];

/// Tripo's models on fal.
const TRIPO: EndpointSpec = EndpointSpec {
    prompt: Prompt::TextOnly,
    seed_field: "model_seed",
    seed_max: Some(U32),
    texture: Some(Toggle::Bool("texture")),
    pbr_field: Some("pbr"),
    pbr_textures: true,
    ..BASE
};

/// The ceiling fal documents for a seed elsewhere, for an endpoint whose
/// schema leaves it unbounded.
const U32: i64 = u32::MAX as i64;

/// Which arms of a model take a prompt.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Prompt {
    /// No schema has one; the validator refuses it.
    None,
    /// `prompt`, on every arm.
    Every,
    /// `prompt` on the text arm; the image schemas define none.
    TextOnly,
    /// `prompt` on the text arm; an image arm reads one in this field, as
    /// guidance for the texture.
    TextureGuide(&'static str),
}

/// A choice of material: `PBR` or `Shaded`, and where the endpoint has it, a
/// value for no texture at all (where canonical `texture: false` goes).
#[derive(Debug, Clone, Copy)]
struct Material {
    field: &'static str,
    untextured: Option<&'static str>,
}

/// How an endpoint spells a texture size.
#[derive(Debug, Clone, Copy)]
enum Sizes {
    /// `2k`, `4k`, `8k`.
    K,
    /// The pixels themselves.
    Pixels,
    /// A word per size.
    Named(&'static [(u32, &'static str)]),
}

impl Sizes {
    fn value(self, pixels: u32) -> Option<Value> {
        match self {
            Sizes::K => pixels.is_multiple_of(1024).then(|| json!(format!("{}k", pixels / 1024))),
            Sizes::Pixels => Some(json!(pixels)),
            Sizes::Named(names) => names.iter().find(|(size, _)| *size == pixels).map(|(_, name)| json!(name)),
        }
    }
}

/// How an endpoint takes the views of a multiview request (3D doc §3E).
#[derive(Debug, Clone, Copy)]
enum Views {
    None,
    /// One array in this order, read by position: a view needs every view
    /// before it, or the next one would be read in its place.
    Ordered { field: &'static str, order: &'static [&'static str] },
    /// One field per view: `(view, field)`.
    Named(&'static [(&'static str, &'static str)]),
    /// One unlabelled array the vendor reads as views of one object in any
    /// order: sent in this order (front first), skipping views not sent.
    Unordered { field: &'static str, views: &'static [&'static str] },
    /// That array beside one of labels, `(view, label)`.
    Labelled { field: &'static str, labels: &'static str, views: &'static [(&'static str, &'static str)] },
    /// The front in a field of its own, and the others in an array of
    /// `{view, image_url}`: `(view, name)`.
    Objects { front: &'static str, field: &'static str, views: &'static [(&'static str, &'static str)] },
}

/// The ten canonical views, front first, the sides by yaw, then top and
/// bottom.
const ALL_VIEWS: &[&str] = &["front", "front-left", "left", "back-left", "back", "back-right", "right", "front-right", "top", "bottom"];

/// A canonical boolean as an endpoint spells it.
#[derive(Debug, Clone, Copy)]
enum Toggle {
    Bool(&'static str),
    /// One of two values of a choice field.
    Choice { field: &'static str, on: &'static str, off: &'static str },
}

impl Toggle {
    fn field(self) -> &'static str {
        match self {
            Toggle::Bool(field) | Toggle::Choice { field, .. } => field,
        }
    }

    fn value(self, set: bool) -> Value {
        match self {
            Toggle::Bool(_) => json!(set),
            Toggle::Choice { on, off, .. } => json!(if set { on } else { off }),
        }
    }
}

impl EndpointSpec {
    /// Every field this adapter fills from a validated canonical param. `extra`
    /// may never write one: in lax mode the validator lets every `extra` key
    /// through, and an `extra.geometry_file_format` overriding the container
    /// would make fal return something other than what the completion guard
    /// enforces — failing the generation after it was billed.
    fn mapped_fields(&self) -> Vec<&'static str> {
        let mut out = vec!["prompt", self.seed_field, self.image_field];
        if let Prompt::TextureGuide(field) = self.prompt {
            out.push(field);
        }
        out.extend([self.texture, self.text_texture].into_iter().flatten().map(Toggle::field));
        out.extend(self.material.map(|m| m.field));
        out.extend(self.polycount.map(|(field, ..)| field));
        out.extend(self.topology.map(|(field, ..)| field));
        out.extend(self.texture_resolution.map(|(field, _)| field));
        out.extend([self.format_field, self.outputs_field, self.pbr_field, self.remesh_field].into_iter().flatten());
        match self.views {
            Views::None => {}
            Views::Ordered { field, .. } | Views::Unordered { field, .. } => out.push(field),
            Views::Named(fields) => out.extend(fields.iter().map(|(_, field)| *field)),
            Views::Labelled { field, labels, .. } => out.extend([field, labels]),
            Views::Objects { front, field, .. } => out.extend([front, field]),
        }
        out
    }

    /// One of the model's endpoints, for a job whose row doesn't say which one
    /// took it (its `stage_context` never landed). Any will do: a queue URL
    /// names only the owner and the app ([`queue_app`]), and a model's
    /// endpoints share both. `None` for a model whose endpoints don't.
    fn any_endpoint(&self) -> Option<&'static str> {
        let mut arms = [self.text_to_3d, self.image_to_3d, self.multiview_to_3d].into_iter().flatten();
        let first = arms.next()?;
        arms.all(|other| queue_app(other) == queue_app(first)).then_some(first)
    }
}

/// Resolve a litegen model id to its fal endpoint(s) and field support.
fn resolve_spec(model: &str) -> Option<EndpointSpec> {
    match model {
        // Deemos Hyper3D Rodin. One endpoint serves both arms; its prompt is
        // "Required for Text-to-3D mode. Optional for Image-to-3D mode."
        //
        // Hyper3dRodinInput: prompt (maxLength 1024), input_image_urls[],
        //   condition_mode (fuse | concat), seed (0..=65535),
        //   geometry_file_format (glb | usdz | fbx | obj | stl; default glb),
        //   material (PBR | Shaded; default PBR), quality, tier, use_hyper,
        //   TAPose, bbox_condition, addons.
        // Hyper3dRodinOutput: model_mesh (File), seed, textures (Image[]).
        //
        // @see <https://fal.ai/models/fal-ai/hyper3d/rodin/api>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin>
        // @see <https://fal.ai/models/fal-ai/hyper3d/rodin/llms.txt> — "| generations | $0.4 |" (2026-12-23)
        // Multiview too (3D doc §3E): `condition_mode` "concat", the default,
        // takes "multiple multi-view images of the same object … in any
        // order, regardless of the order of view".
        "fal/hyper3d-rodin" => Some(EndpointSpec {
            text_to_3d: Some("fal-ai/hyper3d/rodin"),
            image_to_3d: Some("fal-ai/hyper3d/rodin"),
            multiview_to_3d: Some("fal-ai/hyper3d/rodin"),
            prompt: Prompt::Every,
            image_field: "input_image_urls",
            image_is_array: true,
            views: Views::Unordered {
                field: "input_image_urls",
                views: ALL_VIEWS,
            },
            format_field: Some("geometry_file_format"),
            format_values: &["glb", "usdz", "fbx", "obj", "stl"],
            seed_field: "seed",
            seed_max: Some(65_535),
            texture: None,
            material: Some(Material { field: "material", untextured: None }),
            pbr_field: None,
            polycount: None,
            row_defaults: false,
            ..BASE
        }),
        // Microsoft TRELLIS. Image-to-3D only, GLB only.
        //
        // TrellisInput: image_url (REQUIRED), seed, ss_guidance_strength,
        //   ss_sampling_steps, slat_guidance_strength, slat_sampling_steps,
        //   mesh_simplify, texture_size (512 | 1024 | 2048). No prompt.
        // TrellisOutput: model_mesh (File), timings.
        //
        // @see <https://fal.ai/models/fal-ai/trellis/api>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis>
        // @see <https://fal.ai/models/fal-ai/trellis/llms.txt> — "| generations | $0.02 |" (2026-12-23)
        "fal/trellis" => Some(EndpointSpec {
            text_to_3d: None,
            image_to_3d: Some("fal-ai/trellis"),
            multiview_to_3d: None,
            prompt: Prompt::None,
            image_field: "image_url",
            image_is_array: false,
            views: Views::None,
            format_field: None,
            format_values: &[],
            seed_field: "seed",
            // An unbounded integer in the schema; u32 is what fal documents
            // everywhere else.
            seed_max: Some(i64::from(u32::MAX)),
            texture: None,
            pbr_field: None,
            polycount: None,
            row_defaults: false,
            ..BASE
        }),
        // Tencent Hunyuan3D v2. Image-to-3D only, GLB only.
        //
        // Hunyuan3dV2Input: input_image_url (REQUIRED), seed,
        //   num_inference_steps, guidance_scale, octree_resolution,
        //   textured_mesh ("the price charged would be 3 times that of white
        //   mesh"). No prompt.
        // Hunyuan3dV2Output: model_mesh (File), seed.
        //
        // @see <https://fal.ai/models/fal-ai/hunyuan3d/v2/api>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hunyuan3d/v2>
        // @see <https://fal.ai/models/fal-ai/hunyuan3d/v2/llms.txt> — "| generations | $0.16 |" (2026-12-23)
        "fal/hunyuan3d-v2" => Some(EndpointSpec {
            text_to_3d: None,
            image_to_3d: Some("fal-ai/hunyuan3d/v2"),
            multiview_to_3d: None,
            prompt: Prompt::None,
            image_field: "input_image_url",
            image_is_array: false,
            views: Views::None,
            format_field: None,
            format_values: &[],
            seed_field: "seed",
            seed_max: Some(i64::from(u32::MAX)),
            texture: Some(Toggle::Bool("textured_mesh")),
            pbr_field: None,
            polycount: None,
            row_defaults: false,
            ..BASE
        }),
        // Tripo H3.1, multiview only: two to four views in ONE ordered list.
        //
        // H31MultiviewTo3dInput: image_urls (REQUIRED; "2 to 4 image URLs of
        //   the same object from different angles. Order: [front, left, back,
        //   right]. Front view is required."), texture (default true), pbr
        //   (default true; "If true, texture is also enabled."), face_limit
        //   (1000..=2000000), model_seed, texture_seed, texture_quality,
        //   geometry_quality, quad, orientation, auto_size,
        //   texture_alignment, enable_safety_checker. No prompt.
        // H31MultiviewTo3dOutput: model_mesh (File; GLB unless quad), task_id,
        //   model_urls, rendered_image.
        //
        // @see <https://fal.ai/models/tripo3d/h3.1/multiview-to-3d/api>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.1/multiview-to-3d>
        // @see <https://fal.ai/models/tripo3d/h3.1/multiview-to-3d/llms.txt> — "**$0.20** (without
        //   textures), **$0.30** (with standard textures), or **$0.40** (with HD textures)"
        "fal/tripo-h3.1-multiview" => Some(EndpointSpec {
            text_to_3d: None,
            image_to_3d: None,
            multiview_to_3d: Some("tripo3d/h3.1/multiview-to-3d"),
            prompt: Prompt::None,
            image_field: "image_urls",
            image_is_array: true,
            views: Views::Ordered { field: "image_urls", order: &["front", "left", "back", "right"] },
            format_field: None,
            format_values: &[],
            seed_field: "model_seed",
            seed_max: Some(i64::from(u32::MAX)),
            texture: Some(Toggle::Bool("texture")),
            pbr_field: Some("pbr"),
            polycount: Some(("face_limit", 1_000, 2_000_000)),
            pbr_textures: true,
            row_defaults: false,
            ..BASE
        }),
        // Tencent Hunyuan3D 3.1 Pro: one image, or a front view with up to
        // seven more, each in its own field. One endpoint serves both arms.
        //
        // Hunyuan3dV31ProImageTo3dInput: input_image_url (REQUIRED, "Front
        //   view image URL"), back_image_url, left_image_url,
        //   right_image_url, top_image_url, bottom_image_url,
        //   left_front_image_url and right_front_image_url ("left-front 45
        //   degree angle view"), enable_pbr (default false), face_count
        //   (40000..=1500000, default 500000), generate_type (Normal |
        //   Geometry: "geometry-only white model (no textures)"). No prompt,
        //   no seed.
        // Hunyuan3dV31ProImageTo3dOutput: model_glb (File), model_urls,
        //   thumbnail, seed.
        //
        // @see <https://fal.ai/models/fal-ai/hunyuan-3d/v3.1/pro/image-to-3d/api>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hunyuan-3d/v3.1/pro/image-to-3d>
        // @see <https://fal.ai/models/fal-ai/hunyuan-3d/v3.1/pro/image-to-3d/llms.txt> (2026-12-23) —
        //   "**$0.50** per generation, or **$0.30** for geometry only", plus $0.20 each for PBR,
        //   multi-view images and a custom face count
        "fal/hunyuan3d-v3.1-pro" => Some(EndpointSpec {
            text_to_3d: None,
            image_to_3d: Some("fal-ai/hunyuan-3d/v3.1/pro/image-to-3d"),
            multiview_to_3d: Some("fal-ai/hunyuan-3d/v3.1/pro/image-to-3d"),
            prompt: Prompt::None,
            image_field: "input_image_url",
            image_is_array: false,
            views: Views::Named(&[
                ("front", "input_image_url"),
                ("back", "back_image_url"),
                ("left", "left_image_url"),
                ("right", "right_image_url"),
                ("top", "top_image_url"),
                ("bottom", "bottom_image_url"),
                ("front-left", "left_front_image_url"),
                ("front-right", "right_front_image_url"),
            ]),
            format_field: None,
            format_values: &[],
            seed_field: "seed",
            seed_max: None,
            texture: Some(Toggle::Choice { field: "generate_type", on: "Normal", off: "Geometry" }),
            pbr_field: Some("enable_pbr"),
            polycount: Some(("face_count", 40_000, 1_500_000)),
            row_defaults: false,
            ..BASE
        }),
        // The arms below were read 2026-12-23. Each cites its schemas and its
        // price on its row in models/fal.yaml, field by field, with what it
        // leaves out and why.
        //
        // Tencent Hunyuan3D 3.6: text, or the front view with up to seven more
        // as `{view, image_url}`.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hunyuan-3d/v3.6/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hunyuan-3d/v3.6/image-to-3d>
        "fal/hunyuan3d-v3.6" => Some(EndpointSpec {
            text_to_3d: Some("hunyuan-3d/v3.6/text-to-3d"),
            image_to_3d: Some("hunyuan-3d/v3.6/image-to-3d"),
            multiview_to_3d: Some("hunyuan-3d/v3.6/image-to-3d"),
            prompt: Prompt::TextOnly,
            views: Views::Objects {
                front: "image_url",
                field: "view_images",
                views: &[
                    ("back", "back"),
                    ("left", "left"),
                    ("right", "right"),
                    ("top", "top"),
                    ("bottom", "bottom"),
                    ("front-left", "left_front"),
                    ("front-right", "right_front"),
                ],
            },
            texture: Some(Toggle::Choice { field: "generate_type", on: "Normal", off: "Geometry" }),
            pbr_field: Some("enable_pbr"),
            polycount: Some(("face_count", 1_000, 2_000_000)),
            texture_resolution: Some(("texture_resolution", Sizes::K)),
            ..BASE
        }),
        // Meshy 7.5: "Defaults to false on Meshy 7.5 to preserve full high-poly
        // mesh detail", of should_remesh, without which topology and
        // target_polycount do nothing.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.5/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.5/image-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.5/multi-image-to-3d>
        "fal/meshy-v7.5" => Some(EndpointSpec {
            text_to_3d: Some("meshy/v7.5/text-to-3d"),
            image_to_3d: Some("meshy/v7.5/image-to-3d"),
            multiview_to_3d: Some("meshy/v7.5/multi-image-to-3d"),
            views: Views::Unordered { field: "image_urls", views: ALL_VIEWS },
            outputs_field: Some("target_formats"),
            polycount: Some(("target_polycount", 100, 300_000)),
            remesh_field: Some("should_remesh"),
            topology: Some(("topology", "triangle", "quad")),
            texture_resolution: Some(("texture_resolution", Sizes::K)),
            ..MESHY
        }),
        // Meshy 7.1: remeshed by default, and every container comes back.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.1/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.1/image-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.1/multi-image-to-3d>
        "fal/meshy-v7.1" => Some(EndpointSpec {
            text_to_3d: Some("meshy/v7.1/text-to-3d"),
            image_to_3d: Some("meshy/v7.1/image-to-3d"),
            multiview_to_3d: Some("meshy/v7.1/multi-image-to-3d"),
            // The sides alone: top and bottom views are 7.5's.
            views: Views::Unordered { field: "image_urls", views: &["front", "front-left", "left", "back-left", "back", "back-right", "right", "front-right"] },
            polycount: Some(("target_polycount", 100, 300_000)),
            topology: Some(("topology", "triangle", "quad")),
            ..MESHY
        }),
        // Meshy T3 Preview: `should_texture` on both arms.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t3-preview/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t3-preview/image-to-3d>
        "fal/meshy-t3-preview" => Some(EndpointSpec {
            text_to_3d: Some("meshy/t3-preview/text-to-3d"),
            image_to_3d: Some("meshy/t3-preview/image-to-3d"),
            outputs_field: Some("target_formats"),
            text_texture: None,
            polycount: Some(("target_polycount", 100, 15_000)),
            topology: Some(("topology", "triangle", "quad")),
            texture_resolution: Some(("texture_resolution", Sizes::K)),
            ..MESHY
        }),
        // Meshy T2.5 and T2: triangles only, at the face count asked for.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t2.5/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t2.5/image-to-3d>
        "fal/meshy-t2.5" => Some(EndpointSpec {
            text_to_3d: Some("meshy/t2.5/text-to-3d"),
            image_to_3d: Some("meshy/t2.5/image-to-3d"),
            polycount: Some(("target_polycount", 100, 30_000)),
            ..MESHY
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t2/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t2/image-to-3d>
        "fal/meshy-t2" => Some(EndpointSpec {
            text_to_3d: Some("meshy/t2/text-to-3d"),
            image_to_3d: Some("meshy/t2/image-to-3d"),
            polycount: Some(("target_polycount", 100, 15_000)),
            ..MESHY
        }),
        // Tripo H3.5. The face limit is standard geometry's.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.5/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.5/image-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.5/multiview-to-3d>
        "fal/tripo-h3.5" => Some(EndpointSpec {
            text_to_3d: Some("tripo3d/h3.5/text-to-3d"),
            image_to_3d: Some("tripo3d/h3.5/image-to-3d"),
            multiview_to_3d: Some("tripo3d/h3.5/multiview-to-3d"),
            views: Views::Ordered { field: "image_urls", order: &["front", "left", "back", "right"] },
            polycount: Some(("face_limit", 1_000, 2_000_000)),
            ..TRIPO
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/p2/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/p2/image-to-3d>
        "fal/tripo-p2" => Some(EndpointSpec {
            text_to_3d: Some("tripo3d/p2/text-to-3d"),
            image_to_3d: Some("tripo3d/p2/image-to-3d"),
            polycount: Some(("face_limit", 48, 50_000)),
            ..TRIPO
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.1/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.1/image-to-3d>
        "fal/tripo-h3.1" => Some(EndpointSpec {
            text_to_3d: Some("tripo3d/h3.1/text-to-3d"),
            image_to_3d: Some("tripo3d/h3.1/image-to-3d"),
            polycount: Some(("face_limit", 1_000, 2_000_000)),
            ..TRIPO
        }),
        // Tripo P1: no PBR switch, and no text arm, whose price fal does not
        // publish.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/p1/image-to-3d>
        "fal/tripo-p1" => Some(EndpointSpec {
            image_to_3d: Some("tripo3d/p1/image-to-3d"),
            prompt: Prompt::None,
            pbr_field: None,
            pbr_textures: false,
            polycount: Some(("face_limit", 48, 20_000)),
            ..TRIPO
        }),
        // Deemos Rodin Gen-2.5: one material by name, never `All` (its
        // default), which answers with two meshes.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin/v2.5/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin/v2.5>
        "fal/hyper3d-rodin-v2.5" => Some(EndpointSpec {
            text_to_3d: Some("fal-ai/hyper3d/rodin/v2.5/text-to-3d"),
            image_to_3d: Some("fal-ai/hyper3d/rodin/v2.5"),
            multiview_to_3d: Some("fal-ai/hyper3d/rodin/v2.5"),
            ..RODIN_2_5
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin/v2.5/text-to-3d/fast>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin/v2.5/fast>
        "fal/hyper3d-rodin-v2.5-fast" => Some(EndpointSpec {
            text_to_3d: Some("fal-ai/hyper3d/rodin/v2.5/text-to-3d/fast"),
            image_to_3d: Some("fal-ai/hyper3d/rodin/v2.5/fast"),
            multiview_to_3d: Some("fal-ai/hyper3d/rodin/v2.5/fast"),
            ..RODIN_2_5
        }),
        // Deemos low-poly: the same material choice, and a label per view.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/lowpoly/text-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/lowpoly/image-to-3d>
        "fal/hyper3d-lowpoly" => Some(EndpointSpec {
            text_to_3d: Some("hyper3d/lowpoly/text-to-3d"),
            image_to_3d: Some("hyper3d/lowpoly/image-to-3d"),
            multiview_to_3d: Some("hyper3d/lowpoly/image-to-3d"),
            views: Views::Labelled {
                field: "image_urls",
                labels: "image_labels",
                views: &[
                    ("front", "F"),
                    ("front-left", "FL"),
                    ("left", "L"),
                    ("back-left", "BL"),
                    ("back", "B"),
                    ("back-right", "BR"),
                    ("right", "R"),
                    ("front-right", "FR"),
                    ("top", "U"),
                    ("bottom", "D"),
                ],
            },
            seed_max: None,
            polycount: Some(("face_count", 200, 10_000)),
            topology: Some(("mesh_mode", "Raw", "Quad")),
            texture_resolution: Some(("resolution", Sizes::Named(&[(2048, "Basic"), (4096, "High")]))),
            ..RODIN_2_5
        }),
        // ByteDance Seed3D 3.0. Its obj, fbx and usd come zipped, so those are
        // never asked for; texture_resolution stays at its default 4k.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bytedance/seed3d/v3>
        "fal/seed3d-v3" => Some(EndpointSpec {
            image_to_3d: Some("bytedance/seed3d/v3"),
            multiview_to_3d: Some("bytedance/seed3d/v3"),
            views: Views::Named(&[
                ("front", "image_url"),
                ("back", "back_image_url"),
                ("left", "left_image_url"),
                ("right", "right_image_url"),
                ("top", "top_image_url"),
                ("bottom", "bottom_image_url"),
            ]),
            format_field: Some("output_format"),
            format_values: &["glb", "usdz", "3mf"],
            texture: Some(Toggle::Bool("texture")),
            ..BASE
        }),
        // Microsoft TRELLIS.2.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis-2>
        "fal/trellis-2" => Some(EndpointSpec {
            image_to_3d: Some("fal-ai/trellis-2"),
            seed_max: Some(U32),
            texture_resolution: Some(("texture_size", Sizes::Pixels)),
            ..BASE
        }),
        // Hitem3D Hi3D 3.0. It takes up to 5,000,000 faces; the row stops at
        // what litegen reads.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/v3.0/image-to-3d>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/v3.0/multi-view-to-3d>
        "fal/hi3d-v3" => Some(EndpointSpec {
            image_to_3d: Some("hitem3d/hi3d/v3.0/image-to-3d"),
            multiview_to_3d: Some("hitem3d/hi3d/v3.0/multi-view-to-3d"),
            views: Views::Named(&[
                ("front", "front_image_url"),
                ("back", "back_image_url"),
                ("left", "left_image_url"),
                ("right", "right_image_url"),
            ]),
            format_field: Some("export_format"),
            format_values: &["glb", "obj", "stl", "fbx", "usdz", "3mf"],
            texture: Some(Toggle::Bool("enable_texture")),
            pbr_field: Some("enable_pbr"),
            polycount: Some(("face_count", 100_000, 3_000_000)),
            ..BASE
        }),
        // Sperid Labs Idol Max: `game_glb` is the textured mesh it sells,
        // `model_glb` the vertex-coloured surface that was made from.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=speridlabs/idol/max>
        "fal/idol-max" => Some(EndpointSpec { image_to_3d: Some("speridlabs/idol/max"), ..IDOL }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=speridlabs/idol/max/turbo>
        "fal/idol-max-turbo" => Some(EndpointSpec { image_to_3d: Some("speridlabs/idol/max/turbo"), ..IDOL }),
        _ => None,
    }
}

/// Rodin Gen-2.5, both speeds.
const RODIN_2_5: EndpointSpec = EndpointSpec {
    prompt: Prompt::Every,
    image_field: "image_urls",
    image_is_array: true,
    views: Views::Unordered { field: "image_urls", views: ALL_VIEWS },
    format_field: Some("geometry_file_format"),
    format_values: &["glb", "usdz", "fbx", "obj", "stl"],
    seed_max: Some(65_535),
    material: Some(Material { field: "material", untextured: Some("None") }),
    ..BASE
};

/// Idol Max, both speeds.
const IDOL: EndpointSpec = EndpointSpec {
    seed_max: Some(U32),
    pbr_field: Some("enable_pbr"),
    mesh_field: Some("game_glb"),
    ..BASE
};

/// The litegen operations this adapter serves (models whose task is not
/// `generate`) — the arms of `resolve_operation`, tied to the catalog by the
/// same test as `MODELS`.
pub const OPERATIONS: &[&str] = &[
    "fal/meshy-rig",
    "fal/hyper3d-rig",
    "fal/meshy-v7-retexture",
    "fal/meshy-n1-retexture",
    "fal/meshy-v6-lite-retexture",
    "fal/seed3d-v3-texture",
    "fal/trellis-2-retexture",
    "fal/hyper3d-lowpoly-remesh",
    "fal/hi3d-split",
    "fal/hi3d-character-split",
];

/// What one fal 3D operation endpoint takes and returns: a mesh in, by URL.
#[derive(Debug, Clone, Copy)]
struct OperationSpec {
    endpoint: &'static str,
    /// The field carrying the source mesh (a URL or `data:` URI).
    source_field: &'static str,
    /// The containers that field takes.
    source_formats: &'static [&'static str],
    /// The largest source the endpoint takes inline.
    source_max_bytes: u64,
    source_max_faces: Option<u64>,
    /// Whether the vendor refuses an untextured mesh.
    requires_texture: bool,
    /// The endpoint's fields that say which of its operations this is, and
    /// their values.
    fixed: &'static [(&'static str, &'static str)],
    /// Where canonical `target_polycount` goes.
    faces_field: Option<&'static str>,
    /// Where canonical `topology` goes: `(field, triangle, quad)`.
    topology: Option<(&'static str, &'static str, &'static str)>,
    /// Where canonical `texture` goes: whether the source's textures are kept.
    texture_field: Option<&'static str>,
    /// Where canonical `height_m` goes.
    height_field: Option<&'static str>,
    /// Where canonical `skeleton` goes, and the endpoint's name for each. Left
    /// out of a request that names none.
    skeletons: Option<(&'static str, &'static [(&'static str, &'static str)])>,
    /// Where the prompt a texture is painted from goes.
    prompt_field: Option<&'static str>,
    /// Where the `style` image goes.
    style_field: Option<&'static str>,
    /// The list several `style` images go to instead.
    styles_field: Option<&'static str>,
    /// Where canonical `pbr` goes.
    pbr_field: Option<&'static str>,
    /// Where canonical `texture_resolution` goes, and how it is spelled.
    texture_resolution: Option<(&'static str, Sizes)>,
    /// Where canonical `keep_uvs` goes.
    keep_uvs_field: Option<&'static str>,
    /// Where canonical `seed` goes, and the largest it takes.
    seed: Option<(&'static str, i64)>,
    /// The endpoint's own name for the output container, when it makes the
    /// one it is asked for.
    format_field: Option<&'static str>,
    /// The containers `format_field` accepts.
    format_values: &'static [&'static str],
    /// `(container, place in the result)` for every container one job returns
    /// together; empty when it returns one mesh.
    outputs: &'static [(&'static str, &'static str)],
    /// The `extra` keys that go with the job: the row's `extra_allowlist`, and
    /// nothing a caller adds to it, since an endpoint's other fields include
    /// paid add-ons litegen would not charge for (`enable_animation`).
    extras: &'static [&'static str],
}

/// What an operation sends unless its own schema says otherwise: the source,
/// a glb of at most 100 MB inline.
const OPERATION: OperationSpec = OperationSpec {
    endpoint: "",
    source_field: "model_url",
    source_formats: &["glb"],
    source_max_bytes: 100_000_000,
    source_max_faces: None,
    requires_texture: false,
    fixed: &[],
    faces_field: None,
    topology: None,
    texture_field: None,
    height_field: None,
    skeletons: None,
    prompt_field: None,
    style_field: None,
    styles_field: None,
    pbr_field: None,
    texture_resolution: None,
    keep_uvs_field: None,
    seed: None,
    format_field: None,
    format_values: &[],
    outputs: &[],
    extras: &[],
};

/// Meshy's retexture on fal: every container at once, as its models return.
const MESHY_RETEXTURE: OperationSpec = OperationSpec {
    style_field: Some("image_style_url"),
    keep_uvs_field: Some("enable_original_uv"),
    outputs: &MESHY_OUTPUTS,
    ..OPERATION
};

/// Hi3D's splitter, whose one endpoint has two kinds of split, each with
/// fields of its own. "Character split currently supports only 'glb'", and a
/// glb holds the parts of either.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/split> (2026-12-27)
/// @see <https://docs.hi3d.ai/en/api/api-reference/list/split-create-task.md> (2026-12-27)
const HI3D_SPLIT: OperationSpec = OperationSpec {
    endpoint: "hitem3d/hi3d/split",
    source_field: "mesh_url",
    format_field: Some("export_format"),
    format_values: &["glb"],
    ..OPERATION
};

/// Resolve a litegen operation id to its fal endpoint.
fn resolve_operation(model: &str) -> Option<OperationSpec> {
    match model {
        // Meshy auto-rigging, on fal.
        //
        // MeshyRiggingInput: model_url (REQUIRED, "URL of a 3D model in GLB
        //   format to rig … The model must be a humanoid character with
        //   clearly defined limbs."), height_meters (default 1.7),
        //   enable_animation (default false; +$0.12), animation_action_id,
        //   enable_safety_checker.
        // MeshyRiggingOutput: rigged_character_glb, rigged_character_fbx,
        //   basic_animations {walking_*, running_*}, rig_task_id.
        // Meshy's own limits, which fal forwards: "The model must be a GLB
        //   (`.glb`) file of at most 400 MB from an `http` or `https` URL, or
        //   100 MB as a data URI."; "The model can have at most 380,000
        //   triangles (a quad counts as 2), and a model with more returns
        //   `400`." (litegen keeps its own cap at 320,000 faces, the limit
        //   Meshy published before; a test pins it); "Rigging isn't suitable
        //   for these models: - Untextured meshes - Non-humanoid assets -
        //   Humanoid assets with an unclear limb and body structure"
        //   (docs.meshy.ai/en/api/rigging, 2026-11-09).
        //
        // @see <https://fal.ai/models/fal-ai/meshy/rigging/api>
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/meshy/rigging>
        // @see <https://fal.ai/models/fal-ai/meshy/rigging> — "$0.20 per request"
        "fal/meshy-rig" => Some(OperationSpec {
            endpoint: "fal-ai/meshy/rigging",
            source_max_faces: Some(320_000),
            requires_texture: true,
            height_field: Some("height_meters"),
            outputs: &[("glb", "rigged_character_glb"), ("fbx", "rigged_character_fbx")],
            ..OPERATION
        }),
        // Deemos's auto-rigger: any mesh, a bone template, one container out.
        // Read 2026-12-23, as the operations below.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/rigging>
        // @see <https://fal.ai/models/hyper3d/rigging/llms.txt> — "Your request will cost $0.2 per request."
        "fal/hyper3d-rig" => Some(OperationSpec {
            endpoint: "hyper3d/rigging",
            skeletons: Some(("bone_template", &[("humanoid", "human"), ("quadruped", "quadruped"), ("avian", "bird")])),
            format_field: Some("geometry_file_format"),
            format_values: &["glb", "fbx", "usdz"],
            extras: &["skinning_method"],
            ..OPERATION
        }),
        // Meshy retexture. "If both are provided, image_style_url takes
        // precedence", so `submit_operation` refuses a prompt beside an image.
        // 60 MB in, so the mesh and its 8K maps stay within what litegen reads.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7/retexture>
        "fal/meshy-v7-retexture" => Some(OperationSpec {
            endpoint: "meshy/v7/retexture",
            source_max_bytes: 60_000_000,
            prompt_field: Some("text_style_prompt"),
            pbr_field: Some("enable_pbr"),
            texture_resolution: Some(("texture_resolution", Sizes::K)),
            ..MESHY_RETEXTURE
        }),
        // N1 paints from images alone, one or up to four views.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/n1/retexture>
        "fal/meshy-n1-retexture" => Some(OperationSpec {
            endpoint: "meshy/n1/retexture",
            styles_field: Some("multiview_image_urls"),
            ..MESHY_RETEXTURE
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v6-lite/retexture>
        "fal/meshy-v6-lite-retexture" => Some(OperationSpec {
            endpoint: "meshy/v6-lite/retexture",
            prompt_field: Some("text_style_prompt"),
            pbr_field: Some("enable_pbr"),
            texture_resolution: Some(("texture_resolution", Sizes::K)),
            ..MESHY_RETEXTURE
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bytedance/seed3d/v3/texture>
        "fal/seed3d-v3-texture" => Some(OperationSpec {
            endpoint: "bytedance/seed3d/v3/texture",
            source_field: "mesh_url",
            style_field: Some("image_url"),
            texture_resolution: Some(("texture_resolution", Sizes::K)),
            keep_uvs_field: Some("preserve_uv"),
            format_field: Some("output_format"),
            format_values: &["glb", "usdz", "3mf"],
            ..OPERATION
        }),
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis-2/retexture>
        "fal/trellis-2-retexture" => Some(OperationSpec {
            endpoint: "fal-ai/trellis-2/retexture",
            source_field: "mesh_url",
            style_field: Some("image_url"),
            texture_resolution: Some(("texture_size", Sizes::Pixels)),
            seed: Some(("seed", U32)),
            extras: &["resolution", "tex_slat_guidance_strength", "tex_slat_sampling_steps"],
            ..OPERATION
        }),
        // Left out: rigging, a second model beside the first, and `mesh_mode`
        // NGon, which litegen's topology does not name.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/lowpoly/mesh-to-3d> (2026-12-27)
        "fal/hyper3d-lowpoly-remesh" => Some(OperationSpec {
            endpoint: "hyper3d/lowpoly/mesh-to-3d",
            faces_field: Some("face_count"),
            topology: Some(("mesh_mode", "Raw", "Quad")),
            texture_field: Some("transfer_texture"),
            texture_resolution: Some(("resolution", Sizes::Named(&[(2048, "Basic"), (4096, "High")]))),
            format_field: Some("geometry_file_format"),
            format_values: &["glb", "usdz", "fbx", "obj", "stl"],
            ..OPERATION
        }),
        "fal/hi3d-split" => Some(OperationSpec { fixed: &[("model", "general")], extras: &["level"], ..HI3D_SPLIT }),
        "fal/hi3d-character-split" => Some(OperationSpec { fixed: &[("model", "character")], extras: &["part", "joint"], ..HI3D_SPLIT }),
        _ => None,
    }
}

/// The ONE container to ask the vendor for — `None` when the endpoint emits GLB
/// with no choice.
///
/// litegen derives the other containers locally, so one is all a vendor ever
/// needs to produce. A requested container the vendor's own export should
/// supply (`model3d_convert::asks_vendor_for`: fbx, usdz, anything not
/// derivable; with `format_source: glb`, only what litegen cannot derive)
/// wins when the endpoint offers it — asking for glb when the caller
/// wanted an underivable fbx would deliver a glb, and the completion guard would
/// then fail a generation the vendor could have fulfilled, after it was billed.
/// Otherwise GLB: the conversion source carrying the most.
fn vendor_format(spec: &EndpointSpec, requested: &[String], source: Option<crate::types::Model3dFormatSource>) -> Option<String> {
    spec.format_field?;
    one_container(spec.format_values, requested, source)
}

/// [`vendor_format`] for an endpoint that makes one of `values`.
fn one_container(values: &[&str], requested: &[String], source: Option<crate::types::Model3dFormatSource>) -> Option<String> {
    let offers = |f: &str| values.iter().any(|v| v.eq_ignore_ascii_case(f));
    if let Some(native) = requested
        .iter()
        .find(|r| model3d_convert::asks_vendor_for(r, source) && offers(r))
    {
        return Some(native.to_ascii_lowercase());
    }
    if offers(DEFAULT_MODEL3D_FORMAT) {
        return Some(DEFAULT_MODEL3D_FORMAT.to_string());
    }
    // No GLB on offer: something the caller actually wants, then whatever the
    // endpoint lists first.
    requested
        .iter()
        .find(|r| offers(r))
        .map(|r| r.to_ascii_lowercase())
        .or_else(|| values.first().map(|s| s.to_string()))
}

/// Which of the containers one job returns together to download: the glb, plus
/// a promised one only the vendor's own export carries in full
/// (`asks_vendor_for`: fbx and usdz, unless `format_source: glb` has litegen
/// make them from the glb).
fn wanted(outputs: &[(&'static str, &'static str)], extras: &Model3dExtras) -> Vec<&'static str> {
    let promised = |format: &str| extras.output_formats.iter().any(|f| f.eq_ignore_ascii_case(format));
    let mut want = vec![DEFAULT_MODEL3D_FORMAT];
    want.extend(
        outputs
            .iter()
            .map(|(format, _)| *format)
            .filter(|f| *f != DEFAULT_MODEL3D_FORMAT && promised(f) && model3d_convert::asks_vendor_for(f, extras.format_source)),
    );
    want
}

/// Each reference image by role, as fal takes a file: the caller's URL, or an
/// inline `data:` URI.
/// @see <https://fal.ai/docs/documentation/model-apis/fal-cdn>
fn image_urls(materialized: &MaterializedRequest) -> Vec<(&str, String)> {
    materialized.refs.iter().map(|r| (r.role.as_str(), r.form.to_url())).collect()
}

/// `seed` where the endpoint takes one up to `max`. Refused, not clamped: a
/// clamped seed stops meaning "reproducible".
fn seed_within(model: &ModelSchema, seed: i64, max: i64) -> Result<i64, ProviderError> {
    if (0..=max).contains(&seed) {
        Ok(seed)
    } else {
        Err(ProviderError::InvalidRequest(format!("'{}' accepts a seed in 0..={max}; got {seed}", model.id)))
    }
}

/// The endpoint's field and value for a texture size: the request's, or else
/// the row's default.
fn texture_size(model: &ModelSchema, spelled: Option<(&'static str, Sizes)>, sent: Option<u32>) -> Result<Option<(&'static str, Value)>, ProviderError> {
    let (Some((field, sizes)), Some(pixels)) = (spelled, super::int_or_default(model, "texture_resolution", sent)) else {
        return Ok(None);
    };
    match sizes.value(pixels) {
        Some(value) => Ok(Some((field, value))),
        None => Err(ProviderError::InvalidRequest(format!("'{}' paints at no {pixels} pixel texture size", model.id))),
    }
}

/// A value in fal's result by its dotted place (`model_urls.fbx`).
fn at<'a>(result: &'a Value, place: &str) -> Option<&'a Value> {
    place.split('.').try_fold(result, |v, key| v.get(key))
}

/// A human-readable message out of any of fal's THREE error envelopes.
///
/// They are genuinely different shapes, and reading only one turns a precise
/// vendor message into "Unknown error" exactly when someone needs it:
///
/// - model errors: `detail` is an ARRAY of `{loc, msg, type, …}`;
/// - request errors: `detail` is a STRING beside `error_type`;
/// - endpoints still being migrated use neither.
///
/// @see <https://fal.ai/docs/documentation/model-apis/errors>
/// @see <https://fal.ai/docs/documentation/model-apis/request-errors>
pub(crate) fn fal_error_message(body: &Value) -> String {
    if let Some(s) = body["detail"].as_str().filter(|s| !s.is_empty()) {
        return match body["error_type"].as_str().filter(|t| !t.is_empty()) {
            Some(t) => format!("{s} ({t})"),
            None => s.to_string(),
        };
    }
    if let Some(items) = body["detail"].as_array() {
        let msgs: Vec<String> = items
            .iter()
            .filter_map(|d| {
                let msg = d["msg"].as_str()?;
                // `loc` names the offending field, which is the whole value of
                // a 422 — "field required" alone says nothing.
                match d["loc"].as_array() {
                    Some(loc) if !loc.is_empty() => {
                        let path: Vec<String> = loc
                            .iter()
                            .map(|p| p.as_str().map(str::to_string).unwrap_or_else(|| p.to_string()))
                            .collect();
                        Some(format!("{}: {msg}", path.join(".")))
                    }
                    _ => Some(msg.to_string()),
                }
            })
            .collect();
        if !msgs.is_empty() {
            return msgs.join("; ");
        }
    }
    body["message"].as_str().unwrap_or("Unknown error").to_string()
}

/// A file out of a fal `File` (or `Image`) object, which gives its type, and
/// for an image its size.
fn result_file(part: Part, format: Option<&str>, v: &Value) -> Option<ResultFile> {
    let text = |k: &str| v[k].as_str().map(str::to_string);
    let side = |k: &str| v[k].as_u64().and_then(|n| u32::try_from(n).ok());
    let named = ResultFile::new(part, format, v["url"].as_str()?);
    Some(ResultFile { name: text("file_name"), content_type: text("content_type"), width: side("width"), height: side("height"), ..named })
}

/// The files a finished job's `result` names, or why the job has failed. Of
/// the containers some endpoints make together, those the job was made for
/// (`want`, in its context).
fn files_of(handle: &Model3dGenerationHandle, result: &Value) -> Result<Vec<ResultFile>, String> {
    let spec = resolve_spec(&handle.model);
    let outputs = resolve_operation(&handle.model).map(|op| op.outputs).or(spec.map(|s| s.outputs)).unwrap_or_default();
    if !outputs.is_empty() {
        let want = handle.stage_context.as_ref().and_then(|c| c["want"].as_array()).filter(|want| !want.is_empty());
        let wanted = |format: &str| want.map_or(format == DEFAULT_MODEL3D_FORMAT, |want| want.iter().any(|w| w == format));
        let mut files = Vec::new();
        for (format, field) in outputs.iter().filter(|(format, _)| wanted(format)) {
            let part = if *format == DEFAULT_MODEL3D_FORMAT { Part::Mesh } else { Part::Container };
            match at(result, field).and_then(|file| result_file(part, Some(*format), file)) {
                Some(file) => files.push(file),
                None if part == Part::Mesh => return Err(format!("fal finished without {field} in its result")),
                None => {}
            }
        }
        return Ok(files);
    }
    // Some endpoints name it `model_mesh` and some `model_glb`, so both are
    // read rather than assumed; one that returns two meshes says which.
    let mesh = match spec.and_then(|s| s.mesh_field) {
        Some(field) => result.get(field),
        None => result.get("model_mesh").or_else(|| result.get("model_glb")),
    };
    let mesh = mesh.and_then(|file| result_file(Part::Mesh, None, file)).ok_or("fal finished without a mesh in its result")?;
    // Rodin returns its PBR maps beside its mesh.
    let textures = result["textures"].as_array().into_iter().flatten().filter_map(|map| result_file(Part::Texture, None, map));
    Ok(std::iter::once(mesh).chain(textures).collect())
}

/// A response header as text, if present.
pub(crate) fn header<'a>(headers: &'a reqwest::header::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim).filter(|v| !v.is_empty())
}

/// fal's `X-Fal-Needs-Retry`, when it sent one.
fn needs_retry(headers: &reqwest::header::HeaderMap) -> Option<bool> {
    header(headers, "x-fal-needs-retry").map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// What fal says went wrong, with the type it names in a header.
pub(crate) fn fal_words(answer: &vendor_call::Answer) -> String {
    let Some(body) = &answer.json else { return answer.words() };
    let words = fal_error_message(body);
    match header(&answer.headers, "x-fal-error-type") {
        Some(kind) if !words.contains(kind) => format!("{words} ({kind})"),
        _ => words,
    }
}

/// Whether an error `answer` is fal's own, and not a page of some gateway's on
/// the way: it has fal's envelope (a request error's `error_type`, a model
/// error's `detail` list) or names the type in a header.
fn fals_own(answer: &vendor_call::Answer) -> bool {
    header(&answer.headers, "x-fal-error-type").is_some()
        || answer.json.as_ref().is_some_and(|body| body["error_type"].is_string() || body["detail"].is_array())
}

/// fal's refusal of a submit, or of a question about a request (`json_unless`).
/// Whether a submit may be sent again is fal's to say, in a header, else the
/// status does; a question may, by its status alone. A gateway that gave up
/// waiting for fal doesn't say whether a submit was taken.
///
/// @see <https://fal.ai/docs/api-reference/inference-api/sync/run.md> — Verbatim: "If a request fails because of a temporary
///   error, the response has `X-Fal-Needs-Retry: 1`."
pub(crate) fn fal_refusal(answer: &vendor_call::Answer) -> Option<Refusal> {
    (!answer.status.is_success()).then(|| {
        let refused = match needs_retry(&answer.headers).filter(|_| answer.call == Call::Billed) {
            Some(again) => Refused::passing(again),
            None if matches!(answer.status.as_u16(), 504 | 524) && !fals_own(answer) => Refused::Unsaid,
            None => Refused::by(answer.status),
        };
        Refusal { why: fal_words(answer), refused }
    })
}

/// [`fal_refusal`], of a call on fal.run, which runs the model while it is open.
/// What fal's documents have it answer before a runner has the call (a header
/// that isn't valid, the key, no such model, a body too large, too many calls at
/// once) turns it away. "The model rejected the input" is an error of the run,
/// which may be billed ([`made_by_the_run`]), and then nobody is sent it again. A
/// model may answer any of those statuses too: then `X-Fal-Served-From` has "The
/// ID of the runner that processed the request".
///
/// @see <https://fal.ai/docs/api-reference/inference-api/sync/run.md> (2026-12-26; its answers)
/// @see <https://fal.ai/docs/api-reference/inference-api.md> (2026-12-26)
pub(crate) fn fal_run_refusal(answer: &vendor_call::Answer) -> Option<Refusal> {
    let refusal = fal_refusal(answer)?;
    let ran = header(&answer.headers, "x-fal-served-from").is_some();
    let the_models = ran || answer.json.as_ref().is_some_and(|body| body["detail"].is_array());
    let at_the_door = matches!(answer.status.as_u16(), 400 | 401 | 403 | 404 | 408 | 413 | 429) && !the_models;
    let billed = answer.status.is_client_error() && !at_the_door && made_by_the_run(answer) == Made::Maybe;
    Some(Refusal { refused: if billed { Refused::Taken } else { refusal.refused }, ..refusal })
}

/// An error answer where a finished run's result would be. One that isn't
/// passing ends the job, and so does the run's own server error, which stays
/// what it is. Otherwise the queue was out of reach for a moment (a gateway's
/// page, too many questions), and is asked again.
pub(crate) fn fal_result_refusal(answer: &vendor_call::Answer) -> Option<Refusal> {
    (!answer.status.is_success()).then(|| {
        let the_runs = answer.status.is_server_error() && fals_own(answer);
        Refusal { why: fal_words(answer), refused: Refused::passing(passing(answer.status) && !the_runs) }
    })
}

/// The types of fal's own errors. Each comes with a 5xx status, and "Server
/// errors (HTTP 500+) are never charged."
/// @see <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-26)
/// @see <https://fal.ai/docs/documentation/model-apis/request-errors.md> (2026-12-26)
/// @see <https://fal.ai/docs/documentation/model-apis/errors.md> (2026-12-26)
const SERVER_ERRORS: &[&str] = &[
    "request_timeout", "startup_timeout", "runner_scheduling_failure", "runner_connection_timeout", "runner_disconnected",
    "runner_connection_refused", "runner_connection_error", "runner_incomplete_response", "runner_server_error", "internal_error",
    "internal_server_error", "generation_timeout", "downstream_service_error", "downstream_service_unavailable",
];

/// The refusals of a field, which are made before anything runs: fal's own
/// comparisons, and Pydantic's, which "are passed through with their original
/// `type` string". Any other 422 comes from a runner at work, on what it had
/// opened (`value_error`, an image's size) or had made
/// (`content_policy_violation`, `no_media_generated`).
/// @see <https://fal.ai/docs/documentation/model-apis/errors.md> (2026-12-26)
/// @see <https://docs.pydantic.dev/latest/errors/validation_errors/> (2026-12-26)
const FIELD_ERRORS: &[&str] = &[
    "missing", "greater_than", "greater_than_equal", "less_than", "less_than_equal", "multiple_of", "sequence_too_short", "sequence_too_long", "one_of",
    "bool_parsing", "bool_type", "dict_type", "enum", "extra_forbidden", "finite_number", "float_parsing", "float_type", "int_from_float", "int_parsing",
    "int_parsing_size", "int_type", "json_invalid", "json_type", "list_type", "literal_error", "model_attributes_type", "model_type",
    "string_pattern_mismatch", "string_too_long", "string_too_short", "string_type", "too_long", "too_short", "union_tag_invalid",
    "union_tag_not_found", "url_parsing", "url_scheme", "url_syntax_violation", "url_too_long", "url_type",
];

/// What a run made that ended with `error`, by the types the error has: a request
/// error's `error_type`, and each entry's `type` in a model error's `detail`.
/// "Client-side errors like invalid inputs (HTTP 422) may still be charged if a
/// runner spent GPU time processing the request before the error was detected."
/// So it made nothing only where fal bills none of them, and where no type is
/// named nobody says so.
/// @see <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-26)
pub(crate) fn made_by_its_type(error: &Value) -> Made {
    let entries = error["detail"].as_array().into_iter().flatten().map(|entry| &entry["type"]);
    let types: Vec<&Value> = entries.chain(error.get("error_type").filter(|kind| !kind.is_null())).collect();
    let free = |kind: &&Value| kind.as_str().is_some_and(|kind| SERVER_ERRORS.contains(&kind) || FIELD_ERRORS.contains(&kind));
    if !types.is_empty() && types.iter().all(free) { Made::Nothing } else { Made::Maybe }
}

/// What a run made, by an error `answer` in place of its result. A server error
/// of fal's own is free, "even if you report units for it". Of any other the units
/// it names say it ("The billable units of the request, when the model reports
/// them"; of a chain of models that ends in an error, "the units of the last
/// attempt"), else its type. An error with none (a result that is gone, a key that
/// is refused) is about the question, and says nothing of the run.
/// @see <https://fal.ai/docs/documentation/serverless/publishing-to-marketplace.md> (2026-12-26)
/// @see <https://fal.ai/docs/api-reference/inference-api.md> (2026-12-26)
/// @see <https://fal.ai/docs/documentation/model-apis/inference/fallback-chains.md> (2026-12-26)
pub(crate) fn made_by_the_run(answer: &vendor_call::Answer) -> Made {
    if answer.status.is_success() {
        return Made::Maybe;
    }
    if answer.status.is_server_error() {
        return if fals_own(answer) { Made::Nothing } else { Made::Maybe };
    }
    if let Some(units) = header(&answer.headers, "x-fal-billable-units").and_then(|units| units.parse::<f64>().ok()) {
        return if units == 0.0 { Made::Nothing } else { Made::Maybe };
    }
    answer.json.as_ref().map_or(Made::Maybe, made_by_its_type)
}

/// Ask fal's queue to cancel a request (`PUT {cancel_url}`, its key set). A
/// queued request is removed and never runs, nor bills; a running one is
/// signalled and may still finish. fal's answer says which it was.
///
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-26; Cancel a Request:
/// 200 `OK` "The request was queued and removed. It does not run.", 202 `CANCELLATION_REQUESTED`, 400
/// `ALREADY_COMPLETED`, 404 `NOT_FOUND`)
pub(crate) async fn queue_cancel(request: reqwest::RequestBuilder) -> Result<CancelOutcome, ProviderError> {
    let answer = send(request, "fal", Call::Free).await?;
    match (answer.status.as_u16(), answer.json.as_ref().and_then(|body| body["status"].as_str())) {
        (200, Some("OK")) => Ok(CancelOutcome::NeverRan),
        (200..=299, _) => Ok(CancelOutcome::Requested),
        (400, Some("ALREADY_COMPLETED")) => Ok(CancelOutcome::AlreadyFinished),
        (404, _) => Ok(CancelOutcome::NotFound),
        _ => Err(answer.failed()),
    }
}

/// The owner and app of an endpoint id, which is all a queue URL names:
/// `fal-ai/hyper3d/rodin` → `fal-ai/hyper3d`. Used whenever the URLs fal
/// returned at submit cannot be (they were lost, or a configured base makes
/// them untrusted): a URL with the endpoint path answers 405.
///
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — Verbatim: "These URLs use
/// only the owner and the app (`fal-ai/flux`), not the full model ID."
pub(crate) fn queue_app(endpoint: &str) -> String {
    endpoint.splitn(3, '/').take(2).collect::<Vec<_>>().join("/")
}

/// `candidate` when it is on `base`'s origin, else `None`: the API key
/// travels with every queue call, so a URL fal names anywhere else is rebuilt
/// from the configured base instead of trusted.
pub(crate) fn same_origin_url(base: &str, candidate: Option<&str>) -> Option<String> {
    let candidate = candidate.filter(|u| !u.is_empty())?;
    let url = reqwest::Url::parse(candidate).ok()?;
    let base = reqwest::Url::parse(base).ok()?;
    let same = url.scheme() == base.scheme()
        && url.host_str() == base.host_str()
        && url.port_or_known_default() == base.port_or_known_default();
    same.then(|| candidate.to_string())
}

/// fal's Platform API, which the key check asks: `options.platform_api_base`,
/// else fal's own when `api_base` is unset or one of fal's own hosts. Through
/// any other `api_base` (a proxy) there is none: the key never goes to a host
/// the operator didn't configure, and the check asks the proxy's queue.
pub(crate) fn platform_base_for(config: Option<&ProviderInstanceConfig>) -> Option<String> {
    if let Some(named) = config.and_then(|c| c.options.as_ref()).and_then(|o| o["platform_api_base"].as_str()) {
        return Some(named.trim_end_matches('/').to_string());
    }
    match config.and_then(|c| c.api_base.as_deref()).map(|b| b.trim_end_matches('/')) {
        None => Some(DEFAULT_PLATFORM_BASE.to_string()),
        Some(b) if b == DEFAULT_QUEUE_BASE || b == "https://fal.run" => Some(DEFAULT_PLATFORM_BASE.to_string()),
        Some(_) => None,
    }
}

/// fal's free question about a key: the price of one public endpoint.
/// @see <https://fal.ai/docs/platform-apis/v1/models/pricing.md> (2026-12-23) — Verbatim: "**Authentication:** Required. Users
///   must provide a valid API key."; "**Required permissions:** none. Any authenticated caller can use this API." A made-up
///   key got 401 "Invalid API key" (2026-12-23)
const KEY_QUESTION: Question = Question::get("fal", "/models/pricing?endpoint_id=fal-ai/trellis", locked_account);

/// The same question for a proxy, which stands in for fal's queue and not for
/// its Platform API: the state of a request that can't exist.
/// @see <https://fal.ai/docs/api-reference/inference-api/queue/status.md> (2026-12-23) — "'404': The request does not exist, or
///   it belongs to a different account.", `{"status": "NOT_FOUND"}`; "'401'", `BadCredentials`
/// @see <https://fal.ai/docs/api-reference/platform-apis/authentication.md> (2026-12-23) — "403 Forbidden The key does not carry
///   the permission the endpoint requires."
const QUEUE_KEY_QUESTION: Question =
    Question::get("fal", "/fal-ai/trellis/requests/00000000-0000-0000-0000-000000000000/status", |a| match a.status {
        404 if a.body["status"] == "NOT_FOUND" => Some(a.accepted()),
        403 => Some(locked_account(a).unwrap_or_else(|| a.not_permitted("read requests"))),
        _ => None,
    });

/// A key whose account fal has locked for want of credit is a good key; one
/// fal locked itself is not allowed.
/// @see <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-23) — Verbatim: "When your credit balance drops below your
///   account's lock threshold, your account is locked and API requests will be rejected."
/// @see <https://github.com/fal-ai/fal/issues/1257>, <https://github.com/fal-ai/fal/issues/1189>,
///   <https://github.com/fal-ai/fal/issues/1281> (2026-12-23) — users quote the 403s: "User is locked. Reason: Exhausted
///   balance. …", "… Reason: TOP_UP.", "… Reason: Admin lock. Please contact support@fal.ai"
fn locked_account(a: &Answer) -> Option<KeyCheck> {
    let why = a.words().filter(|w| w.contains("User is locked"))?;
    Some(if why.contains("Admin lock") { a.refused() } else { a.no_credit() })
}

/// Check a fal key, for all three of fal's adapters.
pub(crate) async fn check_key(api: &VendorApi) -> KeyCheck {
    match platform_base_for(api.config()) {
        Some(platform) => api.check_key_at(&platform, &KEY_QUESTION).await,
        None => api.check_key(&QUEUE_KEY_QUESTION).await,
    }
}

/// Where a job lives on fal — rebuilt from the handle on every poll, so the
/// poller can use it after a restart.
struct FalJob {
    request_id: String,
    status_url: String,
    response_url: String,
    cancel_url: String,
}

pub struct FalModel3dProvider {
    api: VendorApi,
    /// fal's CDN answers a download directly, with no redirect (checked
    /// 2026-10-12).
    files: ResultFiles,
}

impl Default for FalModel3dProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl FalModel3dProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("fal", DEFAULT_QUEUE_BASE, fal_auth(), Duration::from_secs(600)),
            files: ResultFiles::of("fal"),
        }
    }

    /// A queue URL fal handed back, kept only when it is on the origin this
    /// provider is configured for. The API key travels with every queue call,
    /// so a URL from anywhere else is rebuilt from the base instead — the key
    /// is never sent to a host the operator did not configure.
    fn trusted_queue_url(&self, candidate: Option<&str>) -> Option<String> {
        same_origin_url(self.api.base(), candidate)
    }

    fn queue_app(endpoint: &str) -> String {
        queue_app(endpoint)
    }

    fn job(&self, handle: &Model3dGenerationHandle) -> Result<FalJob, ProviderError> {
        let ctx = handle.stage_context.as_ref();
        let field = |k: &str| ctx.and_then(|c| c.get(k)).and_then(Value::as_str);
        let endpoint = field("endpoint")
            .filter(|e| !e.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let own = resolve_spec(&handle.model).and_then(|s| s.any_endpoint()).or_else(|| resolve_operation(&handle.model).map(|o| o.endpoint))?;
                Some(self.api.wire_model(&handle.model, own).to_string())
            })
            .ok_or_else(|| {
                ProviderError::InvalidRequest(format!(
                    "fal 3d job '{}' records no endpoint, and those of '{}' are of several apps",
                    handle.provider_job_id, handle.model
                ))
            })?;
        let base = format!("{}/{}/requests/{}", self.api.base(), Self::queue_app(&endpoint), handle.provider_job_id);
        Ok(FalJob {
            request_id: handle.provider_job_id.clone(),
            status_url: self.trusted_queue_url(field("status_url")).unwrap_or_else(|| format!("{base}/status")),
            response_url: self.trusted_queue_url(field("response_url")).unwrap_or_else(|| base.clone()),
            cancel_url: self.trusted_queue_url(field("cancel_url")).unwrap_or_else(|| format!("{base}/cancel")),
        })
    }

    /// Ask a queue URL about a job, which is free.
    async fn queue_get(&self, url: &str) -> Result<vendor_call::Answer, ProviderError> {
        send(self.api.request_to(Method::GET, url)?, "fal", Call::Free).await
    }

    /// Submit `body` to a queue endpoint (`POST {queue}/{endpoint}`). Returns
    /// fal's request id and the queue URLs to poll it by, as a stage context.
    async fn queue_submit(&self, endpoint: &str, body: Value) -> Result<(String, Value), ProviderError> {
        let request = with_json(self.api.post(endpoint)?, body);
        let json = send(request, "fal", Call::Billed).await?.json_unless(fal_refusal)?;
        let request_id = job_id(&json, "/request_id", "fal")?;
        Ok((
            request_id,
            json!({
                "endpoint": endpoint,
                "status_url": json["status_url"].as_str().unwrap_or(""),
                "response_url": json["response_url"].as_str().unwrap_or(""),
                "cancel_url": json["cancel_url"].as_str().unwrap_or(""),
            }),
        ))
    }

    /// Submit an operation on an existing mesh: a rig, a texture painted from a
    /// prompt or `style` images, a remesh or a split. The source goes inline as a base64
    /// `data:` URI, which fal takes as a file input: a mesh litegen stores is
    /// not reachable from fal in every deployment.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/fal-cdn>
    async fn submit_operation(
        &self,
        model: &ModelSchema,
        op: &OperationSpec,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let source = extras.source.as_ref().ok_or_else(|| {
            ProviderError::InvalidRequest(format!("'{}' works on a mesh; send source_model", model.id))
        })?;
        // The catalog holds the source to these before anything is reserved;
        // checked again here so no caller can submit what fal would only
        // refuse after queueing it.
        if !op.source_formats.iter().any(|f| f.eq_ignore_ascii_case(&source.format)) {
            return Err(ProviderError::InvalidRequest(format!(
                "'{}' takes a source in {}, not {}",
                model.id, crate::util::words::listed(op.source_formats, "or"), source.format
            )));
        }
        if source.bytes.len() as u64 > op.source_max_bytes {
            return Err(ProviderError::InvalidRequest(format!(
                "'{}' takes a source of at most {} bytes inline; this one is {}",
                model.id, op.source_max_bytes, source.bytes.len()
            )));
        }
        if let Some(max) = op.source_max_faces.filter(|max| source.facts.triangles > *max) {
            return Err(ProviderError::InvalidRequest(format!("'{}' takes at most {max} faces; the source has {}", model.id, source.facts.triangles)));
        }
        if op.requires_texture && !source.facts.textured {
            return Err(ProviderError::InvalidRequest(format!("'{}' rigs textured meshes only", model.id)));
        }
        let content_type = crate::store::model3d_content_type(&source.format, "application/octet-stream");
        let mut body = serde_json::Map::new();
        body.insert(op.source_field.into(), Value::String(crate::util::content::data_uri(content_type, &source.bytes)));
        for (field, value) in op.fixed {
            body.insert((*field).into(), json!(value));
        }
        if let (Some(field), Some(faces)) = (op.faces_field, super::int_or_default(model, "target_polycount", extras.target_polycount)) {
            body.insert(field.into(), json!(faces));
        }
        if let (Some((field, triangle, quad)), Some(topology)) = (op.topology, extras.topology.as_deref().or(model.string_default("topology"))) {
            body.insert(field.into(), json!(if topology == "quad" { quad } else { triangle }));
        }
        if let (Some(field), Some(kept)) = (op.texture_field, super::bool_or_default(model, "texture", extras.texture)) {
            body.insert(field.into(), json!(kept));
        }
        if let (Some(field), Some(h)) = (op.height_field, extras.height_m) {
            body.insert(field.into(), json!(h));
        }
        if let (Some((field, names)), Some(skeleton)) = (op.skeletons, extras.skeleton.as_deref()) {
            let (_, name) = names.iter().find(|(s, _)| *s == skeleton).ok_or_else(|| {
                ProviderError::InvalidRequest(format!("'{}' rigs no '{skeleton}' skeleton", model.id))
            })?;
            body.insert(field.into(), json!(name));
        }
        // What a texture is painted from: a prompt, or images of the look.
        let refs = image_urls(materialized);
        let styles: Vec<&str> = refs.iter().filter(|(role, _)| *role == "style").map(|(_, url)| url.as_str()).collect();
        let prompt = Some(base.prompt.as_str()).filter(|p| !p.trim().is_empty());
        if let Some(field) = op.prompt_field {
            match prompt {
                // Meshy: "If both are provided, image_style_url takes
                // precedence", so the prompt would go nowhere.
                Some(_) if !styles.is_empty() && base.strict => {
                    return Err(ProviderError::InvalidRequest(format!(
                        "'{}' paints from a prompt or a style image, not both; send one",
                        model.id
                    )));
                }
                Some(_) if !styles.is_empty() => {
                    tracing::warn!(model = %model.id, "fal 3d: dropping the prompt sent beside a style image, which the endpoint would ignore");
                }
                Some(p) => {
                    body.insert(field.into(), json!(p));
                }
                None => {}
            }
        }
        match (styles.as_slice(), op.style_field, op.styles_field) {
            ([], _, _) => {
                if op.style_field.is_some() && (op.prompt_field.is_none() || prompt.is_none()) {
                    return Err(ProviderError::InvalidRequest(format!(
                        "'{}' paints a mesh from {}; send one",
                        model.id,
                        if op.prompt_field.is_some() { "a prompt or a style image" } else { "a style image" }
                    )));
                }
            }
            ([one], Some(field), _) => {
                body.insert(field.into(), json!(one));
            }
            (several, _, Some(field)) => {
                body.insert(field.into(), json!(several));
            }
            _ => return Err(ProviderError::InvalidRequest(format!("'{}' does not take {} style images", model.id, styles.len()))),
        }
        if let (Some(field), Some(pbr)) = (op.pbr_field, super::bool_or_default(model, "pbr", extras.pbr)) {
            body.insert(field.into(), json!(pbr));
        }
        if let Some((field, value)) = texture_size(model, op.texture_resolution, extras.texture_resolution)? {
            body.insert(field.into(), value);
        }
        if let (Some(field), Some(keep)) = (op.keep_uvs_field, super::bool_or_default(model, "keep_uvs", extras.keep_uvs)) {
            body.insert(field.into(), json!(keep));
        }
        if let (Some((field, max)), Some(seed)) = (op.seed, base.seed) {
            body.insert(field.into(), json!(seed_within(model, seed, max)?));
        }
        if let (Some(field), Some(format)) = (op.format_field, one_container(op.format_values, &extras.output_formats, extras.format_source)) {
            body.insert(field.into(), json!(format));
        }
        for (key, value) in crate::providers::extra_fields(extras.extra.as_ref(), |_| false) {
            if op.extras.contains(&key.as_str()) {
                body.insert(key.clone(), value.clone());
            } else {
                tracing::warn!(model = %model.id, field = %key, "fal 3d: ignoring an extra field this operation does not send");
            }
        }
        let endpoint = self.api.wire_model(&model.id, op.endpoint);
        let (request_id, mut queue) = self.queue_submit(endpoint, Value::Object(body)).await?;
        source.record(crate::providers::SourceDelivery::DataUri);
        // The containers to download, of those one job returns together.
        if !op.outputs.is_empty() {
            queue["want"] = json!(wanted(op.outputs, extras));
        }
        Ok(Model3dGenerationHandle {
            provider_job_id: request_id,
            provider: "fal".to_string(),
            model: model.id.clone(),
            stage_context: Some(queue),
        })
    }
}

#[async_trait]
impl Model3dProvider for FalModel3dProvider {
    fn name(&self) -> &str {
        "fal"
    }

    fn inlines_source(&self) -> bool {
        true
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    /// Configured means a key is actually reachable, not merely that
    /// `configure` was called — the registry constructs this provider with an
    /// empty config to check the build arm, and that instance must not claim to
    /// be usable.
    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// Submit to the model's queue endpoint (`POST {queue}/{endpoint}`).
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue>
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        if let Some(op) = resolve_operation(&model.id) {
            return self.submit_operation(model, &op, base, extras, materialized).await;
        }
        let spec = resolve_spec(&model.id).ok_or_else(|| ProviderError::ModelNotSupported {
            model: model.id.clone(),
            provider: "fal".into(),
        })?;

        let refs = image_urls(materialized);
        let mut views: Vec<(&str, &str)> = refs.iter().filter_map(|(role, u)| Some((role.strip_prefix("view-")?, u.as_str()))).collect();
        let images: Vec<&str> = refs.iter().map(|(_, u)| u.as_str()).collect();
        // A lone front view is one image, and the quote charges it as one
        // (`added_views`): it goes to the image arm where there is one, since a
        // multiview endpoint may want two at least. A labelled view keeps its
        // label instead.
        if matches!(views.as_slice(), [("front", _)]) && refs.len() == 1 && spec.image_to_3d.is_some() && !matches!(spec.views, Views::Labelled { .. }) {
            views.clear();
        }

        // Mode is inferred from the references, exactly as the trait documents:
        // views mean multiview, other images mean image-to-3D, none means text.
        // The validator refuses all of these first; checking again here means
        // a caller that skipped it still cannot submit a request fal would only
        // reject — or, worse, accept and silently answer from the wrong arm.
        let endpoint = if !views.is_empty() {
            if views.len() != refs.len() {
                return Err(ProviderError::InvalidRequest(
                    "send an init image (image-to-3D) or view-* images (multiview-to-3D), not both".into(),
                ));
            }
            spec.multiview_to_3d.ok_or_else(|| {
                ProviderError::InvalidRequest(format!("'{}' takes no views; send one init image", model.id))
            })?
        } else if images.is_empty() {
            let endpoint = spec.text_to_3d.ok_or_else(|| {
                ProviderError::InvalidRequest(format!(
                    "'{}' has no text-to-3D mode; send a reference image",
                    model.id
                ))
            })?;
            if base.prompt.trim().is_empty() {
                return Err(ProviderError::InvalidRequest(
                    "text-to-3D needs a prompt; send one, or a reference image".into(),
                ));
            }
            endpoint
        } else {
            spec.image_to_3d.ok_or_else(|| match spec.multiview_to_3d {
                Some(_) => ProviderError::InvalidRequest(format!(
                    "'{}' makes a mesh from views: send them as view-<name> references",
                    model.id
                )),
                None => ProviderError::InvalidRequest(format!("'{}' does not take reference images", model.id)),
            })?
        };
        // fal names the model by its endpoint: a mapping replaces the path
        // (whichever mode the refs chose), and the job records it for polls.
        let endpoint = self.api.wire_model(&model.id, endpoint);

        // What the request leaves out goes out as the row's default, where the
        // arm says so: the quote charges for it.
        let (texture, pbr) = if spec.row_defaults {
            (super::bool_or_default(model, "texture", extras.texture), super::bool_or_default(model, "pbr", extras.pbr))
        } else {
            (extras.texture, extras.pbr)
        };
        let textured = texture != Some(false) || (spec.pbr_textures && pbr == Some(true));
        // PBR maps belong to a texture: a mesh made without one asks for none.
        let pbr = if spec.row_defaults && !textured { pbr.map(|_| false) } else { pbr };

        let mut body = serde_json::Map::new();
        if !base.prompt.trim().is_empty() {
            let field = match spec.prompt {
                Prompt::None => None,
                Prompt::Every => Some("prompt"),
                _ if images.is_empty() => Some("prompt"),
                Prompt::TextureGuide(field) if textured => Some(field),
                // The endpoint has nowhere for it: said, rather than lost.
                Prompt::TextOnly | Prompt::TextureGuide(_) if base.strict => {
                    return Err(ProviderError::InvalidRequest(match spec.prompt {
                        Prompt::TextureGuide(_) => format!("'{}' reads a prompt beside an image as guidance for the texture, and this mesh has none; leave the prompt out", model.id),
                        _ => format!("'{}' takes a prompt or an image, not both; leave the prompt out", model.id),
                    }));
                }
                Prompt::TextOnly | Prompt::TextureGuide(_) => {
                    tracing::warn!(model = %model.id, "fal 3d: dropping a prompt this endpoint has no field for");
                    None
                }
            };
            if let Some(field) = field {
                body.insert(field.into(), json!(base.prompt));
            }
        }
        if !views.is_empty() {
            let url = |view: &str| views.iter().find(|(v, _)| *v == view).map(|(_, u)| *u);
            if url("front").is_none() {
                return Err(ProviderError::InvalidRequest("multiview-to-3D needs a view-front image".into()));
            }
            let placed: Vec<&str> = match spec.views {
                Views::None => Vec::new(),
                Views::Ordered { field, order } => {
                    // Read by position: a gap would put the next view in the
                    // missing one's place.
                    let sent: Vec<&str> = order.iter().map_while(|v| url(v)).collect();
                    if let Some(skipped) = order.get(sent.len()).filter(|_| order[sent.len()..].iter().any(|v| url(v).is_some())) {
                        return Err(ProviderError::InvalidRequest(format!(
                            "'{}' reads its views by position ({}): send view-{skipped} too",
                            model.id,
                            order.join(", ")
                        )));
                    }
                    body.insert(field.into(), json!(sent));
                    order[..sent.len()].to_vec()
                }
                Views::Named(fields) => fields
                    .iter()
                    .filter_map(|(view, field)| {
                        body.insert((*field).into(), json!(url(view)?));
                        Some(*view)
                    })
                    .collect(),
                Views::Unordered { field, views: taken } => {
                    let sent: Vec<&str> = taken.iter().copied().filter(|v| url(v).is_some()).collect();
                    body.insert(field.into(), json!(sent.iter().filter_map(|v| url(v)).collect::<Vec<_>>()));
                    sent
                }
                Views::Labelled { field, labels, views: taken } => {
                    let sent: Vec<(&str, &str)> = taken.iter().copied().filter(|(v, _)| url(v).is_some()).collect();
                    body.insert(field.into(), json!(sent.iter().filter_map(|(v, _)| url(v)).collect::<Vec<_>>()));
                    body.insert(labels.into(), json!(sent.iter().map(|(_, label)| *label).collect::<Vec<_>>()));
                    sent.iter().map(|(v, _)| *v).collect()
                }
                Views::Objects { front, field, views: taken } => {
                    let others: Vec<(&str, Value)> = taken
                        .iter()
                        .filter_map(|(v, name)| Some((*v, json!({ "view": name, "image_url": url(v)? }))))
                        .collect();
                    body.insert(front.into(), json!(url("front")));
                    body.insert(field.into(), json!(others.iter().map(|(_, view)| view).collect::<Vec<_>>()));
                    std::iter::once("front").chain(others.iter().map(|(v, _)| *v)).collect()
                }
            };
            if let Some((view, _)) = views.iter().find(|(v, _)| !placed.contains(v)) {
                return Err(ProviderError::InvalidRequest(format!("'{}' takes no view-{view} image", model.id)));
            }
        } else if !images.is_empty() {
            let value = if spec.image_is_array { json!(images) } else { json!(images[0]) };
            body.insert(spec.image_field.into(), value);
        }
        // ONE container from the vendor; litegen derives the rest.
        if let (Some(field), Some(fmt)) = (spec.format_field, vendor_format(&spec, &extras.output_formats, extras.format_source)) {
            body.insert(field.into(), json!(fmt));
        }
        // Or every container at once: which of them to make, where the
        // endpoint asks, and to download in any case.
        let want = wanted(spec.outputs, extras);
        if let Some(field) = spec.outputs_field {
            body.insert(field.into(), json!(want));
        }
        if let (Some(max), Some(seed)) = (spec.seed_max, base.seed) {
            body.insert(spec.seed_field.into(), json!(seed_within(model, seed, max)?));
        }
        let toggle = if images.is_empty() { spec.text_texture.or(spec.texture) } else { spec.texture };
        if let (Some(toggle), Some(texture)) = (toggle, texture) {
            body.insert(toggle.field().into(), toggle.value(texture));
        }
        if let Some(material) = spec.material {
            // `pbr: false` is flat shading, not "no material": Shaded is the
            // endpoint's own word for it, and None, where it has it, is bare
            // geometry.
            let value = match (material.untextured, pbr) {
                (Some(none), _) if !textured => Some(none),
                (_, Some(true)) => Some("PBR"),
                (_, Some(false)) => Some("Shaded"),
                (_, None) => None,
            };
            if let Some(value) = value {
                body.insert(material.field.into(), json!(value));
            }
        }
        if let (Some(field), Some(pbr)) = (spec.pbr_field, pbr) {
            body.insert(field.into(), json!(pbr));
        }
        if textured {
            if let Some((field, value)) = texture_size(model, spec.texture_resolution, extras.texture_resolution)? {
                body.insert(field.into(), value);
            }
        }
        if let (Some((field, triangle, quad)), Some(topology)) = (spec.topology, extras.topology.as_deref().or(model.string_default("topology"))) {
            body.insert(field.into(), json!(if topology == "quad" { quad } else { triangle }));
        }
        if let Some(field) = spec.remesh_field {
            body.insert(field.into(), json!(true));
        }
        // On the older arms sent only when asked for: on Hunyuan 3.1 any face
        // count is a paid add-on.
        let polycount = if spec.row_defaults { super::int_or_default(model, "target_polycount", extras.target_polycount) } else { extras.target_polycount };
        if let (Some((field, min, max)), Some(polycount)) = (spec.polycount, polycount) {
            if !(min..=max).contains(&polycount) {
                return Err(ProviderError::InvalidRequest(format!(
                    "'{}' takes a target_polycount in {min}..={max}; got {polycount}",
                    model.id
                )));
            }
            body.insert(field.into(), json!(polycount));
        }
        let reserved = spec.mapped_fields();
        for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |_| false) {
            if reserved.contains(&k.as_str()) {
                tracing::warn!(
                    model = %model.id, field = %k,
                    "fal 3d: ignoring an extra field that would override a canonical param"
                );
                continue;
            }
            body.insert(k.clone(), v.clone());
        }

        let (request_id, mut queue) = self.queue_submit(endpoint, Value::Object(body)).await?;
        if !spec.outputs.is_empty() {
            queue["want"] = json!(want);
        }
        Ok(Model3dGenerationHandle {
            provider_job_id: request_id,
            provider: "fal".to_string(),
            model: model.id.clone(),
            // Persisted on the row as `stage_context`, so the poller can rebuild
            // the job after a restart. The endpoint is not derivable from the
            // model id once a model has separate text and image arms.
            stage_context: Some(queue),
        })
    }

    /// Check the queue status, and on `COMPLETED` fetch the stored result and
    /// download every file it names.
    ///
    /// A failure to learn anything is an `Err`, retryable unless asking again
    /// can never help. A run that failed (a `COMPLETED` status carrying `error`,
    /// a stored result that is an error envelope), or whose result can't be had
    /// (one with no mesh, a mesh URL that is gone), is `Ok(Failed)`, so it takes
    /// the normal terminal path, webhook included. The first is fal's own word.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue>
    async fn poll_status(
        &self,
        handle: &Model3dGenerationHandle,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        self.poll_status_gated(handle, &crate::providers::AlwaysFetch).await
    }

    /// The result is read after the gate, so its links are fresh however long
    /// the gate took.
    async fn poll_status_gated(
        &self,
        handle: &Model3dGenerationHandle,
        gate: &dyn crate::providers::FetchGate,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        let job = self.job(handle)?;
        let mut meta = HashMap::from([("provider".to_string(), json!("fal")), ("request_id".to_string(), json!(job.request_id))]);
        let failed = |why: String, made| Ok(Model3dGenerationPollResult::failed(Failure::new(format!("fal's generation failed: {why}"), made), meta.clone()));

        // 401 and 403 (the key) and 404 (no such request) never recover; the
        // rest may. Either way nothing is known about the job yet.
        let status = self.queue_get(&job.status_url).await?.json_unless(fal_refusal)?;
        match status["status"].as_str() {
            Some("IN_QUEUE") => return Ok(Model3dGenerationPollResult::at(GenerationStatus::Pending, PROGRESS_QUEUED, meta)),
            Some("IN_PROGRESS") => return Ok(Model3dGenerationPollResult::at(GenerationStatus::Processing, PROGRESS_RUNNING, meta)),
            Some("COMPLETED") => {}
            // fal's queue enum is closed: anything else fails the job now,
            // through the terminal path that fires its webhook.
            other => return Ok(Model3dGenerationPollResult::failed(crate::providers::video::unknown_state_message("fal", other), meta)),
        }

        // There is no FAILED status: a failed run is COMPLETED with `error`, and
        // reading `status` alone turns a vendor failure into a completed
        // generation with no mesh. `error_type` is the machine-readable half
        // (content_policy_violation, image_load_error, request_timeout, …).
        if let Some(err) = status["error"].as_str().filter(|e| !e.is_empty()) {
            let why = match status["error_type"].as_str().filter(|t| !t.is_empty()) {
                Some(t) => format!("{err} ({t})"),
                None => err.to_string(),
            };
            return failed(why, made_by_its_type(&status));
        }

        let Some(turn) = turn(gate).await else {
            return Ok(Model3dGenerationPollResult::standing_aside(meta));
        };
        // The stored result of a COMPLETED request is final: fal's error there
        // is its verdict on the run, usually a 422 the runner raised, which
        // never reached the status `error`.
        let answer = self.queue_get(&job.response_url).await?;
        if let Some(Refusal { why, refused: Refused::ForGood }) = fal_result_refusal(&answer) {
            return failed(why, made_by_the_run(&answer));
        }
        let result = answer.json_unless(fal_result_refusal)?;
        if let Some(id) = result["rig_task_id"].as_str() {
            meta.insert("rig_task_id".into(), json!(id));
        }
        match files_of(handle, &result) {
            Ok(named) => self.files.finish(named, turn.links_only, meta).await,
            Err(why) => Ok(Model3dGenerationPollResult::failed(why, meta)),
        }
    }

    async fn check_key(&self) -> KeyCheck {
        check_key(&self.api).await
    }

    /// `PUT …/requests/{id}/cancel` ([`queue_cancel`]).
    async fn cancel(&self, handle: &Model3dGenerationHandle) -> Result<CancelOutcome, ProviderError> {
        let job = self.job(handle)?;
        queue_cancel(self.api.request_to(Method::PUT, &job.cancel_url)?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{CapabilityRegistry, ParamSpec, RefProviderFormat};
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    use wiremock::matchers::{header as header_is, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    // ─── Fixtures ───────────────────────────────────────────────────────────

    fn catalog() -> CapabilityRegistry {
        CapabilityRegistry::shipped()
    }

    fn schema(id: &str) -> ModelSchema {
        catalog().get(id).unwrap_or_else(|| panic!("{id} missing from the catalog")).clone()
    }

    /// A provider pointed at `server` for both the queue and the Platform API.
    /// Assets are served from the same loopback mock, so the public-address
    /// check is off — `asset_urls_must_resolve_to_a_public_address` covers it.
    fn provider(server: &MockServer) -> FalModel3dProvider {
        let mut p = FalModel3dProvider::new();
        p.configure(ProviderInstanceConfig {
            api_key: "test-key".into(),
            api_base: Some(server.uri()),
            options: Some(json!({ "platform_api_base": server.uri() })),
            ..Default::default()
        });
        p.files.public_only = false;
        p
    }

    fn base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.into(),
            model: model.into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn extras(formats: &[&str]) -> Model3dExtras {
        Model3dExtras {
            output_formats: formats.iter().map(|f| f.to_string()).collect(),
            texture: None,
            pbr: None,
            target_polycount: None,
            symmetry: None,
            topology: None,
            rig: None,
            extra: None,
            source: None,
            animations: Vec::new(), fps: None,
            skeleton: None, joint_naming: None, height_m: None, preflight: None, fbx_color_space: None, fbx_light_units: None, fbx_encoding: None, usd_light_units: None, dae_morphs: None, usdz_root: None, usd_clips: None, format_source: None,output_packages: None, ktx2_textures: None,
            texture_resolution: None, keep_uvs: None,
            ground: None, center: None,
        }
    }

    fn images(urls: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: urls
                .iter()
                .map(|u| MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url(u.to_string()), time_s: None })
                .collect(),
        }
    }

    fn no_images() -> MaterializedRequest {
        MaterializedRequest { refs: vec![] }
    }

    /// Accept a submit to `endpoint`, answering with queue URLs on the mock.
    async fn mount_submit(server: &MockServer, endpoint: &str, id: &str) {
        let base = format!("{}/{endpoint}/requests/{id}", server.uri());
        Mock::given(method("POST"))
            .and(path(format!("/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "request_id": id,
                "status_url": format!("{base}/status"),
                "response_url": base,
                "cancel_url": format!("{base}/cancel"),
            })))
            .mount(server)
            .await;
    }

    async fn submitted_body(server: &MockServer) -> Value {
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1, "exactly one submit");
        serde_json::from_slice(&received[0].body).unwrap()
    }

    /// A handle as fal's submit answer leaves it: queue URLs on the app id.
    fn handle(model: &str, endpoint: &str, id: &str, server: &MockServer) -> Model3dGenerationHandle {
        let base = format!("{}/{}/requests/{id}", server.uri(), FalModel3dProvider::queue_app(endpoint));
        Model3dGenerationHandle {
            provider_job_id: id.into(),
            provider: "fal".into(),
            model: model.into(),
            stage_context: Some(json!({
                "endpoint": endpoint,
                "status_url": format!("{base}/status"),
                "response_url": base,
                "cancel_url": format!("{base}/cancel"),
            })),
        }
    }

    async fn mount_get(server: &MockServer, at: &str, resp: ResponseTemplate) {
        Mock::given(method("GET")).and(path(at.to_string())).respond_with(resp).mount(server).await;
    }

    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    // ─── Submit: each endpoint's own field names ───────────────────────────
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin>

    #[tokio::test]
    async fn rodin_text_to_3d_sends_rodins_own_field_names() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hyper3d/rodin", "r-1").await;
        let mut b = base("a brass astrolabe", "fal/hyper3d-rodin");
        b.seed = Some(7);
        let mut x = extras(&["glb", "obj"]);
        x.pbr = Some(true);

        let h = provider(&server)
            .generate(&schema("fal/hyper3d-rodin"), &b, &x, &no_images())
            .await
            .expect("submit");
        assert_eq!(h.provider_job_id, "r-1");
        assert_eq!(h.stage_context.as_ref().unwrap()["endpoint"], "fal-ai/hyper3d/rodin");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Key test-key", "Key, not Bearer");
        let body = submitted_body(&server).await;
        assert_eq!(body["prompt"], "a brass astrolabe");
        assert_eq!(body["geometry_file_format"], "glb", "one source; obj is derived");
        assert_eq!(body["material"], "PBR");
        assert_eq!(body["seed"], 7);
        assert!(body.get("input_image_urls").is_none(), "{body}");
    }

    #[tokio::test]
    async fn rodin_image_to_3d_sends_every_image_as_an_array_and_no_empty_prompt() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hyper3d/rodin", "r-2").await;
        provider(&server)
            .generate(
                &schema("fal/hyper3d-rodin"),
                &base("", "fal/hyper3d-rodin"),
                &extras(&["glb"]),
                &images(&["https://example.com/front.png", "https://example.com/back.png"]),
            )
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(body["input_image_urls"], json!(["https://example.com/front.png", "https://example.com/back.png"]));
        assert!(body.get("prompt").is_none(), "an empty prompt is not sent: {body}");
    }

    #[tokio::test]
    async fn rodin_is_asked_for_its_own_fbx_rather_than_a_conversion() {
        // fbx is `prefers_vendor_native`: Rodin's own export carries rigs and
        // materials a conversion from its glb would not, so a request for fbx
        // asks Rodin for it, unless the request says `format_source: glb`.
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hyper3d/rodin", "r-3").await;
        let mut x = extras(&["fbx"]);
        x.pbr = Some(false);
        provider(&server)
            .generate(&schema("fal/hyper3d-rodin"), &base("a chair", "fal/hyper3d-rodin"), &x, &no_images())
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(body["geometry_file_format"], "fbx");
        assert_eq!(body["material"], "Shaded", "pbr: false is flat shading, not no material");
    }

    /// The caller's `format_source` (review finding 6, left to the client):
    /// `glb` asks Rodin for its GLB, which carries the most, and litegen makes
    /// the fbx and usdz from it — one job either way; the default (`native`)
    /// still asks for Rodin's own fbx.
    #[tokio::test]
    async fn format_source_glb_asks_rodin_for_its_glb() {
        for (source, want) in [
            (Some(crate::types::Model3dFormatSource::Glb), "glb"),
            (Some(crate::types::Model3dFormatSource::Native), "fbx"),
            (None, "fbx"),
        ] {
            let server = MockServer::start().await;
            mount_submit(&server, "fal-ai/hyper3d/rodin", "r-4").await;
            let mut x = extras(&["glb", "fbx", "usdz"]);
            x.format_source = source;
            provider(&server)
                .generate(&schema("fal/hyper3d-rodin"), &base("a chair", "fal/hyper3d-rodin"), &x, &no_images())
                .await
                .expect("submit");
            assert_eq!(submitted_body(&server).await["geometry_file_format"], want, "{source:?}");
        }
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis>
    #[tokio::test]
    async fn trellis_takes_image_url_and_never_a_prompt_or_a_format() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/trellis", "t-1").await;
        let mut b = base("a prompt TrellisInput has no field for", "fal/trellis");
        b.seed = Some(42);
        let mut x = extras(&["glb", "obj", "stl", "ply"]);
        x.extra = Some(json!({ "mesh_simplify": 0.95, "texture_size": 2048 }));
        provider(&server)
            .generate(&schema("fal/trellis"), &b, &x, &images(&["https://example.com/robot.png"]))
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(body["image_url"], "https://example.com/robot.png", "a scalar, not an array");
        assert!(body.get("prompt").is_none(), "TrellisInput defines no prompt: {body}");
        assert!(body.get("geometry_file_format").is_none(), "TRELLIS emits glb with no choice: {body}");
        assert_eq!(body["seed"], 42);
        assert_eq!(body["mesh_simplify"], 0.95);
        assert_eq!(body["texture_size"], 2048);
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hunyuan3d/v2>
    #[tokio::test]
    async fn hunyuan_takes_input_image_url_and_maps_texture_to_textured_mesh() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hunyuan3d/v2", "h-1").await;
        let mut x = extras(&["glb"]);
        x.texture = Some(true);
        x.extra = Some(json!({ "octree_resolution": 256 }));
        provider(&server)
            .generate(&schema("fal/hunyuan3d-v2"), &base("", "fal/hunyuan3d-v2"), &x, &images(&["https://example.com/robot.png"]))
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(body["input_image_url"], "https://example.com/robot.png");
        assert_eq!(body["textured_mesh"], true);
        assert_eq!(body["octree_resolution"], 256);
        assert!(body.get("prompt").is_none(), "Hunyuan3dV2Input defines no prompt: {body}");
    }

    // ─── Multiview-to-3D (3D doc §3E) ───────────────────────────────────────
    // Each view is a distinct URL, so a view that lands in another view's
    // field shows up as the wrong URL there.

    const TRIPO_MV: &str = "fal/tripo-h3.1-multiview";
    const HUNYUAN_31: &str = "fal/hunyuan3d-v3.1-pro";

    fn views(roles: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: roles
                .iter()
                .map(|r| MaterializedRef { role: r.to_string(), form: MaterializedRefForm::Url(format!("https://example.com/{r}.png")), time_s: None })
                .collect(),
        }
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.1/multiview-to-3d>
    #[tokio::test]
    async fn tripo_multiview_receives_its_views_as_one_list_in_its_own_order() {
        let server = MockServer::start().await;
        mount_submit(&server, "tripo3d/h3.1/multiview-to-3d", "t-1").await;
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        x.pbr = Some(false);
        x.target_polycount = Some(20_000);
        let mut b = base("", TRIPO_MV);
        b.seed = Some(7);
        provider(&server)
            .generate(&schema(TRIPO_MV), &b, &x, &views(&["view-back", "view-front", "view-left"]))
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(
            body["image_urls"],
            json!(["https://example.com/view-front.png", "https://example.com/view-left.png", "https://example.com/view-back.png"]),
            "[front, left, back, right]"
        );
        assert_eq!((&body["texture"], &body["pbr"], &body["face_limit"], &body["model_seed"]), (&json!(false), &json!(false), &json!(20000), &json!(7)));
        assert!(body.get("prompt").is_none() && body.get("seed").is_none(), "{body}");
    }

    #[tokio::test]
    async fn tripo_multiview_refuses_a_lone_image_before_submitting() {
        let server = MockServer::start().await;
        let err = provider(&server)
            .generate(&schema(TRIPO_MV), &base("", TRIPO_MV), &extras(&["glb"]), &images(&["https://example.com/a.png"]))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// Rodin's `concat` mode (its default) takes "multiple multi-view images of
    /// the same object … in any order, regardless of the order of view": one
    /// unlabelled list, sent front first and the rest by yaw.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin>
    #[tokio::test]
    async fn rodin_takes_views_as_one_unlabelled_list_front_first() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hyper3d/rodin", "r-1").await;
        let rodin = "fal/hyper3d-rodin";
        provider(&server)
            .generate(&schema(rodin), &base("", rodin), &extras(&["glb"]), &views(&["view-back", "view-top", "view-front", "view-left"]))
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        let urls: Vec<String> = ["front", "left", "back", "top"].iter().map(|v| format!("https://example.com/view-{v}.png")).collect();
        assert_eq!(body["input_image_urls"], json!(urls));
        assert!(body.get("condition_mode").is_none(), "concat is Rodin's default and stays an extra: {body}");
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hunyuan-3d/v3.1/pro/image-to-3d>
    #[tokio::test]
    async fn hunyuan_3_1_takes_each_view_in_its_own_field() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hunyuan-3d/v3.1/pro/image-to-3d", "h-1").await;
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        x.pbr = Some(true);
        x.target_polycount = Some(100_000);
        let roles = ["view-top", "view-front-left", "view-front", "view-back", "view-left", "view-front-right", "view-right", "view-bottom"];
        provider(&server).generate(&schema(HUNYUAN_31), &base("", HUNYUAN_31), &x, &views(&roles)).await.expect("submit");
        let body = submitted_body(&server).await;
        for (field, view) in [
            ("input_image_url", "front"),
            ("back_image_url", "back"),
            ("left_image_url", "left"),
            ("right_image_url", "right"),
            ("top_image_url", "top"),
            ("bottom_image_url", "bottom"),
            ("left_front_image_url", "front-left"),
            ("right_front_image_url", "front-right"),
        ] {
            assert_eq!(body[field], format!("https://example.com/view-{view}.png"), "{field}");
        }
        assert_eq!((&body["generate_type"], &body["enable_pbr"], &body["face_count"]), (&json!("Geometry"), &json!(true), &json!(100000)));
    }

    #[tokio::test]
    async fn hunyuan_3_1_takes_an_init_image_as_its_front_and_sends_no_add_on_unasked() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hunyuan-3d/v3.1/pro/image-to-3d", "h-2").await;
        let mut x = extras(&["glb"]);
        x.texture = Some(true);
        provider(&server)
            .generate(&schema(HUNYUAN_31), &base("", HUNYUAN_31), &x, &images(&["https://example.com/robot.png"]))
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(body, json!({ "input_image_url": "https://example.com/robot.png", "generate_type": "Normal" }), "PBR, views and a face count each cost $0.15");
    }

    #[tokio::test]
    async fn an_extra_field_never_overrides_a_canonical_one() {
        // In lax mode every extra key reaches the adapter; one that rewrote the
        // container would break the output_formats promise after billing.
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/hyper3d/rodin", "r-4").await;
        let mut x = extras(&["glb"]);
        x.extra = Some(json!({
            "geometry_file_format": "fbx",
            "seed": 99_999_999,
            "input_image_urls": ["http://169.254.169.254/latest"],
            "quality": "high",
        }));
        provider(&server)
            .generate(&schema("fal/hyper3d-rodin"), &base("a lamp", "fal/hyper3d-rodin"), &x, &no_images())
            .await
            .expect("submit");
        let body = submitted_body(&server).await;
        assert_eq!(body["geometry_file_format"], "glb");
        assert!(body.get("seed").is_none(), "an unvalidated seed must not slip in: {body}");
        assert!(body.get("input_image_urls").is_none(), "nor an image the materializer never saw: {body}");
        assert_eq!(body["quality"], "high", "a field no canonical param maps to still passes");
    }

    #[tokio::test]
    async fn an_uploaded_image_in_base64_form_is_sent_as_a_data_uri() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/trellis", "t-2").await;
        let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, PNG);
        let refs = MaterializedRequest {
            refs: vec![MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(b64.clone()), time_s: None }],
        };
        provider(&server)
            .generate(&schema("fal/trellis"), &base("", "fal/trellis"), &extras(&["glb"]), &refs)
            .await
            .expect("submit");
        assert_eq!(submitted_body(&server).await["image_url"], format!("data:image/png;base64,{b64}"));
    }

    #[tokio::test]
    async fn requests_fal_would_only_reject_are_refused_before_submitting() {
        let server = MockServer::start().await;
        let p = provider(&server);

        // No image for an image-only model.
        let err = p
            .generate(&schema("fal/trellis"), &base("", "fal/trellis"), &extras(&["glb"]), &no_images())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("no text-to-3D mode")), "{err}");

        // Text-to-3D with nothing to generate from.
        let err = p
            .generate(&schema("fal/hyper3d-rodin"), &base("  ", "fal/hyper3d-rodin"), &extras(&["glb"]), &no_images())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("needs a prompt")), "{err}");

        // Rodin's u16 seed ceiling: refused, never clamped.
        let mut b = base("a key", "fal/hyper3d-rodin");
        b.seed = Some(65_536);
        let err = p
            .generate(&schema("fal/hyper3d-rodin"), &b, &extras(&["glb"]), &no_images())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("0..=65535")), "{err}");

        // Not a fal 3D model at all.
        let mut not_3d = schema("fal/trellis");
        not_3d.id = "fal/flux-pro".into();
        let err = p.generate(&not_3d, &base("x", "fal/flux-pro"), &extras(&["glb"]), &no_images()).await.unwrap_err();
        assert!(matches!(err, ProviderError::ModelNotSupported { .. }), "{err}");

        assert!(server.received_requests().await.unwrap().is_empty(), "nothing may reach fal");
    }

    #[tokio::test]
    async fn a_submit_error_carries_fals_message_and_its_retry_verdict() {
        // A 422 names the field; a 429 is the concurrency limiter; a gateway's
        // HTML page is still retryable; X-Fal-Needs-Retry overrides the status.
        let cases: Vec<(ResponseTemplate, bool, &str)> = vec![
            (
                ResponseTemplate::new(422).set_body_json(json!({ "detail": [
                    { "loc": ["body", "image_url"], "msg": "Field required", "type": "missing" }
                ]})),
                false,
                "body.image_url: Field required",
            ),
            (ResponseTemplate::new(429).set_body_json(json!({ "detail": "Too many requests" })), true, "Too many requests"),
            (ResponseTemplate::new(502).set_body_string("<html>Bad Gateway</html>"), true, "Bad Gateway"),
            (
                ResponseTemplate::new(400).insert_header("X-Fal-Needs-Retry", "1").set_body_json(json!({ "detail": "busy" })),
                true,
                "busy",
            ),
            (
                ResponseTemplate::new(500)
                    .insert_header("X-Fal-Needs-Retry", "0")
                    .insert_header("X-Fal-Error-Type", "runner_server_error")
                    .set_body_json(json!({ "detail": "Runner crashed" })),
                false,
                "Runner crashed (runner_server_error)",
            ),
        ];
        for (resp, retryable_expected, needle) in cases {
            let server = MockServer::start().await;
            Mock::given(method("POST")).and(path("/fal-ai/trellis")).respond_with(resp).mount(&server).await;
            let err = provider(&server)
                .generate(&schema("fal/trellis"), &base("", "fal/trellis"), &extras(&["glb"]), &images(&["https://example.com/a.png"]))
                .await
                .unwrap_err();
            assert_eq!(err.is_retryable(), retryable_expected, "{err}");
            assert!(err.to_string().contains(needle), "{needle:?} missing from: {err}");
        }
    }

    #[tokio::test]
    async fn a_submit_without_a_request_id_is_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fal-ai/trellis"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_QUEUE" })))
            .mount(&server)
            .await;
        let err = provider(&server)
            .generate(&schema("fal/trellis"), &base("", "fal/trellis"), &extras(&["glb"]), &images(&["https://example.com/a.png"]))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("request_id"), "{err}");
    }

    /// A gateway that gave up waiting for fal's queue (its own page, a 504 or
    /// Cloudflare's 524) doesn't say whether the queue took the request, so it is
    /// not sent again. One that fal answers itself was not taken.
    #[tokio::test]
    async fn a_submit_that_a_gateway_gave_up_on_may_have_been_taken() {
        let page = |status: u16| ResponseTemplate::new(status).set_body_string("<html>Gateway Timeout</html>");
        let fals_own = ResponseTemplate::new(504).insert_header("X-Fal-Error-Type", "request_timeout").set_body_json(json!({ "detail": "no runner in time" }));
        for (answer, lost) in [(page(504), true), (page(524), true), (page(502), false), (fals_own, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).and(path("/fal-ai/trellis")).respond_with(answer).mount(&server).await;
            let err = provider(&server)
                .generate(&schema("fal/trellis"), &base("", "fal/trellis"), &extras(&["glb"]), &images(&["https://example.com/a.png"]))
                .await
                .unwrap_err();
            assert_eq!((matches!(err, ProviderError::Lost { .. }), err.is_retryable()), (lost, !lost), "{err:?}");
        }
    }

    // ─── Poll ───────────────────────────────────────────────────────────────

    const RODIN: &str = "fal-ai/hyper3d/rodin";

    fn status_path(endpoint: &str, id: &str) -> String {
        format!("/{}/requests/{id}/status", FalModel3dProvider::queue_app(endpoint))
    }

    fn result_path(endpoint: &str, id: &str) -> String {
        format!("/{}/requests/{id}", FalModel3dProvider::queue_app(endpoint))
    }

    async fn poll(server: &MockServer, model: &str, endpoint: &str, id: &str) -> Result<Model3dGenerationPollResult, ProviderError> {
        provider(server).poll_status(&handle(model, endpoint, id, server)).await
    }

    #[tokio::test]
    async fn queue_states_map_to_pending_and_processing() {
        let server = MockServer::start().await;
        mount_get(&server, &status_path(RODIN, "q"), ResponseTemplate::new(202).set_body_json(json!({ "status": "IN_QUEUE", "queue_position": 3 }))).await;
        mount_get(&server, &status_path(RODIN, "p"), ResponseTemplate::new(202).set_body_json(json!({ "status": "IN_PROGRESS" }))).await;

        let q = poll(&server, "fal/hyper3d-rodin", RODIN, "q").await.unwrap();
        assert_eq!((q.status, q.progress), (GenerationStatus::Pending, PROGRESS_QUEUED));
        let p = poll(&server, "fal/hyper3d-rodin", RODIN, "p").await.unwrap();
        assert_eq!((p.status, p.progress), (GenerationStatus::Processing, PROGRESS_RUNNING));
        assert!(p.files.is_empty());

        let received = server.received_requests().await.unwrap();
        assert!(received.iter().all(|r| r.headers.get("authorization").unwrap() == "Key test-key"));
    }

    /// What a run that failed cost is fal's to say. "Server errors (HTTP 500+)
    /// are never charged", and "Client-side errors like invalid inputs (HTTP 422)
    /// may still be charged if a runner spent GPU time processing the request
    /// before the error was detected". The refusals of a field are made before
    /// anything runs, and an answer that names the units it billed says it itself.
    /// @see <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-26)
    #[tokio::test]
    async fn a_run_that_failed_may_have_been_billed_unless_fal_says_not() {
        let refused = |kinds: &[&str]| {
            let detail: Vec<Value> = kinds.iter().map(|kind| json!({ "loc": ["body", "prompt"], "msg": "no", "type": kind })).collect();
            ResponseTemplate::new(422).set_body_json(json!({ "detail": detail }))
        };
        let broke = |status: u16, kind: &str| ResponseTemplate::new(status).insert_header("X-Fal-Error-Type", kind).set_body_json(json!({ "detail": "no" }));
        let billing = |answer: ResponseTemplate, units: &str| answer.insert_header("X-Fal-Billable-Units", units);
        let done = || json!({ "status": "COMPLETED" });
        let ended = |kind: Value| json!({ "status": "COMPLETED", "error": "no", "error_type": kind });
        let unread = || ResponseTemplate::new(500);
        for (what, status, result, made) in [
            ("what it made was withheld", done(), refused(&["content_policy_violation"]), Made::Maybe),
            ("it made no picture", done(), refused(&["no_media_generated"]), Made::Maybe),
            ("it had opened the file", done(), refused(&["value_error"]), Made::Maybe),
            ("nobody knows its type", done(), refused(&["something_new"]), Made::Maybe),
            ("it names no type", done(), ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "loc": ["body"], "msg": "no" }] })), Made::Maybe),
            ("it isn't fal's list", done(), ResponseTemplate::new(422).set_body_json(json!({ "detail": "no" })), Made::Maybe),
            ("a field was missing", done(), refused(&["missing"]), Made::Nothing),
            ("fields were of the wrong kind", done(), refused(&["string_type", "enum", "less_than_equal"]), Made::Nothing),
            ("a field, and what it made", done(), refused(&["missing", "content_policy_violation"]), Made::Maybe),
            ("its runner broke", done(), broke(500, "runner_server_error"), Made::Nothing),
            ("it ran out of time", done(), broke(504, "generation_timeout"), Made::Nothing),
            // "… does not charge the caller for a request that ended with a 5xx status, even if you report units for it."
            ("its runner broke, and named units", done(), billing(broke(500, "runner_server_error"), "1"), Made::Nothing),
            ("withheld, and not billed", done(), billing(refused(&["content_policy_violation"]), "0"), Made::Nothing),
            ("a field, and billed", done(), billing(refused(&["missing"]), "1.5"), Made::Maybe),
            ("its queue: the runner broke", ended(json!("runner_disconnected")), unread(), Made::Nothing),
            ("its queue: no runner came", ended(json!("startup_timeout")), unread(), Made::Nothing),
            ("its queue: withheld", ended(json!("content_policy_violation")), unread(), Made::Maybe),
            ("its queue: called off", ended(json!("client_cancelled")), unread(), Made::Maybe),
            ("its queue: no type", ended(Value::Null), unread(), Made::Maybe),
        ] {
            let server = MockServer::start().await;
            mount_get(&server, &status_path(RODIN, "x"), ResponseTemplate::new(200).set_body_json(status)).await;
            mount_get(&server, &result_path(RODIN, "x"), result).await;
            let poll = poll(&server, "fal/hyper3d-rodin", RODIN, "x").await.unwrap_or_else(|e| panic!("{what}: {e:?}"));
            let failure = poll.error.expect(what);
            assert_eq!((poll.status, failure.made()), (GenerationStatus::Failed, made), "{what}: {failure}");
        }
    }

    #[tokio::test]
    async fn completed_downloads_the_mesh_and_rodins_textures_with_their_dimensions() {
        let server = MockServer::start().await;
        let files = server.uri() + "/files";
        mount_get(&server, &status_path(RODIN, "ok"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(
            &server,
            &result_path(RODIN, "ok"),
            ResponseTemplate::new(200).set_body_json(json!({
                "seed": 7,
                // Object storage labels everything octet-stream; the filename
                // carries the real container.
                "model_mesh": { "url": format!("{files}/base_basic_pbr.glb"), "content_type": "application/octet-stream", "file_size": 12 },
                "textures": [
                    { "url": format!("{files}/texture_diffuse.png"), "content_type": "image/png", "width": 1024, "height": 512 },
                ],
            })),
        )
        .await;
        mount_get(&server, "/files/base_basic_pbr.glb", ResponseTemplate::new(200).set_body_bytes(b"glTF\x02\x00\x00\x00mesh".to_vec())).await;
        mount_get(&server, "/files/texture_diffuse.png", ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(PNG.to_vec())).await;

        let done = poll(&server, "fal/hyper3d-rodin", RODIN, "ok").await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed);
        let mesh = done.files.iter().find(|f| f.kind == Model3dAssetKind::Mesh).expect("a mesh");
        assert_eq!(mesh.format, "glb");
        assert_eq!(&mesh.bytes[0..4], b"glTF");
        assert_eq!(mesh.polycount, None, "fal reports no triangle count");
        let tex = done.files.iter().find(|f| f.kind == Model3dAssetKind::Texture).expect("a texture");
        assert_eq!((tex.format.as_str(), tex.width, tex.height), ("png", Some(1024), Some(512)));
        assert_eq!(tex.bytes, PNG);

        // The asset host gets no key: CDN URLs are public, and the key must
        // never reach a host other than the queue.
        let received = server.received_requests().await.unwrap();
        for r in received.iter().filter(|r| r.url.path().starts_with("/files/")) {
            assert!(r.headers.get("authorization").is_none(), "key sent to the asset host: {}", r.url);
        }
    }

    #[tokio::test]
    async fn delivered_files_carry_the_url_they_came_from() {
        let server = MockServer::start().await;
        let files = server.uri() + "/files";
        mount_get(&server, &status_path(RODIN, "src"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(
            &server,
            &result_path(RODIN, "src"),
            ResponseTemplate::new(200).set_body_json(json!({
                "model_mesh": { "url": format!("{files}/m.glb"), "content_type": "application/octet-stream" },
                "textures": [{ "url": format!("{files}/t.png"), "content_type": "image/png", "width": 4, "height": 4 }],
            })),
        )
        .await;
        mount_get(&server, "/files/m.glb", ResponseTemplate::new(200).set_body_bytes(b"glTF\x02\x00\x00\x00mesh".to_vec())).await;
        mount_get(&server, "/files/t.png", ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(PNG.to_vec())).await;
        let done = poll(&server, "fal/hyper3d-rodin", RODIN, "src").await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed);
        let mesh = done.files.iter().find(|f| f.kind == Model3dAssetKind::Mesh).expect("a mesh");
        assert_eq!(mesh.source_url.as_deref(), Some(format!("{files}/m.glb").as_str()));
        let tex = done.files.iter().find(|f| f.kind == Model3dAssetKind::Texture).expect("a texture");
        assert_eq!(tex.source_url.as_deref(), Some(format!("{files}/t.png").as_str()));
    }

    #[tokio::test]
    async fn completed_with_an_error_is_failed_with_fals_message_and_type() {
        let server = MockServer::start().await;
        mount_get(
            &server,
            &status_path(RODIN, "bad"),
            ResponseTemplate::new(200).set_body_json(json!({
                "status": "COMPLETED", "error": "Image could not be downloaded", "error_type": "image_load_error",
            })),
        )
        .await;
        let failed = poll(&server, "fal/hyper3d-rodin", RODIN, "bad").await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        let err = failed.error.unwrap();
        assert!(err.contains("Image could not be downloaded") && err.contains("(image_load_error)"), "{err}");
        assert!(failed.files.is_empty());
    }

    #[tokio::test]
    async fn a_transient_status_failure_stays_retryable() {
        // The poller fails a row on any non-retryable error, and these are
        // billed generations: a blip must cost a poll tick, never the job.
        for (resp, label) in [
            (ResponseTemplate::new(503), "503"),
            (ResponseTemplate::new(429).set_body_json(json!({ "detail": "slow down" })), "429"),
            (ResponseTemplate::new(200).set_body_string("<html>not json</html>"), "unparseable 200"),
        ] {
            let server = MockServer::start().await;
            mount_get(&server, &status_path(RODIN, "s"), resp).await;
            let err = poll(&server, "fal/hyper3d-rodin", RODIN, "s").await.unwrap_err();
            assert!(err.is_retryable(), "{label}: {err}");
        }
    }

    #[tokio::test]
    async fn a_definitive_status_failure_is_not_retried_forever() {
        for status in [401, 403, 404] {
            let server = MockServer::start().await;
            mount_get(&server, &status_path(RODIN, "s"), ResponseTemplate::new(status).set_body_json(json!({ "detail": "nope" }))).await;
            let err = poll(&server, "fal/hyper3d-rodin", RODIN, "s").await.unwrap_err();
            assert!(!err.is_retryable(), "{status}: {err}");
        }
    }

    #[tokio::test]
    async fn a_stored_error_result_is_fals_verdict_but_a_gateway_blip_is_not() {
        let cases: Vec<(ResponseTemplate, Option<&str>)> = vec![
            // A runtime 422 — the run's own result.
            (
                ResponseTemplate::new(422).set_body_json(json!({ "detail": [
                    { "loc": ["body", "input_image_urls", 0], "msg": "Image too small", "type": "image_too_small" }
                ]})),
                Some("body.input_image_urls.0: Image too small"),
            ),
            // A stored request error: string detail plus error_type.
            (
                ResponseTemplate::new(504).set_body_json(json!({ "detail": "Request timed out", "error_type": "request_timeout" })),
                Some("Request timed out (request_timeout)"),
            ),
            // The type only in the header still makes it fal's verdict.
            (
                ResponseTemplate::new(503).insert_header("X-Fal-Error-Type", "runner_scheduling_failure").set_body_json(json!({ "detail": "No runner" })),
                Some("No runner (runner_scheduling_failure)"),
            ),
            // No envelope at all: the queue was unreachable, nothing is decided.
            (ResponseTemplate::new(502).set_body_string("<html>Bad Gateway</html>"), None),
        ];
        for (resp, verdict) in cases {
            let server = MockServer::start().await;
            mount_get(&server, &status_path(RODIN, "r"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
            mount_get(&server, &result_path(RODIN, "r"), resp).await;
            let outcome = poll(&server, "fal/hyper3d-rodin", RODIN, "r").await;
            match verdict {
                Some(needle) => {
                    let failed = outcome.expect("a verdict is Ok(Failed)");
                    assert_eq!(failed.status, GenerationStatus::Failed);
                    let err = failed.error.unwrap();
                    assert!(err.contains(needle), "{needle:?} missing from {err:?}");
                }
                None => assert!(outcome.unwrap_err().is_retryable()),
            }
        }
    }

    #[tokio::test]
    async fn completed_without_a_mesh_is_failed() {
        let server = MockServer::start().await;
        mount_get(&server, &status_path(RODIN, "m"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(&server, &result_path(RODIN, "m"), ResponseTemplate::new(200).set_body_json(json!({ "seed": 1, "textures": [] }))).await;
        let failed = poll(&server, "fal/hyper3d-rodin", RODIN, "m").await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        assert!(failed.error.unwrap().contains("without a mesh"));
    }

    async fn mount_completed_with_mesh(server: &MockServer, endpoint: &str, id: &str, mesh: ResponseTemplate) {
        mount_get(server, &status_path(endpoint, id), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(
            server,
            &result_path(endpoint, id),
            ResponseTemplate::new(200).set_body_json(json!({ "model_mesh": { "url": format!("{}/files/m.glb", server.uri()) } })),
        )
        .await;
        mount_get(server, "/files/m.glb", mesh).await;
    }

    /// A delivery gate that always says another observer delivers.
    struct Refuse;

    #[async_trait]
    impl crate::providers::FetchGate for Refuse {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::StandAside
        }
    }

    /// Review 2026-11-11 P5: an observer that does not deliver the job reads
    /// neither the result nor its mesh.
    #[tokio::test]
    async fn a_gate_that_says_stand_aside_downloads_nothing() {
        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "g", ResponseTemplate::new(200).set_body_bytes(b"glTF".to_vec())).await;
        let r = provider(&server).poll_status_gated(&handle("fal/trellis", "fal-ai/trellis", "g", &server), &Refuse).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Processing);
        assert!(r.files.is_empty() && r.error.is_none() && r.progress < 100, "{:?} {:?} {}", r.files.len(), r.error, r.progress);
        let read: Vec<String> = server.received_requests().await.unwrap().iter().map(|q| q.url.path().to_string()).collect();
        assert_eq!(read, [status_path("fal-ai/trellis", "g")], "only the status was read");
    }

    #[tokio::test]
    async fn a_mesh_that_will_not_download_fails_or_retries_by_cause() {
        // Gone is fal's final answer for this run; a 503 may clear next tick.
        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "g", ResponseTemplate::new(404)).await;
        let failed = poll(&server, "fal/trellis", "fal-ai/trellis", "g").await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        assert!(failed.error.unwrap().contains("could not be downloaded"));

        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "t", ResponseTemplate::new(503)).await;
        assert!(poll(&server, "fal/trellis", "fal-ai/trellis", "t").await.unwrap_err().is_retryable());
    }

    #[tokio::test]
    async fn an_oversized_mesh_is_refused_without_being_buffered() {
        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "big", ResponseTemplate::new(200).set_body_bytes(vec![0u8; 4096])).await;
        let mut p = provider(&server);
        p.files.most = 1024;
        let failed = p.poll_status(&handle("fal/trellis", "fal-ai/trellis", "big", &server)).await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        assert!(failed.error.unwrap().contains("limit"));
    }

    #[tokio::test]
    async fn a_texture_that_will_not_download_is_skipped_not_fatal() {
        let server = MockServer::start().await;
        let files = server.uri() + "/files";
        mount_get(&server, &status_path(RODIN, "tx"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(
            &server,
            &result_path(RODIN, "tx"),
            ResponseTemplate::new(200).set_body_json(json!({
                "model_mesh": { "url": format!("{files}/m.glb") },
                "textures": [{ "url": format!("{files}/gone.png"), "file_name": "roughness.png" }],
            })),
        )
        .await;
        mount_get(&server, "/files/m.glb", ResponseTemplate::new(200).set_body_bytes(b"glTF".to_vec())).await;
        mount_get(&server, "/files/gone.png", ResponseTemplate::new(404)).await;
        let done = poll(&server, "fal/hyper3d-rodin", RODIN, "tx").await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed);
        assert_eq!(done.files.len(), 1, "the mesh is the deliverable; the map is a bonus");
        assert_eq!(done.notes, ["fal's texture roughness.png could not be downloaded: its host answered HTTP 404"], "and the caller hears of it");
    }

    /// A texture whose download failed in passing is asked for
    /// again with the rest, as every other file the caller paid for: it used
    /// to be left out of a job called complete.
    #[tokio::test]
    async fn a_texture_that_fails_in_passing_is_asked_for_again() {
        for status in [503, 429] {
            let server = MockServer::start().await;
            let files = server.uri() + "/files";
            mount_get(&server, &status_path(RODIN, "tx"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
            mount_get(
                &server,
                &result_path(RODIN, "tx"),
                ResponseTemplate::new(200).set_body_json(json!({
                    "model_mesh": { "url": format!("{files}/m.glb") },
                    "textures": [{ "url": format!("{files}/busy.png") }],
                })),
            )
            .await;
            mount_get(&server, "/files/m.glb", ResponseTemplate::new(200).set_body_bytes(b"glTF".to_vec())).await;
            mount_get(&server, "/files/busy.png", ResponseTemplate::new(status)).await;
            let polled = poll(&server, "fal/hyper3d-rodin", RODIN, "tx").await.map(|p| (p.status, p.files.len()));
            assert!(matches!(&polled, Err(e) if e.is_retryable()), "HTTP {status}: {polled:?}");
        }
    }

    /// A delivery gate for a job that keeps nothing: check the links.
    struct LinksOnly;

    #[async_trait]
    impl crate::providers::FetchGate for LinksOnly {
        async fn ask(&self) -> crate::providers::Fetch {
            crate::providers::Fetch::LinksOnly { waited: std::time::Duration::ZERO }
        }
    }

    /// Mount `at` answering a one-byte range with `size` as the file's total,
    /// and a plain GET with a whole (1 MiB) file.
    async fn mount_file(server: &MockServer, at: &str, size: u64) {
        Mock::given(method("GET"))
            .and(path(at.to_string()))
            .and(header_is("range", "bytes=0-0"))
            .respond_with(ResponseTemplate::new(206).insert_header("content-range", format!("bytes 0-0/{size}")).set_body_bytes(b"x".to_vec()))
            .mount(server)
            .await;
        mount_get(server, at, ResponseTemplate::new(200).set_body_bytes(vec![0u8; 1 << 20])).await;
    }

    /// The requests the files under `prefix` got: each path and its Range.
    async fn file_requests(server: &MockServer, prefix: &str) -> Vec<(String, Option<String>)> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|q| q.url.path().starts_with(prefix))
            .map(|q| (q.url.path().to_string(), q.headers.get("range").and_then(|v| v.to_str().ok()).map(str::to_string)))
            .collect()
    }

    /// Keeping nothing, the caller gets fal's own links: the mesh and each
    /// texture are checked with a one-byte GET, none is downloaded, and each
    /// file's size comes from its check.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_checks_each_link_and_downloads_nothing() {
        let server = MockServer::start().await;
        let files = server.uri() + "/files";
        mount_get(&server, &status_path(RODIN, "kn"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(
            &server,
            &result_path(RODIN, "kn"),
            ResponseTemplate::new(200).set_body_json(json!({
                "model_mesh": { "url": format!("{files}/m.glb"), "content_type": "application/octet-stream" },
                "textures": [{ "url": format!("{files}/t.png"), "content_type": "image/png", "width": 1024, "height": 1024 }],
            })),
        )
        .await;
        mount_file(&server, "/files/m.glb", 9_437_184).await;
        mount_file(&server, "/files/t.png", 2_097_152).await;
        let r = provider(&server).poll_status_gated(&handle("fal/hyper3d-rodin", RODIN, "kn", &server), &LinksOnly).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        let got: Vec<(Model3dAssetKind, String, Option<u64>, usize)> =
            r.files.iter().map(|f| (f.kind, f.source_url.clone().unwrap_or_default(), f.size_bytes, f.bytes.len())).collect();
        assert_eq!(
            got,
            [
                (Model3dAssetKind::Mesh, format!("{files}/m.glb"), Some(9_437_184), 0),
                (Model3dAssetKind::Texture, format!("{files}/t.png"), Some(2_097_152), 0),
            ],
            "each vendor link with its size, and no bytes"
        );
        let one_byte = Some("bytes=0-0".to_string());
        assert_eq!(
            file_requests(&server, "/files/").await,
            [("/files/m.glb".to_string(), one_byte.clone()), ("/files/t.png".to_string(), one_byte)],
            "one one-byte GET per file"
        );
    }

    /// Keeping nothing changes no outcome: a dead mesh link fails the job, and
    /// a failure that may pass is asked again at the next poll.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_fails_or_retries_by_its_mesh_links_answer() {
        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "g", ResponseTemplate::new(404)).await;
        let failed = provider(&server).poll_status_gated(&handle("fal/trellis", "fal-ai/trellis", "g", &server), &LinksOnly).await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        assert!(failed.error.unwrap_or_default().contains("could not be downloaded"));

        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "t", ResponseTemplate::new(503)).await;
        let busy = provider(&server).poll_status_gated(&handle("fal/trellis", "fal-ai/trellis", "t", &server), &LinksOnly).await;
        assert!(busy.unwrap_err().is_retryable());
    }

    /// A texture whose link is dead is left out, as one that will not
    /// download is: the mesh is the deliverable.
    #[tokio::test]
    async fn a_job_that_keeps_nothing_skips_a_texture_whose_link_is_dead() {
        let server = MockServer::start().await;
        let files = server.uri() + "/files";
        mount_get(&server, &status_path(RODIN, "tx"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(
            &server,
            &result_path(RODIN, "tx"),
            ResponseTemplate::new(200).set_body_json(json!({
                "model_mesh": { "url": format!("{files}/m.glb") },
                "textures": [{ "url": format!("{files}/gone.png") }],
            })),
        )
        .await;
        mount_file(&server, "/files/m.glb", 4_096).await;
        mount_get(&server, "/files/gone.png", ResponseTemplate::new(404)).await;
        let r = provider(&server).poll_status_gated(&handle("fal/hyper3d-rodin", RODIN, "tx", &server), &LinksOnly).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        let got: Vec<(Model3dAssetKind, Option<u64>)> = r.files.iter().map(|f| (f.kind, f.size_bytes)).collect();
        assert_eq!(got, [(Model3dAssetKind::Mesh, Some(4_096))]);
    }

    #[tokio::test]
    async fn asset_urls_must_resolve_to_a_public_address() {
        // The default provider refuses a result pointing inside the deployment
        // (here: the loopback mock itself) instead of fetching and serving it.
        let server = MockServer::start().await;
        mount_completed_with_mesh(&server, "fal-ai/trellis", "ssrf", ResponseTemplate::new(200).set_body_bytes(b"secret".to_vec())).await;
        let mut p = provider(&server);
        p.files.public_only = true;
        let failed = p.poll_status(&handle("fal/trellis", "fal-ai/trellis", "ssrf", &server)).await.unwrap();
        assert_eq!(failed.status, GenerationStatus::Failed);
        assert!(failed.error.unwrap().contains("refused"));
        let fetched = server.received_requests().await.unwrap().iter().any(|r| r.url.path() == "/files/m.glb");
        assert!(!fetched, "the private URL must never be requested");
    }

    #[tokio::test]
    async fn a_resolver_failure_on_an_asset_is_retried_not_terminal() {
        // `.invalid` never resolves (RFC 2606). A lookup failure says nothing
        // about the URL, so it must not fail a job fal already finished.
        let server = MockServer::start().await;
        mount_get(&server, &status_path("fal-ai/trellis", "dns"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        let result = json!({ "model_mesh": { "url": "https://litegen-asset-host.invalid/m.glb" } });
        mount_get(&server, &result_path("fal-ai/trellis", "dns"), ResponseTemplate::new(200).set_body_json(result)).await;
        let mut p = provider(&server);
        p.files.public_only = true;
        let polled = p.poll_status(&handle("fal/trellis", "fal-ai/trellis", "dns", &server)).await.map(|r| (r.status, r.error));
        assert!(matches!(&polled, Err(e) if e.is_retryable()), "{polled:?}");
    }

    #[tokio::test]
    async fn the_key_only_goes_to_the_configured_queue_origin() {
        // A status_url on any other host is rebuilt from the configured base;
        // the key travels with every queue call.
        let server = MockServer::start().await;
        mount_get(&server, &status_path("fal-ai/trellis", "o"), ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_QUEUE" }))).await;
        let mut h = handle("fal/trellis", "fal-ai/trellis", "o", &server);
        h.stage_context = Some(json!({
            "endpoint": "fal-ai/trellis",
            "status_url": "https://elsewhere.example/fal-ai/trellis/requests/o/status",
        }));
        let polled = provider(&server).poll_status(&h).await.expect("polled on the configured origin");
        assert_eq!(polled.status, GenerationStatus::Pending);
    }

    #[tokio::test]
    async fn a_job_whose_stage_context_was_lost_is_rebuilt_from_the_model() {
        // The row's metadata write can fail; the poller must still find the job.
        let server = MockServer::start().await;
        // fal's queue URLs name the owner and the app, never the endpoint path:
        // "A URL that contains the endpoint path … returns 405."
        // @see <https://fal.ai/docs/documentation/model-apis/inference/queue>
        mount_get(&server, "/fal-ai/hunyuan3d/requests/lost/status", ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_PROGRESS" }))).await;
        let h = Model3dGenerationHandle {
            provider_job_id: "lost".into(),
            provider: "fal".into(),
            model: "fal/hunyuan3d-v2".into(),
            stage_context: None,
        };
        let polled = provider(&server).poll_status(&h).await.expect("rebuilt");
        assert_eq!(polled.status, GenerationStatus::Processing);
    }

    /// All of a model's endpoints run under one fal app, and a queue
    /// URL names no more than that, so a row whose metadata is missing (a
    /// write that failed, a tick that came before it) still finds its job,
    /// whichever endpoint took it.
    #[tokio::test]
    async fn every_models_job_is_found_without_its_stage_context() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex(r"^/[^/]+/[^/]+/requests/lost/status$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_PROGRESS" })))
            .mount(&server)
            .await;
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let mut lost = Vec::new();
        let mut checked = 0;
        for row in catalog.for_provider("fal").filter(|m| m.media_type == crate::capabilities::MediaType::Model3d) {
            let h = Model3dGenerationHandle { provider_job_id: "lost".into(), provider: "fal".into(), model: row.id.clone(), stage_context: None };
            checked += 1;
            match provider(&server).poll_status(&h).await {
                Ok(polled) if polled.status == GenerationStatus::Processing => {}
                other => lost.push(format!("{}: {:?}", row.id, other.map(|p| p.status))),
            }
        }
        assert!(lost.is_empty(), "{} of {checked} models lose a running job:\n{}", lost.len(), lost.join("\n"));
        assert!(checked > 20, "only {checked} rows");
    }

    #[tokio::test]
    async fn behind_a_proxy_base_the_queue_urls_name_the_app_not_the_endpoint() {
        // A configured api_base (a proxy) makes fal's own URLs untrusted, so
        // they are rebuilt — from the app id, or fal answers 405.
        let server = MockServer::start().await;
        mount_get(&server, "/fal-ai/hyper3d/requests/p/status", ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_QUEUE" }))).await;
        let h = Model3dGenerationHandle {
            provider_job_id: "p".into(),
            provider: "fal".into(),
            model: "fal/hyper3d-rodin".into(),
            stage_context: Some(json!({
                "endpoint": RODIN,
                "status_url": "https://queue.fal.run/fal-ai/hyper3d/requests/p/status",
                "response_url": "https://queue.fal.run/fal-ai/hyper3d/requests/p",
                "cancel_url": "https://queue.fal.run/fal-ai/hyper3d/requests/p/cancel",
            })),
        };
        let polled = provider(&server).poll_status(&h).await.expect("polled through the proxy");
        assert_eq!(polled.status, GenerationStatus::Pending);
    }

    // ─── Cancel and health ──────────────────────────────────────────────────

    #[tokio::test]
    async fn cancel_maps_fals_four_answers() {
        let cases = [
            (ResponseTemplate::new(200).set_body_json(json!({ "status": "OK" })), CancelOutcome::NeverRan),
            (ResponseTemplate::new(202).set_body_json(json!({ "status": "CANCELLATION_REQUESTED" })), CancelOutcome::Requested),
            (ResponseTemplate::new(400).set_body_json(json!({ "status": "ALREADY_COMPLETED" })), CancelOutcome::AlreadyFinished),
            (ResponseTemplate::new(404).set_body_json(json!({ "status": "NOT_FOUND" })), CancelOutcome::NotFound),
        ];
        for (resp, expected) in cases {
            let server = MockServer::start().await;
            Mock::given(method("PUT"))
                .and(path("/fal-ai/trellis/requests/c/cancel"))
                .and(header_is("authorization", "Key test-key"))
                .respond_with(resp)
                .mount(&server)
                .await;
            let outcome = provider(&server).cancel(&handle("fal/trellis", "fal-ai/trellis", "c", &server)).await;
            assert_eq!(outcome.unwrap(), expected);
        }
    }

    /// fal's three adapters check a key by asking the price of one endpoint:
    /// "Any authenticated caller can use this API." fal locks an account that
    /// ran out of credit, whose key is still a good key.
    /// @see <https://fal.ai/docs/platform-apis/v1/models/pricing.md> (2026-12-23)
    /// @see <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-23) — "your account is locked and API requests
    ///   will be rejected"
    #[tokio::test]
    async fn a_key_is_checked_by_asking_the_price_of_one_endpoint() {
        use crate::providers::key_check::testing::{answer, image, mesh, reads, video};
        use crate::providers::KeyVerdict::*;
        let price = json!({ "endpoint_id": "fal-ai/trellis", "unit_price": 0.02, "unit": "generation", "currency": "USD" });
        let locked = |reason: &str| answer(403, json!({ "detail": format!("User is locked. Reason: {reason}") }));
        reads(
            &[
                image::<crate::providers::image::fal::FalProvider>(),
                video::<crate::providers::video::fal::FalVideoProvider>(),
                mesh::<FalModel3dProvider>(),
            ],
            "GET /models/pricing?endpoint_id=fal-ai/trellis",
            ("authorization", "Key the-key"),
            &[
                (answer(200, json!({ "prices": [price], "next_cursor": null, "has_more": false })), Accepted, ""),
                // What a made-up key got on 2026-12-23.
                (answer(401, json!({ "error": { "type": "authorization_error", "message": "Invalid API key" } })), Refused, "fal refused the key (HTTP 401): Invalid API key"),
                (locked("Exhausted balance. Top up your balance at fal.ai/dashboard/billing."), Accepted, "no credit"),
                (locked("TOP_UP."), Accepted, "no credit"),
                (locked("Admin lock. Please contact support@fal.ai"), Refused, "Admin lock"),
            ],
        )
        .await;
    }

    // ─── The catalog and this adapter must agree ───────────────────────────
    //
    // catalog_conformance cannot see `resolve_spec`, so this is the only thing
    // tying each row of models/fal.yaml to the arm that serves it.

    #[test]
    fn every_fal_3d_row_is_served_here_and_every_arm_is_in_the_catalog() {
        let cat = catalog();
        let rows: Vec<String> = cat
            .all()
            .filter(|m| m.provider == "fal" && m.media_type == crate::capabilities::MediaType::Model3d)
            .map(|m| m.id.clone())
            .collect();
        let mut sorted_models: Vec<String> = MODELS.iter().chain(OPERATIONS).map(|s| s.to_string()).collect();
        let mut sorted_rows = rows.clone();
        sorted_models.sort();
        sorted_rows.sort();
        assert_eq!(sorted_rows, sorted_models, "models/fal.yaml and fal::MODELS + OPERATIONS disagree");
        for id in MODELS {
            assert!(resolve_spec(id).is_some(), "{id} has no endpoint");
        }
        for id in OPERATIONS {
            assert!(resolve_operation(id).is_some(), "{id} has no endpoint");
        }
        assert!(resolve_spec("fal/not-a-3d-model").is_none());
        assert!(resolve_operation("fal/not-a-3d-model").is_none());
    }

    // ─── Operations: Meshy rigging ──────────────────────────────────────────
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/meshy/rigging>

    fn rig_extras(formats: &[&str], height_m: Option<f64>) -> (Model3dExtras, Vec<u8>) {
        let glb = crate::providers::model3d::glb::generate_cube_glb("a knight");
        let mut x = extras(formats);
        x.height_m = height_m;
        x.source = Some(crate::providers::SourceInput {
            bytes: glb.clone().into(),
            format: "glb".into(),
            sha256: "00".into(),
            facts: crate::proxy::model3d_source::SourceFacts { triangles: 12, skinned: false, textured: true },
            vendor_task_id: None,
            vendor_key: Default::default(),
            front: None,
            joint_naming: None,
            delivered: Default::default(),
        });
        (x, glb)
    }

    #[tokio::test]
    async fn meshy_rigging_sends_the_source_as_a_glb_data_uri_and_the_height() {
        use base64::Engine;
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/meshy/rigging", "rig-1").await;
        let (x, glb) = rig_extras(&["glb"], Some(1.8));
        let h = provider(&server).generate(&schema("fal/meshy-rig"), &base("", "fal/meshy-rig"), &x, &no_images()).await.unwrap();
        let body = submitted_body(&server).await;
        let uri = format!("data:model/gltf-binary;base64,{}", base64::engine::general_purpose::STANDARD.encode(&glb));
        assert_eq!(body, json!({ "model_url": uri, "height_meters": 1.8 }), "nothing else: no animation is billed");
        assert_eq!(h.stage_context.as_ref().unwrap()["endpoint"], "fal-ai/meshy/rigging");
        assert_eq!(h.stage_context.as_ref().unwrap()["want"], json!(["glb"]));
        assert_eq!(x.source.as_ref().unwrap().delivery(), Some(crate::providers::SourceDelivery::DataUri));
    }

    #[tokio::test]
    async fn meshy_rigging_without_a_height_leaves_merely_the_source() {
        let server = MockServer::start().await;
        mount_submit(&server, "fal-ai/meshy/rigging", "rig-1").await;
        let (x, _) = rig_extras(&["glb", "fbx"], None);
        let h = provider(&server).generate(&schema("fal/meshy-rig"), &base("", "fal/meshy-rig"), &x, &no_images()).await.unwrap();
        let body = submitted_body(&server).await;
        assert_eq!(body.as_object().unwrap().keys().collect::<Vec<_>>(), ["model_url"]);
        assert_eq!(h.stage_context.as_ref().unwrap()["want"], json!(["glb", "fbx"]), "the vendor's own fbx");
    }

    #[tokio::test]
    async fn an_operation_without_its_source_is_refused_before_any_call() {
        let server = MockServer::start().await;
        let err = provider(&server)
            .generate(&schema("fal/meshy-rig"), &base("", "fal/meshy-rig"), &extras(&["glb"]), &no_images())
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_finished_rig_downloads_the_promised_containers() {
        let server = MockServer::start().await;
        let rig = crate::providers::model3d::humanoid::rigged_humanoid_glb(&crate::providers::model3d::humanoid::MOCK_JOINTS);
        Mock::given(method("GET")).and(path("/cdn/rigged_character.glb")).respond_with(ResponseTemplate::new(200).set_body_bytes(rig.clone())).mount(&server).await;
        Mock::given(method("GET")).and(path("/cdn/rigged_character.fbx")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"Kaydara FBX Binary  \0".to_vec())).mount(&server).await;
        let file = |name: &str| json!({ "url": format!("{}/cdn/{name}", server.uri()), "file_name": name, "file_size": 10, "content_type": "application/octet-stream" });
        for (want, formats) in [(json!(["glb"]), vec!["glb"]), (json!(["glb", "fbx"]), vec!["glb", "fbx"])] {
            let mut h = handle("fal/meshy-rig", "fal-ai/meshy/rigging", "rig-1", &server);
            h.stage_context.as_mut().unwrap()["want"] = want;
            let app = "/fal-ai/meshy/requests/rig-1";
            server.reset().await;
            Mock::given(method("GET")).and(path("/cdn/rigged_character.glb")).respond_with(ResponseTemplate::new(200).set_body_bytes(rig.clone())).mount(&server).await;
            Mock::given(method("GET")).and(path("/cdn/rigged_character.fbx")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"Kaydara FBX Binary  \0".to_vec())).mount(&server).await;
            mount_get(&server, &format!("{app}/status"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
            mount_get(&server, app, ResponseTemplate::new(200).set_body_json(json!({
                "rigged_character_glb": file("rigged_character.glb"),
                "rigged_character_fbx": file("rigged_character.fbx"),
                "basic_animations": { "walking_glb": file("walking.glb") },
                "rig_task_id": "meshy-rig-9",
            }))).await;
            let done = provider(&server).poll_status(&h).await.unwrap();
            assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
            let got: Vec<&str> = done.files.iter().map(|f| f.format.as_str()).collect();
            assert_eq!(got, formats);
            assert!(done.files.iter().all(|f| f.kind == Model3dAssetKind::Mesh));
            assert_eq!(done.files[0].bytes, rig);
            assert_eq!(done.metadata.get("rig_task_id"), Some(&json!("meshy-rig-9")));
        }
    }

    /// A finished fal Meshy rig whose job wants glb and fbx, at
    /// `/cdn/rigged_character.{glb,fbx}` on `server`.
    async fn finished_rig_wanting_glb_and_fbx(server: &MockServer) -> Model3dGenerationHandle {
        let file = |name: &str| json!({ "url": format!("{}/cdn/{name}", server.uri()), "file_name": name, "content_type": "application/octet-stream" });
        let app = "/fal-ai/meshy/requests/rig-1";
        mount_get(server, &format!("{app}/status"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(server, app, ResponseTemplate::new(200).set_body_json(json!({
            "rigged_character_glb": file("rigged_character.glb"),
            "rigged_character_fbx": file("rigged_character.fbx"),
            "rig_task_id": "meshy-rig-9",
        })))
        .await;
        let mut h = handle("fal/meshy-rig", "fal-ai/meshy/rigging", "rig-1", server);
        h.stage_context.as_mut().unwrap()["want"] = json!(["glb", "fbx"]);
        h
    }

    /// Keeping nothing, a rig's glb and fbx are checked with a one-byte GET
    /// each, not downloaded.
    #[tokio::test]
    async fn a_rig_that_keeps_nothing_checks_each_container_link() {
        let server = MockServer::start().await;
        let h = finished_rig_wanting_glb_and_fbx(&server).await;
        mount_file(&server, "/cdn/rigged_character.glb", 6_291_456).await;
        mount_file(&server, "/cdn/rigged_character.fbx", 8_388_608).await;
        let r = provider(&server).poll_status_gated(&h, &LinksOnly).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Completed, "{:?}", r.error);
        let got: Vec<(String, Option<u64>, usize)> = r.files.iter().map(|f| (f.format.clone(), f.size_bytes, f.bytes.len())).collect();
        assert_eq!(got, [("glb".to_string(), Some(6_291_456), 0), ("fbx".to_string(), Some(8_388_608), 0)]);
        let one_byte = Some("bytes=0-0".to_string());
        assert_eq!(
            file_requests(&server, "/cdn/").await,
            [("/cdn/rigged_character.glb".to_string(), one_byte.clone()), ("/cdn/rigged_character.fbx".to_string(), one_byte)],
            "one one-byte GET per file"
        );
        assert_eq!(r.metadata.get("rig_task_id"), Some(&json!("meshy-rig-9")));
    }

    /// Keeping nothing, litegen derives nothing, so a rig's requested fbx
    /// whose link is dead fails the job instead of being made from the glb.
    #[tokio::test]
    async fn a_rig_that_keeps_nothing_fails_when_a_requested_fbx_link_is_dead() {
        let server = MockServer::start().await;
        let h = finished_rig_wanting_glb_and_fbx(&server).await;
        mount_file(&server, "/cdn/rigged_character.glb", 6_291_456).await;
        mount_get(&server, "/cdn/rigged_character.fbx", ResponseTemplate::new(404)).await;
        let r = provider(&server).poll_status_gated(&h, &LinksOnly).await.unwrap();
        assert_eq!(r.status, GenerationStatus::Failed, "delivered {:?}", r.files.iter().map(|f| f.format.as_str()).collect::<Vec<_>>());
        let error = r.error.unwrap_or_default();
        assert!(error.contains("fal's fbx") && error.contains("keeps nothing"), "{error}");
    }

    #[test]
    fn each_operation_row_declares_what_its_endpoint_takes() {
        for id in OPERATIONS {
            let m = schema(id);
            let op = resolve_operation(id).unwrap();
            assert_ne!(m.task, crate::capabilities::ModelTask::Generate, "{id}");
            let Some(ParamSpec::SourceModel(src)) = m.params.get("source_model") else { panic!("{id}: source_model") };
            assert_eq!(src.formats, op.source_formats, "{id}: source formats");
            assert!(src.max_bytes.is_some_and(|b| b <= op.source_max_bytes), "{id}: source size");
            assert_eq!(src.max_faces, op.source_max_faces, "{id}: face limit");
            assert_eq!(src.requires_texture, op.requires_texture, "{id}: texture");
            for (param, taken) in [
                ("target_polycount", op.faces_field.is_some()),
                ("topology", op.topology.is_some()),
                ("texture", op.texture_field.is_some()),
                ("height_m", op.height_field.is_some()),
                ("pbr", op.pbr_field.is_some()),
                ("keep_uvs", op.keep_uvs_field.is_some()),
                ("texture_resolution", op.texture_resolution.is_some()),
                ("seed", op.seed.is_some()),
            ] {
                assert_eq!(m.params.contains_key(param), taken, "{id}: {param}");
            }
            // Meshy on fal has no field for the one skeleton it rigs.
            if let Some((_, names)) = op.skeletons {
                let Some(ParamSpec::String(s)) = m.params.get("skeleton") else { panic!("{id}: skeleton") };
                assert_eq!(s.enum_values, names.iter().map(|(s, _)| *s).collect::<Vec<_>>(), "{id}: skeletons");
            }
            for size in sizes_of(&m) {
                assert!(op.texture_resolution.unwrap().1.value(size).is_some(), "{id}: no name for {size}");
            }
            assert_containers(&m, op.format_values, op.outputs);
            assert_eq!(m.extra_allowlist, op.extras, "{id}: the extras the adapter sends");
            assert_eq!(m.prompt.max_length != Some(0), op.prompt_field.is_some(), "{id}: prompt");
            let style = m.ref_inputs.as_ref().and_then(|r| r.roles.get("style"));
            assert_eq!(style.is_some(), op.style_field.is_some(), "{id}: style images");
            if let Some(style) = style {
                assert_eq!(style.required, op.prompt_field.is_none(), "{id}: an image is required iff no prompt can stand in");
                assert_eq!(style.max_count > 1, op.styles_field.is_some(), "{id}: several images iff there is a list for them");
            }
            assert!(m.docs_url.as_deref().is_some_and(|u| u.contains(op.endpoint)), "{id}: docs_url");
        }
    }

    /// fal's input schema for each endpoint its mesh rows reach: the drift
    /// check's snapshots, which the weekly run reads again.
    fn schemas() -> HashMap<String, Value> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/model-drift/snapshots/fal");
        let files = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path());
        let mut schemas = HashMap::new();
        for file in files.filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("carried-3d"))) {
            for section in std::fs::read_to_string(&file).unwrap().split("## ").filter(|s| !s.trim().is_empty()) {
                let (heading, requests) = section.split_once('\n').unwrap();
                let requests: Value = serde_json::from_str(requests).unwrap_or_else(|e| panic!("{heading} in {}: {e}", file.display()));
                schemas.insert(heading.split(" — ").next().unwrap().to_string(), requests.as_object().unwrap().values().next().unwrap().clone());
            }
        }
        schemas
    }

    /// Every vendor field a row types has the values and the range each of its
    /// endpoints' schemas gives it, so a tier fal adds is offered once the
    /// weekly run has read it, and one it drops is refused here first.
    #[test]
    fn every_typed_extra_is_what_its_endpoints_schemas_say() {
        /// Left out on purpose, and why.
        const NARROWER: &[(&str, &str, &str)] = &[("fal/hi3d-v3", "resolution", "2048flash has no published price, and the multi-view endpoint has none")];
        let schemas = schemas();
        let mut wrong = Vec::new();
        for id in MODELS.iter().chain(OPERATIONS) {
            let m = schema(id);
            let endpoints: Vec<&str> = match (resolve_spec(id), resolve_operation(id)) {
                (Some(s), _) => [s.text_to_3d, s.image_to_3d, s.multiview_to_3d].into_iter().flatten().collect(),
                (None, op) => vec![op.unwrap().endpoint],
            };
            for (key, spec) in &m.extra_params {
                let fields: Vec<(&str, &Value)> = endpoints.iter().filter_map(|e| Some((*e, schemas.get(*e)?["properties"].get(key)?))).collect();
                if fields.is_empty() {
                    wrong.push(format!("{id}: no endpoint of it takes {key}"));
                }
                for (endpoint, field) in fields {
                    // An optional field is `anyOf` its type and null.
                    let field = field["anyOf"].as_array().and_then(|any| any.iter().find(|f| f["type"] != "null")).unwrap_or(field);
                    // One value is a `const`, and "" in a list says what leaving the field out does.
                    let only: Vec<Value> = field.get("const").map(|v| vec![v.clone()]).or(field["enum"].as_array().cloned()).unwrap_or_default();
                    let (ours, fals) = match spec {
                        ParamSpec::String(s) => (json!(s.enum_values), only.iter().filter(|v| *v != "").cloned().collect()),
                        ParamSpec::Int(i) if !i.values.is_empty() => (json!(i.values), field["enum"].clone()),
                        ParamSpec::Int(i) => (json!([i.min, i.max]), json!([field["minimum"].as_i64(), field["maximum"].as_i64()])),
                        ParamSpec::Float(f) => (json!([f.min, f.max]), json!([field["minimum"].as_f64(), field["maximum"].as_f64()])),
                        ParamSpec::Bool(_) => (json!("boolean"), field["type"].clone()),
                        _ => continue,
                    };
                    if ours != fals && !NARROWER.iter().any(|(row, field, _)| row == id && field == key) {
                        wrong.push(format!("{id} {key}: the row takes {ours}, {endpoint} {fals}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The texture sizes a row offers.
    fn sizes_of(m: &ModelSchema) -> Vec<u32> {
        match m.params.get("texture_resolution") {
            Some(ParamSpec::Int(s)) => s.values.iter().map(|v| u32::try_from(*v).unwrap()).collect(),
            _ => Vec::new(),
        }
    }

    /// A row's `output_formats` are what its endpoint makes: the containers
    /// one job returns together, the one it is asked for, or glb.
    fn assert_containers(m: &ModelSchema, format_values: &[&str], outputs: &[(&str, &str)]) {
        let together: Vec<&str> = outputs.iter().map(|(f, _)| *f).collect();
        let native = match (together.as_slice(), format_values) {
            ([], []) => vec!["glb"],
            ([], one) => one.to_vec(),
            (all, _) => all.to_vec(),
        };
        let formats = m.output_formats_spec().expect("every fal 3D row declares output_formats");
        assert_eq!(formats.enum_values, native, "{}: output_formats must be what the endpoint emits", m.id);
        assert_eq!(formats.returned_together, together, "{}: what one job returns together", m.id);
        assert_eq!(formats.max_items, Some(1), "{}: one job per generation", m.id);
    }

    #[test]
    fn each_catalog_row_declares_exactly_what_its_endpoint_takes() {
        for id in MODELS {
            let m = schema(id);
            let s = resolve_spec(id).unwrap();

            assert_eq!(m.capabilities.text_to_3d, s.text_to_3d.is_some(), "{id}: text_to_3d");
            assert_eq!(m.capabilities.image_to_3d, s.image_to_3d.is_some(), "{id}: image_to_3d");
            assert_eq!(m.capabilities.multiview_to_3d, s.multiview_to_3d.is_some(), "{id}: multiview_to_3d");
            assert_eq!(s.multiview_to_3d.is_some(), !matches!(s.views, Views::None), "{id}: a multiview arm says where its views go");
            assert_eq!(m.prompt.max_length == Some(0), s.prompt == Prompt::None, "{id}: prompt is declared iff the endpoint has one");
            assert_containers(&m, s.format_values, s.outputs);

            match (m.params.get("seed"), s.seed_max) {
                (Some(ParamSpec::Seed(seed)), Some(max)) => assert_eq!((seed.min, seed.max), (0, max), "{id}: seed range"),
                (None, None) => {}
                other => panic!("{id}: seed declared {:?} but endpoint max is {:?}", other.0.is_some(), other.1),
            }
            let textured = s.texture.is_some() || s.material.is_some_and(|m| m.untextured.is_some());
            assert_eq!(m.params.contains_key("texture"), textured, "{id}: texture");
            assert_eq!(m.params.contains_key("pbr"), s.material.is_some() || s.pbr_field.is_some(), "{id}: pbr");
            assert_eq!(m.params.contains_key("texture_resolution"), s.texture_resolution.is_some(), "{id}: texture_resolution");
            for size in sizes_of(&m) {
                assert!(s.texture_resolution.unwrap().1.value(size).is_some(), "{id}: no name for {size}");
            }
            assert_eq!(m.params.contains_key("topology"), s.topology.is_some(), "{id}: topology");
            // A row whose default goes out must have one wherever the price or
            // the readable size depends on it.
            if s.row_defaults {
                for param in ["texture", "pbr", "texture_resolution", "topology"] {
                    let has_default = |p: &ParamSpec| crate::capabilities::pricing::param_default(p).is_some();
                    assert!(m.params.get(param).is_none_or(has_default), "{id}: {param} has no default to send");
                }
            }
            assert!(s.remesh_field.is_none() || super::super::int_or_default(&m, "target_polycount", None).is_some(), "{id}: remeshed to what");
            match (m.params.get("target_polycount"), s.polycount) {
                (Some(ParamSpec::Int(p)), Some((_, min, max))) => {
                    assert_eq!((p.min, p.max), (Some(i64::from(min)), Some(i64::from(max))), "{id}: target_polycount range")
                }
                (None, None) => {}
                other => panic!("{id}: target_polycount declared {:?} but the endpoint's is {:?}", other.0.is_some(), other.1),
            }
            // Meshy's `symmetry_mode` is "Accepted and ignored" (docs.meshy.ai/api/deprecations, 2026-12-27).
            for unmapped in ["rig", "negative_prompt", "symmetry"] {
                assert!(!m.params.contains_key(unmapped), "{id} declares {unmapped}, which litegen sends to no fal 3D endpoint");
            }

            let reserved = s.mapped_fields();
            for key in &m.extra_allowlist {
                assert!(!reserved.contains(&key.as_str()), "{id}: extra_allowlist must not expose the mapped field {key}");
            }

            let refs = m.ref_inputs.as_ref().expect("every fal 3D row takes images");
            assert!(matches!(refs.provider_format, RefProviderFormat::Url), "{id}: fal takes images as URLs");
            assert_eq!(refs.roles.contains_key("init"), s.image_to_3d.is_some(), "{id}: an init role iff an image arm");
            if let Some(init) = refs.roles.get("init") {
                if !s.image_is_array {
                    assert_eq!(init.max_count, 1, "{id}: {} takes one image", s.image_field);
                }
                assert_eq!(
                    init.required,
                    s.text_to_3d.is_none() && s.multiview_to_3d.is_none(),
                    "{id}: the image is required iff nothing else can drive the model"
                );
            }
            let declared: std::collections::BTreeSet<&str> = refs.roles.keys().filter_map(|r| r.strip_prefix("view-")).collect();
            let (taken, order): (std::collections::BTreeSet<&str>, &[&str]) = match s.views {
                Views::None => (Default::default(), &[]),
                Views::Ordered { order, .. } => (order.iter().copied().collect(), order),
                Views::Named(fields) => (fields.iter().map(|(v, _)| *v).collect(), &[]),
                Views::Unordered { views, .. } => (views.iter().copied().collect(), &[]),
                Views::Labelled { views, .. } => (views.iter().map(|(v, _)| *v).collect(), &[]),
                Views::Objects { views, .. } => (views.iter().map(|(v, _)| *v).chain(["front"]).collect(), &[]),
            };
            assert_eq!(declared, taken, "{id}: a view-* role for exactly the views the endpoint takes");
            assert_eq!(refs.view_order, order, "{id}: view_order is the endpoint's list order");
            let endpoint = s.image_to_3d.or(s.multiview_to_3d).unwrap_or_default();
            assert!(m.docs_url.as_deref().is_some_and(|u| u.contains(endpoint)), "{id}: docs_url");
        }
    }

    // ─── Pure helpers ───────────────────────────────────────────────────────

    #[test]
    fn the_vendor_is_asked_for_glb_unless_a_format_only_it_can_make_was_promised() {
        let rodin = resolve_spec("fal/hyper3d-rodin").unwrap();
        let ask = |f: &[&str]| vendor_format(&rodin, &f.iter().map(|s| s.to_string()).collect::<Vec<_>>(), None);
        assert_eq!(ask(&["obj", "stl"]).as_deref(), Some("glb"), "glb is the richest conversion source");
        assert_eq!(ask(&["fbx"]).as_deref(), Some("fbx"));
        assert_eq!(ask(&["USDZ"]).as_deref(), Some("usdz"), "sent in the endpoint's own lowercase");
        let trellis = resolve_spec("fal/trellis").unwrap();
        assert_eq!(vendor_format(&trellis, &["obj".into()], None), None, "no format field, nothing sent");
    }

    #[test]
    fn a_result_file_needs_a_url_and_takes_what_else_fal_says_of_it() {
        let file = |v: Value| result_file(Part::Texture, None, &v);
        let bare = ResultFile::new(Part::Texture, None, "https://x/a.png");
        assert_eq!(file(json!({ "url": "https://x/a.png" })), Some(bare.clone()));
        let told = json!({ "url": "https://x/a.png", "content_type": "image/png", "file_name": "normal.png", "width": 1024, "height": 512 });
        let whole = ResultFile { name: Some("normal.png".into()), content_type: Some("image/png".into()), width: Some(1024), height: Some(512), ..bare };
        assert_eq!(file(told), Some(whole));
        assert_eq!(file(json!({ "content_type": "model/gltf-binary" })), None);
        assert_eq!(file(json!("https://x/a.png")), None);
    }

    #[test]
    fn every_fal_error_envelope_yields_a_usable_message() {
        let v = json!({"detail": [
            {"loc": ["body", "image_url"], "msg": "Field required", "type": "missing"},
            {"loc": ["body", "seed"], "msg": "Input should be <= 65535", "type": "less_than_equal"},
        ]});
        let m = fal_error_message(&v);
        assert!(m.contains("body.image_url: Field required") && m.contains("body.seed"), "{m}");
        assert_eq!(fal_error_message(&json!({"detail": "Request timed out", "error_type": "request_timeout"})), "Request timed out (request_timeout)");
        assert_eq!(fal_error_message(&json!({"message": "nope"})), "nope");
        assert_eq!(fal_error_message(&json!({})), "Unknown error");
    }

    #[test]
    fn the_provider_reports_unconfigured_rather_than_pretending() {
        let p = FalModel3dProvider::new();
        assert!(!p.is_configured());
        assert!(matches!(p.api.creds(), Err(ProviderError::NotConfigured(_))));
    }

    /// The key goes to fal's own Platform API only when fal itself is the
    /// configured host (or `platform_api_base` names one). A proxy stands in
    /// for fal's queue, so through one each family asks the queue about a
    /// request that can't exist: "'404': The request does not exist, or it
    /// belongs to a different account."
    /// @see <https://fal.ai/docs/api-reference/inference-api/queue/status.md> (2026-12-23)
    #[tokio::test]
    async fn a_proxy_api_base_keeps_the_key_off_fals_own_platform_api() {
        use crate::providers::KeyVerdict;
        let cfg = |base: Option<&str>, options: Option<Value>| ProviderInstanceConfig {
            api_key: "test-key".into(),
            api_base: base.map(str::to_string),
            options,
            ..Default::default()
        };
        assert_eq!(platform_base_for(Some(&cfg(None, None))).as_deref(), Some(DEFAULT_PLATFORM_BASE));
        assert_eq!(platform_base_for(Some(&cfg(Some("https://queue.fal.run/"), None))).as_deref(), Some(DEFAULT_PLATFORM_BASE));
        assert_eq!(platform_base_for(Some(&cfg(Some("https://proxy.example/fal"), None))), None);
        let named = cfg(Some("https://proxy.example/fal"), Some(json!({ "platform_api_base": "https://proxy.example/fal-platform/" })));
        assert_eq!(platform_base_for(Some(&named)).as_deref(), Some("https://proxy.example/fal-platform"));

        for (status, body, verdict) in [
            (404, json!({ "status": "NOT_FOUND" }), KeyVerdict::Accepted),
            (401, json!({ "detail": "no such key" }), KeyVerdict::Refused),
            // "The key does not carry the permission the endpoint requires."
            (403, json!({ "detail": "Forbidden" }), KeyVerdict::Accepted),
            // The proxy's own 404: it doesn't route the path.
            (404, json!({ "error": "no route" }), KeyVerdict::Unknown),
        ] {
            let server = MockServer::start().await;
            Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(status).set_body_json(&body)).mount(&server).await;
            // Images may run on a host of their own; the queue stays `api_base`'s.
            let config = cfg(Some(&server.uri()), Some(json!({ "sync_api_base": "http://127.0.0.1:1" })));
            let mut image = crate::providers::image::fal::FalProvider::new();
            crate::providers::ImageProvider::configure(&mut image, config.clone());
            let mut video = crate::providers::video::fal::FalVideoProvider::new();
            crate::providers::VideoProvider::configure(&mut video, config.clone());
            let mut mesh = FalModel3dProvider::new();
            crate::providers::Model3dProvider::configure(&mut mesh, config);
            for check in [
                crate::providers::ImageProvider::check_key(&image).await,
                crate::providers::VideoProvider::check_key(&video).await,
                crate::providers::Model3dProvider::check_key(&mesh).await,
            ] {
                assert_eq!(check.verdict, verdict, "HTTP {status} {body}: {}", check.message);
            }
            let asked = server.received_requests().await.unwrap();
            assert_eq!(asked.len(), 3);
            for r in asked {
                assert_eq!((r.method.as_str(), r.url.path()), ("GET", "/fal-ai/trellis/requests/00000000-0000-0000-0000-000000000000/status"));
                assert_eq!(r.headers.get("authorization").unwrap(), "Key test-key");
            }
        }
    }

    // ─── The 2026-12-23 arms: each endpoint's own body, whole ───────────────
    //
    // Every body below is compared whole, so a field the endpoint does not
    // define, or a paid add-on nobody asked for, fails the test. Where a
    // request leaves a param out, the row's own default is sent: it is what
    // the quote charges for.

    const IMG: &str = "https://example.com/robot.png";

    /// The body fal receives at `endpoint` for one request on `id`.
    async fn sent_to(id: &str, endpoint: &str, b: BaseGenerationRequest, x: Model3dExtras, refs: MaterializedRequest) -> Value {
        let server = MockServer::start().await;
        mount_submit(&server, endpoint, "job-1").await;
        let h = provider(&server).generate(&schema(id), &b, &x, &refs).await.unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(h.stage_context.as_ref().unwrap()["endpoint"], endpoint, "{id}");
        submitted_body(&server).await
    }

    fn view_url(view: &str) -> String {
        format!("https://example.com/view-{view}.png")
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hunyuan-3d/v3.6/text-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hunyuan-3d/v3.6/image-to-3d>
    #[tokio::test]
    async fn hunyuan_3_6_sends_text_one_image_or_labelled_views() {
        let id = "fal/hunyuan3d-v3.6";
        let (text, image) = ("hunyuan-3d/v3.6/text-to-3d", "hunyuan-3d/v3.6/image-to-3d");
        let body = sent_to(id, text, base("a red fox", id), extras(&["glb"]), no_images()).await;
        assert_eq!(body, json!({ "prompt": "a red fox", "generate_type": "Normal", "enable_pbr": false, "face_count": 2_000_000, "texture_resolution": "4k" }));

        // Untextured: "Geometry … ignores every texture option", so none is sent.
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        x.pbr = Some(true);
        x.target_polycount = Some(50_000);
        let body = sent_to(id, image, base("", id), x, images(&[IMG])).await;
        assert_eq!(body, json!({ "image_url": IMG, "generate_type": "Geometry", "enable_pbr": false, "face_count": 50_000 }));

        let mut x = extras(&["glb"]);
        x.texture_resolution = Some(8192);
        let body = sent_to(id, image, base("", id), x, views(&["view-front-left", "view-top", "view-front", "view-left"])).await;
        assert_eq!(body["image_url"], view_url("front"));
        assert_eq!(
            body["view_images"],
            json!([
                { "view": "left", "image_url": view_url("left") },
                { "view": "top", "image_url": view_url("top") },
                { "view": "left_front", "image_url": view_url("front-left") },
            ])
        );
        assert_eq!(body["texture_resolution"], "8k");

        // A lone front view is the plain image input, at the plain image price.
        let body = sent_to(id, image, base("", id), extras(&["glb"]), views(&["view-front"])).await;
        assert_eq!(body["image_url"], view_url("front"));
        assert!(body.get("view_images").is_none(), "{body}");
    }

    /// The image endpoints of Hunyuan3D, Tripo and the rest define no prompt:
    /// one sent beside an image is refused, not silently ignored, and a
    /// caller that says `strict: false` gets its image made without it.
    #[tokio::test]
    async fn a_prompt_beside_an_image_the_endpoint_cannot_read_is_refused() {
        for (id, endpoint) in [("fal/hunyuan3d-v3.6", "hunyuan-3d/v3.6/image-to-3d"), ("fal/tripo-h3.5", "tripo3d/h3.5/image-to-3d")] {
            let server = MockServer::start().await;
            let err = provider(&server).generate(&schema(id), &base("make it blue", id), &extras(&["glb"]), &images(&[IMG])).await.unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("prompt")), "{id}: {err}");
            assert!(server.received_requests().await.unwrap().is_empty(), "{id}");
            let mut lax = base("make it blue", id);
            lax.strict = false;
            let body = sent_to(id, endpoint, lax, extras(&["glb"]), images(&[IMG])).await;
            assert!(body.get("prompt").is_none(), "{id}: {body}");
        }
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.5/text-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.5/image-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.5/multi-image-to-3d>
    #[tokio::test]
    async fn meshy_7_5_always_remeshes_and_names_the_containers_it_wants() {
        let id = "fal/meshy-v7.5";
        let body = sent_to(id, "meshy/v7.5/text-to-3d", base("a brass owl", id), extras(&["glb", "obj"]), no_images()).await;
        assert_eq!(
            body,
            json!({
                "prompt": "a brass owl", "mode": "full", "enable_pbr": false, "should_remesh": true, "topology": "triangle",
                "target_polycount": 300_000, "texture_resolution": "2k", "target_formats": ["glb"],
            }),
            "a mesh left at Meshy's own count can be larger than litegen reads"
        );

        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        let body = sent_to(id, "meshy/v7.5/text-to-3d", base("a brass owl", id), x, no_images()).await;
        assert_eq!((&body["mode"], &body["enable_pbr"]), (&json!("preview"), &json!(false)));
        assert!(body.get("texture_resolution").is_none(), "{body}");

        // An image arm spells the toggle its own way, and reads a prompt as
        // guidance for the texture.
        let mut x = extras(&["glb", "fbx"]);
        x.pbr = Some(true);
        x.topology = Some("quad".into());
        x.target_polycount = Some(20_000);
        x.texture_resolution = Some(4096);
        let server = MockServer::start().await;
        mount_submit(&server, "meshy/v7.5/image-to-3d", "m-1").await;
        let h = provider(&server).generate(&schema(id), &base("aged brass", id), &x, &images(&[IMG])).await.expect("submit");
        assert_eq!(
            submitted_body(&server).await,
            json!({
                "image_url": IMG, "texture_prompt": "aged brass", "should_texture": true, "enable_pbr": true, "should_remesh": true,
                "topology": "quad", "target_polycount": 20_000, "texture_resolution": "4k", "target_formats": ["glb", "fbx"],
            })
        );
        assert_eq!(h.stage_context.as_ref().unwrap()["want"], json!(["glb", "fbx"]));

        // `format_source: glb`: litegen makes the fbx, so only the glb is asked for.
        let mut x = extras(&["glb", "fbx", "usdz"]);
        x.format_source = Some(crate::types::Model3dFormatSource::Glb);
        let body = sent_to(id, "meshy/v7.5/image-to-3d", base("", id), x, images(&[IMG])).await;
        assert_eq!(body["target_formats"], json!(["glb"]));

        let body = sent_to(id, "meshy/v7.5/multi-image-to-3d", base("", id), extras(&["glb"]), views(&["view-back", "view-front", "view-left"])).await;
        assert_eq!(body["image_urls"], json!([view_url("front"), view_url("left"), view_url("back")]), "front first");
        assert!(body.get("image_url").is_none(), "{body}");
        let body = sent_to(id, "meshy/v7.5/image-to-3d", base("", id), extras(&["glb"]), views(&["view-front"])).await;
        assert_eq!(body["image_url"], view_url("front"), "one view is one image");
    }

    /// An untextured Meshy mesh has no texture to guide, so a prompt beside
    /// its image has nowhere to go.
    #[tokio::test]
    async fn a_texture_prompt_for_an_untextured_mesh_is_refused() {
        let server = MockServer::start().await;
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        let id = "fal/meshy-v7.5";
        let err = provider(&server).generate(&schema(id), &base("aged brass", id), &x, &images(&[IMG])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("texture")), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7.1/image-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t3-preview/text-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t2.5/text-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/t2/image-to-3d>
    #[tokio::test]
    async fn the_other_meshy_models_take_their_own_fields() {
        let id = "fal/meshy-v7.1";
        let body = sent_to(id, "meshy/v7.1/image-to-3d", base("", id), extras(&["glb"]), images(&[IMG])).await;
        assert_eq!(
            body,
            json!({ "image_url": IMG, "should_texture": true, "enable_pbr": false, "topology": "triangle", "target_polycount": 30_000 }),
            "7.1 remeshes by default, and returns every container without being asked"
        );
        let body = sent_to(id, "meshy/v7.1/text-to-3d", base("an owl", id), extras(&["glb"]), no_images()).await;
        assert_eq!(body["mode"], "full");

        let id = "fal/meshy-t3-preview";
        let body = sent_to(id, "meshy/t3-preview/text-to-3d", base("an owl", id), extras(&["glb"]), no_images()).await;
        assert_eq!(
            body,
            json!({ "prompt": "an owl", "should_texture": true, "enable_pbr": false, "topology": "quad", "texture_resolution": "2k", "target_formats": ["glb"] }),
            "its own face count when none is asked for: it depends on the topology"
        );

        for (id, text, image, faces) in [
            ("fal/meshy-t2.5", "meshy/t2.5/text-to-3d", "meshy/t2.5/image-to-3d", 15_000),
            ("fal/meshy-t2", "meshy/t2/text-to-3d", "meshy/t2/image-to-3d", 4_000),
        ] {
            let body = sent_to(id, text, base("an owl", id), extras(&["glb"]), no_images()).await;
            assert_eq!(body, json!({ "prompt": "an owl", "mode": "full", "enable_pbr": false, "target_polycount": faces }), "{id}");
            let mut x = extras(&["glb"]);
            x.texture = Some(false);
            x.target_polycount = Some(900);
            let body = sent_to(id, image, base("", id), x, images(&[IMG])).await;
            assert_eq!(body, json!({ "image_url": IMG, "should_texture": false, "enable_pbr": false, "target_polycount": 900 }), "{id}");
        }
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.5/text-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.5/multiview-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/p2/image-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/h3.1/text-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=tripo3d/p1/image-to-3d>
    #[tokio::test]
    async fn tripo_sends_a_face_limit_litegen_can_read_and_both_texture_switches() {
        let id = "fal/tripo-h3.5";
        let mut b = base("a small house", id);
        b.seed = Some(7);
        let body = sent_to(id, "tripo3d/h3.5/text-to-3d", b, extras(&["glb"]), no_images()).await;
        assert_eq!(
            body,
            json!({ "prompt": "a small house", "texture": true, "pbr": true, "face_limit": 2_000_000, "model_seed": 7 }),
            "left to itself H3.5 makes about 5 million faces, more than litegen reads"
        );
        // pbr "If true, texture is also enabled": only both off is untextured,
        // so a texture switched off alone goes out beside the row's pbr.
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        let body = sent_to(id, "tripo3d/h3.5/image-to-3d", base("", id), x, images(&[IMG])).await;
        assert_eq!((&body["texture"], &body["pbr"]), (&json!(false), &json!(true)), "as the quote charges it");
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        x.pbr = Some(false);
        x.extra = Some(json!({ "geometry_quality": "detailed" }));
        let body = sent_to(id, "tripo3d/h3.5/image-to-3d", base("", id), x, images(&[IMG])).await;
        assert_eq!(body, json!({ "image_url": IMG, "texture": false, "pbr": false, "face_limit": 2_000_000, "geometry_quality": "detailed" }));
        let body = sent_to(id, "tripo3d/h3.5/multiview-to-3d", base("", id), extras(&["glb"]), views(&["view-left", "view-front"])).await;
        assert_eq!(body["image_urls"], json!([view_url("front"), view_url("left")]));
        let body = sent_to(id, "tripo3d/h3.5/image-to-3d", base("", id), extras(&["glb"]), views(&["view-front"])).await;
        assert_eq!(body["image_url"], view_url("front"), "multiview takes 2 to 4 images; one is an image");

        for (id, endpoint) in [("fal/tripo-p2", "tripo3d/p2/image-to-3d"), ("fal/tripo-h3.1", "tripo3d/h3.1/image-to-3d")] {
            let body = sent_to(id, endpoint, base("", id), extras(&["glb"]), images(&[IMG])).await;
            assert_eq!(body, json!({ "image_url": IMG, "texture": true, "pbr": true }), "{id}");
        }
        let body = sent_to("fal/tripo-h3.1", "tripo3d/h3.1/text-to-3d", base("a key", "fal/tripo-h3.1"), extras(&["glb"]), no_images()).await;
        assert_eq!(body["prompt"], "a key");
        let body = sent_to("fal/tripo-p1", "tripo3d/p1/image-to-3d", base("", "fal/tripo-p1"), extras(&["glb"]), images(&[IMG])).await;
        assert_eq!(body, json!({ "image_url": IMG, "texture": true }), "P1 has no pbr field");
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin/v2.5>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/hyper3d/rodin/v2.5/text-to-3d/fast>
    #[tokio::test]
    async fn rodin_2_5_takes_one_material_and_its_images_beside_a_prompt() {
        for (id, text, image) in [
            ("fal/hyper3d-rodin-v2.5", "fal-ai/hyper3d/rodin/v2.5/text-to-3d", "fal-ai/hyper3d/rodin/v2.5"),
            ("fal/hyper3d-rodin-v2.5-fast", "fal-ai/hyper3d/rodin/v2.5/text-to-3d/fast", "fal-ai/hyper3d/rodin/v2.5/fast"),
        ] {
            let body = sent_to(id, text, base("a lamp", id), extras(&["glb"]), no_images()).await;
            assert_eq!(body, json!({ "prompt": "a lamp", "geometry_file_format": "glb", "material": "PBR" }), "{id}: never All, which returns two meshes");
            let mut x = extras(&["fbx"]);
            x.pbr = Some(false);
            let body = sent_to(id, image, base("brushed steel", id), x, images(&[IMG, "https://example.com/back.png"])).await;
            assert_eq!(
                body,
                json!({ "prompt": "brushed steel", "image_urls": [IMG, "https://example.com/back.png"], "geometry_file_format": "fbx", "material": "Shaded" }),
                "{id}"
            );
            let mut x = extras(&["glb"]);
            x.texture = Some(false);
            let body = sent_to(id, image, base("", id), x, views(&["view-left", "view-front"])).await;
            assert_eq!(body["material"], "None", "{id}: geometry only");
            assert_eq!(body["image_urls"], json!([view_url("front"), view_url("left")]), "{id}: the first image makes the material");
        }
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/lowpoly/image-to-3d>
    #[tokio::test]
    async fn hyper3d_low_poly_labels_each_view_and_names_its_polygons() {
        let id = "fal/hyper3d-lowpoly";
        let body = sent_to(id, "hyper3d/lowpoly/image-to-3d", base("", id), extras(&["glb"]), views(&["view-top", "view-front", "view-back-right"])).await;
        assert_eq!(
            body,
            json!({
                "image_urls": [view_url("front"), view_url("back-right"), view_url("top")], "image_labels": ["F", "BR", "U"],
                "geometry_file_format": "glb", "material": "Shaded", "mesh_mode": "Quad", "face_count": 4000, "resolution": "Basic",
            })
        );
        let mut x = extras(&["usdz"]);
        x.topology = Some("triangle".into());
        x.pbr = Some(true);
        x.texture_resolution = Some(4096);
        x.target_polycount = Some(800);
        let body = sent_to(id, "hyper3d/lowpoly/image-to-3d", base("rusty", id), x, images(&[IMG])).await;
        assert_eq!(
            body,
            json!({
                "prompt": "rusty", "image_urls": [IMG], "geometry_file_format": "usdz", "material": "PBR", "mesh_mode": "Raw",
                "face_count": 800, "resolution": "High",
            }),
            "an image without a view has no label"
        );
        let mut x = extras(&["glb"]);
        x.texture = Some(false);
        let body = sent_to(id, "hyper3d/lowpoly/text-to-3d", base("a tree", id), x, no_images()).await;
        assert_eq!(body, json!({ "prompt": "a tree", "geometry_file_format": "glb", "material": "None", "mesh_mode": "Quad", "face_count": 4000 }));
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bytedance/seed3d/v3>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis-2>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/v3.0/image-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/v3.0/multi-view-to-3d>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=speridlabs/idol/max>
    #[tokio::test]
    async fn the_image_only_models_take_their_own_fields() {
        let id = "fal/seed3d-v3";
        let body = sent_to(id, "bytedance/seed3d/v3", base("", id), extras(&["glb", "fbx"]), images(&[IMG])).await;
        assert_eq!(body, json!({ "image_url": IMG, "texture": true, "output_format": "glb" }), "its fbx is a zip, so litegen makes the fbx from the glb");
        let mut x = extras(&["usdz"]);
        x.texture = Some(false);
        let body = sent_to(id, "bytedance/seed3d/v3", base("", id), x, views(&["view-bottom", "view-front", "view-right"])).await;
        assert_eq!(
            body,
            json!({ "image_url": view_url("front"), "right_image_url": view_url("right"), "bottom_image_url": view_url("bottom"), "texture": false, "output_format": "usdz" })
        );

        let id = "fal/trellis-2";
        let mut x = extras(&["glb"]);
        x.texture_resolution = Some(4096);
        x.extra = Some(json!({ "resolution": 1536, "decimation_target": 100_000 }));
        let mut b = base("", id);
        b.seed = Some(9);
        let body = sent_to(id, "fal-ai/trellis-2", b, x, images(&[IMG])).await;
        assert_eq!(body, json!({ "image_url": IMG, "texture_size": 4096, "seed": 9, "resolution": 1536, "decimation_target": 100_000 }));

        let id = "fal/hi3d-v3";
        let body = sent_to(id, "hitem3d/hi3d/v3.0/image-to-3d", base("", id), extras(&["glb"]), images(&[IMG])).await;
        assert_eq!(body, json!({ "image_url": IMG, "enable_texture": true, "enable_pbr": true, "export_format": "glb", "face_count": 2_000_000 }));
        let mut x = extras(&["fbx"]);
        x.texture = Some(false);
        x.target_polycount = Some(500_000);
        let body = sent_to(id, "hitem3d/hi3d/v3.0/multi-view-to-3d", base("", id), x, views(&["view-front", "view-back", "view-right"])).await;
        assert_eq!(
            body,
            json!({
                "front_image_url": view_url("front"), "back_image_url": view_url("back"), "right_image_url": view_url("right"),
                "enable_texture": false, "enable_pbr": false, "export_format": "fbx", "face_count": 500_000,
            })
        );

        for (id, endpoint) in [("fal/idol-max", "speridlabs/idol/max"), ("fal/idol-max-turbo", "speridlabs/idol/max/turbo")] {
            let mut x = extras(&["glb"]);
            x.pbr = Some(true);
            let body = sent_to(id, endpoint, base("", id), x, images(&[IMG])).await;
            assert_eq!(body, json!({ "image_url": IMG, "enable_pbr": true }), "{id}: no rig is sent, so none is billed");
        }
    }

    /// Meshy on fal returns every container at once (`model_glb`, and the
    /// rest in `model_urls`): the glb and the promised fbx are downloaded,
    /// and nothing else.
    #[tokio::test]
    async fn a_meshy_result_delivers_the_containers_the_job_wanted() {
        let server = MockServer::start().await;
        let endpoint = "meshy/v7.5/image-to-3d";
        let file = |name: &str| json!({ "url": format!("{}/cdn/{name}", server.uri()), "content_type": "application/octet-stream" });
        mount_get(&server, &status_path(endpoint, "m-1"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(&server, &result_path(endpoint, "m-1"), ResponseTemplate::new(200).set_body_json(json!({
            "model_glb": file("model.glb"),
            "model_urls": { "glb": file("model.glb"), "fbx": file("model.fbx"), "obj": file("model.obj"), "usdz": null },
        }))).await;
        let glb = crate::providers::model3d::glb::generate_cube_glb("an owl");
        mount_get(&server, "/cdn/model.glb", ResponseTemplate::new(200).set_body_bytes(glb.clone())).await;
        mount_get(&server, "/cdn/model.fbx", ResponseTemplate::new(200).set_body_bytes(b"Kaydara FBX Binary  \0".to_vec())).await;
        for (want, formats) in [(json!(["glb", "fbx"]), vec!["glb", "fbx"]), (json!(["glb"]), vec!["glb"])] {
            let mut h = handle("fal/meshy-v7.5", endpoint, "m-1", &server);
            h.stage_context.as_mut().unwrap()["want"] = want;
            let done = provider(&server).poll_status(&h).await.unwrap();
            assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
            assert_eq!(done.files.iter().map(|f| f.format.as_str()).collect::<Vec<_>>(), formats);
            assert_eq!(done.files[0].bytes, glb);
        }
    }

    /// Idol returns two meshes: `game_glb`, the textured one its page sells,
    /// and `model_glb`, the raw vertex-coloured surface behind it.
    #[tokio::test]
    async fn idol_delivers_its_game_ready_mesh() {
        let server = MockServer::start().await;
        let endpoint = "speridlabs/idol/max";
        let file = |name: &str| json!({ "url": format!("{}/cdn/{name}", server.uri()), "content_type": "model/gltf-binary" });
        mount_get(&server, &status_path(endpoint, "i-1"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(&server, &result_path(endpoint, "i-1"), ResponseTemplate::new(200).set_body_json(json!({ "model_glb": file("raw.glb"), "game_glb": file("game.glb") }))).await;
        let game = crate::providers::model3d::glb::generate_cube_glb("a chest");
        mount_get(&server, "/cdn/game.glb", ResponseTemplate::new(200).set_body_bytes(game.clone())).await;
        let done = poll(&server, "fal/idol-max", endpoint, "i-1").await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
        assert_eq!(done.files.len(), 1);
        assert_eq!(done.files[0].bytes, game);
    }

    // ─── Operations: Hyper3D rigging, and painting a mesh ───────────────────

    /// The style images of a texture request.
    fn styles(urls: &[&str]) -> MaterializedRequest {
        MaterializedRequest {
            refs: urls
                .iter()
                .map(|u| MaterializedRef { role: "style".into(), form: MaterializedRefForm::Url(u.to_string()), time_s: None })
                .collect(),
        }
    }

    fn glb_uri(glb: &[u8]) -> String {
        use base64::Engine;
        format!("data:model/gltf-binary;base64,{}", base64::engine::general_purpose::STANDARD.encode(glb))
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/rigging>
    #[tokio::test]
    async fn hyper3d_rigging_names_one_container_and_a_bone_template() {
        let id = "fal/hyper3d-rig";
        let (mut x, glb) = rig_extras(&["glb"], None);
        x.skeleton = Some("avian".into());
        let body = sent_to(id, "hyper3d/rigging", base("", id), x, no_images()).await;
        assert_eq!(body, json!({ "model_url": glb_uri(&glb), "geometry_file_format": "glb", "bone_template": "bird" }));
        let (mut x, glb) = rig_extras(&["glb", "fbx"], None);
        x.extra = Some(json!({ "skinning_method": "core", "bone_template": "kaiju" }));
        let body = sent_to(id, "hyper3d/rigging", base("", id), x, no_images()).await;
        assert_eq!(
            body,
            json!({ "model_url": glb_uri(&glb), "geometry_file_format": "fbx", "skinning_method": "core" }),
            "no skeleton named: Hyper3D picks the template, and an extra cannot name one behind litegen's back"
        );
    }

    #[tokio::test]
    async fn a_hyper3d_rig_is_its_model_mesh_in_the_container_asked_for() {
        let server = MockServer::start().await;
        let endpoint = "hyper3d/rigging";
        let file = |name: &str| json!({ "url": format!("{}/cdn/{name}", server.uri()), "content_type": "application/octet-stream" });
        mount_get(&server, &status_path(endpoint, "r-1"), ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" }))).await;
        mount_get(&server, &result_path(endpoint, "r-1"), ResponseTemplate::new(200).set_body_json(json!({
            "model_mesh": file("rigged.fbx"), "rigged_character_glb": file("rigged.glb"), "textures": [],
        }))).await;
        mount_get(&server, "/cdn/rigged.fbx", ResponseTemplate::new(200).set_body_bytes(b"Kaydara FBX Binary  \0".to_vec())).await;
        let done = poll(&server, "fal/hyper3d-rig", endpoint, "r-1").await.unwrap();
        assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
        assert_eq!(done.files.iter().map(|f| f.format.as_str()).collect::<Vec<_>>(), ["fbx"]);
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7/retexture>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/n1/retexture>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v6-lite/retexture>
    #[tokio::test]
    async fn meshy_retexture_paints_from_a_prompt_or_style_images() {
        let id = "fal/meshy-v7-retexture";
        let (mut x, glb) = rig_extras(&["glb"], None);
        x.keep_uvs = Some(false);
        x.texture_resolution = Some(8192);
        let body = sent_to(id, "meshy/v7/retexture", base("mossy stone", id), x, no_images()).await;
        assert_eq!(
            body,
            json!({ "model_url": glb_uri(&glb), "text_style_prompt": "mossy stone", "enable_pbr": false, "texture_resolution": "8k", "enable_original_uv": false })
        );
        let (x, glb) = rig_extras(&["glb"], None);
        let body = sent_to(id, "meshy/v7/retexture", base("", id), x, styles(&[IMG])).await;
        assert_eq!(
            body,
            json!({ "model_url": glb_uri(&glb), "image_style_url": IMG, "enable_pbr": false, "texture_resolution": "2k", "enable_original_uv": true })
        );
        let (x, _) = rig_extras(&["glb"], None);
        let body = sent_to("fal/meshy-v6-lite-retexture", "meshy/v6-lite/retexture", base("mossy stone", "fal/meshy-v6-lite-retexture"), x, no_images()).await;
        assert_eq!(body["texture_resolution"], "2k");

        // N1 paints from one image or from up to four views of the look.
        let id = "fal/meshy-n1-retexture";
        let (x, glb) = rig_extras(&["glb"], None);
        let body = sent_to(id, "meshy/n1/retexture", base("", id), x, styles(&[IMG])).await;
        assert_eq!(body, json!({ "model_url": glb_uri(&glb), "image_style_url": IMG, "enable_original_uv": true }));
        let (x, glb) = rig_extras(&["glb"], None);
        let body = sent_to(id, "meshy/n1/retexture", base("", id), x, styles(&[IMG, "https://example.com/b.png"])).await;
        assert_eq!(body, json!({ "model_url": glb_uri(&glb), "multiview_image_urls": [IMG, "https://example.com/b.png"], "enable_original_uv": true }));
    }

    /// "If both are provided, image_style_url takes precedence": Meshy would
    /// drop the prompt without a word, so litegen says so instead.
    #[tokio::test]
    async fn meshy_retexture_refuses_a_prompt_beside_a_style_image() {
        let id = "fal/meshy-v7-retexture";
        let server = MockServer::start().await;
        let (x, _) = rig_extras(&["glb"], None);
        let err = provider(&server).generate(&schema(id), &base("mossy stone", id), &x, &styles(&[IMG])).await.unwrap_err();
        assert!(matches!(err, ProviderError::InvalidRequest(ref m) if m.contains("prompt") && m.contains("style")), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
        let mut lax = base("mossy stone", id);
        lax.strict = false;
        let (x, _) = rig_extras(&["glb"], None);
        let body = sent_to(id, "meshy/v7/retexture", lax, x, styles(&[IMG])).await;
        assert!(body.get("text_style_prompt").is_none() && body["image_style_url"] == IMG, "{body}");
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bytedance/seed3d/v3/texture>
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis-2/retexture>
    #[tokio::test]
    async fn seed3d_and_trellis_2_paint_from_one_style_image() {
        let id = "fal/seed3d-v3-texture";
        let (mut x, glb) = rig_extras(&["glb", "usdz"], None);
        x.keep_uvs = Some(true);
        let body = sent_to(id, "bytedance/seed3d/v3/texture", base("", id), x, styles(&[IMG])).await;
        assert_eq!(body, json!({ "mesh_url": glb_uri(&glb), "image_url": IMG, "texture_resolution": "4k", "preserve_uv": true, "output_format": "usdz" }));

        let id = "fal/trellis-2-retexture";
        let (mut x, glb) = rig_extras(&["glb"], None);
        x.extra = Some(json!({ "resolution": 512 }));
        let mut b = base("", id);
        b.seed = Some(3);
        let body = sent_to(id, "fal-ai/trellis-2/retexture", b, x, styles(&[IMG])).await;
        assert_eq!(body, json!({ "mesh_url": glb_uri(&glb), "image_url": IMG, "texture_size": 2048, "seed": 3, "resolution": 512 }));
    }

    // ─── Operations: a low-poly remesh, and a split ─────────────────────────
    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/lowpoly/mesh-to-3d>
    #[tokio::test]
    async fn a_low_poly_remesh_names_its_faces_and_what_becomes_of_the_textures() {
        let (id, endpoint) = ("fal/hyper3d-lowpoly-remesh", "hyper3d/lowpoly/mesh-to-3d");
        let (x, glb) = rig_extras(&["glb"], None);
        let body = sent_to(id, endpoint, base("", id), x, no_images()).await;
        assert_eq!(
            body,
            json!({
                "model_url": glb_uri(&glb), "mesh_mode": "Quad", "face_count": 4_000, "transfer_texture": true, "resolution": "Basic",
                "geometry_file_format": "glb",
            })
        );
        let (mut x, glb) = rig_extras(&["glb", "fbx"], None);
        x.topology = Some("triangle".into());
        x.target_polycount = Some(800);
        x.texture = Some(false);
        x.texture_resolution = Some(4096);
        // A rig comes as a second model, which litegen would not hand out.
        x.extra = Some(json!({ "rigging": true }));
        let body = sent_to(id, endpoint, base("", id), x, no_images()).await;
        assert_eq!(
            body,
            json!({
                "model_url": glb_uri(&glb), "mesh_mode": "Raw", "face_count": 800, "transfer_texture": false, "resolution": "High",
                "geometry_file_format": "fbx",
            })
        );
    }

    // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/split>
    #[tokio::test]
    async fn a_split_is_a_general_one_or_a_characters() {
        let endpoint = "hitem3d/hi3d/split";
        for (id, extra, body) in [
            ("fal/hi3d-split", None, json!({ "model": "general", "export_format": "glb" })),
            ("fal/hi3d-split", Some(json!({ "level": "high" })), json!({ "model": "general", "level": "high", "export_format": "glb" })),
            // The other kind's fields are not this one's, and neither says which kind it is.
            ("fal/hi3d-split", Some(json!({ "part": "a", "model": "character" })), json!({ "model": "general", "export_format": "glb" })),
            ("fal/hi3d-character-split", None, json!({ "model": "character", "export_format": "glb" })),
            ("fal/hi3d-character-split", Some(json!({ "part": "f", "joint": "none" })), json!({ "model": "character", "part": "f", "joint": "none", "export_format": "glb" })),
        ] {
            // Whatever is asked for, a glb is what holds the parts apart.
            let (mut x, glb) = rig_extras(&["glb", "fbx"], None);
            x.extra = extra;
            let mut want = body;
            want["mesh_url"] = json!(glb_uri(&glb));
            assert_eq!(sent_to(id, endpoint, base("", id), x, no_images()).await, want, "{id}");
        }
    }
}
