// litegen-core/src/api/middleware/validator.rs
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

use crate::capabilities::*;
use crate::types::*;

// Catalog logic, now in capabilities (engine boundary, D5); kept at this path
// for its callers.
pub use crate::capabilities::resolve_duration_seconds;

#[derive(Debug, Clone, PartialEq)]
pub struct ValidationError {
    pub code: String,
    pub message: String,
    pub param: Option<String>,
}

impl ValidationError {
    pub(super) fn new(code: &str, msg: impl Into<String>, param: Option<&str>) -> Self {
        Self { code: code.into(), message: msg.into(), param: param.map(str::to_string) }
    }
}

#[derive(Debug)]
pub struct ImageValidationOutput {
    pub request: ImageGenerationRequest,
    pub dropped: Vec<String>,
}

#[derive(Debug)]
pub struct VideoValidationOutput {
    pub request: VideoGenerationRequest,
    pub dropped: Vec<String>,
}

/// Segmentation models answer at `/v1/images/segmentations` and nowhere
/// else; every other image model at `/v1/images/generations` (PixelGenie
/// L7). `served` is `Segment` for the segmentation endpoint and `Generate`
/// for the generations one.
pub fn require_task(schema: &ModelSchema, served: ModelTask) -> Result<(), ValidationError> {
    let segments = schema.task == ModelTask::Segment;
    if segments == (served == ModelTask::Segment) {
        return Ok(());
    }
    let (what, endpoint) = if segments {
        ("a segmentation model", "/v1/images/segmentations")
    } else {
        ("not a segmentation model", "/v1/images/generations")
    };
    Err(ValidationError::new(
        "model_task_mismatch",
        format!("model '{}' is {what}; use {endpoint}", schema.id),
        Some("model"),
    ))
}

/// A segmentation request's prompts against the model (PixelGenie L7): its
/// prompt types and count, one text prompt alone, labels 0 or 1, boxes with
/// an area, and something to select.
pub fn validate_segmentation(schema: &ModelSchema, req: &ImageSegmentationRequest) -> Result<(), ValidationError> {
    let bad = |code: &str, msg: String| Err(ValidationError::new(code, msg, Some("prompts")));
    let Some(ParamSpec::SegmentationPrompts(spec)) = schema.params.get("prompts") else {
        return bad("capability_unsupported", format!("model '{}' takes no segmentation prompts", schema.id));
    };
    check_metadata(&req.metadata)?;
    if req.prompts.is_empty() {
        return bad("param_required", "prompts is empty: send a point, box or text prompt".into());
    }
    if let Some(p) = req.prompts.iter().find(|p| !spec.types.contains(&p.kind())) {
        let takes: Vec<&str> = spec.types.iter().map(|t| t.as_str()).collect();
        return bad(
            "capability_unsupported",
            format!("model '{}' takes {} prompts, not {}", schema.id, takes.join(", "), p.kind().as_str()),
        );
    }
    if req.prompts.len() > spec.max_items {
        return bad("param_out_of_range", format!("{} prompts; model '{}' takes at most {}", req.prompts.len(), schema.id, spec.max_items));
    }
    let texts = req.prompts.iter().filter(|p| matches!(p, SegmentationPrompt::Text { .. })).count();
    if texts > 1 {
        return bad("param_out_of_range", format!("{texts} text prompts; send one per request"));
    }
    if texts == 1 && req.prompts.len() > 1 {
        return bad(
            "param_conflict",
            "a text prompt selects every instance of what it names and cannot be mixed with point or box prompts".into(),
        );
    }
    for p in &req.prompts {
        match p {
            SegmentationPrompt::Point { label, .. } if *label > 1 => {
                return bad("param_out_of_range", format!("point label {label}: 1 selects the spot, 0 leaves it out"));
            }
            SegmentationPrompt::Box { w, h, .. } if *w == 0 || *h == 0 => {
                return bad("param_out_of_range", format!("a {w}×{h} box selects nothing"));
            }
            SegmentationPrompt::Text { text } if text.trim().is_empty() => {
                return bad("param_required", "a text prompt names nothing".into());
            }
            SegmentationPrompt::Text { text } if char_len(text) > MAX_SEGMENTATION_TEXT_CHARS => {
                return bad("param_too_long", format!("a text prompt names a thing in at most {MAX_SEGMENTATION_TEXT_CHARS} characters, not {}", char_len(text)));
            }
            _ => {}
        }
    }
    let selects = req.prompts.iter().any(|p| !matches!(p, SegmentationPrompt::Point { label: 0, .. }));
    if !selects {
        return bad("param_conflict", "every point is label 0, which only leaves spots out: add a label-1 point or a box".into());
    }
    Ok(())
}

/// Every point and box lies inside a `width` × `height` image.
pub fn check_segmentation_bounds(prompts: &[SegmentationPrompt], width: u32, height: u32) -> Result<(), ValidationError> {
    for p in prompts {
        let inside = match *p {
            SegmentationPrompt::Point { x, y, .. } => x < width && y < height,
            SegmentationPrompt::Box { x, y, w, h } => {
                u64::from(x) + u64::from(w) <= u64::from(width) && u64::from(y) + u64::from(h) <= u64::from(height)
            }
            SegmentationPrompt::Text { .. } => true,
        };
        if !inside {
            return Err(ValidationError::new(
                "prompt_out_of_bounds",
                match *p {
                    SegmentationPrompt::Point { x, y, .. } => format!("a point at {x},{y} is not inside the {width}x{height} image"),
                    SegmentationPrompt::Box { x, y, w, h } => format!("a box of {w}x{h} at {x},{y} is not inside the {width}x{height} image"),
                    SegmentationPrompt::Text { .. } => String::new(),
                },
                Some("prompts"),
            ));
        }
    }
    Ok(())
}

#[tracing::instrument(skip(schema, req), fields(model = %schema.id))]
pub fn validate_image(
    schema: &ModelSchema,
    mut req: ImageGenerationRequest,
) -> Result<ImageValidationOutput, ValidationError> {
    let mut dropped = Vec::new();
    let strict = req.base.strict;

    leave_out_auto(
        schema,
        [
            ("size", &mut req.size),
            ("aspect_ratio", &mut req.aspect_ratio),
            ("resolution", &mut req.resolution),
            ("quality", &mut req.quality),
            ("style", &mut req.style),
            ("background", &mut req.background),
            ("output_format", &mut req.output_format),
        ],
    );
    inline_references(&mut req.base.reference_images)?;
    check_prompt(schema, &mut req.base.prompt, strict, &mut dropped)?;
    check_metadata(&req.base.metadata)?;
    check_n(&req.base, "image")?;
    if !["url", "b64_json"].contains(&req.response_format.as_str()) {
        let message = format!("response_format '{}' is neither 'url' nor 'b64_json'", req.response_format);
        return Err(ValidationError::new("param_enum_mismatch", message, Some("response_format")));
    }
    check_image_edit(schema, &mut req, strict, &mut dropped)?;
    check_views(schema, &mut req, strict, &mut dropped)?;
    check_expand(schema, &mut req, strict, &mut dropped)?;
    check_layout(schema, &mut req, strict, &mut dropped)?;
    check_mask_prompt(schema, &mut req, strict, &mut dropped)?;
    check_preserve(&req)?;
    check_pixel_art(schema, &mut req, strict, &mut dropped)?;

    macro_rules! check_param {
        ($field:expr, $key:literal, $variant:pat, $value:ident => $body:block) => {
            if let Some($value) = $field.as_ref() {
                match schema.params.get($key) {
                    Some($variant) => $body,
                    Some(_) => return Err(refusals::not_taken(schema, $key)),
                    None if strict => return Err(refusals::not_taken(schema, $key)),
                    None => {
                        dropped.push($key.to_string());
                        $field = None;
                    }
                }
            }
        };
    }

    check_param!(req.base.seed, "seed", ParamSpec::Seed(s), v => {
        check_seed(schema, *v, s)?;
    });

    check_param!(req.base.negative_prompt, "negative_prompt", ParamSpec::String(s), v => {
        check_negative_prompt(schema, v, s)?;
    });

    check_param!(req.steps, "steps", ParamSpec::Int(s), v => {
        check_int(schema, i64::from(*v), s, "steps")?;
    });

    check_param!(req.guidance_scale, "guidance_scale", ParamSpec::Float(s), v => {
        check_float(schema, *v, s, "guidance_scale")?;
    });

    check_param!(req.strength, "strength", ParamSpec::Float(s), v => {
        check_float(schema, *v, s, "strength")?;
    });

    check_param!(req.quality, "quality", ParamSpec::String(s), v => {
        check_string(schema, v, s, "quality")?;
    });

    // The output tier, on one scale for every vendor (2026-11-03).
    check_param!(req.resolution, "resolution", ParamSpec::String(s), v => {
        check_string(schema, v, s, "resolution")?;
    });

    check_param!(req.style, "style", ParamSpec::String(s), v => {
        check_string(schema, v, s, "style")?;
    });

    // PixelGenie L9: the container and background a caller asks for.
    check_param!(req.output_format, "output_format", ParamSpec::String(s), v => {
        check_string(schema, v, s, "output_format")?;
    });
    check_param!(req.background, "background", ParamSpec::String(s), v => {
        check_string(schema, v, s, "background")?;
    });
    if req.background.as_deref() == Some("transparent") {
        let format = req.output_format.clone().or_else(|| match schema.params.get("output_format") {
            Some(ParamSpec::String(s)) => s.default.clone(),
            _ => None,
        });
        if format.as_deref() == Some("jpeg") {
            return Err(ValidationError::new(
                "param_conflict",
                "a transparent background needs output_format png or webp; JPEG has no alpha channel",
                Some("background"),
            ));
        }
    }

    check_param!(req.aspect_ratio, "aspect_ratio", ParamSpec::AspectRatio(s), v => {
        check_ratio(schema, v, s)?;
    });

    check_param!(req.size, "size", ParamSpec::Size(spec), v => {
        // On in one spelling, whatever the caller's: a price rule compares
        // the text, and an adapter may take only a lowercase `x`.
        let (w, h) = check_size(schema, v, spec, "size")?;
        req.size = Some(format!("{w}x{h}"));
    });

    check_refs(schema, &mut req.base.reference_images, strict, &mut dropped)?;
    check_image_request(schema, &req)?;
    check_extra(schema, &mut req.base.extra, strict, &mut dropped)?;

    Ok(ImageValidationOutput { request: req, dropped })
}

#[tracing::instrument(skip(schema, req), fields(model = %schema.id))]
pub fn validate_video(
    schema: &ModelSchema,
    mut req: VideoGenerationRequest,
) -> Result<VideoValidationOutput, ValidationError> {
    let mut dropped = Vec::new();
    let strict = req.base.strict;

    leave_out_auto(schema, [("aspect_ratio", &mut req.aspect_ratio), ("resolution", &mut req.resolution), ("camera", &mut req.camera)]);
    inline_references(&mut req.base.reference_images)?;
    inline_source(req.source_video.as_mut(), "source_video.value")?;
    check_prompt(schema, &mut req.base.prompt, strict, &mut dropped)?;
    check_metadata(&req.base.metadata)?;
    check_n(&req.base, "video")?;

    // seed, negative_prompt — same as image
    if let Some(v) = req.base.seed {
        match schema.params.get("seed") {
            Some(ParamSpec::Seed(s)) => {
                check_seed(schema, v, s)?;
            }
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "seed"));
                }
                dropped.push("seed".into());
                req.base.seed = None;
            }
        }
    }

    if let Some(v) = req.base.negative_prompt.as_deref() {
        match schema.params.get("negative_prompt") {
            Some(ParamSpec::String(s)) => check_negative_prompt(schema, v, s)?,
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "negative_prompt"));
                }
                dropped.push("negative_prompt".into());
                req.base.negative_prompt = None;
            }
        }
    }

    // duration_seconds is special — float typically; an Int spec is also
    // accepted. Every value sent is checked (E1): 0 and below once meant
    // "unset" and skipped these checks, so they were priced at 0 s while the
    // vendor made, and billed, its default clip.
    if let Some(requested) = req.duration_seconds {
        match schema.params.get("duration_seconds") {
            Some(ParamSpec::Float(s)) => {
                let v = requested;
                check_clip_length(requested, v)?;
                check_float(schema, v, s, "duration_seconds")?;
            }
            Some(ParamSpec::Int(s)) => {
                // The whole seconds the vendor makes are the length checked.
                check_clip_length(requested, requested.round())?;
                let v = requested.round() as i64;
                check_int(schema, v, s, "duration_seconds")?;
                // The vendor makes whole seconds: the price, and every
                // adapter, see the length it makes (C5).
                req.duration_seconds = Some(v as f64);
            }
            // A model whose listing has no duration takes none (E6): its clip
            // length is the vendor's, or its keyframes'. Refused when strict,
            // dropped and named otherwise, like every other param it lacks.
            Some(_) | None => {
                if strict {
                    let mut refused = refusals::not_taken(schema, "duration_seconds");
                    refused.message += ". Its clips are as long as the vendor makes them, or as their keyframes say";
                    return Err(refused);
                }
                dropped.push("duration_seconds".into());
                req.duration_seconds = None;
            }
        }
    }

    if let Some(v) = req.aspect_ratio.as_deref() {
        match schema.params.get("aspect_ratio") {
            Some(ParamSpec::AspectRatio(s)) => check_ratio(schema, v, s)?,
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "aspect_ratio"));
                }
                dropped.push("aspect_ratio".into());
                req.aspect_ratio = None;
            }
        }
    }

    if let Some(fps) = req.fps {
        match schema.params.get("fps") {
            Some(ParamSpec::Int(s)) => check_int(schema, i64::from(fps), s, "fps")?,
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "fps"));
                }
                dropped.push("fps".into());
                req.fps = None;
            }
        }
    }

    if let Some(v) = req.resolution.as_deref() {
        match schema.params.get("resolution") {
            Some(ParamSpec::String(s)) => {
                check_string(schema, v, s, "resolution")?;
            }
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "resolution"));
                }
                dropped.push("resolution".into());
                req.resolution = None;
            }
        }
    }

    check_video_controls(schema, &mut req, strict, &mut dropped)?;
    check_video_operation(schema, &mut req, strict, &mut dropped)?;
    check_refs(schema, &mut req.base.reference_images, strict, &mut dropped)?;
    check_frame_shape(schema, &mut req, strict, &mut dropped)?;
    check_video_request(schema, &req)?;
    check_keyframes(schema, &mut req)?;
    check_extra(schema, &mut req.base.extra, strict, &mut dropped)?;

    Ok(VideoValidationOutput { request: req, dropped })
}

/// A ratio the frame image overrides (E5): on a row whose `aspect_ratio`
/// declares `frames_set_shape`, the vendor takes no ratio with a
/// `first_frame`, `last_frame` or `init` image, so the ratio is refused when
/// strict and dropped and named otherwise, where the adapter used to leave it
/// out unreported. `without_references` lifts the rule when a `reference`
/// image rides along, and the strict refusal suggests one only where it may
/// go with the frame. Runs after `check_refs`, so a role-less image counts
/// under its `default_role`, and a reference never sent with a frame
/// (`not_with`) has already been refused.
fn check_frame_shape(
    schema: &ModelSchema,
    req: &mut VideoGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(ParamSpec::AspectRatio(spec)) = schema.params.get("aspect_ratio") else { return Ok(()) };
    let Some(shape) = spec.frames_set_shape else { return Ok(()) };
    if req.aspect_ratio.is_none() {
        return Ok(());
    }
    let has = |roles: &[&str]| req.base.reference_images.iter().any(|r| r.role.as_deref().is_some_and(|role| roles.contains(&role)));
    let framed = has(&["first_frame", "last_frame", "init"]);
    let lifted = shape == FramesSetShape::WithoutReferences && has(&["reference"]);
    if !framed || lifted {
        return Ok(());
    }
    if strict {
        // A reference may go with the frame when the row takes one and no
        // `not_with`, on either side, keeps it from a frame role sent here.
        let roles = schema.ref_inputs.as_ref().map(|r| &r.roles);
        let names = |a: &str, b: &str| roles.and_then(|r| r.get(a)).is_some_and(|s| s.not_with.iter().any(|n| n == b));
        let with_frame = shape == FramesSetShape::WithoutReferences
            && roles.is_some_and(|r| r.contains_key("reference"))
            && req
                .base
                .reference_images
                .iter()
                .filter_map(|r| r.role.as_deref())
                .filter(|role| matches!(*role, "first_frame" | "last_frame" | "init"))
                .all(|frame| !names("reference", frame) && !names(frame, "reference"));
        let unless = if with_frame { " unless a reference image goes with it" } else { "" };
        return Err(ValidationError::new(
            "param_unsupported",
            format!("'{}' takes the frame image's shape: aspect_ratio applies only without a first_frame, last_frame or init image{unless}", schema.id),
            Some("aspect_ratio"),
        ));
    }
    dropped.push("aspect_ratio".into());
    req.aspect_ratio = None;
    Ok(())
}

/// A clip lasts more than 0 s (E1), in either mode: a bad value, not a param
/// the model lacks. `length` is what the vendor would make of `requested`
/// (its whole seconds on an int spec), so 0.4 s on a whole-second model is
/// refused too. A model without a `min` is held to this as well.
fn check_clip_length(requested: f64, length: f64) -> Result<(), ValidationError> {
    if length.is_finite() && length > 0.0 {
        return Ok(());
    }
    let made = if length == requested { String::new() } else { format!(" (a clip of {length:?} s)") };
    Err(ValidationError::new(
        "param_out_of_range",
        format!("duration_seconds {requested:?}{made}: a clip lasts more than 0 s"),
        Some("duration_seconds"),
    ))
}

#[derive(Debug)]
pub struct Model3dValidationOutput {
    pub request: Model3dGenerationRequest,
    pub dropped: Vec<String>,
}

#[tracing::instrument(skip(schema, req), fields(model = %schema.id))]
pub fn validate_model3d(
    schema: &ModelSchema,
    mut req: Model3dGenerationRequest,
) -> Result<Model3dValidationOutput, ValidationError> {
    let mut dropped = Vec::new();
    let strict = req.base.strict;

    leave_out_auto(schema, [("symmetry", &mut req.symmetry)]);
    inline_references(&mut req.base.reference_images)?;
    inline_source(req.source_model.as_mut(), "source_model.value")?;
    check_prompt(schema, &mut req.base.prompt, strict, &mut dropped)?;
    check_metadata(&req.base.metadata)?;
    check_n(&req.base, "mesh")?;
    // An option litegen applies on delivery to any model's mesh.
    if let Some(v) = req.ktx2_textures.as_deref().filter(|v| crate::types::Model3dKtx2Textures::parse(v).is_none()) {
        return Err(ValidationError::new("param_invalid", format!("`ktx2_textures` is {v:?}; it takes png or keep"), Some("ktx2_textures")));
    }

    // seed / negative_prompt — identical treatment to image and video.
    if let Some(v) = req.base.seed {
        match schema.params.get("seed") {
            Some(ParamSpec::Seed(s)) => {
                check_seed(schema, v, s)?;
            }
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "seed"));
                }
                dropped.push("seed".into());
                req.base.seed = None;
            }
        }
    }

    if let Some(v) = req.base.negative_prompt.as_deref() {
        match schema.params.get("negative_prompt") {
            Some(ParamSpec::String(s)) => {
                check_string(schema, v, s, "negative_prompt")?;
            }
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "negative_prompt"));
                }
                dropped.push("negative_prompt".into());
                req.base.negative_prompt = None;
            }
        }
    }

    // ─── 3D params ──────────────────────────────────────────────────────────
    //
    // Each follows the same shape: a declared spec validates the VALUE (errors
    // in both modes); an absent or mismatched spec means UNSUPPORTED, which
    // errors in strict mode and drops in lax mode. That split is what lets a
    // client send a superset of params without a capability table of its own.

    macro_rules! string_param {
        ($field:expr, $key:literal) => {
            if let Some(v) = $field.as_deref() {
                match schema.params.get($key) {
                    Some(ParamSpec::String(s)) => check_string(schema, v, s, $key)?,
                    Some(_) | None => {
                        if strict {
                            return Err(refusals::not_taken(schema, $key));
                        }
                        dropped.push($key.into());
                        $field = None;
                    }
                }
            }
        };
    }

    macro_rules! bool_param {
        ($field:expr, $key:literal) => {
            if $field.is_some() && !matches!(schema.params.get($key), Some(ParamSpec::Bool(_))) {
                if strict {
                    return Err(refusals::not_taken(schema, $key));
                }
                dropped.push($key.into());
                $field = None;
            }
        };
    }

    // `output_formats` — the one param whose validated value becomes a promise.
    //
    // Whatever survives here is enforced again at every completion observer, so
    // an unsatisfiable request has to die now, before the vendor is billed.
    // The superseded scalar folds in first so the two spellings cannot disagree.
    if req.output_formats.is_none() {
        req.output_formats = req.output_format.take().map(|f| vec![f]);
    } else {
        // Both sent. The plural is canonical; say so rather than silently
        // discarding one of them.
        if req.output_format.take().is_some() {
            dropped.push("output_format".into());
        }
    }

    if let Some(requested) = req.output_formats.as_mut() {
        // Bounded before anything walks the list: the vocabulary is ten
        // containers, and the de-duplication below is quadratic, so an
        // unbounded array (the 25 MiB body allows millions of entries) would pin
        // a runtime worker for hours before the enum check ever ran.
        const MAX_LISTED: usize = 64;
        if requested.len() > MAX_LISTED {
            return Err(ValidationError::new(
                "param_too_many",
                format!(
                    "output_formats lists {} entries; at most {} are accepted",
                    requested.len(),
                    MAX_LISTED
                ),
                Some("output_formats"),
            ));
        }
        // Case-fold and de-duplicate before checking. `["glb", "GLB"]` is one
        // container asked for twice, not a request for two.
        let mut seen: Vec<String> = Vec::new();
        for f in requested.iter() {
            let f = f.trim().to_ascii_lowercase();
            if !f.is_empty() && !seen.contains(&f) {
                seen.push(f);
            }
        }
        *requested = seen;

        if requested.is_empty() {
            return Err(ValidationError::new(
                "param_out_of_range",
                "output_formats must name at least one format",
                Some("output_formats"),
            ));
        }

        match schema.output_formats_spec() {
            Some(spec) => {
                // Deliverable, not native: a container litegen can derive
                // locally from one the vendor does emit is just as real to the
                // caller. Without this, `output_formats` on a GLB-only model —
                // which is most of the aggregator-hosted catalogue — could only
                // ever be `["glb"]`.
                let deliverable =
                    crate::proxy::model3d_convert::deliverable_formats(&spec.enum_values);
                for f in requested.iter() {
                    if !deliverable.iter().any(|v| v.eq_ignore_ascii_case(f)) {
                        return Err(refusals::not_listed(schema, "output_formats", "output format", format!("'{}'", shown(f)), &deliverable));
                    }
                }
                // `max_items` bounds what the VENDOR must produce, not what the
                // caller may ask for: every derivable format comes out of one
                // readable source, so a whole set of them costs one vendor job.
                // That is what lets a one-format-per-job vendor serve four
                // containers while still refusing two that must both come from
                // it.
                if let Some(max) = spec.max_items {
                    let needed = crate::proxy::model3d_convert::vendor_jobs_needed(requested);
                    if needed > max {
                        return Err(ValidationError::new(
                            "param_too_many",
                            format!(
                                "'{}' emits at most {} format(s) per generation; this request \
                                 needs {} from the provider",
                                schema.id, max, needed
                            ),
                            Some("output_formats"),
                        ));
                    }
                }
            }
            None => {
                if strict {
                    return Err(refusals::not_taken(schema, "output_formats"));
                }
                dropped.push("output_formats".into());
                req.output_formats = None;
            }
        }
    }

    string_param!(req.symmetry, "symmetry");
    string_param!(req.topology, "topology");
    string_param!(req.skeleton, "skeleton");
    string_param!(req.joint_naming, "joint_naming");
    // 3D doc §3B: every scheme but `vendor` names humanoid bones.
    if req.joint_naming.as_deref().is_some_and(|n| n != "vendor") {
        let skeleton = req.skeleton.clone().or_else(|| match schema.params.get("skeleton") {
            Some(ParamSpec::String(s)) => s.default.clone(),
            _ => None,
        });
        if let Some(other) = skeleton.filter(|s| s != "humanoid") {
            return Err(ValidationError::new(
                "param_conflict",
                format!("joint_naming {:?} names humanoid bones; a {other} rig keeps its vendor's names", req.joint_naming.as_deref().unwrap_or_default()),
                Some("joint_naming"),
            ));
        }
    }
    if let Some(v) = req.height_m {
        match schema.params.get("height_m") {
            // A model's own range; with no ceiling of its own, litegen's
            // placement ceiling still applies (types `height_m`: "at most
            // 10,000 m, or within a model's own range").
            Some(ParamSpec::Float(s)) => {
                let max = s.max.unwrap_or(MAX_PLACEMENT_HEIGHT_M);
                if !v.is_finite() || v <= 0.0 || s.min.is_some_and(|m| v < m) || max < v {
                    let takes = s.min.map_or_else(|| format!("more than 0, and at most {max}"), |min| range(Some(min), Some(max)));
                    return Err(refusals::out_of_range(schema, "height_m", v, takes));
                }
                check_float(schema, v, s, "height_m")?;
            }
            // 3D doc §3D: placement — litegen scales any mesh it delivers.
            Some(_) | None => {
                if !v.is_finite() || v <= 0.0 || v > MAX_PLACEMENT_HEIGHT_M {
                    return Err(ValidationError::new(
                        "param_out_of_range",
                        format!("height_m {v}: litegen scales a mesh to a height above 0 and at most {MAX_PLACEMENT_HEIGHT_M} m"),
                        Some("height_m"),
                    ));
                }
            }
        }
    }
    if let Some(v) = req.fps {
        match schema.params.get("fps") {
            Some(ParamSpec::Int(s)) => check_int(schema, v as i64, s, "fps")?,
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "fps"));
                }
                dropped.push("fps".into());
                req.fps = None;
            }
        }
    }
    // An animate model makes the clips the request names; with none named
    // there is nothing for it to make (Meshy's adapter refuses at submit).
    // (An explicitly empty list is `check_animations`' out-of-range case.)
    if schema.task == crate::capabilities::ModelTask::Animate && req.animations.is_none() {
        return Err(ValidationError::new(
            "param_required",
            format!("'{}' animates a rig: name at least one clip in `animations`", schema.id),
            Some("animations"),
        ));
    }
    if req.animations.is_some() {
        match schema.params.get("animations") {
            Some(ParamSpec::AnimationList(spec)) => {
                let clips = req.animations.get_or_insert_with(Vec::new);
                name_unnamed_clips(clips, spec);
                check_animations(clips, spec, &schema.id)?
            }
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "animations"));
                }
                dropped.push("animations".into());
                req.animations = None;
            }
        }
    }
    bool_param!(req.texture, "texture");
    bool_param!(req.pbr, "pbr");
    bool_param!(req.rig, "rig");
    bool_param!(req.keep_uvs, "keep_uvs");
    // 3D doc §3F: a map size the model paints at, one of its listed values.
    if let Some(v) = req.texture_resolution {
        match schema.params.get("texture_resolution") {
            Some(ParamSpec::Int(s)) => {
                let v = i64::from(v);
                if !s.values.is_empty() && !s.values.contains(&v) {
                    return Err(refusals::not_listed(schema, "texture_resolution", "texture_resolution", v, &s.values));
                }
                check_int(schema, v, s, "texture_resolution")?;
            }
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "texture_resolution"));
                }
                dropped.push("texture_resolution".into());
                req.texture_resolution = None;
            }
        }
    }

    if let Some(polycount) = req.target_polycount {
        match schema.params.get("target_polycount") {
            Some(ParamSpec::Int(s)) => check_int(schema, i64::from(polycount), s, "target_polycount")?,
            Some(_) | None => {
                if strict {
                    return Err(refusals::not_taken(schema, "target_polycount"));
                }
                dropped.push("target_polycount".into());
                req.target_polycount = None;
            }
        }
    }

    // `source_model` (3D doc §3A): the mesh an operation works on. Its shape
    // is checked here; reading it, and refusing what the vendor would refuse,
    // needs storage and the network and happens before the billed submit.
    match (req.source_model.as_ref(), schema.params.get("source_model")) {
        (Some(src), Some(ParamSpec::SourceModel(_))) => {
            match (src.kind, src.format.as_deref()) {
                (SourceKind::Upload | SourceKind::Url | SourceKind::Base64, None) => {
                    return Err(ValidationError::new(
                        "source_format_required",
                        "an upload, url or base64 source_model must name its format",
                        Some("source_model"),
                    ));
                }
                (_, Some(f)) if Model3dFormat::parse(f).is_none() => {
                    return Err(ValidationError::new(
                        "source_format_unsupported",
                        format!(
                            "source_model format '{}' is no mesh container that litegen reads: it reads {}",
                            shown(f),
                            crate::util::words::listed(Model3dFormat::ALL.iter().map(|f| f.as_str()), "and")
                        ),
                        Some("source_model"),
                    ));
                }
                _ => {}
            }
            if src.value.trim().is_empty() {
                return Err(ValidationError::new("source_model_required", "source_model.value is empty", Some("source_model")));
            }
            match src.kind {
                SourceKind::Base64 => check_base64(&src.value, "source_model.value"),
                SourceKind::Url => check_url(&src.value, "source_model.value"),
                _ => check_file_name(&src.value, "source_model.value"),
            }?;
        }
        (Some(_), _) => {
            if strict {
                return Err(refusals::not_taken(schema, "source_model"));
            }
            dropped.push("source_model".into());
            req.source_model = None;
        }
        (None, Some(ParamSpec::SourceModel(_))) => {
            return Err(ValidationError::new(
                "source_model_required",
                format!("'{}' is a {} operation and needs source_model: the mesh to work on", schema.id, schema.task.as_str()),
                Some("source_model"),
            ));
        }
        (None, _) => {}
    }

    check_refs(schema, &mut req.base.reference_images, strict, &mut dropped)?;
    check_multiview_refs(schema, &req.base.reference_images)?;

    // 3D doc §3F: a texture model paints from a prompt, a style image, or both.
    if schema.task == ModelTask::Texture
        && req.base.prompt.trim().is_empty()
        && !req.base.reference_images.iter().any(|r| r.role.as_deref() == Some("style"))
    {
        return Err(ValidationError::new(
            "param_required",
            format!("'{}' paints from a prompt, a style reference image, or both; send one", schema.id),
            Some("prompt"),
        ));
    }

    // The mode is inferred from the images that survived `check_refs`: none
    // means text-to-3D. That needs a model with a text arm, and a prompt to
    // generate from — a model whose prompt is optional only because its IMAGE
    // arm can do without one (Rodin) would otherwise submit an empty request
    // for the vendor to reject, after the quota is reserved. A model whose
    // `init` role is required never gets here without an image.
    if req.base.reference_images.is_empty() && schema.task == ModelTask::Generate {
        if !schema.capabilities.text_to_3d {
            return Err(ValidationError::new(
                "capability_unsupported",
                format!("'{}' has no text-to-3D mode; send a reference image", schema.id),
                Some("reference_images"),
            ));
        }
        if req.base.prompt.trim().is_empty() {
            return Err(ValidationError::new(
                "prompt_required",
                "text-to-3D needs a prompt; send one, or a reference image for image-to-3D",
                Some("prompt"),
            ));
        }
    }

    check_extra(schema, &mut req.base.extra, strict, &mut dropped)?;

    Ok(Model3dValidationOutput { request: req, dropped })
}

/// Leaves out of a request each of `fields` that says `auto`, on a model with no
/// such value: it asks for nothing. OpenAI's clients send it for whatever they
/// leave to the model.
fn leave_out_auto<const N: usize>(schema: &ModelSchema, fields: [(&str, &mut Option<String>); N]) {
    for (name, value) in fields {
        let its_own = match schema.params.get(name) {
            Some(ParamSpec::String(s)) => s.enum_values.is_empty() || s.enum_values.iter().any(|v| Some(v) == value.as_ref()),
            Some(ParamSpec::AspectRatio(s)) => s.allowed.iter().any(|v| Some(v) == value.as_ref()),
            _ => false,
        };
        if !its_own && value.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("auto")) {
            *value = None;
        }
    }
}

/// Check the prompt against the model's `PromptSpec`.
///
/// `max_length: 0` declares a model that takes NO prompt — an image-only
/// endpoint whose vendor schema has no prompt field (fal's TRELLIS and
/// Hunyuan3D v2). Sending one there is an unsupported param like any other:
/// refused in strict mode, dropped and reported in lax mode. Never silently
/// ignored, which is what forwarding nothing while answering 200 would be.
///
/// Lengths count characters, not bytes: vendor limits come from JSON Schema
/// `maxLength`, which counts code points, so a byte count would refuse a
/// non-ASCII prompt the vendor itself accepts.
fn check_prompt(
    schema: &ModelSchema,
    prompt: &mut String,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let spec = &schema.prompt;
    let empty = prompt.trim().is_empty();
    if spec.max_length == Some(0) {
        if !empty {
            if strict {
                return Err(ValidationError::new(
                    "param_unsupported",
                    format!("'{}' takes no prompt; omit it, or send strict: false to have it dropped", schema.id),
                    Some("prompt"),
                ));
            }
            dropped.push("prompt".into());
            prompt.clear();
        }
        return Ok(());
    }
    if empty {
        if spec.required {
            return Err(ValidationError::new("prompt_required", format!("'{}' needs a prompt: what to make, in words", schema.id), Some("prompt")));
        }
        return Ok(());
    }
    let len = prompt.chars().count();
    if let Some(min) = spec.min_length {
        if len < min {
            return Err(refusals::bad_length(schema, "prompt_too_short", "prompt", len, format!("at least {min}")));
        }
    }
    let max = spec.max_length.unwrap_or(MAX_PROMPT_CHARS);
    if len > max {
        return Err(refusals::bad_length(schema, "prompt_too_long", "prompt", len, range(None, Some(max))));
    }
    Ok(())
}

/// The longest `prompt`, `negative_prompt` and other text of a model that names
/// no length for it: more than any model takes that does. A job keeps them, and
/// whoever reads the job gets them back.
const MAX_PROMPT_CHARS: usize = 200_000;

/// The longest name of a file that a request doesn't bring itself: its URL, or
/// the id of a generation or an upload. A job keeps it, and no server takes a
/// longer URL.
const MAX_FILE_NAME_CHARS: usize = 8192;

/// Whether `value`, sent as a URL in the field `param`, is a `data:` URI: the
/// file itself. Clients that speak OpenAI's format write a picture so. One that
/// doesn't hold a file in base64 is refused. Its head is left in lower case, as
/// everything here reads it, which any case may be sent in.
fn is_inline(value: &mut str, param: &str) -> Result<bool, ValidationError> {
    if !value.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:")) {
        return Ok(false);
    }
    let holds_a_file = value.find(',').is_some_and(|comma| {
        value[..comma].make_ascii_lowercase();
        let data = value[comma + 1..].trim();
        let text = data.trim_end_matches('=');
        value[..comma].ends_with(";base64")
            && crate::util::blocking::cpu_heavy(data.len(), || {
                !text.is_empty() && data.len().is_multiple_of(4) && data.len() - text.len() < 3 && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
            })
    });
    if holds_a_file {
        return Ok(true);
    }
    let message = format!(
        "{param} is a data: URI, and holds no file in base64: send data:image/png;base64, and the file's base64 after it, with its own type in place of \
         image/png. The base64 alone is fine too, with `type` base64"
    );
    Err(ValidationError::new("param_invalid", message, Some(param)))
}

/// Reads each picture that `refs` hold as a URL ([`is_inline`]) as what it is.
fn inline_references(refs: &mut [ReferenceImage]) -> Result<(), ValidationError> {
    for (i, r) in refs.iter_mut().enumerate().filter(|(_, r)| r.kind == RefImageKind::Url) {
        if is_inline(&mut r.value, &format!("reference_images[{i}].value"))? {
            r.kind = RefImageKind::Base64;
        }
    }
    Ok(())
}

/// [`inline_references`], for the clip or the mesh that an operation works on.
fn inline_source(source: Option<&mut SourceRef>, param: &str) -> Result<(), ValidationError> {
    let Some(source) = source.filter(|source| source.kind == SourceKind::Url) else { return Ok(()) };
    if is_inline(&mut source.value, param)? {
        source.kind = SourceKind::Base64;
    }
    Ok(())
}

/// The most that `extra` may hold, as JSON: a job keeps it too, and what models
/// take there is some settings.
const MAX_EXTRA_BYTES: usize = 64 * 1024;

/// Refuses a file's name, in the field `param`, that is longer than one may be.
fn check_file_name(name: &str, param: &str) -> Result<(), ValidationError> {
    let len = char_len(name);
    if len > MAX_FILE_NAME_CHARS {
        return Err(refusals::too_long(param, format!("{len} characters"), MAX_FILE_NAME_CHARS));
    }
    Ok(())
}

/// How a file on the caller's own computer gets here, for whoever names it by
/// its path.
const BY_UPLOAD: &str = r#"A file on your own computer goes through POST /v1/uploads: name what that answers as {"type": "upload", "value": "<its id>"}"#;

/// Refuses `value`, sent as a URL in the field `param`, where it is none, or
/// longer than one may be. Mostly it is the path of a file on the caller's
/// computer, `~/photo.png`, and a vendor that fetches its images itself would get
/// that.
fn check_url(value: &str, param: &str) -> Result<(), ValidationError> {
    check_file_name(value, param)?;
    if is_an_address(value) {
        return Ok(());
    }
    let message = format!("{param} is no address that can be fetched: a URL begins with https:// or http://. {BY_UPLOAD}");
    Err(ValidationError::new("param_invalid", message, Some(param)))
}

/// Whether `url` is an address, and not the path of a file. litegen fetches
/// `http` and `https` alone, and says so of any other; but a vendor that fetches
/// its images itself may have its own for what was uploaded there, as Runway has
/// `runway://…`.
///
/// @see <https://docs.dev.runwayml.com/assets/uploads/> (2026-12-27)
pub(crate) fn is_an_address(url: &str) -> bool {
    // A drive's letter reads as a scheme: `C:/photo.png`.
    reqwest::Url::parse(url).is_ok_and(|url| url.scheme().len() > 1 && url.scheme() != "file")
}

/// Refuses `value`, sent as base64 in the field `param`, where it is the path
/// or the address of a file instead.
fn check_base64(value: &str, param: &str) -> Result<(), ValidationError> {
    if !names_a_file(value) {
        return Ok(());
    }
    let message = format!("{param} is where a file is, and not the file in base64. {BY_UPLOAD}. A public URL goes as `type` `url`");
    Err(ValidationError::new("param_invalid", message, Some(param)))
}

/// Whether `text` says where a file is, in place of being one in base64: it has
/// what a path or a URL has and base64 hasn't. A slash is in both, and the
/// base64 of a JPEG begins with one.
pub(crate) fn names_a_file(text: &str) -> bool {
    const LONGEST_PATH: usize = 4096;
    text.len() <= LONGEST_PATH && !text.starts_with("data:") && text.contains(['.', '~', ':', '\\'])
}

/// The longest text prompt of a segmentation. It costs what its row says
/// whatever it is asked for, and the row's price has room for this much text at
/// a vendor that bills it by the token.
const MAX_SEGMENTATION_TEXT_CHARS: usize = 4_000;

/// Refuses a `negative_prompt` that is longer than its model takes, or not
/// what it takes.
fn check_negative_prompt(schema: &ModelSchema, text: &str, spec: &crate::capabilities::ParamSpecString) -> Result<(), ValidationError> {
    let (len, max) = (char_len(text), spec.max_length.unwrap_or(MAX_PROMPT_CHARS));
    if len > max {
        return Err(refusals::bad_length(schema, "param_too_long", "negative_prompt", len, range(None, Some(max))));
    }
    check_pattern(text, spec, "negative_prompt")
}

/// The most a request's `metadata` may hold, as JSON (L17).
pub const MAX_METADATA_BYTES: usize = 1024;

/// Whether `key` can name a `metadata` entry: what `metadata.<key>` in a
/// `/v1/logs` or `/v1/stats` query, and a JSON path, both carry unquoted.
pub fn is_metadata_key(key: &str) -> bool {
    (1..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// `metadata` is the caller's own string map, kept on the row (L17): any
/// other shape is refused rather than stored, since nothing could filter on it.
fn check_metadata(metadata: &Option<serde_json::Value>) -> Result<(), ValidationError> {
    let Some(value) = metadata.as_ref().filter(|v| !v.is_null()) else { return Ok(()) };
    let bad = |msg: String| ValidationError::new("param_out_of_range", msg, Some("metadata"));
    let map = value.as_object().ok_or_else(|| bad("metadata must be an object of string values".into()))?;
    for (k, v) in map {
        if !is_metadata_key(k) {
            return Err(bad(format!("metadata key {k:?} must be 1-64 letters, digits, '_', '.' or '-'")));
        }
        if !v.is_string() {
            return Err(bad(format!("metadata.{k} must be a string")));
        }
    }
    let bytes = value.to_string().len();
    if bytes > MAX_METADATA_BYTES {
        return Err(refusals::too_long("metadata", format!("{bytes} bytes as JSON"), MAX_METADATA_BYTES));
    }
    Ok(())
}

/// The role `r` is sent in, or for an image without one the row's
/// `default_role`, as the materializer resolves it and the generation's edit
/// (`apply_image_edit`) reads it.
pub(crate) fn role_of<'a>(schema: &'a ModelSchema, r: &'a ReferenceImage) -> Option<&'a str> {
    r.role.as_deref().or_else(|| schema.ref_inputs.as_ref()?.default_role.as_deref())
}

/// Whether `r` is the request's init image.
fn is_init(schema: &ModelSchema, r: &ReferenceImage) -> bool {
    role_of(schema, r) == Some("init")
}

/// The size of the init image when the request carries it (base64, as a
/// `data:` URI or not), from its header; `None` for one only the generation
/// reads (a URL, a stored generation, an upload, a multipart blob), or can't
/// read.
fn inline_init_size(schema: &ModelSchema, refs: &[ReferenceImage]) -> Option<(u32, u32)> {
    let init = refs.iter().find(|r| is_init(schema, r))?;
    if init.kind != RefImageKind::Base64 {
        return None;
    }
    let bytes = crate::util::content::decode_base64(&init.value).ok()?;
    crate::util::content::image_size(&bytes)
}

/// A partial edit's shape (3D doc §4): `region` where the model takes one,
/// `mask_grow_px` where it takes a mask or a region, and an init image for
/// either to apply to. A region with no area, or one off an init image sent
/// in the request, is refused here, which the quote runs too; one off an
/// init the generation fetches or reads is refused before the billed call
/// (`proxy::image_edit`).
fn check_image_edit(
    schema: &ModelSchema,
    req: &mut ImageGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    if req.region.is_some() {
        match schema.params.get("region") {
            Some(ParamSpec::Region(_)) => {}
            _ => {
                if strict {
                    return Err(refusals::not_taken(schema, "region"));
                }
                dropped.push("region".into());
                req.region = None;
            }
        }
    }
    if let Some(grow) = req.mask_grow_px {
        if !schema.edits_part_of_an_image() {
            if strict {
                return Err(refusals::not_taken(schema, "mask_grow_px"));
            }
            dropped.push("mask_grow_px".into());
            req.mask_grow_px = None;
        } else if grow > MAX_MASK_GROW_PX {
            return Err(ValidationError::new(
                "param_out_of_range",
                format!("mask_grow_px {grow} is above {MAX_MASK_GROW_PX}"),
                Some("mask_grow_px"),
            ));
        }
    }
    let has_mask = req.base.reference_images.iter().any(|r| r.role.as_deref() == Some("mask"));
    let has_init = req.base.reference_images.iter().any(|r| is_init(schema, r));
    if (req.region.is_some() || has_mask) && !has_init {
        return Err(ValidationError::new(
            "init_required",
            "a mask or region edits an init image; send one with role init",
            Some("reference_images"),
        ));
    }
    // round 3: the quote refuses the region the generation would
    // (`proxy::image_edit::prepare`), in its words where the init is here.
    if let Some(r) = req.region {
        let inside = |w: u32, h: u32| r.w > 0 && r.h > 0 && r.x.checked_add(r.w).is_some_and(|e| e <= w) && r.y.checked_add(r.h).is_some_and(|e| e <= h);
        match inline_init_size(schema, &req.base.reference_images) {
            Some((w, h)) if !inside(w, h) => {
                let e = crate::proxy::image_edit::EditError::RegionOutOfBounds { region: r, init: (w, h) };
                return Err(ValidationError::new(e.code(), e.message(), Some(e.param())));
            }
            None if !inside(u32::MAX, u32::MAX) => {
                return Err(ValidationError::new(
                    "region_out_of_bounds",
                    format!("region {}x{} at {},{} is not inside any image (and must be at least 1x1)", r.w, r.h, r.x, r.y),
                    Some("region"),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `expand` (3D doc §4, P2): a model that grows canvases, an init image to
/// grow, something added, within the vendor's per-side limit, symmetric for
/// a vendor that only centres, and neither a mask nor a region beside it.
/// A row that grows a canvas and nothing else needs one (its spec's
/// `required`), in either mode.
fn check_expand(
    schema: &ModelSchema,
    req: &mut ImageGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(e) = req.expand else {
        if matches!(schema.params.get("expand"), Some(ParamSpec::Expand(spec)) if spec.required) {
            return Err(ValidationError::new(
                "param_required",
                format!("'{}' grows the init image's canvas: send expand with at least one side above 0", schema.id),
                Some("expand"),
            ));
        }
        return Ok(());
    };
    let Some(ParamSpec::Expand(spec)) = schema.params.get("expand") else {
        if strict {
            return Err(refusals::not_taken(schema, "expand"));
        }
        dropped.push("expand".into());
        req.expand = None;
        return Ok(());
    };
    let refs = &req.base.reference_images;
    if !refs.iter().any(|r| is_init(schema, r)) {
        return Err(ValidationError::new("init_required", "expand grows an init image's canvas; send one with role init", Some("reference_images")));
    }
    if refs.iter().any(|r| r.role.as_deref() == Some("mask")) || req.region.is_some() {
        return Err(ValidationError::new("param_conflict", "expand grows the canvas; it cannot be combined with a mask or a region", Some("expand")));
    }
    let sides = [e.left, e.top, e.right, e.bottom];
    if sides.iter().all(|s| *s == 0) {
        return Err(ValidationError::new("param_out_of_range", "expand adds nothing: give at least one side some pixels", Some("expand")));
    }
    if let Some(max) = spec.max_px.filter(|max| sides.iter().any(|s| s > max)) {
        return Err(ValidationError::new("param_out_of_range", format!("'{}' adds at most {max} px to a side", schema.id), Some("expand")));
    }
    if spec.centered_only && (e.left != e.right || e.top != e.bottom) {
        return Err(ValidationError::new(
            "expand_unsupported",
            format!("'{}' only centres the source: left must equal right, and top bottom", schema.id),
            Some("expand"),
        ));
    }
    Ok(())
}

/// `layout` (3D doc §4, P2): boxes on a new canvas — the model's kinds, at
/// most its count, each inside the canvas with an area, an object described
/// and text given (one word where the vendor takes one), and no init image.
fn check_layout(
    schema: &ModelSchema,
    req: &mut ImageGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(items) = req.layout.as_ref() else { return Ok(()) };
    let Some(ParamSpec::Layout(spec)) = schema.params.get("layout") else {
        if strict {
            return Err(refusals::not_taken(schema, "layout"));
        }
        dropped.push("layout".into());
        req.layout = None;
        return Ok(());
    };
    let bad = |code: &str, msg: String| Err(ValidationError::new(code, msg, Some("layout")));
    if items.is_empty() || items.len() > spec.max_items {
        return bad("param_out_of_range", format!("{} layout boxes; '{}' takes 1 to {}", items.len(), schema.id, spec.max_items));
    }
    if req.base.reference_images.iter().any(|r| is_init(schema, r)) {
        return bad("param_conflict", "layout composes a new image; it takes no init image".into());
    }
    for (i, item) in items.iter().enumerate() {
        let b = item.bounds;
        let inside = [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite())
            && b.x >= 0.0 && b.y >= 0.0 && b.w > 0.0 && b.h > 0.0
            && b.x + b.w <= 1.0 + 1e-9 && b.y + b.h <= 1.0 + 1e-9;
        if !inside {
            return bad("param_out_of_range", format!("layout box {i} is not inside the canvas (fractions 0 to 1, with an area)"));
        }
        if !spec.kinds.contains(&item.kind) {
            let takes: Vec<&str> = spec.kinds.iter().map(|k| k.as_str()).collect();
            return bad("capability_unsupported", format!("'{}' lays out {} boxes, not {}", schema.id, takes.join(" and "), item.kind.as_str()));
        }
        for (field, text) in [("prompt", &item.prompt), ("text", &item.text)] {
            check_part(text.as_deref(), || format!("layout[{i}].{field}"))?;
        }
        let given = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        match item.kind {
            LayoutKind::Object if !given(&item.prompt) => return bad("param_required", format!("layout box {i} is an object: describe it in prompt")),
            LayoutKind::Text if !given(&item.text) => return bad("param_required", format!("layout box {i} is text: give its text")),
            LayoutKind::Text if spec.single_word_text && item.text.as_deref().is_some_and(|t| t.trim().contains(char::is_whitespace)) => {
                return bad("param_out_of_range", format!("'{}' places one word per text box; box {i} has several", schema.id));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `mask_prompt` (3D doc §4, P2): a model that finds the area itself, an init
/// image to edit, and neither a mask nor a region beside it.
fn check_mask_prompt(
    schema: &ModelSchema,
    req: &mut ImageGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(text) = req.mask_prompt.as_deref() else { return Ok(()) };
    let Some(ParamSpec::String(spec)) = schema.params.get("mask_prompt") else {
        if strict {
            return Err(refusals::not_taken(schema, "mask_prompt"));
        }
        dropped.push("mask_prompt".into());
        req.mask_prompt = None;
        return Ok(());
    };
    if text.trim().is_empty() {
        return Err(ValidationError::new("param_required", "mask_prompt names nothing", Some("mask_prompt")));
    }
    check_string(schema, text, spec, "mask_prompt")?;
    let refs = &req.base.reference_images;
    if !refs.iter().any(|r| is_init(schema, r)) {
        return Err(ValidationError::new("init_required", "mask_prompt names an area of an init image; send one with role init", Some("reference_images")));
    }
    if refs.iter().any(|r| r.role.as_deref() == Some("mask")) || req.region.is_some() {
        return Err(ValidationError::new("param_conflict", "mask_prompt names the area itself; send it without a mask or a region", Some("mask_prompt")));
    }
    Ok(())
}

/// `preserve_unmasked` and `feather_px` (3D doc §4, P2): a mask or region to
/// keep outside of, a lossless container, and a feather only with it.
fn check_preserve(req: &ImageGenerationRequest) -> Result<(), ValidationError> {
    let preserve = req.preserve_unmasked == Some(true);
    let conflict = |msg: &str, param: &str| Err(ValidationError::new("param_conflict", msg, Some(param)));
    if req.feather_px.is_some() && !preserve {
        return conflict("feather_px softens preserve_unmasked's edge; send it with preserve_unmasked: true", "feather_px");
    }
    if req.feather_px.is_some_and(|f| f > MAX_FEATHER_PX) {
        return Err(ValidationError::new("param_out_of_range", format!("feather_px is at most {MAX_FEATHER_PX}"), Some("feather_px")));
    }
    if !preserve {
        return Ok(());
    }
    if req.region.is_none() && !req.base.reference_images.iter().any(|r| r.role.as_deref() == Some("mask")) {
        return conflict("preserve_unmasked keeps the pixels outside a mask or region; send one", "preserve_unmasked");
    }
    if req.output_format.as_deref() == Some("jpeg") {
        return conflict("preserve_unmasked returns pixels byte-identical, which JPEG cannot; ask for png or webp", "output_format");
    }
    Ok(())
}

/// `palette` and `directions` (PixelGenie L16): `#rrggbb` colours, at most the
/// model's count; a directions count the model lists.
fn check_pixel_art(
    schema: &ModelSchema,
    req: &mut ImageGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let undeclared = |name: &str| refusals::not_taken(schema, name);
    if let Some(colours) = req.palette.as_ref() {
        match schema.params.get("palette") {
            Some(ParamSpec::Palette(spec)) => {
                let hex = |c: &str| c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit());
                if colours.is_empty() {
                    return Err(ValidationError::new("param_out_of_range", "palette names no colours", Some("palette")));
                }
                if let Some(bad) = colours.iter().find(|c| !hex(c)) {
                    return Err(ValidationError::new("param_out_of_range", format!("palette colour '{bad}' is not #rrggbb"), Some("palette")));
                }
                if colours.len() > spec.max_colors {
                    return Err(ValidationError::new("param_too_many", format!("{} colours; '{}' keeps to at most {}", colours.len(), schema.id, spec.max_colors), Some("palette")));
                }
            }
            _ if strict => return Err(undeclared("palette")),
            _ => {
                dropped.push("palette".into());
                req.palette = None;
            }
        }
    }
    if let Some(n) = req.directions {
        match schema.params.get("directions") {
            Some(ParamSpec::Int(spec)) if spec.values.is_empty() || spec.values.contains(&i64::from(n)) => {}
            Some(ParamSpec::Int(spec)) => {
                return Err(refusals::not_listed(schema, "directions", "directions", n, &spec.values));
            }
            _ if strict => return Err(undeclared("directions")),
            _ => {
                dropped.push("directions".into());
                req.directions = None;
            }
        }
    }
    Ok(())
}

/// The widest `feather_px`.
pub const MAX_FEATHER_PX: u32 = 256;

/// `views` (3D doc §3E): views the model makes, each once, at least one.
fn check_views(
    schema: &ModelSchema,
    req: &mut ImageGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(views) = req.views.as_ref() else { return Ok(()) };
    let Some(ParamSpec::StringArray(spec)) = schema.params.get("views") else {
        if strict {
            return Err(refusals::not_taken(schema, "views"));
        }
        dropped.push("views".into());
        req.views = None;
        return Ok(());
    };
    if views.is_empty() {
        return Err(ValidationError::new("param_out_of_range", "views must name at least one view", Some("views")));
    }
    let mut seen: Vec<&str> = Vec::new();
    for v in views {
        if !spec.enum_values.iter().any(|e| e == v) {
            return Err(refusals::not_listed(schema, "views", "view", format!("'{}'", shown(v)), &spec.enum_values));
        }
        if seen.contains(&v.as_str()) {
            return Err(ValidationError::new("param_enum_mismatch", format!("view '{v}' is listed twice"), Some("views")));
        }
        seen.push(v);
    }
    if spec.max_items.is_some_and(|max| views.len() > max) {
        return Err(ValidationError::new("param_too_many", format!("'{}' makes at most {} views", schema.id, spec.max_items.unwrap_or_default()), Some("views")));
    }
    Ok(())
}

/// The tallest `height_m` litegen scales a mesh to where the model declares
/// no range of its own.
pub const MAX_PLACEMENT_HEIGHT_M: f64 = 10_000.0;

/// The most a mask may grow, which is also FLUX erase's `dilate_pixels` ceiling.
pub const MAX_MASK_GROW_PX: u32 = 100;

/// The request fields litegen applies to `schema`'s model itself (E11a), with
/// the bounds this module keeps, as `GET /v1/models/{id}` serves them in
/// `litegen_params`: placement on every 3D model (3D doc §3D), and mask
/// growth and kept pixels on an image model that edits part of an image (§4).
/// A name the model's own `params` declare stays there alone.
pub(crate) fn litegen_params(schema: &ModelSchema) -> std::collections::BTreeMap<String, ParamSpec> {
    let text = |s: &str| Some(s.to_string());
    let flag = |label: &str, description: &str| {
        ParamSpec::Bool(ParamSpecBool { default: Some(false), label: text(label), description: text(description) })
    };
    let pixels = |max: u32, label: &str, description: &str| {
        ParamSpec::Int(ParamSpecInt { min: Some(0), max: Some(max.into()), label: text(label), description: text(description), ..Default::default() })
    };
    let mut fields = Vec::new();
    if schema.media_type == crate::capabilities::MediaType::Model3d {
        fields.push(("ground", flag("Ground", "Put the mesh's lowest point at y = 0.")));
        fields.push(("center", flag("Center", "Centre the mesh's bounds on x and z.")));
        fields.push(("height_m", ParamSpec::Float(ParamSpecFloat {
            // Above 0, which no inclusive `min` can say.
            max: Some(MAX_PLACEMENT_HEIGHT_M),
            label: text("Height (m)"),
            description: Some(format!("Scale the mesh to this height in metres: above 0, at most {MAX_PLACEMENT_HEIGHT_M}.")),
            ..Default::default()
        })));
    }
    if schema.edits_part_of_an_image() {
        fields.push(("mask_grow_px", pixels(MAX_MASK_GROW_PX, "Mask grow (px)", "Widen the mask or region by this many pixels before the edit.")));
        fields.push(("preserve_unmasked", flag(
            "Keep unmasked pixels",
            "Paste the init image's pixels back outside the mask or region, byte for byte (png or webp output).",
        )));
        fields.push(("feather_px", pixels(MAX_FEATHER_PX, "Feather (px)", "Soften the kept edge over this many pixels. Only with preserve_unmasked: true.")));
    }
    fields.into_iter().filter(|(name, _)| !schema.params.contains_key(*name)).map(|(name, spec)| (name.to_string(), spec)).collect()
}

/// Names each clip a request leaves unnamed (E11c), before the clips are
/// checked: a preset clip after the model's canonical name for that preset
/// (`walk`), else its preset id with every character outside
/// `[A-Za-z0-9_.-]` as `_`, cut to 64; a prompt clip, or one whose preset
/// leaves no name, `clip-<n>` by its place; `-2`, `-3`, … on a name already
/// taken. Typed names are taken first and never changed: `check_animations`
/// judges them. A list over the model's limit is left alone, since it is
/// refused before any name is read.
fn name_unnamed_clips(clips: &mut [AnimationRequest], spec: &crate::capabilities::ParamSpecAnimationList) {
    if clips.len() > spec.max_items {
        return;
    }
    let legal = |ch: char| if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') { ch } else { '_' };
    let mut taken: std::collections::HashSet<String> = clips.iter().filter_map(|c| c.name.clone()).collect();
    for (i, c) in clips.iter_mut().enumerate() {
        if c.name.is_some() {
            continue;
        }
        let from_preset = c.preset.as_deref().map(|p| {
            spec.presets
                .iter()
                .find(|s| s.id == p)
                .and_then(|s| s.canonical.clone())
                .unwrap_or_else(|| p.chars().map(legal).take(64).collect())
        });
        let base = from_preset.filter(|b| !b.is_empty()).unwrap_or_else(|| format!("clip-{}", i + 1));
        let (mut name, mut n) = (base.clone(), 2);
        while taken.contains(&name) {
            let suffix = format!("-{n}");
            name = base.chars().take(64 - suffix.len()).chain(suffix.chars()).collect();
            n += 1;
        }
        taken.insert(name.clone());
        c.name = Some(name);
    }
}

/// A clip list against the model's `animation_list` spec (3D doc §3C): every
/// name unique and 1–64 of `[A-Za-z0-9_.-]`; each clip exactly one of a
/// preset the model plays (canonical or its own id) and a prompt (where it
/// makes motion from text, for a length within its range). A refusal names
/// the clip by its place in the list.
fn check_animations(
    clips: &[AnimationRequest],
    spec: &crate::capabilities::ParamSpecAnimationList,
    model: &str,
) -> Result<(), ValidationError> {
    let fail = |code: &str, msg: String| Err(ValidationError::new(code, msg, Some("animations")));
    if clips.is_empty() {
        return fail("param_out_of_range", "animations must name at least one clip".into());
    }
    if clips.len() > spec.max_items {
        return fail("param_too_many", format!("'{model}' makes at most {} clips per request; {} asked", spec.max_items, clips.len()));
    }
    let mut names: Vec<&str> = Vec::new();
    for (i, c) in clips.iter().enumerate() {
        let (at, name) = (i + 1, c.name());
        let well_formed = (1..=64).contains(&name.chars().count())
            && name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'));
        if !well_formed {
            return fail("animation_name_invalid", format!("clip {at}: name '{name}' must be 1–64 characters of A–Z, a–z, 0–9, _ . -"));
        }
        if names.contains(&name) {
            return fail("animation_name_invalid", format!("clip {at}: name '{name}' is used twice; names must be unique"));
        }
        names.push(name);
        check_part(c.prompt.as_deref(), || format!("animations[{i}].prompt"))?;
        match (c.preset.as_deref(), c.prompt.as_deref()) {
            (Some(p), None) => {
                if c.duration_s.is_some() {
                    return fail("animation_clip_invalid", format!("clip {at} '{name}': duration_s is for prompt clips; a preset lasts as long as it lasts"));
                }
                let known = spec.presets.iter().any(|s| s.id == p || s.canonical.as_deref() == Some(p));
                if !known {
                    let offered: Vec<&str> = spec
                        .presets
                        .iter()
                        .flat_map(|s| s.canonical.as_deref().into_iter().chain(std::iter::once(s.id.as_str())))
                        .collect();
                    return fail("param_enum_mismatch", format!("clip {at} '{name}': '{model}' has no preset '{p}': it plays {}", crate::util::words::listed(offered, "or")));
                }
            }
            (None, Some(_)) => {
                let Some(t) = &spec.text_to_motion else {
                    return fail("param_unsupported", format!("clip {at} '{name}': '{model}' makes no motion from a prompt"));
                };
                if let Some(d) = c.duration_s {
                    if !(d.is_finite() && d >= t.min_duration_s && d <= t.max_duration_s) {
                        return fail("param_out_of_range", format!(
                            "clip {at} '{name}': duration_s {d} is outside {}–{} s", t.min_duration_s, t.max_duration_s
                        ));
                    }
                }
            }
            _ => return fail("animation_clip_invalid", format!("clip {at} '{name}' needs exactly one of preset and prompt")),
        }
    }
    Ok(())
}

/// A string's length as a `max_length` counts it: in characters, as the
/// prompt's, a typed extra's and JSON Schema's `maxLength` do, never in
/// bytes, which refused a non-ASCII value the vendor takes (passthrough
/// review #6).
fn char_len(v: &str) -> usize {
    v.chars().count()
}

/// The most characters of the words for one part of a request, of which it may
/// have many: a layout's box, or a clip. A job keeps them all.
const MAX_PART_CHARS: usize = 4_000;

fn check_part(text: Option<&str>, at: impl FnOnce() -> String) -> Result<(), ValidationError> {
    match text.map(char_len) {
        Some(len) if len > MAX_PART_CHARS => {
            let at = at();
            Err(refusals::too_long(&at, format!("{len} characters"), MAX_PART_CHARS))
        }
        _ => Ok(()),
    }
}

fn check_string(schema: &ModelSchema, v: &str, spec: &crate::capabilities::ParamSpecString, param: &str) -> Result<(), ValidationError> {
    let (len, max) = (char_len(v), spec.max_length.unwrap_or(MAX_PROMPT_CHARS));
    if len > max {
        return Err(refusals::bad_length(schema, "param_too_long", param, len, range(None, Some(max))));
    }
    if !spec.enum_values.is_empty() && !spec.enum_values.iter().any(|e| e == v) {
        return Err(refusals::not_listed(schema, param, param, format!("'{}'", shown(v)), &spec.enum_values));
    }
    check_pattern(v, spec, param)
}

/// N4: a string param's `pattern`, matched anywhere in the value as JSON
/// Schema's `pattern` is (`^…$` anchors it), in either mode.
fn check_pattern(v: &str, spec: &crate::capabilities::ParamSpecString, param: &str) -> Result<(), ValidationError> {
    match spec.pattern.as_deref() {
        Some(p) if !spec.matches_pattern(v) => Err(ValidationError::new(
            "param_invalid",
            format!("{param} '{}' does not match the pattern {p}", shown(v)),
            Some(param),
        )),
        _ => Ok(()),
    }
}

/// The size `v` names, when the model makes it.
fn check_size(schema: &ModelSchema, v: &str, spec: &SizeSpec, param: &str) -> Result<(u32, u32), ValidationError> {
    parse_size(v).filter(|(w, h)| spec.makes(*w, *h).is_ok()).ok_or_else(|| refusals::bad_size(schema, param, v, spec))
}

pub(super) fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x').or_else(|| s.split_once('X'))?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// `n` (L13, E3): litegen makes one output per request, and a vendor asked
/// for more bills them all. Refused in both modes, since it is a bad value;
/// 0 is the same as 1. `one` names the output: "image", "video" or "mesh".
fn check_n(base: &BaseGenerationRequest, one: &str) -> Result<(), ValidationError> {
    if base.n > 1 {
        return Err(ValidationError::new(
            "param_out_of_range",
            format!("n {} > 1: litegen makes one {one} per request; send n: 1 or leave it out", base.n),
            Some("n"),
        ));
    }
    Ok(())
}

/// L13: what an image model cannot do is refused here, not at the vendor —
/// text alone on a model that only edits, an init image on one that takes
/// none. (`n` above one is `check_n`'s, for every family.)
fn check_image_request(schema: &ModelSchema, req: &ImageGenerationRequest) -> Result<(), ValidationError> {
    if schema.task != crate::capabilities::ModelTask::Generate {
        return Ok(());
    }
    let c = &schema.capabilities;
    let refs = &req.base.reference_images;
    if refs.is_empty() && !c.text_to_image {
        return Err(ValidationError::new(
            "capability_unsupported",
            format!("'{}' does not make an image from text alone; send an init image", schema.id),
            Some("reference_images"),
        ));
    }
    if refs.iter().any(|r| r.role.as_deref() == Some("init")) && !(c.image_to_image || c.inpainting || c.background_removal) {
        return Err(ValidationError::new(
            "capability_unsupported",
            format!("'{}' does not take an init image", schema.id),
            Some("reference_images"),
        ));
    }
    Ok(())
}

/// Video operations (3D doc §5, P2): a source for every task but `generate`;
/// `direction` and `replace` from the model's lists; a `time_range` the model
/// takes, a `retake` always — a window with a length, at least the model's
/// minimum, on its whole-second grid where it keeps one. A window past the
/// source's end is refused once the source is read, still before billing.
fn check_video_operation(
    schema: &ModelSchema,
    req: &mut VideoGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let undeclared = |name: &str| refusals::not_taken(schema, name);
    match (&req.source_video, schema.params.get("source_video")) {
        (Some(src), Some(ParamSpec::SourceVideo(spec))) => {
            if src.kind != SourceKind::Generation {
                let format = src.format.as_deref().map(str::to_ascii_lowercase);
                if !format.as_ref().is_some_and(|f| spec.formats.iter().any(|v| v == f)) {
                    let takes = crate::util::words::listed(&spec.formats, "or");
                    let message = match src.format.as_deref() {
                        Some(sent) => format!("'{}' takes no source_video in '{}': it takes {takes}", schema.id, shown(sent)),
                        None => format!("source_video needs its `format`: '{}' takes {takes}", schema.id),
                    };
                    return Err(ValidationError::new("param_enum_mismatch", message, Some("source_video")));
                }
            }
            match src.kind {
                SourceKind::Base64 => check_base64(&src.value, "source_video.value"),
                SourceKind::Url => check_url(&src.value, "source_video.value"),
                _ => check_file_name(&src.value, "source_video.value"),
            }?;
        }
        (Some(_), _) => {
            if strict {
                return Err(undeclared("source_video"));
            }
            dropped.push("source_video".into());
            req.source_video = None;
        }
        (None, Some(ParamSpec::SourceVideo(_))) if schema.task != ModelTask::Generate => {
            return Err(ValidationError::new(
                "source_video_required",
                format!("'{}' is a {} operation and needs source_video: the clip to work on", schema.id, schema.task.as_str()),
                Some("source_video"),
            ));
        }
        _ => {}
    }
    for (field, name) in [(&mut req.direction, "direction"), (&mut req.replace, "replace")] {
        let Some(v) = field.as_deref() else { continue };
        match schema.params.get(name) {
            Some(ParamSpec::String(s)) => check_string(schema, v, s, name)?,
            _ if strict => return Err(undeclared(name)),
            _ => {
                dropped.push(name.into());
                *field = None;
            }
        }
    }
    match (req.time_range, schema.params.get("time_range")) {
        (Some(r), Some(ParamSpec::TimeRange(spec))) => {
            let bad = |msg: String| Err(ValidationError::new("param_out_of_range", msg, Some("time_range")));
            if !(r.start_s.is_finite() && r.end_s.is_finite()) || r.start_s < 0.0 || r.end_s <= r.start_s {
                return bad(format!("time_range {}–{} s is not a window", r.start_s, r.end_s));
            }
            if let Some(min) = spec.min_window_s.filter(|min| r.end_s - r.start_s < *min - 1e-9) {
                return bad(format!("'{}' retakes windows of at least {min} s", schema.id));
            }
            if let Some(max) = spec.max_window_s.filter(|max| r.end_s - r.start_s > *max + 1e-9) {
                return bad(format!("'{}' retakes windows of at most {max} s", schema.id));
            }
            if spec.whole_seconds && (r.start_s.fract() != 0.0 || r.end_s.fract() != 0.0) {
                return bad(format!("'{}' takes windows on whole seconds", schema.id));
            }
        }
        (Some(_), _) => {
            if strict {
                return Err(undeclared("time_range"));
            }
            dropped.push("time_range".into());
            req.time_range = None;
        }
        (None, _) if schema.task == ModelTask::Retake => {
            return Err(ValidationError::new("param_required", format!("'{}' retakes a window: send time_range", schema.id), Some("time_range")));
        }
        _ => {}
    }
    Ok(())
}

/// PixelGenie L10: a still camera, a silent clip and a loop, where the model
/// declares each; strict mode refuses an undeclared one, lax mode drops it.
fn check_video_controls(
    schema: &ModelSchema,
    req: &mut VideoGenerationRequest,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let undeclared = |name: &str| refusals::not_taken(schema, name);
    if let Some(camera) = req.camera.as_deref() {
        match schema.params.get("camera") {
            Some(ParamSpec::String(s)) => check_string(schema, camera, s, "camera")?,
            _ if strict => return Err(undeclared("camera")),
            _ => {
                dropped.push("camera".into());
                req.camera = None;
            }
        }
    }
    for (name, value) in [("audio", &mut req.audio), ("loop", &mut req.r#loop)] {
        if value.is_some() && !matches!(schema.params.get(name), Some(ParamSpec::Bool(_))) {
            if strict {
                return Err(undeclared(name));
            }
            dropped.push(name.into());
            *value = None;
        }
    }
    Ok(())
}

/// L13: a video model without a text mode needs a frame, and one without an
/// image mode takes no frame — refused here, not at the vendor.
fn check_video_request(schema: &ModelSchema, req: &VideoGenerationRequest) -> Result<(), ValidationError> {
    if schema.task != crate::capabilities::ModelTask::Generate {
        return Ok(());
    }
    let c = &schema.capabilities;
    let refs = &req.base.reference_images;
    if refs.is_empty() && !c.text_to_video {
        return Err(ValidationError::new(
            "capability_unsupported",
            format!("'{}' does not make a video from text alone; send a first_frame image", schema.id),
            Some("reference_images"),
        ));
    }
    let frames = ["first_frame", "last_frame", "init", "keyframe"];
    if refs.iter().any(|r| r.role.as_deref().is_some_and(|role| frames.contains(&role))) && !c.image_to_video {
        return Err(ValidationError::new(
            "capability_unsupported",
            format!("'{}' makes video from text only; it takes no frame image", schema.id),
            Some("reference_images"),
        ));
    }
    // Both checks below run after `check_refs`, so a role-less image counts
    // under its `default_role`, and each is refused here, before anything is
    // quoted or reserved, not by the adapter after.
    let starts_from_a_frame = refs.iter().any(|r| matches!(r.role.as_deref(), Some("first_frame" | "init")));
    let roles = schema.ref_inputs.as_ref().map(|r| &r.roles);
    // The image this row starts a clip from, as the two refusals below name
    // it: `init` on the older rows that take no `first_frame`.
    let start = if roles.is_some_and(|r| r.contains_key("first_frame")) { "a first_frame" } else { "an init" };
    // FU-LASTFRAME: a last frame this model's vendor ends a clip on only
    // after a first frame (its `last_frame` role's `needs_first_frame`).
    // Before the prompt check: adding a prompt would not make it work.
    let last_needs_first = roles.and_then(|r| r.get("last_frame")).is_some_and(|s| s.needs_first_frame);
    if last_needs_first && !starts_from_a_frame && refs.iter().any(|r| r.role.as_deref() == Some("last_frame")) {
        return Err(ValidationError::new(
            "ref_role_required",
            format!("'{}' ends a clip on a last_frame only after {start}; send {start} image too", schema.id),
            Some("reference_images"),
        ));
    }
    // catalog-rules: reference images this model's vendor takes only on
    // image-to-video (its `reference` role's `needs_first_frame`: Runway's
    // Kling O3), ahead of the prompt check too.
    let reference_needs_first = roles.and_then(|r| r.get("reference")).is_some_and(|s| s.needs_first_frame);
    if reference_needs_first && !starts_from_a_frame && refs.iter().any(|r| r.role.as_deref() == Some("reference")) {
        return Err(ValidationError::new(
            "ref_role_required",
            format!("'{}' takes reference images only on image-to-video; send {start} image too", schema.id),
            Some("reference_images"),
        ));
    }
    // N3: without a frame to start from the request is text-to-video, which
    // this model's vendor makes only from a prompt.
    if schema.prompt.required_for_text_to_video && !starts_from_a_frame && req.base.prompt.trim().is_empty() {
        return Err(ValidationError::new(
            "prompt_required",
            format!("'{}' makes text-to-video from a prompt; send one, or a first_frame image to animate", schema.id),
            Some("prompt"),
        ));
    }
    Ok(())
}

/// Timed keyframes (3D doc §5). Only `keyframe` references carry a `time_s`,
/// and each sits within the clip — the request's duration, else the model's
/// default; a model with no duration param makes its clip from the keyframes —
/// at a time of its own, on the vendor's grid (`time_step_s`). An `even`
/// model's keyframes are evenly spaced from start to end: litegen spaces them
/// when every time is left out. They leave sorted by time.
fn check_keyframes(schema: &ModelSchema, req: &mut VideoGenerationRequest) -> Result<(), ValidationError> {
    const EPS: f64 = 1e-3;
    let refs = &mut req.base.reference_images;
    if let Some(r) = refs.iter().find(|r| r.time_s.is_some() && r.role.as_deref() != Some("keyframe")) {
        return Err(ValidationError::new(
            "param_unsupported",
            format!("time_s goes on keyframe references, not on '{}'", r.role.as_deref().unwrap_or("a reference without a role")),
            Some("reference_images"),
        ));
    }
    let Some(spec) = schema.ref_inputs.as_ref().and_then(|r| r.roles.get("keyframe")) else {
        return Ok(());
    };
    let slots: Vec<usize> = (0..refs.len()).filter(|&i| refs[i].role.as_deref() == Some("keyframe")).collect();
    if slots.is_empty() {
        return Ok(());
    }
    let duration = schema
        .params
        .contains_key("duration_seconds")
        .then(|| resolve_duration_seconds(schema, req.duration_seconds));
    let even = spec.timing == Some(crate::capabilities::KeyframeTiming::Even);
    if even && slots.iter().all(|&i| refs[i].time_s.is_none()) {
        if let Some(d) = duration {
            let n = slots.len();
            for (k, &i) in slots.iter().enumerate() {
                refs[i].time_s = Some(if n == 1 { 0.0 } else { d * k as f64 / (n - 1) as f64 });
            }
        }
    }
    let out_of_range = |msg: String| ValidationError::new("keyframe_time_out_of_range", msg, Some("reference_images"));
    for &i in &slots {
        let Some(t) = refs[i].time_s else {
            return Err(ValidationError::new(
                "keyframe_time_required",
                "every keyframe reference needs time_s: seconds from the start of the clip",
                Some("reference_images"),
            ));
        };
        if !t.is_finite() || t < 0.0 || duration.is_some_and(|d| t > d + EPS) {
            return Err(out_of_range(match duration {
                Some(d) => format!("keyframe time {t} s is outside the {d} s clip"),
                None => format!("keyframe time {t} s is negative"),
            }));
        }
        if let Some(max) = spec.max_time_s.filter(|max| duration.is_none() && t > max + EPS) {
            return Err(out_of_range(format!("keyframe time {t} s is past the {max} s '{}' makes at most", schema.id)));
        }
        if let Some(step) = spec.time_step_s {
            if ((t / step).round() * step - t).abs() > EPS {
                return Err(ValidationError::new(
                    "keyframe_off_grid",
                    format!("'{}' places keyframes on a {step} s grid; {t} s is not on it", schema.id),
                    Some("reference_images"),
                ));
            }
        }
    }
    let mut ordered: Vec<ReferenceImage> = slots.iter().map(|&i| refs[i].clone()).collect();
    ordered.sort_by(|a, b| a.time_s.unwrap_or_default().total_cmp(&b.time_s.unwrap_or_default()));
    if let Some(w) = ordered.windows(2).find(|w| (w[1].time_s.unwrap_or_default() - w[0].time_s.unwrap_or_default()).abs() <= EPS) {
        return Err(out_of_range(format!("two keyframes at {} s", w[0].time_s.unwrap_or_default())));
    }
    if even && ordered.len() > 1 {
        let (first, last) = (ordered[0].time_s.unwrap_or_default(), ordered[ordered.len() - 1].time_s.unwrap_or_default());
        let gap = (last - first) / (ordered.len() - 1) as f64;
        let uneven = first.abs() > EPS
            || duration.is_some_and(|d| (last - d).abs() > EPS)
            || ordered.iter().enumerate().any(|(k, r)| (r.time_s.unwrap_or_default() - (first + gap * k as f64)).abs() > EPS);
        if uneven {
            return Err(ValidationError::new(
                "keyframe_timing_uneven",
                format!("'{}' spaces keyframes evenly from the start of the clip to its end; leave time_s out, or send even times", schema.id),
                Some("reference_images"),
            ));
        }
    }
    for (&i, r) in slots.iter().zip(ordered) {
        refs[i] = r;
    }
    Ok(())
}

/// Multiview-to-3D (3D doc §3E). `view-*` references mean multiview, so they
/// cannot ride with an `init` image, which means image-to-3D; every vendor
/// needs the front; and a vendor that reads its views as one ordered list
/// (`ref_inputs.view_order`) cannot be sent a gap, because it would read the
/// next view in the missing one's place.
fn check_multiview_refs(schema: &ModelSchema, refs: &[ReferenceImage]) -> Result<(), ValidationError> {
    let roles: Vec<&str> = refs.iter().filter_map(|r| r.role.as_deref()).collect();
    let views: Vec<&str> = roles.iter().filter_map(|r| r.strip_prefix("view-")).collect();
    if views.is_empty() {
        return Ok(());
    }
    if roles.contains(&"init") {
        return Err(ValidationError::new(
            "ref_role_conflict",
            "send an init image (image-to-3D) or view-* images (multiview-to-3D), not both",
            Some("reference_images"),
        ));
    }
    if !views.contains(&"front") {
        return Err(ValidationError::new(
            "ref_role_required",
            "multiview-to-3D needs a view-front image",
            Some("reference_images"),
        ));
    }
    let order = schema.ref_inputs.as_ref().map(|r| r.view_order.as_slice()).unwrap_or_default();
    if let Some(last) = order.iter().rposition(|v| views.contains(&v.as_str())) {
        if let Some(missing) = order[..last].iter().find(|v| !views.contains(&v.as_str())) {
            return Err(ValidationError::new(
                "ref_role_required",
                format!(
                    "'{}' reads its views by position ({}): send view-{missing} too, or leave out the views after it",
                    schema.id,
                    order.join(", ")
                ),
                Some("reference_images"),
            ));
        }
    }
    Ok(())
}

fn check_refs(
    schema: &ModelSchema,
    refs: &mut Vec<ReferenceImage>,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(ri) = schema.ref_inputs.as_ref() else {
        if !refs.is_empty() {
            if strict {
                return Err(refusals::no_images(schema));
            }
            for _ in refs.drain(..) { dropped.push("reference_images".into()); }
        }
        return Ok(());
    };

    for (i, r) in refs.iter().enumerate() {
        let param = format!("reference_images[{i}].value");
        match r.kind {
            RefImageKind::Base64 => check_base64(&r.value, &param),
            RefImageKind::Url => check_url(&r.value, &param),
            _ => check_file_name(&r.value, &param),
        }?;
    }

    if (refs.len() as u32) > ri.max_total {
        return Err(refusals::bad_count(schema, None, refs.len() as u32, range(None, Some(ri.max_total))));
    }

    // Resolve missing role → default_role; record dropped for unknown roles in lax.
    let mut keep: Vec<ReferenceImage> = Vec::with_capacity(refs.len());
    for r in refs.drain(..) {
        let role = r.role.clone().or_else(|| ri.default_role.clone());
        let Some(role_name) = role else {
            if strict {
                return Err(refusals::no_role(schema, ri));
            }
            dropped.push("reference_images[no_role]".into());
            continue;
        };
        if !ri.roles.contains_key(&role_name) {
            if strict {
                return Err(refusals::no_such_role(schema, ri, &role_name));
            }
            dropped.push(format!("reference_images[{}]", role_name));
            continue;
        }
        keep.push(ReferenceImage { role: Some(role_name), ..r });
    }

    // Per-role count + required.
    let mut counts: HashMap<String, u32> = HashMap::new();
    for r in &keep {
        *counts.entry(r.role.clone().unwrap_or_default()).or_insert(0) += 1;
    }
    // vidu-mix: a role its vendor never takes beside another (its
    // `not_with`, such as Vidu's references beside a frame). Refused in
    // either mode, since neither image is the one to drop, and ahead of the
    // counts and the last-frame rule: no other image would fix it.
    for r in &keep {
        let role = r.role.as_deref().unwrap_or_default();
        if let Some(other) = ri.roles.get(role).and_then(|s| s.not_with.iter().find(|o| counts.contains_key(o.as_str()))) {
            return Err(ValidationError::new(
                "ref_role_conflict",
                format!("'{}' takes {role} or {other} images, not both in one request", schema.id),
                Some("reference_images"),
            ));
        }
    }
    for (role, spec) in &ri.roles {
        let c = counts.get(role).copied().unwrap_or(0);
        // Absence is checked first, and independently of `min_count`: the
        // count branch below used to return for a required role before this
        // could, so a missing required image read as a count error, and a role
        // declared `required` with `min_count: 0` was never enforced at all.
        if spec.required && c == 0 {
            return Err(refusals::image_needed(schema, role));
        }
        if c > 0 && c < spec.min_count {
            return Err(refusals::bad_count(schema, Some(role), c, format!("at least {}", spec.min_count)));
        }
        if c > spec.max_count {
            return Err(refusals::bad_count(schema, Some(role), c, range(None, Some(spec.max_count))));
        }
    }

    *refs = keep;
    Ok(())
}

/// An int param's range, then the values the row lists when the vendor takes
/// a list rather than a range (PixelGenie L10): out of range is
/// `param_out_of_range`, off the list `param_enum_mismatch`.
fn check_int(schema: &ModelSchema, v: i64, s: &crate::capabilities::ParamSpecInt, key: &str) -> Result<(), ValidationError> {
    if s.min.is_some_and(|m| v < m) || s.max.is_some_and(|m| v > m) {
        return Err(refusals::out_of_range(schema, key, v, range(s.min, s.max)));
    }
    if !s.values.is_empty() && !s.values.contains(&v) {
        return Err(refusals::not_listed(schema, key, key, v, &s.values));
    }
    Ok(())
}

/// [`check_int`] for a float param.
fn check_float(schema: &ModelSchema, v: f64, s: &crate::capabilities::ParamSpecFloat, key: &str) -> Result<(), ValidationError> {
    if s.min.is_some_and(|m| v < m) || s.max.is_some_and(|m| v > m) {
        return Err(refusals::out_of_range(schema, key, v, range(s.min, s.max)));
    }
    if !s.values.is_empty() && !s.values.iter().any(|a| (a - v).abs() < 1e-9) {
        return Err(refusals::not_listed(schema, key, key, v, &s.values));
    }
    Ok(())
}

fn check_seed(schema: &ModelSchema, seed: i64, s: &crate::capabilities::ParamSpecSeed) -> Result<(), ValidationError> {
    if seed < s.min || seed > s.max {
        return Err(refusals::out_of_range(schema, "seed", seed, range(Some(s.min), Some(s.max))));
    }
    Ok(())
}

fn check_ratio(schema: &ModelSchema, ratio: &str, s: &crate::capabilities::ParamSpecAspectRatio) -> Result<(), ValidationError> {
    if s.allowed.iter().any(|a| a == ratio) {
        return Ok(());
    }
    Err(refusals::not_listed(schema, "aspect_ratio", "aspect_ratio", format!("'{}'", shown(ratio)), &s.allowed))
}

/// `extra` keys that became a param under another name, so a caller from
/// before is told where it goes: Google's `imageSize` is `resolution` since
/// 2026-11-03.
const RENAMED_EXTRAS: &[(&str, &str)] = &[("imageSize", "resolution")];

/// Fields a body sent that its request type has no name for (E2), judged
/// once the model is known. `top` holds the unknown top-level keys with their
/// values, `nested` the unknown keys inside the request's objects (dotted
/// paths); `request` names the request schema (`openapi::REQUEST_SCHEMAS`).
///
/// A top-level key the model passes through (its `extra_allowlist`) is moved
/// into `extra`, as if sent there, in either mode: the OpenAI SDK sends
/// `user` and `moderation` at the top level. `check_extra` then judges it
/// like any `extra` key. Sent both ways with different values, it is refused
/// when strict (`param_invalid`), and `extra`'s value is kept otherwise.
/// Every other key is refused when strict (`param_unsupported`, naming at
/// most [`MAX_NAMED_FIELDS`]) and returned to be named as dropped otherwise.
pub fn check_unknown_fields(
    schema: &ModelSchema,
    request: &str,
    top: Vec<(String, Value)>,
    nested: Vec<String>,
    extra: &mut Option<Value>,
    strict: bool,
) -> Result<Vec<String>, ValidationError> {
    // A request with no `extra` (segmentation) has nowhere to forward to.
    let forwards = crate::api::openapi::request_fields(request).contains("extra");
    let mut names = Vec::new();
    for (key, value) in top {
        if !(forwards && schema.extra_allowlist.contains(&key)) {
            names.push(key);
            continue;
        }
        // The value the vendor will get, when it is this one: a typed field
        // is judged here, by the name the caller sent (passthrough review
        // #6). `check_extra` judges it again, as `extra.<key>`.
        let forwarded = match extra {
            None => true,
            Some(Value::Object(map)) => map.get(&key).is_none_or(|sent| *sent == value),
            Some(_) => false,
        };
        if let Some(why) = schema.extra_params.get(&key).filter(|_| forwarded).and_then(|spec| spec.extra_misfit(&value)) {
            return Err(extra_misfit_error(&shown(&key), &value, why, schema));
        }
        match extra {
            None => *extra = Some(Value::Object(serde_json::Map::from_iter([(key, value)]))),
            Some(Value::Object(map)) => match map.get(&key) {
                None => {
                    map.insert(key, value);
                }
                Some(sent) if *sent == value => {}
                Some(_) if strict => {
                    return Err(ValidationError::new(
                        "param_invalid",
                        format!("`{}` and `extra.{}` were both sent, with different values: send one", shown(&key), shown(&key)),
                        Some(&shown(&key)),
                    ));
                }
                // `extra`'s value goes to the vendor; the top-level one is dropped.
                Some(_) => names.push(key),
            },
            // No object: `check_extra` refuses it, in either mode.
            Some(_) => {}
        }
    }
    let at_top = names.len();
    names.extend(nested);
    if names.is_empty() || !strict {
        return Ok(names);
    }
    // Where all of them go somewhere, that is what to do. Left out instead, a
    // picture is made, and billed, without the image that was to be edited.
    let mut all_at_home = names.len() <= MAX_NAMED_FIELDS;
    // Fields that go to the same place are named together.
    let mut told: Vec<(Vec<String>, Option<String>)> = Vec::new();
    for (i, name) in names.iter().take(MAX_NAMED_FIELDS).enumerate() {
        let home = if i < at_top { refusals::home_of(schema, request, name) } else { None };
        all_at_home &= home.is_some();
        let hint = home.or_else(|| if i < at_top { a_guess(request, name).or_else(|| of_another_family(request, name)) } else { None });
        let name = format!("`{}`", shown(name));
        match told.last_mut().filter(|(_, last)| *last == hint) {
            Some((fields, _)) => fields.push(name),
            None => told.push((vec![name], hint)),
        }
    }
    let told: Vec<String> = told.into_iter().map(|(fields, hint)| fields.join(", ") + &hint.map(|h| format!(": {h}")).unwrap_or_default()).collect();
    let told = format!("{}{}", told.join("; "), and_more(names.len()));
    let (fields, it) = if names.len() == 1 { ("field", "it") } else { ("fields", "them") };
    let otherwise = if all_at_home {
        String::new()
    } else {
        let stop = if told.ends_with('?') { "" } else { "." };
        format!("{stop} Leave {it} out, or send `strict: false` to have {it} dropped and named in X-Litegen-Dropped-Params")
    };
    let message = format!("{} request has no {fields} {told}{otherwise}", request_family(request));
    Err(ValidationError::new("param_unsupported", message, Some(&shown(&names[0]))))
}

/// How many unknown fields a refusal names; the rest are counted. A 25 MiB
/// body of tiny keys would otherwise make a megabyte error, which `post_call`
/// hooks receive too.
pub const MAX_NAMED_FIELDS: usize = 20;

/// The end of a refusal's list of `fields` unknown fields: how many of them it
/// doesn't name, if there are more than it does.
pub(crate) fn and_more(fields: usize) -> String {
    match fields.saturating_sub(MAX_NAMED_FIELDS) {
        0 => String::new(),
        more => format!(", and {more} more"),
    }
}

/// A caller's field name as a message shows it: at most 64 characters.
pub(crate) fn shown(name: &str) -> String {
    match name.char_indices().nth(64) {
        Some((cut, _)) => format!("{}...", &name[..cut]),
        None => name.to_string(),
    }
}

/// `request`'s family, with its article: "an image", "a video".
fn request_family(request: &str) -> &'static str {
    match request {
        "ImageGenerationRequest" => "an image",
        "VideoGenerationRequest" => "a video",
        "Model3dGenerationRequest" => "a 3D",
        "ImageSegmentationRequest" => "a segmentation",
        _ => "this",
    }
}

/// What an unknown top-level field may be meant to be: a field it begins or is
/// begun by (`resolu`, `prompts`).
fn a_guess(request: &str, key: &str) -> Option<String> {
    let known = crate::api::openapi::request_fields(request);
    let begun = known.iter().find(|f| key.len() >= 3 && f.starts_with(key));
    let begins = known.iter().filter(|f| f.len() >= 3 && key.starts_with(f.as_str())).max_by_key(|f| f.len());
    begun.or(begins).map(|f| format!("did you mean `{f}`?"))
}

/// Whose field it is, for one that another family's request has.
fn of_another_family(request: &str, key: &str) -> Option<String> {
    use crate::api::openapi::{request_fields, REQUEST_SCHEMAS};
    let families: Vec<&str> = REQUEST_SCHEMAS
        .iter()
        .filter(|r| **r != request && request_fields(r).contains(key))
        .map(|r| request_family(r))
        .collect();
    let (first, rest) = families.split_first()?;
    let rest: String = rest.iter().map(|f| format!(" or {}", f.split_once(' ').map_or(*f, |(_, noun)| noun))).collect();
    Some(format!("{first}{rest} request field"))
}

/// `durationSeconds`, `duration-seconds` and `Duration_Seconds` as
/// `duration_seconds`.
pub(super) fn snake_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    let mut after_lower = false;
    for c in key.chars() {
        if c == '-' || c == ' ' {
            out.push('_');
            after_lower = false;
        } else if c.is_uppercase() {
            if after_lower {
                out.push('_');
            }
            out.extend(c.to_lowercase());
            after_lower = false;
        } else {
            out.push(c);
            after_lower = c.is_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

/// Whether a field of OpenAI's only says what every answer here is anyway: whole,
/// and not in parts as it is made.
fn says_the_usual(field: &str, value: &Value) -> bool {
    matches!((field, value), ("stream", Value::Bool(false))) || (field == "partial_images" && value.as_u64() == Some(0))
}

/// The unknown fields of a request body (E2): the top-level ones taken out of
/// `json` with their values (serde ignores them anyway, and one the model
/// passes through goes on to `extra`), and the nested ones by path.
fn take_unknown_fields(request: &str, json: &mut Value) -> (Vec<(String, Value)>, Vec<String>) {
    let mut top = Vec::new();
    let mut nested = Vec::new();
    for field in crate::api::openapi::unknown_fields(request, json) {
        if field.top_level {
            let value = json.as_object_mut().and_then(|o| o.remove(&field.path)).unwrap_or(Value::Null);
            if !says_the_usual(&field.path, &value) {
                top.push((field.path, value));
            }
        } else {
            nested.push(field.path);
        }
    }
    (top, nested)
}

fn check_extra(
    schema: &ModelSchema,
    extra: &mut Option<Value>,
    strict: bool,
    dropped: &mut Vec<String>,
) -> Result<(), ValidationError> {
    let Some(v) = extra else { return Ok(()); };
    let Some(obj) = v.as_object() else {
        return Err(ValidationError::new(
            "extra_key_unsupported",
            "extra must be a JSON object",
            Some("extra"),
        ));
    };
    // Only allowlisted keys reach the vendor, in either mode: strict refuses
    // the rest, lax drops and reports them (`extra.<key>`), as it does for
    // params. Passed through, a key could replace what the adapter sends —
    // `extra.model` ran a dearer model than the one billed.
    let mut filtered = serde_json::Map::new();
    for (k, val) in obj {
        if schema.extra_allowlist.iter().any(|a| a == k) {
            filtered.insert(k.clone(), val.clone());
        } else if strict {
            // A key that is one of the model's own params (`background` and
            // `output_format` were extra keys once) is told where it goes.
            let param = if schema.params.contains_key(k) {
                Some(k.as_str())
            } else {
                RENAMED_EXTRAS.iter().find(|(old, new)| old == k && schema.params.contains_key(*new)).map(|(_, new)| *new)
            };
            let why = param
                .map(|p| format!("it is a param of this model: send it as `{p}`"))
                // E4a: a field no row may allowlist says why.
                .or_else(|| crate::capabilities::gateway_owned_extra(k).map(|why| format!("it is litegen's to set: {why}")));
            return Err(refusals::no_such_extra(schema, k, why));
        } else {
            dropped.push(format!("extra.{k}"));
        }
    }
    // E4b: a typed extra is checked like a param, in either mode, as an
    // out-of-range param is; `null` and untyped keys pass as sent.
    for (k, val) in &filtered {
        let Some(why) = schema.extra_params.get(k).and_then(|spec| spec.extra_misfit(val)) else { continue };
        return Err(extra_misfit_error(&format!("extra.{k}"), val, why, schema));
    }
    // An `int` extra sent as `2.0` goes to the vendor as `2` (passthrough
    // review #6).
    for (k, val) in filtered.iter_mut() {
        if let Some(spec) = schema.extra_params.get(k) {
            spec.normalize_extra(val);
        }
    }
    let kept = Value::Object(filtered);
    let bytes = kept.to_string().len();
    if bytes > MAX_EXTRA_BYTES {
        return Err(refusals::too_long("extra", format!("{bytes} bytes as JSON"), MAX_EXTRA_BYTES));
    }
    *extra = Some(kept);
    Ok(())
}

/// The refusal of a typed extra's value (E4b), under the name the caller
/// sent it by: `extra.<key>`, or the key itself for a field sent at the top
/// level (passthrough review #6).
fn extra_misfit_error(param: &str, val: &Value, why: crate::capabilities::ExtraMisfit, schema: &ModelSchema) -> ValidationError {
    let code = match why {
        crate::capabilities::ExtraMisfit::Type(_) => "param_invalid",
        crate::capabilities::ExtraMisfit::Range(_) => "param_out_of_range",
        crate::capabilities::ExtraMisfit::NotListed(_) => "param_enum_mismatch",
        crate::capabilities::ExtraMisfit::TooLong(_) => "param_too_long",
        crate::capabilities::ExtraMisfit::TooMany(_) => "param_too_many",
        crate::capabilities::ExtraMisfit::Pattern(_) => "param_invalid",
    };
    ValidationError::new(code, format!("{param} is {} for model '{}': {why}", shown(&val.to_string()), schema.id), Some(param))
}

// ─── Axum extractor implementations ─────────────────────────────────────────

use axum::extract::{FromRequest, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::api::errors::error_body;
use crate::api::middleware::backpressure::Place;
use crate::api::middleware::body::{read_json, BodyCharged, BodyError, Buffered, Multipart, UnreadableBody, MAX_GENERATION_BODY};
use crate::api::middleware::{openai_edit, refusals};
use crate::util::words::range;
use crate::api::middleware::AppState;
// Named explicitly: the `crate::types` glob above exports a `MediaType` too.
use crate::capabilities::MediaType;
use crate::proxy::materializer::MaterializeContext;

pub struct ValidatedImage {
    pub schema: Arc<ModelSchema>,
    pub request: ImageGenerationRequest,
    pub dropped: Vec<String>,
    pub ctx: MaterializeContext,
    /// Where the request may go, and what it costs there.
    pub plan: crate::proxy::router::Plan<ImageGenerationRequest>,
    /// Its place among the requests that run at once: taken once the body had
    /// arrived, and held until the handler returns, but for the wait for the
    /// files it names.
    pub place: Place,
    /// The body's share of the body budget, and that of the files the request
    /// names (`ctx.room`), held until the handler returns. The text itself is
    /// gone once it is read: `request` holds what it said, in the same room,
    /// and `ctx` the parts of a form.
    pub _charged: BodyCharged,
}

pub struct ValidatedVideo {
    pub schema: Arc<ModelSchema>,
    pub request: VideoGenerationRequest,
    pub dropped: Vec<String>,
    pub ctx: MaterializeContext,
    /// Where the request may go, and what it costs there.
    pub plan: crate::proxy::router::Plan<VideoGenerationRequest>,
    pub place: Place,
    pub _charged: BodyCharged,
}

#[derive(Debug)]
pub struct ValidationRejection(pub StatusCode, pub serde_json::Value);

impl ValidationRejection {
    /// What it says, for a request it doesn't end: a model route's deployment
    /// that can't take it is passed over.
    pub fn message(&self) -> &str {
        self.1["error"]["message"].as_str().unwrap_or_default()
    }
}

impl IntoResponse for ValidationRejection {
    fn into_response(self) -> Response {
        let is_overloaded = self.0 == StatusCode::SERVICE_UNAVAILABLE;
        let mut resp = (self.0, Json(self.1)).into_response();
        if is_overloaded {
            resp.headers_mut()
                .insert("retry-after", axum::http::HeaderValue::from_static("1"));
        }
        resp
    }
}

/// 503 `server_at_capacity` (with `Retry-After: 1`).
pub(crate) fn at_capacity() -> ValidationRejection {
    body_rejection(BodyError::Busy)
}

/// A body that arrived but is no request, in the API's error shape.
impl From<UnreadableBody> for ValidationRejection {
    fn from(why: UnreadableBody) -> Self {
        ValidationRejection(why.status(), why.body())
    }
}

/// A body that was not read, in the API's error shape: 413, 408, 503 or 400.
fn body_rejection(e: BodyError) -> ValidationRejection {
    ValidationRejection(e.status(), error_body(e.status(), e.code(), &e.message()))
}

/// The body of a generation, quote or segmentation request, then its
/// in-flight slot. A server with every slot taken refuses before reading.
/// Otherwise the body is read first, each byte charged to the body budget as
/// it arrives (`body.rs`), so a client that sends slowly holds only what it
/// sent, never a slot; then, once it is all there, the slot is taken.
async fn body_then_slot(
    req: Request,
    state: &Arc<AppState>,
) -> Result<(axum::http::request::Parts, Buffered, Place), ValidationRejection> {
    if state.in_flight.is_full() {
        return Err(at_capacity());
    }
    let (parts, body) = state.in_flight.body().read_request(req, MAX_GENERATION_BODY).await.map_err(body_rejection)?;
    let place = state.in_flight.place().ok_or_else(at_capacity)?;
    Ok((parts, body, place))
}

/// The answer to `ctx`'s caller for a model id nothing serves: 410
/// `model_retired` for a row past its retirement, naming its replacement
/// (`replaced_by`), else 404 `model_not_found`, naming those it may mean.
pub(crate) async fn unserved_model(state: &AppState, ctx: Option<&crate::api::middleware::KeyContext>, id: &str) -> ValidationRejection {
    if let Some(m) = state.registry.retired(id) {
        return ValidationRejection(StatusCode::GONE, retired_body(&m));
    }
    let message = format!("model '{id}' not found{}", crate::api::near::usable(state, ctx, id).await);
    ValidationRejection(StatusCode::NOT_FOUND, err_body("model_not_found", &message, Some("model"), id))
}

/// The model `id`, for a request with `extensions` (its caller among them), or
/// what it is told when litegen serves none by that name ([`unserved_model`]).
async fn served_model(state: &AppState, extensions: &axum::http::Extensions, id: &str) -> Result<Arc<ModelSchema>, ValidationRejection> {
    match state.registry.resolve(id) {
        Some(schema) => Ok(schema),
        None => Err(unserved_model(state, extensions.get::<crate::api::middleware::KeyContext>(), id).await),
    }
}

/// `model_retired`'s body: when the model retired, and what replaces it.
pub(crate) fn retired_body(m: &ModelSchema) -> serde_json::Value {
    let on = m.retires_at.as_deref().map(|d| format!(" after {d}")).unwrap_or_default();
    let instead = m.replaced_by.as_deref().map(|r| format!("; use '{r}' instead")).unwrap_or_default();
    let mut body = err_body("model_retired", &format!("model '{}' was retired{on}{instead}", m.id), None, &m.id);
    if let Some(r) = &m.replaced_by {
        body["error"]["replaced_by"] = serde_json::Value::from(r.clone());
    }
    body
}

/// Litegen's own failure on the way to an answer: the log says `what` failed
/// and why, the caller that it was not theirs. A panic's text names code
/// (SEC-DBERR).
pub(crate) fn failed_inside(what: &str, cause: &dyn std::fmt::Display) -> ValidationRejection {
    tracing::error!(error = %cause, "{what} failed");
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    ValidationRejection(status, crate::api::errors::error_body(status, "internal_error", "internal server error"))
}

/// The body of a refusal of what a generation request asks for: `param` is the
/// field at fault, and `model` the one it names (`""` where it names none).
pub fn err_body(code: &str, msg: &str, param: Option<&str>, model: &str) -> serde_json::Value {
    use crate::api::errors::{repeated, said};
    let mut body = serde_json::json!({
        "error": {
            "type": "validation_error",
            "code": code,
            "message": said(msg),
            "param": param.map(|param| repeated(param, 256)),
        }
    });
    if !model.is_empty() {
        body["error"]["model"] = repeated(model, 256).into();
    }
    body
}

/// Reject a model from another media family — e.g. a mesh model posted to
/// `/v1/images/cost` — naming the endpoint that does serve it. Every
/// `Validated*` extractor runs this right after the schema lookup and BEFORE
/// `validate_*`: without it the request is dispatched to the wrong family's
/// provider (params permitting), or rejected for some param the other family
/// happens to lack, which hides the actual mistake.
pub(crate) fn require_media_type(schema: &ModelSchema, served: MediaType) -> Result<(), ValidationRejection> {
    if schema.media_type == served {
        return Ok(());
    }
    let (family, endpoint) = match schema.media_type {
        MediaType::Image => ("an image", "/v1/images/generations"),
        MediaType::Video => ("a video", "/v1/videos/generations"),
        MediaType::Model3d => ("a 3D", "/v1/models3d/generations"),
    };
    Err(ValidationRejection(
        StatusCode::BAD_REQUEST,
        err_body(
            "model_media_type_mismatch",
            &format!("model '{}' is {} model; use {}", schema.id, family, endpoint),
            Some("model"),
            &schema.id,
        ),
    ))
}

/// The request that `body` is, and what came with it. `edit`: sent as OpenAI
/// has an edit ([`openai_edit`]).
async fn parse_request_and_context(
    headers: &HeaderMap,
    body: &Buffered,
    edit: bool,
) -> Result<(serde_json::Value, MaterializeContext), ValidationRejection> {
    let marks = if edit { MaskConvention::TransparentEdits } else { MaskConvention::WhiteEdits };
    let ct = headers.get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json");
    let room = body.room();
    let read = |text: &[u8]| -> Result<serde_json::Value, ValidationRejection> { Ok(body.json(text).map_err(|_| at_capacity())??) };
    if !Multipart::is(ct) {
        let mut json = read(&body.bytes)?;
        if edit {
            openai_edit::of_json(&mut json);
        }
        return Ok((json, MaterializeContext { room, marks, ..Default::default() }));
    }
    let multipart = Multipart::read(ct, body.bytes.clone()).await?;
    let multipart = if edit { openai_edit::of_form(multipart)? } else { multipart };
    let json = read(multipart.request_text()?)?;
    let blob_parts = multipart
        .parts
        .into_iter()
        .filter(|part| part.name != "request")
        .map(|part| (part.name, (part.data, part.content_type.unwrap_or_else(|| "application/octet-stream".into()))))
        .collect();
    Ok((json, MaterializeContext { blob_parts, room, marks }))
}

/// The request body `json` (its unknown fields taken out) as its type `T`,
/// or a 400 `malformed_request` that names the field serde could not read,
/// by its path on the wire (`n`, `reference_images[0].time_s`): in `param`,
/// and at the head of serde's message. serde's own error names no field, so
/// on a failure the body is read again (`again`, only then: the first read
/// consumed `json`) with its path tracked. Path tracking sees no deeper than
/// a `#[serde(flatten)]`, so a field of [`BaseGenerationRequest`], which every
/// generation request flattens (`flattens_base`), comes out at the root: that
/// part is then read on its own, from a read of its own, so no more than one
/// copy of the body is held at a time. A body that isn't JSON never gets
/// here: its parse error keeps its line and column.
async fn read_request<T, Again, Read>(json: Value, flattens_base: bool, again: Again) -> Result<T, ValidationRejection>
where
    T: serde::de::DeserializeOwned,
    Again: Fn() -> Read,
    Read: std::future::Future<Output = Option<Value>>,
{
    fn path_of<U>(read: Result<U, serde_path_to_error::Error<serde_json::Error>>) -> Option<String> {
        read.err().map(|e| e.path().to_string()).filter(|p| p != ".")
    }
    let e = match serde_json::from_value(json) {
        Ok(req) => return Ok(req),
        Err(e) => e,
    };
    let mut path = match again().await {
        Some(json) => path_of(serde_path_to_error::deserialize::<_, T>(json)),
        None => None,
    };
    if path.is_none() && flattens_base {
        if let Some(json) = again().await {
            path = path_of(serde_path_to_error::deserialize::<_, BaseGenerationRequest>(json));
        }
    }
    let message = match &path {
        Some(p) => format!("{p}: {e}"),
        None => e.to_string(),
    };
    Err(ValidationRejection(StatusCode::BAD_REQUEST, err_body("malformed_request", &message, path.as_deref(), "")))
}

/// A generation request's body as its extractor read it, once more: what
/// [`read_request`] reads again to name a field.
async fn read_again(headers: &HeaderMap, body: &Buffered, request: &str, edit: bool) -> Option<Value> {
    let (mut json, _) = parse_request_and_context(headers, body, edit).await.ok()?;
    take_unknown_fields(request, &mut json);
    Some(json)
}

impl FromRequest<Arc<AppState>> for ValidatedImage {
    type Rejection = ValidationRejection;
    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        // The body first, within the body budget and its deadline; the
        // in-flight slot once it is all there (`body_then_slot`).
        let (parts, body, place) = body_then_slot(req, state).await?;
        let edit = parts.uri.path() == openai_edit::ROUTE;
        let headers = &parts.headers;
        let (mut json, ctx) = parse_request_and_context(headers, &body, edit).await?;
        let (top, nested) = take_unknown_fields(IMAGE_REQUEST, &mut json);
        let mut req: ImageGenerationRequest = read_request(json, true, || read_again(headers, &body, IMAGE_REQUEST, edit)).await?;
        let schema = served_model(state, &parts.extensions, &req.base.model).await?;
        require_media_type(&schema, MediaType::Image)?;
        let refuse = |e: ValidationError| ValidationRejection(StatusCode::BAD_REQUEST, err_body(&e.code, &e.message, e.param.as_deref(), &schema.id));
        require_task(&schema, ModelTask::Generate).map_err(refuse)?;
        // Unknown fields after the model, family and task checks, so those
        // mistakes are named first, and before the params, so a field that
        // does not exist is named before anything about its value.
        let strict = req.base.strict;
        let mut dropped = check_unknown_fields(&schema, IMAGE_REQUEST, top, nested, &mut req.base.extra, strict).map_err(refuse)?;
        if edit {
            openai_edit::name_the_roles(&schema, &mut req.base.reference_images);
            if req.base.reference_images.iter().all(|r| r.role.as_deref() == Some("mask")) {
                return Err(refuse(ValidationError::new("init_required", "an edit needs the picture to edit: send it as `image`", Some("image"))));
            }
        }
        let out = validate_image(&schema, req).map_err(refuse)?;
        dropped.extend(out.dropped);
        let plan = state.router.plan_image(&state.registry, &schema, &out.request).await;
        // round 3: what the model's adapter (or every deployment of its
        // route) refuses for a vendor rule the catalog can't say is refused
        // here, in its words and as its submit would be, before the quote or
        // the generation reserves anything (see ValidatedVideo).
        if let Err(crate::providers::ProviderError::InvalidRequest(message)) = state.router.image_preflight(&schema, &out.request, &plan).await {
            return Err(adapter_refusal(&message, &schema.id));
        }
        Ok(ValidatedImage { schema, request: out.request, dropped, ctx, plan, place, _charged: body.charged() })
    }
}

/// The request schemas' names, as `openapi::REQUEST_SCHEMAS` has them.
const IMAGE_REQUEST: &str = "ImageGenerationRequest";
const VIDEO_REQUEST: &str = "VideoGenerationRequest";
const MODEL3D_REQUEST: &str = "Model3dGenerationRequest";
const SEGMENTATION_REQUEST: &str = "ImageSegmentationRequest";

impl FromRequest<Arc<AppState>> for ValidatedVideo {
    type Rejection = ValidationRejection;
    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        // The body, then the slot (see ValidatedImage).
        let (parts, body, place) = body_then_slot(req, state).await?;
        let headers = &parts.headers;
        let (mut json, ctx) = parse_request_and_context(headers, &body, false).await?;
        let (top, nested) = take_unknown_fields(VIDEO_REQUEST, &mut json);
        let mut req: VideoGenerationRequest = read_request(json, true, || read_again(headers, &body, VIDEO_REQUEST, false)).await?;
        let schema = served_model(state, &parts.extensions, &req.base.model).await?;
        require_media_type(&schema, MediaType::Video)?;
        let refuse = |e: ValidationError| ValidationRejection(StatusCode::BAD_REQUEST, err_body(&e.code, &e.message, e.param.as_deref(), &schema.id));
        // Unknown fields between the model checks and the params (see ValidatedImage).
        let strict = req.base.strict;
        let mut dropped = check_unknown_fields(&schema, VIDEO_REQUEST, top, nested, &mut req.base.extra, strict).map_err(refuse)?;
        let out = validate_video(&schema, req).map_err(refuse)?;
        dropped.extend(out.dropped);
        let plan = state.router.plan_video(&state.registry, &schema, &out.request).await;
        // round 3: what the model's adapter (or every deployment of its
        // route) refuses for a vendor rule the catalog can't say is refused
        // here, in its words and as its submit would be (400
        // `request_unsupported`), before the quote or the generation
        // reserves anything.
        if let Err(crate::providers::ProviderError::InvalidRequest(message)) = state.router.video_preflight(&schema, &out.request, &plan).await {
            return Err(adapter_refusal(&message, &schema.id));
        }
        Ok(ValidatedVideo { schema, request: out.request, dropped, ctx, plan, place, _charged: body.charged() })
    }
}

/// An adapter's preflight refusal (round 3): 400 `request_unsupported` in
/// its words, not retryable, as its submit would have answered.
fn adapter_refusal(message: &str, model: &str) -> ValidationRejection {
    let mut refusal = err_body("request_unsupported", message, None, model);
    refusal["error"]["retryable"] = false.into();
    ValidationRejection(StatusCode::BAD_REQUEST, refusal)
}

/// The `ImageExtras` a validated image request makes, as the generation
/// hands them to its adapter, without `edit` (made from the images' bytes,
/// later): the preflight the quote runs and the generation build them here
/// alike. `views` is the request's, else the model's default set (3D doc
/// §3E), else every view it makes.
pub fn image_extras(schema: &ModelSchema, req: &ImageGenerationRequest) -> crate::providers::ImageExtras {
    crate::providers::ImageExtras {
        vendor_job: Default::default(),
        size: req.size.clone(),
        aspect_ratio: req.aspect_ratio.clone(),
        resolution: req.resolution.clone(),
        quality: req.quality.clone(),
        style: req.style.clone(),
        steps: req.steps,
        guidance_scale: req.guidance_scale,
        strength: req.strength,
        response_format: req.response_format.clone(),
        views: match (&req.views, schema.params.get("views")) {
            (Some(v), _) => v.clone(),
            (None, Some(ParamSpec::StringArray(spec))) if !spec.default.is_empty() => spec.default.clone(),
            (None, Some(ParamSpec::StringArray(spec))) => spec.enum_values.clone(),
            _ => Vec::new(),
        },
        edit: None,
        expand: req.expand,
        layout: req.layout.clone(),
        mask_prompt: req.mask_prompt.clone(),
        preserve_unmasked: req.preserve_unmasked,
        feather_px: req.feather_px,
        palette: req.palette.clone(),
        directions: req.directions,
        extra: req.base.extra.clone(),
        output_format: req.output_format.clone(),
        background: req.background.clone(),
    }
}

/// The roles of the images a validated image request hands its adapter, as
/// its preflight reads them: each image's (resolved through `default_role`
/// by now), and the mask litegen draws from a `region` on a row that takes
/// the region as a mask. A row that takes it as a box gets a drawn mask only
/// when the region isn't the vendor's own window, which needs the init
/// image's size, so that one isn't counted.
pub fn image_roles<'a>(schema: &ModelSchema, req: &'a ImageGenerationRequest) -> Vec<&'a str> {
    let mut roles: Vec<&str> = req.base.reference_images.iter().filter_map(|r| r.role.as_deref()).collect();
    let drawn = match schema.params.get("region") {
        Some(ParamSpec::Region(r)) => r.input != crate::capabilities::RegionInput::Box,
        _ => false,
    };
    if req.region.is_some() && drawn && !roles.contains(&"mask") {
        roles.push("mask");
    }
    roles
}

/// The `VideoExtras` a validated video request makes, as the generation hands
/// them to its adapter. `source` is the clip an operation works on, once it is
/// read: the preflight runs before that, without it. A model with no length of
/// its own to ask for makes a clip as long as its source.
pub fn video_extras(schema: &ModelSchema, req: &VideoGenerationRequest, source: Option<crate::providers::VideoSource>) -> crate::providers::VideoExtras {
    let duration_seconds = match &source {
        Some(clip) if !schema.params.contains_key("duration_seconds") => clip.duration_s,
        _ => resolve_duration_seconds(schema, req.duration_seconds),
    };
    crate::providers::VideoExtras {
        source,
        direction: req.direction.clone(),
        time_range: req.time_range,
        replace: req.replace.clone(),
        duration_seconds,
        aspect_ratio: req.aspect_ratio.clone(),
        resolution: req.resolution.clone(),
        fps: req.fps,
        extra: req.base.extra.clone(),
        camera: req.camera.clone(),
        audio: req.audio,
        r#loop: req.r#loop,
    }
}

/// The `Model3dExtras` a validated 3D request makes, as the generation hands
/// them to its adapter, without its `source`, which is read later: the quote
/// and the generation build them here alike.
pub fn model3d_extras(schema: &ModelSchema, req: &Model3dGenerationRequest) -> crate::providers::Model3dExtras {
    crate::providers::Model3dExtras {
        output_formats: schema.resolve_output_formats(req.output_formats.as_deref()),
        texture: req.texture,
        pbr: req.pbr,
        target_polycount: req.target_polycount,
        symmetry: req.symmetry.clone(),
        topology: req.topology.clone(),
        rig: req.rig,
        skeleton: req.skeleton.clone(),
        joint_naming: req.joint_naming.clone(),
        height_m: req.height_m,
        texture_resolution: req.texture_resolution,
        keep_uvs: req.keep_uvs,
        ground: req.ground,
        center: req.center,
        animations: match (req.animations.as_deref(), schema.params.get("animations")) {
            (Some(clips), Some(ParamSpec::AnimationList(spec))) => {
                crate::providers::AnimationClip::resolve(clips, spec)
            }
            _ => Vec::new(),
        },
        fps: req.fps,
        fbx_color_space: req.fbx_color_space,
        fbx_light_units: req.fbx_light_units,
        fbx_encoding: req.fbx_encoding,
        usd_light_units: req.usd_light_units,
        dae_morphs: req.dae_morphs,
        usdz_root: req.usdz_root,
        usd_clips: req.usd_clips,
        format_source: req.format_source,
        output_packages: req.output_packages,
        ktx2_textures: req.ktx2_textures.as_deref().and_then(Model3dKtx2Textures::parse),
        extra: req.base.extra.clone(),
        source: None,
        preflight: None,
    }
}

pub struct ValidatedModel3d {
    pub schema: Arc<ModelSchema>,
    pub request: Model3dGenerationRequest,
    pub dropped: Vec<String>,
    pub ctx: MaterializeContext,
    pub place: Place,
    pub _charged: BodyCharged,
}

impl FromRequest<Arc<AppState>> for ValidatedModel3d {
    type Rejection = ValidationRejection;
    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        // The body, then the slot (see ValidatedImage).
        let (parts, body, place) = body_then_slot(req, state).await?;
        let headers = &parts.headers;
        let (mut json, ctx) = parse_request_and_context(headers, &body, false).await?;
        let (top, nested) = take_unknown_fields(MODEL3D_REQUEST, &mut json);
        let mut req: Model3dGenerationRequest = read_request(json, true, || read_again(headers, &body, MODEL3D_REQUEST, false)).await?;
        let schema = served_model(state, &parts.extensions, &req.base.model).await?;
        require_media_type(&schema, MediaType::Model3d)?;
        let refuse = |e: ValidationError| ValidationRejection(StatusCode::BAD_REQUEST, err_body(&e.code, &e.message, e.param.as_deref(), &schema.id));
        // Unknown fields between the model checks and the params (see ValidatedImage).
        let strict = req.base.strict;
        let mut dropped = check_unknown_fields(&schema, MODEL3D_REQUEST, top, nested, &mut req.base.extra, strict).map_err(refuse)?;
        let out = validate_model3d(&schema, req).map_err(refuse)?;
        dropped.extend(out.dropped);
        Ok(ValidatedModel3d { schema, request: out.request, dropped, ctx, place, _charged: body.charged() })
    }
}

/// A segmentation request checked against its model and its image
/// (PixelGenie L7), ready for the vendor.
pub struct ValidatedSegmentation {
    pub schema: Arc<ModelSchema>,
    pub input: crate::providers::SegmentationInput,
    /// The caller's `metadata`, validated.
    pub metadata: Option<serde_json::Value>,
    /// Fields dropped because `strict` was false (E2), for
    /// `X-Litegen-Dropped-Params`.
    pub dropped: Vec<String>,
    pub place: Place,
    pub _charged: BodyCharged,
}

impl FromRequest<Arc<AppState>> for ValidatedSegmentation {
    type Rejection = ValidationRejection;
    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        // The body, then the slot (see ValidatedImage).
        let (parts, body, place) = body_then_slot(req, state).await?;
        let mut json = body.json(&body.bytes).map_err(|_| at_capacity())??;
        let (top, nested) = take_unknown_fields(SEGMENTATION_REQUEST, &mut json);
        let again = || async {
            let mut json = read_json(&body.bytes).ok()?;
            take_unknown_fields(SEGMENTATION_REQUEST, &mut json);
            Some(json)
        };
        let req: ImageSegmentationRequest = read_request(json, false, again).await?;
        let schema = served_model(state, &parts.extensions, &req.model).await?;
        require_media_type(&schema, MediaType::Image)?;
        let refuse = |e: ValidationError| ValidationRejection(StatusCode::BAD_REQUEST, err_body(&e.code, &e.message, e.param.as_deref(), &schema.id));
        require_task(&schema, ModelTask::Segment).map_err(refuse)?;
        // Unknown fields between the model checks and the prompts (see
        // ValidatedImage). A segmentation request has no `extra` to forward to.
        let dropped = check_unknown_fields(&schema, SEGMENTATION_REQUEST, top, nested, &mut None, req.strict).map_err(refuse)?;
        validate_segmentation(&schema, &req).map_err(refuse)?;
        let unreadable = |why: String| refuse(ValidationError::new("image_unreadable", why, Some("image")));
        let image = crate::util::content::decode_base64(&req.image).map(bytes::Bytes::from).map_err(|e| unreadable(format!("image is not base64: {e}")))?;
        // Its vendor is sent it as text inside a JSON.
        body.room().in_json(image.len()).map_err(|_| at_capacity())?;
        let (memory, sent) = (crate::util::content::picture_memory([&image[..]]), image.clone());
        let (content_type, width, height) = crate::util::blocking::image_work(memory, move || crate::proxy::segmentation::read_image(&sent))
            .await
            .map_err(|e| failed_inside("reading a segmentation image", &e))?
            .map_err(unreadable)?;
        check_segmentation_bounds(&req.prompts, width, height).map_err(refuse)?;
        let max_masks = match schema.params.get("prompts") {
            Some(ParamSpec::SegmentationPrompts(p)) => p.max_masks,
            _ => 1,
        };
        let input = crate::providers::SegmentationInput {
            image,
            content_type: content_type.to_string(),
            width,
            height,
            prompts: req.prompts,
            max_masks,
        };
        Ok(ValidatedSegmentation { schema, input, metadata: req.metadata.filter(|m| !m.is_null()), dropped, place, _charged: body.charged() })
    }
}

/// How many names `X-Litegen-Dropped-Params` lists; the rest are counted.
pub const MAX_DROPPED_NAMES: usize = 32;

/// `X-Litegen-Dropped-Params`: the dropped names, comma-separated, `None`
/// when nothing was dropped. The value stays visible ASCII, which the MCP
/// note and the SDKs need (`to_str()`): a name is listed only when it is 1–64
/// visible ASCII characters with no comma, at most [`MAX_DROPPED_NAMES`] of
/// them, and every other name is counted in a last `+N more` (N2). One
/// unsafe name used to delete the whole header.
pub fn dropped_header(values: &[String]) -> Option<(axum::http::HeaderName, HeaderValue)> {
    if values.is_empty() {
        return None;
    }
    let safe = |name: &str| (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_graphic() && b != b',');
    let mut listed: Vec<&str> = Vec::new();
    let mut more = 0usize;
    for name in values {
        if listed.len() < MAX_DROPPED_NAMES && safe(name) {
            listed.push(name);
        } else {
            more += 1;
        }
    }
    let counted = (more > 0).then(|| format!("+{more} more"));
    let value = listed.into_iter().map(str::to_string).chain(counted).collect::<Vec<_>>().join(",");
    let value = HeaderValue::from_str(&value).expect("visible ASCII names and a count make a header value");
    Some((axum::http::HeaderName::from_static("x-litegen-dropped-params"), value))
}
