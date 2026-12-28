//! The `model3d` family's contract, asserted across every 3D row the shipped
//! catalog advertises — vendor rows and mocks alike.
//!
//! `catalog_conformance.rs` carries the original structural checks; this file
//! holds the ones that read the CURRENT spelling of the format param
//! (`output_formats`, via `output_formats_spec`) and the API's served view of
//! it. Its older glb check matches only the superseded scalar `output_format`,
//! which no shipped row uses any more, so on today's catalog it never runs.

use litegen::capabilities::{CapabilityRegistry, MediaType, ModelSchema, ParamSpec};
use litegen::proxy::model3d_convert::{served_output_formats_spec, vendor_jobs_needed};
use litegen::types::{Model3dFormat, DEFAULT_MODEL3D_FORMAT};

fn catalog() -> CapabilityRegistry {
    CapabilityRegistry::shipped()
}

fn model3d(reg: &CapabilityRegistry) -> Vec<&ModelSchema> {
    let rows: Vec<&ModelSchema> = reg.all().filter(|m| m.media_type == MediaType::Model3d).collect();
    assert!(!rows.is_empty(), "the catalog advertises no 3D models");
    rows
}

#[test]
fn every_3d_model_that_declares_formats_can_emit_glb() {
    // GLB is the only container every 3D vendor emits, the conversion source
    // for the rest, and what a caller gets when they name nothing.
    let reg = catalog();
    for m in model3d(&reg) {
        if let Some(spec) = m.output_formats_spec() {
            assert!(spec.enum_values.iter().any(|f| f == DEFAULT_MODEL3D_FORMAT), "{}: output_formats {:?} has no glb", m.id, spec.enum_values);
        }
        assert!(!m.resolve_output_formats(None).is_empty(), "{}: an omitted output_formats must still promise something", m.id);
    }
}

#[test]
fn every_declared_container_is_in_the_3d_vocabulary() {
    let reg = catalog();
    for m in model3d(&reg) {
        let Some(spec) = m.output_formats_spec() else { continue };
        for f in spec.enum_values.iter().chain(&spec.default) {
            assert!(Model3dFormat::parse(f).is_some(), "{}: '{f}' is not a Model3dFormat", m.id);
        }
    }
}

#[test]
fn every_default_format_set_is_satisfiable_by_its_own_model() {
    // A default that needed more vendor jobs than max_items would make every
    // request that omits the param fail validation.
    let reg = catalog();
    for m in model3d(&reg) {
        let Some(spec) = m.output_formats_spec() else { continue };
        let default = m.resolve_output_formats(None);
        if let Some(max) = spec.max_items {
            assert!(
                vendor_jobs_needed(&default) <= max,
                "{}: default {default:?} needs {} vendor jobs but max_items is {max}",
                m.id,
                vendor_jobs_needed(&default)
            );
        }
    }
}

#[test]
fn the_served_format_set_is_a_superset_of_what_the_vendor_emits() {
    // What GET /v1/models/{id} offers a caller must include everything the
    // vendor itself produces, and only add containers litegen derives.
    let reg = catalog();
    for m in model3d(&reg) {
        let Some(native) = m.output_formats_spec() else { continue };
        let served = served_output_formats_spec(&native);
        for f in &native.enum_values {
            assert!(served.enum_values.contains(f), "{}: served set dropped native '{f}'", m.id);
        }
        for f in served.enum_values.iter().filter(|f| !native.enum_values.contains(f)) {
            assert!(served.derivable_values.contains(f), "{}: '{f}' is served but neither native nor derivable", m.id);
        }
        assert_eq!(served.max_items, native.max_items, "{}: max_items is the vendor-job budget, unchanged", m.id);
    }
}

#[test]
fn every_vendor_3d_model_names_its_api_reference() {
    // The URL a maintainer re-reads when a field mapping is questioned — and
    // the one the dashboard links to.
    let reg = catalog();
    for m in model3d(&reg).into_iter().filter(|m| m.provider != "mock") {
        let url = m.docs_url.as_deref().unwrap_or_else(|| panic!("{} has no docs_url", m.id));
        assert!(url.starts_with("https://"), "{}: docs_url {url} is not https", m.id);
    }
}

#[test]
fn a_model_without_a_prompt_field_never_requires_one() {
    let reg = catalog();
    for m in model3d(&reg) {
        if m.prompt.max_length == Some(0) {
            assert!(!m.prompt.required, "{}: requires a prompt it cannot take", m.id);
            assert!(!m.capabilities.text_to_3d, "{}: text-to-3D with no prompt field", m.id);
        }
    }
}

#[test]
fn image_only_models_require_the_image_they_cannot_work_without() {
    let reg = catalog();
    for m in model3d(&reg) {
        // Views drive a multiview model without `init` (validator: no
        // references at all is still refused, there being no text arm).
        if m.capabilities.text_to_3d || m.capabilities.multiview_to_3d || !m.capabilities.image_to_3d {
            continue;
        }
        let init = m.ref_inputs.as_ref().and_then(|r| r.roles.get("init")).unwrap_or_else(|| panic!("{}: image-only with no init role", m.id));
        assert!(init.required && init.min_count >= 1, "{}: image-only but init is optional", m.id);
    }
}

#[test]
fn capability_flags_agree_with_the_declared_params() {
    // `supports_pbr` / `supports_rig` / `supports_texture` are read off the
    // declared Bool params; a non-bool kind would advertise a knob the
    // validator refuses.
    let reg = catalog();
    for m in model3d(&reg) {
        for p in ["pbr", "rig", "texture"] {
            if let Some(spec) = m.params.get(p) {
                assert!(matches!(spec, ParamSpec::Bool(_)), "{}: {p} must be kind: bool", m.id);
            }
        }
    }
}

// ─── Rigging rows (PixelGenie 3D doc §3B) ───────────────────────────────────

fn source_spec(m: &ModelSchema) -> &litegen::capabilities::ParamSpecSourceModel {
    match m.params.get("source_model") {
        Some(ParamSpec::SourceModel(s)) => s,
        other => panic!("{}: source_model is {other:?}", m.id),
    }
}

fn string_enum(m: &ModelSchema, param: &str) -> Vec<String> {
    match m.params.get(param) {
        Some(ParamSpec::String(s)) => s.enum_values.clone(),
        other => panic!("{}: {param} is {other:?}", m.id),
    }
}

/// @see <https://developers.tripo3d.ai/en/docs/animations-rig> (2026-10-30):
/// input "GLB, FBX, OBJ, STL" up to "150 MB"; rig_type biped … aquatic,
/// others; spec tripo, mixamo, actorcore, unity, unreal, vrm; out_format glb,
/// fbx. @see <https://developers.tripo3d.ai/en/pricing>: "Auto Rig / 25",
/// "1 credit = $0.01 USD".
#[test]
fn tripo_rig_takes_what_tripos_rig_endpoint_accepts() {
    let reg = catalog();
    let m = reg.get("tripo/rig").expect("tripo/rig");
    assert_eq!(m.task, litegen::capabilities::ModelTask::Rig);
    let src = source_spec(m);
    assert_eq!(src.formats, ["glb", "fbx", "obj", "stl"]);
    assert_eq!(src.max_bytes, Some(litegen::mesh::MAX_INPUT_BYTES as u64), "Tripo takes 150 MB, litegen's reader less");
    assert_eq!(string_enum(m, "skeleton"), ["humanoid", "quadruped", "hexapod", "octopod", "avian", "serpentine", "aquatic", "other"]);
    assert_eq!(string_enum(m, "joint_naming"), ["vendor", "vrm", "mixamo", "unity", "unreal"]);
    assert!(!m.params.contains_key("height_m"), "Tripo's rig takes no height");
    let formats = m.output_formats_spec().unwrap();
    assert_eq!((formats.enum_values.as_slice(), formats.max_items), (["glb".to_string(), "fbx".to_string()].as_slice(), Some(1)));
    assert!((m.pricing.base_cost_usd - 0.25).abs() < 1e-9);
    assert_eq!(m.prompt.max_length, Some(0), "the rig endpoint has no prompt");
    assert!(m.docs_url.as_deref().is_some_and(|u| u.ends_with("/animations-rig")));
}

/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/meshy/rigging>
/// (2026-10-30): model_url (GLB), height_meters; Meshy's limits
/// (docs.meshy.ai/en/api/rigging): "100 MB as a data URI", "at most 320,000
/// faces", untextured meshes unsuitable. Price: "$0.20 per request".
#[test]
fn fal_meshy_rig_takes_a_textured_glb_within_meshys_limits() {
    let reg = catalog();
    let m = reg.get("fal/meshy-rig").expect("fal/meshy-rig");
    assert_eq!(m.task, litegen::capabilities::ModelTask::Rig);
    let src = source_spec(m);
    assert_eq!(src.formats, ["glb"]);
    assert_eq!((src.max_bytes, src.max_faces, src.requires_texture), (Some(100_000_000), Some(320_000), true));
    assert!(matches!(m.params.get("height_m"), Some(ParamSpec::Float(_))));
    // §3B: "A model lists the ones it rigs in `enum_values`" — Meshy on fal
    // rigs humanoids ("Non-humanoid assets" are unsuitable), so a request
    // naming `skeleton: humanoid` is served, not refused.
    assert_eq!(string_enum(m, "skeleton"), ["humanoid"]);
    // Meshy names its own joints; litegen renames them (3D doc §3B, P2).
    assert_eq!(string_enum(m, "joint_naming"), ["vendor", "vrm", "unity", "mixamo"]);
    assert!((m.pricing.base_cost_usd - 0.20).abs() < 1e-9, "no animation is sent, so none is billed");
}

// ─── Animation rows (PixelGenie 3D doc §3C) ─────────────────────────────────

fn animation_spec(m: &ModelSchema) -> &litegen::capabilities::ParamSpecAnimationList {
    match m.params.get("animations") {
        Some(ParamSpec::AnimationList(a)) => a,
        other => panic!("{}: animations is {other:?}", m.id),
    }
}

/// @see <https://developers.tripo3d.ai/en/docs/animations-retarget> (2026-10-30):
/// input "The returned task_id of the rigged model."; animations "up to 5";
/// the v2.5/v3.0 presets; `animate_in_place`. Price: "Animation Retarget / 10
/// / animation".
#[test]
fn tripo_animate_offers_the_retarget_presets_on_tripos_own_rig() {
    let reg = catalog();
    let m = reg.get("tripo/animate").expect("tripo/animate");
    assert_eq!(m.task, litegen::capabilities::ModelTask::Animate);
    assert!(source_spec(m).requires_skin);
    let a = animation_spec(m);
    assert_eq!(a.max_items, 5);
    assert_eq!(a.in_place, litegen::capabilities::InPlaceMode::Native, "animate_in_place");
    assert!(a.text_to_motion.is_none(), "Tripo documents no text-to-motion");
    let ids: Vec<&str> = a.presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 16);
    for id in ["preset:idle", "preset:walk", "preset:slash", "preset:quadruped:walk", "preset:aquatic:march"] {
        assert!(ids.contains(&id), "{id}");
    }
    assert!((m.pricing.base_cost_usd - 0.10).abs() < 1e-9);
    assert_eq!(m.native_orientation.as_ref().map(|o| o.front.as_str()), Some("source"));
}

/// @see <https://docs.meshy.ai/en/api/animation> (2026-10-30): action_ids "1
/// to 10 … with no repeats"; no in-place flag; post_process change_fps.
/// @see <https://docs.meshy.ai/en/api/rigging>: GLB, "100 MB as a data URI",
/// "at most 320,000 faces"; animation_type biped | quadruped (OpenAPI).
#[test]
fn meshy_rig_and_animate_take_what_meshys_endpoints_accept() {
    let reg = catalog();
    let rig = reg.get("meshy/rig").expect("meshy/rig");
    let src = source_spec(rig);
    assert_eq!(
        (src.formats.as_slice(), src.max_bytes, src.max_faces, src.requires_texture),
        (["glb".to_string()].as_slice(), Some(100_000_000), Some(320_000), true)
    );
    assert_eq!(string_enum(rig, "skeleton"), ["humanoid", "quadruped"]);
    assert_eq!(string_enum(rig, "joint_naming"), ["vendor", "vrm", "unity", "mixamo"], "litegen's renames of Meshy's names");
    assert!(matches!(rig.params.get("height_m"), Some(ParamSpec::Float(_))));
    let anim = reg.get("meshy/animate").expect("meshy/animate");
    let a = animation_spec(anim);
    assert_eq!(a.max_items, 10);
    assert_eq!(a.in_place, litegen::capabilities::InPlaceMode::Litegen, "Meshy has no in-place flag");
    assert!(a.presets.iter().all(|p| p.id.parse::<u32>().is_ok() && p.label.is_some()), "library ids, with Meshy's names");
    for (id, canonical) in [("0", "idle"), ("4", "attack_melee"), ("8", "death")] {
        let p = a.presets.iter().find(|p| p.id == id).unwrap();
        assert_eq!(p.canonical.as_deref(), Some(canonical), "{id}");
    }
}

/// The mesh models Runway resells on `POST /v1/text_to_mesh` and
/// `/v1/image_to_mesh`, carried as runway routes (the hub-route policy,
/// 2026-11-04). Each row matches its model's branches and price tables:
/// - TRELLIS 2: one image, no prompt; "25 at `resolution: 512`, 30 at `1024`
///   (default), 35 at `1536`";
/// - Tripo H3.1 and H3.5: a prompt of at most 1,024 characters, one image, or
///   views that "form a set without gaps: `front`, `left`, `back`, `right`";
/// - Hunyuan 3D 3.1 Pro: the same with up to eight views, "38, plus 15 for
///   each enabled option".
///
/// seed3d_3_0 is in the API document but on neither the models nor the
/// pricing guide, so it is not carried.
/// @see <https://docs.dev.runwayml.com/openapi.json> (2026-12-23)
/// @see <https://docs.dev.runwayml.com/assets/inputs.md> (3D mesh inputs, 2026-12-23)
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (3D generation pricing, 2026-12-23)
#[test]
fn runway_mesh_rows_are_carried_with_runways_contract() {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    use serde_json::json;
    let reg = catalog();
    let get = |id: &str| reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
    for (id, text, views, prompt_max, polycount) in [
        ("runway/trellis_2", false, 0, 0, None),
        ("runway/tripo3d_h3_1", true, 4, 1024, Some((1_000, 2_000_000))),
        ("runway/tripo3d_h3_5", true, 4, 1024, Some((1_000, 2_000_000))),
        ("runway/hunyuan_3d_3_1_pro", true, 8, 1024, Some((40_000, 1_500_000))),
    ] {
        let m = get(id);
        assert!(m.capabilities.image_to_3d && m.capabilities.text_to_3d == text && m.capabilities.multiview_to_3d == (views > 0), "{id}: modes");
        assert_eq!(m.prompt.max_length, Some(prompt_max), "{id}: promptText maxLength");
        assert_eq!(m.output_formats_spec().unwrap().enum_values, ["glb"], "{id}: \"one GLB mesh\"");
        let refs = m.ref_inputs.as_ref().unwrap();
        assert_eq!(refs.roles.keys().filter(|k| k.starts_with("view-")).count(), views, "{id}: views");
        assert_eq!(refs.max_total as usize, views.max(1), "{id}: referenceImages maxItems");
        let faces = match m.params.get("target_polycount") {
            Some(ParamSpec::Int(i)) => Some((i.min.unwrap(), i.max.unwrap())),
            _ => None,
        };
        assert_eq!(faces, polycount, "{id}: its face count's bounds");
    }
    for id in ["runway/tripo3d_h3_1", "runway/tripo3d_h3_5"] {
        assert_eq!(get(id).ref_inputs.as_ref().unwrap().view_order, ["front", "left", "back", "right"], "{id}: no gaps");
    }
    assert!(reg.get("runway/seed3d_3_0").is_none(), "no published price");

    for (id, params, roles, usd) in [
        ("runway/trellis_2", json!({}), &["init"][..], 0.30),
        ("runway/trellis_2", json!({ "extra": { "resolution": 512, "textureSize": 4096 } }), &["init"][..], 0.25),
        ("runway/trellis_2", json!({ "extra": { "resolution": 1536 } }), &["init"][..], 0.35),
        // H3.1: "Default requests cost 20 credits from text or 30 credits from images. Detailed
        // textures and detailed geometry together cost 50 credits from text or 60 from images.
        // Additional reference views do not add charges."
        ("runway/tripo3d_h3_1", json!({}), &[][..], 0.20),
        ("runway/tripo3d_h3_1", json!({}), &["init"][..], 0.30),
        ("runway/tripo3d_h3_1", json!({ "extra": { "textureQuality": "detailed", "geometryQuality": "detailed" } }), &[][..], 0.50),
        (
            "runway/tripo3d_h3_1",
            json!({ "extra": { "textureQuality": "detailed", "geometryQuality": "detailed" } }),
            &["view-front", "view-left", "view-back"][..],
            0.60,
        ),
        // "Texture quality has no charge when both textures and PBR are disabled"; PBR alone keeps them.
        ("runway/tripo3d_h3_1", json!({ "texture": false, "pbr": false, "extra": { "textureQuality": "detailed" } }), &[][..], 0.10),
        ("runway/tripo3d_h3_1", json!({ "texture": false }), &[][..], 0.20),
        // H3.5: 30, 40, 50 and 60 by textures, plus 15 for detailed geometry; the most is 75.
        ("runway/tripo3d_h3_5", json!({}), &["init"][..], 0.40),
        ("runway/tripo3d_h3_5", json!({ "texture": false, "pbr": false }), &[][..], 0.30),
        ("runway/tripo3d_h3_5", json!({ "extra": { "textureQuality": "extreme", "geometryQuality": "detailed" } }), &["init"][..], 0.75),
        // Hunyuan: 38, or "83 credits ($0.83) with all three extras"; a lone front view is one image.
        ("runway/hunyuan_3d_3_1_pro", json!({}), &[][..], 0.38),
        ("runway/hunyuan_3d_3_1_pro", json!({ "target_polycount": 500_000 }), &["view-front"][..], 0.38),
        ("runway/hunyuan_3d_3_1_pro", json!({ "pbr": true, "target_polycount": 600_000 }), &["view-front", "view-back"][..], 0.83),
    ] {
        let m = get(id);
        let mut req = json!({ "model": id, "prompt": "a knight" });
        req.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        req["reference_images"] = roles.iter().map(|role| json!({ "type": "url", "value": format!("https://example.com/{role}.png"), "role": role })).collect();
        let base: litegen::types::BaseGenerationRequest = serde_json::from_value(req.clone()).unwrap();
        let got = unit_price_usd(m, &PriceFacts::new(m, &base, &req));
        assert!((got - usd).abs() < 1e-9, "{id} {params} {roles:?}: {got} (want {usd})");
    }
}

#[test]
fn every_animate_model_keeps_its_sources_orientation_or_proves_its_own() {
    // An animate model hands back the rig it was given; claiming fixed axes
    // for it would be a guess about the caller's mesh.
    let reg = catalog();
    for m in model3d(&reg).into_iter().filter(|m| m.task == litegen::capabilities::ModelTask::Animate) {
        let o = m.native_orientation.as_ref().unwrap_or_else(|| panic!("{}: no native_orientation", m.id));
        assert_eq!((o.up.as_str(), o.front.as_str()), ("source", "source"), "{}", m.id);
    }
}

/// 3D doc §3F: a texture model paints from a prompt, a `style` image or both,
/// so it takes at least one; and texture, remesh and segment models keep
/// their source's axes (they work on the caller's mesh), as animate models do.
#[test]
fn texture_remesh_and_segment_models_take_what_they_work_from_and_keep_its_axes() {
    use litegen::capabilities::ModelTask;
    let reg = catalog();
    let ops: Vec<&ModelSchema> = model3d(&reg).into_iter().filter(|m| matches!(m.task, ModelTask::Texture | ModelTask::Remesh | ModelTask::Segment)).collect();
    assert!(ops.len() >= 3, "a mock for each operation");
    for m in ops {
        let o = m.native_orientation.as_ref().unwrap_or_else(|| panic!("{}: no native_orientation", m.id));
        assert_eq!((o.up.as_str(), o.front.as_str()), ("source", "source"), "{}", m.id);
        if m.task == ModelTask::Texture {
            let takes_prompt = m.prompt.max_length != Some(0);
            let takes_style = m.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("style"));
            assert!(takes_prompt || takes_style, "{}: paints from nothing", m.id);
        }
    }
}

// ─── fal, Meshy and Tripo mesh models read 2026-12-23 ───────────────────────

/// What one generation row offers: its modes (text, image, views), the
/// longest prompt, its face count (min, max, default), its texture sizes and
/// the containers its vendor makes.
type Offer = (&'static str, [bool; 3], usize, Option<(i64, i64, Option<i64>)>, &'static [i64], &'static [&'static str]);

fn assert_offers(reg: &CapabilityRegistry, rows: &[Offer]) {
    for (id, [text, image, views], prompt, faces, sizes, formats) in rows {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        let c = &m.capabilities;
        assert_eq!((c.text_to_3d, c.image_to_3d, c.multiview_to_3d), (*text, *image, *views), "{id}: modes");
        assert_eq!(m.prompt.max_length, Some(*prompt), "{id}: prompt");
        let got = match m.params.get("target_polycount") {
            Some(ParamSpec::Int(i)) => Some((i.min.unwrap(), i.max.unwrap(), i.default)),
            None => None,
            other => panic!("{id}: target_polycount is {other:?}"),
        };
        assert_eq!(got, *faces, "{id}: face count");
        let got = match m.params.get("texture_resolution") {
            Some(ParamSpec::Int(i)) => i.values.clone(),
            None => Vec::new(),
            other => panic!("{id}: texture_resolution is {other:?}"),
        };
        assert_eq!(got, *sizes, "{id}: texture sizes");
        assert_eq!(m.output_formats_spec().unwrap().enum_values, *formats, "{id}: containers");
    }
}

/// Meshy returns these together, whichever route asks.
const MESHY: &[&str] = &["glb", "obj", "fbx", "stl", "usdz"];

/// Each fal row matches the queue schemas of the endpoints it reaches
/// (`https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=…`, 2026-12-23):
/// a bound that differs between a row's endpoints is the one all of them take.
/// The defaults Meshy 7.5 (300,000), Tripo H3.5 and Hi3D (2,000,000) name are
/// litegen's own, always sent: fal's sample outputs run to 7.6 million
/// triangles and 263 MB (Meshy 7.5) and 5 million and 162 MB (H3.5) without
/// one, past the 128 MiB and 4,000,000 triangles litegen reads.
#[test]
fn fal_mesh_rows_offer_what_their_endpoints_take() {
    let reg = catalog();
    assert_offers(
        &reg,
        &[
            ("fal/hunyuan3d-v3.6", [true, true, true], 1024, Some((1_000, 2_000_000, Some(2_000_000))), &[2048, 4096, 8192], &["glb"]),
            ("fal/meshy-v7.5", [true, true, true], 800, Some((100, 300_000, Some(300_000))), &[2048, 4096, 8192], MESHY),
            ("fal/meshy-v7.1", [true, true, true], 600, Some((100, 300_000, Some(30_000))), &[], MESHY),
            // "quads for 'quad' topology (100-15000 …), triangles for 'triangle' topology (100-30000 …)".
            ("fal/meshy-t3-preview", [true, true, false], 800, Some((100, 15_000, None)), &[2048, 4096, 8192], MESHY),
            ("fal/meshy-t2.5", [true, true, false], 600, Some((100, 30_000, Some(15_000))), &[], MESHY),
            ("fal/meshy-t2", [true, true, false], 600, Some((100, 15_000, Some(4_000))), &[], MESHY),
            // "Up to 2,000,000 with standard geometry and 5,000,000 with detailed geometry."
            ("fal/tripo-h3.5", [true, true, true], 1024, Some((1_000, 2_000_000, Some(2_000_000))), &[], &["glb"]),
            ("fal/tripo-p2", [true, true, false], 1024, Some((48, 50_000, None)), &[], &["glb"]),
            ("fal/tripo-h3.1", [true, true, false], 1024, Some((1_000, 2_000_000, None)), &[], &["glb"]),
            ("fal/tripo-p1", [false, true, false], 0, Some((48, 20_000, None)), &[], &["glb"]),
            ("fal/hyper3d-rodin-v2.5", [true, true, true], 1024, None, &[], &["glb", "usdz", "fbx", "obj", "stl"]),
            ("fal/hyper3d-rodin-v2.5-fast", [true, true, true], 1024, None, &[], &["glb", "usdz", "fbx", "obj", "stl"]),
            ("fal/hyper3d-lowpoly", [true, true, true], 1024, Some((200, 10_000, Some(4_000))), &[2048, 4096], &["glb", "usdz", "fbx", "obj", "stl"]),
            // "glb, usdz, 3mf and stl are single files … stl requires texture false"; 8K maps are left out.
            ("fal/seed3d-v3", [false, true, true], 0, None, &[], &["glb", "usdz", "3mf"]),
            ("fal/trellis-2", [false, true, false], 0, None, &[1024, 2048, 4096], &["glb"]),
            ("fal/hi3d-v3", [false, true, true], 0, Some((100_000, 3_000_000, Some(2_000_000))), &[], &["glb", "obj", "stl", "fbx", "usdz", "3mf"]),
            ("fal/idol-max", [false, true, false], 0, None, &[], &["glb"]),
            ("fal/idol-max-turbo", [false, true, false], 0, None, &[], &["glb"]),
        ],
    );
    // Meshy "1 to 4 images", Hunyuan a front and at most seven views, Rodin
    // and the low-poly model five, Tripo four by position.
    let views: [(&str, usize, &[&str]); 8] = [
        ("fal/hunyuan3d-v3.6", 8, &[]),
        ("fal/meshy-v7.5", 4, &[]),
        ("fal/meshy-v7.1", 4, &[]),
        ("fal/tripo-h3.5", 4, &["front", "left", "back", "right"]),
        ("fal/hyper3d-rodin-v2.5", 5, &[]),
        ("fal/hyper3d-lowpoly", 5, &[]),
        ("fal/seed3d-v3", 6, &[]),
        ("fal/hi3d-v3", 4, &[]),
    ];
    for (id, max, order) in views {
        let refs = reg.get(id).unwrap().ref_inputs.as_ref().unwrap();
        assert_eq!((refs.max_total as usize, refs.view_order.iter().map(String::as_str).collect::<Vec<_>>()), (max, order.to_vec()), "{id}");
    }
    // Top and bottom views are Meshy 7.5's: "With `meshy-7.5` or `latest`, the
    // others can include top and bottom views."
    // @see <https://docs.meshy.ai/api/v2/openapi.json> (MultiImageTo3DRequest.image_urls, 2026-12-23)
    let takes = |id: &str, role: &str| reg.get(id).unwrap().ref_inputs.as_ref().unwrap().roles.contains_key(role);
    assert!(takes("fal/meshy-v7.5", "view-top") && !takes("fal/meshy-v7.1", "view-top"));
}

/// Meshy's own API (v2): the face counts and prompt each model takes, and
/// which of them take several images. `should_remesh` is off by default for
/// the standard models, so litegen turns it on and names a count: "A `4k` mesh
/// can reach about 10 million faces and 490 MB".
/// @see <https://docs.meshy.ai/api/v2/openapi.json> (2026-12-23)
/// @see <https://docs.meshy.ai/api/v2/models.md> (2026-12-23)
#[test]
fn meshy_generation_rows_offer_what_api_v2_takes() {
    let reg = catalog();
    let all = &[2048, 4096, 8192][..];
    assert_offers(
        &reg,
        &[
            ("meshy/meshy-7.5", [true, true, true], 800, Some((100, 300_000, Some(300_000))), all, MESHY),
            ("meshy/meshy-7.1", [true, true, true], 800, Some((100, 300_000, Some(300_000))), all, MESHY),
            ("meshy/meshy-6-lite", [true, true, true], 800, Some((100, 300_000, Some(30_000))), all, MESHY),
            ("meshy/meshy-t3-preview", [true, true, false], 800, Some((100, 15_000, None)), all, MESHY),
            ("meshy/meshy-t2.5", [true, true, false], 800, Some((100, 30_000, Some(15_000))), all, MESHY),
            ("meshy/meshy-t2", [true, true, false], 800, Some((100, 15_000, Some(4_000))), all, MESHY),
        ],
    );
    // "`meshy-t2.5` and `meshy-t2` make triangles only, so `quad` with them returns `400`."
    for (id, topology) in [
        ("meshy/meshy-7.5", Some("triangle")),
        ("meshy/meshy-7.1", Some("triangle")),
        ("meshy/meshy-6-lite", Some("triangle")),
        ("meshy/meshy-t3-preview", Some("quad")),
        ("meshy/meshy-t2.5", None),
        ("meshy/meshy-t2", None),
        ("fal/meshy-t3-preview", Some("quad")),
        ("fal/meshy-t2.5", None),
        ("fal/meshy-t2", None),
    ] {
        let m = reg.get(id).unwrap();
        assert_eq!(m.string_default("topology"), topology, "{id}");
        assert_eq!(m.params.contains_key("topology"), topology.is_some(), "{id}");
    }
}

/// Tripo's own API: the face limits of its standard geometry, and P1's and
/// P2's. H3.5's default is litegen's own, always sent (see the fal rows).
/// Tripo states no lowest count for the H models; 1,000 is the least fal's
/// schemas of the same models take.
/// @see <https://developers.tripo3d.ai/en/docs/generation-text-to-model/standard> (2026-12-23):
/// "Triangle — v3.5 | 2,000,000 | 5,000,000", "Triangle — v3.1 | 1,500,000 | 2,000,000"
/// @see <https://developers.tripo3d.ai/en/docs/generation-text-to-model/p> (2026-12-23):
/// "`P1-20260311`: 50 – 20,000", "`P2-20260801` triangle: 48 – 50,000"
#[test]
fn tripo_generation_rows_offer_what_tripos_versions_take() {
    let reg = catalog();
    assert_offers(
        &reg,
        &[
            ("tripo/h3.5", [true, true, true], 1024, Some((1_000, 2_000_000, Some(2_000_000))), &[], &["glb"]),
            ("tripo/h3.1", [true, true, true], 1024, Some((1_000, 1_500_000, None)), &[], &["glb"]),
            ("tripo/p2", [true, true, true], 1024, Some((48, 50_000, None)), &[], &["glb"]),
            ("tripo/p1", [true, true, true], 1024, Some((50, 20_000, None)), &[], &["glb"]),
        ],
    );
    for id in ["tripo/h3.5", "tripo/h3.1", "tripo/p2", "tripo/p1"] {
        let refs = reg.get(id).unwrap().ref_inputs.as_ref().unwrap();
        // "Order does not matter; the server canonicalizes": no gap to refuse.
        assert!(refs.view_order.is_empty(), "{id}");
        let views: Vec<&str> = refs.roles.keys().filter_map(|r| r.strip_prefix("view-")).collect();
        assert_eq!(views.iter().collect::<std::collections::BTreeSet<_>>(), ["back", "front", "left", "right"].iter().collect(), "{id}");
    }
}

/// The remesh and split rows: the faces, the topology and the containers their
/// endpoints take, and what they cost.
/// @see <https://docs.meshy.ai/api/v2/openapi.json> (2026-12-27; RemeshRequest): `target_polycount` 100 to 300,000,
///   default 30,000; `topology` triangle (the default) or quad; "100 MB as a `data:` URI"
/// @see <https://docs.meshy.ai/api/pricing.md> (2026-12-27): "Remesh | 5" credits
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hyper3d/lowpoly/mesh-to-3d> (2026-12-27): `face_count` 200 to
///   10,000, default 4,000; `mesh_mode` Quad (the default), Raw or NGon; `resolution` Basic or High
/// @see <https://fal.ai/models/hyper3d/lowpoly/mesh-to-3d/llms.txt> (2026-12-27): "Your request will cost $0.20 per generation."
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=hitem3d/hi3d/split> (2026-12-27): "Character split currently
///   supports only 'glb'."
/// @see <https://fal.ai/models/hitem3d/hi3d/split/llms.txt> (2026-12-27): "Your request will cost **$0.4** per generation."
#[test]
fn remesh_and_split_rows_take_what_their_endpoints_take() {
    use litegen::capabilities::ModelTask::{self, Remesh, Segment};
    type Row = (&'static str, ModelTask, Option<(i64, i64, i64)>, &'static [&'static str], &'static [&'static str], &'static [i64], f64);
    let rows: [Row; 4] = [
        ("meshy/remesh", Remesh, Some((100, 300_000, 30_000)), &["triangle", "quad"], MESHY, &[], 5.0 * 0.02),
        ("fal/hyper3d-lowpoly-remesh", Remesh, Some((200, 10_000, 4_000)), &["quad", "triangle"], &["glb", "usdz", "fbx", "obj", "stl"], &[2048, 4096], 0.20),
        ("fal/hi3d-split", Segment, None, &[], &["glb"], &[], 0.40),
        ("fal/hi3d-character-split", Segment, None, &[], &["glb"], &[], 0.40),
    ];
    let reg = catalog();
    for (id, task, faces, topology, formats, sizes, usd) in rows {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!((m.task, m.prompt.max_length), (task, Some(0)), "{id}");
        let int = |name: &str| match m.params.get(name) {
            Some(ParamSpec::Int(i)) => Some(i.clone()),
            _ => None,
        };
        assert_eq!(int("target_polycount").map(|i| (i.min.unwrap(), i.max.unwrap(), i.default.unwrap())), faces, "{id}: faces");
        assert_eq!(int("texture_resolution").map(|i| i.values).unwrap_or_default(), sizes, "{id}: texture sizes");
        assert_eq!(if topology.is_empty() { vec![] } else { string_enum(m, "topology") }, topology, "{id}: topology");
        assert_eq!(m.string_default("topology"), topology.first().copied(), "{id}: the vendor's own default");
        assert_eq!(m.output_formats_spec().unwrap().enum_values, formats, "{id}: containers");
        assert_eq!(source_spec(m).max_bytes, Some(100_000_000), "{id}: a source size");
        assert!((m.pricing.base_cost_usd - usd).abs() < 1e-9 && m.pricing.variable_pricing.is_empty(), "{id}: {}", m.pricing.base_cost_usd);
    }
}

/// The rigging and texture rows: what they take as a source, what they paint
/// from, and at which sizes. Tripo's rig: "Max file size: **150 MB**, and the
/// model must not exceed **100,000** faces."
/// @see <https://developers.tripo3d.ai/en/docs/animations-rig> (2026-12-23)
/// @see <https://developers.tripo3d.ai/en/docs/models-texture> (2026-12-23)
/// @see <https://docs.meshy.ai/api/v2/retexture.md> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/v7/retexture> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=meshy/n1/retexture> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=bytedance/seed3d/v3/texture> (2026-12-23)
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis-2/retexture> (2026-12-23)
#[test]
fn rig_and_texture_rows_take_what_their_endpoints_take() {
    use litegen::capabilities::ModelTask;
    let reg = catalog();
    assert_eq!(source_spec(reg.get("tripo/rig").unwrap()).max_faces, Some(100_000));
    let rig = reg.get("fal/hyper3d-rig").expect("fal/hyper3d-rig");
    assert_eq!(rig.task, ModelTask::Rig);
    assert_eq!(string_enum(rig, "skeleton"), ["humanoid", "quadruped", "avian"]);
    assert_eq!(rig.output_formats_spec().unwrap().enum_values, ["glb", "fbx", "usdz"]);

    let all = vec![2048, 4096, 8192];
    for (id, prompt, styles, needs_style, sizes) in [
        ("fal/meshy-v7-retexture", 800, 1, false, all.clone()),
        ("fal/meshy-n1-retexture", 0, 4, true, vec![]),
        ("fal/meshy-v6-lite-retexture", 800, 1, false, vec![2048]),
        ("fal/seed3d-v3-texture", 0, 1, true, vec![4096]),
        ("fal/trellis-2-retexture", 0, 1, true, vec![1024, 2048, 4096]),
        ("meshy/meshy-7-retexture", 800, 4, false, all),
        ("meshy/meshy-n1-retexture", 0, 4, true, vec![]),
        ("meshy/meshy-6-lite-retexture", 800, 1, false, vec![2048]),
        // Tripo states no prompt length; litegen's bound is its generation endpoints'.
        ("tripo/texture", 1024, 1, false, vec![]),
        ("tripo/texture-s1", 1024, 1, false, vec![]),
    ] {
        let m = reg.get(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(m.task, ModelTask::Texture, "{id}");
        assert_eq!(m.prompt.max_length, Some(prompt), "{id}: prompt");
        let style = &m.ref_inputs.as_ref().unwrap().roles["style"];
        assert_eq!((style.max_count as usize, style.required), (styles, needs_style), "{id}: style images");
        let got = match m.params.get("texture_resolution") {
            Some(ParamSpec::Int(i)) => i.values.clone(),
            _ => Vec::new(),
        };
        assert_eq!(got, sizes, "{id}: texture sizes");
        assert!(source_spec(m).max_bytes.is_some(), "{id}: a source size");
    }
}
