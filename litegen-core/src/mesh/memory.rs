//! What writing a scene takes in memory, known before it is begun.
//!
//! A reader pays for what it builds as it goes ([`super::budget`]). A writer
//! is handed the whole scene, so what it will take can be added up first: its
//! own copy of the scene, the tree, the records and the text it makes of it,
//! and the file. How much that is differs by the container, and only little of
//! it by the scene's size in bytes: 8,000 meshes of two triangles are 7 MB of
//! scene and take 170 MB to become an FBX, and 95 clips of a character, 4 MB,
//! take 150 MB to become a Collada file.
//!
//! So it is counted by what a scene is made of. The numbers are measured, as
//! the peak of the heap while each writer ran (`examples/mesh_peak.rs`, on
//! scenes with thousands of one thing and little else), and rounded up; the
//! whole has a quarter more on top, for the buffers that double as they fill.
//! `tests/payload_memory.rs` holds every writer to it.

use super::fbx_write::REFINED;
use super::normalize;
use super::pose::{self, Copied};
use super::scene::{AnimPath, Animation, Channel, Interpolation, Primitive, Scene, Topology};
use super::{DaeMorphs, FbxEncoding, MaterialSupport, MeshFormat, UsdClips, UsdzRoot, WriteOptions};

/// What a container's writer takes at the most, in bytes.
struct Takes {
    /// For each byte of geometry, morph targets included.
    geometry: usize,
    /// For each byte of images.
    images: usize,
    /// For each byte of key times and values, as the scene has them.
    keys: usize,
    /// For each node.
    node: usize,
    mesh: usize,
    /// For each primitive, as often as it is written.
    primitive: usize,
    material: usize,
    /// For each image, beside its bytes, and what refers to it.
    texture: usize,
    /// For each channel of each clip.
    channel: usize,
    /// For each joint of each skin, as often as a mesh is bound to it.
    joint: usize,
    /// For each morph target of each primitive.
    target: usize,
}

impl Takes {
    fn of(to: MeshFormat, opts: &WriteOptions) -> Takes {
        let (crate_root, keeps_morphs, as_text) =
            (opts.usdz_root == UsdzRoot::Usdc, opts.dae_morphs == DaeMorphs::Keep, opts.fbx_encoding == FbxEncoding::Ascii);
        #[rustfmt::skip]
        let [geometry, images, keys, node, mesh, primitive, material, texture, channel, joint, target] = match to {
            MeshFormat::Glb                                    => [ 5, 5,  5, 2_300,  1_500, 10_500,  4_200,  3_400,  4_900,   900, 3_900],
            MeshFormat::Gltf                                   => [ 8, 9,  8, 2_300,  3_500, 11_500,  6_200,  3_400,  5_700, 1_100, 4_600],
            MeshFormat::Obj | MeshFormat::Stl | MeshFormat::Ply => [ 8, 3,  1,   800,    200,  1_700,  2_500,    500,    100,   200,    50],
            MeshFormat::ThreeMf                                => [12, 5,  3, 1_200,  1_500,  1_200,  5_200,    800,    150,   550,   200],
            MeshFormat::Dae if keeps_morphs                    => [12, 3,  2, 1_500,    500,  8_700,  1_800,  1_000,  3_900,   550, 4_100],
            MeshFormat::Dae                                    => [ 9, 3,  2, 1_500,    500,  8_700,  1_800,  1_000,  3_900,   550,   200],
            MeshFormat::Fbx if as_text                         => [19, 6,  2, 6_500, 11_000,  1_800, 15_000, 12_600, 10_000, 4_300, 4_800],
            MeshFormat::Fbx                                    => [13, 6,  2, 6_500, 11_000,  1_800, 15_000, 12_600, 10_000, 4_300, 4_800],
            MeshFormat::Usda                                   => [ 8, 3, 10, 1_200,    500,  2_300,  5_000,  4_300,  3_000, 5_100, 1_200],
            MeshFormat::Usdz if !crate_root                    => [12, 5, 16, 1_200,    500,  4_000,  5_000,  6_100,  3_000, 5_100, 1_600],
            MeshFormat::Usdc | MeshFormat::Usdz                => [12, 5, 19, 2_100,    500, 14_300, 14_300, 14_000,  3_500, 9_100, 5_000],
        };
        Takes { geometry, images, keys, node, mesh, primitive, material, texture, channel, joint, target }
    }
}

/// For each byte of a name, which a writer says again and escapes.
const NAMES: usize = 7;
/// For each node of a clip that is keyed anew, at each time it is keyed at: a
/// matrix as text, or up to nine curves' keys, 110 bytes, at the four times as
/// many that an FBX has at the most ([`REFINED`]).
const POSE: usize = 640;
/// The same for each weight of a morph target.
const WEIGHT: usize = 100;
/// The same for each joint of a skeleton, keyed or not, in a USD clip.
const JOINT_POSE: usize = 200;
/// The same for each number of a spline, and for its time, in a USD clip, which
/// has keys on straight lines alone.
const SPLINE: usize = 80;
/// For each pixel of a map that is decoded to take its mean.
const PIXEL: usize = 12;

/// The bytes a primitive's numbers take, and those of its morph targets.
fn numbers(p: &Primitive) -> (usize, usize) {
    let some = |there: bool, bytes: usize| if there { bytes } else { 0 };
    let each = 12 + some(p.normals.is_some(), 12) + some(p.tangents.is_some(), 16) + 8 * p.uvs.len() + some(p.colors.is_some(), 16);
    // Lines and points are written with a vertex of its own for each end.
    let vertices = if p.topology == Topology::Triangles { p.positions.len() } else { p.positions.len().max(p.indices.len()) };
    let skin = p.skin.as_ref().map_or(0, |s| 2 * s.joints.len() + 4 * s.weights.len());
    let moved = p.targets.iter().map(|t| 12 * (t.positions.len() + t.normals.as_ref().map_or(0, Vec::len))).sum();
    (vertices * each + skin + 4 * p.indices.len(), moved)
}

/// The memory `scene` itself takes, in bytes.
pub(super) fn of(scene: &Scene) -> usize {
    let mut sum = Sum(0);
    let length = |name: &Option<String>| name.as_ref().map_or(0, String::len);
    sum.add(scene.nodes.len(), std::mem::size_of::<super::scene::Node>());
    sum.add(scene.nodes.iter().map(|n| length(&n.name) + 8 * n.children.len()).sum(), 1);
    sum.add(scene.materials.len(), std::mem::size_of::<super::scene::Material>());
    sum.add(scene.images.iter().map(|i| i.data.len() + length(&i.name)).sum(), 1);
    sum.add(scene.textures.iter().map(|t| length(&t.name)).sum(), 1);
    // An index and an inverse bind matrix.
    sum.add(scene.skins.iter().map(|s| s.joints.len()).sum(), 8 + std::mem::size_of::<super::math::Mat4>());
    for mesh in &scene.meshes {
        sum.add(1, std::mem::size_of_val(mesh) + length(&mesh.name) + mesh.target_names.iter().map(String::len).sum::<usize>());
        for p in &mesh.primitives {
            let (base, moved) = numbers(p);
            sum.add(1, std::mem::size_of_val(p) + base + moved);
        }
    }
    for c in scene.animations.iter().flat_map(|a| &a.channels) {
        sum.add(1, std::mem::size_of_val(c) + 4 * (c.times.len() + c.values.len()));
    }
    sum.0
}

/// The most memory, in bytes, that writing `scene` as `to` takes, beside the
/// scene. `copied(node)` says what the writer makes again for a node that draws
/// a mesh.
pub(super) fn to_write(scene: &Scene, to: MeshFormat, opts: WriteOptions, copied: &dyn Fn(usize) -> Copied) -> usize {
    let takes = Takes::of(to, &opts);
    let mut sum = Sum(1 << 20);
    let length = |name: &Option<String>| name.as_ref().map_or(0, String::len);

    sum.add(scene.nodes.len(), takes.node);
    sum.add(scene.nodes.iter().map(|n| length(&n.name)).sum(), NAMES);
    sum.add(scene.materials.len(), takes.material);
    sum.add(scene.materials.iter().map(|m| length(&m.name)).sum(), NAMES);
    sum.add(scene.images.len() + scene.textures.len(), takes.texture / 2);
    sum.add(scene.images.iter().map(|i| i.data.len()).sum(), takes.images);
    let named = scene.images.iter().map(|i| &i.name).chain(scene.textures.iter().map(|t| &t.name));
    sum.add(named.map(length).sum(), 2 * NAMES);
    sum.add(scene.skins.iter().map(|s| s.joints.len()).sum(), takes.joint);

    // Each mesh as often as it is written: once for all nodes that refer to
    // it, or once for each that has a copy of its own.
    let mut written = vec![0usize; scene.meshes.len()];
    for (n, node) in scene.nodes.iter().enumerate() {
        let Some(mesh) = node.mesh.filter(|m| *m < scene.meshes.len()) else { continue };
        match copied(n) {
            Copied::No | Copied::Listed => written[mesh] = written[mesh].max(1),
            copy => {
                written[mesh] += 1;
                let joints = node.skin.and_then(|s| scene.skins.get(s)).map_or(0, |s| s.joints.len());
                sum.add(if copy == Copied::Bound { joints } else { 0 }, takes.joint);
            }
        }
    }
    let morphs = to.capabilities(opts).morph_targets;
    for (mesh, times) in scene.meshes.iter().zip(written) {
        let times = times.max(1);
        sum.add(1, takes.mesh + length(&mesh.name) * NAMES + mesh.target_names.iter().map(String::len).sum::<usize>() * NAMES);
        for p in &mesh.primitives {
            sum.add(times, takes.primitive);
            let (base, moved) = numbers(p);
            sum.add(times, base.saturating_mul(takes.geometry));
            // Where they aren't written the writer's copy of the scene has them.
            sum.add(if morphs { times } else { 1 }, moved.saturating_mul(if morphs { takes.geometry } else { 2 }));
            sum.add(times.saturating_mul(p.targets.len()), takes.target);
        }
    }

    // Animation. A USD file holds the first clip, and of the others at most what
    // moves a skeleton or a morph target.
    let usd = matches!(to, MeshFormat::Usdz | MeshFormat::Usda | MeshFormat::Usdc);
    let joints: std::collections::HashSet<usize> = scene.skins.iter().flat_map(|s| s.joints.iter().copied()).collect();
    let skeletons: usize = scene.skins.iter().map(|s| s.joints.len()).sum();
    // A key of an FBX in text is some thirty digits, of twelve bytes in binary.
    let keyed = |bytes: usize| if to == MeshFormat::Fbx && opts.fbx_encoding == FbxEncoding::Ascii { bytes.saturating_mul(3) / 2 } else { bytes };
    if to == MeshFormat::Fbx {
        sum.add(1, keyed(keys_beside(scene)));
    }
    for (clip, a) in scene.animations.iter().enumerate() {
        sum.add(length(&a.name), NAMES);
        let kept = |c: &&Channel| !usd || clip == 0 || opts.clips_for(to) == UsdClips::All && (c.path == AnimPath::Weights || joints.contains(&c.node));
        let bytes = |channels: &mut dyn Iterator<Item = &Channel>| channels.map(|c| 80 + 4 * (c.times.len() + c.values.len())).sum::<usize>();
        // The writer's copy of the scene has them all.
        sum.add(bytes(&mut a.channels.iter()), 2);
        sum.add(bytes(&mut a.channels.iter().filter(kept)), takes.keys);
        let times = || pose::resample_times(scene, clip, opts.key_rate()).len();
        // Every spline is keyed before the clips let go what they can't switch.
        if usd && (clip == 0 || opts.clips_for(to) == UsdClips::All) {
            let targets = |c: &Channel| scene.nodes.get(c.node).and_then(|n| scene.meshes.get(n.mesh?)).map_or(0, |m| m.target_count());
            let splines = a.channels.iter().filter(|c| c.interpolation == Interpolation::CubicSpline);
            let numbers: usize = splines.map(|c| 1 + c.stride(targets(c))).sum();
            if numbers > 0 {
                sum.add(times(), numbers.saturating_mul(SPLINE));
            }
        }
        let channels = a.channels.iter().filter(kept).count();
        if channels == 0 {
            continue;
        }
        sum.add(channels, takes.channel);
        match to {
            MeshFormat::Fbx | MeshFormat::Dae => sum.add(times(), keyed(keyed_anew(scene, a))),
            _ if usd && skeletons > 0 => sum.add(times(), skeletons.saturating_mul(JOINT_POSE)),
            _ => {}
        }
    }

    // Of a metallic-roughness map a Phong material keeps the mean.
    if to.capabilities(opts).materials == MaterialSupport::Phong {
        let maps = scene.materials.iter().filter_map(|m| scene.images.get(scene.textures.get(m.metallic_roughness_texture.as_ref()?.texture)?.image));
        sum.add(maps.map(|i| normalize::pixels_in(&i.data, i.format)).max().unwrap_or(0), PIXEL);
    }
    sum.0.saturating_add(sum.0 / 4)
}

/// What `clip` takes in an FBX or a Collada file for each time it is keyed at
/// anew. An FBX may have more keys than that, and shares this out among them.
pub(super) fn keyed_anew(scene: &Scene, clip: &Animation) -> usize {
    let nodes: std::collections::BTreeSet<usize> = clip.channels.iter().filter(|c| c.path != AnimPath::Weights).map(|c| c.node).collect();
    let weights = clip.channels.iter().filter(|c| c.path == AnimPath::Weights).filter_map(|c| scene.nodes.get(c.node)?.mesh);
    let weights: usize = weights.filter_map(|m| scene.meshes.get(m)).map(|m| m.target_count() * m.primitives.len().max(1)).sum();
    nodes.len().saturating_mul(POSE).saturating_add(weights.saturating_mul(WEIGHT))
}

/// What an FBX of `scene` may take for more keys than that, so that a blow of a
/// fifth of a second is exact in a file that has nothing but such: 512 more times
/// of each clip, or 8 MiB in all where that is less.
pub(super) fn keys_beside(scene: &Scene) -> usize {
    let each = scene.animations.iter().fold(0usize, |sum, clip| sum.saturating_add(keyed_anew(scene, clip) / REFINED));
    each.saturating_mul(512).min(8 << 20)
}

/// Bytes, added up without wrapping.
struct Sum(usize);

impl Sum {
    fn add(&mut self, count: usize, each: usize) {
        self.0 = self.0.saturating_add(count.saturating_mul(each));
    }
}
