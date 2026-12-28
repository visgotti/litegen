//! What a request is told that its model won't take: one function for each kind of refusal, so that each always says the
//! same, and with it what the model does take. The next request can be right then, without another one to find out how.

use std::fmt::Display;

use super::validator::{litegen_params, ValidationError};
use crate::api::openapi::request_fields;
use crate::capabilities::{MediaType, ModelSchema, RefInputSpec, SizeSpec};
use crate::util::words::listed;

/// A param, and what `GET /v1/models?supports=` calls the models that have it: where the listing says which do.
pub(crate) const FOUND_BY: [(&str, &str); 20] = [
    ("animations", "animation"),
    ("audio", "audio_toggle"),
    ("background", "transparent_background"),
    ("camera", "fixed_camera"),
    ("expand", "expand"),
    ("joint_naming", "joint_naming"),
    ("keep_uvs", "keep_uvs"),
    ("layout", "layout"),
    ("loop", "loop"),
    ("mask_grow_px", "mask_grow"),
    ("mask_prompt", "mask_prompt"),
    ("palette", "palette"),
    ("pbr", "pbr"),
    ("region", "region_edit"),
    ("rig", "rig"),
    ("skeleton", "skeleton"),
    ("source_model", "source_model"),
    ("source_video", "source_video"),
    ("texture", "texture"),
    ("time_range", "time_range"),
];

/// Where to find a model with `capability`. `do_so` ends the sentence.
fn found_by(capability: &str, do_so: &str) -> String {
    format!(". GET /v1/models?supports={capability} lists the models that {do_so}")
}

/// A param the model hasn't: which ones it has.
pub(super) fn not_taken(schema: &ModelSchema, param: &str) -> ValidationError {
    let ours = litegen_params(schema);
    let mut has: Vec<&String> = schema.params.keys().chain(ours.keys()).collect();
    has.sort_unstable();
    let has = match has[..] {
        [] => ", nor any other param".to_string(),
        [only] => format!(". Its only param is {only}"),
        _ => format!(". Its params are {}", listed(&has, "and")),
    };
    let found = FOUND_BY.iter().find(|(name, _)| *name == param).map(|(_, capability)| found_by(capability, "take it")).unwrap_or_default();
    ValidationError::new("param_unsupported", format!("'{}' takes no `{param}`{has}{found}", schema.id), Some(param))
}

/// A key of `extra` that the model's vendor isn't sent, and `why`, where there is more to say than which ones it is.
pub(super) fn no_such_extra(schema: &ModelSchema, key: &str, why: Option<String>) -> ValidationError {
    let key = super::validator::shown(key);
    let why = why.unwrap_or_else(|| match &schema.extra_allowlist[..] {
        [] => "it takes nothing there".to_string(),
        keys => format!("it takes {}", listed(keys, "and")),
    });
    ValidationError::new("extra_key_unsupported", format!("'{}' takes no `{key}` in `extra`: {why}", schema.id), Some(&format!("extra.{key}")))
}

/// A number outside of what the model `takes` ([`crate::util::words::range`]).
pub(super) fn out_of_range(schema: &ModelSchema, param: &str, sent: impl Display, takes: String) -> ValidationError {
    ValidationError::new("param_out_of_range", format!("{param} {sent} is out of range: '{}' takes {takes}", schema.id), Some(param))
}

/// A value that is none of those the model has. `what` is the param, or what one of them is called.
pub(super) fn not_listed(schema: &ModelSchema, param: &str, what: &str, sent: impl Display, takes: impl IntoIterator<Item = impl Display>) -> ValidationError {
    ValidationError::new("param_enum_mismatch", format!("'{}' takes no {what} {sent}: it takes {}", schema.id, listed(takes, "or")), Some(param))
}

/// A text that is shorter or longer than its model takes.
pub(super) fn bad_length(schema: &ModelSchema, code: &str, param: &str, characters: usize, takes: String) -> ValidationError {
    ValidationError::new(code, format!("{param} has {characters} characters: '{}' takes {takes}", schema.id), Some(param))
}

/// A text, or a JSON, that is longer than litegen takes for any model. `measured` is how long, and in what.
pub(super) fn too_long(param: &str, measured: impl Display, most: usize) -> ValidationError {
    ValidationError::new("param_too_long", format!("{param} has {measured}: litegen takes at most {most}"), Some(param))
}

/// A size that isn't one, or that the model doesn't make.
pub(super) fn bad_size(schema: &ModelSchema, param: &str, sent: &str, spec: &SizeSpec) -> ValidationError {
    let code = match spec {
        SizeSpec::Enum(_) => "param_enum_mismatch",
        SizeSpec::Freeform(_) => "param_out_of_range",
    };
    let message = match super::validator::parse_size(sent).map(|(w, h)| (w, h, spec.makes(w, h))) {
        Some((w, h, Err(why))) => format!("'{}' makes no {w}x{h} image: {why}", schema.id),
        _ => {
            return ValidationError::new(
                "param_enum_mismatch",
                format!(
                    "{param} '{}' is no width and height in pixels, as in 1024x1024: '{}' makes {}",
                    super::validator::shown(sent),
                    schema.id,
                    spec.sizes()
                ),
                Some(param),
            )
        }
    };
    ValidationError::new(code, message, Some(param))
}

fn about_images(code: &str, message: String) -> ValidationError {
    ValidationError::new(code, message, Some("reference_images"))
}

/// Reference images on a model that takes none.
pub(super) fn no_images(schema: &ModelSchema) -> ValidationError {
    let takes_some = match schema.media_type {
        MediaType::Image => "image_to_image",
        MediaType::Video => "image_to_video",
        MediaType::Model3d => "image_to_3d",
    };
    about_images("ref_role_unknown", format!("'{}' takes no reference images{}", schema.id, found_by(takes_some, "do")))
}

/// The roles a model has for its images, as a sentence names them.
fn roles(taken: &RefInputSpec) -> String {
    listed(taken.roles.keys().map(|role| format!("`{role}`")), "or")
}

/// An image in a role that the model hasn't.
pub(super) fn no_such_role(schema: &ModelSchema, taken: &RefInputSpec, role: &str) -> ValidationError {
    let found = match role {
        "mask" => found_by("inpainting", "do"),
        "first_frame" | "last_frame" => found_by(role, "do"),
        "keyframe" => found_by("keyframes", "do"),
        _ => String::new(),
    };
    about_images("ref_role_unknown", format!("'{}' takes no image as `{}`: it takes them as {}{found}", schema.id, super::validator::shown(role), roles(taken)))
}

/// An image that doesn't say what it is for, on a model that takes that for nothing.
pub(super) fn no_role(schema: &ModelSchema, taken: &RefInputSpec) -> ValidationError {
    about_images("ref_role_unknown", format!("each reference image says what it is for: '{}' takes them with the `role` {}", schema.id, roles(taken)))
}

/// More or fewer images than the model `takes`: in one `role`, or all of them.
pub(super) fn bad_count(schema: &ModelSchema, role: Option<&str>, sent: u32, takes: String) -> ValidationError {
    let taken = format!("'{}' takes {takes}", schema.id);
    match role {
        Some(role) => about_images("ref_role_count_out_of_range", format!("{sent} {} as `{role}`: {taken}", if sent == 1 { "image" } else { "images" })),
        None => about_images("ref_total_exceeded", format!("{sent} reference images: {taken}")),
    }
}

/// No image in a role that the model needs one in.
pub(super) fn image_needed(schema: &ModelSchema, role: &str) -> ValidationError {
    about_images("ref_role_required", format!("'{}' needs an image as `{role}`: {}", schema.id, image_as(role)))
}

/// How an image is sent in a role.
fn image_as(role: &str) -> String {
    format!(r#"send it in `reference_images`, as {{"type": "url", "value": "https://…", "role": "{role}"}}"#)
}

/// litegen's fields by the names that OpenAI, fal and Replicate have for them.
const OTHER_NAMES: [(&str, &[&str]); 15] = [
    ("aspect_ratio", &["ratio"]),
    ("audio", &["generate_audio", "enable_audio", "with_audio", "sound"]),
    ("duration_seconds", &["duration", "duration_s", "length", "seconds", "video_length"]),
    ("fps", &["frame_rate", "framerate", "frames_per_second"]),
    ("guidance_scale", &["cfg", "cfg_scale", "guidance"]),
    ("n", &["batch_size", "image_count", "num_images", "num_outputs", "num_samples", "num_videos", "number_of_images"]),
    ("output_formats", &["format", "formats"]),
    ("output_format", &["format", "image_format"]),
    ("prompt", &["input", "text"]),
    ("size", &["dimensions", "image_size"]),
    ("steps", &["inference_steps", "num_inference_steps", "num_steps"]),
    ("strength", &["denoising_strength", "image_strength", "prompt_strength"]),
    ("symmetry", &["symmetry_mode"]),
    ("target_polycount", &["face_count", "face_limit", "faces", "poly_count", "polycount"]),
    ("texture_resolution", &["texture_size"]),
];

/// The names those have for an image, by what it is for: the role it has here.
const IMAGES: [(&str, &[&str]); 3] = [
    ("mask", &["mask", "mask_image", "mask_image_url", "mask_url"]),
    ("first_frame", &["first_frame", "first_frame_image", "first_frame_url", "start_frame", "start_image", "start_image_url"]),
    (
        "last_frame",
        &["end_frame", "end_image", "end_image_url", "image_tail", "last_frame", "last_frame_image", "last_frame_url", "tail_image", "tail_image_url"],
    ),
];
const AN_IMAGE: [&str; 11] = [
    "image",
    "image_url",
    "image_urls",
    "images",
    "init_image",
    "init_image_url",
    "input_image",
    "input_images",
    "input_reference",
    "reference_image",
    "reference_image_url",
];

/// Where a field that this request hasn't, by its name in another API, goes in one for `schema`'s model: the words that
/// follow the field's name. `None` where litegen has nothing like it here.
pub(super) fn home_of(schema: &ModelSchema, request: &str, field: &str) -> Option<String> {
    let has = |name: &str| request_fields(request).contains(name);
    let own = super::validator::snake_case(field);
    if own != field && has(&own) {
        return Some(format!("send it as `{own}`"));
    }
    let field = own.as_str();
    if has("reference_images") {
        let starts = match schema.media_type {
            MediaType::Video if !schema.ref_inputs.as_ref().is_some_and(|taken| taken.roles.contains_key("init")) => "first_frame",
            _ => "init",
        };
        let role = IMAGES.iter().find(|(_, names)| names.contains(&field)).map(|(role, _)| *role).or_else(|| AN_IMAGE.contains(&field).then_some(starts));
        if let Some(role) = role {
            return Some(image_as(role));
        }
    }
    if let Some((name, _)) = OTHER_NAMES.iter().find(|(name, others)| others.contains(&field) && has(name)) {
        let list = if *name == "output_formats" { ", a list" } else { "" };
        return Some(format!("send it as `{name}`{list}"));
    }
    let source = |name: &str, format: &str| format!(r#"send it as `{name}`, as {{"type": "url", "value": "https://…", "format": "{format}"}}"#);
    Some(match field {
        "width" | "height" if has("size") => r#"send `size`, as in "1024x1024""#.to_string(),
        "size" | "width" | "height" if has("resolution") => "send `aspect_ratio` and `resolution`".to_string(),
        "input_video" | "video" | "video_url" if has("source_video") => source("source_video", "mp4"),
        "input_model" | "mesh_url" | "model_url" if has("source_model") => source("source_model", "glb"),
        "callback" | "callback_url" | "notify_url" | "webhook" | "webhook_url" => "set `webhook_url` on the API key instead".to_string(),
        "customer" | "customer_id" | "end_user" | "end_user_id" | "user" | "user_id" => "send it as the header X-Litegen-End-User".to_string(),
        "tag" | "tags" => "send them as the header X-Litegen-Tags".to_string(),
        "idempotency_key" => "send it as the header Idempotency-Key".to_string(),
        _ => return None,
    })
}
