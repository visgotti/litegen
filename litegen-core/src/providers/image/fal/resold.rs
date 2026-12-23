//! The image models other vendors make and fal resells: Google's Nano Banana,
//! OpenAI's GPT Image, ByteDance's Seedream, Ideogram, Meta's Muse, xAI's Grok
//! Imagine, Alibaba's Qwen-Image, Wan and Z-Image, Kling, Microsoft's MAI,
//! MiniMax's H3, Krea, Luma's Uni-1, and Tencent's, Vidu's, HiDream's and
//! Baidu's; and the operations on one image that Google, Topaz, Ideogram and
//! Pixelcut sell there.
//!
//! fal serves each as a text-to-image endpoint and an edit endpoint. They
//! share fal's names for most fields (`image_size`, `output_format`, `seed`…)
//! and differ in the same few ways, so a model is an entry of [`MODELS`], not
//! an arm of code: which endpoints, how the images and the tier go, and what
//! can't go together. What a model takes at all is its catalog row's to say.
//!
//! They run on fal's queue (`FalProvider::run_queued`): they take from
//! seconds to minutes, and fal's own advice for its synchronous host is "For
//! long requests, use the Queue API".
//!
//! Every endpoint's schema is
//! `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<endpoint>`,
//! read 2026-12-23; its price and limits are on `https://fal.ai/models/<endpoint>`.
//! @see <https://fal.ai/docs/api-reference/inference-api/sync/run.md> (2026-12-23)

use serde_json::{json, Map, Value};

use crate::capabilities::ModelSchema;
use crate::providers::{BaseGenerationRequest, ImageExtras, ProviderError};
use crate::proxy::materializer::{sniff_image_mime, MaterializedRef, MaterializedRefForm};

/// One resold model.
pub(super) struct Model {
    /// Its catalog id, after `fal/`.
    pub id: &'static str,
    /// Where a request with no image goes.
    pub text: &'static str,
    /// Where a request with images goes.
    pub edit: &'static str,
    /// Where one with a mask goes, when that is a third endpoint.
    inpaint: Option<&'static str>,
    /// How the edit endpoint takes the images.
    images: Images,
    /// The list the text endpoint takes references in: without an image to
    /// edit (`init`), they stay there.
    text_references: Option<&'static str>,
    /// What its mask is called. The mask arrives in the row's convention.
    mask: &'static str,
    /// How litegen's `resolution` goes.
    tier: Tier,
    /// The size a text request asks for when it names none, on an endpoint
    /// whose own default leaves it, and its price, to the model.
    unsized_text: Option<(u32, u32)>,
    /// The size an edit asks for when the request names none.
    unsized_edit: UnsizedEdit,
    /// What only the text endpoint takes, by litegen's names.
    text_only: &'static [&'static str],
    /// What only the edit endpoint takes.
    edit_only: &'static [&'static str],
    /// Two fields that can't go together.
    either: Option<(&'static str, &'static str)>,
    /// With a mask, the output is the image's own size: nothing else sets it.
    mask_keeps_size: bool,
    /// The endpoint can't run without a mask.
    needs_mask: bool,
    /// The largest image it is sent, in pixels: past it, fal bills more than
    /// the row's one price.
    most_pixels: Option<u64>,
}

/// How an edit endpoint takes a request's images.
enum Images {
    /// All in one list, in the order sent.
    List(&'static str),
    /// The image to edit (`init`) alone as `image_url`, the others, where it
    /// takes any, in this list.
    Source(Option<&'static str>),
    /// Krea 2's `[{image_url, strength}]`, "reference images that guide the
    /// style".
    Styles(&'static str),
    /// The `init` image and the one `reference` beside it, each as a field of
    /// its own: a try-on's person and product.
    Pair(&'static str, &'static str),
    /// Kling 4.0's long page: product photos (`init`) make an "ecommerce"
    /// page; a `style` and a `subject` image steer a "webpage".
    Page,
}

/// How an endpoint takes litegen's tier (`1K`, `2K`…).
enum Tier {
    /// As `resolution`, spelled as litegen spells it.
    Resolution,
    /// As `resolution`, in lower case: "2k".
    LowerCase,
    /// As an `image_size` named after it: "auto_2K".
    AutoSize,
    /// As the `upscale_factor` that makes the image that large: Topaz's
    /// upscalers are told how much to enlarge, and bill by what comes out.
    Factor,
}

/// The size of an edit that names none, on an endpoint where that decides the
/// price.
enum UnsizedEdit {
    /// fal's default: the price doesn't hang on the image.
    Vendor,
    /// The image's own shape in this many pixels, which is what the row's
    /// price for such an edit is for. fal would let the model choose.
    Shape(Shape),
    /// fal's default, the image's own size, up to this many pixels. A larger
    /// image, which fal bills at a dearer tier, is asked for its shape in
    /// them; one that can't be told a size (a mask, `edit_precision` high) is
    /// refused.
    Within(Shape),
}

/// A size an endpoint takes: at most `pixels`, each side a multiple of `step`,
/// and neither side more than `aspect` times the other.
struct Shape {
    pixels: u32,
    step: u32,
    aspect: f64,
}

impl Shape {
    /// The size closest to `w` x `h`'s shape: never more pixels, and never a
    /// longer shape, than this allows.
    fn of(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let step = f64::from(self.step);
        let (long, short) = (f64::from(w.max(h)), f64::from(w.min(h).max(1)));
        let ratio = (long / short).min(self.aspect);
        // A hair of slack, so an exact multiple isn't rounded away from.
        let mut long = ((f64::from(self.pixels) * ratio).sqrt() / step + 1e-6).floor().max(1.0) * step;
        loop {
            let short = (long / ratio / step - 1e-6).ceil().max(1.0) * step;
            if long * short <= f64::from(self.pixels) || long <= step {
                let (long, short) = (long as u32, short as u32);
                return if w >= h { (long, short) } else { (short, long) };
            }
            long -= step;
        }
    }
}

/// About a megapixel, which OpenAI's 3:1 and multiples of 16 fit in ("Concrete
/// sizes must have both dimensions as multiples of 16, max edge 3840px, aspect
/// ratio <= 3:1").
const ONE_MEGAPIXEL: UnsizedEdit = UnsizedEdit::Shape(Shape { pixels: 1024 * 1024, step: 16, aspect: 3.0 });

/// The same, for MAI-Image, whose "Each side must be at least 768 pixels": a
/// megapixel is that much of a side up to 16:9.
const ONE_MEGAPIXEL_OF_768: UnsizedEdit = UnsizedEdit::Shape(Shape { pixels: 1024 * 1024, step: 16, aspect: 16.0 / 9.0 });

/// Ideogram 4.6's 2K, past which it bills at 4K: "multiples of 32, at most 4096
/// per side", which 4:1 reaches at 2048 x 2048 pixels.
const IDEOGRAM_2K: Shape = Shape { pixels: 2048 * 2048, step: 32, aspect: 4.0 };

/// The pixels Topaz's output has at each tier, a little under the 4 and 16
/// megapixels it is billed as ("per started 2 megapixels of output"), since it
/// rounds each side itself.
const TOPAZ_TIERS: &[(&str, f64)] = &[("2K", 3_960_000.0), ("4K", 15_900_000.0)];

/// Topaz's largest factor: "Factor to upscale the image by", 1 to 4.
const TOPAZ_FACTOR: f64 = 4.0;

/// What an entry leaves unsaid.
const MODEL: Model = Model {
    id: "",
    text: "",
    edit: "",
    inpaint: None,
    images: Images::List("image_urls"),
    text_references: None,
    mask: "mask_url",
    tier: Tier::Resolution,
    unsized_text: None,
    unsized_edit: UnsizedEdit::Vendor,
    text_only: &[],
    edit_only: &[],
    either: None,
    mask_keeps_size: false,
    needs_mask: false,
    most_pixels: None,
};

/// Two ways to say one `image_size`.
const SIZE_OR_TIER: Option<(&str, &str)> = Some(("size", "resolution"));

pub(super) const MODELS: &[Model] = &[
    // ─── Google Nano Banana ───────────────────────────────────────────────────
    // "Cannot be combined with `mask_url`, because masked edits always keep the
    // dimensions of the base image."
    Model { id: "nano-banana-3", text: "google/nano-banana-3", edit: "google/nano-banana-3/edit", mask_keeps_size: true, ..MODEL },
    Model { id: "nano-banana-2.1", text: "google/nano-banana-2.1", edit: "google/nano-banana-2.1/edit", ..MODEL },
    Model { id: "nano-banana-lite", text: "google/nano-banana-lite", edit: "google/nano-banana-lite/edit", ..MODEL },
    Model { id: "nano-banana-2", text: "fal-ai/nano-banana-2", edit: "fal-ai/nano-banana-2/edit", ..MODEL },
    Model { id: "nano-banana-pro", text: "fal-ai/nano-banana-pro", edit: "fal-ai/nano-banana-pro/edit", ..MODEL },
    // ─── OpenAI GPT Image ─────────────────────────────────────────────────────
    Model { id: "gpt-image-2.6-sunburst", text: "openai/gpt-image-2.6/sunburst/text-to-image", edit: "openai/gpt-image-2.6/sunburst/edit", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model { id: "gpt-image-2.6-flare", text: "openai/gpt-image-2.6/flare/text-to-image", edit: "openai/gpt-image-2.6/flare/edit", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model { id: "gpt-image-2.5-sunburst", text: "openai/gpt-image-2.5/sunburst/text-to-image", edit: "openai/gpt-image-2.5/sunburst/edit", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model { id: "gpt-image-2.5-flare", text: "openai/gpt-image-2.5/flare/text-to-image", edit: "openai/gpt-image-2.5/flare/edit", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model { id: "gpt-image-2", text: "openai/gpt-image-2", edit: "openai/gpt-image-2/edit", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    // ─── ByteDance Seedream ───────────────────────────────────────────────────
    Model { id: "seedream-5.5", text: "bytedance/seedream/v5.5/text-to-image", edit: "bytedance/seedream/v5.5/edit", tier: Tier::AutoSize, either: SIZE_OR_TIER, ..MODEL },
    Model { id: "seedream-5-pro", text: "bytedance/seedream/v5/pro/text-to-image", edit: "bytedance/seedream/v5/pro/edit", tier: Tier::AutoSize, either: SIZE_OR_TIER, ..MODEL },
    Model { id: "seedream-5-flash", text: "bytedance/seedream/v5/flash/text-to-image", edit: "bytedance/seedream/v5/flash/edit", tier: Tier::AutoSize, either: SIZE_OR_TIER, ..MODEL },
    Model { id: "seedream-5-lite", text: "bytedance/seedream/v5/lite/text-to-image", edit: "bytedance/seedream/v5/lite/edit", tier: Tier::AutoSize, either: SIZE_OR_TIER, ..MODEL },
    Model { id: "seedream-4.5", text: "fal-ai/bytedance/seedream/v4.5/text-to-image", edit: "fal-ai/bytedance/seedream/v4.5/edit", tier: Tier::AutoSize, either: SIZE_OR_TIER, ..MODEL },
    // ─── Ideogram ─────────────────────────────────────────────────────────────
    // "Only unmasked regular edits accept named presets or custom sizes."
    Model {
        id: "ideogram-4.6",
        text: "ideogram/v4.6",
        edit: "ideogram/v4.6/edit",
        images: Images::Source(Some("reference_image_urls")),
        unsized_edit: UnsizedEdit::Within(IDEOGRAM_2K),
        text_only: &["enable_prompt_expansion"],
        edit_only: &["edit_precision"],
        mask_keeps_size: true,
        ..MODEL
    },
    Model {
        id: "ideogram-4.5",
        text: "ideogram/v4.5",
        edit: "ideogram/v4.5/edit",
        images: Images::Source(Some("reference_image_urls")),
        text_only: &["enable_prompt_expansion"],
        edit_only: &["edit_precision"],
        mask_keeps_size: true,
        ..MODEL
    },
    // "The first image is the primary source; the others are additional references."
    Model { id: "ideogram-vector", text: "ideogram/vector/text-to-vector", edit: "ideogram/vector/text-to-vector", ..MODEL },
    // ─── Meta Muse Image ──────────────────────────────────────────────────────
    // `image_size` "Takes precedence over `aspect_ratio`."
    Model { id: "muse-image-2", text: "meta/muse-image-2", edit: "meta/muse-image-2/edit", either: Some(("size", "aspect_ratio")), ..MODEL },
    // ─── xAI Grok Imagine ─────────────────────────────────────────────────────
    Model { id: "grok-imagine-image-2.0", text: "xai/grok-imagine-image/v2.0/text-to-image", edit: "xai/grok-imagine-image/v2.0/edit", tier: Tier::LowerCase, ..MODEL },
    Model { id: "grok-imagine-image-quality", text: "xai/grok-imagine-image/quality/text-to-image", edit: "xai/grok-imagine-image/quality/edit", tier: Tier::LowerCase, ..MODEL },
    // ─── Alibaba Qwen-Image and Wan ───────────────────────────────────────────
    Model { id: "qwen-image-3", text: "alibaba/qwen-image-3/text-to-image", edit: "alibaba/qwen-image-3/edit", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model { id: "wan-2.7-image", text: "fal-ai/wan/v2.7/text-to-image", edit: "fal-ai/wan/v2.7/edit", edit_only: &["enable_prompt_expansion"], ..MODEL },
    Model { id: "wan-2.7-image-pro", text: "fal-ai/wan/v2.7/pro/text-to-image", edit: "fal-ai/wan/v2.7/pro/edit", edit_only: &["enable_prompt_expansion"], ..MODEL },
    // ─── Kling ────────────────────────────────────────────────────────────────
    Model { id: "kling-image-v4", text: "kling/v4/text-to-image", edit: "kling/v4/image-to-image", ..MODEL },
    Model { id: "kling-image-v3", text: "fal-ai/kling-image/v3/text-to-image", edit: "fal-ai/kling-image/v3/image-to-image", images: Images::Source(None), text_only: &["negative_prompt"], ..MODEL },
    Model { id: "kling-image-o3", text: "fal-ai/kling-image/o3/text-to-image", edit: "fal-ai/kling-image/o3/image-to-image", ..MODEL },
    Model { id: "kling-image-v4-long", text: "kling/v4/long-image", edit: "kling/v4/long-image", images: Images::Page, ..MODEL },
    // ─── Microsoft MAI-Image ──────────────────────────────────────────────────
    Model { id: "mai-image-2.7", text: "microsoft/mai-image-2.7/text-to-image", edit: "microsoft/mai-image-2.7/edit", unsized_edit: ONE_MEGAPIXEL_OF_768, ..MODEL },
    Model { id: "mai-image-2.7-flash", text: "microsoft/mai-image-2.7/flash/text-to-image", edit: "microsoft/mai-image-2.7/flash/edit", unsized_edit: ONE_MEGAPIXEL_OF_768, ..MODEL },
    // ─── MiniMax H3 Image ─────────────────────────────────────────────────────
    Model { id: "minimax-h3-image", text: "minimax/h3-image/text-to-image", edit: "minimax/h3-image/edit", text_only: &["enable_prompt_expansion"], ..MODEL },
    Model { id: "minimax-h3-image-highspeed", text: "minimax/h3-image/highspeed/text-to-image", edit: "minimax/h3-image/highspeed/edit", text_only: &["enable_prompt_expansion"], ..MODEL },
    // ─── Krea ─────────────────────────────────────────────────────────────────
    Model { id: "krea-3", text: "krea/v3/text-to-image", edit: "krea/v3/edit", ..MODEL },
    Model { id: "krea-2-large", text: "krea/v2/large/text-to-image", edit: "krea/v2/large/text-to-image", images: Images::Styles("image_style_references"), ..MODEL },
    Model { id: "krea-2-medium", text: "krea/v2/medium/text-to-image", edit: "krea/v2/medium/text-to-image", images: Images::Styles("image_style_references"), ..MODEL },
    Model { id: "krea-2-medium-turbo", text: "krea/v2/medium/turbo/text-to-image", edit: "krea/v2/medium/turbo/text-to-image", images: Images::Styles("image_style_references"), ..MODEL },
    Model { id: "krea-2-turbo", text: "fal-ai/krea-2/turbo", edit: "fal-ai/krea-2/turbo/style", images: Images::List("reference_image_urls"), edit_only: &["style_scale"], ..MODEL },
    // ─── Luma Uni-1 ───────────────────────────────────────────────────────────
    Model { id: "luma-uni-1", text: "luma/agent/uni-1/v1/text-to-image", edit: "luma/agent/uni-1/v1/edit", images: Images::Source(Some("reference_image_urls")), text_references: Some("reference_image_urls"), text_only: &["aspect_ratio"], ..MODEL },
    Model { id: "luma-uni-1-max", text: "luma/agent/uni-1/v1/max", edit: "luma/agent/uni-1/v1/max/edit", images: Images::Source(Some("reference_image_urls")), text_references: Some("reference_image_urls"), text_only: &["aspect_ratio"], ..MODEL },
    // ─── Tencent, Vidu and the open models ────────────────────────────────────
    // "If auto, image size will be determined by the model", and it is billed by the megapixel.
    Model { id: "hunyuan-image-3", text: "fal-ai/hunyuan-image/v3/instruct/text-to-image", edit: "fal-ai/hunyuan-image/v3/instruct/edit", unsized_text: Some((1024, 1024)), unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model { id: "vidu-q2-image", text: "fal-ai/vidu/q2/text-to-image", edit: "fal-ai/vidu/q2/reference-to-image", images: Images::List("reference_image_urls"), ..MODEL },
    Model { id: "qwen-image-2512", text: "fal-ai/qwen-image-2512", ..MODEL },
    // "If None, uses the input image dimensions", billed by the megapixel.
    Model { id: "qwen-image-edit-2511", edit: "fal-ai/qwen-image-edit-2511", unsized_edit: ONE_MEGAPIXEL, ..MODEL },
    Model {
        id: "z-image-turbo",
        text: "fal-ai/z-image/turbo",
        edit: "fal-ai/z-image/turbo/image-to-image",
        inpaint: Some("fal-ai/z-image/turbo/inpaint"),
        images: Images::Source(None),
        mask: "mask_image_url",
        unsized_edit: ONE_MEGAPIXEL,
        edit_only: &["strength"],
        ..MODEL
    },
    Model { id: "z-image-base", text: "fal-ai/z-image/base", ..MODEL },
    Model { id: "hidream-o1-image", text: "fal-ai/hidream-o1-image", edit: "fal-ai/hidream-o1-image/edit", images: Images::List("reference_image_urls"), ..MODEL },
    Model { id: "hidream-o1-image-dev", text: "fal-ai/hidream-o1-image/dev", edit: "fal-ai/hidream-o1-image/dev/edit", images: Images::List("reference_image_urls"), ..MODEL },
    Model { id: "ernie-image", text: "fal-ai/ernie-image", ..MODEL },
    Model { id: "ernie-image-turbo", text: "fal-ai/ernie-image/turbo", ..MODEL },
    // ─── Operations on one image ──────────────────────────────────────────────
    Model { id: "nano-banana-3-upscale", edit: "google/nano-banana-3/upsample", ..MODEL },
    Model { id: "topaz-upscale-precision", edit: "topaz/upscale/image/precision", images: Images::Source(None), tier: Tier::Factor, ..MODEL },
    Model { id: "topaz-upscale-creative", edit: "topaz/upscale/image/creative", images: Images::Source(None), tier: Tier::Factor, ..MODEL },
    Model { id: "topaz-upscale-generative", edit: "topaz/upscale/image/generative", images: Images::Source(None), tier: Tier::Factor, ..MODEL },
    // "always produces a fixed 4× enlargement in width and height", at "$0.08 per started 24
    // megapixels of output": an image of up to 1.5 megapixels.
    Model { id: "topaz-upscale-transparent", edit: "topaz/upscale/image/transparent", images: Images::Source(None), most_pixels: Some(1_500_000), ..MODEL },
    // "White pixels are removed and black pixels are preserved."
    Model { id: "ideogram-object-removal", edit: "fal-ai/ideogram/object-removal", images: Images::Source(None), needs_mask: true, ..MODEL },
    Model { id: "ideogram-replace-background", edit: "fal-ai/ideogram/v3/replace-background", images: Images::Source(Some("image_urls")), ..MODEL },
    Model { id: "ideogram-vectorize", edit: "ideogram/vector/image-to-vector", images: Images::Source(None), ..MODEL },
    Model { id: "pixelcut-expand", edit: "pixelcut/expand", images: Images::Source(None), ..MODEL },
    Model { id: "google-virtual-try-on", edit: "google/virtual-try-on", images: Images::Pair("person_image_url", "product_image_url"), ..MODEL },
];

/// Kling 4.0's prompt beside many images: "With 8 or more images and elements
/// combined, the limit drops to 10,000 English (4,200 non-English) characters".
/// 4,200 holds in any language.
const KLING_MANY_IMAGES: usize = 8;
const KLING_MANY_IMAGES_PROMPT: usize = 4200;

/// The resold model behind a catalog id, with or without its `fal/`.
pub(super) fn find(id: &str) -> Option<&'static Model> {
    let id = id.strip_prefix("fal/").unwrap_or(id);
    MODELS.iter().find(|m| m.id == id)
}

/// Whether a request sets a field, by litegen's name for it or, for a vendor's
/// own field, its key in `extra`.
fn sets(base: &BaseGenerationRequest, extras: &ImageExtras, field: &str) -> bool {
    match field {
        "size" => extras.size.is_some(),
        "resolution" => extras.resolution.is_some(),
        "aspect_ratio" => extras.aspect_ratio.is_some(),
        "negative_prompt" => base.negative_prompt.is_some(),
        "strength" => extras.strength.is_some(),
        other => extras.extra.as_ref().and_then(|e| e.get(other)).is_some_and(|v| !v.is_null()),
    }
}

impl Model {
    /// The model's own endpoint: its text one, or its edit one when it only edits.
    pub(super) fn own_endpoint(&self) -> &'static str {
        if self.text.is_empty() { self.edit } else { self.text }
    }

    /// Whether a request with images in these roles is an edit.
    fn edits(&self, roles: &[&str]) -> bool {
        if self.text_references.is_some() { roles.contains(&"init") } else { !roles.is_empty() }
    }

    /// The endpoint a request goes to, by its images' roles.
    pub(super) fn endpoint(&self, roles: &[&str]) -> &'static str {
        match self.inpaint {
            _ if !self.edits(roles) => self.own_endpoint(),
            Some(inpaint) if roles.contains(&"mask") => inpaint,
            _ => self.edit,
        }
    }

    /// What this model can't take, from the request alone (the quote asks the
    /// same, and `body` refuses only what the image's bytes show).
    pub(super) fn refusal(&self, base: &BaseGenerationRequest, extras: &ImageExtras, roles: &[&str]) -> Option<String> {
        let editing = self.edits(roles);
        let masked = roles.contains(&"mask");
        let set = |field: &str| sets(base, extras, field);
        if editing && matches!(self.images, Images::Source(Some(_))) && !roles.contains(&"init") {
            return Some("references go beside the image they change: send the image to edit with role init".into());
        }
        if self.needs_mask && !masked {
            return Some("send a mask, or a region to edit".into());
        }
        if self.id == "pixelcut-expand" && !extras.expand.is_some_and(|e| e.left + e.top + e.right + e.bottom > 0) {
            return Some("say how many pixels to add to at least one side (`expand`)".into());
        }
        if let Some(field) = self.text_only.iter().find(|f| editing && set(f)) {
            return Some(format!("an edit takes no {field}"));
        }
        if let Some(field) = self.edit_only.iter().find(|f| !editing && set(f)) {
            return Some(format!("{field} is for an edit: send the image to change"));
        }
        if let Some((a, b)) = self.either.filter(|(a, b)| set(a) && set(b)) {
            return Some(format!("send a {a} or a{} {b}, not both", if b.starts_with('a') { "n" } else { "" }));
        }
        if self.mask_keeps_size && masked && ["size", "resolution", "aspect_ratio"].into_iter().any(set) {
            return Some("with a mask the output keeps the image's own size: send no size, resolution or aspect_ratio".into());
        }
        // "Only unmasked regular edits accept … custom sizes", and `background` is "Regular edits
        // only" (Ideogram's edits).
        let precise = extras.extra.as_ref().is_some_and(|e| e["edit_precision"] == "high");
        if precise && (set("size") || extras.background.is_some()) {
            return Some("edit_precision high keeps the image's size and background: send no size or background".into());
        }
        let very_low = extras.quality.as_deref() == Some("very_low");
        match self.id {
            // "`transparent` requires `output_format='png'`", the default.
            "nano-banana-3" if extras.background.as_deref() == Some("transparent") && extras.output_format.as_deref().is_some_and(|f| f != "png") => {
                Some("a transparent background needs output_format png".into())
            }
            // "very_low renders at most 2K, so it rejects an explicit image_size larger than
            // 2048x2048 in area."
            "ideogram-4.6" if very_low && super::FalProvider::parse_size(extras.size.as_deref().unwrap_or_default()).is_some_and(|(w, h)| w * h > 2048 * 2048) => {
                Some("quality very_low makes at most 2048x2048 pixels".into())
            }
            "kling-image-v4" if roles.len() >= KLING_MANY_IMAGES && base.prompt.chars().count() > KLING_MANY_IMAGES_PROMPT => {
                Some(format!("takes a prompt of at most {KLING_MANY_IMAGES_PROMPT} characters with {KLING_MANY_IMAGES} or more images"))
            }
            // "Page length for 'ecommerce' … Ignored for 'webpage'."
            "kling-image-v4-long" if set("length") && !roles.contains(&"init") => {
                Some("length is an ecommerce page's: send 1 to 3 product images with role init".into())
            }
            // Text-to-image's `reasoning_level` is "medium, high".
            "krea-3" if !editing && extras.extra.as_ref().is_some_and(|e| e["reasoning_level"] == "ultra") => {
                Some("reasoning_level ultra is for an edit: send the image to change".into())
            }
            // 4.5's text-to-image quality is "low, medium, high".
            "ideogram-4.5" if very_low && !editing => Some("quality very_low is for an edit: send the image to change".into()),
            _ => None,
        }
    }

    /// The body `endpoint` takes: the request's own fields under fal's names,
    /// and the row's vendor-only ones, which can't replace them.
    pub(super) fn body(&self, model: &ModelSchema, base: &BaseGenerationRequest, extras: &ImageExtras, refs: &[MaterializedRef]) -> Result<Value, ProviderError> {
        let refuse = |why: String| ProviderError::InvalidRequest(format!("{}: {why}", model.id));
        let mut body: Map<String, Value> =
            crate::providers::extra_fields(extras.extra.as_ref(), |k| super::OWNED_FIELDS.contains(&k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut set = |field: &str, value: Option<Value>| {
            if let Some(value) = value {
                body.insert(field.to_string(), value);
            }
        };
        let text = |v: &Option<String>| v.as_deref().map(|s| json!(s));
        set("prompt", (model.prompt.max_length != Some(0)).then(|| json!(base.prompt)));
        set("negative_prompt", text(&base.negative_prompt));
        set("seed", base.seed.map(|s| json!(s)));
        set("aspect_ratio", text(&extras.aspect_ratio));
        match self.id {
            // Ideogram 3.0's speeds: "TURBO", "BALANCED", "QUALITY".
            "ideogram-replace-background" => set("rendering_speed", extras.quality.as_deref().map(|q| json!(q.to_uppercase()))),
            _ => set("quality", text(&extras.quality)),
        }
        set("style", text(&extras.style));
        set("background", text(&extras.background));
        set("output_format", text(&extras.output_format));
        set("num_inference_steps", extras.steps.map(|s| json!(s)));
        set("guidance_scale", extras.guidance_scale.map(|g| json!(g)));
        set("strength", extras.strength.map(|s| json!(s)));
        match self.tier {
            Tier::Resolution => set("resolution", text(&extras.resolution)),
            Tier::LowerCase => set("resolution", extras.resolution.as_deref().map(|t| json!(t.to_lowercase()))),
            Tier::AutoSize => set("image_size", extras.resolution.as_deref().map(|t| json!(format!("auto_{t}")))),
            // Below: it takes the image's size.
            Tier::Factor => {}
        }
        if let Some(e) = extras.expand {
            for (side, pixels) in [("left", e.left), ("top", e.top), ("right", e.right), ("bottom", e.bottom)] {
                set(side, Some(json!(pixels)));
            }
        }
        let size = |(w, h): (u32, u32)| json!({ "width": w, "height": h });
        set("image_size", extras.size.as_deref().and_then(super::FalProvider::parse_size).map(|(w, h)| json!({ "width": w, "height": h })));
        let roles: Vec<&str> = refs.iter().map(|r| r.role.as_str()).collect();
        let editing = self.edits(&roles);
        if !editing && extras.size.is_none() {
            set("image_size", self.unsized_text.map(size));
        }

        let source = refs.iter().find(|r| r.role == "init");
        let mask = refs.iter().find(|r| r.role == "mask");
        set(self.mask, mask.and_then(url_of).map(|u| json!(u)));
        let others = |skip: &str| refs.iter().filter(|r| r.role != "mask" && r.role != skip).filter_map(url_of).collect::<Vec<String>>();
        let some = |urls: Vec<String>| Some(urls).filter(|urls| !urls.is_empty());
        match (&self.images, self.text_references) {
            (_, Some(field)) if !editing => set(field, some(others("")).map(|urls| json!(urls))),
            (Images::List(field), _) => set(field, some(others("")).map(|urls| json!(urls))),
            (Images::Source(field), _) => {
                set("image_url", source.and_then(url_of).map(|u| json!(u)));
                if let Some(field) = field {
                    set(field, some(others("init")).map(|urls| json!(urls)));
                }
            }
            (Images::Page, _) => {
                set("skill", Some(json!(if source.is_some() { "ecommerce" } else { "webpage" })));
                let of = |role: &str| refs.iter().filter(|r| r.role == role).filter_map(url_of).collect::<Vec<String>>();
                set("image_urls", some(of("init")).map(|urls| json!(urls)));
                set("style_image_url", of("style").pop().map(|u| json!(u)));
                set("subject_image_url", of("subject").pop().map(|u| json!(u)));
            }
            (Images::Pair(person, product), _) => {
                set(person, source.and_then(url_of).map(|u| json!(u)));
                set(product, others("init").pop().map(|u| json!(u)));
            }
            (Images::Styles(field), _) => {
                set(field, some(others("")).map(|urls| urls.iter().map(|u| json!({ "image_url": u })).collect()));
            }
        }

        // What only the image's bytes show: its size, for an operation billed by what it makes, and
        // its shape, for an edit that names no size.
        let shown = || {
            let image = source.or_else(|| refs.iter().find(|r| r.role != "mask"));
            image.and_then(shown_size).ok_or_else(|| refuse("the image's size could not be read: send it as png, jpeg, webp or gif, or name a size".into()))
        };
        let area = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
        if let Some(most) = self.most_pixels {
            let (w, h) = shown()?;
            if area((w, h)) > most {
                return Err(refuse(format!("takes an image of at most {most} pixels, which it enlarges to 24 megapixels; this one is {w}x{h}")));
            }
        }
        if let Tier::Factor = self.tier {
            let tier = extras.resolution.as_deref().or(model.string_default("resolution")).unwrap_or("2K");
            let target = TOPAZ_TIERS.iter().find(|(name, _)| *name == tier).map_or(TOPAZ_TIERS[0].1, |(_, pixels)| *pixels);
            let (w, h) = shown()?;
            let factor = (target / area((w, h)).max(1) as f64).sqrt();
            if factor < 1.0 {
                let ask = if tier == "2K" { ": ask for 4K" } else { "" };
                return Err(refuse(format!("the image is already {tier}{ask}; it is {w}x{h}")));
            }
            // Down to the thousandth, so the output stays under what it is billed as.
            body.insert("upscale_factor".into(), json!((factor * 1000.0).floor().min(TOPAZ_FACTOR * 1000.0) / 1000.0));
        }
        if !editing || extras.size.is_some() {
            return Ok(Value::Object(body));
        }
        match &self.unsized_edit {
            UnsizedEdit::Vendor => {}
            UnsizedEdit::Shape(shape) => {
                body.insert("image_size".into(), size(shape.of(shown()?)));
            }
            UnsizedEdit::Within(shape) => {
                let (w, h) = shown()?;
                if area((w, h)) > u64::from(shape.pixels) {
                    if mask.is_some() || body.get("edit_precision").is_some_and(|p| p == "high") {
                        return Err(refuse(format!(
                            "a masked or high-precision edit keeps its image's size, and is made of at most {} pixels; this image is {w}x{h}",
                            shape.pixels
                        )));
                    }
                    body.insert("image_size".into(), size(shape.of((w, h))));
                }
            }
        }
        Ok(Value::Object(body))
    }
}

/// An image as fal fetches it: its URL, or its bytes as a `data:` URI ("Models
/// also accept base64-encoded data URIs").
/// @see <https://fal.ai/docs/documentation/model-apis/fal-cdn> (2026-12-23)
fn url_of(image: &MaterializedRef) -> Option<String> {
    use base64::Engine;
    match &image.form {
        MaterializedRefForm::Url(url) => Some(url.clone()),
        MaterializedRefForm::Base64(b64) => {
            // Its first bytes name its type.
            let head = b64.get(..24).and_then(|h| base64::engine::general_purpose::STANDARD.decode(h).ok());
            let mime = head.as_deref().and_then(sniff_image_mime).unwrap_or("image/png");
            Some(format!("data:{mime};base64,{b64}"))
        }
        MaterializedRefForm::MultipartField { .. } => None,
    }
}

/// The size an inline image is shown at.
fn shown_size(image: &MaterializedRef) -> Option<(u32, u32)> {
    use base64::Engine;
    let MaterializedRefForm::Base64(b64) = &image.form else { return None };
    crate::util::content::shown_size(&base64::engine::general_purpose::STANDARD.decode(b64).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever its source, an edit's size fits what the endpoint takes and
    /// what the row charges for it: no more pixels, whole steps, and never a
    /// longer shape than allowed, which is the source's own where it can be.
    #[test]
    fn an_edits_shape_is_the_sources_within_what_the_endpoint_takes() {
        let (UnsizedEdit::Shape(plain), UnsizedEdit::Shape(mai)) = (ONE_MEGAPIXEL, ONE_MEGAPIXEL_OF_768) else { unreachable!() };
        for (shape, sides) in [(&plain, 480..=1773), (&mai, 768..=1365), (&IDEOGRAM_2K, 256..=4096)] {
            for w in (1..6000).step_by(173) {
                for h in (1..6000).step_by(211) {
                    let (a, b) = shape.of((w, h));
                    assert!(a * b <= shape.pixels && a * b * 10 >= shape.pixels * 9, "{w}x{h}: {a}x{b}");
                    assert!(a.is_multiple_of(shape.step) && b.is_multiple_of(shape.step), "{w}x{h}: {a}x{b}");
                    assert!(sides.contains(&a) && sides.contains(&b), "{w}x{h}: {a}x{b}");
                    let (want, got) = (f64::from(w) / f64::from(h), f64::from(a) / f64::from(b));
                    let want = want.clamp(1.0 / shape.aspect, shape.aspect);
                    assert!(got.max(1.0 / got) <= shape.aspect + 1e-9, "{w}x{h}: {a}x{b}");
                    assert!((got / want).ln().abs() < 0.07, "{w}x{h}: {a}x{b} is another shape");
                }
            }
        }
        assert_eq!(IDEOGRAM_2K.of((3000, 3000)), (2048, 2048));
    }

    /// A phone's portrait is stored on its side with a note to turn it: its
    /// shape is the one people see. An image's type is read from its bytes.
    #[test]
    fn an_image_is_measured_as_it_is_shown() {
        use base64::Engine;
        let mut jpeg = Vec::new();
        image::GrayImage::new(40, 30).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        // An Exif segment with one tag, Orientation (0x0112) = 6: turn it a quarter clockwise.
        let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut turned = jpeg[..2].to_vec();
        turned.extend([0xFF, 0xE1]);
        turned.extend((exif.len() as u16 + 2).to_be_bytes());
        turned.extend(exif);
        turned.extend(&jpeg[2..]);
        let of = |bytes: &[u8]| MaterializedRef { role: "init".into(), form: MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(bytes)), time_s: None };
        assert_eq!((shown_size(&of(&jpeg)), shown_size(&of(&turned))), (Some((40, 30)), Some((30, 40))));
        assert!(url_of(&of(&jpeg)).unwrap().starts_with("data:image/jpeg;base64,/9j/"));
        assert_eq!(shown_size(&of(b"not an image")), None);
    }
}
