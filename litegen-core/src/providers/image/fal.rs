use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, with_json, Answer, Call};
use async_trait::async_trait;
use reqwest::{Client, Method};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::capabilities::ModelSchema;
use crate::providers::model3d::fal::{
    fal_refusal, fal_result_refusal, fal_run_refusal, made_by_its_type, made_by_the_run, queue_app, same_origin_url, DEFAULT_QUEUE_BASE,
};
use crate::providers::{
    BaseGenerationRequest, Failure, GenerationOutput, ImageExtras, ImageJobPoll, ImageProvider, Made, ProviderError, ProviderInstanceConfig, SegmentationInput,
    VendorMask,
};
use crate::proxy::materializer::{base64_data_uri, MaterializedRequest};
use crate::types::*;

mod resold;
#[cfg(test)]
mod resold_tests;

/// fal's synchronous host, where the quick models run: the rest are queued
/// ([`FalProvider::queued`]).
const DEFAULT_SYNC_BASE: &str = "https://fal.run";

/// What litegen itself sends in a generation body; `extra` cannot replace it.
/// `num_images` and `sync_mode` are here although litegen sends neither: fal
/// would bill every image it made while litegen keeps one, and a `data:` URI
/// result is not one the adapter fetches.
const OWNED_FIELDS: &[&str] = &[
    "prompt",
    "num_images",
    "image_size",
    "seed",
    "negative_prompt",
    "guidance_scale",
    "num_inference_steps",
    "strength",
    "style",
    "image_url",
    "sync_mode",
    "output_format",
    "format",
    "image_urls",
    "aspect_ratio",
    "resolution",
    "expand_left",
    "expand_top",
    "expand_right",
    "expand_bottom",
    "mask_url",
    "dilate_pixels",
    "colors",
    "bounding_boxes",
    // Bria's names for the prompt, the steps, the container and the canvas.
    "instruction",
    "steps_num",
    "output_type",
    "canvas_size",
    "original_image_size",
    "original_image_location",
    // The person of a try-on, and what they wear or hold (`PersonFields`).
    "human_image_url",
    "garment_image_url",
    "person_image_url",
    "garment_image_urls",
    "product_image_urls",
    // The resold models' own (`resold`).
    "quality",
    "background",
    "reference_image_urls",
    "image_style_references",
    "mask_image_url",
    "product_image_url",
    "rendering_speed",
    "upscale_factor",
    "left",
    "top",
    "right",
    "bottom",
    "skill",
    "style_image_url",
    "subject_image_url",
];

/// The names one endpoint gives the fields most of fal's endpoints share.
struct FieldNames {
    prompt: &'static str,
    steps: &'static str,
    output_format: &'static str,
}

/// `endpoint`'s names for the prompt, the step count and the container:
/// fast-sdxl's container is `format` ("enum": ["jpeg", "png"]); Bria's edits
/// take the prompt as `instruction`, its GenFill the steps as `steps_num`,
/// and its 2x/4x upscaler the container as `output_type`.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/fast-sdxl> (2026-11-03)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/edit> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/virtual-try-on> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/genfill/v2> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/increase-resolution> (2026-12-23)
fn field_names(endpoint: &str) -> FieldNames {
    let shared = FieldNames { prompt: "prompt", steps: "num_inference_steps", output_format: "output_format" };
    match endpoint {
        "fal-ai/fast-sdxl" => FieldNames { output_format: "format", ..shared },
        "bria/fibo-2/edit" | "bria/fibo-edit-1.5/edit" | "bria/fibo-edit-1.5/virtual-try-on" | "bria/fibo-edit-1.5/product-holding" => {
            FieldNames { prompt: "instruction", ..shared }
        }
        "bria/genfill/v2" => FieldNames { prompt: "instruction", steps: "steps_num", ..shared },
        "bria/increase-resolution" => FieldNames { output_format: "output_type", ..shared },
        _ => shared,
    }
}

/// The two fields of an endpoint that dresses a person or puts something in
/// their hands: the person's (litegen's init image), and the garments' or
/// products' (its reference images), a list where the endpoint takes several.
struct PersonFields {
    person: &'static str,
    references: &'static str,
    several: bool,
}

/// `endpoint`'s names for them. `None` for every other endpoint.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/vto> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/virtual-try-on> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/product-holding> (2026-12-23)
fn person_fields(endpoint: &str) -> Option<PersonFields> {
    Some(match endpoint {
        "fal-ai/flux-pro/v1/vto" => PersonFields { person: "human_image_url", references: "garment_image_url", several: false },
        "bria/fibo-edit-1.5/virtual-try-on" => PersonFields { person: "person_image_url", references: "garment_image_urls", several: true },
        "bria/fibo-edit-1.5/product-holding" => PersonFields { person: "person_image_url", references: "product_image_urls", several: true },
        _ => return None,
    })
}

/// The longest description of a `bounding_boxes` entry ("maxLength": 500).
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-12-23)
const MAX_BOX_DESCRIPTION: usize = 500;

/// A layout box in words: an object's own, or a text box's words quoted
/// ("quote the exact wording inside `desc`").
/// @see <https://docs.bfl.ml/flux_3_1/flux31_image_bounding_boxes.md> (2026-12-23)
fn box_description(item: &crate::types::LayoutItem) -> String {
    match item.kind {
        crate::capabilities::LayoutKind::Object => item.prompt.clone().unwrap_or_default(),
        crate::capabilities::LayoutKind::Text => format!("text reading \"{}\"", item.text.as_deref().unwrap_or_default()),
    }
}

/// litegen's layout as the FLUX 3 family's `bounding_boxes` on fal, and the
/// prompt with each box's label: "draw each described object inside its box.
/// Box edges are fractions of the image size, with (0, 0) at the top-left.
/// Name boxes in the prompt by label, e.g. `A red fox <fox> sits under a red
/// umbrella <umbrella>`."
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-12-23)
fn flux_3_boxes(prompt: &str, layout: &[crate::types::LayoutItem]) -> (String, Vec<Value>) {
    let (mut objects, mut texts) = (0, 0);
    let mut named = Vec::new();
    let mut boxes = Vec::new();
    for item in layout {
        let label = match item.kind {
            crate::capabilities::LayoutKind::Object => {
                objects += 1;
                format!("object_{objects}")
            }
            crate::capabilities::LayoutKind::Text => {
                texts += 1;
                format!("text_{texts}")
            }
        };
        let description = box_description(item);
        let b = item.bounds;
        named.push(format!("{description} <{label}>"));
        boxes.push(json!({
            "label": label,
            "description": description,
            "box": { "x_min": b.x, "y_min": b.y, "x_max": (b.x + b.w).min(1.0), "y_max": (b.y + b.h).min(1.0) },
        }));
    }
    (format!("{} It shows {}.", prompt.trim_end(), named.join(", ")), boxes)
}

/// Bria Expand's largest canvas: "Area must be under 25 megapixels."
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/expand> (2026-12-23)
const BRIA_CANVAS_PIXELS: u64 = 25_000_000;

/// Fal.ai image generation provider.
///
/// Routes to model-specific fal endpoints, two ways:
/// - fal's own quick models (FLUX, SDXL, Recraft, Bria, matting and SAM) run in
///   one call on its sync host: `POST https://fal.run/{endpoint}` →
///   `{images: [{url, ...}]}`, "the fastest possible path with no overhead".
/// - The models other vendors make ([`resold`]) take up to minutes, so they
///   are queued: `POST https://queue.fal.run/{endpoint}` → `{request_id,
///   status_url, response_url}`, then polled. A dropped connection loses
///   nothing fal has billed, and a job that outlasts the call is delivered
///   later (docs/async-images.md).
///
/// @see <https://fal.ai/docs/documentation/model-apis/inference/synchronous> — Verbatim: "`run`
///   sends a direct HTTP request to `fal.run`. There is no queue and no status polling."
/// @see <https://fal.ai/explore> — the model index (fal.ai/models 308-redirects here;
///   2026-11-09): per-model API pages documenting each endpoint's input schema
pub struct FalProvider {
    api: VendorApi,
    /// Result downloads: no redirects, so a URL that passed the public-address
    /// check cannot bounce into a private one.
    asset_client: Client,
    /// Whether a result URL must resolve to a public address. Only the tests,
    /// whose mock vendor runs on loopback, turn it off.
    pub(crate) public_assets_only: bool,
    /// How often a queued request is asked about. Only the tests shorten it.
    pub(crate) queue_poll: std::time::Duration,
}

/// Where a queued request is asked about.
struct QueueJob {
    status_url: String,
    response_url: String,
}

impl FalProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("fal", DEFAULT_QUEUE_BASE, crate::providers::model3d::fal::fal_auth(), super::LONGEST_CALL),
            asset_client: super::download_client(),
            public_assets_only: true,
            queue_poll: std::time::Duration::from_secs(1),
        }
    }

    /// The host images RUN on. `providers.fal.api_base` is shared with the
    /// video and 3D adapters, for which it is fal's QUEUE host, so fal's own
    /// queue host means its sync host here, and any other base (a proxy) is
    /// used for both; `options.sync_api_base` names the sync host outright.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> — Verbatim: "Submit
    ///   requests to queue.fal.run"
    pub(crate) fn sync_base(&self) -> String {
        let named = self.api.config().and_then(|c| c.options.as_ref()).and_then(|o| o["sync_api_base"].as_str());
        let base = named.map(|b| b.trim_end_matches('/')).unwrap_or(match self.api.base() {
            DEFAULT_QUEUE_BASE => DEFAULT_SYNC_BASE,
            base => base,
        });
        base.to_string()
    }

    /// The host the resold models are queued on: `providers.fal.api_base`, as
    /// for video and 3D, except that fal's own sync host means its queue host
    /// here.
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-23) — Verbatim:
    ///   "Submit requests to queue.fal.run"
    pub(crate) fn queue_base(&self) -> String {
        match self.api.base() {
            DEFAULT_SYNC_BASE => DEFAULT_QUEUE_BASE.to_string(),
            base => base.to_string(),
        }
    }

    /// Resolve litegen model ID to the Fal endpoint path (e.g. "fal-ai/flux/dev").
    /// `None` for an id with no arm: refused, not billed as FLUX.1 [dev] (L13).
    fn resolve_endpoint(&self, model_id: &str) -> Option<&'static str> {
        let native = if let Some(rest) = model_id.strip_prefix("fal/") { rest } else { model_id };

        Some(match native {
            "flux-schnell" => "fal-ai/flux/schnell",
            "flux-dev" => "fal-ai/flux/dev",
            // FLUX.2 [dev] text-to-image. Without this arm the id fell back to
            // FLUX.1 [dev] below and billed as a different model.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2>
            "flux-2" => "fal-ai/flux-2",
            // FLUX.2 [dev]'s turbo and flash distillations, [pro], [max],
            // [flex], and [klein] 4B / 9B with their base models. Each has an
            // /edit twin (`edit_twin`).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/turbo> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/flash> (2026-11-04)
            "flux-2-turbo" => "fal-ai/flux-2/turbo",
            "flux-2-flash" => "fal-ai/flux-2/flash",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-pro> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-max> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-flex> (2026-11-04)
            "flux-2-pro" => "fal-ai/flux-2-pro",
            "flux-2-max" => "fal-ai/flux-2-max",
            "flux-2-flex" => "fal-ai/flux-2-flex",
            // FLUX.2 [pro] outpaint: `outpaint_body`, no prompt.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-pro/outpaint> (2026-11-04)
            "flux-2-pro-outpaint" => "fal-ai/flux-2-pro/outpaint",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/klein/4b> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/klein/9b/base> (2026-11-04)
            "flux-2-klein-4b" => "fal-ai/flux-2/klein/4b",
            "flux-2-klein-9b" => "fal-ai/flux-2/klein/9b",
            "flux-2-klein-4b-base" => "fal-ai/flux-2/klein/4b/base",
            "flux-2-klein-9b-base" => "fal-ai/flux-2/klein/9b/base",
            "flux-pro" => "fal-ai/flux-pro/v1.1",
            // FLUX.1 [pro] variants (2026-11-04). Kontext starts at its
            // text-to-image path; `kontext_paths` moves images on.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/kontext/text-to-image> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/kontext/max/text-to-image> (2026-11-04)
            "flux-kontext-pro" => "fal-ai/flux-pro/kontext/text-to-image",
            "flux-kontext-max" => "fal-ai/flux-pro/kontext/max/text-to-image",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1.1-ultra> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1.1-ultra/redux> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1.1/redux> (2026-11-04)
            "flux-pro-1.1-ultra" => "fal-ai/flux-pro/v1.1-ultra",
            "flux-pro-1.1-ultra-redux" => "fal-ai/flux-pro/v1.1-ultra/redux",
            "flux-pro-1.1-redux" => "fal-ai/flux-pro/v1.1/redux",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/fill> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/erase> (2026-11-04)
            "flux-pro-fill" => "fal-ai/flux-pro/v1/fill",
            "flux-pro-erase" => "fal-ai/flux-pro/v1/erase",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/vto> (2026-12-23)
            "flux-pro-vto" => "fal-ai/flux-pro/v1/vto",
            "sdxl" | "sdxl-lightning" => "fal-ai/fast-sdxl",
            // No SD 3.5 Medium or AuraFlow arm: fal removed
            // fal-ai/stable-diffusion-v35-medium and fal-ai/aura-flow from its
            // registry, queue OpenAPI and model pages, and both rows were retired
            // 2026-11-16 (`the_retired_auraflow_and_sd35_medium_ids_resolve_to_no_endpoint`).
            // fal renamed `fal-ai/recraft-v3`: its model page 308-redirects to
            // this id and the model registry no longer lists the old one. The
            // input schema is identical, so only the path moves.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v3/text-to-image>
            "recraft-v3" => "fal-ai/recraft/v3/text-to-image",
            // Recraft V4 and V4.1 (2026-11-04): prompt, image_size, colors.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v4/text-to-image> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v4.1/text-to-image> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/v4.1/flash/text-to-image> (2026-11-04)
            "recraft-v4" => "fal-ai/recraft/v4/text-to-image",
            "recraft-v4-pro" => "fal-ai/recraft/v4/pro/text-to-image",
            "recraft-v4-vector" => "fal-ai/recraft/v4/text-to-vector",
            "recraft-v4-pro-vector" => "fal-ai/recraft/v4/pro/text-to-vector",
            "recraft-v4.1" => "fal-ai/recraft/v4.1/text-to-image",
            "recraft-v4.1-pro" => "fal-ai/recraft/v4.1/pro/text-to-image",
            "recraft-v4.1-vector" => "fal-ai/recraft/v4.1/text-to-vector",
            "recraft-v4.1-pro-vector" => "fal-ai/recraft/v4.1/pro/text-to-vector",
            "recraft-v4.1-utility" => "fal-ai/recraft/v4.1/utility/text-to-image",
            "recraft-v4.1-utility-pro" => "fal-ai/recraft/v4.1/utility/pro/text-to-image",
            "recraft-v4.1-flash" => "recraft/v4.1/flash/text-to-image",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/v4.1/flash/v2/text-to-image> (2026-12-23)
            "recraft-v4.1-flash-v2" => "recraft/v4.1/flash/v2/text-to-image",
            // Recraft V4 style references, vectorize and upscale (2026-11-04).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/v4/style/text-to-image> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/upscale/creative> (2026-11-04)
            "recraft-v4-style" => "recraft/v4/style/text-to-image",
            "recraft-v4-style-pro" => "recraft/v4/style/pro/text-to-image",
            "recraft-v4-style-vector" => "recraft/v4/style/text-to-vector",
            "recraft-v4-style-pro-vector" => "recraft/v4/style/pro/text-to-vector",
            "recraft-vectorize" => "fal-ai/recraft/vectorize",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/vectorize/pro> (2026-12-23)
            "recraft-vectorize-pro" => "recraft/vectorize/pro",
            "recraft-upscale-crisp" => "fal-ai/recraft/upscale/crisp",
            "recraft-upscale-creative" => "fal-ai/recraft/upscale/creative",
            // Background removal (PixelGenie L8).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/bria/background/remove>
            "bria-rmbg-2" => "fal-ai/bria/background/remove",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/birefnet/v2>
            "birefnet-v2" => "fal-ai/birefnet/v2",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/rmbg-3> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/remove-background> (2026-12-23)
            "bria-rmbg-3" => "bria/rmbg-3",
            "recraft-remove-background" => "recraft/remove-background",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=pixelcut/background-removal> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/ideogram/remove-background> (2026-12-23)
            "pixelcut-remove-background" => "pixelcut/background-removal",
            "ideogram-remove-background" => "fal-ai/ideogram/remove-background",
            // Bria's FIBO models: a generation and an edit endpoint for 2.0 and 1.5.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/generate> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/edit> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-gen-1.5/text-to-image> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/edit> (2026-12-23)
            "bria-fibo-2" => "bria/fibo-2/generate",
            "bria-fibo-2-edit" => "bria/fibo-2/edit",
            "bria-fibo-gen-1.5" => "bria/fibo-gen-1.5/text-to-image",
            "bria-fibo-edit-1.5" => "bria/fibo-edit-1.5/edit",
            // Bria's image operations.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/genfill/v2> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/eraser> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/expand> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/replace-background> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/increase-resolution> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/upscale/image/exact> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/guided-remove-background> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/extract-object> (2026-12-23)
            "bria-genfill-v2" => "bria/genfill/v2",
            "bria-eraser" => "bria/fibo-edit-1.5/eraser",
            "bria-expand" => "bria/fibo-edit-1.5/expand",
            "bria-replace-background" => "bria/replace-background",
            "bria-increase-resolution" => "bria/increase-resolution",
            "bria-upscale-exact" => "bria/upscale/image/exact",
            "bria-guided-remove-background" => "bria/guided-remove-background",
            "bria-extract-object" => "bria/extract-object",
            // A person (init) and what they wear or hold (references):
            // `person_fields`.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/virtual-try-on> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/product-holding> (2026-12-23)
            "bria-virtual-try-on" => "bria/fibo-edit-1.5/virtual-try-on",
            "bria-product-holding" => "bria/fibo-edit-1.5/product-holding",
            // FLUX 3 (each with an /edit-image twin, `edit_twin`).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-11-04)
            "flux-3-image" => "blackforestlabs/flux-3/text-to-image",
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/text-to-image> (2026-11-04)
            "flux-3-image-klein" => "blackforestlabs/flux-3/klein/text-to-image",
            // Klein base (undistilled), which fal serves only at /lora
            // endpoints. Their `loras` is optional ("Default: []"), and
            // litegen sends none.
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/base/text-to-image/lora> (2026-11-04)
            "flux-3-image-klein-base" => "blackforestlabs/flux-3/klein/base/text-to-image/lora",
            // FLUX 3.1 and its fast mode (each with an /edit-image twin).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/text-to-image> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/fast/text-to-image> (2026-12-23)
            "flux-3.1-image" => "blackforestlabs/flux-3.1/text-to-image",
            "flux-3.1-image-fast" => "blackforestlabs/flux-3.1/fast/text-to-image",
            _ => return resold::find(native).map(resold::Model::own_endpoint),
        })
    }

    /// The edit endpoint a text-to-image endpoint has, which a request with
    /// images goes to ("image_urls … maxItems 10").
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/edit-image> (2026-11-04)
    fn edit_twin(endpoint: &str) -> Option<&'static str> {
        match endpoint {
            "blackforestlabs/flux-3/text-to-image" => Some("blackforestlabs/flux-3/edit-image"),
            "blackforestlabs/flux-3/klein/text-to-image" => Some("blackforestlabs/flux-3/klein/edit-image"),
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/base/edit-image/lora> (2026-11-04)
            "blackforestlabs/flux-3/klein/base/text-to-image/lora" => Some("blackforestlabs/flux-3/klein/base/edit-image/lora"),
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/edit-image> (2026-12-23)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/fast/edit-image> (2026-12-23)
            "blackforestlabs/flux-3.1/text-to-image" => Some("blackforestlabs/flux-3.1/edit-image"),
            "blackforestlabs/flux-3.1/fast/text-to-image" => Some("blackforestlabs/flux-3.1/fast/edit-image"),
            // FLUX.2: `{endpoint}/edit`, "image_urls … A maximum of 4 images"
            // on dev, turbo, flash and klein; [pro], [max] and [flex] state no
            // maximum (the rows keep BFL's 8).
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/edit> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-pro/edit> (2026-11-04)
            // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/klein/9b/base/edit> (2026-11-04)
            "fal-ai/flux-2" => Some("fal-ai/flux-2/edit"),
            "fal-ai/flux-2/turbo" => Some("fal-ai/flux-2/turbo/edit"),
            "fal-ai/flux-2/flash" => Some("fal-ai/flux-2/flash/edit"),
            "fal-ai/flux-2-pro" => Some("fal-ai/flux-2-pro/edit"),
            "fal-ai/flux-2-max" => Some("fal-ai/flux-2-max/edit"),
            "fal-ai/flux-2-flex" => Some("fal-ai/flux-2-flex/edit"),
            "fal-ai/flux-2/klein/4b" => Some("fal-ai/flux-2/klein/4b/edit"),
            "fal-ai/flux-2/klein/9b" => Some("fal-ai/flux-2/klein/9b/edit"),
            "fal-ai/flux-2/klein/4b/base" => Some("fal-ai/flux-2/klein/4b/base/edit"),
            "fal-ai/flux-2/klein/9b/base" => Some("fal-ai/flux-2/klein/9b/base/edit"),
            _ => None,
        }
    }

    /// Where one image goes (`image_url`), and where several go
    /// (`image_urls`), for models whose images have endpoints of their own:
    /// Kontext (two to four at /multi; BFL's input_image … input_image_4) and
    /// Recraft V3 (one, at /image-to-image).
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/kontext/multi> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v3/image-to-image> (2026-11-04)
    fn image_paths(endpoint: &str) -> Option<(&'static str, Option<&'static str>)> {
        match endpoint {
            "fal-ai/flux-pro/kontext/text-to-image" => Some(("fal-ai/flux-pro/kontext", Some("fal-ai/flux-pro/kontext/multi"))),
            "fal-ai/flux-pro/kontext/max/text-to-image" => Some(("fal-ai/flux-pro/kontext/max", Some("fal-ai/flux-pro/kontext/max/multi"))),
            "fal-ai/recraft/v3/text-to-image" => Some(("fal-ai/recraft/v3/image-to-image", None)),
            _ => None,
        }
    }

    /// Endpoints that take their references as one `image_urls` list without
    /// an edit twin: Recraft V4's style endpoints ("image_urls … maxItems 10")
    /// and Bria's FIBO edits ("1-4 images to edit").
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/v4/style/text-to-image> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/edit> (2026-12-23)
    fn lists_images(endpoint: &str) -> bool {
        matches!(
            endpoint,
            "recraft/v4/style/text-to-image"
                | "recraft/v4/style/pro/text-to-image"
                | "recraft/v4/style/text-to-vector"
                | "recraft/v4/style/pro/text-to-vector"
                | "bria/fibo-2/edit"
                | "bria/fibo-edit-1.5/edit"
        )
    }

    /// litegen's tier as `endpoint` names it, for the rows that declare a
    /// `resolution`: FLUX 3 and 3.1 Image "768sq", "1k", "1.5k", "2k", "4k";
    /// FIBO 2 "1K" ("about one megapixel") and "2K"; FIBO Gen 1.5 "1MP" and
    /// "4MP". Which of them a row offers is the catalog's to say.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/generate> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-gen-1.5/text-to-image> (2026-12-23)
    fn vendor_tier(endpoint: &str, tier: &str) -> Option<&'static str> {
        match (endpoint, tier) {
            ("bria/fibo-2/generate", "1K") => Some("1K"),
            ("bria/fibo-2/generate", "2K") => Some("2K"),
            ("bria/fibo-gen-1.5/text-to-image", "1K") => Some("1MP"),
            ("bria/fibo-gen-1.5/text-to-image", "2K") => Some("4MP"),
            ("bria/fibo-2/generate" | "bria/fibo-gen-1.5/text-to-image", _) => None,
            (_, "0.75K") => Some("768sq"),
            (_, "1K") => Some("1k"),
            (_, "1.5K") => Some("1.5k"),
            (_, "2K") => Some("2k"),
            (_, "4K") => Some("4k"),
            _ => None,
        }
    }

    /// Whether `endpoint` can't run without `mask_url`. Bria's FIBO edits take
    /// one and don't need it.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/fill> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/eraser> (2026-12-23)
    fn needs_mask(endpoint: &str) -> bool {
        matches!(endpoint, "fal-ai/flux-pro/v1/fill" | "fal-ai/flux-pro/v1/erase" | "bria/genfill/v2" | "bria/fibo-edit-1.5/eraser")
    }

    /// Whether a model's requests run on fal's queue, so that a job can
    /// outlast the call that made it: the resold models, and FLUX 3 and 3.1
    /// Image, whose "4k can take several minutes".
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-12-23)
    pub(crate) fn queued(model_id: &str) -> bool {
        resold::find(model_id).is_some() || matches!(model_id, "fal/flux-3-image" | "fal/flux-3.1-image" | "fal/flux-3.1-image-fast")
    }

    /// A result file's bytes: decoded from a `data:` URI (`sync_mode`), or
    /// fetched without the key.
    async fn result_bytes(&self, at: &str) -> Result<Vec<u8>, super::NoImage> {
        if at.starts_with("data:") {
            return super::inline_image(at, "fal");
        }
        super::fetch_result(&self.asset_client, at, self.public_assets_only, "fal").await
    }

    /// Run `endpoint` in one call on fal's sync host. Which of its errors may be
    /// sent again, and which it may bill, is fal's to say ([`fal_run_refusal`]).
    ///
    /// @see <https://fal.ai/docs/api-reference/inference-api/sync/run.md> — Verbatim: "fal does not
    ///   retry synchronous requests. If a request fails because of a temporary error, the response
    ///   has `X-Fal-Needs-Retry: 1`."
    async fn run(&self, endpoint: &str, body: Value) -> Result<Value, ProviderError> {
        self.post(&format!("{}/{endpoint}", self.sync_base()), body).await?.json_unless(fal_run_refusal)
    }

    /// POST `body` to `url`, which runs it now or puts it in the queue, and bills.
    async fn post(&self, url: &str, body: Value) -> Result<Answer, ProviderError> {
        send(with_json(self.api.request_to(Method::POST, url)?, body), "fal", Call::Billed).await
    }

    /// Queue `endpoint`. fal has the request once it names a `request_id`: that
    /// is recorded with its endpoint and the queue URLs fal gave, so the router
    /// never sends it again, and `poll_job` can ask about it later. The URLs it
    /// is asked at aren't recorded: a proxy's hold the operator's `api_base`,
    /// with the user name and password in it.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-23) — Verbatim:
    ///   "The submit response includes the `request_id` and convenience URLs for tracking the request"
    async fn queue(&self, endpoint: &str, body: Value, vendor_job: &crate::providers::VendorJobSink) -> Result<QueueJob, ProviderError> {
        let taken = self.post(&format!("{}/{endpoint}", self.queue_base()), body).await?.json_unless(fal_refusal)?;
        let id = job_id(&taken, "/request_id", "fal")?;
        vendor_job.record_resumable(&id, json!({ "endpoint": endpoint, "status_url": taken["status_url"], "response_url": taken["response_url"] }));
        Ok(self.queue_job(endpoint, &id, &taken))
    }

    /// Queue `endpoint` for `model`, and wait for the image it makes.
    async fn run_queued(&self, model: &str, endpoint: &str, body: Value, extras: &ImageExtras) -> Result<GenerationOutput, ProviderError> {
        let job = self.queue(endpoint, body, &extras.vendor_job).await?;
        super::wait_for(self.queue_poll, || self.look(&job), |answer| self.answer_image(model, answer)).await
    }

    /// Request `id`'s queue URLs: the ones in `urls` while they are on the
    /// configured queue's origin (the key goes with every call), else rebuilt
    /// from the endpoint's owner and app.
    fn queue_job(&self, endpoint: &str, id: &str, urls: &Value) -> QueueJob {
        let queue = self.queue_base();
        let own = format!("{queue}/{}/requests/{id}", queue_app(endpoint));
        let given = |field: &str| same_origin_url(&queue, urls[field].as_str());
        QueueJob { status_url: given("status_url").unwrap_or_else(|| format!("{own}/status")), response_url: given("response_url").unwrap_or(own) }
    }

    /// Ask about a queued request: what it made, once it is done. A run that
    /// failed is COMPLETED with `error`; one fal refused stores a non-2xx
    /// answer. Neither is worth a second, billed run.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-23) — Verbatim:
    ///   "The request moves through three states before completion"; `error`: "present only if the
    ///   request failed (only when `COMPLETED`)"
    async fn look(&self, job: &QueueJob) -> Result<Option<Value>, ProviderError> {
        let ask = |url: &str| Ok::<_, ProviderError>(super::ask(self.api.request_to(Method::GET, url)?, "fal"));
        let status = ask(&job.status_url)?.await?.json_unless(fal_refusal)?;
        match status["status"].as_str() {
            Some("IN_QUEUE" | "IN_PROGRESS") => return Ok(None),
            Some("COMPLETED") => {}
            other => return Err(super::unknown_state("fal", other)),
        }
        if let Some(why) = status["error"].as_str().filter(|e| !e.is_empty()) {
            let kind = status["error_type"].as_str().map(|t| format!(" ({t})")).unwrap_or_default();
            return Err(super::failed(Failure::new(format!("Fal failed the request: {why}{kind}"), made_by_its_type(&status)), &status));
        }
        let answer = ask(&job.response_url)?.await?;
        let made = made_by_the_run(&answer);
        answer.json_unless(fal_result_refusal).map(Some).map_err(|e| if made == Made::Nothing { e.by_vendor() } else { e })
    }

    /// One image in, one `image` out: background removal (PixelGenie L8,
    /// `sync_mode` on), Recraft's vectorizers and upscalers and Bria's 2x/4x
    /// upscaler. Only the image, the endpoint's own knobs from `extra`, then
    /// the asked container under the endpoint's name for it, so `extra` cannot
    /// change it. RMBG 2.0's optional `prompt` is billed $0.03 instead of
    /// $0.018, and litegen's background removal takes none, so neither RMBG is
    /// sent one.
    async fn image_op(
        &self,
        endpoint: &str,
        container: &str,
        model: &ModelSchema,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        // The init image (the preflight refused a request without one).
        let image_url = materialized.refs.iter().find(|r| r.role == "init").map(|r| r.form.to_url());
        let mut body = json!({ "image_url": image_url });
        if model.capabilities.background_removal {
            body["sync_mode"] = Value::Bool(true);
        }
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }
        if let Some(f) = extras.output_format.as_deref() {
            body[container] = Value::String(f.to_string());
        }
        let answer = self.run(endpoint, body).await?;
        Ok(self.answer_image(&model.id, answer).await?)
    }

    /// FLUX.2 [pro] outpaint's body: the init image, and the pixels to add to
    /// each side as `expand_left`, `expand_top`, `expand_right` and
    /// `expand_bottom` ("Pixels to expand on the left of the image", 0-2048).
    /// The endpoint takes no prompt. `extra` adds `mode` and `auto_crop` but
    /// can't change a side; then the asked container.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-pro/outpaint> (2026-11-04)
    fn outpaint_body(extras: &ImageExtras, materialized: &MaterializedRequest) -> Value {
        // The init image and the sides (the preflight refused a request
        // without either).
        let image_url = materialized.refs.iter().find(|r| r.role == "init").map(|r| r.form.to_url());
        let e = extras.expand.unwrap_or_default();
        let mut body = json!({
            "image_url": image_url,
            "expand_left": e.left,
            "expand_top": e.top,
            "expand_right": e.right,
            "expand_bottom": e.bottom,
        });
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }
        if let Some(f) = extras.output_format.as_deref() {
            body["output_format"] = Value::String(f.to_string());
        }
        body
    }

    /// Bria Expand's body: the init image, and litegen's `expand` as the
    /// canvas Bria takes: `canvas_size` [width, height] with the original at
    /// `original_image_location` [x, y], at its own size, which is read from
    /// its bytes (the row's images come as base64). "What should appear in the
    /// expanded area" is the prompt, left out when there is none. A canvas of
    /// 25 megapixels or more is refused here, since only the bytes say how
    /// large the image is.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/expand> (2026-12-23)
    fn bria_expand_body(
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Value, ProviderError> {
        let refuse = |why: &str| ProviderError::InvalidRequest(format!("{}: {why}", model.id));
        let init = materialized.refs.iter().find(|r| r.role == "init").map(|r| &r.form);
        let init = init.ok_or_else(|| refuse("needs an init image"))?;
        let bytes = init.bytes().ok_or_else(|| refuse("the init image's bytes could not be read"))?;
        let (w, h) = crate::util::content::image_size(&bytes).ok_or_else(|| refuse("the init image's size could not be read"))?;
        let e = extras.expand.unwrap_or_default();
        let canvas = [u64::from(w) + u64::from(e.left) + u64::from(e.right), u64::from(h) + u64::from(e.top) + u64::from(e.bottom)];
        if canvas[0] * canvas[1] >= BRIA_CANVAS_PIXELS {
            return Err(refuse(&format!("the expanded canvas must be under 25 megapixels; this one is {} x {}", canvas[0], canvas[1])));
        }
        let mut body = json!({
            "image_url": init.to_url(),
            "canvas_size": canvas,
            "original_image_size": [w, h],
            "original_image_location": [e.left, e.top],
        });
        if !base.prompt.trim().is_empty() {
            body["prompt"] = Value::String(base.prompt.clone());
        }
        if let Some(seed) = base.seed {
            body["seed"] = json!(seed);
        }
        if let Some(obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                obj.insert(k.clone(), v.clone());
            }
        }
        Ok(body)
    }

    /// Whether `endpoint` takes one init image and its own knobs, with no
    /// prompt and no seed, answering one `image`: background removal
    /// (`sync_mode` on), Recraft's vectorizers and upscalers, and Bria's 2x/4x
    /// upscaler.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/vectorize> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/increase-resolution> (2026-12-23)
    fn image_op_endpoint(model: &ModelSchema, endpoint: &str) -> bool {
        model.capabilities.background_removal
            || matches!(
                endpoint,
                "fal-ai/recraft/vectorize"
                    | "recraft/vectorize/pro"
                    | "fal-ai/recraft/upscale/crisp"
                    | "fal-ai/recraft/upscale/creative"
                    | "bria/increase-resolution"
            )
    }

    /// The endpoint of the model's own a request goes to, by its images' roles,
    /// and whether it takes them as a list (`image_urls`): the model's edit twin
    /// when it carries images, Kontext's and Recraft V3's own path for one image
    /// or `/multi` for more.
    fn image_endpoint(&self, model: &ModelSchema, roles: &[&str]) -> Option<(&'static str, bool)> {
        let own = self.resolve_endpoint(&model.id)?;
        let twin = Self::edit_twin(own);
        let images = roles.iter().filter(|role| **role != "mask").count();
        Some(match Self::image_paths(own) {
            Some((one, _)) if images == 1 => (one, false),
            Some((_, Some(many))) if images > 1 => (many, true),
            _ => (twin.filter(|_| !roles.is_empty()).unwrap_or(own), twin.is_some() || Self::lists_images(own)),
        })
    }

    /// `endpoint` of the row `model_id`, or the one its operator mapped the row
    /// to: fal names a model by its endpoint, so a mapping replaces the path.
    /// What a request carries, and under which names, stays the row's.
    fn wire<'a>(&'a self, model_id: &str, endpoint: &'a str) -> &'a str {
        self.api.wire_model(model_id, endpoint)
    }

    /// Nano Banana 3's segmentation: the one thing a text prompt names, cut out
    /// where it stands ("One or more target object descriptions to extract onto
    /// transparent RGBA PNGs"; "`original` preserves canvas coordinates"). The
    /// cutout's alpha is the mask, since the object may be as dark as nothing.
    /// It runs on the queue, as the model's other endpoints do.
    ///
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=google/nano-banana-3/segment> (2026-12-23)
    async fn segment_by_name(&self, model: &ModelSchema, endpoint: &str, input: &SegmentationInput) -> Result<Vec<VendorMask>, ProviderError> {
        let [SegmentationPrompt::Text { text }] = input.prompts.as_slice() else {
            return Err(ProviderError::InvalidRequest(format!("{}: takes one text prompt, naming the thing to select", model.id)));
        };
        let body = json!({
            "image_url": picture(input),
            "objects": [text],
            "placement": "original",
            // fal's default, said because it is what the row's price is for.
            "resolution": "2K",
        });
        let job = self.queue(self.wire(&model.id, endpoint), body, &Default::default()).await?;
        let answer = super::wait_until_done(self.queue_poll, || self.look(&job)).await?;
        let Some(at) = answer["images"][0]["url"].as_str() else { return Ok(Vec::new()) };
        let cutout = self.result_bytes(at).await?;
        let memory = crate::util::content::picture_memory([&cutout[..]]);
        let mask = crate::util::blocking::image_work(memory, move || cutout_mask(&cutout)).await.unwrap_or_else(|e| {
            tracing::error!(error = %e, "reading a cutout of fal's failed");
            Err("Fal's cutout could not be read".into())
        });
        match mask {
            Ok(bytes) => Ok(vec![VendorMask { bytes, score: None }]),
            Err(why) => Err(super::failed(why, &answer)),
        }
    }

    /// The image of fal's answer, downloaded: the first of `images`
    /// (`{images: [{url, content_type}]}`), else the one `image` that the
    /// one-image operations and every Bria endpoint answer with (Bria's
    /// `images` can be empty beside it).
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/generate> (2026-12-23) —
    ///   FiboGenerateOutput requires `image`; `images` has "default": []
    async fn answer_image(&self, model: &str, answer: Value) -> Result<GenerationOutput, super::NoImage> {
        let listed = answer["images"].as_array().and_then(|images| images.first());
        let made = listed.unwrap_or(&answer["image"]);
        let image_url = made["url"].as_str().ok_or_else(|| super::failed(super::by_its_list(&answer["images"], "Fal response has no image"), &answer))?;
        let image_bytes = self.result_bytes(image_url).await?;
        let mut metadata = HashMap::from([("model".to_string(), json!(model))]);
        // A `sync_mode` answer is the image itself, as a `data:` URI.
        if !image_url.starts_with("data:") {
            metadata.insert("url".to_string(), json!(image_url));
        }
        // fal's own label, or its defaults: jpeg for a generated list, png for
        // an operation.
        let otherwise = made["content_type"].as_str().unwrap_or(if listed.is_some() { "image/jpeg" } else { "image/png" });
        Ok(super::output(image_bytes, otherwise, metadata))
    }
}

/// The picture a segmentation works on, as fal takes an upload.
fn picture(input: &SegmentationInput) -> String {
    use base64::Engine;
    base64_data_uri(&base64::engine::general_purpose::STANDARD.encode(&input.image), Some(&input.content_type))
}

/// The mask of a cutout: its alpha, as a PNG.
fn cutout_mask(cutout: &[u8]) -> Result<Vec<u8>, String> {
    use crate::util::content::{decode_image, image_error};
    let cutout = decode_image(cutout).map_err(|e| format!("Fal's cutout {}", image_error(&e)))?.to_rgba8();
    if cutout.pixels().all(|p| p[3] == 255) {
        return Err("Fal's cutout has no transparent background to tell the object from".into());
    }
    let mask = image::GrayImage::from_fn(cutout.width(), cutout.height(), |x, y| image::Luma([cutout.get_pixel(x, y)[3]]));
    let mut png = Vec::new();
    mask.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| format!("the mask could not be written: {e}"))?;
    Ok(png)
}

/// fal's segmentation endpoints (PixelGenie L7), by catalog id. SAM 3 and
/// SAM 3.1 publish the same input; Nano Banana 3 takes words
/// ([`FalProvider::segment_by_name`]).
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/sam-3/image>
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/sam-3-1/image>
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=google/nano-banana-3/segment> (2026-12-23)
pub(crate) const SEGMENT_MODELS: &[(&str, &str)] =
    &[("fal/sam-3", "fal-ai/sam-3/image"), ("fal/sam-3.1", "fal-ai/sam-3-1/image"), (NANO_BANANA_SEGMENT, "google/nano-banana-3/segment")];
const NANO_BANANA_SEGMENT: &str = "fal/nano-banana-3-segment";

fn segment_endpoint(model_id: &str) -> Option<&'static str> {
    SEGMENT_MODELS.iter().find(|(id, _)| *id == model_id).map(|(_, e)| *e)
}

impl Default for FalProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ImageProvider for FalProvider {
    fn name(&self) -> &str {
        "fal"
    }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    /// What fal's endpoints can't take, refused before anything is quoted,
    /// reserved or sent; `generate` asks it first, with a mask litegen drew
    /// from a region among the images:
    /// - a row whose init image is required (every edit and operation): that
    ///   image;
    /// - the outpainters: `expand` with a side above 0;
    /// - a tier the endpoint names, where it takes one;
    /// - fill, erase, GenFill and Eraser: `mask_url`, a mask or a region drawn
    ///   as one;
    /// - a FIBO edit: one image with a mask ("Single-image requests only"), and
    ///   two or more with an aspect ratio ("A single image always keeps its own
    ///   ratio");
    /// - FIBO 2: a style, or a reference image ("not with 'image_url'");
    /// - a layout box described in at most 500 characters;
    /// - what a resold model's endpoints don't take together ([`resold::Model::refusal`]).
    fn preflight(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Result<(), ProviderError> {
        // The row's own endpoint: a mapping replaces the path, not what the model takes.
        let Some(own) = self.resolve_endpoint(&model.id) else { return Ok(()) };
        let refuse = |why: String| Err(ProviderError::InvalidRequest(why));
        // The validator refuses this first. Without an image, some of Bria's
        // endpoints run on (and bill) a sample of their own (`image_url` has a
        // default), so it is never left to them.
        let needs_init = model.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).is_some_and(|r| r.required);
        if needs_init && !roles.contains(&"init") {
            return refuse(format!("{} needs an init image", model.id));
        }
        if let Some(resold) = resold::find(&model.id) {
            return resold.refusal(base, extras, roles).map_or(Ok(()), |why| refuse(format!("{}: {why}", model.id)));
        }
        if Self::image_op_endpoint(model, own) {
            return Ok(());
        }
        if model.params.contains_key("expand") {
            if !extras.expand.is_some_and(|e| e.left + e.top + e.right + e.bottom > 0) {
                return refuse(format!("{}: say how many pixels to add to at least one side (`expand`)", model.id));
            }
            return Ok(());
        }
        if let Some(tier) = extras.resolution.as_deref().filter(|t| Self::vendor_tier(own, t).is_none()) {
            return refuse(format!("{}: fal has no {tier} tier for it", model.id));
        }
        let masked = roles.contains(&"mask");
        if Self::needs_mask(own) && !masked {
            return refuse(format!("{}: send a mask, or a region to edit", model.id));
        }
        let images = roles.iter().filter(|role| **role != "mask").count();
        match own {
            "bria/fibo-2/edit" | "bria/fibo-edit-1.5/edit" => {
                if masked && images > 1 {
                    return refuse(format!("{}: a mask edits a single image; send one, or no mask", model.id));
                }
                if images == 1 && extras.aspect_ratio.is_some() {
                    return refuse(format!("{}: keeps a single image's framing: an aspect_ratio needs at least 2 images", model.id));
                }
            }
            "bria/fibo-2/generate" if images > 0 && extras.style.is_some() => {
                return refuse(format!("{}: a style can't go with a reference image", model.id));
            }
            _ => {}
        }
        if let Some(i) = extras.layout.iter().flatten().position(|item| box_description(item).chars().count() > MAX_BOX_DESCRIPTION) {
            return refuse(format!("{}: layout box {i} is described in more than {MAX_BOX_DESCRIPTION} characters", model.id));
        }
        Ok(())
    }

    fn resumable(&self, model: &ModelSchema) -> bool {
        Self::queued(&model.id)
    }

    /// One look at a queued request, read as `generate` reads it.
    async fn poll_job(&self, model: &str, job: &str, resume: Option<&Value>) -> Result<ImageJobPoll, ProviderError> {
        // An older record names no endpoint: then it is the row's.
        let sent_to = resume.and_then(|noted| noted["endpoint"].as_str());
        let endpoint = sent_to.unwrap_or_else(|| self.wire(model, self.resolve_endpoint(model).unwrap_or_default()));
        let job = self.queue_job(endpoint, job, resume.unwrap_or(&Value::Null));
        super::look_again(self.look(&job), |answer| self.answer_image(model, answer)).await
    }

    /// Run a model: on the queue ([`queued`](FalProvider::queued)), or
    /// synchronously via `POST {fal.run}/{endpoint}`.
    ///
    /// @see <https://fal.ai/docs/documentation/model-apis/inference/synchronous> — synchronous run;
    ///   `Authorization: Key <token>`, JSON body, and the `{images: [{url, content_type}]}` response
    ///   shape this method parses.
    /// @see <https://fal.ai/explore> — the model index (fal.ai/models 308-redirects here;
    ///   2026-11-09): per-model pages proving the `image_size`, `seed`, `guidance_scale`,
    ///   `num_inference_steps`, `strength`, and `image_url` input fields.
    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &ImageExtras,
        materialized: &MaterializedRequest,
    ) -> Result<GenerationOutput, ProviderError> {
        let own = self.resolve_endpoint(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "fal".into() })?;
        let names = field_names(own);
        // The quote asked the same before anything was reserved; here a mask
        // litegen drew from a region is among the images too.
        let roles = materialized.roles();
        self.preflight(model, base, extras, &roles)?;
        if let Some(resold) = resold::find(&model.id) {
            let body = resold.body(model, base, extras, &materialized.refs)?;
            return self.run_queued(&model.id, self.wire(&model.id, resold.endpoint(&roles)), body, extras).await;
        }
        if Self::image_op_endpoint(model, own) {
            return self.image_op(self.wire(&model.id, own), names.output_format, model, extras, materialized).await;
        }
        // An outpainter has a body of its own: FLUX.2 [pro] takes each side's
        // pixels, Bria the canvas they make.
        if model.params.contains_key("expand") {
            let body = match own {
                "bria/fibo-edit-1.5/expand" => Self::bria_expand_body(model, base, extras, materialized)?,
                _ => Self::outpaint_body(extras, materialized),
            };
            let answer = self.run(self.wire(&model.id, own), body).await?;
            return Ok(self.answer_image(&model.id, answer).await?);
        }
        // A request with images goes to the model's edit twin, as one
        // `image_urls` list, or (Kontext, Recraft V3) to its own path.
        let Some((endpoint, image_list)) = self.image_endpoint(model, &roles) else {
            return Err(ProviderError::ModelNotSupported { model: model.id.clone(), provider: "fal".into() });
        };

        // Build request body. A row that takes no prompt (erase) sends none:
        // its endpoint has no such field. Nor do Bria's people endpoints get a
        // blank one: it is appended to an instruction of their own.
        let person = person_fields(own);
        let no_prompt = model.prompt.max_length == Some(0) || (person.is_some() && base.prompt.trim().is_empty());
        let mut body = if no_prompt { json!({}) } else { json!({ (names.prompt): base.prompt }) };

        // Layout boxes (3D doc §4) on the FLUX 3 family's text-to-image rows,
        // each named in the prompt.
        if let Some(layout) = extras.layout.as_deref().filter(|_| model.params.contains_key("layout")) {
            let (prompt, boxes) = flux_3_boxes(&base.prompt, layout);
            body[names.prompt] = Value::String(prompt);
            body["bounding_boxes"] = Value::Array(boxes);
        }

        // Fal models use image_size: {width, height}
        if let Some((w, h)) = super::asked_size(extras) {
            body["image_size"] = json!({ "width": w, "height": h });
        }

        // No `num_images`: every carried endpoint defaults to 1, and litegen
        // returns (and bills) one image — fal would bill every one it made.

        if let Some(seed) = base.seed {
            body["seed"] = Value::Number(seed.into());
        }

        if let Some(np) = base.negative_prompt.as_deref() {
            body["negative_prompt"] = Value::String(np.to_string());
        }

        if let Some(gc) = extras.guidance_scale {
            body["guidance_scale"] = json!(gc);
        }

        if let Some(steps) = extras.steps {
            body[names.steps] = Value::Number(steps.into());
        }

        if let Some(strength) = extras.strength {
            body["strength"] = json!(strength);
        }

        // Style (e.g. recraft-v3: realistic_image, digital_illustration, vector_illustration)
        if let Some(style) = extras.style.as_deref() {
            body["style"] = Value::String(style.to_string());
        }
        // Recraft V3's text-to-image takes neither `strength` nor
        // `negative_prompt`; only its /image-to-image twin does.
        if endpoint == "fal-ai/recraft/v3/text-to-image" {
            if let Some(o) = body.as_object_mut() {
                o.remove("strength");
                o.remove("negative_prompt");
            }
        }

        // PixelGenie L16: a palette as Recraft's preferred `colors`
        // ([{r, g, b}], a hint) on the rows that declare one.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v4.1/text-to-image> (2026-11-04)
        if let Some(palette) = extras.palette.as_ref() {
            let colors: Vec<Value> = palette
                .iter()
                .filter_map(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                .map(|v| json!({ "r": (v >> 16) & 0xff, "g": (v >> 8) & 0xff, "b": v & 0xff }))
                .collect();
            body["colors"] = Value::Array(colors);
        }

        // `aspect_ratio` reaches only rows that declare it (FLUX 3 and 3.1
        // Image, Kontext, ultra, FIBO), and each of their endpoints takes it.
        if let Some(ar) = extras.aspect_ratio.as_deref() {
            body["aspect_ratio"] = Value::String(ar.to_string());
        }
        // The endpoint's own tier spelling (Klein's rows declare none: it
        // takes `image_size`).
        if let Some(t) = extras.resolution.as_deref().and_then(|t| Self::vendor_tier(own, t)) {
            body["resolution"] = Value::String(t.to_string());
        }

        // Reference images (URL format for Fal): one `image_url`, or the edit
        // twin's `image_urls` list in order. A mask (already in the row's
        // convention) goes alone as `mask_url`.
        let mut urls = Vec::new();
        let mut mask_url = None;
        for r in &materialized.refs {
            let url = r.form.to_url();
            if r.role == "mask" {
                mask_url = Some(url);
            } else if let Some(fields) = person.as_ref().filter(|_| r.role == "init") {
                body[fields.person] = Value::String(url);
            } else {
                urls.push(url);
            }
        }
        if let Some(fields) = person {
            body[fields.references] = if fields.several { json!(urls) } else { json!(urls.pop()) };
        } else if image_list {
            if !urls.is_empty() {
                body["image_urls"] = json!(urls);
            }
        } else if let Some(last) = urls.pop() {
            body["image_url"] = Value::String(last);
        }
        // Fill and erase need theirs (the preflight refused a request without).
        if let Some(mask) = mask_url {
            body["mask_url"] = Value::String(mask);
        }
        // Erase grows its mask itself (the row's `native_grow`): the growth
        // asked for, or 0, never fal's own 10.
        // @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/erase> (2026-12-23) —
        //   dilate_pixels: "Number of pixels to expand the mask edges by", 0 to 100, "default": 10
        if let Some(px) = extras.edit.as_ref().and_then(|e| e.vendor_grow_px) {
            body["dilate_pixels"] = json!(px);
        }

        // `extra` adds the endpoint's own knobs; it cannot replace a field
        // litegen sets (rule 11), which lax mode would otherwise let it.
        if let Some(body_obj) = body.as_object_mut() {
            for (k, v) in crate::providers::extra_fields(extras.extra.as_ref(), |k| OWNED_FIELDS.contains(&k)) {
                body_obj.insert(k.clone(), v.clone());
            }
        }
        // PixelGenie L9: the asked container, under the endpoint's own name
        // for it (`field_names`).
        if let Some(f) = extras.output_format.as_deref() {
            body[names.output_format] = Value::String(f.to_string());
        }

        let endpoint = self.wire(&model.id, endpoint);
        if Self::queued(&model.id) {
            return self.run_queued(&model.id, endpoint, body, extras).await;
        }
        let answer = self.run(endpoint, body).await?;
        Ok(self.answer_image(&model.id, answer).await?)
    }

    /// Promptable segmentation on SAM 3 and SAM 3.1 (PixelGenie L7), run
    /// synchronously like `generate`. Points and boxes go as one object
    /// (`object_id` 1), boxes as corners; a text prompt asks for every
    /// instance. `sync_mode` returns masks as data URIs; one that comes as a
    /// URL is downloaded without the key.
    ///
    /// @see <https://fal.ai/models/fal-ai/sam-3/image/api> — the endpoint and its examples
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/sam-3/image> — `prompt`
    ///   (default "wheel"), `point_prompts`, `box_prompts` (`x_min`…`y_max`, "use object_id to group
    ///   boxes for the same object"), `return_multiple_masks`, `max_masks` 1–32, `apply_mask`,
    ///   `include_scores`, `sync_mode`; output `masks`, `scores`, `metadata[{index, score}]`
    async fn segment(&self, model: &ModelSchema, input: &SegmentationInput) -> Result<Vec<VendorMask>, ProviderError> {
        let endpoint = segment_endpoint(&model.id).ok_or_else(|| ProviderError::ModelNotSupported { model: model.id.clone(), provider: "fal".into() })?;
        if model.id == NANO_BANANA_SEGMENT {
            return self.segment_by_name(model, endpoint, input).await;
        }
        let (mut text, mut points, mut boxes) = (None, Vec::new(), Vec::new());
        for p in &input.prompts {
            match p {
                SegmentationPrompt::Point { x, y, label } => points.push(json!({ "x": x, "y": y, "label": label, "object_id": 1 })),
                SegmentationPrompt::Box { x, y, w, h } => boxes.push(json!({ "x_min": x, "y_min": y, "x_max": x + w, "y_max": y + h, "object_id": 1 })),
                SegmentationPrompt::Text { text: t } => text = Some(t.clone()),
            }
        }
        let mut body = json!({
            "image_url": picture(input),
            // The schema's default prompt is "wheel": a request without text sends none.
            "prompt": text.clone().unwrap_or_default(),
            "point_prompts": points,
            "box_prompts": boxes,
            "return_multiple_masks": text.is_some(),
            "apply_mask": false,
            "include_scores": true,
            "sync_mode": true,
            "output_format": "png",
        });
        if text.is_some() {
            body["max_masks"] = json!(input.max_masks);
        }
        let answer = self.run(self.wire(&model.id, endpoint), body).await?;
        let masks = answer["masks"].as_array().ok_or_else(|| super::failed("Fal response missing masks", &answer))?;
        let mut out = Vec::with_capacity(masks.len());
        for (i, m) in masks.iter().enumerate() {
            let at = m["url"].as_str().ok_or_else(|| super::failed(format!("Fal mask {i} has no url"), &answer))?;
            let bytes = self.result_bytes(at).await?;
            let score = answer["scores"][i]
                .as_f64()
                .or_else(|| answer["metadata"].as_array()?.iter().find(|d| d["index"].as_u64() == Some(i as u64))?["score"].as_f64());
            out.push(VendorMask { bytes, score });
        }
        Ok(out)
    }

    async fn check_key(&self) -> crate::providers::KeyCheck {
        crate::providers::model3d::fal::check_key(&self.api).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::materializer::MaterializedRefForm;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// L13: every catalog row has its own arm, and an id with none is refused
    /// rather than billed as another model.
    #[test]
    fn every_catalog_row_resolves_and_an_unknown_id_does_not() {
        let catalog = crate::capabilities::CapabilityRegistry::shipped();
        let segments = |m: &crate::capabilities::ModelSchema| m.task == crate::capabilities::ModelTask::Segment;
        for m in catalog.for_provider("fal").filter(|m| m.media_type == crate::capabilities::MediaType::Image) {
            if segments(m) {
                assert!(segment_endpoint(&m.id).is_some(), "{} has no segmentation arm", m.id);
            } else {
                assert!(FalProvider::new().resolve_endpoint(&m.id).is_some(), "{} has no arm", m.id);
            }
        }
        for (id, _) in SEGMENT_MODELS {
            assert!(catalog.get(id).is_some_and(segments), "{id} is not a catalog segmentation row");
        }
        assert!(FalProvider::new().resolve_endpoint("fal/not-a-model").is_none());
        assert!(segment_endpoint("fal/flux-dev").is_none());
    }

    /// fal removed AuraFlow and SD 3.5 Medium from its registry, queue OpenAPI
    /// and model pages (drift run 2026-11-16), and their rows left the catalog.
    /// No arm is left to send them, so `generate` refuses either id before any
    /// call (`ModelNotSupported`) instead of calling an endpoint fal no longer runs.
    #[test]
    fn the_retired_auraflow_and_sd35_medium_ids_resolve_to_no_endpoint() {
        for id in ["fal/auraflow", "fal/aura-flow", "fal/sd35-medium", "fal/sd3.5-medium"] {
            assert!(FalProvider::new().resolve_endpoint(id).is_none(), "{id} still resolves to an endpoint");
        }
    }

    // ─── Background removal (PixelGenie L8) ────────────────────────────────────

    fn init_ref(form: crate::proxy::materializer::MaterializedRefForm) -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest { refs: vec![crate::proxy::materializer::MaterializedRef { role: "init".into(), form, time_s: None }] }
    }

    /// An uploaded image goes to fal as the type its bytes are, which a `data:`
    /// URI has to say, on every path a request takes: a list, one image to
    /// work on, and a canvas to grow.
    #[tokio::test]
    async fn an_uploaded_image_is_labelled_by_its_own_bytes() {
        use base64::Engine;
        let server = MockServer::start().await;
        let made = json!({ "url": data_uri(b"\x89PNG\r\n\x1a\n") });
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [made], "image": made }))).mount(&server).await;
        let jpeg = base64::engine::general_purpose::STANDARD.encode(b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01");
        let p = make_provider(&server.uri());
        let grown = ImageExtras { expand: Some(crate::types::Expand { left: 64, ..Default::default() }), ..make_extras_no_size() };
        for (id, extras, at) in [
            ("fal/flux-2-pro", make_extras_no_size(), "/image_urls/0"),
            ("fal/recraft-remove-background", matting_extras(), "/image_url"),
            ("fal/flux-2-pro-outpaint", grown, "/image_url"),
        ] {
            p.generate(&ref_schema(id), &make_base("a fox", id), &extras, &init_ref(MaterializedRefForm::Base64(jpeg.clone())))
                .await
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            let sent = server.received_requests().await.unwrap().pop().unwrap();
            let body: Value = serde_json::from_slice(&sent.body).unwrap();
            assert_eq!(body.pointer(at), Some(&json!(format!("data:image/jpeg;base64,{jpeg}"))), "{id}: {body}");
        }
    }

    fn matting_extras() -> ImageExtras {
        ImageExtras { size: None, steps: None, guidance_scale: None, ..make_extras() }
    }

    /// Bria's `prompt` "Change[s] what the cutout keeps … Billed at $0.03
    /// instead of $0.018", so it is never sent; nor is any generation field.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/bria/background/remove>
    #[tokio::test]
    async fn bria_rmbg_is_sent_only_the_image_and_its_cutout_comes_back() {
        use crate::proxy::materializer::MaterializedRefForm;
        let server = MockServer::start().await;
        let cutout = png_of(4, 4, |_, _| true);
        Mock::given(method("POST"))
            .and(path("/fal-ai/bria/background/remove"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "image": { "url": data_uri(&cutout), "content_type": "image/png" } })))
            .mount(&server)
            .await;
        let out = make_provider(&server.uri())
            .generate(
                &ref_schema("fal/bria-rmbg-2"),
                &make_base("", "fal/bria-rmbg-2"),
                &matting_extras(),
                &init_ref(MaterializedRefForm::Url("https://cdn.example/sprite.png".into())),
            )
            .await
            .expect("generate");
        assert_eq!(out.data, cutout);
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body, json!({ "image_url": "https://cdn.example/sprite.png", "sync_mode": true }));
    }

    /// BiRefNet takes the asked container and its own knobs from `extra`;
    /// its result can come back as a URL, fetched without the key.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/birefnet/v2>
    #[tokio::test]
    async fn birefnet_gets_the_asked_container_and_its_own_knobs() {
        use crate::proxy::materializer::MaterializedRefForm;
        let (server, cdn) = (MockServer::start().await, MockServer::start().await);
        Mock::given(method("POST"))
            .and(path("/fal-ai/birefnet/v2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "image": { "url": format!("{}/cut.webp", cdn.uri()) }, "mask_image": null })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/cut.webp")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"WEBPCUT".to_vec())).mount(&cdn).await;
        let extras = ImageExtras { output_format: Some("webp".into()), extra: Some(json!({ "operating_resolution": "2048x2048" })), ..matting_extras() };
        let out = make_provider(&server.uri())
            .generate(&ref_schema("fal/birefnet-v2"), &make_base("", "fal/birefnet-v2"), &extras, &init_ref(MaterializedRefForm::Base64("aGk=".into())))
            .await
            .expect("generate");
        assert_eq!(out.data, b"WEBPCUT");
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body, json!({ "image_url": "data:image/png;base64,aGk=", "sync_mode": true, "output_format": "webp", "operating_resolution": "2048x2048" }));
        assert!(cdn.received_requests().await.unwrap()[0].headers.get("authorization").is_none(), "no key to the CDN");
    }

    /// The 2026 matting models on fal: Bria RMBG 3.0 is sent only the image
    /// (its optional `prompt` steers the cutout, and a background removal
    /// takes none), and Recraft's route takes the asked container as
    /// `output_format` ("enum": ["webp", "png"]).
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/rmbg-3> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/remove-background> (2026-12-23)
    #[tokio::test]
    async fn rmbg_3_and_recraft_matting_are_sent_only_what_they_take() {
        let server = MockServer::start().await;
        let cutout = png_of(4, 4, |_, _| true);
        for at in ["/bria/rmbg-3", "/recraft/remove-background"] {
            Mock::given(method("POST"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "image": { "url": data_uri(&cutout), "content_type": "image/png" } })))
                .mount(&server)
                .await;
        }
        let p = make_provider(&server.uri());
        let image = || init_ref(MaterializedRefForm::Url("https://cdn.example/sprite.png".into()));
        let rmbg = p.generate(&ref_schema("fal/bria-rmbg-3"), &make_base("", "fal/bria-rmbg-3"), &matting_extras(), &image()).await.expect("rmbg 3");
        assert_eq!((rmbg.data, rmbg.content_type.as_str()), (cutout, "image/png"));
        let id = "fal/recraft-remove-background";
        let extras = ImageExtras { output_format: Some("png".into()), ..matting_extras() };
        p.generate(&ref_schema(id), &make_base("", id), &extras, &image()).await.expect("recraft");
        let received = server.received_requests().await.unwrap();
        let bodies: Vec<(String, Value)> = received.iter().map(|r| (r.url.path().to_string(), serde_json::from_slice(&r.body).unwrap())).collect();
        assert_eq!(
            bodies,
            [
                ("/bria/rmbg-3".to_string(), json!({ "image_url": "https://cdn.example/sprite.png", "sync_mode": true })),
                ("/recraft/remove-background".to_string(), json!({ "image_url": "https://cdn.example/sprite.png", "sync_mode": true, "output_format": "png" })),
            ]
        );
    }

    // ─── Segmentation (PixelGenie L7) ─────────────────────────────────────────

    fn png_of(w: u32, h: u32, white: impl Fn(u32, u32) -> bool) -> Vec<u8> {
        let img = image::GrayImage::from_fn(w, h, |x, y| image::Luma([if white(x, y) { 255 } else { 0 }]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn data_uri(bytes: &[u8]) -> String {
        use base64::Engine;
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    fn seg_input(prompts: Value) -> SegmentationInput {
        SegmentationInput {
            image: png_of(32, 32, |_, _| false).into(),
            content_type: "image/png".into(),
            width: 32,
            height: 32,
            prompts: serde_json::from_value(prompts).unwrap(),
            max_masks: 32,
        }
    }

    /// Points and boxes select one object: SAM 3 groups prompts by
    /// `object_id`, and takes boxes as `x_min, y_min, x_max, y_max`. Its
    /// `prompt` defaults to "wheel", so a request without text sends "".
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/sam-3/image>
    #[tokio::test]
    async fn sam_3_gets_points_and_boxes_as_one_object_and_returns_its_masks() {
        let server = MockServer::start().await;
        let mask = png_of(32, 32, |x, _| x < 4);
        Mock::given(method("POST"))
            .and(path("/fal-ai/sam-3/image"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "masks": [{ "url": data_uri(&mask), "content_type": "image/png" }],
                "scores": [0.93],
            })))
            .mount(&server)
            .await;
        let input = seg_input(json!([
            { "type": "point", "x": 5, "y": 6 },
            { "type": "point", "x": 7, "y": 8, "label": 0 },
            { "type": "box", "x": 1, "y": 2, "w": 10, "h": 20 },
        ]));
        let masks = make_provider(&server.uri()).segment(&ref_schema("fal/sam-3"), &input).await.expect("segment");
        assert_eq!(masks.len(), 1);
        assert_eq!((masks[0].bytes.clone(), masks[0].score), (mask, Some(0.93)));

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].headers.get("authorization").unwrap(), "Key test-key");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert!(body["image_url"].as_str().unwrap().starts_with("data:image/png;base64,"), "{body}");
        assert_eq!(body["prompt"], "");
        assert_eq!(body["point_prompts"], json!([{ "x": 5, "y": 6, "label": 1, "object_id": 1 }, { "x": 7, "y": 8, "label": 0, "object_id": 1 }]));
        assert_eq!(body["box_prompts"], json!([{ "x_min": 1, "y_min": 2, "x_max": 11, "y_max": 22, "object_id": 1 }]));
        for (field, want) in [
            ("return_multiple_masks", json!(false)),
            ("apply_mask", json!(false)),
            ("sync_mode", json!(true)),
            ("include_scores", json!(true)),
            ("output_format", json!("png")),
        ] {
            assert_eq!(body[field], want, "{field}: {body}");
        }
    }

    /// A text prompt asks for every instance, at most `max_masks` of them
    /// (SAM 3 takes 1–32); masks may come back as URLs, and scores in
    /// `metadata` when `scores` is absent.
    #[tokio::test]
    async fn a_text_prompt_asks_sam_3_for_every_instance() {
        let server = MockServer::start().await;
        let cdn = MockServer::start().await;
        let (first, second) = (png_of(32, 32, |x, _| x < 4), png_of(32, 32, |x, _| x > 20));
        Mock::given(method("POST"))
            .and(path("/fal-ai/sam-3/image"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "masks": [{ "url": format!("{}/m0.png", cdn.uri()) }, { "url": data_uri(&second) }],
                "metadata": [{ "index": 0, "score": 0.8 }, { "index": 1, "score": 0.6 }],
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/m0.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(first.clone())).mount(&cdn).await;
        let mut input = seg_input(json!([{ "type": "text", "text": "visor" }]));
        input.max_masks = 5;
        let masks = make_provider(&server.uri()).segment(&ref_schema("fal/sam-3"), &input).await.expect("segment");
        assert_eq!(masks.iter().map(|m| (m.bytes.clone(), m.score)).collect::<Vec<_>>(), vec![(first, Some(0.8)), (second, Some(0.6))]);
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["prompt"].clone(), body["return_multiple_masks"].clone(), body["max_masks"].clone()), (json!("visor"), json!(true), json!(5)));
        assert_eq!((body["point_prompts"].clone(), body["box_prompts"].clone()), (json!([]), json!([])));
        assert!(cdn.received_requests().await.unwrap()[0].headers.get("authorization").is_none(), "no key to the CDN");
    }

    #[tokio::test]
    async fn sam_3_refusing_the_request_is_the_vendors_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fal-ai/sam-3-1/image"))
            .respond_with(ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "msg": "image_url could not be read" }] })))
            .mount(&server)
            .await;
        let err = make_provider(&server.uri())
            .segment(&ref_schema("fal/sam-3.1"), &seg_input(json!([{ "type": "box", "x": 0, "y": 0, "w": 4, "h": 4 }])))
            .await
            .unwrap_err();
        match err {
            ProviderError::RequestFailed { status_code: Some(422), retryable: false, provider_error: Some(body), .. } => {
                assert!(body.to_string().contains("could not be read"), "{body}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[cfg(test)]
    fn ref_schema(id: &str) -> crate::capabilities::ModelSchema {
        let r = crate::capabilities::CapabilityRegistry::shipped();
        r.get(id).expect("model").clone()
    }

    #[cfg(test)]
    fn empty_materialized() -> crate::proxy::materializer::MaterializedRequest {
        crate::proxy::materializer::MaterializedRequest { refs: vec![] }
    }

    /// A provider against a mock fal. Its result URLs are on loopback, so the
    /// public-address check is off — `a_result_is_fetched_only_from_a_public_address`
    /// covers it.
    fn make_provider(api_base: &str) -> FalProvider {
        let mut p = FalProvider::new();
        p.configure(ProviderInstanceConfig {
            credentials: Default::default(),
            api_key: "test-key".to_string(),
            api_keys: vec![],
            api_base: Some(api_base.to_string()),
            model_mapping: Default::default(),
            extra_headers: Default::default(),
            options: None,
        });
        p.public_assets_only = false;
        p.queue_poll = std::time::Duration::from_millis(5);
        p
    }

    /// A mock fal for quick and queued models alike: every POST is answered
    /// with the image, as a synchronous call is, and as queued request `r1`,
    /// which is done at the first look.
    async fn fal_both_ways() -> MockServer {
        let server = MockServer::start().await;
        let uri = server.uri();
        let job = format!("{uri}/fal-ai/app/requests/r1");
        let images = json!([{ "url": format!("{uri}/out.png"), "content_type": "image/png" }]);
        let taken = json!({ "images": images, "request_id": "r1", "status_url": format!("{job}/status"), "response_url": job });
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(taken)).mount(&server).await;
        for (at, answer) in [("/fal-ai/app/requests/r1/status", json!({ "status": "COMPLETED" })), ("/fal-ai/app/requests/r1", json!({ "images": images }))] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
        }
        Mock::given(method("GET"))
            .and(path("/out.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\nX".to_vec()))
            .mount(&server)
            .await;
        server
    }

    fn make_base(prompt: &str, model: &str) -> BaseGenerationRequest {
        BaseGenerationRequest {
            prompt: prompt.to_string(),
            model: model.to_string(),
            n: 1,
            negative_prompt: None,
            seed: Some(42),
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        }
    }

    fn make_extras() -> ImageExtras {
        ImageExtras {
            vendor_job: Default::default(),
            size: Some("1024x1024".to_string()),
            resolution: None,
            aspect_ratio: None,
            quality: None,
            style: None,
            steps: Some(28),
            guidance_scale: Some(3.5),
            strength: None,
            response_format: "url".to_string(),
            edit: None,
            views: Vec::new(),
            extra: None,
            output_format: None,
            background: None,
            expand: None,
            layout: None,
            mask_prompt: None,
            preserve_unmasked: None,
            feather_px: None,
            palette: None,
            directions: None,
        }
    }

    /// A mapping replaces the path fal is called at, and nothing
    /// else: a request with several images still goes as the row's own edit
    /// endpoint takes them, one `image_urls` list. The mapped path was looked
    /// up instead, which no table knows, so the app got the last image alone,
    /// as `image_url`.
    #[tokio::test]
    async fn a_mapped_row_still_sends_every_image() {
        let server = fal_both_ways().await;
        let at = |id: &str| ProviderInstanceConfig {
            api_key: "test-key".into(),
            api_base: Some(server.uri()),
            model_mapping: [(id.to_string(), "acme/private-app".to_string())].into_iter().collect(),
            ..Default::default()
        };
        let image = |role: &str, name: &str| crate::proxy::materializer::MaterializedRef {
            role: role.into(),
            form: MaterializedRefForm::Url(format!("https://cdn.example/{name}.png")),
            time_s: None,
        };
        // An edit twin; Kontext's own path for one image; a V4 style's list.
        for (id, roles, want) in [
            ("fal/flux-2-pro", vec!["init", "init"], json!({ "image_urls": ["https://cdn.example/0.png", "https://cdn.example/1.png"] })),
            ("fal/flux-2-pro", vec!["init"], json!({ "image_urls": ["https://cdn.example/0.png"] })),
            ("fal/flux-kontext-pro", vec!["init"], json!({ "image_url": "https://cdn.example/0.png" })),
            ("fal/flux-kontext-pro", vec!["init", "init"], json!({ "image_urls": ["https://cdn.example/0.png", "https://cdn.example/1.png"] })),
            ("fal/recraft-v4-style", vec!["style"], json!({ "image_urls": ["https://cdn.example/0.png"] })),
        ] {
            let mut p = make_provider(&server.uri());
            p.configure(at(id));
            let refs = roles.iter().enumerate().map(|(i, role)| image(role, &i.to_string())).collect();
            let materialized = crate::proxy::materializer::MaterializedRequest { refs };
            let extras = ImageExtras { size: None, steps: None, guidance_scale: None, ..make_extras() };
            p.generate(&ref_schema(id), &make_base("a lighthouse", id), &extras, &materialized).await.expect(id);
            let sent = server.received_requests().await.unwrap();
            let last = sent.iter().rfind(|r| r.method == wiremock::http::Method::POST).unwrap();
            assert_eq!(last.url.path(), "/acme/private-app", "{id}");
            let body: Value = serde_json::from_slice(&last.body).unwrap();
            let images: serde_json::Map<String, Value> =
                body.as_object().unwrap().iter().filter(|(k, _)| k.starts_with("image_url")).map(|(k, v)| (k.clone(), v.clone())).collect();
            assert_eq!(Value::Object(images), want, "{id} with {} images: {body}", roles.len());
        }
    }

    /// FLUX 3 on fal: text-to-image at `blackforestlabs/flux-3/text-to-image`
    /// (`resolution` "1k", `aspect_ratio`); with images, its edit twin
    /// `…/edit-image` and an `image_urls` list ("maxItems 10"). Klein takes
    /// `image_size` {width, height} on both, no tier or ratio field.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/edit-image> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/edit-image> (2026-11-04)
    #[tokio::test]
    async fn flux_3_on_fal_routes_by_images() {
        let server = fal_both_ways().await;
        let p = make_provider(&server.uri());
        let two = || MaterializedRequest {
            refs: vec![
                crate::proxy::materializer::MaterializedRef {
                    role: "init".into(),
                    form: MaterializedRefForm::Url("https://cdn.example/a.png".into()),
                    time_s: None,
                },
                crate::proxy::materializer::MaterializedRef {
                    role: "init".into(),
                    form: MaterializedRefForm::Url("https://cdn.example/b.png".into()),
                    time_s: None,
                },
            ],
        };
        let none = || MaterializedRequest { refs: vec![] };
        let body_at = |received: &[wiremock::Request], at: &str| -> Value {
            serde_json::from_slice(&received.iter().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
        };
        // FLUX 3 Image, text then edit.
        let id = "fal/flux-3-image";
        let mut e = make_extras_no_size();
        e.resolution = Some("1K".into());
        e.aspect_ratio = Some("21:9".into());
        p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &none()).await.expect("generated");
        p.generate(&ref_schema(id), &make_base("merge them", id), &make_extras_no_size(), &two()).await.expect("generated");
        let received = server.received_requests().await.unwrap();
        let t2i = body_at(&received, "/blackforestlabs/flux-3/text-to-image");
        assert_eq!((t2i["resolution"].as_str(), t2i["aspect_ratio"].as_str()), (Some("1k"), Some("21:9")), "{t2i}");
        assert!(t2i.get("image_urls").is_none() && t2i.get("image_size").is_none(), "{t2i}");
        let edit = body_at(&received, "/blackforestlabs/flux-3/edit-image");
        assert_eq!(edit["image_urls"], json!(["https://cdn.example/a.png", "https://cdn.example/b.png"]));
        assert!(edit.get("image_url").is_none(), "{edit}");
        // Klein: image_size, no tier or ratio.
        let id = "fal/flux-3-image-klein";
        let mut e = make_extras();
        e.size = Some("1536x1024".into());
        p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &none()).await.expect("generated");
        p.generate(&ref_schema(id), &make_base("merge them", id), &make_extras_no_size(), &two()).await.expect("generated");
        let received = server.received_requests().await.unwrap();
        let t2i = body_at(&received, "/blackforestlabs/flux-3/klein/text-to-image");
        assert_eq!(t2i["image_size"], json!({ "width": 1536, "height": 1024 }));
        assert!(t2i.get("resolution").is_none() && t2i.get("aspect_ratio").is_none(), "{t2i}");
        assert_eq!(body_at(&received, "/blackforestlabs/flux-3/klein/edit-image")["image_urls"].as_array().map(Vec::len), Some(2));
    }

    /// FLUX 3.1 Image on fal and its fast mode: text-to-image, and with images
    /// the `/edit-image` twin and one `image_urls` list ("maxItems": 10).
    /// litegen's tiers go as fal's "1k", "2k" and "4k", and neither endpoint
    /// gets a size.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/text-to-image> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3.1/fast/edit-image> (2026-12-23)
    #[tokio::test]
    async fn flux_3_1_on_fal_routes_by_images() {
        let server = fal_both_ways().await;
        let p = make_provider(&server.uri());
        let image = |url: &str| crate::proxy::materializer::MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url(url.into()), time_s: None };
        let with = |refs: Vec<crate::proxy::materializer::MaterializedRef>| MaterializedRequest { refs };
        let rows = [("fal/flux-3.1-image", "blackforestlabs/flux-3.1"), ("fal/flux-3.1-image-fast", "blackforestlabs/flux-3.1/fast")];
        for (id, base) in rows {
            for (tier, theirs) in [("1K", "1k"), ("2K", "2k"), ("4K", "4k")] {
                let mut e = make_extras_no_size();
                e.resolution = Some(tier.into());
                e.aspect_ratio = Some("21:9".into());
                e.extra = Some(json!({ "safety_tolerance": 4, "enable_prompt_expansion": true, "num_images": 4 }));
                p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &with(vec![])).await.unwrap_or_else(|err| panic!("{id} {tier}: {err:?}"));
                let received = server.received_requests().await.unwrap();
                let sent = received.iter().rev().find(|r| r.method == wiremock::http::Method::POST).unwrap();
                assert_eq!(sent.url.path(), format!("/{base}/text-to-image"), "{id}");
                let body: Value = serde_json::from_slice(&sent.body).unwrap();
                assert_eq!(
                    (body["resolution"].as_str(), body["aspect_ratio"].as_str(), body["prompt"].as_str()),
                    (Some(theirs), Some("21:9"), Some("a canyon")),
                    "{id}: {body}"
                );
                assert_eq!((&body["safety_tolerance"], &body["enable_prompt_expansion"]), (&json!(4), &json!(true)), "{id}: {body}");
                for absent in ["image_size", "image_urls", "image_url", "num_images", "bounding_boxes"] {
                    assert!(body.get(absent).is_none(), "{id} {absent}: {body}");
                }
            }
            let two = vec![image("https://cdn.example/a.png"), image("https://cdn.example/b.png")];
            p.generate(&ref_schema(id), &make_base("merge them", id), &make_extras_no_size(), &with(two))
                .await
                .unwrap_or_else(|err| panic!("{id} edit: {err:?}"));
            let received = server.received_requests().await.unwrap();
            let edit: Value = serde_json::from_slice(
                &received.iter().find(|r| r.url.path() == format!("/{base}/edit-image")).unwrap_or_else(|| panic!("no call to {base}/edit-image")).body,
            )
            .unwrap();
            assert_eq!(edit["image_urls"], json!(["https://cdn.example/a.png", "https://cdn.example/b.png"]), "{id}: {edit}");
            assert!(edit.get("image_url").is_none(), "{id}: {edit}");
        }
    }

    /// litegen's layout as fal's `bounding_boxes` on the FLUX 3 family: "draw
    /// each described object inside its box. Box edges are fractions of the
    /// image size, with (0, 0) at the top-left. Name boxes in the prompt by
    /// label, e.g. `A red fox <fox> sits under a red umbrella <umbrella>`". A
    /// text box quotes its words, and `extra` can't send boxes of its own. A
    /// description over the schema's 500 characters is refused before any call.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-12-23)
    /// @see <https://docs.bfl.ml/flux_3_1/flux31_image_bounding_boxes.md> (2026-12-23)
    #[tokio::test]
    async fn a_layout_on_fal_goes_as_flux_3_bounding_boxes() {
        let server = fal_both_ways().await;
        let p = make_provider(&server.uri());
        let layout = |object: &str| -> Vec<crate::types::LayoutItem> {
            serde_json::from_value(json!([
                { "box": { "x": 0.25, "y": 0.5, "w": 0.5, "h": 0.25 }, "kind": "object", "prompt": object },
                { "box": { "x": 0.0, "y": 0.0, "w": 1.0, "h": 0.125 }, "kind": "text", "text": "SAUNA" },
            ]))
            .unwrap()
        };
        for id in ["fal/flux-3-image", "fal/flux-3-image-klein", "fal/flux-3-image-klein-base", "fal/flux-3.1-image", "fal/flux-3.1-image-fast"] {
            let mut e = make_extras_no_size();
            e.layout = Some(layout("a red fox"));
            e.extra = Some(json!({ "bounding_boxes": [] }));
            p.generate(&ref_schema(id), &make_base("a poster.", id), &e, &empty_materialized()).await.unwrap_or_else(|err| panic!("{id}: {err:?}"));
            let received = server.received_requests().await.unwrap();
            let sent = received.iter().rev().find(|r| r.method == wiremock::http::Method::POST).unwrap();
            let body: Value = serde_json::from_slice(&sent.body).unwrap();
            assert_eq!(
                body["bounding_boxes"],
                json!([
                    { "label": "object_1", "description": "a red fox", "box": { "x_min": 0.25, "y_min": 0.5, "x_max": 0.75, "y_max": 0.75 } },
                    { "label": "text_1", "description": "text reading \"SAUNA\"", "box": { "x_min": 0.0, "y_min": 0.0, "x_max": 1.0, "y_max": 0.125 } },
                ]),
                "{id}: {body}"
            );
            assert_eq!(body["prompt"], "a poster. It shows a red fox <object_1>, text reading \"SAUNA\" <text_1>.", "{id}");
        }
        let sent = server.received_requests().await.unwrap().len();
        let mut long = make_extras_no_size();
        long.layout = Some(layout(&"x".repeat(501)));
        let id = "fal/flux-3.1-image";
        let err = p.generate(&ref_schema(id), &make_base("a poster", id), &long, &empty_materialized()).await.expect_err("501 characters");
        assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains("500 characters")), "{err:?}");
        assert_eq!(server.received_requests().await.unwrap().len(), sent, "nothing more was sent");
    }

    // ─── Bria (FIBO and the image operations) ─────────────────────────────────

    fn bria_ref(role: &str, url: &str) -> crate::proxy::materializer::MaterializedRef {
        crate::proxy::materializer::MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(url.into()), time_s: None }
    }

    fn with_refs(refs: Vec<crate::proxy::materializer::MaterializedRef>) -> MaterializedRequest {
        MaterializedRequest { refs }
    }

    /// A mock fal that answers every POST as Bria's endpoints do: the image as
    /// `image`, and an `images` list that can be empty ("default": []).
    async fn bria_server() -> MockServer {
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "image": { "url": format!("{uri}/one.png"), "content_type": "image/png" }, "images": [], "vgl": {} })),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/one.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"ONEPNG".to_vec())).mount(&server).await;
        server
    }

    /// The body last POSTed to `at`.
    async fn bria_body(server: &MockServer, at: &str) -> Value {
        let received = server.received_requests().await.unwrap();
        serde_json::from_slice(&received.iter().rev().find(|r| r.url.path() == format!("/{at}")).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
    }

    /// Bria's people endpoints name the person apart: the init image goes as
    /// `person_image_url`, and the reference images as what they wear
    /// (`garment_image_urls`) or hold (`product_image_urls`), whatever order
    /// they came in. The prompt is their `instruction`, which Bria appends to
    /// its own and litegen leaves out when there is none.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/virtual-try-on> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/product-holding> (2026-12-23)
    #[tokio::test]
    async fn bria_people_endpoints_on_fal_take_the_person_apart_from_the_references() {
        let server = bria_server().await;
        let p = make_provider(&server.uri());
        for (id, at, list) in [
            ("fal/bria-virtual-try-on", "bria/fibo-edit-1.5/virtual-try-on", "garment_image_urls"),
            ("fal/bria-product-holding", "bria/fibo-edit-1.5/product-holding", "product_image_urls"),
        ] {
            let images = || {
                with_refs(vec![
                    bria_ref("reference", "https://cdn.example/a.png"),
                    bria_ref("init", "https://cdn.example/person.png"),
                    bria_ref("reference", "https://cdn.example/b.png"),
                ])
            };
            let mut e = make_extras_no_size();
            (e.steps, e.guidance_scale) = (None, None);
            let out = p.generate(&ref_schema(id), &make_base("", id), &e, &images()).await.unwrap_or_else(|err| panic!("{id}: {err:?}"));
            assert_eq!((out.data.as_slice(), out.content_type.as_str()), (&b"ONEPNG"[..], "image/png"), "{id}");
            assert_eq!(
                bria_body(&server, at).await,
                json!({ "seed": 42, "person_image_url": "https://cdn.example/person.png", (list): ["https://cdn.example/a.png", "https://cdn.example/b.png"] }),
                "{id}: no blank instruction"
            );
            e.aspect_ratio = Some("4:5".into());
            p.generate(&ref_schema(id), &make_base("in her left hand", id), &e, &images()).await.unwrap_or_else(|err| panic!("{id}: {err:?}"));
            let body = bria_body(&server, at).await;
            assert_eq!((&body["instruction"], &body["aspect_ratio"]), (&json!("in her left hand"), &json!("4:5")), "{id}: {body}");
        }
    }

    /// FLUX's try-on names both images: the person (init) goes as
    /// `human_image_url`, and the one garment (reference) as
    /// `garment_image_url`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/vto> (2026-12-23)
    #[tokio::test]
    async fn flux_try_on_on_fal_takes_a_person_and_one_garment() {
        let server = bria_server().await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-pro-vto";
        let mut e = make_extras_no_size();
        (e.steps, e.guidance_scale) = (None, None);
        e.output_format = Some("png".into());
        let images = with_refs(vec![bria_ref("reference", "https://cdn.example/coat.png"), bria_ref("init", "https://cdn.example/person.png")]);
        p.generate(&ref_schema(id), &make_base("the coat worn open", id), &e, &images).await.expect("try-on");
        assert_eq!(
            bria_body(&server, "fal-ai/flux-pro/v1/vto").await,
            json!({
                "prompt": "the coat worn open",
                "seed": 42,
                "human_image_url": "https://cdn.example/person.png",
                "garment_image_url": "https://cdn.example/coat.png",
                "output_format": "png",
            })
        );
    }

    /// Bria's FIBO on fal. A generation takes the prompt, and FIBO 2 a style
    /// or one reference image as `image_url`; its tiers are "1K" and "2K", and
    /// FIBO Gen 1.5's "1MP" and "4MP". An edit takes the prompt as
    /// `instruction`, its images as `image_urls` and a mask as `mask_url`. The
    /// image comes back as `image` beside an empty `images`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/generate> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/edit> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-gen-1.5/text-to-image> (2026-12-23)
    #[tokio::test]
    async fn bria_fibo_on_fal_sends_brias_own_fields() {
        let server = bria_server().await;
        let p = make_provider(&server.uri());
        let mut e = make_extras_no_size();
        (e.steps, e.guidance_scale) = (None, None);
        e.aspect_ratio = Some("16:10".into());
        e.resolution = Some("2K".into());
        e.style = Some("Kodak Film".into());
        let id = "fal/bria-fibo-2";
        let out = p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &empty_materialized()).await.expect("fibo 2");
        assert_eq!((out.data.as_slice(), out.content_type.as_str()), (&b"ONEPNG"[..], "image/png"));
        assert_eq!(
            bria_body(&server, "bria/fibo-2/generate").await,
            json!({ "prompt": "a canyon", "seed": 42, "style": "Kodak Film", "aspect_ratio": "16:10", "resolution": "2K" })
        );
        let mut plain = make_extras_no_size();
        (plain.steps, plain.guidance_scale) = (None, None);
        p.generate(&ref_schema(id), &make_base("a canyon", id), &plain, &with_refs(vec![bria_ref("redux", "https://cdn.example/r.png")]))
            .await
            .expect("inspire");
        assert_eq!(bria_body(&server, "bria/fibo-2/generate").await, json!({ "prompt": "a canyon", "seed": 42, "image_url": "https://cdn.example/r.png" }));

        let id = "fal/bria-fibo-gen-1.5";
        for (tier, theirs) in [("1K", "1MP"), ("2K", "4MP")] {
            let mut e = make_extras_no_size();
            (e.steps, e.guidance_scale) = (None, None);
            e.resolution = Some(tier.into());
            p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &empty_materialized()).await.expect("fibo gen 1.5");
            assert_eq!(bria_body(&server, "bria/fibo-gen-1.5/text-to-image").await["resolution"], theirs);
        }

        for (id, at) in [("fal/bria-fibo-2-edit", "bria/fibo-2/edit"), ("fal/bria-fibo-edit-1.5", "bria/fibo-edit-1.5/edit")] {
            let mut two = make_extras_no_size();
            (two.steps, two.guidance_scale) = (None, None);
            two.aspect_ratio = Some("16:9".into());
            let images = vec![bria_ref("init", "https://cdn.example/a.png"), bria_ref("init", "https://cdn.example/b.png")];
            p.generate(&ref_schema(id), &make_base("put a on b", id), &two, &with_refs(images)).await.unwrap_or_else(|err| panic!("{id}: {err:?}"));
            assert_eq!(
                bria_body(&server, at).await,
                json!({ "instruction": "put a on b", "seed": 42, "aspect_ratio": "16:9", "image_urls": ["https://cdn.example/a.png", "https://cdn.example/b.png"] }),
                "{id}"
            );
            let masked = vec![bria_ref("mask", "https://cdn.example/m.png"), bria_ref("init", "https://cdn.example/a.png")];
            p.generate(&ref_schema(id), &make_base("a red door", id), &plain, &with_refs(masked)).await.unwrap_or_else(|err| panic!("{id} masked: {err:?}"));
            assert_eq!(
                bria_body(&server, at).await,
                json!({ "instruction": "a red door", "seed": 42, "image_urls": ["https://cdn.example/a.png"], "mask_url": "https://cdn.example/m.png" }),
                "{id}"
            );
        }
    }

    /// What Bria's FIBO endpoints don't take is refused before any call: a
    /// style "not with 'image_url'"; a mask on more than one image
    /// ("Single-image requests only"); an aspect ratio with one image ("A
    /// single image always keeps its own ratio"); and GenFill or Eraser with
    /// no mask (`mask_url` is required on both).
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-2/edit> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/genfill/v2> (2026-12-23)
    #[tokio::test]
    async fn bria_on_fal_refuses_what_its_endpoints_do_not_take() {
        let server = bria_server().await;
        let p = make_provider(&server.uri());
        let init = || bria_ref("init", "https://cdn.example/a.png");
        let mask = || bria_ref("mask", "https://cdn.example/m.png");
        let mut styled = make_extras_no_size();
        styled.style = Some("Hard Flash".into());
        let mut framed = make_extras_no_size();
        framed.aspect_ratio = Some("16:9".into());
        let cases = [
            ("fal/bria-fibo-2", styled, vec![bria_ref("redux", "https://cdn.example/r.png")], "a style can't go with a reference image"),
            ("fal/bria-fibo-2-edit", make_extras_no_size(), vec![init(), init(), mask()], "a mask edits a single image"),
            ("fal/bria-fibo-edit-1.5", make_extras_no_size(), vec![init(), init(), mask()], "a mask edits a single image"),
            (
                "fal/bria-fibo-2-edit",
                ImageExtras { aspect_ratio: Some("16:9".into()), ..make_extras_no_size() },
                vec![init()],
                "an aspect_ratio needs at least 2 images",
            ),
            ("fal/bria-fibo-edit-1.5", framed, vec![init()], "an aspect_ratio needs at least 2 images"),
            ("fal/bria-genfill-v2", make_extras_no_size(), vec![init()], "send a mask, or a region to edit"),
            ("fal/bria-eraser", make_extras_no_size(), vec![init()], "send a mask, or a region to edit"),
        ];
        for (id, e, refs, says) in cases {
            let err = p.generate(&ref_schema(id), &make_base("x", id), &e, &with_refs(refs)).await.expect_err(id);
            assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains(says)), "{id} ({says}): {err:?}");
        }
        assert!(server.received_requests().await.unwrap().is_empty(), "nothing was sent");
    }

    /// Bria's image operations on fal, each with its own field names: GenFill
    /// v2's `instruction` and `steps_num`, Eraser with no prompt, Replace
    /// Background's `prompt` and `negative_prompt`, the 2x/4x upscaler's
    /// `output_type`, Upscale Exact's `output_format`, and the two cutouts a
    /// prompt describes.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/genfill/v2> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/eraser> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/replace-background> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/increase-resolution> (2026-12-23)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/upscale/image/exact> (2026-12-23)
    #[tokio::test]
    async fn bria_operations_on_fal_send_their_own_fields() {
        let server = bria_server().await;
        let p = make_provider(&server.uri());
        let bare = || ImageExtras { steps: None, guidance_scale: None, ..make_extras_no_size() };
        let init = || bria_ref("init", "https://cdn.example/a.png");
        let mask = || bria_ref("mask", "https://cdn.example/m.png");
        let (a, m) = ("https://cdn.example/a.png", "https://cdn.example/m.png");
        let mut swap = make_base("a kitchen", "fal/bria-replace-background");
        swap.negative_prompt = Some("people".into());
        let cases = [
            (
                "fal/bria-genfill-v2",
                "bria/genfill/v2",
                make_base("a red door", "x"),
                ImageExtras { steps: Some(40), ..bare() },
                vec![init(), mask()],
                json!({ "instruction": "a red door", "seed": 42, "steps_num": 40, "image_url": a, "mask_url": m }),
            ),
            (
                "fal/bria-eraser",
                "bria/fibo-edit-1.5/eraser",
                make_base("", "x"),
                ImageExtras { extra: Some(json!({ "composite": true })), ..bare() },
                vec![init(), mask()],
                json!({ "seed": 42, "composite": true, "image_url": a, "mask_url": m }),
            ),
            (
                "fal/bria-replace-background",
                "bria/replace-background",
                swap,
                bare(),
                vec![init()],
                json!({ "prompt": "a kitchen", "negative_prompt": "people", "seed": 42, "image_url": a }),
            ),
            (
                "fal/bria-increase-resolution",
                "bria/increase-resolution",
                make_base("", "x"),
                ImageExtras { output_format: Some("jpeg".into()), extra: Some(json!({ "desired_increase": 4 })), ..bare() },
                vec![init()],
                json!({ "image_url": a, "desired_increase": 4, "output_type": "jpeg" }),
            ),
            (
                "fal/bria-upscale-exact",
                "bria/upscale/image/exact",
                make_base("", "x"),
                ImageExtras { output_format: Some("png".into()), ..bare() },
                vec![init()],
                json!({ "seed": 42, "image_url": a, "output_format": "png" }),
            ),
            (
                "fal/bria-guided-remove-background",
                "bria/guided-remove-background",
                BaseGenerationRequest { seed: None, ..make_base("only the chair", "x") },
                bare(),
                vec![init()],
                json!({ "prompt": "only the chair", "image_url": a }),
            ),
            (
                "fal/bria-extract-object",
                "bria/extract-object",
                BaseGenerationRequest { seed: None, ..make_base("the red car", "x") },
                ImageExtras { extra: Some(json!({ "autocrop": true })), ..bare() },
                vec![init()],
                json!({ "prompt": "the red car", "autocrop": true, "image_url": a }),
            ),
        ];
        for (id, at, base, e, refs, want) in cases {
            let out = p.generate(&ref_schema(id), &base, &e, &with_refs(refs)).await.unwrap_or_else(|err| panic!("{id}: {err:?}"));
            assert_eq!(out.data, b"ONEPNG", "{id}: the answer's one `image`");
            assert_eq!(bria_body(&server, at).await, want, "{id}");
        }
    }

    /// Bria Expand takes a canvas, not pixels per side: litegen's `expand`
    /// becomes `canvas_size` with the image at `original_image_location`, its
    /// own size read from its bytes. "Area must be under 25 megapixels", so a
    /// larger canvas is refused before any call, as is a request with no side
    /// to grow.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bria/fibo-edit-1.5/expand> (2026-12-23)
    #[tokio::test]
    async fn bria_expand_on_fal_sends_the_canvas_and_the_images_place_on_it() {
        use base64::Engine;
        let server = bria_server().await;
        let p = make_provider(&server.uri());
        let id = "fal/bria-expand";
        let b64 = base64::engine::general_purpose::STANDARD.encode(png_of(40, 30, |_, _| true));
        let init = || init_ref(MaterializedRefForm::Base64(b64.clone()));
        let grow = |left, top, right, bottom| ImageExtras {
            expand: Some(crate::types::Expand { left, top, right, bottom }),
            extra: Some(json!({ "preserve_alpha": false, "canvas_size": [1, 1] })),
            ..matting_extras()
        };
        let out = p.generate(&ref_schema(id), &make_base("a meadow", id), &grow(10, 0, 20, 5), &init()).await.expect("expanded");
        assert_eq!(out.data, b"ONEPNG");
        assert_eq!(
            bria_body(&server, "bria/fibo-edit-1.5/expand").await,
            json!({
                "image_url": format!("data:image/png;base64,{b64}"), "prompt": "a meadow", "seed": 42, "preserve_alpha": false,
                "canvas_size": [70, 35], "original_image_size": [40, 30], "original_image_location": [10, 0],
            })
        );
        // No prompt: "the model is asked only to extend the image".
        p.generate(&ref_schema(id), &make_base("", id), &grow(0, 8, 0, 0), &init()).await.expect("expanded without a prompt");
        assert!(bria_body(&server, "bria/fibo-edit-1.5/expand").await.get("prompt").is_none());
        let sent = server.received_requests().await.unwrap().len();
        for (e, says) in [(grow(5000, 5000, 0, 0), "25 megapixels"), (grow(0, 0, 0, 0), "at least one side")] {
            let err = p.generate(&ref_schema(id), &make_base("", id), &e, &init()).await.expect_err(says);
            assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains(says)), "{says}: {err:?}");
        }
        assert_eq!(server.received_requests().await.unwrap().len(), sent, "nothing more was sent");
    }

    /// FLUX 3 Klein base on fal: fal serves it only at its /lora endpoints
    /// (`…/klein/base/text-to-image/lora`, `…/klein/base/edit-image/lora`).
    /// `loras` is optional ("Default: []"), so litegen sends none. The rest is
    /// Klein's body: `image_size` {width, height}, and `image_urls` on the edit
    /// twin.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/base/text-to-image/lora> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/klein/base/edit-image/lora> (2026-11-04)
    #[tokio::test]
    async fn flux_3_klein_base_on_fal_takes_its_lora_endpoints_with_no_lora() {
        let server = MockServer::start().await;
        let uri = server.uri();
        for at in ["blackforestlabs/flux-3/klein/base/text-to-image/lora", "blackforestlabs/flux-3/klein/base/edit-image/lora"] {
            Mock::given(method("POST"))
                .and(path(format!("/{at}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{uri}/out.png"), "content_type": "image/png" }] })))
                .mount(&server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path("/out.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\nX".to_vec()))
            .mount(&server)
            .await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-3-image-klein-base";
        let mut e = make_extras();
        e.size = Some("2048x2048".into());
        e.extra = Some(json!({ "enable_prompt_expansion": false }));
        let none = MaterializedRequest { refs: vec![] };
        p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &none).await.expect("generated");
        let one = MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Url("https://cdn.example/a.png".into()),
                time_s: None,
            }],
        };
        p.generate(&ref_schema(id), &make_base("recolour it", id), &make_extras_no_size(), &one).await.expect("generated");
        let received = server.received_requests().await.unwrap();
        let body_at = |at: &str| -> Value {
            serde_json::from_slice(&received.iter().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
        };
        let t2i = body_at("/blackforestlabs/flux-3/klein/base/text-to-image/lora");
        assert_eq!(t2i["image_size"], json!({ "width": 2048, "height": 2048 }), "{t2i}");
        assert_eq!(t2i["enable_prompt_expansion"], json!(false), "{t2i}");
        let edit = body_at("/blackforestlabs/flux-3/klein/base/edit-image/lora");
        assert_eq!(edit["image_urls"], json!(["https://cdn.example/a.png"]), "{edit}");
        for b in [&t2i, &edit] {
            assert!(b.get("loras").is_none() && b.get("image_url").is_none() && b.get("resolution").is_none(), "{b}");
        }
    }

    /// FLUX.2 on fal: every row is a text-to-image endpoint with an `/edit`
    /// twin, which a request with images goes to, its images as one
    /// `image_urls` list. [flex] and the klein base models take
    /// `guidance_scale` and `num_inference_steps`, and the base models a
    /// `negative_prompt`. No row sends `num_images`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/edit> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-pro/edit> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-flex/edit> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2/klein/9b/base/edit> (2026-11-04)
    #[tokio::test]
    async fn flux_2_on_fal_routes_by_images() {
        let rows = [
            ("fal/flux-2", "fal-ai/flux-2"),
            ("fal/flux-2-turbo", "fal-ai/flux-2/turbo"),
            ("fal/flux-2-flash", "fal-ai/flux-2/flash"),
            ("fal/flux-2-pro", "fal-ai/flux-2-pro"),
            ("fal/flux-2-max", "fal-ai/flux-2-max"),
            ("fal/flux-2-flex", "fal-ai/flux-2-flex"),
            ("fal/flux-2-klein-4b", "fal-ai/flux-2/klein/4b"),
            ("fal/flux-2-klein-9b", "fal-ai/flux-2/klein/9b"),
            ("fal/flux-2-klein-4b-base", "fal-ai/flux-2/klein/4b/base"),
            ("fal/flux-2-klein-9b-base", "fal-ai/flux-2/klein/9b/base"),
        ];
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{uri}/out.png"), "content_type": "image/png" }] })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/out.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\nX".to_vec()))
            .mount(&server)
            .await;
        let p = make_provider(&server.uri());
        let two = || MaterializedRequest {
            refs: vec![
                crate::proxy::materializer::MaterializedRef {
                    role: "init".into(),
                    form: MaterializedRefForm::Url("https://cdn.example/a.png".into()),
                    time_s: None,
                },
                crate::proxy::materializer::MaterializedRef {
                    role: "init".into(),
                    form: MaterializedRefForm::Url("https://cdn.example/b.png".into()),
                    time_s: None,
                },
            ],
        };
        let none = || MaterializedRequest { refs: vec![] };
        for (id, _) in rows {
            let mut e = make_extras();
            e.size = Some("1536x1024".into());
            p.generate(&ref_schema(id), &make_base("a canyon", id), &e, &none()).await.unwrap_or_else(|err| panic!("{id} text: {err:?}"));
            p.generate(&ref_schema(id), &make_base("merge them", id), &make_extras_no_size(), &two()).await.unwrap_or_else(|err| panic!("{id} edit: {err:?}"));
        }
        let received = server.received_requests().await.unwrap();
        let body_at = |at: &str| -> Value {
            serde_json::from_slice(&received.iter().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
        };
        for (id, endpoint) in rows {
            let t2i = body_at(&format!("/{endpoint}"));
            assert_eq!(t2i["image_size"], json!({ "width": 1536, "height": 1024 }), "{id}: {t2i}");
            assert!(t2i.get("image_urls").is_none() && t2i.get("num_images").is_none(), "{id}: {t2i}");
            let edit = body_at(&format!("/{endpoint}/edit"));
            assert_eq!(edit["image_urls"], json!(["https://cdn.example/a.png", "https://cdn.example/b.png"]), "{id}: {edit}");
            assert!(edit.get("image_url").is_none() && edit.get("num_images").is_none(), "{id}: {edit}");
        }
        // [flex]'s knobs and a base model's negative prompt reach the body.
        let id = "fal/flux-2-flex";
        let mut e = make_extras();
        e.guidance_scale = Some(4.5);
        e.steps = Some(40);
        p.generate(&ref_schema(id), &make_base("a lighthouse", id), &e, &none()).await.expect("flex");
        let id = "fal/flux-2-klein-9b-base";
        let mut base = make_base("a lighthouse", id);
        base.negative_prompt = Some("fog".into());
        p.generate(&ref_schema(id), &base, &make_extras(), &none()).await.expect("klein base");
        let received = server.received_requests().await.unwrap();
        let last = |at: &str| -> Value {
            serde_json::from_slice(&received.iter().rev().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
        };
        let flex = last("/fal-ai/flux-2-flex");
        assert_eq!((&flex["guidance_scale"], &flex["num_inference_steps"]), (&json!(4.5), &json!(40)), "{flex}");
        assert_eq!(last("/fal-ai/flux-2/klein/9b/base")["negative_prompt"], "fog");
    }

    /// FLUX.2 [pro] outpaint on fal sends the init image, each side's pixels
    /// as `expand_left` … `expand_bottom` ("Pixels to expand on the left of
    /// the image"), `extra`'s `mode`, and no prompt; `extra` cannot change a
    /// side. A request with no side to grow is refused before any call.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2-pro/outpaint> (2026-11-04)
    #[tokio::test]
    async fn flux_2_pro_outpaint_on_fal_sends_the_sides_and_no_prompt() {
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST"))
            .and(path("/fal-ai/flux-2-pro/outpaint"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{uri}/out.png"), "content_type": "image/png" }] })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/out.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\nX".to_vec()))
            .mount(&server)
            .await;
        let p = make_provider(&server.uri());
        let id = "fal/flux-2-pro-outpaint";
        let init = || MaterializedRequest {
            refs: vec![crate::proxy::materializer::MaterializedRef {
                role: "init".into(),
                form: MaterializedRefForm::Url("https://cdn.example/a.png".into()),
                time_s: None,
            }],
        };
        let mut e = make_extras_no_size();
        e.expand = Some(crate::types::Expand { left: 256, top: 0, right: 256, bottom: 128 });
        e.output_format = Some("png".into());
        e.extra = Some(json!({ "mode": "fast", "expand_left": 9 }));
        let out = p.generate(&ref_schema(id), &make_base("", id), &e, &init()).await.expect("outpainted");
        assert_eq!(out.content_type, "image/png");
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 2, "the submit, then the download");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(
            body,
            json!({ "image_url": "https://cdn.example/a.png", "expand_left": 256, "expand_top": 0, "expand_right": 256, "expand_bottom": 128, "mode": "fast", "output_format": "png" })
        );
        let mut nothing = make_extras_no_size();
        nothing.expand = None;
        let err = p.generate(&ref_schema(id), &make_base("", id), &nothing, &init()).await.expect_err("no side to grow");
        assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        assert_eq!(server.received_requests().await.unwrap().len(), 2, "nothing more was sent");
    }

    /// FLUX.1 [pro] on fal:
    /// - Kontext picks its endpoint by image count: none goes to
    ///   `…/text-to-image`, one to the base path as `image_url`, and two or
    ///   more to `…/multi` as `image_urls`, each with `aspect_ratio`.
    /// - Ultra sends its image prompt as `image_url`.
    /// - Fill and erase send the mask as `mask_url`, and erase sends no
    ///   `prompt`.
    /// - Redux sends its one image as `image_url`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/kontext/multi> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/fill> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/erase> (2026-11-04)
    #[tokio::test]
    async fn flux_1_pro_on_fal_routes_by_images_and_masks() {
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{uri}/out.png"), "content_type": "image/png" }] })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/out.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\nX".to_vec()))
            .mount(&server)
            .await;
        let p = make_provider(&server.uri());
        let image =
            |role: &str, url: &str| crate::proxy::materializer::MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(url.into()), time_s: None };
        let with = |refs: Vec<crate::proxy::materializer::MaterializedRef>| MaterializedRequest { refs };
        let mut ratio = make_extras_no_size();
        ratio.aspect_ratio = Some("21:9".into());
        for (id, base) in [("fal/flux-kontext-pro", "fal-ai/flux-pro/kontext"), ("fal/flux-kontext-max", "fal-ai/flux-pro/kontext/max")] {
            p.generate(&ref_schema(id), &make_base("a canyon", id), &ratio, &with(vec![])).await.unwrap_or_else(|e| panic!("{id} text: {e:?}"));
            p.generate(&ref_schema(id), &make_base("make it night", id), &ratio, &with(vec![image("init", "https://cdn.example/a.png")]))
                .await
                .unwrap_or_else(|e| panic!("{id} one: {e:?}"));
            let two = vec![image("init", "https://cdn.example/a.png"), image("init", "https://cdn.example/b.png")];
            p.generate(&ref_schema(id), &make_base("merge them", id), &ratio, &with(two)).await.unwrap_or_else(|e| panic!("{id} two: {e:?}"));
            let received = server.received_requests().await.unwrap();
            let body_at = |at: String| -> Value {
                serde_json::from_slice(&received.iter().rev().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
            };
            let t2i = body_at(format!("/{base}/text-to-image"));
            assert_eq!(t2i["aspect_ratio"], "21:9", "{id}: {t2i}");
            assert!(t2i.get("image_url").is_none() && t2i.get("image_urls").is_none(), "{id}: {t2i}");
            let one = body_at(format!("/{base}"));
            assert_eq!(one["image_url"], "https://cdn.example/a.png", "{id}: {one}");
            assert!(one.get("image_urls").is_none(), "{id}: {one}");
            let multi = body_at(format!("/{base}/multi"));
            assert_eq!(multi["image_urls"], json!(["https://cdn.example/a.png", "https://cdn.example/b.png"]), "{id}: {multi}");
            assert!(multi.get("image_url").is_none(), "{id}: {multi}");
        }
        let id = "fal/flux-pro-1.1-ultra";
        p.generate(&ref_schema(id), &make_base("a canyon", id), &ratio, &with(vec![image("redux", "https://cdn.example/style.png")])).await.expect("ultra");
        let id = "fal/flux-pro-fill";
        p.generate(
            &ref_schema(id),
            &make_base("a red door", id),
            &make_extras_no_size(),
            &with(vec![image("init", "https://cdn.example/a.png"), image("mask", "https://cdn.example/m.png")]),
        )
        .await
        .expect("fill");
        let id = "fal/flux-pro-erase";
        p.generate(
            &ref_schema(id),
            &make_base("", id),
            &make_extras_no_size(),
            &with(vec![image("mask", "https://cdn.example/m.png"), image("init", "https://cdn.example/a.png")]),
        )
        .await
        .expect("erase");
        let id = "fal/flux-pro-1.1-redux";
        p.generate(&ref_schema(id), &make_base("", id), &make_extras_no_size(), &with(vec![image("init", "https://cdn.example/a.png")])).await.expect("redux");
        let received = server.received_requests().await.unwrap();
        let body_at = |at: &str| -> Value {
            serde_json::from_slice(&received.iter().rev().find(|r| r.url.path() == at).unwrap_or_else(|| panic!("no call to {at}")).body).unwrap()
        };
        let ultra = body_at("/fal-ai/flux-pro/v1.1-ultra");
        assert_eq!((ultra["image_url"].as_str(), ultra["aspect_ratio"].as_str()), (Some("https://cdn.example/style.png"), Some("21:9")), "{ultra}");
        for at in ["/fal-ai/flux-pro/v1/fill", "/fal-ai/flux-pro/v1/erase"] {
            let b = body_at(at);
            assert_eq!((b["image_url"].as_str(), b["mask_url"].as_str()), (Some("https://cdn.example/a.png"), Some("https://cdn.example/m.png")), "{at}: {b}");
            assert!(b.get("image_urls").is_none(), "{at}: {b}");
        }
        assert_eq!(body_at("/fal-ai/flux-pro/v1/fill")["prompt"], "a red door");
        assert!(body_at("/fal-ai/flux-pro/v1/erase").get("prompt").is_none(), "erase takes no prompt");
        assert_eq!(body_at("/fal-ai/flux-pro/v1.1/redux")["image_url"], "https://cdn.example/a.png");
        // Fill and erase need their mask (or a region drawn as one): without
        // it nothing is sent ("mask_url" is required on both).
        let sent = received.len();
        for id in ["fal/flux-pro-fill", "fal/flux-pro-erase"] {
            let err = p
                .generate(&ref_schema(id), &make_base("", id), &make_extras_no_size(), &with(vec![image("init", "https://cdn.example/a.png")]))
                .await
                .expect_err(id);
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{id}: {err:?}");
        }
        assert_eq!(server.received_requests().await.unwrap().len(), sent, "nothing more was sent");
    }

    /// Recraft V4 and V4.1 on fal: each row's own endpoint, the size as
    /// `image_size` {width, height}, and a palette as `colors` [{r, g, b}].
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v4.1/text-to-image> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/v4.1/flash/text-to-image> (2026-11-04)
    #[tokio::test]
    async fn recraft_v4_on_fal_sends_its_size_and_palette() {
        let rows = [
            ("fal/recraft-v4", "fal-ai/recraft/v4/text-to-image"),
            ("fal/recraft-v4-pro", "fal-ai/recraft/v4/pro/text-to-image"),
            ("fal/recraft-v4-vector", "fal-ai/recraft/v4/text-to-vector"),
            ("fal/recraft-v4-pro-vector", "fal-ai/recraft/v4/pro/text-to-vector"),
            ("fal/recraft-v4.1", "fal-ai/recraft/v4.1/text-to-image"),
            ("fal/recraft-v4.1-pro", "fal-ai/recraft/v4.1/pro/text-to-image"),
            ("fal/recraft-v4.1-vector", "fal-ai/recraft/v4.1/text-to-vector"),
            ("fal/recraft-v4.1-pro-vector", "fal-ai/recraft/v4.1/pro/text-to-vector"),
            ("fal/recraft-v4.1-utility", "fal-ai/recraft/v4.1/utility/text-to-image"),
            ("fal/recraft-v4.1-utility-pro", "fal-ai/recraft/v4.1/utility/pro/text-to-image"),
            ("fal/recraft-v4.1-flash", "recraft/v4.1/flash/text-to-image"),
            ("fal/recraft-v4.1-flash-v2", "recraft/v4.1/flash/v2/text-to-image"),
        ];
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{uri}/out.svg"), "content_type": "image/svg+xml" }] })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/out.svg"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec()))
            .mount(&server)
            .await;
        let p = make_provider(&server.uri());
        for (id, _) in rows {
            let mut e = make_extras_no_size();
            e.size = Some(if id.contains("pro") { "2048x2048" } else { "1536x768" }.into());
            e.palette = Some(vec!["#ff6432".into(), "#081820".into()]);
            let out = p
                .generate(&ref_schema(id), &make_base("a fox logo", id), &e, &MaterializedRequest { refs: vec![] })
                .await
                .unwrap_or_else(|err| panic!("{id}: {err:?}"));
            assert_eq!(out.content_type, "image/svg+xml", "{id}: fal's own content_type");
        }
        let received = server.received_requests().await.unwrap();
        for (id, endpoint) in rows {
            let body: Value = serde_json::from_slice(
                &received.iter().find(|r| r.url.path() == format!("/{endpoint}")).unwrap_or_else(|| panic!("no call to {endpoint}")).body,
            )
            .unwrap();
            let (w, h) = if id.contains("pro") { (2048, 2048) } else { (1536, 768) };
            assert_eq!(body["image_size"], json!({ "width": w, "height": h }), "{id}: {body}");
            assert_eq!(body["colors"], json!([{ "r": 255, "g": 100, "b": 50 }, { "r": 8, "g": 24, "b": 32 }]), "{id}: {body}");
            assert_eq!(body["prompt"], "a fox logo", "{id}");
        }
    }

    /// The rest of Recraft on fal:
    /// - V3 with an image goes to `/image-to-image` (`image_url`, `strength`,
    ///   `negative_prompt`), and without one to text-to-image with neither of
    ///   those fields.
    /// - A style row sends its `style` references as `image_urls`.
    /// - Vectorize and the upscalers send only `image_url` and read fal's one
    ///   `image`.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v3/image-to-image> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=recraft/v4/style/text-to-image> (2026-11-04)
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/vectorize> (2026-11-04)
    #[tokio::test]
    async fn recraft_operations_on_fal_send_their_own_fields() {
        let server = MockServer::start().await;
        let uri = server.uri();
        for at in ["/fal-ai/recraft/vectorize", "/recraft/vectorize/pro", "/fal-ai/recraft/upscale/crisp", "/fal-ai/recraft/upscale/creative"] {
            Mock::given(method("POST"))
                .and(path(at))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({ "image": { "url": format!("{uri}/one.svg"), "content_type": "image/svg+xml" } })),
                )
                .mount(&server)
                .await;
        }
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{uri}/out.png"), "content_type": "image/png" }] })))
            .mount(&server)
            .await;
        for (at, bytes) in [("/out.png", &b"\x89PNG\r\n\x1a\nX"[..]), ("/one.svg", &b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"[..])] {
            Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_bytes(bytes)).mount(&server).await;
        }
        let p = make_provider(&server.uri());
        let image =
            |role: &str, url: &str| crate::proxy::materializer::MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(url.into()), time_s: None };
        let with = |refs: Vec<crate::proxy::materializer::MaterializedRef>| MaterializedRequest { refs };
        let mut e = make_extras_no_size();
        e.strength = Some(0.3);
        e.palette = Some(vec!["#ff6432".into()]);
        let mut base = make_base("a fox", "fal/recraft-v3");
        base.negative_prompt = Some("blur".into());
        p.generate(&ref_schema("fal/recraft-v3"), &base, &e, &with(vec![image("init", "https://cdn.example/a.png")])).await.expect("v3 image");
        p.generate(&ref_schema("fal/recraft-v3"), &base, &e, &with(vec![])).await.expect("v3 text");
        let mut styled = make_extras_no_size();
        styled.extra = Some(json!({ "style_match": "precise" }));
        let refs = vec![image("style", "https://cdn.example/s1.png"), image("style", "https://cdn.example/s2.png")];
        p.generate(&ref_schema("fal/recraft-v4-style"), &make_base("a fox", "fal/recraft-v4-style"), &styled, &with(refs)).await.expect("style");
        for id in ["fal/recraft-vectorize", "fal/recraft-vectorize-pro", "fal/recraft-upscale-crisp", "fal/recraft-upscale-creative"] {
            let out = p
                .generate(&ref_schema(id), &make_base("", id), &make_extras_no_size(), &with(vec![image("init", "https://cdn.example/a.png")]))
                .await
                .unwrap_or_else(|err| panic!("{id}: {err:?}"));
            assert_eq!(out.content_type, "image/svg+xml", "{id}: fal's own content_type");
        }
        let received = server.received_requests().await.unwrap();
        let bodies = |at: &str| -> Vec<Value> { received.iter().filter(|r| r.url.path() == at).map(|r| serde_json::from_slice(&r.body).unwrap()).collect() };
        let i2i = &bodies("/fal-ai/recraft/v3/image-to-image")[0];
        assert_eq!(
            (i2i["image_url"].as_str(), &i2i["strength"], i2i["negative_prompt"].as_str()),
            (Some("https://cdn.example/a.png"), &json!(0.3), Some("blur")),
            "{i2i}"
        );
        assert_eq!(i2i["colors"], json!([{ "r": 255, "g": 100, "b": 50 }]), "{i2i}");
        let t2i = &bodies("/fal-ai/recraft/v3/text-to-image")[0];
        assert!(t2i.get("strength").is_none() && t2i.get("negative_prompt").is_none() && t2i.get("image_url").is_none(), "text-to-image takes neither: {t2i}");
        let style = &bodies("/recraft/v4/style/text-to-image")[0];
        assert_eq!(style["image_urls"], json!(["https://cdn.example/s1.png", "https://cdn.example/s2.png"]), "{style}");
        assert_eq!(style["style_match"], "precise", "{style}");
        for at in ["/fal-ai/recraft/vectorize", "/recraft/vectorize/pro", "/fal-ai/recraft/upscale/crisp", "/fal-ai/recraft/upscale/creative"] {
            assert_eq!(bodies(at), vec![json!({ "image_url": "https://cdn.example/a.png" })], "{at}");
        }
    }

    fn make_extras_no_size() -> ImageExtras {
        let mut e = make_extras();
        e.size = None;
        e
    }

    #[tokio::test]
    async fn generates_flux_dev_image() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;

        let image_url = format!("{}/output.png", image_server.uri());

        // Mock POST /fal-ai/flux/dev
        Mock::given(method("POST"))
            .and(path("/fal-ai/flux/dev"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "images": [{
                    "url": image_url,
                    "content_type": "image/jpeg",
                    "width": 1024,
                    "height": 1024
                }],
                "timings": {},
                "seed": 42
            })))
            .mount(&server)
            .await;

        // Mock GET to image URL
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"FAKEJPEGDATA".to_vec()).insert_header("content-type", "image/jpeg"))
            .mount(&image_server)
            .await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("fal/flux-dev");
        let base = make_base("a neon city at night", "fal/flux-dev");
        let mut extras = make_extras();
        extras.output_format = Some("png".into());
        let materialized = empty_materialized();

        let result = provider.generate(&schema, &base, &extras, &materialized).await;
        assert!(result.is_ok(), "generate failed: {:?}", result.err());
        let output = result.unwrap();
        assert_eq!(output.data, b"FAKEJPEGDATA");

        // Verify outbound request body
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();

        assert_eq!(body["prompt"], "a neon city at night");
        assert_eq!(body["image_size"]["width"], 1024);
        assert_eq!(body["image_size"]["height"], 1024);
        assert_eq!(body["seed"], 42);
        assert_eq!(body["guidance_scale"], 3.5);
        assert_eq!(body["num_inference_steps"], 28);
        assert_eq!(body["output_format"], "png", "PixelGenie L9: the asked container");
    }

    /// fal renamed `fal-ai/recraft-v3` to `fal-ai/recraft/v3/text-to-image`:
    /// <https://fal.ai/models/fal-ai/recraft-v3> 308-redirects there, and the
    /// model registry (`api.fal.ai/v1/models`) returns the old id without
    /// metadata. Both ids publish the same input schema (`prompt` of at most
    /// 1000 chars, `style`, `image_size`, `colors`, `style_id`), so the catalog
    /// id `fal/recraft-v3` keeps working by moving only the endpoint path.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/recraft/v3/text-to-image>
    #[tokio::test]
    async fn recraft_v3_posts_to_the_renamed_endpoint() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/output.webp", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/fal-ai/recraft/v3/text-to-image"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "images": [{ "url": image_url, "content_type": "image/webp" }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"FAKEWEBP".to_vec())).mount(&image_server).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("fal/recraft-v3");
        let mut base = make_base("a minimalist fox logo", "fal/recraft-v3");
        base.seed = None;
        // Only what the catalog lets through for this model: prompt + style.
        let extras = ImageExtras {
            vendor_job: Default::default(),
            size: None,
            steps: None,
            guidance_scale: None,
            style: Some("vector_illustration".to_string()),
            ..make_extras()
        };

        let output = provider.generate(&schema, &base, &extras, &empty_materialized()).await.expect("generate");
        assert_eq!(output.data, b"FAKEWEBP");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].url.path(), "/fal-ai/recraft/v3/text-to-image");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["prompt"], "a minimalist fox logo");
        assert_eq!(body["style"], "vector_illustration");
    }

    /// `fal/flux-2` is FLUX.2 [dev] at `fal-ai/flux-2`. Unknown ids fall back
    /// to `fal-ai/flux/dev`, so without its own arm the request silently ran
    /// on FLUX.1 [dev]. Its input takes `guidance_scale`, `num_inference_steps`
    /// and `image_size` like the other FLUX endpoints.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-2>
    #[tokio::test]
    async fn flux_2_posts_to_the_flux_2_endpoint() {
        let server = MockServer::start().await;
        let image_server = MockServer::start().await;
        let image_url = format!("{}/output.png", image_server.uri());

        Mock::given(method("POST"))
            .and(path("/fal-ai/flux-2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "images": [{ "url": image_url, "content_type": "image/png" }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"FAKEPNG".to_vec())).mount(&image_server).await;

        let provider = make_provider(&server.uri());
        let schema = ref_schema("fal/flux-2");
        let base = make_base("a neon city at night", "fal/flux-2");
        let output = provider.generate(&schema, &base, &make_extras(), &empty_materialized()).await.expect("generate");
        assert_eq!(output.data, b"FAKEPNG");

        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].url.path(), "/fal-ai/flux-2");
        let body: Value = serde_json::from_slice(&received[0].body).unwrap();
        assert_eq!(body["guidance_scale"], 3.5);
        assert_eq!(body["num_inference_steps"], 28);
        assert_eq!(body["image_size"]["width"], 1024);
    }

    // ─── fal audit, 2026-10-30: F04-F09, F11 ────────────────────────────────

    fn configured(api_base: Option<&str>, options: Option<Value>) -> FalProvider {
        let mut p = FalProvider::new();
        p.configure(ProviderInstanceConfig { api_key: "test-key".into(), api_base: api_base.map(str::to_string), options, ..Default::default() });
        p
    }

    /// F09: `providers.fal.api_base` is fal's QUEUE host for video and 3D;
    /// images run on its sync host, which is not that one.
    #[test]
    fn images_run_on_fals_sync_host_beside_its_queue_host() {
        assert_eq!(configured(None, None).sync_base(), "https://fal.run");
        assert_eq!(configured(Some("https://queue.fal.run"), None).sync_base(), "https://fal.run");
        assert_eq!(configured(Some("https://fal-proxy.example/fal"), None).sync_base(), "https://fal-proxy.example/fal");
        let split = configured(Some("https://queue.fal.run"), Some(json!({ "sync_api_base": "https://sync.example/" })));
        assert_eq!(split.sync_base(), "https://sync.example");
    }

    async fn image_answer(server: &MockServer, endpoint: &str, images: &MockServer) {
        Mock::given(method("POST"))
            .and(path(format!("/{endpoint}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{}/out.png", images.uri()), "content_type": "image/png" }] })),
            )
            .mount(server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"PNG".to_vec())).mount(images).await;
    }

    /// F05, F06: what litegen sets, `extra` cannot replace, and `num_images`
    /// is never sent — fal would bill every image it made and litegen keeps
    /// one, and Recraft V3 has no such field.
    #[tokio::test]
    async fn extra_cannot_replace_what_litegen_sends_and_num_images_is_never_sent() {
        let (server, images) = (MockServer::start().await, MockServer::start().await);
        image_answer(&server, "fal-ai/flux/dev", &images).await;
        let mut base = make_base("a lighthouse", "fal/flux-dev");
        base.n = 2;
        let mut extras = make_extras();
        extras.extra =
            Some(json!({ "prompt": "something else", "num_images": 4, "sync_mode": true, "seed": 7, "image_size": "square", "enable_safety_checker": false }));
        make_provider(&server.uri()).generate(&ref_schema("fal/flux-dev"), &base, &extras, &empty_materialized()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!((body["prompt"].as_str(), body["seed"].as_i64()), (Some("a lighthouse"), Some(42)), "{body}");
        assert_eq!(body["image_size"], json!({ "width": 1024, "height": 1024 }), "{body}");
        assert!(body.get("num_images").is_none() && body.get("sync_mode").is_none(), "{body}");
        assert_eq!(body["enable_safety_checker"], false, "a knob litegen does not own still passes: {body}");
    }

    /// fast-sdxl's container field is `format` ("enum": ["jpeg", "png"],
    /// default "jpeg"), not `output_format`: the asked container goes as it,
    /// and `extra` cannot replace it.
    /// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/fast-sdxl> (2026-11-03)
    #[tokio::test]
    async fn fast_sdxl_takes_its_container_as_format() {
        let (server, images) = (MockServer::start().await, MockServer::start().await);
        image_answer(&server, "fal-ai/fast-sdxl", &images).await;
        let mut extras = make_extras();
        extras.output_format = Some("png".into());
        extras.extra = Some(json!({ "format": "jpeg" }));
        make_provider(&server.uri()).generate(&ref_schema("fal/sdxl"), &make_base("a lighthouse", "fal/sdxl"), &extras, &empty_materialized()).await.unwrap();
        let body: Value = serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
        assert_eq!(body["format"], "png", "{body}");
        assert!(body.get("output_format").is_none(), "fast-sdxl has no output_format: {body}");
    }

    /// F04: once fal answered 2xx it has run, and billed, the job — a result
    /// that will not download is never worth a second, billed run.
    #[tokio::test]
    async fn a_result_that_will_not_download_after_fal_ran_is_never_run_again() {
        let (server, images) = (MockServer::start().await, MockServer::start().await);
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(503)).mount(&images).await;
        // A host that answers 503, and one that refuses the connection.
        for url in [format!("{}/out.png", images.uri()), "http://127.0.0.1:1/out.png".to_string()] {
            server.reset().await;
            Mock::given(method("POST"))
                .and(path("/fal-ai/flux/dev"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": url, "content_type": "image/png" }] })))
                .mount(&server)
                .await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("fal/flux-dev"), &make_base("x", "fal/flux-dev"), &make_extras(), &empty_materialized())
                .await
                .unwrap_err();
            assert!(matches!(err, ProviderError::Lost { .. }), "{url}: {err:?}");
        }
    }

    /// F08: fal's model errors are an array of `{loc, msg}`, a gateway's page
    /// is not JSON at all, and `X-Fal-Needs-Retry` says whether to ask again.
    #[tokio::test]
    async fn fals_errors_are_read_whole_whatever_their_shape() {
        for (answer, says, retryable) in [
            (
                ResponseTemplate::new(422)
                    .set_body_json(json!({ "detail": [{ "loc": ["body", "image_size"], "msg": "unsupported size", "type": "value_error" }] })),
                "body.image_size: unsupported size",
                false,
            ),
            (ResponseTemplate::new(502).set_body_string("<html>Bad Gateway</html>"), "Bad Gateway", true),
            (
                ResponseTemplate::new(429).set_body_json(json!({ "detail": "Too many concurrent requests", "error_type": "rate_limited" })),
                "Too many concurrent requests",
                true,
            ),
            (
                ResponseTemplate::new(500).insert_header("x-fal-needs-retry", "0").set_body_json(json!({ "detail": "the model failed" })),
                "the model failed",
                false,
            ),
            (ResponseTemplate::new(400).insert_header("x-fal-needs-retry", "1").set_body_json(json!({ "detail": "try again" })), "try again", true),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).and(path("/fal-ai/flux/dev")).respond_with(answer).mount(&server).await;
            let err = make_provider(&server.uri())
                .generate(&ref_schema("fal/flux-dev"), &make_base("x", "fal/flux-dev"), &make_extras(), &empty_materialized())
                .await
                .unwrap_err();
            match &err {
                ProviderError::RequestFailed { message, retryable: r, .. } => {
                    assert!(message.contains(says), "{says}: {message}");
                    assert_eq!(*r, retryable, "{says}: {err:?}");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// A call on fal.run runs the model itself, so its refusal may come after a
    /// runner was at work, and be billed: it is neither sent again nor counted as
    /// nothing. What is refused before that, and an error of fal's own, costs
    /// nothing. A gateway that gave up waiting says nothing of the run.
    /// @see <https://fal.ai/docs/documentation/model-apis/faq.md> (2026-12-26)
    /// @see <https://fal.ai/docs/api-reference/inference-api/sync/run.md> (2026-12-26)
    #[tokio::test]
    async fn a_refusal_of_a_run_may_have_been_billed() {
        use crate::providers::Made;
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let refused = |kind: &str| ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "loc": ["body", "prompt"], "msg": "no", "type": kind }] }));
        let says = |status: u16| ResponseTemplate::new(status).set_body_json(json!({ "detail": "no" }));
        let page = |status: u16| ResponseTemplate::new(status).set_body_string("<html>no</html>");
        for (what, answer, made, again) in [
            ("its image was withheld", refused("content_policy_violation"), Made::Maybe, false),
            ("withheld, and to be sent again", refused("content_policy_violation").insert_header("X-Fal-Needs-Retry", "1"), Made::Maybe, false),
            ("the run's own words", says(422), Made::Maybe, false),
            ("withheld, and not billed", refused("content_policy_violation").insert_header("X-Fal-Billable-Units", "0"), Made::Nothing, false),
            ("a field was missing", refused("missing"), Made::Nothing, false),
            ("a field was too large", refused("less_than_equal"), Made::Nothing, false),
            ("its key", says(401), Made::Nothing, false),
            ("its balance", says(403), Made::Nothing, false),
            ("no such model", says(404), Made::Nothing, false),
            ("a header was wrong", says(400), Made::Nothing, false),
            // "Bad user input, validation failure | 422 or 400" is what fal tells whoever writes a model, and a runner's answer names it.
            ("the model turned it down", says(400).insert_header("X-Fal-Served-From", "runner-1"), Made::Maybe, false),
            ("too many at once", says(429), Made::Nothing, true),
            (
                "the model broke",
                ResponseTemplate::new(500).insert_header("X-Fal-Error-Type", "internal_server_error").set_body_json(json!({ "detail": "no" })),
                Made::Nothing,
                true,
            ),
            (
                "the model ran out of time",
                ResponseTemplate::new(504).insert_header("X-Fal-Error-Type", "generation_timeout").set_body_json(json!({ "detail": "no" })),
                Made::Nothing,
                true,
            ),
            ("a gateway was broken", page(502), Made::Nothing, true),
            ("a gateway gave up waiting", page(504), Made::Maybe, false),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST")).and(path("/fal-ai/flux/dev")).respond_with(answer).mount(&server).await;
            let (provider, taken) = (make_provider(&server.uri()), std::sync::Arc::new(AtomicBool::new(false)));
            let (model, base, extras, no_images) = (ref_schema("fal/flux-dev"), make_base("x", "fal/flux-dev"), make_extras(), empty_materialized());
            let e = crate::providers::noting_taken_work(taken.clone(), provider.generate(&model, &base, &extras, &no_images)).await.expect_err(what);
            assert_eq!((e.made(taken.load(SeqCst)), e.is_retryable()), (made, again), "{what}: {e:?}");
        }
    }

    /// F11: a result URL is fetched only from a public address, and never
    /// past the size limit.
    #[tokio::test]
    async fn a_result_is_fetched_only_from_a_public_address() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/fal-ai/flux/dev"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "images": [{ "url": "http://169.254.169.254/latest/meta-data", "content_type": "image/png" }] })),
            )
            .mount(&server)
            .await;
        let mut p = make_provider(&server.uri());
        p.public_assets_only = true;
        let err = p.generate(&ref_schema("fal/flux-dev"), &make_base("x", "fal/flux-dev"), &make_extras(), &empty_materialized()).await.unwrap_err();
        assert!(matches!(&err, ProviderError::Lost { message, .. } if message.contains("refused")), "{err:?}");
    }
}
