//! The layers of an FBX animation stack, blended into its one clip.
//!
//! The files in `testdata/fbx/layers` are ufbx's own, saved by Maya, and
//! `ufbx.txt` is what ufbx v0.23.1 makes of each at ten times between its first
//! and its last key (`testdata/fbx/README.md` says how it was made). The
//! documents built here have numbers small enough to work out by hand.

use super::budget::{Budget, Cost};
use super::fbx;
use super::math::{self, EulerOrder};
use super::package::NoSidecars;
use super::pose;
use super::scene::{AnimPath, Channel, Scene};
use super::{FbxColorSpace, LightUnits, MeshError, SceneRead};

const FILES: [(&str, &[u8]); 7] = [
    ("maya_anim_layers_7500_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layers_7500_ascii.fbx")),
    ("maya_anim_layers_acc_7500_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layers_acc_7500_ascii.fbx")),
    ("maya_anim_layers_over_7500_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layers_over_7500_ascii.fbx")),
    ("maya_anim_layers_over_acc_7500_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layers_over_acc_7500_ascii.fbx")),
    ("maya_anim_layers_over_acc_orders_7500_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layers_over_acc_orders_7500_ascii.fbx")),
    ("maya_anim_layer_anim_7700_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layer_anim_7700_ascii.fbx")),
    ("maya_anim_layer_quat_to_euler_7700_ascii.fbx", include_bytes!("testdata/fbx/layers/maya_anim_layer_quat_to_euler_7700_ascii.fbx")),
];
const UFBX: &str = include_str!("testdata/fbx/layers/ufbx.txt");

fn read(src: &[u8]) -> SceneRead {
    fbx::read_scene(src, &NoSidecars).unwrap_or_else(|e| panic!("{e}"))
}

fn read_within(src: &str, budget: &Budget) -> Result<SceneRead, MeshError> {
    fbx::read_scene_within(src.as_bytes(), &NoSidecars, FbxColorSpace::default(), LightUnits::default(), budget)
}

/// The translation, rotation and scale of node `name` at `t` seconds of the
/// first clip.
fn at(scene: &Scene, name: &str, t: f64) -> ([f64; 3], [f64; 4], [f64; 3]) {
    let node = scene.nodes.iter().position(|n| n.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("no node {name}"));
    pose::sample_pose(scene, 0, t as f32).trs[node].expect("a node of T, R and S")
}

/// How many degrees one turn is from another.
fn apart(a: [f64; 4], b: [f64; 4]) -> f64 {
    2.0 * math::quat_dot(math::quat_normalize(a), math::quat_normalize(b)).abs().min(1.0).acos().to_degrees()
}

fn turn(degrees: [f64; 3], order: EulerOrder) -> [f64; 4] {
    math::euler_to_quat(degrees.map(f64::to_radians), order)
}

/// Within 0.1% of what they cover, between keys as well as at them, every one of
/// ufbx's layered files moves as ufbx moves it: added and mixed, by the angle
/// and by the turn, by the factor, with a weight that fades, and in each of the
/// six rotation orders.
#[test]
fn layered_files_read_as_ufbx_blends_them() {
    let mut compared = 0;
    for (file, bytes) in FILES {
        let r = read(bytes);
        assert_eq!(r.scene.animations.len(), 1, "{file}");
        assert!(r.warnings.iter().all(|w| !w.contains("layer")), "{file}: {:?}", r.warnings);
        let lines: Vec<Vec<&str>> = UFBX.lines().filter(|l| l.starts_with(&format!("{file}|"))).map(|l| l.split('|').collect()).collect();
        assert!(lines.len() >= 10, "{file}: {} lines of ufbx's", lines.len());
        let numbers = |s: &str| -> Vec<f64> { s.split(' ').map(|v| v.parse().unwrap()).collect() };
        // The largest number of each kind in the file: what 0.1% is of.
        let size = |column: usize| lines.iter().flat_map(|l| numbers(l[column])).fold(1e-3, |m: f64, v| m.max(v.abs()));
        let (long, large) = (size(4), size(6));
        for l in &lines {
            let t: f64 = l[3].parse().unwrap();
            let (tr, ro, sc) = at(&r.scene, l[2], t);
            let (want_t, want_r, want_s) = (numbers(l[4]), numbers(l[5]), numbers(l[6]));
            let ctx = format!("{file} {} at {t}: {tr:?} {ro:?} {sc:?}, not {l:?}", l[2]);
            for k in 0..3 {
                assert!((tr[k] - want_t[k]).abs() <= 1e-3 * long, "{ctx}");
                assert!((sc[k] - want_s[k]).abs() <= 1e-3 * large, "{ctx}");
            }
            assert!(apart(ro, [want_r[0], want_r[1], want_r[2], want_r[3]]) < 0.1, "{ctx}");
            compared += 1;
        }
    }
    assert_eq!(compared, UFBX.lines().count(), "every line of ufbx's was looked at");
}

/// The table ufbx's own test holds itself to (`test/test_animation.h`
/// L2773-L2797, `maya_anim_layer_anim`): a box that its first layer lowers by 4
/// in a second, and a second layer, whose weight goes to 100% and back, raises
/// again and tips by 45 degrees.
#[test]
fn a_layer_that_fades_in_and_out_is_followed_frame_by_frame() {
    const LOWERED: [f64; 25] = [
        0.0, 0.305556, 0.555556, 0.75, 0.888889, 0.972222, 1.0, 0.972222, 0.888889, 0.75, 0.555556, 0.305556, 0.0, 0.333333, 0.666667, 1.0, 1.333333, 1.666667,
        2.0, 2.333333, 2.666667, 3.0, 3.333333, 3.666667, 4.0,
    ];
    let scene = read(FILES[5].1).scene;
    for (frame, lowered) in LOWERED.into_iter().enumerate() {
        let (t, r, s) = at(&scene, "pCube1", frame as f64 / 24.0);
        let tipped = 45.0 * if frame <= 12 { frame as f64 / 12.0 } else { (24 - frame) as f64 / 12.0 };
        assert!((t[1] + lowered).abs() < 4e-3 && t[0].abs() + t[2].abs() < 1e-6, "frame {frame}: {t:?}, not -{lowered}");
        assert!(apart(r, turn([tipped, 0.0, 0.0], EulerOrder::Xyz)) < 0.05, "frame {frame}: {r:?}, not {tipped} degrees");
        assert!(s.iter().all(|v| (v - 1.0).abs() < 1e-6), "frame {frame}: {s:?}");
    }
}

// ─── stacks built by hand ───────────────────────────────────────────────────

/// `(seconds, value)`, straight from key to key.
type Keys = &'static [(f64, f64)];

/// What a layer has for one property: a curve on some axes, and the values of
/// the curve node, which an axis without one has.
struct Has {
    property: &'static str,
    values: Option<[f64; 3]>,
    curves: [Option<Keys>; 3],
}

/// A layer: its properties as `Properties70` lines, the curve of its weight,
/// and what it moves.
struct Layer {
    props: &'static str,
    fades: Option<Keys>,
    has: Vec<Has>,
}

const ADD: &str = "";
const ADD_ANGLES: &str = "P: \"RotationAccumulationMode\", \"enum\", \"\", \"\",1";
const ADD_SCALES: &str = "P: \"ScaleAccumulationMode\", \"enum\", \"\", \"\",1";
const REPLACE: &str = "P: \"BlendMode\", \"enum\", \"\", \"\",1";
const MIX: &str = "P: \"BlendMode\", \"enum\", \"\", \"\",2";
const HALF: &str = "P: \"Weight\", \"Number\", \"\", \"A\",50";
const QUARTER: &str = "P: \"Weight\", \"Number\", \"\", \"A\",25";

const ZERO: Option<[f64; 3]> = Some([0.0; 3]);
const ONE: Option<[f64; 3]> = Some([1.0; 3]);

fn has(property: &'static str, values: Option<[f64; 3]>, curves: [Option<Keys>; 3]) -> Has {
    Has { property, values, curves }
}

/// Lcl Translation, Rotation or Scaling along one axis, the others at rest.
fn one_axis(property: &'static str, axis: usize, keys: Keys) -> Has {
    let mut curves = [None; 3];
    curves[axis] = Some(keys);
    has(property, if property == "Lcl Scaling" { ONE } else { ZERO }, curves)
}

fn layer(props: &'static str, has: Vec<Has>) -> Layer {
    Layer { props, fades: None, has }
}

/// A triangle under the model `m`, which has the `Properties70` lines `model`
/// and is moved by one stack of these layers.
fn stack(model: &str, layers: &[Layer]) -> String {
    let lines = |props: &str| props.split(';').filter(|p| !p.is_empty()).map(|p| format!("\t\t\t{}\n", p.trim())).collect::<String>();
    let mut objects = format!(
        "\tModel: 10, \"Model::m\", \"Mesh\" {{\n\t\tProperties70:  {{\n{}\t\t}}\n\t}}\n\tGeometry: 99, \"Geometry::tri\", \"Mesh\" {{\n\t\tVertices: *9 {{\n\t\t\ta: 0,0,0,1,0,0,0,1,0\n\t\t}}\n\t\tPolygonVertexIndex: *3 {{\n\t\t\ta: 0,1,-3\n\t\t}}\n\t}}\n\tAnimationStack: 1, \"AnimStack::take\", \"\" {{\n\t}}\n",
        lines(model)
    );
    let mut links = String::from("\tC: \"OO\",10,0\n\tC: \"OO\",99,10\n");
    let mut next = 1000;
    let mut curve = |objects: &mut String, links: &mut String, keys: Keys, node: i64, axis: &str| {
        next += 1;
        let list = |values: Vec<String>| format!("*{} {{\n\t\t\ta: {}\n\t\t}}", values.len(), values.join(","));
        let times = list(keys.iter().map(|(t, _)| ((t * 46_186_158_000.0).round() as i64).to_string()).collect());
        let values = list(keys.iter().map(|(_, v)| v.to_string()).collect());
        objects.push_str(&format!("\tAnimationCurve: {next}, \"AnimCurve::\", \"\" {{\n\t\tDefault: 0\n\t\tKeyVer: 4009\n\t\tKeyTime: {times}\n\t\tKeyValueFloat: {values}\n\t\tKeyAttrFlags: *1 {{\n\t\t\ta: 4\n\t\t}}\n\t\tKeyAttrDataFloat: *4 {{\n\t\t\ta: 0,0,0,0\n\t\t}}\n\t\tKeyAttrRefCount: *1 {{\n\t\t\ta: {}\n\t\t}}\n\t}}\n", keys.len()));
        links.push_str(&format!("\tC: \"OP\",{next},{node}, \"{axis}\"\n"));
    };
    for (i, l) in layers.iter().enumerate() {
        let (id, fade) = (100 + i as i64, 200 + i as i64);
        objects.push_str(&format!("\tAnimationLayer: {id}, \"AnimLayer::layer {i}\", \"\" {{\n\t\tProperties70:  {{\n{}\t\t}}\n\t}}\n", lines(l.props)));
        links.push_str(&format!("\tC: \"OO\",{id},1\n"));
        if let Some(keys) = l.fades {
            objects.push_str(&format!("\tAnimationCurveNode: {fade}, \"AnimCurveNode::Weight\", \"\" {{\n\t\tProperties70:  {{\n\t\t\tP: \"d|Weight\", \"Number\", \"\", \"A\",100\n\t\t}}\n\t}}\n"));
            links.push_str(&format!("\tC: \"OO\",{fade},{id}\n\tC: \"OP\",{fade},{id}, \"Weight\"\n"));
            curve(&mut objects, &mut links, keys, fade, "d|Weight");
        }
        for (j, h) in l.has.iter().enumerate() {
            let node = 10_000 * (i as i64 + 1) + j as i64;
            let values: String = h
                .values
                .iter()
                .flat_map(|v| ["X", "Y", "Z"].iter().zip(v).map(|(axis, v)| format!("\t\t\tP: \"d|{axis}\", \"Number\", \"\", \"A\",{v}\n")))
                .collect();
            objects.push_str(&format!("\tAnimationCurveNode: {node}, \"AnimCurveNode::N\", \"\" {{\n\t\tProperties70:  {{\n{values}\t\t}}\n\t}}\n"));
            links.push_str(&format!("\tC: \"OO\",{node},{id}\n\tC: \"OP\",{node},10, \"{}\"\n", h.property));
            for (keys, axis) in h.curves.iter().zip(["d|X", "d|Y", "d|Z"]) {
                if let Some(keys) = keys {
                    curve(&mut objects, &mut links, keys, node, axis);
                }
            }
        }
    }
    format!("; FBX 7.4.0 project file\nFBXHeaderExtension:  {{\n\tFBXVersion: 7400\n}}\nGlobalSettings:  {{\n\tProperties70:  {{\n\t\tP: \"UnitScaleFactor\", \"double\", \"Number\", \"\",100\n\t}}\n}}\nObjects:  {{\n{objects}}}\nConnections:  {{\n{links}}}\n")
}

/// Which of a pose's numbers a stack is about.
fn moved(src: &str, t: f64) -> ([f64; 3], [f64; 4], [f64; 3]) {
    at(&read(src.as_bytes()).scene, "m", t)
}

fn close(got: [f64; 3], want: [f64; 3], ctx: &str) {
    assert!((0..3).all(|k| (got[k] - want[k]).abs() <= 2e-3 * want[k].abs().max(1.0)), "{ctx}: {got:?}, not {want:?}");
}

/// Two layers of 100% add up, one of 50% adds half of what it says.
#[test]
fn a_layer_adds_what_its_weight_is_of_it() {
    let lift = |props| {
        stack(
            "P: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",7,7,7",
            &[
                layer("", vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 1.0)])]),
                layer(props, vec![one_axis("Lcl Translation", 1, &[(0.0, 0.0), (0.5, 4.0), (1.0, 2.0)])]),
            ],
        )
    };
    for (props, share) in [(ADD, 1.0), (HALF, 0.5), ("P: \"Weight\", \"Number\", \"\", \"A\",-20", 0.0), ("P: \"Weight\", \"Number\", \"\", \"A\",300", 1.0)] {
        for (t, x, y) in [(0.0, 0.0, 0.0), (0.25, 0.25, 2.0), (0.5, 0.5, 4.0), (1.0, 1.0, 2.0)] {
            close(moved(&lift(props), t).0, [x, y * share, 0.0], &format!("{props} at {t}"));
        }
    }
    // Straight curves added stay straight: no key but theirs.
    let scene = read(lift(ADD).as_bytes()).scene;
    assert_eq!(scene.animations[0].channels.iter().map(|c| c.times.clone()).collect::<Vec<_>>(), [vec![0.0, 0.5, 1.0]]);
}

/// A layer that overrides takes the place of those before it, whatever its
/// weight, and one that mixes by its weight: each on the axes it has.
#[test]
fn a_layer_overrides_or_mixes_with_those_before_it() {
    let over = |props, values| {
        stack(
            "",
            &[
                layer("", vec![has("Lcl Translation", ZERO, [Some(&[(0.0, 0.0), (1.0, 8.0)]), Some(&[(0.0, 4.0), (1.0, 4.0)]), None])]),
                layer(props, vec![has("Lcl Translation", values, [Some(&[(0.0, 100.0), (1.0, 100.0)]), None, None])]),
            ],
        )
    };
    let quarter = Box::leak(format!("{MIX};{QUARTER}").into_boxed_str());
    let weak = Box::leak(format!("{REPLACE};{QUARTER}").into_boxed_str());
    for (props, values, want) in [
        (REPLACE, ZERO, [100.0, 0.0, 0.0]),
        (&*weak, ZERO, [100.0, 0.0, 0.0]),
        // Of the other axes the layer says nothing.
        (REPLACE, None, [100.0, 4.0, 0.0]),
        (&*quarter, ZERO, [0.75 * 4.0 + 25.0, 3.0, 0.0]),
        (&*quarter, None, [0.75 * 4.0 + 25.0, 4.0, 0.0]),
        ("P: \"BlendMode\", \"enum\", \"\", \"\",9", ZERO, [100.0, 0.0, 0.0]),
    ] {
        close(moved(&over(props, values), 0.5).0, want, props);
    }
    let r = read(over(weak, ZERO).as_bytes());
    assert_eq!(r.warnings, ["animation layer \"layer 1\": its Weight is not applied, as it is one that overrides those before it"]);
}

/// Rotations are turned one after the other, in the model's order, or added
/// angle by angle.
#[test]
fn rotations_are_turned_or_their_angles_added() {
    let turned = |props, order: i64| {
        let model = format!("P: \"RotationActive\", \"bool\", \"\", \"\",1;P: \"RotationOrder\", \"enum\", \"\", \"\",{order}");
        stack(
            &model,
            &[
                layer("", vec![one_axis("Lcl Rotation", 0, &[(0.0, 0.0), (1.0, 80.0)])]),
                layer(props, vec![has("Lcl Rotation", ZERO, [None, Some(&[(0.0, 0.0), (1.0, 60.0)]), Some(&[(0.0, 0.0), (1.0, 100.0)])])]),
            ],
        )
    };
    let mix_half = &*Box::leak(format!("{MIX};{HALF}").into_boxed_str());
    let half_angles = &*Box::leak(format!("{ADD_ANGLES};{HALF}").into_boxed_str());
    for (number, order) in [(0, EulerOrder::Xyz), (4, EulerOrder::Zxy), (5, EulerOrder::Zyx)] {
        for t in [0.0, 0.31, 0.77, 1.0] {
            let below = turn([80.0 * t, 0.0, 0.0], order);
            let own = turn([0.0, 60.0 * t, 100.0 * t], order);
            for (props, want) in [
                (ADD, math::quat_mul(below, own)),
                (HALF, math::quat_mul(below, math::slerp(math::QUAT_IDENTITY, own, 0.5))),
                (mix_half, math::slerp(below, own, 0.5)),
                (ADD_ANGLES, turn([80.0 * t, 60.0 * t, 100.0 * t], order)),
                (half_angles, turn([80.0 * t, 30.0 * t, 50.0 * t], order)),
            ] {
                let got = moved(&turned(props, number), t).1;
                assert!(apart(got, want) < 0.1, "{props} in order {number} at {t}: {got:?}, not {want:?}");
            }
        }
    }
}

/// Between two keys a layer may turn all the way round: the angles at its keys
/// say nothing of it.
#[test]
fn a_whole_turn_between_two_keys_is_no_standstill() {
    let src = stack(
        "",
        &[
            layer("", vec![one_axis("Lcl Rotation", 0, &[(0.0, 0.0), (0.1, 720.0)])]),
            layer(ADD, vec![one_axis("Lcl Rotation", 1, &[(0.0, 30.0), (0.1, 30.0)])]),
        ],
    );
    for t in [0.02, 0.0375, 0.06, 0.09] {
        let want = math::quat_mul(turn([7200.0 * t, 0.0, 0.0], EulerOrder::Xyz), turn([0.0, 30.0, 0.0], EulerOrder::Xyz));
        assert!(apart(moved(&src, t).1, want) < 0.2, "at {t}");
    }
}

/// Of a rotation in gimbal lock ufbx gives the whole angle to the last axis of
/// the order, and the angles of the next layer are added to that: numbers from
/// ufbx (`ufbx_eval`).
#[test]
fn angles_are_added_to_a_locked_rotation_as_ufbx_adds_them() {
    let locked = |order: i64| {
        let model = format!("P: \"RotationActive\", \"bool\", \"\", \"\",1;P: \"RotationOrder\", \"enum\", \"\", \"\",{order}");
        let keys = |v: f64| -> Option<Keys> { Some(Box::leak(vec![(0.0, v), (1.0, v)].into_boxed_slice())) };
        let middle = [1, 2, 2, 0, 0, 1][order as usize];
        let mut turned = [30.0; 3];
        turned[middle] = 90.0;
        stack(
            &model,
            &[
                layer("", vec![one_axis("Lcl Rotation", 0, &[(0.0, 0.0), (1.0, 0.0)])]),
                layer(ADD, vec![has("Lcl Rotation", ZERO, turned.map(keys))]),
                layer(
                    ADD_ANGLES,
                    vec![has("Lcl Rotation", ZERO, [Some(&[(0.0, 10.0), (1.0, 40.0)]), Some(&[(0.0, 20.0), (1.0, -5.0)]), Some(&[(0.0, 0.0), (1.0, 25.0)])])],
                ),
            ],
        )
    };
    for (order, want) in LOCKED.into_iter().enumerate() {
        let got = moved(&locked(order as i64), 0.37).1;
        assert!(apart(got, want) < 0.05, "order {order}: {got:?}, not {want:?}");
    }
}

/// Scales are multiplied, a weight being the power, or added, a weight being
/// the share.
#[test]
fn scales_multiply_or_add() {
    let scaled = |props| {
        stack(
            "",
            &[
                layer("", vec![has("Lcl Scaling", ONE, [Some(&[(0.0, 1.0), (1.0, 4.0)]), Some(&[(0.0, 2.0), (1.0, 2.0)]), None])]),
                layer(props, vec![has("Lcl Scaling", ONE, [Some(&[(0.0, 1.0), (1.0, 9.0)]), Some(&[(0.0, -3.0), (1.0, -3.0)]), None])]),
            ],
        )
    };
    let and = |a: &str, b: &str| -> &'static str { Box::leak(format!("{a};{b}").into_boxed_str()) };
    for t in [0.2f64, 0.5, 1.0] {
        let (x, y) = (1.0 + 3.0 * t, 1.0 + 8.0 * t);
        for (props, want) in [
            (ADD, [x * y, -6.0, 1.0]),
            (HALF, [x * y.sqrt(), -2.0 * 3.0f64.sqrt(), 1.0]),
            (and(MIX, HALF), [(x * y).sqrt(), -(6.0f64.sqrt()), 1.0]),
            (ADD_SCALES, [x + y, -1.0, 2.0]),
            (and(ADD_SCALES, HALF), [x + 0.5 * y, 0.5, 1.5]),
            (and(and(MIX, ADD_SCALES), HALF), [0.5 * (x + y), -0.5, 1.0]),
        ] {
            close(moved(&scaled(props), t).2, want, &format!("{props} at {t}"));
        }
    }
}

/// A layer's own curve says how much of it there is, which bends what two
/// straight curves make.
#[test]
fn a_weight_with_a_curve_is_the_weight_at_every_time() {
    let mut fading = layer(HALF, vec![one_axis("Lcl Translation", 1, &[(0.0, 8.0), (1.0, 0.0)])]);
    fading.fades = Some(&[(0.0, 0.0), (1.0, 100.0)]);
    let src = stack("", &[layer("", vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 1.0)])]), fading]);
    for t in [0.0, 0.13, 0.5, 0.81, 1.0] {
        close(moved(&src, t).0, [t, 8.0 * (1.0 - t) * t, 0.0], &format!("at {t}"));
    }
}

/// What a layer holds still counts as well: ufbx has a curve node with no curve
/// at its defaults, those of the first layer in place of the pose the file was
/// saved in.
#[test]
fn a_value_a_layer_holds_is_part_of_the_clip() {
    let src = stack(
        "P: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",7,7,7;P: \"Lcl Scaling\", \"Lcl Scaling\", \"\", \"A\",5,5,5",
        &[
            layer("", vec![has("Lcl Translation", Some([1.0, 0.0, 0.0]), [None; 3]), has("Lcl Scaling", ONE, [None; 3])]),
            layer(ADD, vec![has("Lcl Translation", Some([0.0, 3.0, 0.0]), [None, None, Some(&[(0.0, 0.0), (1.0, 6.0)])])]),
        ],
    );
    let r = read(src.as_bytes());
    let (t, _, s) = at(&r.scene, "m", 0.5);
    close(t, [1.0, 3.0, 3.0], "a node with a curve in one layer");
    close(s, [1.0; 3], "one with none");
    let scale: Vec<&Channel> = r.scene.animations[0].channels.iter().filter(|c| c.path == AnimPath::Scale).collect();
    assert_eq!((scale.len(), scale[0].times.len()), (1, 1), "held by one key");
    // A stack of one layer is read as it always was: what isn't keyed stays as
    // the model has it.
    let one = stack(
        "P: \"Lcl Scaling\", \"Lcl Scaling\", \"\", \"A\",5,5,5",
        &[layer("", vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 1.0)]), has("Lcl Scaling", ONE, [None; 3])])],
    );
    let r = read(one.as_bytes());
    close(at(&r.scene, "m", 0.5).2, [5.0; 3], "one layer");
    assert_eq!(r.scene.animations[0].channels.len(), 1);
}

/// A layer goes onto what the model rests at where the first layer of the stack
/// moves nothing, and a stack of one that moves plays that one, whatever empty
/// layers there are over it.
#[test]
fn an_empty_layer_changes_nothing() {
    let lift = || vec![one_axis("Lcl Translation", 1, &[(0.0, 0.0), (1.0, 2.0)])];
    let model = "P: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",7,7,7";
    let alone = read(stack(model, &[layer("", lift())]).as_bytes());
    let under = read(stack(model, &[layer("", lift()), layer(MIX, vec![]), layer(REPLACE, vec![])]).as_bytes());
    assert!(alone.scene == under.scene && alone.warnings == under.warnings);
    close(moved(&stack(model, &[layer("", lift())]), 1.0).0, [0.0, 2.0, 0.0], "the first layer takes the place of what the model has");
    close(moved(&stack(model, &[layer("", vec![]), layer(ADD, lift())]), 1.0).0, [7.0, 9.0, 7.0], "the second is added to it");
}

/// ufbx plays what the SDK's guide would leave out, and so does this reader,
/// with a word for whoever muted it.
#[test]
fn what_is_not_read_of_a_layer_is_named() {
    let odd = "P: \"Mute\", \"bool\", \"\", \"\",1;P: \"Solo\", \"bool\", \"\", \"\",1;P: \"BlendModeBypass\", \"ULongLong\", \"\", \"\",4;P: \"Weight\", \"Number\", \"\", \"A\",40";
    let two = |first, second| {
        stack(
            "",
            &[
                layer(first, vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 1.0)])]),
                layer(second, vec![one_axis("Lcl Translation", 1, &[(0.0, 0.0), (1.0, 1.0)])]),
            ],
        )
    };
    let r = read(two(odd, ADD).as_bytes());
    close(at(&r.scene, "m", 1.0).0, [1.0, 1.0, 0.0], "both play whole");
    let says = |what: &str| r.warnings.iter().filter(|w| w.starts_with("animation layer \"layer 0\": ") && w.contains(what)).count();
    assert_eq!([says("Weight"), says("Mute"), says("Solo"), says("BlendModeBypass"), r.warnings.len()], [1, 1, 1, 1, 4], "{:?}", r.warnings);
    let mut faded = [
        layer("", vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 1.0)])]),
        layer(ADD, vec![one_axis("Lcl Translation", 1, &[(0.0, 0.0), (1.0, 1.0)])]),
    ];
    faded[0].fades = Some(&[(0.0, 0.0), (1.0, 100.0)]);
    let r = read(stack("", &faded).as_bytes());
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("its Weight is not applied"), "{:?}", r.warnings);
}

/// Layers are blended before the model's pivots and pre-rotation come to it,
/// and for a node whose place depends on its rotation as well.
#[test]
fn layers_blend_before_the_transform_stack() {
    let model = "P: \"RotationActive\", \"bool\", \"\", \"\",1;P: \"PreRotation\", \"Vector3D\", \"Vector\", \"\",90,0,0;P: \"RotationPivot\", \"Vector3D\", \"Vector\", \"\",0,1,0";
    let spin = |props| {
        stack(
            model,
            &[
                layer("", vec![one_axis("Lcl Rotation", 0, &[(0.0, 0.0), (1.0, 90.0)])]),
                layer(props, vec![one_axis("Lcl Rotation", 2, &[(0.0, 0.0), (1.0, 90.0)])]),
            ],
        )
    };
    let pre = math::quat_to_mat(turn([90.0, 0.0, 0.0], EulerOrder::Xyz));
    for t in [0.0, 0.3, 0.5, 0.95] {
        for (props, own) in [
            (ADD, math::quat_mul(turn([90.0 * t, 0.0, 0.0], EulerOrder::Xyz), turn([0.0, 0.0, 90.0 * t], EulerOrder::Xyz))),
            (ADD_ANGLES, turn([90.0 * t, 0.0, 90.0 * t], EulerOrder::Xyz)),
        ] {
            let mut want = math::translation([0.0, 1.0, 0.0]);
            for m in [pre, math::quat_to_mat(own), math::translation([0.0, -1.0, 0.0])] {
                want = math::mat_mul(&want, &m);
            }
            let (tr, ro, _) = moved(&spin(props), t);
            close(tr, [want[12], want[13], want[14]], &format!("{props} at {t}"));
            assert!(apart(ro, math::mat3_to_quat(&math::upper3(&want))) < 0.1, "{props} at {t}: {ro:?}");
        }
    }
}

/// A mesh with one blend-shape channel, a shape at 50% and one at 100%, whose
/// weight these layers move; `keys` are of the channel's percentage.
fn shaped(layers: &[Layer]) -> String {
    let shape = |id: i64, z: f64| {
        format!("\tGeometry: {id}, \"Geometry::s{id}\", \"Shape\" {{\n\t\tIndexes: *1 {{\n\t\t\ta: 2\n\t\t}}\n\t\tVertices: *3 {{\n\t\t\ta: 0,0,{z}\n\t\t}}\n\t}}\n")
    };
    let objects = format!(
        "\tDeformer: 20, \"Deformer::bs\", \"BlendShape\" {{\n\t}}\n\tDeformer: 21, \"SubDeformer::c\", \"BlendShapeChannel\" {{\n\t\tDeformPercent: 10\n\t\tFullWeights: *2 {{\n\t\t\ta: 50,100\n\t\t}}\n\t}}\n{}{}",
        shape(30, 1.0),
        shape(31, 5.0)
    );
    stack("", layers)
        .replace("\tAnimationStack: 1,", &format!("{objects}\tAnimationStack: 1,"))
        .replace("\tC: \"OO\",99,10\n", "\tC: \"OO\",99,10\n\tC: \"OO\",20,99\n\tC: \"OO\",21,20\n\tC: \"OO\",30,21\n\tC: \"OO\",31,21\n")
        .replace(",10, \"DeformPercent\"", ",21, \"DeformPercent\"")
        .replace("d|X", "d|DeformPercent")
}

/// Blend-shape weights are added and mixed like any number, and a shape that is
/// in between takes the blended weight.
#[test]
fn blend_shape_weights_blend_and_drive_the_shapes_in_between() {
    let smile = |values, keys| vec![has("DeformPercent", values, [keys, None, None])];
    let weights = |src: &str, t: f64| {
        let r = read(src.as_bytes());
        let node = r.scene.nodes.iter().position(|n| n.mesh.is_some()).unwrap();
        pose::sample_pose(&r.scene, 0, t as f32).weights[node].clone()
    };
    let up: Option<Keys> = Some(&[(0.0, 0.0), (1.0, 60.0)]);
    let more: Option<Keys> = Some(&[(0.0, 0.0), (1.0, 40.0)]);
    let half = &*Box::leak(format!("{MIX};{HALF}").into_boxed_str());
    for t in [0.0, 0.4, 0.55, 1.0] {
        for (props, percent) in [(ADD, 100.0 * t), (HALF, 80.0 * t), (half, 50.0 * t), (REPLACE, 40.0 * t)] {
            let got = weights(&shaped(&[layer("", smile(ZERO, up)), layer(props, smile(ZERO, more))]), t);
            // Straight up to the shape at 50%, then over to the one at 100%.
            let want = if percent <= 50.0 { [percent / 50.0, 0.0] } else { [2.0 - percent / 50.0, percent / 50.0 - 1.0] };
            assert!((0..2).all(|k| (f64::from(got[k]) - want[k]).abs() < 2e-3), "{props} at {t}: {got:?}, not {want:?}");
        }
    }
    // Held by the first layer at 20%, not at the 10% the file was saved with.
    let got = weights(&shaped(&[layer("", smile(Some([20.0; 3]), None)), layer(ADD, vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 1.0)])])]), 0.5);
    assert!((got[0] - 0.4).abs() < 1e-6 && got[1] == 0.0, "{got:?}");
}

/// Every key of a dense layer stays, exact, under a sparse one.
#[test]
fn a_sparse_layer_leaves_a_dense_one_its_keys() {
    let dense: Keys = Box::leak((0..=240).map(|k| (f64::from(k) / 120.0, f64::from((k * 37) % 11))).collect());
    let src = stack(
        "",
        &[layer("", vec![one_axis("Lcl Translation", 0, dense)]), layer(ADD, vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.003, 1.0), (2.0, 0.0)])])],
    );
    let scene = read(src.as_bytes()).scene;
    let c = &scene.animations[0].channels[0];
    assert_eq!(c.times.len(), 242, "the keys of both, and none more");
    for (t, v) in dense.iter() {
        let raised = if *t <= 1.003 { t / 1.003 } else { (2.0 - t) / 0.997 };
        let k = c.times.iter().position(|x| (f64::from(*x) - t).abs() < 1e-6).unwrap_or_else(|| panic!("no key at {t}"));
        assert!((f64::from(c.values[3 * k]) - v - raised).abs() < 1e-5, "at {t}");
    }
}

/// Held values stay held where every layer holds its own, and jump where one
/// layer moves meanwhile.
#[test]
fn held_curves_blend_into_a_held_one() {
    let two = |under: &str, over: &str| {
        let src = stack(
            "",
            &[
                layer("", vec![one_axis("Lcl Translation", 0, &[(0.0, 0.0), (1.0, 4.0), (2.0, 4.0)])]),
                layer(ADD, vec![one_axis("Lcl Translation", 0, &[(0.0, 1.0), (0.5, 2.0), (2.0, 2.0)])]),
            ],
        );
        // The two curves, in the order they were written.
        let flags = "KeyAttrFlags: *1 {\n\t\t\ta: 4\n";
        src.replacen(flags, &format!("KeyAttrFlags: *1 {{\n\t\t\ta: {under}\n"), 1).replacen(flags, &format!("KeyAttrFlags: *1 {{\n\t\t\ta: {over}\n"), 1)
    };
    let x = |src: &str, t: f64| moved(src, t).0[0];
    let held = two("2", "2");
    assert_eq!([0.0, 0.4, 0.6, 0.9, 1.1, 2.0].map(|t| x(&held, t)), [1.0, 1.0, 2.0, 2.0, 6.0, 6.0]);
    assert!(read(held.as_bytes()).scene.animations[0].channels[0].times == [0.0, 0.5, 1.0]);
    let one_moves = two(" 4", "2");
    for (t, want) in [(0.25, 2.0), (0.49, 2.96), (0.51, 4.04), (1.5, 6.0)] {
        assert!((x(&one_moves, t) - want).abs() < 0.02, "at {t}: {}, not {want}", x(&one_moves, t));
    }
}

/// `count` layers, each with a cubic curve of its own for every axis of one
/// node, and a weight that fades.
fn crowd(count: usize, seconds: f64) -> String {
    let layers: Vec<Layer> = (0..count)
        .map(|i| {
            let keys: Keys = Box::leak(vec![(0.0, i as f64), (seconds, 1.0)].into_boxed_slice());
            Layer { props: ADD, fades: Some(&[(0.0, 0.0), (1.0, 100.0)]), has: vec![has("Lcl Rotation", ZERO, [Some(keys); 3])] }
        })
        .collect();
    stack("", &layers).replace("a: 4\n", "a: 1032\n")
}

/// What a blend costs is paid for before it is done: every layer is looked at
/// for every time between every two keys, and each time is a key.
#[test]
fn a_blend_pays_for_its_looks_and_its_keys() {
    let spent = |src: &str, cost: Cost| {
        let budget = Budget::default();
        read_within(src, &budget).unwrap_or_else(|e| panic!("{e}"));
        budget.spent(cost)
    };
    let (few, many) = (spent(&crowd(4, 3.0), Cost::Evaluations), spent(&crowd(40, 3.0), Cost::Evaluations));
    assert!(few >= 4 * 4 * 90 && many > 8 * few, "{few} looks for four layers, {many} for forty");
    let keys = read_within(&crowd(4, 3.0), &Budget::default()).unwrap().scene.animations[0].channels[0].times.len();
    assert!(keys > 90 && spent(&crowd(4, 3.0), Cost::Keys) >= keys + 4 * (3 * 2 + 2), "{keys} keys in three seconds");
    for (cost, says) in [(Cost::Evaluations, "evaluations"), (Cost::Keys, "animation keys")] {
        let budget = Budget::default().capped(cost, spent(&crowd(4, 3.0), cost) / 2);
        let e = read_within(&crowd(4, 3.0), &budget).map(|_| ()).unwrap_err();
        assert!(matches!(&e, MeshError::Unsupported(m) if m.contains(says) && m.contains("animation")), "{e:?}");
    }
}

/// Of a layered file any piece may be missing or any bit wrong.
#[test]
fn a_broken_layered_file_is_an_error_and_never_a_panic() {
    let whole = FILES[3].1;
    let objects = whole.windows(18).position(|w| w == b"AnimationCurveNode").unwrap();
    for cut in (objects..whole.len()).step_by(211) {
        let _ = fbx::read_scene(&whole[..cut], &NoSidecars);
    }
    for at in (objects..whole.len()).step_by(17) {
        let mut v = whole.to_vec();
        v[at] ^= 1 << (at % 7);
        let _ = fbx::read_scene(&v, &NoSidecars);
    }
}

/// ufbx's rotation at 0.37 s, for the six rotation orders in turn
/// ([`angles_are_added_to_a_locked_rotation_as_ufbx_adds_them`]).
const LOCKED: [[f64; 4]; 6] = [
    [0.0553323884, 0.764164548, -0.0900100925, 0.63630893],
    [0.530290834, 0.482414092, 0.542009506, 0.438513365],
    [0.0479277765, -0.0792161481, 0.756759936, 0.647102874],
    [0.645477618, 0.510096215, 0.383575894, 0.419559328],
    [0.822593712, -0.0133823716, -0.0315809279, 0.56759417],
    [0.460456369, 0.549916844, 0.538182811, 0.442640553],
];
