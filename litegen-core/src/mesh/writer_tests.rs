//! What each writer makes of models built the ways exporters build them: bones
//! under the mesh, props in the hand, scaled and mirrored armatures, groups
//! between joints; and names, alphas and maps that one format takes otherwise
//! than another.
//!
//! What is drawn is judged by an evaluator of its own, which goes by the letter
//! of glTF 2.0: a skinned vertex is placed by its joints alone (§3.7.3.3), and
//! the side a triangle shows is decided by the determinant of its NODE's global
//! transform (§3.7.4). [`pose`](super::pose) serves the writers, so a rule it
//! got wrong would be wrong on both sides of a comparison made with it.

use super::math::{self, Mat4};
use super::package::MemorySidecars;
use super::scene::{AnimPath, Animation, Channel, Interpolation, Material, MorphTarget, Node, Primitive, Scene, SceneMesh, Skin, SkinWeights, Transform};
use super::{pose, read_scene, write_scene, MeshFormat, SceneRead, SceneWrite, UsdClips, WriteOptions};

/// What is drawn, summed up so that nothing about it depends on the order a
/// file lists its parts in: the volume its triangles enclose (negative for a
/// solid that shows its inside), their area, its centre, and its bounds.
#[derive(Debug, Clone, Copy)]
struct Shape {
    volume: f64,
    area: f64,
    centre: [f64; 3],
    lo: [f64; 3],
    hi: [f64; 3],
}

impl Shape {
    /// The largest difference between the two, as a share of the size of what
    /// they draw.
    fn apart(&self, other: &Shape) -> f64 {
        let size = (0..3).map(|k| self.hi[k] - self.lo[k]).fold(1e-9, f64::max);
        let mut worst = ((self.volume - other.volume).abs() / size.powi(3)).max((self.area - other.area).abs() / size.powi(2));
        for (a, b) in [(self.centre, other.centre), (self.lo, other.lo), (self.hi, other.hi)] {
            worst = (0..3).map(|k| (a[k] - b[k]).abs() / size).fold(worst, f64::max);
        }
        worst
    }
}

/// `s` at rest, or `at` a time of one of its clips; of the nodes named `only`,
/// when it is given.
fn shape(s: &Scene, at: Option<(usize, f32)>, only: Option<&str>) -> Shape {
    let posed = at.map_or_else(|| pose::default_pose(s), |(clip, t)| pose::sample_pose(s, clip, t));
    let world = super::scene::world_from_locals(s, &posed.locals());
    let (mut volume, mut area, mut centre) = (0.0, 0.0, [0.0; 3]);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for n in s.topological_order() {
        let node = &s.nodes[n];
        let Some(mesh) = node.mesh.map(|m| &s.meshes[m]) else { continue };
        if only.is_some_and(|name| !node.name.as_deref().is_some_and(|n| n.starts_with(name))) {
            continue;
        }
        let shows_inside = math::det3(&math::upper3(&world[n])) < 0.0;
        for p in &mesh.primitives {
            let place = |v: usize| -> [f64; 3] {
                let mut q = p.positions[v].map(f64::from);
                for (target, w) in p.targets.iter().zip(&posed.weights[n]) {
                    (0..3).for_each(|k| q[k] += f64::from(*w) * f64::from(target.positions[v][k]));
                }
                match (node.skin.map(|k| &s.skins[k]), &p.skin) {
                    (Some(skin), Some(sw)) => {
                        let (joints, weights) = sw.vertex(v);
                        let sum: f64 = weights.iter().map(|w| f64::from(*w)).sum();
                        let mut out = [0.0; 3];
                        for (j, w) in joints.iter().zip(weights) {
                            let j = usize::from(*j);
                            let m = math::mat_mul(&world[skin.joints[j]], &skin.inverse_bind_matrices[j]);
                            let at = math::transform_point_f64(&m, q);
                            (0..3).for_each(|k| out[k] += f64::from(*w) / sum * at[k]);
                        }
                        out
                    }
                    _ => math::transform_point_f64(&world[n], q),
                }
            };
            for t in p.indices.chunks_exact(3) {
                let [a, mut b, mut c] = [t[0], t[1], t[2]].map(|v| place(v as usize));
                if shows_inside {
                    std::mem::swap(&mut b, &mut c);
                }
                let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
                let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let twice = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
                volume += (0..3).map(|k| a[k] * cross[k]).sum::<f64>() / 6.0;
                area += twice / 2.0;
                for k in 0..3 {
                    centre[k] += twice / 2.0 * (a[k] + b[k] + c[k]) / 3.0;
                    lo[k] = lo[k].min(a[k]).min(b[k]).min(c[k]);
                    hi[k] = hi[k].max(a[k]).max(b[k]).max(c[k]);
                }
            }
        }
    }
    assert!(area > 0.0, "nothing of {only:?} is drawn");
    Shape { volume, area, centre: centre.map(|c| c / area), lo, hi }
}

/// A closed box, `lo` to `hi`, its corners shared and its faces out.
fn solid(lo: [f32; 3], hi: [f32; 3]) -> Primitive {
    let at = |i: usize| [0, 1, 2].map(|k| if i >> k & 1 == 1 { hi[k] } else { lo[k] });
    let faces = [[0u32, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    Primitive { positions: (0..8).map(at).collect(), indices: faces.iter().flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3]]).collect(), ..Default::default() }
}

fn moved(translation: [f64; 3]) -> Transform {
    Transform::Trs { translation, rotation: math::QUAT_IDENTITY, scale: [1.0; 3] }
}

fn scaled(translation: [f64; 3], scale: [f64; 3]) -> Transform {
    Transform::Trs { translation, rotation: math::QUAT_IDENTITY, scale }
}

fn turns(node: usize, axis: [f64; 3], keys: &[(f32, f64)]) -> Channel {
    Channel {
        node,
        path: AnimPath::Rotation,
        interpolation: Interpolation::Linear,
        times: keys.iter().map(|k| k.0).collect(),
        values: keys.iter().flat_map(|k| math::quat_from_axis_angle(axis, k.1.to_radians()).map(|v| v as f32)).collect(),
    }
}

fn slides(node: usize, path: AnimPath, keys: &[(f32, [f32; 3])]) -> Channel {
    Channel { node, path, interpolation: Interpolation::Linear, times: keys.iter().map(|k| k.0).collect(), values: keys.iter().flat_map(|k| k.1).collect() }
}

// The rig's nodes.
const ARMATURE: usize = 0;
const HIP: usize = 1;
const HAND: usize = 2;
const BODY: usize = 3;
const HAT: usize = 4;

/// A column two units high on two joints, and a hat on the upper one, under an
/// armature that stands at `armature`:
///
/// ```text
/// armature ── hip (y 0.5) ── hand (y 1.5) ── hat (y 2)
///         └── body, bound to hip and hand as they stand in the armature
/// ```
///
/// Two clips of a second: "wave" turns the hand, "nod" the hip.
fn rig(armature: Transform) -> Scene {
    let mut column = solid([-0.2, 0.0, -0.3], [0.2, 2.0, 0.3]);
    let upper: Vec<bool> = column.positions.iter().map(|p| p[1] > 1.0).collect();
    column.skin =
        Some(SkinWeights { influences: 4, joints: upper.iter().flat_map(|&u| [u16::from(u), 0, 0, 0]).collect(), weights: [1.0, 0.0, 0.0, 0.0].repeat(8) });
    column.material = Some(0);
    let mut brim = solid([-0.4, 0.0, -0.4], [0.4, 0.2, 0.5]);
    brim.material = Some(1);
    let flat = |name: &str| Material { name: Some(name.into()), metallic: 0.0, roughness: 1.0, ..Default::default() };
    let mesh = |name: &str, p: Primitive| SceneMesh { name: Some(name.into()), primitives: vec![p], ..Default::default() };
    let node = |name: &str, transform: Transform, children: Vec<usize>| Node { name: Some(name.into()), transform, children, ..Default::default() };
    let mut s = Scene {
        materials: vec![flat("cloth"), flat("felt")],
        meshes: vec![mesh("column", column), mesh("brim", brim)],
        nodes: vec![
            node("armature", armature, vec![HIP, BODY]),
            node("hip", moved([0.0, 0.5, 0.0]), vec![HAND]),
            node("hand", moved([0.0, 1.0, 0.0]), vec![HAT]),
            node("body", Transform::default(), vec![]),
            node("hat", moved([0.0, 0.5, 0.0]), vec![]),
        ],
        roots: vec![ARMATURE],
        skins: vec![Skin {
            joints: vec![HIP, HAND],
            inverse_bind_matrices: vec![math::translation([0.0, -0.5, 0.0]), math::translation([0.0, -1.5, 0.0])],
            ..Default::default()
        }],
        ..Default::default()
    };
    (s.nodes[BODY].mesh, s.nodes[BODY].skin, s.nodes[HAT].mesh) = (Some(0), Some(0), Some(1));
    let clip = |name: &str, channels: Vec<Channel>| Animation { name: Some(name.into()), channels };
    s.animations = vec![
        clip("wave", vec![turns(HAND, [0.0, 0.0, 1.0], &[(0.0, 0.0), (1.0, 60.0)])]),
        clip(
            "nod",
            vec![
                turns(HIP, [1.0, 0.0, 0.0], &[(0.0, 0.0), (1.0, 40.0)]),
                slides(HIP, AnimPath::Translation, &[(0.0, [0.0, 0.5, 0.0]), (1.0, [0.6, 0.5, 0.0])]),
            ],
        ),
    ];
    s.validate().unwrap();
    s
}

/// Every format that keeps a skeleton and its clips, all of them.
const RIGGED: [MeshFormat; 7] = [MeshFormat::Glb, MeshFormat::Gltf, MeshFormat::Fbx, MeshFormat::Dae, MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz];
/// And the ones that hold a model as it stands.
const POSED: [MeshFormat; 4] = [MeshFormat::Obj, MeshFormat::Stl, MeshFormat::Ply, MeshFormat::ThreeMf];

fn converted(s: &Scene, format: MeshFormat) -> (SceneWrite, SceneRead) {
    let opts = WriteOptions { usd_clips: Some(UsdClips::All), self_contained: true, ..Default::default() };
    let written = write_scene(s, format, opts).unwrap_or_else(|e| panic!("{format}: {e}"));
    let files = &written.package.files;
    let read = read_scene(&files[0].bytes, format, &MemorySidecars { files }).unwrap_or_else(|e| panic!("{format} read back: {e}"));
    (written, read)
}

/// Asserts that `s` looks the same through `format`, at rest and at the start,
/// the middle and the end of every clip, to within a thousandth of its size
/// (Collada and FBX resample a turn; USD keeps a joint's scale as a half).
fn assert_looks_alike(s: &Scene, format: MeshFormat, what: &str) -> (SceneWrite, SceneRead) {
    let (written, read) = converted(s, format);
    let back = &read.scene;
    let at_rest = shape(s, None, None).apart(&shape(back, None, None));
    assert!(at_rest < 1e-3, "{what} as {format}, at rest: {at_rest:.4} apart\n{:?}\n{:?}", shape(s, None, None), shape(back, None, None));
    if RIGGED.contains(&format) {
        for (i, clip) in s.animations.iter().enumerate() {
            let k = back.animations.iter().position(|a| a.name == clip.name).unwrap_or_else(|| panic!("{what} as {format}: no clip {:?}", clip.name));
            let end = clip.time_range().unwrap().1;
            for t in [0.0, 0.5 * end, end] {
                let (want, got) = (shape(s, Some((i, t)), None), shape(back, Some((k, t)), None));
                let apart = want.apart(&got);
                assert!(apart < 1e-3, "{what} as {format}, clip {:?} at {t}: {apart:.4} apart\n{want:?}\n{got:?}", clip.name);
            }
        }
    }
    (written, read)
}

/// The rig as it stands, through everything: what the others are measured by.
#[test]
fn a_plain_rig_looks_the_same_in_every_format() {
    let s = rig(Transform::default());
    assert!(shape(&s, None, None).volume > 0.0, "the source shows its outside");
    for format in RIGGED.into_iter().chain(POSED) {
        assert_looks_alike(&s, format, "the plain rig");
    }
}

/// Three.js documents a SkinnedMesh with its bones inside it
/// (`mesh.add(rootBone)`), so its exporter writes a root that is the mesh and
/// holds the skeleton. As USD that was an empty stage, and no loss was named.
#[test]
fn a_mesh_that_holds_its_own_bones_is_written() {
    let mut s = rig(Transform::default());
    s.nodes[ARMATURE].children = vec![];
    s.nodes[BODY].children = vec![HIP];
    s.roots = vec![ARMATURE, BODY];
    for format in RIGGED.into_iter().chain(POSED) {
        assert_looks_alike(&s, format, "a mesh with its bones inside");
    }
}

/// A skeleton that hangs from no root of the scene has no place in a stage, and
/// nor has the mesh it moves: no file is made, where one without them was.
#[test]
fn a_skeleton_outside_the_scene_makes_no_usd_file() {
    let mut s = rig(Transform::default());
    s.nodes[ARMATURE].children = vec![HIP];
    s.roots = vec![BODY];
    for format in [MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz] {
        let said = write_scene(&s, format, WriteOptions::default()).map(|w| w.losses).unwrap_err().to_string();
        assert!(said.contains("the skeleton of skin 0 hangs from no root"), "{format}: {said}");
    }
}

/// The same node, moved by a clip: glTF leaves a skinned mesh where its joints
/// are, and moves whatever else hangs from its node.
#[test]
fn what_hangs_from_a_skinned_node_moves_with_it() {
    let mut s = rig(Transform::default());
    // The body is a root of its own, the hat hangs from it, and "wave" slides it.
    s.nodes[ARMATURE].children = vec![HIP];
    s.nodes[HAND].children = vec![];
    s.nodes[BODY].children = vec![HAT];
    s.roots = vec![ARMATURE, BODY];
    s.animations.truncate(1);
    s.animations[0].channels.push(slides(BODY, AnimPath::Translation, &[(0.0, [0.0; 3]), (1.0, [3.0, 0.0, 0.0])]));
    for format in RIGGED {
        assert_looks_alike(&s, format, "a hat on a moving skinned node");
    }
}

/// What hangs from a joint follows it in every clip (glTF 2.0
/// §3.7.3.2 has a sword in a hand). A USD file of several clips switches the
/// skeleton's animation and nothing else, so the parts kept the first clip's
/// motion in all of them, and no loss was named.
#[test]
fn a_part_on_a_joint_follows_it_in_every_clip() {
    let mut s = rig(Transform::default());
    // Under a group, mirrored, in two parts, and one straight on a joint.
    s.nodes[HAND].children = vec![5];
    s.nodes.push(Node {
        name: Some("socket".into()),
        transform: Transform::Trs { translation: [0.0, 0.1, 0.2], rotation: math::quat_from_axis_angle([0.0, 1.0, 0.0], 0.5), scale: [1.0; 3] },
        children: vec![HAT],
        ..Default::default()
    });
    s.nodes[HAT].transform = scaled([0.0, 0.5, 0.0], [-1.0, 1.5, 1.0]);
    let mut feather = solid([0.3, 0.2, -0.05], [0.4, 0.9, 0.05]);
    feather.material = Some(0);
    s.meshes[1].primitives.push(feather);
    s.meshes.push(SceneMesh { name: Some("belt".into()), primitives: vec![solid([-0.3, -0.1, -0.4], [0.3, 0.1, 0.4])], ..Default::default() });
    s.nodes[HIP].mesh = Some(2);
    for format in RIGGED {
        let (written, _) = assert_looks_alike(&s, format, "a hat in a socket and a belt on a joint");
        assert!(written.losses.iter().all(|l| l.kind != super::LossKind::Animation), "{format}: {:?}", written.losses);
    }
}

/// And so does a mesh with a skin of its own, whose bones meet in a plain node
/// that hangs from a joint of another. Its skeleton stood under that joint's
/// transform, which is the first clip's in every clip.
#[test]
fn a_skeleton_on_a_joint_of_another_follows_it_in_every_clip() {
    let mut s = rig(Transform::default());
    // hand ── socket ── ear_l, ear_r
    let node = |name: &str, at: [f64; 3], children: Vec<usize>| Node { name: Some(name.into()), transform: moved(at), children, ..Default::default() };
    s.nodes.extend([node("socket", [0.0, 0.7, 0.0], vec![6, 7]), node("ear_l", [-0.3, 0.0, 0.0], vec![]), node("ear_r", [0.3, 0.0, 0.0], vec![])]);
    s.nodes[HAND].children.push(5);
    let mut ears = solid([-0.4, 2.2, -0.1], [0.4, 2.6, 0.1]);
    ears.skin = Some(SkinWeights {
        influences: 4,
        joints: ears.positions.iter().flat_map(|p| [u16::from(p[0] > 0.0), 0, 0, 0]).collect(),
        weights: [1.0, 0.0, 0.0, 0.0].repeat(8),
    });
    s.meshes.push(SceneMesh { name: Some("ears".into()), primitives: vec![ears], ..Default::default() });
    s.skins.push(Skin {
        joints: vec![6, 7],
        inverse_bind_matrices: vec![math::translation([0.3, -2.2, 0.0]), math::translation([-0.3, -2.2, 0.0])],
        ..Default::default()
    });
    s.nodes.push(Node { name: Some("ears".into()), mesh: Some(2), skin: Some(1), ..Default::default() });
    s.nodes[ARMATURE].children.push(8);
    s.animations[1].channels.push(turns(7, [1.0, 0.0, 0.0], &[(0.0, 0.0), (1.0, 30.0)]));
    s.validate().unwrap();
    for format in RIGGED {
        let (written, _) = assert_looks_alike(&s, format, "ears on a head");
        assert!(written.losses.iter().all(|l| l.kind != super::LossKind::Animation), "{format}: {:?}", written.losses);
    }
}

/// A blend shape of such a part moves with it, in the clip that keys it.
#[test]
fn a_part_on_a_joint_keeps_its_blend_shapes() {
    let mut s = rig(Transform::default());
    let flap: Vec<[f32; 3]> = s.meshes[1].primitives[0].positions.iter().map(|p| if p[2] > 0.0 { [0.0, 0.4, 0.0] } else { [0.0; 3] }).collect();
    s.meshes[1].primitives[0].targets = vec![MorphTarget { positions: flap, normals: None }];
    s.meshes[1].target_names = vec!["flap".into()];
    s.meshes[1].weights = vec![0.25];
    s.animations[1].channels.push(Channel {
        node: HAT,
        path: AnimPath::Weights,
        interpolation: Interpolation::Linear,
        times: vec![0.0, 1.0],
        values: vec![0.0, 1.0],
    });
    for format in [MeshFormat::Glb, MeshFormat::Fbx, MeshFormat::Usda, MeshFormat::Usdz] {
        assert_looks_alike(&s, format, "a hat with a flap");
    }
}

/// What a skeleton cannot carry is named: a part whose own node moves keeps the
/// first clip's motion, and so does a light in the hand.
#[test]
fn what_cannot_follow_a_joint_in_every_usd_clip_is_named() {
    let about = |s: &Scene, format: MeshFormat| -> Vec<String> {
        converted(s, format).0.losses.into_iter().filter(|l| l.kind == super::LossKind::Animation).map(|l| format!("{} {}", l.what, l.why)).collect()
    };
    let plain = rig(Transform::default());
    let mut spinning = plain.clone();
    spinning.animations[0].channels.push(turns(HAT, [0.0, 1.0, 0.0], &[(0.0, 0.0), (1.0, 90.0)]));
    let mut lamp = plain.clone();
    lamp.lights = vec![super::scene::Light { name: None, kind: super::scene::LightKind::Point, color: [1.0; 3], intensity: 5.0, range: None }];
    lamp.nodes[HAND].light = Some(0);
    for format in [MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz] {
        assert_eq!(about(&plain, format), [""; 0], "{format}");
        for (what, s, name) in [("a hat that spins", &spinning, "hat"), ("a lamp in the hand", &lamp, "hand")] {
            let said = about(s, format);
            assert!(said.len() == 1 && said[0].contains(name) && said[0].contains("first clip"), "{what} as {format}: {said:?}");
        }
        // One clip has nothing to follow but itself.
        let mut one = spinning.clone();
        one.animations.truncate(1);
        assert_eq!(about(&one, format), [""; 0], "{format}");
        assert_looks_alike(&one, format, "one clip of a hat that spins");
    }
}

/// A triangle shows the side its node's transform turns out (glTF 2.0
/// §3.7.4), so a skinned mesh moved off a mirrored node was inside out.
#[test]
fn a_mirrored_rig_shows_its_outside() {
    let mirror = [-1.0, 1.0, 1.0];
    let under = rig(scaled([0.0; 3], mirror));
    // The body beside the armature, not under it: its node mirrors nothing, so
    // by the rule it shows its inside, and that is what is kept.
    let mut beside = under.clone();
    beside.nodes[ARMATURE].children = vec![HIP];
    beside.roots = vec![ARMATURE, BODY];
    // Bound where it stands in the world, under the mirror and beside it.
    let in_world = |mut s: Scene| {
        for m in &mut s.skins[0].inverse_bind_matrices {
            *m = math::mat_mul(m, &math::scaling(mirror));
        }
        s
    };
    let volume = |s: &Scene, name: &str| shape(s, None, Some(name)).volume;
    assert!(volume(&under, "body") > 0.0 && volume(&beside, "body") < 0.0);
    for (what, s) in [
        ("under the mirror", under.clone()),
        ("beside it", beside.clone()),
        ("bound in the world, under it", in_world(under)),
        ("bound in the world, beside it", in_world(beside)),
    ] {
        for format in RIGGED.into_iter().chain(POSED) {
            assert_looks_alike(&s, format, what);
        }
    }
}

/// The shear of a joint that no translation, rotation and scale can say.
fn sheared() -> Mat4 {
    let turn = math::quat_to_mat(math::quat_from_axis_angle([0.0, 0.0, 1.0], 0.6));
    math::mat_mul(&math::translation([0.0, 1.0, 0.0]), &math::mat_mul(&math::scaling([1.0, 1.4, 1.0]), &turn))
}

/// An animated USD skeleton holds each joint as translation, rotation
/// and scale. One sheared at rest was written as the identity, so its limb
/// collapsed into the joint above; it takes the nearest such transform, as in
/// glTF and FBX, and the loss names it.
#[test]
fn a_sheared_joint_takes_the_nearest_transform_in_an_animated_usd_skeleton() {
    let mut s = rig(Transform::default());
    s.animations.truncate(1);
    s.animations[0].channels = vec![turns(HIP, [1.0, 0.0, 0.0], &[(0.0, 0.0), (1.0, 40.0)])];
    s.nodes[HAND].transform = Transform::Matrix(sheared());
    let mut nearest = s.clone();
    let (translation, rotation, scale) = math::decompose_lossy(&sheared());
    nearest.nodes[HAND].transform = Transform::Trs { translation, rotation, scale };
    for format in [MeshFormat::Glb, MeshFormat::Fbx, MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz] {
        let (written, read) = converted(&s, format);
        for t in [0.0, 0.5, 1.0] {
            let (want, got) = (shape(&nearest, Some((0, t)), Some("body")), shape(&read.scene, Some((0, t)), Some("body")));
            assert!(want.apart(&got) < 2e-3, "{format} at {t}: {:.4} apart\n{want:?}\n{got:?}", want.apart(&got));
        }
        assert!(written.losses.iter().any(|l| l.what.contains("shear") && l.what.contains("hand")), "{format}: {:?}", written.losses);
    }
}

/// And a stretched node between two joints, which bends the joint below it out
/// of any such transform, stays between them: the file is exact, where it was
/// wrong when the clip moved the joint above, and refused when it moved the one
/// below.
#[test]
fn a_stretched_group_between_joints_stays_there() {
    let mut s = rig(Transform::default());
    // hip ── stretch ── hand, the hand turned at rest
    s.nodes.push(Node { name: Some("stretch".into()), transform: scaled([0.0; 3], [1.0, 1.5, 1.0]), children: vec![HAND], ..Default::default() });
    s.nodes[HIP].children = vec![5];
    s.nodes[HAND].transform = Transform::Trs { translation: [0.0, 1.0, 0.0], rotation: math::quat_from_axis_angle([0.0, 0.0, 1.0], 0.5), scale: [1.0; 3] };
    s.animations[0].channels.push(turns(5, [0.0, 1.0, 0.0], &[(0.0, 0.0), (1.0, 25.0)]));
    for format in [MeshFormat::Glb, MeshFormat::Fbx, MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz] {
        let (written, _) = assert_looks_alike(&s, format, "a stretched group");
        assert!(saying(&written, "shear").is_empty() && saying(&written, "group").is_empty(), "{format}: {:?}", written.losses);
    }
}

/// A character that pops in, or is hidden, by a scale of nothing. With
/// a plain node between its joints no USD file was made of it.
#[test]
fn a_rig_scaled_to_nothing_is_written() {
    let grouped = || {
        let mut s = rig(Transform::default());
        s.nodes.push(Node { name: Some("group".into()), transform: moved([0.0, 0.2, 0.0]), children: vec![HAND], ..Default::default() });
        s.nodes[HIP].children = vec![5];
        s.nodes[HAND].transform = moved([0.0, 0.8, 0.0]);
        s
    };
    let mut pops_in = grouped();
    pops_in.animations.truncate(1);
    pops_in.animations[0].channels = vec![
        slides(HIP, AnimPath::Scale, &[(0.0, [0.0; 3]), (1.0, [1.0; 3])]),
        slides(5, AnimPath::Translation, &[(0.0, [0.0, 0.2, 0.0]), (1.0, [0.0, 0.4, 0.0])]),
    ];
    let mut hidden = grouped();
    hidden.nodes[HIP].transform = scaled([0.0, 0.5, 0.0], [0.0; 3]);
    hidden.animations.clear();
    for format in [MeshFormat::Glb, MeshFormat::Fbx, MeshFormat::Dae, MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz] {
        let (_, read) = converted(&pops_in, format);
        for t in [0.5, 1.0] {
            let (want, got) = (shape(&pops_in, Some((0, t)), None), shape(&read.scene, Some((0, t)), None));
            assert!(want.apart(&got) < 2e-3, "{format} at {t}: {:.4} apart\n{want:?}\n{got:?}", want.apart(&got));
        }
        converted(&hidden, format);
    }
}

/// A clip lasts to its last key, whoever holds it. One held only by a
/// node that stays where it is ended with the last key of one that moves.
#[test]
fn a_clip_keeps_its_length_when_a_still_channel_holds_its_end() {
    let mut s = rig(Transform::default());
    s.animations[0].channels.push(slides(HIP, AnimPath::Translation, &[(0.0, [0.0, 0.5, 0.0]), (3.0, [0.0, 0.5, 0.0])]));
    for format in RIGGED {
        let (_, read) = converted(&s, format);
        let ends: Vec<f32> = read.scene.animations.iter().map(|a| a.time_range().unwrap().1).collect();
        assert!(ends.len() == 2 && (ends[0] - 3.0).abs() < 1e-3 && (ends[1] - 1.0).abs() < 1e-3, "{format}: {ends:?}");
    }
}

/// A viewer may read one set of four influences and no more (glTF 2.0
/// §3.7.3.3), so the first set holds a vertex's four strongest.
#[test]
fn the_first_set_of_influences_holds_the_strongest() {
    let mut s = rig(Transform::default());
    for i in 0..6 {
        s.nodes.push(Node { name: Some(format!("finger{i}")), transform: moved([0.0, 0.1 * f64::from(i), 0.0]), ..Default::default() });
        s.nodes[HAND].children.push(5 + i as usize);
        s.skins[0].joints.push(5 + i as usize);
        s.skins[0].inverse_bind_matrices.push(math::translation([0.0, -1.5 - 0.1 * f64::from(i), 0.0]));
    }
    // Weakest first, as the USD and Collada readers keep a file's order.
    let weights: [f32; 8] = [0.01, 0.02, 0.03, 0.04, 0.1, 0.2, 0.25, 0.35];
    let p = &mut s.meshes[0].primitives[0];
    p.skin = Some(SkinWeights { influences: 8, joints: (0..8u16).collect::<Vec<_>>().repeat(8), weights: weights.repeat(8) });
    s.validate().unwrap();
    for format in [MeshFormat::Glb, MeshFormat::Gltf] {
        let (_, read) = assert_looks_alike(&s, format, "eight influences a vertex");
        let sw = read.scene.meshes.iter().flat_map(|m| &m.primitives).find_map(|p| p.skin.as_ref()).unwrap();
        for v in 0..8 {
            let (joints, weights) = sw.vertex(v);
            assert_eq!(joints[..4], [7, 6, 5, 4], "{format}: vertex {v}, by weight {weights:?}");
        }
    }
}

/// The models of an FBX file: by id, the name, the parent and the transform
/// each is given, and the matrices of its bind pose and of its skins.
struct Models {
    placed: std::collections::HashMap<i64, (String, i64, Mat4)>,
    bind_pose: std::collections::HashMap<i64, Mat4>,
    /// Each cluster's bone, `Transform` and `TransformLink`.
    clusters: Vec<(i64, Mat4, Mat4)>,
    /// The model that draws the geometry the clusters' skin deforms.
    skinned: i64,
    /// Each cluster's `TransformAssociateModel`.
    armatures: Vec<Option<Mat4>>,
}

impl Models {
    fn of(fbx: &[u8]) -> Models {
        use super::fbx_dom::ROOT;
        let dom = super::fbx::parse(fbx, super::budget::Budget::leaked()).unwrap();
        let section = |name: &str| dom.child(ROOT, name).unwrap();
        let id = |rec, at: usize| dom.props(rec).unwrap()[at].as_i64().unwrap();
        let matrix = |rec, name: &str| -> Mat4 { dom.f64s(&dom.child_array(rec, name).unwrap().unwrap(), name).unwrap().try_into().unwrap() };
        let links: Vec<(i64, i64)> = dom.children_named(section("Connections"), "C").map(|c| (id(c, 1), id(c, 2))).collect();
        // A bone hangs from its parent model, and from its clusters too.
        let models: Vec<i64> = dom.children_named(section("Objects"), "Model").map(|m| id(m, 0)).collect();
        let parent = |of: i64| links.iter().find(|l| l.0 == of && models.contains(&l.1)).map_or(0, |l| l.1);
        let mut out = Models { placed: Default::default(), bind_pose: Default::default(), clusters: Vec::new(), skinned: 0, armatures: Vec::new() };
        for rec in dom.children_named(section("Objects"), "Model") {
            let number = |prop: &str| -> [f64; 3] {
                let p70 = dom.child(rec, "Properties70").unwrap();
                let of = dom.children_named(p70, "P").map(|p| dom.props(p).unwrap()).find(|v| v[0].as_str().unwrap() == prop).unwrap();
                [4, 5, 6].map(|k| of[k].as_f64().unwrap())
            };
            let turn = math::euler_to_quat(number("Lcl Rotation").map(f64::to_radians), math::EulerOrder::Xyz);
            let name = super::fbx_dom::split_object_name(dom.props(rec).unwrap()[1].as_bytes().unwrap(), dom.encoding).0;
            out.placed.insert(id(rec, 0), (name, parent(id(rec, 0)), math::compose(number("Lcl Translation"), turn, number("Lcl Scaling"))));
        }
        for rec in dom.children_named(section("Objects"), "Deformer").filter(|&d| dom.child(d, "TransformLink").is_some()) {
            // A bone is connected to its cluster, a cluster to its skin.
            let bone = links.iter().find(|l| l.1 == id(rec, 0)).unwrap().0;
            out.clusters.push((bone, matrix(rec, "Transform"), matrix(rec, "TransformLink")));
            out.armatures.push(dom.child(rec, "TransformAssociateModel").map(|_| matrix(rec, "TransformAssociateModel")));
            // Cluster, skin, geometry, model: each hangs from the next.
            let above = |of: i64| links.iter().find(|l| l.0 == of).unwrap().1;
            out.skinned = above(above(above(id(rec, 0))));
        }
        for node in dom.children_named(section("Objects"), "Pose").flat_map(|p| dom.children_named(p, "PoseNode").collect::<Vec<_>>()) {
            out.bind_pose.insert(dom.child_prop(node, "Node").unwrap().unwrap().as_i64().unwrap(), matrix(node, "Matrix"));
        }
        out
    }

    /// Where the file places a model in the world.
    fn world(&self, model: i64) -> Mat4 {
        let (_, parent, local) = &self.placed[&model];
        if *parent == 0 {
            *local
        } else {
            math::mat_mul(&self.world(*parent), local)
        }
    }
}

/// The matrices of an FBX bind pose are "assumed to be defined in the
/// global space" (`FbxPose`), and cover the mesh, its bones and all they hang
/// from. The bones' were the skin's own space instead, so a rig under a scaled
/// armature opened with its body out of size and place in Blender. A rig that
/// stands as it was bound stands, in its file, where its bind pose has it.
#[test]
fn an_fbx_bind_pose_is_where_the_models_stand() {
    let hundredfold = scaled([0.0; 3], [100.0; 3]);
    let small_and_moved = scaled([0.5, 0.2, 0.3], [0.01; 3]);
    let mut placed = rig(scaled([0.0; 3], [0.01; 3]));
    placed.nodes.push(Node { name: Some("placement".into()), transform: scaled([0.05, 0.03, 0.1], [0.5; 3]), children: vec![ARMATURE], ..Default::default() });
    placed.roots = vec![5];
    let mut bound_in_the_world = rig(small_and_moved.clone());
    let out_of_it = math::invert(&small_and_moved.matrix()).unwrap();
    bound_in_the_world.skins[0].inverse_bind_matrices.iter_mut().for_each(|m| *m = math::mat_mul(m, &out_of_it));
    let mut bones_inside = rig(hundredfold.clone());
    bones_inside.nodes[BODY].children = vec![ARMATURE];
    bones_inside.nodes[ARMATURE].children = vec![HIP];
    bones_inside.roots = vec![BODY];
    let mirrored = rig(scaled([0.1, 0.0, 0.0], [-2.0, 2.0, 2.0]));
    for (what, s) in [
        ("as it is", rig(Transform::default())),
        ("under an armature a hundred times the size", rig(hundredfold)),
        ("under one that is small, and moved", rig(small_and_moved)),
        ("under a placement of its own", placed),
        ("bound in the world", bound_in_the_world),
        ("with its bones inside the mesh", bones_inside),
        ("under a mirror", mirrored),
    ] {
        s.validate().unwrap();
        let (written, _) = assert_looks_alike(&s, MeshFormat::Fbx, what);
        let file = Models::of(&written.package.files[0].bytes);
        let same = |a: &Mat4, b: &Mat4| (0..16).all(|k| (a[k] - b[k]).abs() <= 1e-4 * b[k].abs().max(1.0));
        assert!(file.bind_pose.len() >= 4 && file.clusters.len() == 2, "{what}");
        for (model, m) in &file.bind_pose {
            assert!(same(m, &file.world(*model)), "{what}: {:?} is bound at {m:?} and stands at {:?}", file.placed[model].0, file.world(*model));
        }
        let mesh = file.bind_pose[&file.skinned];
        for (bone, transform, link) in &file.clusters {
            assert!(same(link, &file.bind_pose[bone]), "{what}: a cluster's link is not its bone's bind pose");
            assert!(same(&math::mat_mul(link, transform), &mesh), "{what}: a cluster's transform does not take the mesh to its bone");
        }
    }
}

/// Blender's importer before 4.5, its legacy one since, takes the model that the
/// topmost bone hangs from for the armature, and where that stands from each
/// cluster's `TransformAssociateModel`, which Blender's exporter writes. With
/// none it takes the armature's bind matrix, by then a local one, for a global
/// one, so a scale above the armature counted twice: a rig that litegen had
/// placed at a hundredth of its size opened at a ten-thousandth.
#[test]
fn every_fbx_cluster_says_where_its_armature_stands() {
    let mut placed = rig(scaled([0.1, 0.0, 0.0], [0.5; 3]));
    placed.nodes.push(Node { name: Some("placement".into()), transform: scaled([0.05, 0.03, 0.1], [0.01; 3]), children: vec![ARMATURE], ..Default::default() });
    placed.roots = vec![5];
    // Bones that are roots of the scene hang from nothing.
    let mut bare = rig(Transform::default());
    bare.nodes[ARMATURE].children = vec![BODY];
    bare.roots = vec![ARMATURE, HIP];
    for (what, s) in [("under a placement", &placed), ("with its bones at the root", &bare)] {
        let file = Models::of(&converted(s, MeshFormat::Fbx).0.package.files[0].bytes);
        let hip = file.placed.iter().find(|(_, m)| m.0 == "hip").unwrap().1;
        let want = if hip.1 == 0 { math::IDENTITY } else { file.world(hip.1) };
        assert_eq!(file.armatures.len(), 2, "{what}");
        for m in &file.armatures {
            assert!(m.is_some_and(|m| (0..16).all(|k| (m[k] - want[k]).abs() < 1e-6)), "{what}: {m:?}, not {want:?}");
        }
    }
}

/// Blender hangs a skinned mesh from its armature, so
/// what hung from the mesh's model lost it. With its own bones there nothing was
/// drawn (the legacy importer), and a hat that a clip moves with it stood still.
#[test]
fn nothing_hangs_from_a_skinned_mesh_in_an_fbx() {
    let mut bones = rig(Transform::default());
    bones.nodes[ARMATURE].children = vec![];
    bones.nodes[BODY].children = vec![HIP];
    let mut hat = rig(Transform::default());
    hat.nodes[ARMATURE].children = vec![HIP];
    hat.nodes[HAND].children = vec![];
    hat.nodes[BODY].children = vec![HAT];
    for (what, mut s) in [("its bones", bones), ("a hat", hat)] {
        s.roots = vec![ARMATURE, BODY];
        let file = Models::of(&converted(&s, MeshFormat::Fbx).0.package.files[0].bytes);
        let on_it: Vec<&String> = file.placed.values().filter(|m| m.1 == file.skinned).map(|m| &m.0).collect();
        assert!(on_it.is_empty(), "{what}: {on_it:?}");
    }
}

// ─── names, materials and what is said of them ──────────────────────────────

/// `s` as a package of files where the format has one, and read back from it.
fn packaged(s: &Scene, format: MeshFormat) -> (SceneWrite, SceneRead) {
    let opts = WriteOptions { self_contained: false, ..Default::default() };
    let written = write_scene(s, format, opts).unwrap_or_else(|e| panic!("{format}: {e}"));
    let files = &written.package.files;
    let read = read_scene(&files[0].bytes, format, &MemorySidecars { files }).unwrap_or_else(|e| panic!("{format} read back: {e}"));
    (written, read)
}

/// The losses that say `words`, each as one text.
fn saying(written: &SceneWrite, words: &str) -> Vec<String> {
    written.losses.iter().map(|l| format!("{}: {}", l.what, l.why)).filter(|l| l.contains(words)).collect()
}

/// USD plays a blend shape by a token made of its name, and
/// names that are alike in ASCII made one token, so all but the first lost
/// their weights: every kana name of one length, `mouth open` and `mouth_open`.
#[test]
fn blend_shapes_named_alike_in_ascii_keep_their_own_weights() {
    for names in [["あ", "い", "う"], ["mouth open", "mouth_open", "smile"], ["smile:L", "smile L", "smile.L"]] {
        let mut face = solid([-0.5; 3], [0.5; 3]);
        let pushed = |k: usize, p: &[f32; 3]| [0, 1, 2].map(|i| if i == k && p[k] > 0.0 { 0.3 + 0.2 * k as f32 } else { 0.0 });
        face.targets = (0..3).map(|k| MorphTarget { positions: face.positions.iter().map(|p| pushed(k, p)).collect(), normals: None }).collect();
        let mut s = Scene {
            meshes: vec![SceneMesh {
                name: Some("face".into()),
                primitives: vec![face],
                weights: vec![0.0, 0.0, 1.0],
                target_names: names.map(String::from).to_vec(),
            }],
            ..Default::default()
        };
        s.add_root(Node { name: Some("one".into()), mesh: Some(0), ..Default::default() });
        s.add_root(Node {
            name: Some("two".into()),
            mesh: Some(0),
            transform: moved([2.0, 0.0, 0.0]),
            weights: Some(vec![0.5, 0.25, 0.0]),
            ..Default::default()
        });
        s.animations = vec![Animation {
            name: Some("talk".into()),
            channels: vec![Channel {
                node: 0,
                path: AnimPath::Weights,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 1.0],
                values: vec![0.0, 0.0, 1.0, 1.0, 0.5, 0.0],
            }],
        }];
        for format in [MeshFormat::Glb, MeshFormat::Fbx, MeshFormat::Usda, MeshFormat::Usdc, MeshFormat::Usdz] {
            let (_, read) = assert_looks_alike(&s, format, &format!("a face with {names:?}"));
            if format != MeshFormat::Fbx {
                assert!(
                    read.scene.meshes.iter().all(|m| m.target_names == names),
                    "{format}: {:?}",
                    read.scene.meshes.iter().map(|m| &m.target_names).collect::<Vec<_>>()
                );
            }
        }
    }
}

/// A name copied out of a field of fixed length may end in a NUL. A
/// USD crate separates its names by one, so it refused the model whole.
#[test]
fn a_nul_in_a_name_refuses_no_format() {
    use super::scene::{Camera, Light, LightKind, Projection};
    let mut s = rig(Transform::default());
    s.meshes[1].primitives[0].targets = vec![MorphTarget { positions: vec![[0.0, 0.1, 0.0]; 8], normals: None }];
    s.meshes[1].target_names = vec!["flap\0".into()];
    s.lights = vec![Light { name: None, kind: LightKind::Point, color: [1.0; 3], intensity: 5.0, range: None }];
    s.cameras = vec![Camera { name: None, projection: Projection::Perspective { yfov: 0.8, aspect: Some(1.5), znear: 0.1, zfar: Some(50.0) } }];
    s.add_root(Node { name: Some("lamp".into()), light: Some(0), ..Default::default() });
    s.add_root(Node { name: Some("eye".into()), camera: Some(0), ..Default::default() });
    let names = s.nodes.iter_mut().map(|n| &mut n.name).chain(s.materials.iter_mut().map(|m| &mut m.name)).chain(s.meshes.iter_mut().map(|m| &mut m.name));
    let names = names.chain(s.animations.iter_mut().map(|a| &mut a.name)).chain(s.skins.iter_mut().map(|k| &mut k.name));
    let names = names.chain(s.lights.iter_mut().map(|l| &mut l.name)).chain(s.cameras.iter_mut().map(|c| &mut c.name));
    for name in names.chain([&mut s.name]) {
        *name = Some(format!("{}\0", name.as_deref().unwrap_or("x")));
    }
    for format in RIGGED.into_iter().chain(POSED) {
        let (written, read) = converted(&s, format);
        let (want, got) = (shape(&s, None, None), shape(&read.scene, None, None));
        assert!(want.apart(&got) < 1e-3, "{format}");
        if format == MeshFormat::Usda {
            let text = String::from_utf8(written.package.files[0].bytes.clone()).unwrap();
            assert!(!text.contains('\0') && !text.contains("\\x00"), "a layer Apple's usdcat makes no crate of");
        }
    }
}

/// Two boxes, each with a picture of its own under one of `names`.
fn pictures(names: [&str; 2]) -> Scene {
    use super::scene::{Image, ImageFormat, Texture, TextureRef};
    let mut s = Scene::default();
    for (i, name) in names.into_iter().enumerate() {
        let mut p = solid([i as f32 * 2.0, 0.0, 0.0], [i as f32 * 2.0 + 1.0, 1.0, 1.0]);
        p.uvs = vec![p.positions.iter().map(|p| [p[0].fract(), p[1]]).collect()];
        p.material = Some(i);
        let colour = [[200u8, 20, 20, 255], [20, 20, 200, 255]][i];
        s.images.push(Image { name: Some(name.into()), format: ImageFormat::Png, data: super::fixtures::encode_png(2, 2, &colour.repeat(4)) });
        s.textures.push(Texture { name: None, image: i, sampler: Default::default() });
        let map = TextureRef { texture: i, uv_set: 0, transform: None };
        s.materials.push(Material { name: Some(format!("m{i}")), base_color_texture: Some(map), metallic: 0.0, roughness: 1.0, ..Default::default() });
        s.meshes.push(SceneMesh { name: Some(format!("box{i}")), primitives: vec![p], ..Default::default() });
        s.add_root(Node { name: Some(format!("node{i}")), mesh: Some(i), ..Default::default() });
    }
    s
}

/// Two names that differ in case are one file on macOS and Windows,
/// so whatever unpacks a model (Blender's "unpack all", an unzipped package)
/// would write one picture over the other.
#[test]
fn pictures_whose_names_differ_in_case_are_two_files() {
    let s = pictures(["Body", "body"]);
    for format in [MeshFormat::Gltf, MeshFormat::Obj, MeshFormat::Dae, MeshFormat::Usda, MeshFormat::Fbx] {
        let (written, _) = packaged(&s, format);
        let mut names: Vec<String> = if format == MeshFormat::Fbx {
            let dom = super::fbx::parse(&written.package.files[0].bytes, super::budget::Budget::leaked()).unwrap();
            let objects = dom.child(super::fbx_dom::ROOT, "Objects").unwrap();
            dom.children_named(objects, "Video").map(|v| dom.child_prop(v, "RelativeFilename").unwrap().unwrap().as_str().unwrap().into_owned()).collect()
        } else {
            written.package.files.iter().map(|f| f.path.clone()).filter(|p| p.ends_with(".png")).collect()
        };
        names.iter_mut().for_each(|n| *n = n.to_ascii_lowercase());
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 2, "{format}: {names:?}");
    }
}

/// The parts of a segmented model are named on its nodes
/// (`normalize::name_parts`). OBJ and 3MF, which have no nodes, named each by
/// its mesh, so the labels were gone, or by nothing.
#[test]
fn a_part_has_its_nodes_name_in_obj_and_3mf() {
    let car = |meshes: [Option<&str>; 2], nodes: [Option<&str>; 3]| {
        let mesh = |name: Option<&str>, p: Primitive| SceneMesh { name: name.map(Into::into), primitives: vec![p], ..Default::default() };
        let mut s =
            Scene { meshes: vec![mesh(meshes[0], solid([0.0; 3], [0.2, 0.5, 0.5])), mesh(meshes[1], solid([0.0; 3], [1.0, 0.5, 2.0]))], ..Default::default() };
        for (i, name) in nodes.into_iter().enumerate() {
            s.add_root(Node {
                name: name.map(Into::into),
                mesh: Some(usize::from(i == 2)),
                transform: moved([i as f64 * 1.5, 0.0, 0.0]),
                ..Default::default()
            });
        }
        s
    };
    let parts = |s: &Scene, format: MeshFormat| -> Vec<String> {
        let read = assert_looks_alike(s, format, "a car").1.scene;
        // The objects of an OBJ, and what the one object of a 3MF is put
        // together from: a slicer lists either as the parts.
        let parts = if format == MeshFormat::ThreeMf { &read.nodes[read.roots[0]].children } else { &read.roots };
        parts.iter().map(|&n| read.nodes[n].name.clone().unwrap_or_default()).collect()
    };
    let labels = [Some("wheel_left"), Some("wheel_right"), Some("body")];
    for format in [MeshFormat::Obj, MeshFormat::ThreeMf] {
        for meshes in [[Some("Cylinder.003"), Some("geometry_0")], [None, None]] {
            assert_eq!(parts(&car(meshes, labels), format), ["wheel_left", "wheel_right", "body"], "{format}, meshes named {meshes:?}");
        }
        // With no label there is the mesh's name to go by.
        let unlabelled = parts(&car([Some("wheel"), Some("body")], [None; 3]), format);
        assert!(unlabelled[0].starts_with("wheel") && unlabelled[1].starts_with("wheel") && unlabelled[2] == "body", "{format}: {unlabelled:?}");
    }
    // One part of two materials is one object.
    let mut two_tone = car([Some("Cylinder.003"), None], labels);
    let mut hub = solid([0.2, 0.1, 0.1], [0.3, 0.4, 0.4]);
    (hub.material, two_tone.meshes[0].primitives[0].material) = (Some(1), Some(0));
    two_tone.meshes[0].primitives.push(hub);
    two_tone.materials = ["rubber", "steel"].map(|n| Material { name: Some(n.into()), ..Default::default() }).to_vec();
    assert_eq!(parts(&two_tone, MeshFormat::Obj), ["wheel_left", "wheel_right", "body"]);
    let (written, _) = packaged(&two_tone, MeshFormat::Obj);
    let text = String::from_utf8(written.package.files[0].bytes.clone()).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with("o ")).collect::<Vec<_>>(), ["o wheel_left", "o wheel_right", "o body"]);
}

/// glTF multiplies an emission map by the emissive factor, which is
/// black unless the file says otherwise. An MTL's map is a glow of its own.
#[test]
fn an_emission_map_that_is_switched_off_lights_nothing() {
    use super::scene::TextureRef;
    let mut off = pictures(["paint", "glow"]);
    off.materials[0].emissive_texture = Some(TextureRef { texture: 1, uv_set: 0, transform: None });
    let mut on = off.clone();
    on.materials[0].emissive = [1.0; 3];
    for format in [MeshFormat::Glb, MeshFormat::Obj, MeshFormat::Fbx, MeshFormat::Dae, MeshFormat::Usda] {
        let glows = |s: &Scene| {
            let read = packaged(s, format).1.scene;
            read.materials.iter().any(|m| m.emissive_texture.is_some() && m.emissive != [0.0; 3])
        };
        assert!(!glows(&off) && glows(&on), "{format}");
    }
    let mtl = |s: &Scene| String::from_utf8(packaged(s, MeshFormat::Obj).0.package.files[1].bytes.clone()).unwrap();
    assert!(!mtl(&off).contains("map_Ke") && mtl(&on).contains("map_Ke"));
}

/// A box in vertex colours of alpha `vertex`, under a material that takes
/// alpha as `mode` does and has a factor of alpha `factor`; or under none.
fn veiled(mode: Option<super::scene::AlphaMode>, factor: f32, vertex: f32) -> Scene {
    let mut p = solid([0.0; 3], [1.0; 3]);
    p.colors = Some(vec![[0.5, 0.5, 0.5, vertex]; 8]);
    let mut s = Scene::default();
    if let Some(alpha_mode) = mode {
        s.materials.push(Material { base_color: [1.0, 1.0, 1.0, factor], alpha_mode, alpha_cutoff: 0.5, metallic: 0.0, roughness: 1.0, ..Default::default() });
        p.material = Some(0);
    }
    s.meshes.push(SceneMesh { primitives: vec![p], ..Default::default() });
    s.add_root(Node { mesh: Some(0), ..Default::default() });
    s
}

/// glTF ignores the alpha of an OPAQUE material, and by the
/// cutoff draws a MASK one or not at all (§3.9.4). A Collada and a PLY file
/// held what it ignores, and SceneKit, Blender and assimp draw it.
#[test]
fn vertex_alpha_is_what_gltf_draws() {
    use super::scene::AlphaMode::{Blend, Mask, Opaque};
    // The mode, the factor's alpha, the vertices', and theirs in the file.
    let alike = [(Some(Opaque), 0.5, 0.25, 1.0), (Some(Mask), 1.0, 0.75, 1.0), (Some(Mask), 0.5, 0.75, 0.0)];
    let collada = [(None, 1.0, 0.25, 1.0), (Some(Blend), 1.0, 0.25, 0.25), (Some(Blend), 0.5, 0.25, 0.25)];
    // PLY has no material: the factor goes with the vertices, and what a file
    // with none says of its vertices stays (PLY to PLY loses nothing).
    let ply = [(None, 1.0, 0.25, 0.25), (Some(Blend), 1.0, 0.25, 0.25), (Some(Blend), 0.5, 0.5, 0.25)];
    for (format, own) in [(MeshFormat::Dae, collada), (MeshFormat::Ply, ply)] {
        for (mode, factor, vertex, want) in alike.into_iter().chain(own) {
            let (written, read) = packaged(&veiled(mode, factor, vertex), format);
            let colours = read.scene.meshes[0].primitives[0].colors.clone().unwrap_or_default();
            // An opaque PLY may leave the column out.
            let got = colours.first().map_or(1.0, |c| c[3]);
            assert!((got - want).abs() < 0.003, "{format}, {mode:?} at {factor} over {vertex}: {got}, not {want}");
            let said = saying(&written, "vertex colour alpha");
            assert_eq!(said.len(), usize::from(format == MeshFormat::Dae && mode == Some(Blend)), "{format}, {mode:?}: {said:?}");
        }
    }
    // The factor alone, with no vertex colours to multiply.
    for (mode, factor, want) in [(Opaque, 0.0, 1.0), (Mask, 0.6, 1.0), (Mask, 0.3, 0.0), (Blend, 0.4, 0.4)] {
        let mut s = veiled(Some(mode), factor, 1.0);
        s.meshes[0].primitives[0].colors = None;
        s.materials[0].base_color[0] = 0.5;
        let read = packaged(&s, MeshFormat::Ply).1.scene;
        let got = read.meshes[0].primitives[0].colors.as_ref().map_or(1.0, |c| c[0][3]);
        assert!((got - want).abs() < 0.003, "{mode:?} at {factor}: {got}, not {want}");
    }
}

/// Blender's own FBX importer reads metalness and opacity only from
/// Blender's own files, so a metal opens dull there and glass solid.
#[test]
fn what_blender_leaves_out_of_an_fbx_is_named() {
    let mut s = pictures(["a", "b"]);
    let plain = saying(&packaged(&s, MeshFormat::Fbx).0, "Blender");
    assert_eq!(plain, [""; 0]);
    // A material that nothing is drawn with is not in the file.
    s.materials.push(Material { metallic: 1.0, ..Default::default() });
    assert_eq!(saying(&packaged(&s, MeshFormat::Fbx).0, "Blender"), [""; 0]);
    s.materials[0].metallic = 1.0;
    (s.materials[1].alpha_mode, s.materials[1].base_color[3]) = (super::scene::AlphaMode::Blend, 0.5);
    let said = saying(&packaged(&s, MeshFormat::Fbx).0, "Blender");
    assert!(said.len() == 1 && said[0].contains("2 material(s)") && said[0].contains("metal") && said[0].contains("transparen"), "{said:?}");
}

/// Blender takes a normal map from `bump` alone, and not from `norm`.
#[test]
fn a_normal_map_blender_leaves_out_of_an_obj_is_named() {
    use super::scene::TextureRef;
    let mut s = pictures(["paint", "bumps"]);
    assert_eq!(saying(&packaged(&s, MeshFormat::Obj).0, "Blender"), [""; 0]);
    s.materials[0].normal_texture = Some(TextureRef { texture: 1, uv_set: 0, transform: None });
    let said = saying(&packaged(&s, MeshFormat::Obj).0, "Blender");
    assert!(said.len() == 1 && said[0].contains("normal map") && said[0].contains("norm"), "{said:?}");
}

/// One conflict is one loss, and none where the container keeps one
/// of the maps that conflict and not the other.
#[test]
fn a_conflict_of_texture_transforms_is_named_once() {
    use super::scene::{TextureRef, UvTransform};
    let mut s = pictures(["paint", "bumps"]);
    let tiled = UvTransform { offset: [0.0; 2], rotation: 0.0, scale: [4.0, 4.0] };
    s.materials[0].normal_texture = Some(TextureRef { texture: 1, uv_set: 0, transform: Some(tiled) });
    for (format, times) in [
        (MeshFormat::Usda, 1),
        (MeshFormat::Usdc, 1),
        (MeshFormat::Usdz, 1),
        (MeshFormat::Obj, 1),
        (MeshFormat::Fbx, 1),
        // Neither keeps a normal map.
        (MeshFormat::Dae, 0),
        (MeshFormat::ThreeMf, 0),
        (MeshFormat::Glb, 0),
    ] {
        let said = saying(&packaged(&s, format).0, "texture transforms o");
        assert_eq!(said.len(), times, "{format}: {said:?}");
    }
}

/// A part with no normals is flat (glTF 2.0 §3.7.2.1: "client
/// implementations MUST calculate flat normals"), beside a part that has some
/// too. Where one vertex holds one normal, its corners become its own.
#[test]
fn a_part_without_normals_is_flat_beside_one_that_has_them() {
    let mut lit = solid([0.0; 3], [1.0; 3]);
    lit.normals = Some(lit.positions.iter().map(|p| [0, 1, 2].map(|k| if p[k] > 0.5 { 3f32.sqrt().recip() } else { -(3f32.sqrt().recip()) })).collect());
    let facets = solid([2.0, 0.0, 0.0], [3.0, 1.0, 1.0]);
    let mesh = |primitives: Vec<Primitive>| SceneMesh { primitives, ..Default::default() };
    // Two meshes, which PLY merges, and two primitives of one, which FBX does.
    let mut apart = Scene { meshes: vec![mesh(vec![lit.clone()]), mesh(vec![facets.clone()])], ..Default::default() };
    apart.add_root(Node { mesh: Some(0), ..Default::default() });
    apart.add_root(Node { mesh: Some(1), ..Default::default() });
    let mut together = Scene { meshes: vec![mesh(vec![lit, facets])], ..Default::default() };
    together.add_root(Node { mesh: Some(0), ..Default::default() });
    for (format, s) in [(MeshFormat::Ply, &apart), (MeshFormat::Ply, &together), (MeshFormat::Fbx, &together)] {
        let (_, read) = assert_looks_alike(s, format, "a lit box and a flat one");
        let mut faces = 0;
        for p in read.scene.meshes.iter().flat_map(|m| &m.primitives) {
            let normals = p.normals.as_ref().unwrap();
            for t in p.indices.chunks_exact(3).filter(|t| p.positions[t[0] as usize][0] > 1.5) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|v| p.positions[v as usize].map(f64::from));
                let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
                let face = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                for corner in t {
                    let n = normals[*corner as usize];
                    let along: f64 = (0..3).map(|k| face[k] * f64::from(n[k])).sum();
                    assert!(along > 0.999, "{format}: a corner of a face {face:?} has the normal {n:?}");
                }
                faces += 1;
            }
        }
        assert_eq!(faces, 12, "{format}");
    }
}
