//! 3D model (mesh) generation providers.
//!
//! Every provider here is async submit + poll, and returns downloaded bytes so
//! the caller can re-host them on litegen storage (see `Model3dProvider`).
//!
//! # The canonical 3D vocabulary, per vendor
//!
//! A request speaks litegen's vocabulary (`types::Model3dGenerationRequest`,
//! handed to adapters as `providers::Model3dExtras`); each adapter maps it onto
//! its vendor's own field names. A cell is filled only where the vendor's
//! published schema has the field and a test in that adapter asserts the
//! outbound name.
//! A blank cell means the model's catalog entry does not declare the param, so
//! the validator refuses it (strict) or drops it (lax) before an adapter sees it.
//!
//! | litegen            | `fal/hyper3d-rodin`             | `fal/trellis` | `fal/hunyuan3d-v2` | `mock/*`        |
//! |--------------------|---------------------------------|---------------|--------------------|-----------------|
//! | `prompt`           | `prompt` (≤ 1024 chars)         | —             | —                  | tints the mesh  |
//! | `init` image(s)    | `input_image_urls[]` (≤ 5)      | `image_url`   | `input_image_url`  | accepted        |
//! | `output_formats`   | `geometry_file_format` (1/job)  | — (glb only)  | — (glb only)       | glb, obj, stl   |
//! | `seed`             | `seed` (0..=65535)              | `seed`        | `seed`             | —               |
//! | `pbr`              | `material` = `PBR` \| `Shaded`  | —             | —                  | accepted        |
//! | `texture`          | —                               | —             | `textured_mesh`    | accepted        |
//! | `target_polycount`, `topology`, `symmetry`, `rig` | — | —          | —                  | accepted        |
//!
//! fal's other mesh models are tabled in `fal.rs` (`resolve_spec`), field by
//! field; Meshy's and Tripo's in the documents at the top of their adapters.
//!
//! Runway's resold mesh models (`runway/…`), one GLB a job each:
//!
//! | litegen            | `trellis_2`      | `tripo3d_h3_1`, `tripo3d_h3_5`          | `hunyuan_3d_3_1_pro`                    |
//! |--------------------|------------------|-----------------------------------------|-----------------------------------------|
//! | `prompt`           | —                | `promptText` (text-to-mesh)             | `promptText` (text-to-mesh)             |
//! | `init`, `view-*`   | `imageUri` (one) | `referenceImages[]`, sides in `type` (≤ 4) | `referenceImages[]`, sides in `type` (≤ 8) |
//! | `texture`, `pbr`   | —                | `texture`, `pbr`                        | `generateType`, `enablePbr`             |
//! | `target_polycount` | —                | `faceLimit`                             | `faceCount`                             |
//! | `seed`             | `seed`           | `modelSeed`                             | —                                       |
//!
//! Tencent's own on TokenHub (`tokenhub/…`), a GLB from every job:
//!
//! | litegen              | `hy-3d-3.6`, `hy-3d-3.6-flash`                        | `hy-3d-polygen-image-3.0`, `hy-3d-polygen-flash-image-3.0` |
//! |----------------------|-------------------------------------------------------|-------------------------------------------------------------|
//! | `prompt`             | `prompt` (without images)                             | —                                                           |
//! | `init`               | `image_url`, or `image_base64` for an upload          | `image_url`                                                 |
//! | `view-*`             | `multi_view_images[]`, sides in `view_type`; 3.6's front is `image_url` | —                                         |
//! | `texture`, `pbr`     | `generate_type` = `Normal` \| `Geometry`, `enable_pbr` | —                                                           |
//! | `texture_resolution` | `tex_res`                                             | —                                                           |
//! | `target_polycount`   | `face_count`                                          | `num_of_faces`                                              |
//! | `topology`           | —                                                     | `polygon_type`                                              |
//! | `output_formats`     | glb, plus one of Tencent's own in `result_format`     | glb, fbx and obj from every job                             |
//!
//! Operations take a mesh instead of a prompt (3D doc §3A, §3B):
//!
//! | litegen          | `tripo/rig`                            | `fal/meshy-rig`                     | `mock/rig-3d`    |
//! |------------------|----------------------------------------|-------------------------------------|------------------|
//! | `source_model`   | `input`: its task id, or a `file_token` | `model_url` (glb as a `data:` URI)  | any glb          |
//! | `skeleton`       | `rig_type` (`humanoid` → `biped`)      | —                                   | `humanoid` only  |
//! | `joint_naming`   | `spec` (humanoid rigs only)            | —                                   | `vrm` renames    |
//! | `height_m`       | —                                      | `height_meters`                     | scales the rig   |
//! | `output_formats` | `out_format` (glb \| fbx, 1/job)       | glb, plus Meshy's fbx when promised | glb              |
//! | preflight        | `rig-check` (free) → 422 `not_riggable` | —                                   | flat → `not_riggable` |
//!
//! | litegen          | `tripo/animate`                        | `meshy/rig`, `meshy/animate`        | `mock/animate-3d` |
//! |------------------|----------------------------------------|-------------------------------------|-------------------|
//! | `source_model`   | `input` = its rig's task id only       | rig: `input_task_id` or `model_url` (`data:`); animate: `rig_task_id` only | rigged glb |
//! | `animations`     | `animations` (preset ids, ≤ 5)          | `action_ids` (library ids, ≤ 10, no repeats) | one clip per entry |
//! | `in_place`       | `animate_in_place` when every clip asks | — (litegen holds the clip)          | natively when every clip asks |
//! | `fps`            | — (litegen keys the clips)              | `post_process: change_fps` (24/25/30/60, fbx) | keys at `fps` |
//! | `skeleton`, `height_m` | —                                | rig: `animation_type` (a biped on `skeleton_template: meshyrig`), `height_meters` | — |
//!
//! A remesh builds the source's surface anew, and a split takes it apart (§3F):
//!
//! | litegen                         | `meshy/remesh`                                                      | `fal/hyper3d-lowpoly-remesh`                         | `fal/hi3d-split`, `fal/hi3d-character-split` |
//! |---------------------------------|---------------------------------------------------------------------|------------------------------------------------------|----------------------------------------------|
//! | `source_model`                  | `input_task_id` or `model_url` (`data:`)                            | `model_url` (`data:`)                                | `mesh_url` (`data:`)                         |
//! | `target_polycount`              | `target_polycount`                                                  | `face_count`                                         | —                                            |
//! | `topology`                      | `topology`                                                          | `mesh_mode` = `Raw` \| `Quad`                        | —                                            |
//! | `texture`, `texture_resolution` | —                                                                   | `transfer_texture`, `resolution` = `Basic` \| `High` | —                                            |
//! | `output_formats`                | `target_formats`: glb, plus Meshy's own fbx, usdz, and obj of quads | `geometry_file_format` (1/job)                       | `export_format` = `glb`                      |
//!
//! `output_formats` is the one param that is a promise rather than a hint:
//! adapters ask the vendor for ONE container, and litegen derives the rest
//! locally (`proxy::model3d_convert`). A vendor's own format field matters for
//! what litegen cannot derive, and for `prefers_vendor_native` containers
//! (fbx, usdz) whose vendor exports carry more than a conversion would,
//! unless the request's `format_source: glb` has them made from the glb
//! (`asks_vendor_for`).
//!
//! # Adding a vendor
//!
//! A new `Model3dProvider` is a module here, an arm in `proxy::registry`'s
//! `build_model3d_provider` (and `MODEL3D_PROVIDERS`), and its catalog rows in
//! `models/{vendor}.yaml` — each with a `docs_url` and `# @see` lines for the
//! schema and price it was read from. Its tests should prove, against a local
//! mock of the vendor: the outbound field for every canonical param it maps,
//! the auth header, every terminal state including the vendor's failure
//! envelopes, and that a transient poll failure stays retryable.
//!
//! A vendor's FREE check that decides whether the billed call may run
//! (Tripo's `rig-check`) is `Model3dProvider::preflight`: the handler runs it
//! before the submit and answers a refusal 422, billing nothing. A generation
//! is one BILLED call: what a vendor sells as a second step on a result (a
//! rig, an animation) is a generation of its own, made from the first.

pub mod cube;
pub(crate) mod download;
pub mod fal;
pub mod glb;
pub mod humanoid;
pub mod meshy;
pub mod mock;
pub mod runway;
pub mod tokenhub;
pub mod tripo;

use crate::capabilities::{ModelSchema, ParamSpec};

/// A bool param as the request sent it, or else the row's declared default:
/// what a request that leaves it out is quoted at, so what the vendor is asked
/// for in its place (E10), never a default the vendor picks for itself.
pub(crate) fn bool_or_default(model: &ModelSchema, param: &str, sent: Option<bool>) -> Option<bool> {
    sent.or(match model.params.get(param) {
        Some(ParamSpec::Bool(s)) => s.default,
        _ => None,
    })
}

/// [`bool_or_default`] for a whole-number param.
pub(crate) fn int_or_default(model: &ModelSchema, param: &str, sent: Option<u32>) -> Option<u32> {
    sent.or(match model.params.get(param) {
        Some(ParamSpec::Int(s)) => s.default.and_then(|d| u32::try_from(d).ok()),
        _ => None,
    })
}

/// [`bool_or_default`] for a decimal param.
pub(crate) fn float_or_default(model: &ModelSchema, param: &str, sent: Option<f64>) -> Option<f64> {
    sent.or(match model.params.get(param) {
        Some(ParamSpec::Float(s)) => s.default,
        _ => None,
    })
}
