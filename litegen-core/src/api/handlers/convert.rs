//! Standalone mesh conversion: [`crate::mesh`] as a utility, with no generation.
//!
//! The generation path already converts. When a vendor returns only GLB,
//! delivery (`proxy::model3d_deliver`) derives the other containers the
//! caller asked for.
//! These endpoints expose the same converter on its own, for a mesh the caller
//! already has: one from an earlier generation, or one that never came from
//! litegen. No provider is called, no generation row is written and nothing is
//! billed.
//!
//! The body is untrusted and goes straight into the mesh parsers, so the
//! handler takes a conversion slot (its own pool, never a generation's) before
//! the body is buffered, caps the body's size and how long it may take to
//! arrive, and parses on a blocking thread.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use tokio::sync::Semaphore;

use crate::api::errors::error;
use crate::api::middleware::body::{BodyBudget, BodyError, Buffered};
use crate::api::middleware::validator::err_body;
use crate::api::middleware::AppState;
use crate::api::paced;
use crate::mesh::{self, MeshError, MeshFormat};
use crate::proxy::model3d_convert::{derivable_formats, read_sent};
use crate::proxy::model3d_source::max_mesh_bytes;
use crate::types::ErrorResponse;
use crate::util::heavy;
use crate::api::extract::ApiQuery;

/// The query parameters the converter takes. Anything else is refused, so a
/// caller learns an option does not exist rather than having it ignored.
const PARAMS: [&str; 15] = [
    "from", "to", "units", "up", "from_units", "from_up", "fbx_color_space", "package", "ktx2_textures", "fbx_light_units", "usd_light_units", "dae_morphs", "usdz_root",
    "usd_clips", "fbx_encoding",
];

/// Containers with no units or up axis of their own, whose numbers mean what
/// the caller says they mean: `units`/`up` (writing) and
/// `from_units`/`from_up` (reading) apply to these alone.
const UNITLESS: [MeshFormat; 3] = [MeshFormat::Stl, MeshFormat::Obj, MeshFormat::Ply];

/// A parsed request: the containers, and the frame (metres per unit, +Z up)
/// to read the input as and to write the output in, when not glTF's.
#[derive(Clone, Copy)]
struct ConvertQuery {
    from: MeshFormat,
    to: MeshFormat,
    read_as: Option<(f64, bool)>,
    write_as: Option<(f64, bool)>,
    /// How FBX material and light colours are stored, at whichever end is FBX.
    fbx_colors: mesh::FbxColorSpace,
    /// The units FBX light strengths are stored in, at whichever end is FBX.
    fbx_light_units: mesh::LightUnits,
    /// Whether the FBX written is binary or text, when `to` is fbx.
    fbx_encoding: mesh::FbxEncoding,
    /// The units USD light strengths are stored in, at whichever end is usdz,
    /// usda or usdc.
    usd_light_units: mesh::LightUnits,
    /// How a Collada file's morph targets are written, when `to` is dae.
    dae_morphs: mesh::DaeMorphs,
    /// What the root layer of the usdz written is, when `to` is usdz.
    usdz_root: mesh::UsdzRoot,
    /// Which clips the USD file written holds, when `to` is usda, usdc or
    /// usdz; `None` is the container's default.
    usd_clips: Option<mesh::UsdClips>,
    package: Packaging,
    ktx2_textures: Ktx2Textures,
}

/// What the converter does with a KTX2 (Basis Universal) texture
/// (`ktx2_textures`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, utoipa::ToSchema)]
#[schema(rename_all = "snake_case")]
enum Ktx2Textures {
    /// PNG in every container: the default.
    Png,
    /// A glb or gltf keeps the KTX2 through `KHR_texture_basisu`; any other
    /// container gets PNG.
    Keep,
}

/// What the converter answers with (`package`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, utoipa::ToSchema)]
#[schema(rename_all = "snake_case")]
enum Packaging {
    /// The converted file alone, as one download: the default.
    File,
    /// A zip of the converted file and the sidecars it references.
    Zip,
}

/// How long an upload may take. A slow client must not hold a conversion
/// slot open indefinitely.
const BODY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Conversions in flight at once, process-wide. CPU-bound work on untrusted
/// bytes has slots of its own: taking the generation endpoints'
/// (`AppState::in_flight`, shared by every tenant) let unbilled uploads answer
/// every tenant's generations with 503. For the same reason a generation's
/// source mesh is read in others (`submit::sources`).
///
/// A slot is taken once the upload has arrived (the uploads still arriving are
/// bounded by [`conversion_budget`]) and is free again once the file is
/// converted: whoever downloads it slowly keeps no place in the converter, but
/// room for that file ([`converted_budget`]), which is taken with the slot, so
/// that nothing is made that can't be handed on. While it converts, it also has a
/// share of the memory that all heavy work takes turns in ([`mesh_work`]).
fn conversion_slots() -> Arc<Semaphore> {
    static SLOTS: std::sync::OnceLock<Arc<Semaphore>> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| Arc::new(Semaphore::new(slot_count()))).clone()
}

/// How many conversions run at once: one per core, 2 to 8. What doesn't fit
/// into the memory beside the others waits for that in its slot
/// ([`mesh_work`]).
pub(in crate::api::handlers) fn slot_count() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8)
}

/// How long a mesh waits for the memory it takes: the work before it takes
/// seconds.
pub(in crate::api::handlers) const MEMORY_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// Read and convert a 3D file of `len` bytes on a blocking thread, in the memory
/// it takes: `work` is told how much it has, and an error says how much it
/// needed. It begins with 64 MiB, for what a file's size says nothing of (a
/// texture's pixels, the writer's own tables), and 13 bytes for each of the
/// file's, which is what the largest were measured to take.
pub(in crate::api::handlers) async fn mesh_work<T: Send + 'static, E: Send + 'static>(
    len: usize,
    needed: fn(&E) -> Option<usize>,
    work: impl Fn(Option<usize>) -> Result<T, E> + Send + Sync + 'static,
) -> Result<Result<T, E>, heavy::NotDone> {
    let first = (64 << 20) + (len as u64).saturating_mul(mesh::CONVERSION_TIMES_INPUT as u64);
    heavy::in_shares(first, MEMORY_WAIT, needed, work).await
}

/// A mesh file as raw bytes, for the spec only: the handler reads the `Body`
/// directly. Without this, `Vec<u8>` documents as an array of integers and the
/// SDK generators type the upload as `number[]`.
#[derive(utoipa::ToSchema)]
#[schema(value_type = String, format = Binary)]
#[allow(dead_code)]
pub struct MeshFileBytes(Vec<u8>);

/// What the converter can do, for a client to check before uploading.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct Model3dConvertFormats {
    /// Containers accepted as both `from` and `to`. Every pair converts, in
    /// both directions. Today every `Model3dFormat`; it follows litegen's
    /// converter, so read it rather than hardcoding it.
    #[schema(value_type = Vec<crate::types::Model3dFormat>)]
    pub formats: Vec<String>,
    /// Largest request body accepted, in bytes. Larger bodies get `413`. Less
    /// than 128 MiB where litegen runs with little memory.
    pub max_input_bytes: u64,
}

/// GET /v1/utils/models3d/formats — Containers the standalone converter reads and writes.
#[utoipa::path(
    get,
    path = "/v1/utils/models3d/formats",
    responses(
        (status = 200, description = "Supported containers and the input size cap", body = Model3dConvertFormats),
    ),
    tag = "Utilities"
)]
pub async fn list_model3d_convert_formats() -> Json<Model3dConvertFormats> {
    Json(Model3dConvertFormats {
        formats: derivable_formats(),
        max_input_bytes: max_mesh_bytes(),
    })
}

/// POST /v1/utils/models3d/convert — Convert a mesh between containers without generating anything.
///
/// The body is the raw file, or a zip of it and the files it names: an OBJ's
/// `.mtl` and textures, a `.gltf`'s `.bin` and images, any model's textures.
/// So a model of several files keeps them all, and what `package=zip` writes
/// can be sent back. The response is the converted file, with the
/// target's `Content-Type`. Whatever the target container can hold survives
/// (materials, textures, skins, animation); what it cannot is dropped and
/// named in `X-Litegen-Conversion-Losses`. WebP and KTX2 (Basis Universal)
/// textures are re-encoded as PNG, as generations deliver them, so no
/// container drops them and, by default, no glTF requires
/// `EXT_texture_webp` or `KHR_texture_basisu` (`ktx2_textures=keep` leaves a
/// KTX2 in a glb or gltf, which then requires `KHR_texture_basisu`). By
/// default the output is one file: OBJ carries its materials as vertex
/// colours, and Collada, USDA and USDC leave textures out (named as losses).
/// `package=zip` answers with a zip of the file and its sidecars instead,
/// which keeps them. A USD file (`.usda`, `.usdc`, or a `.usd` holding either)
/// is read with `from=usda` or `from=usdc`, whichever encoding it is in.
///
/// Live: `curl --data-binary @fox.glb "https://app.litegen.ai/api/v1/utils/models3d/convert?from=glb&to=obj" -H "Authorization: Bearer sk_live_..." -o fox.obj`
#[utoipa::path(
    post,
    path = "/v1/utils/models3d/convert",
    params(
        ("from" = crate::types::Model3dFormat, Query, description = "Container the request body is in, or the model's when the body is a zip of a model and the files it names. Must be one of `GET /v1/utils/models3d/formats`. `usda` and `usdc` each read either USD encoding, text or a binary crate (`.usdc`, or a `.usd` holding either)."),
        ("to" = crate::types::Model3dFormat, Query, description = "Container to convert to. Must be one of `GET /v1/utils/models3d/formats`."),
        ("units" = Option<String>, Query, description = "Only when `to` is `stl`, `obj` or `ply`, which carry no units: the unit the written numbers are in, `m` (the default), `cm`, `mm`, `in` or `ft`. Slicers read STL as millimetres."),
        ("up" = Option<String>, Query, description = "Only when `to` is `stl`, `obj` or `ply`: the written up axis, `y` (the default, glTF's) or `z` (slicers, CAD, Blender), turning +Y up to +Z up and the front (+Z) to -Y."),
        ("from_units" = Option<String>, Query, description = "Only when `from` is `stl`, `obj` or `ply`: the unit the body's numbers are in, as `units`. Default `m`."),
        ("from_up" = Option<String>, Query, description = "Only when `from` is `stl`, `obj` or `ply`: the body's up axis, `y` (the default) or `z`."),
        ("fbx_color_space" = Option<String>, Query, description = "Only when `from` or `to` is `fbx`: how FBX material and light colours are stored, at that end. `srgb` (the default; three.js reads them so) or `linear` (Blender, ufbx and assimp read both so, and Unity and Unreal material colours). Vertex colours are sRGB either way."),
        ("package" = inline(Option<Packaging>), Query, description = "`file` (the default) answers with the converted file alone; `zip` answers with a zip (`application/zip`, `model.<to>.zip`) of the file and the sidecars it references (an OBJ's `.mtl` and `textures/`, Collada's, USDA's and USDC's `textures/`, a `.gltf`'s `.bin` and images), at the paths it names them by, the file first. Unzipped, the folder opens as it is: an OBJ keeps its materials, Collada, USDA and USDC keep their textures, and the losses header is judged against the package. A single-file container (glb, fbx, stl, ply, 3mf, usdz) zips to one entry, the `file` answer byte for byte."),
        ("ktx2_textures" = inline(Option<Ktx2Textures>), Query, description = "`png` (the default) re-encodes every KTX2 (Basis Universal) texture as PNG, as WebP is, so no container drops it and no glTF requires `KHR_texture_basisu`: ETC1S, UASTC and uncompressed RGBA8 KTX2 files decode, and the PNG holds the values the KTX2 stores, with no colour conversion. A KTX2 that cannot be decoded, or that would pass the 64 MiB texture budget, is left out and named as an `image_formats` loss. `keep` leaves the KTX2 as it is, byte for byte, when `to` is `glb` or `gltf`, referenced through `KHR_texture_basisu`, which the file then requires, so a reader with no KTX2 support may refuse it: it suits viewers that upload KTX2 to the GPU (three.js with KTX2Loader, Babylon.js, Godot). Every other `to` gets PNG whichever you choose."),
        ("fbx_light_units" = Option<String>, Query, description = "Only when `from` or `to` is `fbx`: the units FBX light strengths are stored in, at that end. `photometric` (the default) is the scene's own, glTF's: `Intensity` is 100 × the candela (point and spot lights) or lux (directional lights), which three.js's FBXLoader and ufbx read back. `blender` stores 100 × the `energy` Blender's own glTF importer gives the same scene's glTF light (a point or spot light's candela × 4π / 683 W, a directional light's lux / 683 W/m²), so the light opens in Blender as bright as the glTF does, and reads a light Blender wrote as the glTF light whose Blender glTF import gives that `energy`. Colour, cones and range are the same either way. The option applies at whichever end is fbx, so `from=fbx&to=fbx` with `blender` reads Blender's units and writes them back, a no-op: to move a Blender file to `photometric`, convert twice (fbx to glb with `blender`, then glb to fbx)."),
        ("fbx_encoding" = Option<String>, Query, description = "Only when `to` is `fbx`: whether the FBX is `binary` (the default), which everything that reads FBX reads, or `ascii`, its text form, for a person or a `diff` to read. Both are FBX 7.4 and hold the same scene, textures included. The Autodesk SDK (Maya, 3ds Max, MotionBuilder, Unity, Unreal), Godot, assimp, three.js and Blender's importer since 4.5 read the text; Blender's older importer refuses it. It is mostly one and a half to three times as large. An FBX that is read may be either."),
        ("usd_light_units" = Option<String>, Query, description = "Only when `from` or `to` is `usdz`, `usda` or `usdc`: the units USD light strengths are stored in, at that end. `photometric` (the default) is UsdLux's own, by the schema: a point or spot light is a normalised `SphereLight` of 4 × the candela, a directional light a normalised `DistantLight` of the lux (Storm, usdview's renderer, agrees on the sun and draws such a sphere 4× brighter). `blender` writes the UsdLux values Blender's USD exporter writes for the `energy` Blender's own glTF importer gives the same scene's glTF light (a point or spot light's candela × 4π / 683 W, a directional light's lux / 683 W/m²), so the light opens in Blender as bright as the glTF does, and reads a light prim without litegen's `customData` (every one Blender wrote) as the glTF light whose Blender glTF import gives that `energy`. A file litegen wrote also carries its exact strengths in `customData`, which litegen reads in preference to the UsdLux values under either choice. The option applies at whichever end is usdz, usda or usdc: `from=usdz&to=usdz` with `blender` keeps the strengths of a file in Blender's units, and rewrites those of a file litegen wrote in Blender's units, its `customData` keeping the exact values. To move a Blender file to `photometric`, convert twice (usdz to glb with `blender`, then glb to usdz)."),
        ("dae_morphs" = Option<String>, Query, description = "Only when `to` is `dae`: how Collada's morph targets (blend shapes) are written. `bake` (the default) applies the targets at each node's weights and drops their weight animation, which every Collada reader opens. `keep` writes them as `<morph>` controllers with their weight animation, which SceneKit (and so Xcode) and Godot read, while three.js's ColladaLoader and assimp refuse the whole file, so choose it only for a reader that opens controllers."),
        ("usdz_root" = Option<String>, Query, description = "Only when `to` is `usdz`: what the package's root layer, its first entry, is. `usda` (the default) is USDA text, which `usdchecker --arkit` accepts (the rule demanding a crate was removed in OpenUSD 24.03) and which `<model-viewer>` hands to AR Quick Look as it is. `usdc` is the binary crate, as Apple's own packagers write it: the package is `model.usdc` and its textures, every entry stored and 64-byte aligned either way. The two read back as one scene."),
        ("usd_clips" = Option<String>, Query, description = "Only when `to` is `usda`, `usdc` or `usdz`: which animation clips the USD file holds. `all` keeps every clip as an alternative, a variant set `Animation` on the default prim with one variant per clip, the first selected, so a reader that composes variants can switch between them and one that does not plays the first. Every clip's skeletal and blend-shape animation is kept; rigid (node) motion is the first clip's only, the other clips' is named in the losses, and a scene whose clips are all rigid writes as `first`. `first` keeps the first clip alone. The default is `all` for `usda` and `usdc`, `first` for `usdz` until AR Quick Look's behaviour with variants is checked on a device."),
    ),
    request_body(content = inline(MeshFileBytes), content_type = "application/octet-stream", description = "The mesh file, raw, or a zip of it and the files it names (materials, buffers, textures). Any Content-Type is accepted; `from` decides how it is read. In a zip the model is the file of the `from` container, the one nearest to the top where there are several. The others are found by the paths the model has for them, from its own folder or the top of the zip, in either case, and else by file name alone where one file has that name. What the model names may come to 128 MiB unpacked, itself included; what it doesn't name isn't read."),
    responses(
        (status = 200, description = "The converted file, with the target container's Content-Type (e.g. model/obj); with `package=zip`, a zip of it and its sidecars (`application/zip`)", content((inline(MeshFileBytes) = "application/octet-stream"), (inline(MeshFileBytes) = "application/zip")),
            headers(("X-Litegen-Conversion-Warnings" = String, description = "What reading the input itself dropped or approximated, in prose, joined by `; `: a material library or texture that didn't come with it (send a zip of the model and its files), a glTF extension litegen does not carry (material variants, animation pointers, …), cubic and NURBS curves, a Gaussian splat's extra attributes, an FBX animation layer's Mute or Solo. Non-ASCII characters are replaced by `?`. Absent when the reader had nothing to say."),
                ("X-Litegen-Conversion-Losses" = String, description = "Comma-separated kinds of content in the input that the target container could not hold, in alphabetical order and deduplicated: animation, skins, morph_targets, normals, uvs, vertex_colors, textures, image_formats, materials, alpha, hierarchy, meshes, texture_sampling, texture_transforms, geometry, lights, cameras, points, lines. Judged from what the input actually contains: a mesh with no normals, materials or UVs loses nothing to STL, while one that has them names them. `points` and `lines` name point and line primitives (a point cloud, a wireframe) in a container that has none: STL, 3MF and FBX hold neither, Collada holds no points, and PLY holds points only in a file with no faces or edges. Absent when nothing was lost."))),
        (status = 400, description = "`from` or `to` missing, repeated or not convertible, an unknown parameter, or `units`/`up`/`from_units`/`from_up` for a container that declares its own, or `fbx_color_space` or `fbx_light_units` with no fbx end, or `usd_light_units` with no usdz, usda or usdc end, or `fbx_encoding` when `to` is not fbx, or `dae_morphs` when `to` is not dae, or `usdz_root` when `to` is not usdz, or `usd_clips` when `to` is not usda, usdc or usdz (`param_required`, `param_repeated`, `param_unsupported`, `format_unsupported`); a `units`, `up`, `fbx_color_space`, `fbx_light_units`, `fbx_encoding`, `usd_light_units`, `dae_morphs`, `usdz_root`, `usd_clips`, `package` or `ktx2_textures` value the converter does not take (`param_invalid`); the body is not a `from` file, or a zip with none in it (`format_mismatch`); or the upload broke off (`body_unreadable`)", body = ErrorResponse),
        (status = 408, description = "The upload took longer than 120 s (`body_timeout`)", body = ErrorResponse),
        (status = 413, description = "Body over `max_input_bytes` (`body_too_large`)", body = ErrorResponse),
        (status = 422, description = "The file is `from` but unreadable, past a converter limit, names a buffer that didn't come with it, is a zip in which nothing says which of several is the model, or takes more memory to convert than litegen has for it (`mesh_malformed`, `mesh_unsupported`, `mesh_empty`)", body = ErrorResponse),
        (status = 500, description = "The converter failed on this file: a litegen bug, logged (`conversion_failed`)", body = ErrorResponse),
        (status = 503, description = "All conversion slots are busy, too many uploads are arriving at once, or there is no memory just now for another conversion or for the file it made; retry shortly (`server_at_capacity`, with `Retry-After`). Conversions have slots of their own and never take a generation's; one is taken once the upload has arrived, and is free again once the file is converted", body = ErrorResponse),
    ),
    tag = "Utilities"
)]
pub async fn convert_model3d(
    State(state): State<Arc<AppState>>,
    ApiQuery(pairs): ApiQuery<Vec<(String, String)>>,
    body: Body,
) -> Response {
    convert(&pairs, body, state.router.config.mesh.draco.options()).await
}

/// Convert `body` as `pairs` ask, reading a Draco primitive as `draco` says
/// (the server's `mesh.draco` settings).
async fn convert(pairs: &[(String, String)], body: Body, draco: mesh::DracoOptions) -> Response {
    convert_in(conversion_slots(), converted_budget(), pairs, body, draco).await
}

/// [`convert`], taking its slot from `slots` and the room for the converted
/// file from `converted`.
async fn convert_in(slots: Arc<Semaphore>, converted: &BodyBudget, pairs: &[(String, String)], body: Body, draco: mesh::DracoOptions) -> Response {
    // Cheap checks first, so a bad query never costs a slot or an upload.
    let query = match parse_query(pairs) {
        Ok(q) => q,
        Err(r) => return r,
    };
    let ConvertQuery { from, to, package, .. } = query;

    // With every slot busy, refuse before the upload rather than after it.
    if slots.available_permits() == 0 {
        return BodyError::Busy.into_response();
    }
    // The upload first, charged to the converter's budget as it arrives: a
    // client that uploads slowly holds the bytes it sent, never a slot. The
    // budget bounds the uploads in memory as the slots did.
    let upload = match read_body(body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    // Then the slot, held until the file is converted, and room for what it
    // becomes, as much as came to begin with: others may be downloading theirs
    // still, as slowly as they like, and what is made has to lie somewhere.
    let input_len = upload.bytes.len();
    let (Ok(slot), Ok(mut room)) = (slots.try_acquire_owned(), converted.hold(at_rest(input_len))) else {
        return BodyError::Busy.into_response();
    };

    // CPU-bound on untrusted bytes: off the runtime thread, once the heavy work
    // under way leaves the memory. The slot goes with the work, so a client that
    // disconnects mid-conversion does not free it while the CPU is still busy on
    // its file. So do the upload and its share of the budget, not with the reply.
    let started = std::time::Instant::now();
    // One download either way. As one file, sidecars a target would normally
    // reference (OBJ's .mtl, Collada's images) are embedded or reported as
    // losses instead of silently missing; as a zip, they travel inside it.
    let work = move |memory: Option<usize>| {
        let _held = &slot;
        convert_bytes(&upload.bytes, &query, draco, memory)
    };
    let result = mesh_work(input_len, MeshError::memory_needed, work).await;

    let failed = |detail: &dyn std::fmt::Display| {
        tracing::error!(from = %from, to = %to, input_bytes = input_len, error = %detail, "mesh conversion failed");
        reject(
            StatusCode::INTERNAL_SERVER_ERROR,
            "conversion_failed",
            "the converter failed on this file".into(),
            None,
        )
    };
    let (written, warnings) = match result {
        Ok(Ok(w)) => w,
        Ok(Err(e)) => return mesh_error_response(e.of_all(heavy::in_all()), from),
        Err(heavy::NotDone::NoRoom) => return BodyError::Busy.into_response(),
        Err(heavy::NotDone::Broke(e)) => return failed(&e),
    };
    let losses = loss_kinds(&written.losses);
    let Some(out) = written.package.files.into_iter().next() else {
        return failed(&"converter returned an empty package");
    };

    tracing::info!(
        from = %from,
        to = %to,
        input_bytes = input_len,
        output_bytes = out.bytes.len(),
        zip = package == Packaging::Zip,
        losses = %losses,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "converted mesh",
    );

    let (content_type, filename) = match package {
        Packaging::File => (crate::proxy::storage::model3d_content_type(to.as_str(), "application/octet-stream"), format!("model.{to}")),
        Packaging::Zip => (crate::proxy::storage::model3d_content_type("zip", "application/octet-stream"), format!("model.{to}.zip")),
    };
    let len = out.bytes.len();
    if let Err(busy) = room.fit(at_rest(len)) {
        // Made for nothing, and so it would be again in a second: what is in its
        // way is somebody's download, which has minutes.
        let mut busy = busy.into_response();
        busy.headers_mut().insert(header::RETRY_AFTER, axum::http::HeaderValue::from_static("30"));
        return busy;
    }
    let body = if at_rest(len) == 0 { Body::from(out.bytes) } else { paced::body(out.bytes, room, paced::limit_for(len)) };
    let mut resp = (
        StatusCode::OK,
        axum::Extension(super::FileAnswer),
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        body,
    )
        .into_response();
    // Omitted rather than empty when nothing was lost, like X-Litegen-Dropped-Params.
    if !losses.is_empty() {
        if let Ok(v) = axum::http::HeaderValue::from_str(&losses) {
            resp.headers_mut().insert(LOSSES_HEADER, v);
        }
    }
    if !warnings.is_empty() {
        if let Ok(v) = axum::http::HeaderValue::from_str(&warnings_header(&warnings)) {
            resp.headers_mut().insert(WARNINGS_HEADER, v);
        }
    }
    resp
}

const LOSSES_HEADER: &str = "x-litegen-conversion-losses";

/// Read, normalise textures, write. A WebP or KTX2 (Basis Universal) texture
/// is re-encoded as PNG first, as generation delivery does
/// (`normalize::transcode_textures`): no container then drops it, and, by
/// default, no glTF written requires `EXT_texture_webp` or
/// `KHR_texture_basisu`. One that cannot be decoded (a broken WebP or KTX2),
/// or that would pass the texture budget, is left out and reported. With
/// `ktx2_textures=keep` a glb or gltf output keeps its KTX2 images, and so
/// requires `KHR_texture_basisu` (WebP is still re-encoded). With
/// [`Packaging::Zip`] the scene is written as a package, and the package's one
/// file is its zip. A Draco primitive is read as `draco` says. All of it takes
/// no more than so many bytes of `memory` beside the input, or is
/// [`MeshError::Memory`].
fn convert_bytes(bytes: &[u8], query: &ConvertQuery, draco: mesh::DracoOptions, memory: Option<usize>) -> Result<(mesh::SceneWrite, Vec<String>), MeshError> {
    let ConvertQuery { from, to, read_as, write_as, fbx_colors, fbx_light_units, fbx_encoding, usd_light_units, dae_morphs, usdz_root, usd_clips, package, ktx2_textures } = *query;
    let read = read_sent(bytes, from, mesh::ReadOptions { fbx_color_space: fbx_colors, fbx_light_units, usd_light_units, draco, memory })?;
    let warnings = read.warnings;
    let mut scene = read.scene;
    if let Some((unit_m, z_up)) = read_as {
        mesh::normalize::read_frame(&mut scene, unit_m, z_up);
    }
    if let Some((unit_m, z_up)) = write_as {
        mesh::normalize::express_frame(&mut scene, unit_m, z_up);
    }
    let keeps_ktx2 = ktx2_textures == Ktx2Textures::Keep && matches!(to, MeshFormat::Glb | MeshFormat::Gltf);
    let transcoded = mesh::normalize::transcode_textures_within(&mut scene, keeps_ktx2, memory)?;
    let self_contained = package == Packaging::File;
    let mut written = mesh::write_scene(
        &scene,
        to,
        mesh::WriteOptions { self_contained, fbx_color_space: fbx_colors, fbx_light_units, fbx_encoding, usd_light_units, dae_morphs, usdz_root, usd_clips, memory, ..Default::default() },
    )?;
    // The zip is a copy of what was written, in the scene's place.
    drop(scene);
    for mesh::normalize::Undecodable { texture: t, reason: why } in &transcoded.dropped {
        let reason = if why.is_empty() { String::new() } else { format!(": {why}") };
        written.losses.push(mesh::Loss::new(
            mesh::LossKind::ImageFormats,
            format!("texture {t}"),
            format!("litegen could not decode it to PNG for this container{reason}"),
        ));
    }
    for t in &transcoded.over_budget {
        written.losses.push(mesh::Loss::new(mesh::LossKind::ImageFormats, format!("texture {t}"), mesh::normalize::OVER_BUDGET));
    }
    if package == Packaging::Zip {
        written.package = mesh::Package::single(format!("model.{to}.zip"), mesh::zip::write_package(&written.package)?);
    }
    Ok((written, warnings))
}

const WARNINGS_HEADER: &str = "x-litegen-conversion-warnings";

/// The reader's warnings as one header value: joined by `"; "`, anything
/// outside visible ASCII replaced by `?` (header values carry no UTF-8),
/// cut at 4 KiB.
fn warnings_header(warnings: &[String]) -> String {
    let joined = warnings.join("; ");
    let clean: String = joined.chars().map(|c| if c == ' ' || c.is_ascii_graphic() { c } else { '?' }).collect();
    if clean.len() > 4096 {
        format!("{}...", &clean[..4093])
    } else {
        clean
    }
}

/// `from` and `to`, each exactly once, and nothing else.
fn parse_query(pairs: &[(String, String)]) -> Result<ConvertQuery, Response> {
    for (i, (k, _)) in pairs.iter().enumerate() {
        if !PARAMS.contains(&k.as_str()) {
            return Err(reject(
                StatusCode::BAD_REQUEST,
                "param_unsupported",
                format!("`{k}` is not a parameter of the converter; it takes {}", PARAMS.join(", ")),
                Some(k),
            ));
        }
        if pairs[..i].iter().any(|(earlier, _)| earlier == k) {
            return Err(reject(StatusCode::BAD_REQUEST, "param_repeated", format!("`{k}` is given more than once"), Some(k)));
        }
    }
    let value = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let (from, to) = (parse_format(value("from"), "from")?, parse_format(value("to"), "to")?);
    // A frame for the side that has no units of its own: `side` is `from` or
    // `to`, `format` its container.
    let frame = |units: &str, up: &str, side: &str, format: MeshFormat| -> Result<Option<(f64, bool)>, Response> {
        let (u, a) = (value(units), value(up));
        if u.is_none() && a.is_none() {
            return Ok(None);
        }
        if !UNITLESS.contains(&format) {
            let name = if u.is_some() { units } else { up };
            return Err(reject(
                StatusCode::BAD_REQUEST,
                "param_unsupported",
                format!("`{name}` applies when `{side}` is stl, obj or ply, which carry no units or up axis; {format} declares its own"),
                Some(name),
            ));
        }
        let metres = match u {
            None => 1.0,
            Some(v) => mesh::normalize::metres_per_unit(v).ok_or_else(|| {
                reject(StatusCode::BAD_REQUEST, "param_invalid", format!("`{units}` is {v:?}; it takes m, cm, mm, in or ft"), Some(units))
            })?,
        };
        let z_up = match a.map(|v| v.trim().to_ascii_lowercase()) {
            None => false,
            Some(v) if v == "y" || v == "+y" => false,
            Some(v) if v == "z" || v == "+z" => true,
            Some(v) => return Err(reject(StatusCode::BAD_REQUEST, "param_invalid", format!("`{up}` is {v:?}; it takes y or z"), Some(up))),
        };
        Ok(Some((metres, z_up)))
    };
    let read_as = frame("from_units", "from_up", "from", from)?;
    let write_as = frame("units", "up", "to", to)?;
    let (writes_fbx, writes_usd) = (to == MeshFormat::Fbx, is_usd(to));
    let fbx_end = (writes_fbx || from == MeshFormat::Fbx, "`from` or `to` is fbx");
    let usd_end = (writes_usd || is_usd(from), "`from` or `to` is usdz, usda or usdc");
    let light_units = [("photometric", mesh::LightUnits::Photometric), ("blender", mesh::LightUnits::Blender)];
    let always = (true, "");
    Ok(ConvertQuery {
        from,
        to,
        read_as,
        write_as,
        fbx_colors: word(pairs, "fbx_color_space", fbx_end, &[("srgb", mesh::FbxColorSpace::Srgb), ("linear", mesh::FbxColorSpace::Linear)])?.unwrap_or_default(),
        fbx_light_units: word(pairs, "fbx_light_units", fbx_end, &light_units)?.unwrap_or_default(),
        fbx_encoding: word(pairs, "fbx_encoding", (writes_fbx, "`to` is fbx"), &[("binary", mesh::FbxEncoding::Binary), ("ascii", mesh::FbxEncoding::Ascii)])?.unwrap_or_default(),
        usd_light_units: word(pairs, "usd_light_units", usd_end, &light_units)?.unwrap_or_default(),
        dae_morphs: word(pairs, "dae_morphs", (to == MeshFormat::Dae, "`to` is dae"), &[("bake", mesh::DaeMorphs::Bake), ("keep", mesh::DaeMorphs::Keep)])?.unwrap_or_default(),
        usdz_root: word(pairs, "usdz_root", (to == MeshFormat::Usdz, "`to` is usdz"), &[("usda", mesh::UsdzRoot::Usda), ("usdc", mesh::UsdzRoot::Usdc)])?.unwrap_or_default(),
        usd_clips: word(pairs, "usd_clips", (writes_usd, "`to` is usda, usdc or usdz"), &[("all", mesh::UsdClips::All), ("first", mesh::UsdClips::First)])?,
        package: word(pairs, "package", always, &[("file", Packaging::File), ("zip", Packaging::Zip)])?.unwrap_or(Packaging::File),
        ktx2_textures: word(pairs, "ktx2_textures", always, &[("png", Ktx2Textures::Png), ("keep", Ktx2Textures::Keep)])?.unwrap_or(Ktx2Textures::Png),
    })
}

fn is_usd(format: MeshFormat) -> bool {
    matches!(format, MeshFormat::Usdz | MeshFormat::Usda | MeshFormat::Usdc)
}

/// What the word given for `name` stands for, in any case and with any space
/// around it; `None` when none is given. `applies` is whether the parameter has
/// a say in this conversion, and when it has: where it has none it is refused
/// rather than ignored.
fn word<T: Copy>(pairs: &[(String, String)], name: &str, applies: (bool, &str), words: &[(&str, T)]) -> Result<Option<T>, Response> {
    let Some((_, given)) = pairs.iter().find(|(k, _)| k == name) else { return Ok(None) };
    let refused = |code: &str, message: String| reject(StatusCode::BAD_REQUEST, code, message, Some(name));
    if !applies.0 {
        return Err(refused("param_unsupported", format!("`{name}` applies when {}", applies.1)));
    }
    match words.iter().find(|(w, _)| w.eq_ignore_ascii_case(given.trim())) {
        Some((_, means)) => Ok(Some(*means)),
        None => {
            let takes = words.iter().map(|(w, _)| *w).collect::<Vec<_>>().join(" or ");
            Err(refused("param_invalid", format!("`{name}` is {given:?}; it takes {takes}")))
        }
    }
}

/// The bytes of 3D files that may be in memory at once on their way into the
/// converter: as many uploads at the input cap as there are slots, the bound
/// the slots used to give by being taken before the upload.
fn conversion_budget() -> &'static BodyBudget {
    static BUDGET: std::sync::OnceLock<BodyBudget> = std::sync::OnceLock::new();
    BUDGET.get_or_init(|| BodyBudget::of_bytes("3D files to convert", in_transit(), BODY_TIMEOUT))
}

/// The bytes of converted files that may be in memory at once until they are
/// downloaded.
fn converted_budget() -> &'static BodyBudget {
    static BUDGET: std::sync::OnceLock<BodyBudget> = std::sync::OnceLock::new();
    BUDGET.get_or_init(|| BodyBudget::of_bytes("converted 3D files", in_transit(), BODY_TIMEOUT))
}

/// What the converter's files may take together on their way in, and as much
/// on their way out: an upload at the input cap for each slot, or an eighth of
/// what is set aside for heavy work where that is less, but always one whole
/// upload.
fn in_transit() -> u64 {
    let one = max_mesh_bytes();
    let one_a_slot = (slot_count() as u64).saturating_mul(one);
    heavy::in_all().map_or(one_a_slot, |memory| one_a_slot.min(memory / 8).max(one))
}

/// The room that a converted file of `len` bytes holds in [`converted_budget`]
/// until it is downloaded. One larger than all of that has all of it, and a few
/// KB hold nothing.
fn at_rest(len: usize) -> usize {
    if len <= paced::CHUNK { 0 } else { len }
}

/// The upload, up to [`max_mesh_bytes`], within [`BODY_TIMEOUT`], each
/// byte charged to [`conversion_budget`] as it arrives. A raw `Body` bypasses
/// axum's DefaultBodyLimit, so this is the limit; it matches the converter's
/// own. An oversize body is 413, one that breaks off 400, one that stalls 408,
/// and one the budget has no room for 503.
async fn read_body(body: Body) -> Result<Buffered, Response> {
    conversion_budget().read(body, max_mesh_bytes() as usize).await.map_err(|e| {
        let message = match &e {
            BodyError::TimedOut(d) => format!("the upload took longer than {} s", d.as_secs()),
            other => other.message(),
        };
        match e {
            BodyError::Busy => e.into_response(),
            _ => reject(e.status(), e.code(), message, None),
        }
    })
}

/// The header value: loss kinds, alphabetical and deduplicated, no spaces.
/// Only the kinds go on the wire. Their spellings are a contract pinned in
/// `mesh`; `what` and `why` are prose that may change.
fn loss_kinds(losses: &[mesh::Loss]) -> String {
    let kinds: std::collections::BTreeSet<&'static str> = losses.iter().map(|l| l.kind.as_str()).collect();
    kinds.into_iter().collect::<Vec<_>>().join(",")
}

/// `from`/`to` against what the converter can do, which is the authority here
/// rather than the `Model3dFormat` vocabulary: the two can differ, and a word
/// that is in the vocabulary but not the converter gets an honest 400.
fn parse_format(value: Option<&str>, param: &str) -> Result<MeshFormat, Response> {
    let supported = || derivable_formats().join(", ");
    let Some(raw) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Err(reject(
            StatusCode::BAD_REQUEST,
            "param_required",
            format!("`{param}` is required; one of: {}", supported()),
            Some(param),
        ));
    };
    MeshFormat::parse(raw).ok_or_else(|| {
        reject(
            StatusCode::BAD_REQUEST,
            "format_unsupported",
            format!("`{param}` '{raw}' cannot be converted; supported: {}", supported()),
            Some(param),
        )
    })
}

/// Every `MeshError` is about the caller's file, so none is a 5xx. A file that
/// is not `from` at all is the caller naming the wrong format (400, pointing
/// at `from`); one that is `from` but unusable is unprocessable (422).
fn mesh_error_response(e: MeshError, from: MeshFormat) -> Response {
    let message = e.to_string();
    match e {
        MeshError::NotThisFormat { .. } => reject(
            StatusCode::BAD_REQUEST,
            "format_mismatch",
            format!("{message}; check that `from` ({from}) matches the file"),
            Some("from"),
        ),
        MeshError::Malformed(_) => reject(StatusCode::UNPROCESSABLE_ENTITY, "mesh_malformed", message, None),
        MeshError::Unsupported(_) | MeshError::Memory { .. } => reject(StatusCode::UNPROCESSABLE_ENTITY, "mesh_unsupported", message, None),
        MeshError::Empty => reject(StatusCode::UNPROCESSABLE_ENTITY, "mesh_empty", message, None),
    }
}

/// A refusal: of what is asked for (`validation_error`, as the generation
/// routes say it), or for another reason, by the family its status puts it in.
fn reject(status: StatusCode, code: &str, message: String, param: Option<&str>) -> Response {
    match status {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => (status, Json(err_body(code, &message, param, ""))).into_response(),
        _ => error(status, code, &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_format_parses_and_nothing_else_does() {
        for f in derivable_formats() {
            assert!(parse_format(Some(&f), "to").is_ok(), "{f}");
            assert!(parse_format(Some(&f.to_ascii_uppercase()), "to").is_ok(), "{f} upper-case");
        }
        // In the vocabulary, not in the converter: the 400 is the honest answer.
        for f in ["fbx", "usdz", "png", ""] {
            if MeshFormat::parse(f).is_none() {
                assert!(parse_format(Some(f), "to").is_err(), "{f:?}");
            }
        }
        assert!(parse_format(None, "from").is_err());
    }

    #[test]
    fn the_losses_header_is_kinds_only_sorted_and_deduplicated() {
        use mesh::{Loss, LossKind};
        let losses = [
            Loss::new(LossKind::Uvs, "uv set 1", "stl has no texture coordinates"),
            Loss::new(LossKind::Animation, "clip 'bend'", "stl is static"),
            Loss::new(LossKind::Uvs, "uv set 0", "stl has no texture coordinates"),
            Loss::new(LossKind::MorphTargets, "smile", "stl is static"),
        ];
        assert_eq!(loss_kinds(&losses), "animation,morph_targets,uvs");
        assert_eq!(loss_kinds(&[]), "", "empty, so the handler omits the header");
    }

    const TRIANGLE_STL: &str =
        "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";

    fn stl_to_obj() -> Vec<(String, String)> {
        vec![("from".into(), "stl".into()), ("to".into(), "obj".into())]
    }

    /// Yields to the runtime until `done` holds. A finished or dropped body
    /// frees its slot on the task that sends it, a scheduling step later.
    async fn settles(done: impl Fn() -> bool) -> bool {
        for _ in 0..1000 {
            if done() {
                return true;
            }
            tokio::task::yield_now().await;
        }
        done()
    }

    /// A body that is read must end when its last byte is read, not at its
    /// send deadline.
    async fn within_5s<T>(read: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(std::time::Duration::from_secs(5), read).await.expect("the body ends once read")
    }

    /// Room for converted files of so many KiB.
    fn room_of(kib: usize) -> BodyBudget {
        BodyBudget::of_bytes("converted 3D files", kib as u64 * 1024, BODY_TIMEOUT)
    }

    /// A small file is as good as sent once it is made: it holds nothing, even
    /// where there is no room for another.
    #[tokio::test]
    async fn a_small_converted_file_holds_nothing() {
        let (slots, room) = (Arc::new(Semaphore::new(1)), room_of(1));
        let _all = room.hold(1024).ok().unwrap();
        let resp = convert_in(slots.clone(), &room, &stl_to_obj(), Body::from(TRIANGLE_STL), mesh::DracoOptions::default()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(slots.available_permits(), 1, "nobody has read the file, and the next conversion can run");
        let obj = within_5s(axum::body::to_bytes(resp.into_body(), usize::MAX)).await.unwrap();
        assert!(String::from_utf8_lossy(&obj).contains("\nf "), "the file arrives whole");
    }

    #[tokio::test]
    async fn a_file_of_many_pieces_arrives_whole_and_then_frees_its_slot() {
        let slots = Arc::new(Semaphore::new(1));
        let permit = slots.clone().try_acquire_owned().unwrap();
        let file: Vec<u8> = (0..3 * paced::CHUNK + 5).map(|i| (i % 251) as u8).collect();
        let body = paced::body(file.clone(), permit, std::time::Duration::from_secs(60));
        assert_eq!(slots.available_permits(), 0);
        let read = within_5s(axum::body::to_bytes(body, usize::MAX)).await.unwrap();
        assert_eq!(read.as_ref(), file.as_slice());
        assert!(settles(|| slots.available_permits() == 1).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_download_loses_its_slot_and_fails_at_the_deadline() {
        let slots = Arc::new(Semaphore::new(1));
        let permit = slots.clone().try_acquire_owned().unwrap();
        let body = paced::body(vec![7u8; 4 * paced::CHUNK], permit, std::time::Duration::from_secs(5));
        // Nobody reads. With the clock paused, sleeping lets the deadline pass.
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        assert_eq!(slots.available_permits(), 1, "the deadline frees the slot of a reader that stalled");
        let read = axum::body::to_bytes(body, usize::MAX).await;
        assert!(read.is_err(), "the transfer fails rather than ending short: {read:?}");
    }

    /// N4 (P9): an upload still arriving holds no conversion slot; the slot is
    /// taken once the file is all there. A stalled upload used to hold one of
    /// the 2 to 8 slots for the whole 120 s upload deadline.
    #[tokio::test]
    async fn a_stalled_upload_holds_no_conversion_slot() {
        use futures::StreamExt;
        let glb = mesh::glb::write_scene(&mesh::fixtures::textured()).unwrap();
        let query = || -> Vec<(String, String)> { vec![("from".into(), "glb".into()), ("to".into(), "obj".into())] };
        let slots = Arc::new(Semaphore::new(1));
        let (polled_tx, polled_rx) = tokio::sync::oneshot::channel::<()>();
        let first = futures::stream::once(async move {
            let _ = polled_tx.send(());
            Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"glTF"))
        });
        let stalled = {
            let (slots, query) = (slots.clone(), query());
            tokio::spawn(async move { convert_in(slots, &room_of(1024), &query, Body::from_stream(first.chain(futures::stream::pending())), mesh::DracoOptions::default()).await })
        };
        polled_rx.await.unwrap();
        let resp = within_5s(convert_in(slots.clone(), &room_of(1024), &query(), Body::from(glb), mesh::DracoOptions::default())).await;
        stalled.abort();
        assert_eq!(resp.status(), StatusCode::OK, "a stalled upload held the only conversion slot");
    }

    /// A converted file and its query: a zip of a 256 × 256 stored PNG, several
    /// send pieces long.
    fn large() -> (Vec<(String, String)>, Vec<u8>) {
        let mut scene = mesh::fixtures::textured();
        scene.images[0].data = mesh::fixtures::encode_png(256, 256, &[200u8, 200, 200, 255].repeat(256 * 256));
        let query = vec![("from".into(), "glb".into()), ("to".into(), "obj".into()), ("package".into(), "zip".into())];
        (query, mesh::glb::write_scene(&scene).unwrap())
    }

    /// Somebody downloads a converted file over a slow line, and the next
    /// conversion runs meanwhile: the file holds room of its own size, until it
    /// is read or its reader hangs up, and no slot.
    #[tokio::test]
    async fn a_converted_file_holds_room_of_its_size_and_no_slot() {
        let ((query, glb), slots, room) = (large(), Arc::new(Semaphore::new(1)), room_of(600));
        let made = async || convert_in(slots.clone(), &room, &query, Body::from(glb.clone()), mesh::DracoOptions::default()).await;
        let resp = made().await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[header::CONTENT_TYPE], "application/zip");
        let len: usize = resp.headers()[header::CONTENT_LENGTH].to_str().unwrap().parse().unwrap();
        assert!(len > 3 * paced::CHUNK && len < 300 * 1024, "{len} bytes");
        assert_eq!(slots.available_permits(), 1, "nobody has read the file, and the next conversion can run");
        assert!(room.hold(600 * 1024 - len).is_err() && room.hold(599 * 1024 - len).is_ok(), "it holds room of its size");
        let zip = within_5s(axum::body::to_bytes(resp.into_body(), usize::MAX)).await.unwrap();
        assert!(mesh::zip::Archive::parse(&zip).is_ok(), "the zip arrives whole");
        assert!(settles(|| room.hold(600 * 1024).is_ok()).await, "a sent file leaves its room to others");
        drop(made().await);
        assert!(settles(|| room.hold(600 * 1024).is_ok()).await, "and so does a reader that hangs up");
    }

    /// Nobody keeps a file's room by reading nothing: at the send deadline it
    /// is free, and the reader gets a failed transfer.
    #[tokio::test(start_paused = true)]
    async fn a_reader_that_takes_nothing_loses_its_file_after_a_time() {
        let ((query, glb), slots, room) = (large(), Arc::new(Semaphore::new(1)), room_of(600));
        let resp = convert_in(slots, &room, &query, Body::from(glb), mesh::DracoOptions::default()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let len: usize = resp.headers()[header::CONTENT_LENGTH].to_str().unwrap().parse().unwrap();
        // With the clock paused, sleeping lets the deadline pass.
        tokio::time::sleep(paced::limit_for(len) - std::time::Duration::from_secs(1)).await;
        assert!(room.hold(600 * 1024).is_err(), "it has its time");
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        assert!(room.hold(600 * 1024).is_ok(), "the deadline frees the room of a reader that stalled");
        let read = axum::body::to_bytes(resp.into_body(), usize::MAX).await;
        assert!(read.is_err(), "the transfer fails rather than ending short");
    }

    /// Where others' files take the room, a file isn't converted for nothing: it
    /// is refused at once, and keeps no slot. One that fits beside them is.
    #[tokio::test]
    async fn a_file_there_is_no_room_for_is_not_converted() {
        let ((query, glb), slots, room) = (large(), Arc::new(Semaphore::new(1)), room_of(600));
        let convert = async |glb: &[u8]| convert_in(slots.clone(), &room, &query, Body::from(glb.to_vec()), mesh::DracoOptions::default()).await;
        let others = room.hold((600 * 1024 - glb.len()) + 1024).ok().unwrap();
        let refused = convert(&glb).await;
        assert_eq!((refused.status(), slots.available_permits()), (StatusCode::SERVICE_UNAVAILABLE, 1));
        assert_eq!(refused.headers()[header::RETRY_AFTER], "1");
        let small = mesh::glb::write_scene(&mesh::fixtures::textured()).unwrap();
        assert_eq!(convert(&small).await.status(), StatusCode::OK);
        drop(others);
        let one = convert(&glb).await;
        assert_eq!((one.status(), slots.available_permits()), (StatusCode::OK, 1), "nor does a file that is downloaded keep one");
    }

    /// How large a file becomes is known once it is made. One that has no room
    /// then is thrown away, and whoever is in its way downloads for minutes: a
    /// caller who asks again after a second has the whole work done for nothing,
    /// each second.
    #[tokio::test]
    async fn a_file_made_for_nothing_is_not_made_again_at_once() {
        // Three thousand triangles of 50 bytes each, which an OBJ has as text.
        let mut stl = vec![0; 80];
        stl.extend(3_000u32.to_le_bytes());
        for triangle in 0..3_000 {
            stl.extend([0; 12]);
            stl.extend((0..9).flat_map(|n| ((triangle * 9 + n) as f32 * 0.618).sin().to_le_bytes()));
            stl.extend([0; 2]);
        }
        let (slots, room) = (Arc::new(Semaphore::new(1)), room_of(600));
        let convert = async || convert_in(slots.clone(), &room, &stl_to_obj(), Body::from(stl.clone()), mesh::DracoOptions::default()).await;
        let made = axum::body::to_bytes(convert().await.into_body(), usize::MAX).await.unwrap().len();
        assert!(made > paced::CHUNK && made > stl.len() + 2048, "{made} bytes of {}", stl.len());
        assert!(settles(|| room.hold(600 * 1024).is_ok()).await);
        let _others = room.hold(600 * 1024 - made + 1024).ok().unwrap();
        let refused = convert().await;
        assert_eq!((refused.status(), slots.available_permits()), (StatusCode::SERVICE_UNAVAILABLE, 1));
        assert_eq!(refused.headers()[header::RETRY_AFTER], "30");
    }

    /// Serves one file of `len` bytes through hyper on a real socket, holding
    /// `slots`' only permit, and returns the address.
    async fn serve_one_file(slots: Arc<Semaphore>, len: usize, limit: std::time::Duration) -> std::net::SocketAddr {
        let app = axum::Router::new().route(
            "/f",
            axum::routing::get(move || {
                let permit = slots.clone().try_acquire_owned().expect("one request per server");
                async move {
                    ([(header::CONTENT_LENGTH, len.to_string())], paced::body(vec![1u8; len], permit, limit))
                        .into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        addr
    }

    /// Reads a whole HTTP/1.1 exchange until the server closes it, and returns
    /// the declared length and the number of body bytes that arrived.
    async fn read_response(mut conn: tokio::net::TcpStream) -> (usize, usize) {
        use tokio::io::AsyncReadExt;
        let mut got = Vec::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            match conn.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
            }
        }
        let head_end = got.windows(4).position(|w| w == b"\r\n\r\n").expect("a response head") + 4;
        let head = String::from_utf8_lossy(&got[..head_end]).to_ascii_lowercase();
        let declared = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .and_then(|v| v.trim().parse().ok())
            .expect("a content-length");
        (declared, got.len() - head_end)
    }

    #[tokio::test]
    async fn over_a_real_connection_a_read_file_arrives_whole() {
        use tokio::io::AsyncWriteExt;
        let slots = Arc::new(Semaphore::new(1));
        let len = 3 * paced::CHUNK + 5;
        let addr = serve_one_file(slots.clone(), len, std::time::Duration::from_secs(60)).await;
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(b"GET /f HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await.unwrap();
        assert_eq!(within_5s(read_response(conn)).await, (len, len));
        assert!(settles(|| slots.available_permits() == 1).await);
    }

    /// The file is far larger than the socket buffers, so a client that reads
    /// nothing stalls the transfer. At the deadline its slot is free, and what
    /// it then reads is shorter than the length it was promised.
    #[tokio::test]
    async fn over_a_real_connection_a_stalled_reader_gets_a_failed_transfer() {
        use tokio::io::AsyncWriteExt;
        let slots = Arc::new(Semaphore::new(1));
        let len = 64 * 1024 * 1024;
        let addr = serve_one_file(slots.clone(), len, std::time::Duration::from_millis(500)).await;
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(b"GET /f HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        assert_eq!(slots.available_permits(), 1, "the stalled reader no longer holds the slot");
        let (declared, arrived) = within_5s(read_response(conn)).await;
        assert_eq!(declared, len);
        assert!(arrived < len, "the transfer is visibly short: {arrived} of {len}");
    }

    #[test]
    fn the_send_limit_grows_with_the_file() {
        assert_eq!(paced::limit_for(0), std::time::Duration::from_secs(120));
        assert_eq!(paced::limit_for(300 << 20), std::time::Duration::from_secs(120 + 300));
    }

    #[test]
    fn mesh_errors_are_never_server_errors() {
        let cases = [
            MeshError::NotThisFormat { expected: MeshFormat::Glb, detail: "bad magic".into() },
            MeshError::Malformed("x".into()),
            MeshError::Unsupported("x".into()),
            MeshError::Memory { what: "x".into(), needs: 2, most: 1 },
            MeshError::Empty,
        ];
        for e in cases {
            let status = mesh_error_response(e.clone(), MeshFormat::Glb).status();
            assert!(status.is_client_error(), "{e:?} -> {status}");
        }
    }

    fn with_ktx2_textures(value: Option<&str>) -> Vec<(String, String)> {
        let mut pairs = stl_to_obj();
        pairs.extend(value.map(|v| ("ktx2_textures".to_string(), v.to_string())));
        pairs
    }

    /// `ktx2_textures` is `png` unless it is `keep`, in either case and with
    /// spaces around it, for any pair of containers.
    #[test]
    fn ktx2_textures_takes_png_or_keep_in_any_case() {
        let parsed = |v: Option<&str>| parse_query(&with_ktx2_textures(v)).ok().map(|q| q.ktx2_textures);
        assert_eq!(parsed(None), Some(Ktx2Textures::Png));
        assert_eq!(parsed(Some("png")), Some(Ktx2Textures::Png));
        assert_eq!(parsed(Some(" PNG ")), Some(Ktx2Textures::Png));
        assert_eq!(parsed(Some("keep")), Some(Ktx2Textures::Keep));
        assert_eq!(parsed(Some(" Keep")), Some(Ktx2Textures::Keep));
        // Whatever the containers: there is no `param_unsupported` case.
        let mut glb_to_fbx = vec![("from".to_string(), "glb".to_string()), ("to".to_string(), "fbx".to_string())];
        glb_to_fbx.push(("ktx2_textures".into(), "keep".into()));
        assert!(parse_query(&glb_to_fbx).is_ok());
    }

    /// Any other word, and an empty one, is `param_invalid` naming the
    /// parameter; giving it twice is `param_repeated`.
    #[tokio::test]
    async fn ktx2_textures_refuses_other_words() {
        async fn refusal(pairs: Vec<(String, String)>) -> (StatusCode, serde_json::Value) {
            let resp = parse_query(&pairs).err().expect("refused");
            let status = resp.status();
            (status, serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 64 * 1024).await.unwrap()).unwrap())
        }
        for word in ["gamma", "", "ktx2", "png,keep"] {
            let (status, body) = refusal(with_ktx2_textures(Some(word))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{word:?}");
            assert_eq!((&body["error"]["code"], &body["error"]["param"]), (&serde_json::json!("param_invalid"), &serde_json::json!("ktx2_textures")), "{word:?}: {body}");
        }
        let mut twice = with_ktx2_textures(Some("keep"));
        twice.push(("ktx2_textures".into(), "png".into()));
        let (status, body) = refusal(twice).await;
        assert_eq!((status, &body["error"]["code"]), (StatusCode::BAD_REQUEST, &serde_json::json!("param_repeated")), "{body}");
    }

    /// A scene whose other images already fill the texture budget has no room
    /// for its KTX2, which the converter leaves out and reports as an
    /// `image_formats` loss with the budget as the reason. Built in memory:
    /// the filler is a stored PNG of exactly the budget, of which only the
    /// signature is read.
    #[test]
    fn a_ktx2_past_the_texture_budget_is_a_reported_loss() {
        use mesh::scene::{Image, ImageFormat, Texture, TextureRef};
        const BASISU: &[u8] = include_bytes!("../../providers/model3d/mock_data/textured.basisu.glb");
        let mut scene = mesh::read_scene(BASISU, MeshFormat::Glb, &mesh::NoSidecars).unwrap().scene;
        let mut filler = vec![0u8; mesh::normalize::TEXTURE_BUDGET];
        filler[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        scene.images.push(Image { name: Some("filler".into()), format: ImageFormat::Png, data: filler });
        scene.textures.push(Texture { name: None, image: scene.images.len() - 1, sampler: Default::default() });
        scene.materials[0].emissive_texture = Some(TextureRef { texture: scene.textures.len() - 1, uv_set: 0, transform: None });
        let glb = mesh::glb::write_scene(&scene).unwrap();
        // The KTX2 as the converter will see it, by the name it will report.
        let seen = mesh::read_scene(&glb, MeshFormat::Glb, &mesh::NoSidecars).unwrap().scene;
        let ktx2 = seen.images.iter().enumerate().find(|(_, i)| i.format == ImageFormat::Ktx2).expect("the KTX2 survives the glb");
        let name = ktx2.1.name.clone().unwrap_or_else(|| format!("image {}", ktx2.0));

        let query = ConvertQuery {
            from: MeshFormat::Glb,
            to: MeshFormat::Stl,
            read_as: None,
            write_as: None,
            fbx_colors: mesh::FbxColorSpace::default(),
            fbx_light_units: mesh::LightUnits::default(),
            fbx_encoding: mesh::FbxEncoding::default(),
            usd_light_units: mesh::LightUnits::default(),
            dae_morphs: mesh::DaeMorphs::default(),
            usdz_root: mesh::UsdzRoot::default(),
            usd_clips: None,
            package: Packaging::File,
            ktx2_textures: Ktx2Textures::Png,
        };
        let (written, _) = convert_bytes(&glb, &query, mesh::DracoOptions::default(), None).expect("converts");
        let lost: Vec<&mesh::Loss> = written.losses.iter().filter(|l| l.kind == mesh::LossKind::ImageFormats).collect();
        assert_eq!(lost.len(), 1, "{:?}", written.losses);
        assert_eq!(lost[0].what, format!("texture {name} (KTX2)"));
        assert_eq!(lost[0].why, mesh::normalize::OVER_BUDGET);
    }

    /// The vendor-style glb of the mock `mock/basisu-3d` model (a KTX2 base
    /// colour map), converted: PNG by default, KTX2 kept only for a glb or
    /// gltf under `keep`, and a KTX2 that cannot be decoded reported with the
    /// decoder's reason.
    #[test]
    fn convert_bytes_applies_ktx2_textures_to_glb_and_gltf_only() {
        use mesh::scene::ImageFormat::{Ktx2, Png};
        const BASISU: &[u8] = include_bytes!("../../providers/model3d/mock_data/textured.basisu.glb");
        let convert = |glb: &[u8], to: MeshFormat, ktx2_textures: Ktx2Textures| {
            let query = ConvertQuery {
                from: MeshFormat::Glb,
                to,
                read_as: None,
                write_as: None,
                fbx_colors: mesh::FbxColorSpace::default(),
                fbx_light_units: mesh::LightUnits::default(),
                fbx_encoding: mesh::FbxEncoding::default(),
                usd_light_units: mesh::LightUnits::default(),
                dae_morphs: mesh::DaeMorphs::default(),
                usdz_root: mesh::UsdzRoot::default(),
                usd_clips: None,
                package: Packaging::File,
                ktx2_textures,
            };
            convert_bytes(glb, &query, mesh::DracoOptions::default(), None).expect("converts")
        };
        let images = |written: &mesh::SceneWrite, to: MeshFormat| {
            let scene = mesh::read_scene(&written.package.files[0].bytes, to, &mesh::NoSidecars).unwrap().scene;
            scene.images.iter().map(|i| i.format).collect::<Vec<_>>()
        };
        for (to, ktx2_textures, want) in [
            (MeshFormat::Glb, Ktx2Textures::Png, Png),
            (MeshFormat::Glb, Ktx2Textures::Keep, Ktx2),
            (MeshFormat::Gltf, Ktx2Textures::Keep, Ktx2),
            (MeshFormat::Fbx, Ktx2Textures::Keep, Png),
            (MeshFormat::Fbx, Ktx2Textures::Png, Png),
        ] {
            let (written, _) = convert(BASISU, to, ktx2_textures);
            assert_eq!(images(&written, to), [want], "{to} {ktx2_textures:?}");
            assert!(written.losses.iter().all(|l| l.kind != mesh::LossKind::ImageFormats), "{to} {ktx2_textures:?}: {:?}", written.losses);
        }

        let mut scene = mesh::read_scene(BASISU, MeshFormat::Glb, &mesh::NoSidecars).unwrap().scene;
        let cut = scene.images[0].data.len() - 200;
        scene.images[0].data.truncate(cut);
        let broken = mesh::glb::write_scene(&scene).unwrap();
        let (written, _) = convert(&broken, MeshFormat::Fbx, Ktx2Textures::Png);
        let loss = written.losses.iter().find(|l| l.kind == mesh::LossKind::ImageFormats).expect("the lost map is reported");
        assert!(loss.why.starts_with("litegen could not decode it to PNG for this container: "), "{loss}");
        let (kept, _) = convert(&broken, MeshFormat::Glb, Ktx2Textures::Keep);
        assert!(kept.losses.iter().all(|l| l.kind != mesh::LossKind::ImageFormats), "kept as is, so nothing is lost: {:?}", kept.losses);
    }
}
