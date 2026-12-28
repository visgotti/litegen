//! `source_model`: the mesh a 3D operation works on (PixelGenie 3D doc §3A).
//!
//! An operation (`rig`, `animate`, …) names its input three ways: a litegen
//! generation id, a URL, or base64 bytes. Whichever it is, litegen reads the
//! mesh with its own reader and refuses — before the billed submit — anything
//! the vendor would refuse (§2 rule 6): a container it cannot read or convert,
//! too many bytes or faces, no skin where one is required, no texture where
//! one is required. A source in a container the vendor does not take is
//! converted to one it does. The vendor gets the result through
//! [`SourceInput`], and records how it sent it.

use bytes::Bytes;

use crate::capabilities::ParamSpecSourceModel;
use crate::mesh::{MeshFormat, WriteOptions};
use crate::util::room::NoRoom;
use crate::util::ssrf::FetchError;

/// Largest source litegen reads when the model declares no `max_bytes`.
pub const MAX_SOURCE_BYTES: u64 = 256 * 1024 * 1024;

/// Largest mesh litegen reads of what a caller sends, whatever its model
/// declares: as much as its reader takes, or what can be converted in the
/// memory set aside for such work (`util::heavy`), where that is less. A mesh
/// its vendor made and billed isn't held to it: litegen reads that as large as
/// its reader takes any, delivers it, and works on it again.
pub fn max_mesh_bytes() -> u64 {
    largest_in(crate::util::heavy::in_all())
}

/// What [`max_mesh_bytes`] is at the least: more than most models take, however
/// small the machine.
const LEAST_MESH_BYTES: u64 = 16 * 1024 * 1024;

/// The largest mesh that is converted in so much `memory`.
fn largest_in(memory: Option<u64>) -> u64 {
    let most = crate::mesh::MAX_INPUT_BYTES as u64;
    memory.map_or(most, |bytes| (bytes / crate::mesh::CONVERSION_TIMES_INPUT as u64).clamp(LEAST_MESH_BYTES, most))
}

/// What litegen's own reader found in a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct SourceFacts {
    pub triangles: u64,
    pub skinned: bool,
    pub textured: bool,
}

/// A source ready for the vendor.
#[derive(Debug, Clone)]
pub struct PreparedSource {
    /// In a container the vendor takes.
    pub bytes: Bytes,
    /// The container of `bytes`.
    pub format: String,
    /// The container the caller's source arrived in.
    pub received_format: String,
    /// SHA-256 of the source as received: what lineage records.
    pub sha256: String,
    pub facts: SourceFacts,
}

/// Why a source was refused. Every one is decided before the billed submit.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceError {
    /// Not a generation the caller can read, or one with no mesh.
    NotFound(String),
    /// A generation the caller can read that has not finished yet.
    NotReady(String),
    /// A container litegen cannot read, or cannot turn into one the vendor takes.
    FormatUnsupported(String),
    TooLarge {
        bytes: u64,
        max: u64,
    },
    /// Reading or converting it takes `needs` bytes of memory at least, more
    /// than it may ([`prepare`]).
    TakesTooMuch {
        needs: usize,
        why: String,
    },
    TooManyFaces {
        faces: u64,
        max: u64,
    },
    NotRigged,
    NotTextured,
    /// A URL source could not be fetched.
    Fetch(String),
    /// Whether a stored source is there, or what is in it, can't be told now:
    /// its store or the database doesn't answer. Try again.
    Unavailable(String),
    /// No room to hold the source, or no slot to read it in, right now.
    Busy,
    /// The files its request names come to more than litegen holds for one.
    TooMuchNamed {
        most: u64,
    },
}

impl SourceError {
    pub fn code(&self) -> &'static str {
        match self {
            SourceError::NotFound(_) => "source_not_found",
            SourceError::NotReady(_) => "source_not_ready",
            SourceError::FormatUnsupported(_) => "source_format_unsupported",
            SourceError::TooLarge { .. } | SourceError::TakesTooMuch { .. } | SourceError::TooMuchNamed { .. } => "source_too_large",
            SourceError::TooManyFaces { .. } => "source_too_many_faces",
            SourceError::NotRigged => "source_not_rigged",
            SourceError::NotTextured => "source_not_textured",
            SourceError::Fetch(_) => "source_unreachable",
            SourceError::Unavailable(_) => "source_unavailable",
            SourceError::Busy => "server_at_capacity",
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            SourceError::NotFound(_) => 404,
            SourceError::NotReady(_) => 409,
            SourceError::Busy | SourceError::Unavailable(_) => 503,
            _ => 422,
        }
    }

    pub fn message(&self) -> String {
        match self {
            SourceError::NotFound(m) | SourceError::NotReady(m) | SourceError::FormatUnsupported(m) | SourceError::Fetch(m) | SourceError::Unavailable(m) => {
                m.clone()
            }
            SourceError::TooLarge { bytes, max } => format!("the source is {bytes} bytes; for this model it may have at most {max} here"),
            SourceError::TakesTooMuch { why, .. } => format!("the source is {why}"),
            SourceError::TooManyFaces { faces, max } => format!("the source has {faces} triangles; this model takes at most {max}"),
            SourceError::NotRigged => "this model animates a rigged mesh, and the source has no skin; rig it first".into(),
            SourceError::NotTextured => "this model needs a textured mesh, and the source has no texture".into(),
            SourceError::Busy => "server at capacity, retry shortly".into(),
            SourceError::TooMuchNamed { most } => NoRoom::ForOneRequest { most: *most }.to_string(),
        }
    }

    /// How much memory it would have taken, of one refused for that.
    pub fn memory_needed(&self) -> Option<usize> {
        match self {
            SourceError::TakesTooMuch { needs, .. } => Some(*needs),
            _ => None,
        }
    }
}

impl From<NoRoom> for SourceError {
    fn from(why: NoRoom) -> Self {
        match why {
            NoRoom::Now => SourceError::Busy,
            NoRoom::ForOneRequest { most } => SourceError::TooMuchNamed { most },
        }
    }
}

/// Read `bytes` as `format`, check them against what the model takes, and
/// convert them to a container it takes if they are not in one. A zip of a
/// mesh and the files it names is in none, whatever the mesh in it: the vendor
/// gets one file. A
/// Draco-compressed primitive is read as `draco` says: the server's
/// `mesh.draco` settings, which the caller reads, since the source's bytes are
/// the caller's (a URL, base64 or a stored generation). One already in a
/// container the model takes goes to the vendor as it is, so one that is too
/// large is refused before it is read; whatever the model takes, none may be
/// over `most` ([`max_mesh_bytes`], for a caller's). It takes no more than so
/// many bytes of `memory` beside the file: one that would is refused for that
/// ([`SourceError::memory_needed`]). CPU work: call from a blocking thread.
pub fn prepare(
    bytes: Bytes,
    format: &str,
    spec: &ParamSpecSourceModel,
    most: u64,
    draco: crate::mesh::DracoOptions,
    memory: Option<usize>,
) -> Result<PreparedSource, SourceError> {
    let from = MeshFormat::parse(format).ok_or_else(|| SourceError::FormatUnsupported(format!("litegen does not read '{format}' meshes")))?;
    let packed = crate::mesh::is_package(&bytes, from);
    let accepted = |f: &str| !packed && spec.formats.iter().any(|a| a.eq_ignore_ascii_case(f));
    let max_bytes = spec.max_bytes.unwrap_or(u64::MAX).min(most);
    let fits = |bytes: &[u8]| match bytes.len() as u64 {
        n if n > max_bytes => Err(SourceError::TooLarge { bytes: n, max: max_bytes }),
        _ => Ok(()),
    };
    if accepted(from.as_str()) {
        fits(&bytes)?;
    }
    let opts = crate::mesh::ReadOptions { draco, memory, ..Default::default() };
    let read = crate::proxy::model3d_convert::read_sent(&bytes, from, opts).map_err(|e| match e.memory_needed() {
        Some(needs) => SourceError::TakesTooMuch { needs, why: e.of_all(crate::util::heavy::in_all()).to_string() },
        None => SourceError::FormatUnsupported(format!("the source could not be read as {format}: {e}")),
    })?;
    let scene = read.scene;
    let facts = SourceFacts {
        triangles: scene.triangle_count() as u64,
        skinned: !scene.skins.is_empty(),
        textured: scene.materials.iter().any(|m| m.texture_refs().next().is_some()),
    };
    if let Some(max) = spec.max_faces {
        if facts.triangles > max {
            return Err(SourceError::TooManyFaces { faces: facts.triangles, max });
        }
    }
    if spec.requires_skin && !facts.skinned {
        return Err(SourceError::NotRigged);
    }
    if spec.requires_texture && !facts.textured {
        return Err(SourceError::NotTextured);
    }
    let sha256 = crate::util::content::sha256_hex(&bytes);
    let (out, out_format) = if accepted(from.as_str()) {
        (bytes, from.as_str().to_string())
    } else {
        let mut last = String::from("no accepted container");
        let mut converted = None;
        for target in spec.formats.iter().filter_map(|f| MeshFormat::parse(f)) {
            match crate::mesh::write_scene(&scene, target, WriteOptions { memory, ..Default::default() }) {
                Ok(w) => {
                    if let Some(file) = w.package.files.into_iter().next() {
                        converted = Some((Bytes::from(file.bytes), target.as_str().to_string()));
                        break;
                    }
                }
                // Not the next one instead: which file the vendor gets is no
                // matter of how much memory there was.
                Err(e) => match e.memory_needed() {
                    Some(needs) => return Err(SourceError::TakesTooMuch { needs, why: e.of_all(crate::util::heavy::in_all()).to_string() }),
                    None => last = e.to_string(),
                },
            }
        }
        converted.ok_or_else(|| {
            SourceError::FormatUnsupported(format!(
                "this model takes {}, and the {} source could not be converted to any of them: {last}",
                crate::util::words::listed(&spec.formats, "or"),
                from.as_str()
            ))
        })?
    };
    fits(&out)?;
    Ok(PreparedSource { bytes: out, format: out_format, received_format: from.as_str().to_string(), sha256, facts })
}

/// Which of a finished 3D generation's stored meshes a `source_model` reads:
/// one in a container the model takes as it is, else the default container,
/// else the first. Chosen before anything is read, so the server can ask the
/// operator's `file_access` hook about that very file first (SEC-FILEHOOK).
pub fn pick_source_mesh(gen: &crate::types::Generation, spec: &ParamSpecSourceModel) -> Result<crate::types::GenerationAsset, SourceError> {
    use crate::types::GenerationStatus;
    if gen.media_type != "model3d" {
        return Err(SourceError::NotFound(format!("generation {} is not a 3D generation", gen.id)));
    }
    match gen.status {
        GenerationStatus::Pending | GenerationStatus::Processing => {
            return Err(SourceError::NotReady(format!("generation {} has not finished yet; chain it once it is completed", gen.id)))
        }
        GenerationStatus::Failed | GenerationStatus::Cancelled => {
            return Err(SourceError::NotFound(format!("generation {} {} and has no mesh", gen.id, gen.status)))
        }
        GenerationStatus::Completed => {}
    }
    let meshes: Vec<_> = crate::types::generation::generation_assets(gen).into_iter().filter(|a| a.kind == "mesh").collect();
    meshes
        .iter()
        .find(|a| spec.formats.iter().any(|f| f.eq_ignore_ascii_case(&a.format)))
        .or_else(|| meshes.iter().find(|a| a.format == crate::types::DEFAULT_MODEL3D_FORMAT))
        .or_else(|| meshes.first())
        .cloned()
        .ok_or_else(|| SourceError::NotFound(format!("generation {} has no mesh", gen.id)))
}

/// Why a URL source could not be fetched, as the caller's answer.
impl From<FetchError> for SourceError {
    fn from(e: FetchError) -> Self {
        match e {
            FetchError::TooLarge { bytes, max } => SourceError::TooLarge { bytes, max },
            FetchError::NoRoom(why) => why.into(),
            e => SourceError::Fetch(format!("the source could not be fetched: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::ParamSpecSourceModel;
    use crate::mesh::{fixtures, glb, MeshFormat, WriteOptions};

    /// What reading a source takes shows as it is read, and what turning it into
    /// another container takes before that begins. Either is refused where it is
    /// more than there is, by the code of a source that is too large, with how
    /// much it is.
    #[test]
    fn a_source_is_worked_on_in_the_memory_there_is() {
        let glb = Bytes::from(glb::write_scene(&fixtures::textured()).unwrap());
        let within = |memory: usize, takes: &[&str]| prepare(glb.clone(), "glb", &spec(takes), max_mesh_bytes(), Default::default(), Some(memory));
        for (memory, takes, at) in [(10_000, "glb", "reading the glb"), (400_000, "fbx", "writing it as fbx")] {
            let refused = within(memory, &[takes]).map(|_| "it was read").unwrap_err();
            assert_eq!((refused.code(), refused.status()), ("source_too_large", 422), "{refused:?}");
            assert!(refused.memory_needed().unwrap() > memory, "{refused:?}");
            let message = refused.message();
            assert!(message.starts_with("the source is too large to work on here: it takes ") && message.contains(at), "{message}");
        }
        assert_eq!(within(16 << 20, &["fbx"]).unwrap().format, "fbx");
        assert_eq!(SourceError::NotRigged.memory_needed(), None);
    }

    /// A file is read for a caller only when converting it fits: at 2 GB, where
    /// 1 GB is for such work, that is one of 76 MB.
    #[test]
    fn the_largest_mesh_fits_the_memory_there_is() {
        const MB: u64 = 1_000_000;
        assert_eq!(largest_in(None), 128 << 20, "nobody knows how much there is");
        assert_eq!(largest_in(Some(1_000 * MB)) / MB, 76);
        assert_eq!(largest_in(Some(500 * MB)) / MB, 38);
        for memory in [2_000 * MB, 32_000 * MB] {
            assert_eq!(largest_in(Some(memory)), 128 << 20, "no more than the reader takes");
        }
        assert_eq!(largest_in(Some(MB)), 16 << 20);
    }

    fn glb_of(scene: &crate::mesh::scene::Scene) -> Vec<u8> {
        glb::write_scene(scene).unwrap()
    }

    fn spec(formats: &[&str]) -> ParamSpecSourceModel {
        ParamSpecSourceModel { formats: formats.iter().map(|f| f.to_string()).collect(), ..Default::default() }
    }

    /// [`prepare`] under the mesh library's default Draco options.
    fn prepared(bytes: Vec<u8>, format: &str, spec: &ParamSpecSourceModel) -> Result<PreparedSource, SourceError> {
        prepare(bytes.into(), format, spec, max_mesh_bytes(), crate::mesh::DracoOptions::default(), None)
    }

    /// A source is read under the `draco` options its caller passes (the
    /// server's `mesh.draco`). The source is `mock/draco-3d`'s vendor GLB,
    /// one Draco primitive whose header declares 768 faces. It's refused while
    /// Draco is off, naming what turned it off, and past a lowered face limit,
    /// naming the limit. Under the defaults it's read and passed on as sent.
    #[test]
    fn a_draco_source_is_read_as_its_callers_options_say() {
        let draco = include_bytes!("../providers/model3d/mock_data/skinned.draco.glb").to_vec();
        let defaults = crate::mesh::DracoOptions::default();
        for (opts, says) in [
            (crate::mesh::DracoOptions { enabled: false, disabled_by: "the test's switch", ..defaults }, "Draco decoding is turned off by the test's switch"),
            (crate::mesh::DracoOptions { max_faces: 767, ..defaults }, "declares 768 faces, past this reader's limit of 767"),
        ] {
            match prepare(draco.clone().into(), "glb", &spec(&["glb"]), max_mesh_bytes(), opts, None) {
                Err(SourceError::FormatUnsupported(m)) => assert!(m.contains("KHR_draco_mesh_compression") && m.contains(says), "{says}: {m}"),
                other => panic!("{says}: {other:?}"),
            }
        }
        let p = prepare(draco.clone().into(), "glb", &spec(&["glb"]), max_mesh_bytes(), defaults, None).unwrap();
        assert_eq!((&p.bytes[..], p.facts.triangles, p.facts.skinned), (&draco[..], 768, true));
    }

    #[test]
    fn a_source_in_an_accepted_container_reaches_the_vendor_byte_for_byte() {
        let bytes = glb_of(&fixtures::cube());
        let p = prepared(bytes.clone(), "glb", &spec(&["glb", "fbx"])).unwrap();
        assert_eq!(p.bytes, bytes);
        assert_eq!((p.format.as_str(), p.received_format.as_str()), ("glb", "glb"));
        assert_eq!(p.sha256, crate::util::content::sha256_hex(&bytes));
        assert_eq!(p.facts.triangles, fixtures::cube().triangle_count() as u64);
        assert!(!p.facts.skinned && !p.facts.textured);
    }

    #[test]
    fn a_source_in_another_container_is_converted_to_one_the_vendor_takes() {
        let fbx = crate::mesh::convert_scene(
            &glb_of(&fixtures::cube()),
            MeshFormat::Glb,
            &crate::mesh::package::NoSidecars,
            MeshFormat::Fbx,
            WriteOptions::default(),
        )
        .unwrap()
        .package
        .files
        .remove(0)
        .bytes;
        let p = prepared(fbx.clone(), "fbx", &spec(&["glb"])).unwrap();
        assert_eq!(&p.bytes[..4], b"glTF", "what the vendor takes");
        assert_eq!((p.format.as_str(), p.received_format.as_str()), ("glb", "fbx"));
        assert_eq!(p.sha256, crate::util::content::sha256_hex(&fbx), "lineage names what the caller sent");
    }

    /// The vendor takes the container of the mesh in the zip, and still gets no
    /// zip: a file of that container with all of it inside.
    #[test]
    fn a_zipped_source_goes_out_as_one_file() {
        let write =
            |format| crate::mesh::write_scene(&fixtures::textured(), format, WriteOptions { self_contained: false, ..Default::default() }).unwrap().package;
        for (format, takes) in [(MeshFormat::Gltf, "gltf"), (MeshFormat::Obj, "glb"), (MeshFormat::Glb, "glb")] {
            let zip = crate::mesh::zip::write_package(&write(format)).unwrap();
            let p = prepared(zip.clone(), format.as_str(), &spec(&[takes])).unwrap();
            assert_eq!((p.format.as_str(), p.received_format.as_str()), (takes, format.as_str()));
            assert_eq!(p.sha256, crate::util::content::sha256_hex(&zip), "lineage names what the caller sent");
            let sent = crate::mesh::read_scene(&p.bytes, MeshFormat::parse(takes).unwrap(), &crate::mesh::package::NoSidecars).unwrap();
            assert!(p.facts.textured && sent.warnings.is_empty() && !sent.scene.images.is_empty(), "{format}: {:?}", sent.warnings);
        }
    }

    #[test]
    fn what_the_vendor_would_refuse_is_refused_first() {
        let cube = glb_of(&fixtures::cube());
        let too_many = ParamSpecSourceModel { max_faces: Some(2), ..spec(&["glb"]) };
        assert!(matches!(prepared(cube.clone(), "glb", &too_many), Err(SourceError::TooManyFaces { faces: 12, max: 2 })));
        let too_big = ParamSpecSourceModel { max_bytes: Some(16), ..spec(&["glb"]) };
        assert!(matches!(prepared(cube.clone(), "glb", &too_big), Err(SourceError::TooLarge { max: 16, .. })));
        // Its size is known without reading it, so nothing is.
        assert!(matches!(prepared(vec![0; 17], "glb", &too_big), Err(SourceError::TooLarge { bytes: 17, max: 16 })));
        let needs_skin = ParamSpecSourceModel { requires_skin: true, ..spec(&["glb"]) };
        assert!(matches!(prepared(cube.clone(), "glb", &needs_skin), Err(SourceError::NotRigged)));
        let needs_texture = ParamSpecSourceModel { requires_texture: true, ..spec(&["glb"]) };
        assert!(matches!(prepared(cube.clone(), "glb", &needs_texture), Err(SourceError::NotTextured)));
        assert!(matches!(prepared(b"not a mesh".to_vec(), "glb", &spec(&["glb"])), Err(SourceError::FormatUnsupported(_))));
    }

    #[test]
    fn a_rigged_or_textured_source_meets_those_requirements() {
        let skinned = glb_of(&fixtures::skinned());
        let p = prepared(skinned, "glb", &ParamSpecSourceModel { requires_skin: true, ..spec(&["glb"]) }).unwrap();
        assert!(p.facts.skinned);
        let textured = glb_of(&fixtures::textured());
        let p = prepared(textured, "glb", &ParamSpecSourceModel { requires_texture: true, ..spec(&["glb"]) }).unwrap();
        assert!(p.facts.textured);
    }

    #[test]
    fn each_refusal_has_its_documented_code() {
        assert_eq!(SourceError::NotFound("x".into()).code(), "source_not_found");
        assert_eq!(SourceError::NotFound("x".into()).status(), 404);
        assert_eq!(SourceError::NotReady("x".into()).code(), "source_not_ready");
        assert_eq!(SourceError::NotReady("x".into()).status(), 409);
        assert_eq!(SourceError::FormatUnsupported("x".into()).code(), "source_format_unsupported");
        assert_eq!(SourceError::TooLarge { bytes: 2, max: 1 }.code(), "source_too_large");
        assert_eq!(SourceError::TooManyFaces { faces: 2, max: 1 }.code(), "source_too_many_faces");
        assert_eq!(SourceError::NotRigged.code(), "source_not_rigged");
        assert_eq!(SourceError::NotTextured.code(), "source_not_textured");
        assert_eq!(SourceError::NotRigged.status(), 422);
        assert_eq!((SourceError::Busy.code(), SourceError::Busy.status()), ("server_at_capacity", 503));
    }
}
