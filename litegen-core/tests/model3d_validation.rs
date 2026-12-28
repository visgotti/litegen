//! Validation surface for the `model3d` family. The lax-drop behaviour here is
//! the single most load-bearing part of the contract aipix codes against: it is
//! what lets a client send a superset of params without knowing which model
//! supports which knob.

use litegen::api::middleware::validator::{validate_model3d, ValidationError};
use litegen::capabilities::*;
use litegen::proxy::model3d_convert::is_derivable;
use litegen::types::*;
// Both globs export a `MediaType` and a `ModelPricing` (capabilities::schema
// and types each define their own). `ModelSchema` needs the capabilities pair;
// naming them explicitly resolves the rustc `ambiguous_glob_imports`
// future-incompat warning, which is slated to become a hard error.
use litegen::capabilities::{MediaType, ModelPricing};
use std::collections::BTreeMap;

fn schema_with(params: BTreeMap<String, ParamSpec>) -> ModelSchema {
    ModelSchema {
        id: "mock/mesh-3d".into(),
        provider: "mock".into(),
        media_type: MediaType::Model3d,
        task: Default::default(),
        native_orientation: None,
        preserves_unmasked: None,
        display_name: "Mock Mesh 3D".into(),
        description: String::new(),
        docs_url: None,
        needs_setting: None,
        pricing: ModelPricing { base_cost_usd: 0.0, variable_pricing: Vec::new(), markup_percent: None },
        capabilities: ModelCapabilityFlags { text_to_3d: true, ..Default::default() },
        prompt: PromptSpec { required: true, min_length: None, max_length: None, required_for_text_to_video: false },
        params,
        ref_inputs: None,
        extra_allowlist: vec![],
        extra_params: Default::default(),
        litegen_params: Default::default(),
        tags: vec![],
        deprecated_at: None,
        retires_at: None,
        replaced_by: None,
        status: Default::default(),
    }
}

fn req(strict: bool) -> Model3dGenerationRequest {
    Model3dGenerationRequest {
        base: BaseGenerationRequest {
            prompt: "a low-poly fox".into(),
            model: "mock/mesh-3d".into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict,
            extra: None,
            metadata: None,
        },
        output_formats: None,
        output_format: None,
        texture: None,
        pbr: None,
        target_polycount: None,
        symmetry: None,
        topology: None,
        rig: None,
        skeleton: None,
        joint_naming: None,
        height_m: None,
        source_model: None,
        animations: None,
        fps: None,
        fbx_color_space: None,
        fbx_light_units: None,
        fbx_encoding: None,
        usd_light_units: None,
        dae_morphs: None,
        usdz_root: None,
        usd_clips: None,
        format_source: None,
        output_packages: None,
        ktx2_textures: None,
        texture_resolution: None,
        keep_uvs: None,
        ground: None,
        center: None,
    }
}

fn int_param(min: i64, max: i64) -> ParamSpec {
    ParamSpec::Int(ParamSpecInt { min: Some(min), max: Some(max), default: None, label: None, description: None, values: Vec::new() })
}

fn str_param(values: &[&str]) -> ParamSpec {
    ParamSpec::String(ParamSpecString {
        max_length: None,
        enum_values: values.iter().map(|s| s.to_string()).collect(),
        pattern: None,
        default: None,
        label: None,
        description: None,
    })
}

fn bool_param() -> ParamSpec {
    ParamSpec::Bool(ParamSpecBool { default: None, label: None, description: None })
}

fn formats_param(values: &[&str], max_items: Option<usize>) -> ParamSpec {
    ParamSpec::StringArray(ParamSpecStringArray {
        enum_values: values.iter().map(|s| s.to_string()).collect(),
        max_items,
        default: vec!["glb".to_string()],
        ..Default::default()
    })
}

// ─── output_formats ─────────────────────────────────────────────────────────
//
// This param is the only one whose validated value becomes a PROMISE: whatever
// survives here is re-checked at all three observers of completion, and a
// generation that delivers less than this fails. So an unsatisfiable request
// has to be rejected here, before the vendor is billed.

/// One submitted job makes one mesh, and one is billed (E3): `n` above 1 was
/// accepted and silently ignored. Refused in both modes, as an image's `n` is;
/// 0 is the same as 1.
#[test]
fn more_than_one_mesh_per_request_is_refused() {
    let schema = schema_with(BTreeMap::new());
    for strict in [true, false] {
        let mut r = req(strict);
        r.base.n = 3;
        let out = validate_model3d(&schema, r);
        assert!(matches!(&out, Err(e) if e.code == "param_out_of_range" && e.param.as_deref() == Some("n")), "n: 3, strict={strict}: {out:?}");
    }
    for n in [0, 1] {
        let mut r = req(true);
        r.base.n = n;
        let out = validate_model3d(&schema, r);
        assert!(out.is_ok(), "n: {n}: {:?}", out.err());
    }
}

#[test]
fn a_format_the_model_cannot_emit_is_rejected_in_both_modes() {
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "obj"], Some(2)))]));
    for strict in [true, false] {
        let mut r = req(strict);
        // Neither emitted nor derivable: Sloyd's .blend, say.
        r.output_formats = Some(vec!["glb".into(), "blend".into()]);
        let err = validate_model3d(&schema, r).unwrap_err();
        assert_eq!(err.code, "param_enum_mismatch", "strict={strict}");
        assert_eq!(err.param.as_deref(), Some("output_formats"));
        // A declared param with an unsupported VALUE is a client error in both
        // modes — dropping it in lax mode would silently downgrade the promise.
        assert!(err.message.contains("blend"), "the error must name the format: {}", err.message);
    }
}

#[test]
fn max_items_bounds_what_the_provider_must_produce_not_what_may_be_asked_for() {
    // Rodin's shape: `geometry_file_format` is a scalar, so it emits exactly one
    // container per job. That no longer caps the CALLER, because obj/stl/ply are
    // derived locally from the one glb — which is the whole point of local
    // conversion. Four deliverables, one vendor job.
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb"], Some(1)))]));
    let mut r = req(true);
    r.output_formats = Some(vec!["glb".into(), "obj".into(), "stl".into(), "ply".into()]);
    let out = validate_model3d(&schema, r).expect("derivable formats cost one vendor job");
    assert_eq!(out.request.output_formats.as_deref().unwrap().len(), 4);

    // But a container we CANNOT derive has to come from the vendor itself, so
    // glb + blend genuinely is two jobs and a scalar-field vendor cannot do it.
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "blend"], Some(1)))]));
    let mut r = req(true);
    r.output_formats = Some(vec!["glb".into(), "blend".into()]);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_too_many");
    assert_eq!(err.param.as_deref(), Some("output_formats"));
}

#[test]
fn a_derivable_format_is_accepted_even_when_the_model_does_not_emit_it() {
    // The GLB-only vendor case — fal, Replicate. Without this,
    // `output_formats` on exactly those models could only ever mean ["glb"].
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb"], None))]));
    let mut r = req(true);
    r.output_formats = Some(vec!["stl".into()]);
    let out = validate_model3d(&schema, r).expect("stl is derivable from glb");
    assert_eq!(out.request.output_formats.as_deref(), Some(&["stl".to_string()][..]));

    // A format nobody can produce is still refused, and the message lists what
    // is actually deliverable rather than only what the vendor emits.
    let mut r = req(true);
    r.output_formats = Some(vec!["blend".into()]);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_enum_mismatch");
    assert!(err.message.contains("stl"), "must advertise the derivable set: {}", err.message);
}

#[test]
fn an_explicitly_empty_list_is_rejected_rather_than_read_as_unset() {
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb"], Some(1)))]));
    let mut r = req(true);
    r.output_formats = Some(vec![]);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_out_of_range");
    assert_eq!(err.param.as_deref(), Some("output_formats"));
}

#[test]
fn the_superseded_scalar_spelling_folds_into_the_plural() {
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "obj"], Some(2)))]));
    let mut r = req(true);
    r.output_format = Some("obj".into());
    let out = validate_model3d(&schema, r).unwrap();
    assert_eq!(out.request.output_formats.as_deref(), Some(&["obj".to_string()][..]));
    assert!(out.request.output_format.is_none(), "the scalar must not survive alongside the plural");
    assert!(out.dropped.is_empty(), "folding is not dropping: {:?}", out.dropped);
}

#[test]
fn sending_both_spellings_keeps_the_plural_and_reports_the_scalar_dropped() {
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "obj"], Some(2)))]));
    let mut r = req(true);
    r.output_formats = Some(vec!["glb".into()]);
    r.output_format = Some("obj".into());
    let out = validate_model3d(&schema, r).unwrap();
    assert_eq!(out.request.output_formats.as_deref(), Some(&["glb".to_string()][..]));
    // Silently discarding one of two conflicting values is how a caller ends up
    // convinced they asked for something they did not.
    assert!(out.dropped.contains(&"output_format".to_string()), "{:?}", out.dropped);
}

#[test]
fn formats_are_case_folded_and_deduplicated() {
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "obj"], Some(2)))]));
    let mut r = req(true);
    // `max_items` is 2 and this names three entries — it must still pass,
    // because it is one container asked for twice plus one more.
    r.output_formats = Some(vec!["GLB".into(), "glb".into(), " obj ".into()]);
    let out = validate_model3d(&schema, r).unwrap();
    assert_eq!(out.request.output_formats.as_deref(), Some(&["glb".to_string(), "obj".to_string()][..]),);
}

#[test]
fn an_oversized_format_list_is_refused_before_it_is_walked() {
    // The de-duplication is quadratic; a body-sized list of distinct strings
    // used to pin a runtime worker for hours. It must now fail fast.
    let schema = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "obj"], None))]));
    let mut r = req(true);
    r.output_formats = Some((0..100_000).map(|i| format!("f{i:06}")).collect());
    let started = std::time::Instant::now();
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_too_many");
    assert_eq!(err.param.as_deref(), Some("output_formats"));
    assert!(started.elapsed() < std::time::Duration::from_secs(1), "took {:?}", started.elapsed());

    // A realistic list well under the bound still validates as before.
    let mut ok = req(true);
    ok.output_formats = Some(vec!["glb".into(); 64]);
    assert_eq!(validate_model3d(&schema, ok).unwrap().request.output_formats.unwrap(), vec!["glb".to_string()]);
}

#[test]
fn a_legacy_scalar_spec_still_validates_the_plural_request() {
    // A catalog that has not migrated yet: the model declares the old scalar
    // `output_format`, and a client sends the new plural field.
    let schema = schema_with(BTreeMap::from([("output_format".to_string(), str_param(&["glb", "obj"]))]));
    let mut r = req(true);
    r.output_formats = Some(vec!["obj".into()]);
    let out = validate_model3d(&schema, r).unwrap();
    assert_eq!(out.request.output_formats.as_deref(), Some(&["obj".to_string()][..]));

    // ...and the scalar spec means the VENDOR emits one container per job. glb
    // plus obj is still one job, because the obj is derived from the glb.
    let mut r = req(true);
    r.output_formats = Some(vec!["glb".into(), "obj".into()]);
    assert!(validate_model3d(&schema, r).is_ok(), "one vendor job, two deliverables");
}

#[test]
fn a_model_with_no_format_spec_drops_in_lax_and_errors_in_strict() {
    let schema = schema_with(BTreeMap::new());

    let mut r = req(false);
    r.output_formats = Some(vec!["obj".into()]);
    let out = validate_model3d(&schema, r).unwrap();
    assert!(out.request.output_formats.is_none());
    assert!(out.dropped.contains(&"output_formats".to_string()), "{:?}", out.dropped);

    let mut r = req(true);
    r.output_formats = Some(vec!["obj".into()]);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_unsupported");
    assert_eq!(err.param.as_deref(), Some("output_formats"));
}

#[test]
fn resolution_never_yields_an_empty_promise() {
    // Whatever the model declares and the caller omits, something must be
    // promised — an empty set would make the completion guard a no-op.
    let declared = schema_with(BTreeMap::from([("output_formats".to_string(), formats_param(&["glb", "obj"], Some(2)))]));
    assert_eq!(declared.resolve_output_formats(None), vec!["glb".to_string()]);
    assert_eq!(declared.resolve_output_formats(Some(&["OBJ".to_string()])), vec!["obj".to_string()],);

    let undeclared = schema_with(BTreeMap::new());
    assert_eq!(undeclared.resolve_output_formats(None), vec!["glb".to_string()]);
    assert_eq!(undeclared.resolve_output_formats(Some(&[])), vec!["glb".to_string()]);
}

#[test]
fn lax_mode_drops_unsupported_params_instead_of_erroring() {
    let schema = schema_with(BTreeMap::new()); // model supports nothing
    let mut r = req(false);
    r.target_polycount = Some(5000);
    r.pbr = Some(true);
    r.rig = Some(true);
    r.topology = Some("quad".into());

    let out = validate_model3d(&schema, r).expect("lax must never error on unsupported params");
    assert_eq!(out.request.target_polycount, None, "dropped params are cleared from the request");
    assert_eq!(out.request.pbr, None);
    assert_eq!(out.request.rig, None);
    assert_eq!(out.request.topology, None);
    for p in ["target_polycount", "pbr", "rig", "topology"] {
        assert!(out.dropped.contains(&p.to_string()), "'{p}' must be reported as dropped: {:?}", out.dropped);
    }
}

#[test]
fn strict_mode_rejects_an_unsupported_param() {
    let schema = schema_with(BTreeMap::new());
    let mut r = req(true);
    r.target_polycount = Some(5000);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_unsupported");
    assert_eq!(err.param.as_deref(), Some("target_polycount"));
}

#[test]
fn supported_params_pass_through_untouched() {
    let schema = schema_with(BTreeMap::from([
        ("target_polycount".to_string(), int_param(100, 300_000)),
        ("topology".to_string(), str_param(&["triangle", "quad"])),
        ("output_format".to_string(), str_param(&["glb", "obj"])),
        ("texture".to_string(), bool_param()),
        ("pbr".to_string(), bool_param()),
        ("rig".to_string(), bool_param()),
        ("symmetry".to_string(), str_param(&["off", "auto", "on"])),
    ]));
    let mut r = req(true);
    r.target_polycount = Some(5000);
    r.topology = Some("quad".into());
    r.output_format = Some("obj".into());
    r.texture = Some(true);
    r.pbr = Some(false);
    r.rig = Some(true);
    r.symmetry = Some("auto".into());

    let out = validate_model3d(&schema, r).unwrap();
    assert!(out.dropped.is_empty(), "nothing should drop: {:?}", out.dropped);
    assert_eq!(out.request.target_polycount, Some(5000));
    assert_eq!(out.request.topology.as_deref(), Some("quad"));
    assert_eq!(out.request.symmetry.as_deref(), Some("auto"));
}

#[test]
fn out_of_range_polycount_is_rejected_even_in_lax_mode() {
    // A declared param with a bad VALUE is a client error in both modes — only
    // UNSUPPORTED params get the lax drop.
    let schema = schema_with(BTreeMap::from([("target_polycount".to_string(), int_param(100, 300_000))]));
    let mut r = req(false);
    r.target_polycount = Some(9_000_000);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_out_of_range");
    assert_eq!(err.param.as_deref(), Some("target_polycount"));
}

#[test]
fn enum_mismatch_on_topology_is_rejected() {
    let schema = schema_with(BTreeMap::from([("topology".to_string(), str_param(&["triangle", "quad"]))]));
    let mut r = req(true);
    r.topology = Some("voxel".into());
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_enum_mismatch");
}

#[test]
fn multiview_roles_are_accepted_when_the_model_declares_them() {
    // Mode is inferred, not passed: `view-*` refs mean multiview-to-3D.
    let mut schema = schema_with(BTreeMap::new());
    schema.ref_inputs = Some(RefInputSpec {
        max_total: 4,
        default_role: Some("init".into()),
        provider_format: RefProviderFormat::Base64,
        data_uri: true,
        view_order: Vec::new(),
        roles: BTreeMap::from([
            (
                "init".to_string(),
                RefRoleSpec {
                    required: false,
                    min_count: 0,
                    max_count: 1,
                    convention: None,
                    native_grow: false,
                    timing: None,
                    time_step_s: None,
                    max_time_s: None,
                    needs_first_frame: false,
                    not_with: Vec::new(),
                },
            ),
            (
                "view-front".to_string(),
                RefRoleSpec {
                    required: false,
                    min_count: 0,
                    max_count: 1,
                    convention: None,
                    native_grow: false,
                    timing: None,
                    time_step_s: None,
                    max_time_s: None,
                    needs_first_frame: false,
                    not_with: Vec::new(),
                },
            ),
            (
                "view-back".to_string(),
                RefRoleSpec {
                    required: false,
                    min_count: 0,
                    max_count: 1,
                    convention: None,
                    native_grow: false,
                    timing: None,
                    time_step_s: None,
                    max_time_s: None,
                    needs_first_frame: false,
                    not_with: Vec::new(),
                },
            ),
        ]),
    });
    let mut r = req(true);
    r.base.reference_images = vec![
        ReferenceImage { kind: RefImageKind::Url, value: "https://x/f.png".into(), role: Some("view-front".into()), time_s: None },
        ReferenceImage { kind: RefImageKind::Url, value: "https://x/b.png".into(), role: Some("view-back".into()), time_s: None },
    ];
    let out = validate_model3d(&schema, r).unwrap();
    assert_eq!(out.request.base.reference_images.len(), 2);
    assert!(out.dropped.is_empty());
}

/// A model taking an init image or any of four views; `view_order` non-empty
/// means its vendor takes the views as one ordered list.
fn multiview_schema(view_order: &[&str]) -> ModelSchema {
    let role = || RefRoleSpec {
        required: false,
        min_count: 0,
        max_count: 1,
        convention: None,
        native_grow: false,
        timing: None,
        time_step_s: None,
        max_time_s: None,
        needs_first_frame: false,
        not_with: Vec::new(),
    };
    let mut schema = schema_with(BTreeMap::new());
    schema.ref_inputs = Some(RefInputSpec {
        max_total: 5,
        default_role: Some("init".into()),
        provider_format: RefProviderFormat::Base64,
        data_uri: true,
        view_order: view_order.iter().map(|v| v.to_string()).collect(),
        roles: ["init", "view-front", "view-left", "view-back", "view-right"].iter().map(|r| (r.to_string(), role())).collect(),
    });
    schema
}

fn refs(roles: &[&str]) -> Vec<ReferenceImage> {
    roles.iter().map(|r| ReferenceImage { kind: RefImageKind::Url, value: format!("https://x/{r}.png"), role: Some(r.to_string()), time_s: None }).collect()
}

#[test]
fn multiview_to_3d_needs_a_front_view() {
    let mut r = req(true);
    r.base.reference_images = refs(&["view-back", "view-left"]);
    let err = validate_model3d(&multiview_schema(&[]), r).unwrap_err();
    assert_eq!((err.code.as_str(), err.message.contains("view-front")), ("ref_role_required", true), "{}", err.message);
}

#[test]
fn an_init_image_and_views_together_are_refused() {
    // The mode comes from the roles: an init image means image-to-3D and
    // views mean multiview — both at once is neither.
    let mut r = req(true);
    r.base.reference_images = refs(&["init", "view-front", "view-back"]);
    let err = validate_model3d(&multiview_schema(&[]), r).unwrap_err();
    assert_eq!(err.code, "ref_role_conflict", "{}", err.message);
}

#[test]
fn views_a_vendor_takes_as_one_ordered_list_cannot_skip_one() {
    let order = ["front", "left", "back", "right"];
    let mut r = req(true);
    r.base.reference_images = refs(&["view-front", "view-left", "view-right"]);
    let err = validate_model3d(&multiview_schema(&order), r).unwrap_err();
    assert_eq!((err.code.as_str(), err.message.contains("view-back")), ("ref_role_required", true), "{}", err.message);
    let mut r = req(true);
    r.base.reference_images = refs(&["view-back", "view-front", "view-left"]);
    assert!(validate_model3d(&multiview_schema(&order), r).is_ok(), "sent in any order; none skipped");
    let mut r = req(true);
    r.base.reference_images = refs(&["view-front", "view-back"]);
    assert!(validate_model3d(&multiview_schema(&[]), r).is_ok(), "a model taking views by name may skip any");
}

#[test]
fn prompt_is_still_required() {
    let schema = schema_with(BTreeMap::new());
    let mut r = req(true);
    r.base.prompt = "   ".into();
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "prompt_required");
}

// ─── Against the shipped catalog ────────────────────────────────────────────
//
// The synthetic schemas above prove the mechanics. These prove the catalog a
// deployment actually serves: every canonical 3D param, refused or dropped on
// a real model that does not declare it and honoured on one that does, plus
// the vendor limits the fal rows encode. A catalog edit that loosens any of
// them fails here, before it can be billed.

fn catalog() -> CapabilityRegistry {
    CapabilityRegistry::shipped()
}

fn real(id: &str) -> ModelSchema {
    catalog().get(id).unwrap_or_else(|| panic!("{id} is not in the shipped catalog")).clone()
}

fn image_ref() -> ReferenceImage {
    ReferenceImage { kind: RefImageKind::Url, value: "https://example.com/robot.png".into(), role: Some("init".into()), time_s: None }
}

/// A request a given real model accepts as-is: an image for the image-only
/// models, a prompt for the rest.
fn valid_for(schema: &ModelSchema, strict: bool) -> Model3dGenerationRequest {
    let mut r = req(strict);
    r.base.model = schema.id.clone();
    if schema.capabilities.text_to_3d {
        r.base.prompt = "a low-poly fox".into();
    } else {
        r.base.prompt = String::new();
        r.base.reference_images = vec![image_ref()];
    }
    r
}

type Setter = fn(&mut Model3dGenerationRequest);
type IsSet = fn(&Model3dGenerationRequest) -> bool;

/// Every canonical 3D param, as (name, set-it, is-it-still-set).
fn every_3d_param() -> Vec<(&'static str, Setter, IsSet)> {
    vec![
        ("texture", |r| r.texture = Some(true), |r| r.texture.is_some()),
        ("pbr", |r| r.pbr = Some(true), |r| r.pbr.is_some()),
        ("rig", |r| r.rig = Some(true), |r| r.rig.is_some()),
        ("target_polycount", |r| r.target_polycount = Some(5000), |r| r.target_polycount.is_some()),
        // Not "auto", which asks for nothing and is left out.
        ("symmetry", |r| r.symmetry = Some("on".into()), |r| r.symmetry.is_some()),
        ("topology", |r| r.topology = Some("quad".into()), |r| r.topology.is_some()),
        ("skeleton", |r| r.skeleton = Some("humanoid".into()), |r| r.skeleton.is_some()),
        ("joint_naming", |r| r.joint_naming = Some("vrm".into()), |r| r.joint_naming.is_some()),
        ("height_m", |r| r.height_m = Some(1.8), |r| r.height_m.is_some()),
        ("animations", |r| r.animations = Some(vec![clip("walk", Some("walk"), None)]), |r| r.animations.is_some()),
        ("fps", |r| r.fps = Some(30), |r| r.fps.is_some()),
        ("negative_prompt", |r| r.base.negative_prompt = Some("blurry".into()), |r| r.base.negative_prompt.is_some()),
    ]
}

/// The params only a rig or an animation declares (3D doc §3B, §3C).
const RIG_PARAMS: [&str; 5] = ["skeleton", "joint_naming", "height_m", "animations", "fps"];

fn clip(name: &str, preset: Option<&str>, prompt: Option<&str>) -> AnimationRequest {
    AnimationRequest {
        name: Some(name.into()),
        preset: preset.map(str::to_string),
        prompt: prompt.map(str::to_string),
        duration_s: None,
        in_place: None,
        loop_requested: None,
    }
}

#[test]
fn every_3d_param_is_refused_in_strict_and_dropped_in_lax_where_undeclared() {
    // fal/trellis declares output_formats and seed and nothing else.
    let schema = real("fal/trellis");
    for (param, set, is_set) in every_3d_param() {
        assert!(!schema.params.contains_key(param), "fixture assumption: trellis does not declare {param}");
        if param == "height_m" {
            // 3D doc §3D: placement, which litegen applies to any mesh.
            let mut r = valid_for(&schema, true);
            set(&mut r);
            let out = validate_model3d(&schema, r).expect("height_m is placement on every model");
            assert!(is_set(&out.request) && out.dropped.is_empty());
            continue;
        }

        let mut r = valid_for(&schema, true);
        set(&mut r);
        let err = validate_model3d(&schema, r).unwrap_err();
        assert_eq!(err.code, "param_unsupported", "{param}");
        assert_eq!(err.param.as_deref(), Some(param));

        let mut r = valid_for(&schema, false);
        set(&mut r);
        let out = validate_model3d(&schema, r).unwrap_or_else(|e| panic!("{param} in lax: {e:?}"));
        assert!(out.dropped.iter().any(|d| d == param), "{param} must be reported dropped: {:?}", out.dropped);
        assert!(!is_set(&out.request), "{param} must be cleared from the request, not just reported");
    }
}

#[test]
fn every_declared_3d_param_passes_through_on_the_model_that_declares_it() {
    // mock/all-params-3d is the catalog's full-surface subject.
    let schema = real("mock/all-params-3d");
    for (param, set, is_set) in every_3d_param() {
        if param == "negative_prompt" || RIG_PARAMS.contains(&param) {
            continue; // no 3D generation model in the catalog declares these
        }
        let mut r = valid_for(&schema, true);
        set(&mut r);
        let out = validate_model3d(&schema, r).unwrap_or_else(|e| panic!("{param}: {e:?}"));
        assert!(out.dropped.is_empty(), "{param}: {:?}", out.dropped);
        assert!(is_set(&out.request), "{param} must survive validation");
    }
}

fn rig_request(strict: bool) -> Model3dGenerationRequest {
    let mut r = req(strict);
    r.base.model = "mock/rig-3d".into();
    r.base.prompt = String::new();
    r.source_model = Some(SourceRef { kind: SourceKind::Generation, value: "litegen-3d-x".into(), format: None });
    r
}

#[test]
fn the_rig_params_pass_through_on_the_rig_that_declares_them() {
    let schema = real("mock/rig-3d");
    for (param, set, is_set) in every_3d_param().into_iter().filter(|(p, _, _)| RIG_PARAMS[..3].contains(p)) {
        let mut r = rig_request(true);
        set(&mut r);
        let out = validate_model3d(&schema, r).unwrap_or_else(|e| panic!("{param}: {e:?}"));
        assert!(out.dropped.is_empty(), "{param}: {:?}", out.dropped);
        assert!(is_set(&out.request), "{param} must survive validation");
    }
}

#[test]
fn a_skeleton_or_naming_the_rig_does_not_offer_is_refused() {
    let schema = real("mock/rig-3d");
    let mut r = rig_request(false);
    r.skeleton = Some("quadruped".into());
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_enum_mismatch", Some("skeleton")));
    let mut r = rig_request(false);
    r.joint_naming = Some("unreal".into());
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_enum_mismatch", Some("joint_naming")));
}

#[test]
fn a_height_outside_the_rigs_range_is_refused() {
    let schema = real("mock/rig-3d");
    for h in [0.0, -1.0, 100.0, f64::NAN] {
        let mut r = rig_request(false);
        r.height_m = Some(h);
        let err = validate_model3d(&schema, r).unwrap_err();
        assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_out_of_range", Some("height_m")), "{h}");
    }
}

// ─── animations (3D doc §3C) ─────────────────────────────────────────────────

fn animate_request(clips: Vec<AnimationRequest>) -> Model3dGenerationRequest {
    let mut r = rig_request(true);
    r.base.model = "mock/animate-3d".into();
    r.animations = Some(clips);
    r
}

fn animate_err(clips: Vec<AnimationRequest>) -> ValidationError {
    validate_model3d(&real("mock/animate-3d"), animate_request(clips)).unwrap_err()
}

#[test]
fn a_clip_names_a_canonical_preset_or_one_of_the_models_own() {
    let out =
        validate_model3d(&real("mock/animate-3d"), animate_request(vec![clip("walk", Some("walk"), None), clip("wave", Some("mock:wave"), None)])).unwrap();
    assert_eq!(out.request.animations.as_ref().unwrap().len(), 2);
    let err = animate_err(vec![clip("moon", Some("moonwalk"), None)]);
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_enum_mismatch", Some("animations")), "{}", err.message);
}

#[test]
fn clip_names_are_unique_and_well_formed() {
    for clips in [
        vec![clip("walk", Some("walk"), None), clip("walk", Some("run"), None)],
        vec![clip("", Some("walk"), None)],
        vec![clip(&"a".repeat(65), Some("walk"), None)],
        vec![clip("walk cycle", Some("walk"), None)],
        vec![clip("walk/1", Some("walk"), None)],
    ] {
        let err = animate_err(clips.clone());
        assert_eq!((err.code.as_str(), err.param.as_deref()), ("animation_name_invalid", Some("animations")), "{clips:?}");
    }
    assert!(validate_model3d(&real("mock/animate-3d"), animate_request(vec![clip("Walk_01.v-2", Some("walk"), None)])).is_ok());
}

/// An animate request on `mock/animate-3d` with these clips, as a caller's
/// JSON: it reaches the validator only if it deserializes.
fn animate_json(clips: serde_json::Value) -> Model3dGenerationRequest {
    serde_json::from_value(serde_json::json!({
        "model": "mock/animate-3d",
        "source_model": { "type": "generation", "value": "litegen-3d-x" },
        "animations": clips,
    }))
    .expect("a clip may leave its name out, or send null")
}

/// The clip names a validated request carries, read through JSON.
fn clip_names(r: &Model3dGenerationRequest) -> Vec<serde_json::Value> {
    serde_json::to_value(r).unwrap()["animations"].as_array().unwrap().iter().map(|c| c["name"].clone()).collect()
}

/// E11c: litegen names a clip that leaves `name` out (or sends null): after
/// its canonical preset, else its preset id with every other character as
/// `_`; a prompt clip `clip-<n>`, its place in the list; `-2`, `-3`, … on a
/// name already taken.
#[test]
fn an_unnamed_clip_is_named_after_its_preset_or_its_place() {
    let r = animate_json(serde_json::json!([
        { "preset": "mock:walk" },
        { "name": null, "preset": "mock:walk" },
        { "preset": "mock:wave" },
        { "prompt": "a cheer", "duration_s": 3.0 },
        { "name": "walk-3", "preset": "mock:run" },
    ]));
    let out = validate_model3d(&real("mock/animate-3d"), r).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(clip_names(&out.request), ["walk", "walk-2", "mock_wave", "clip-4", "walk-3"]);
}

/// E11c: typed names are taken first and never changed.
#[test]
fn a_typed_name_is_kept_and_an_unnamed_clip_steps_around_it() {
    let r = animate_json(serde_json::json!([{ "preset": "mock:walk" }, { "name": "walk", "preset": "mock:run" }]));
    let out = validate_model3d(&real("mock/animate-3d"), r).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(clip_names(&out.request), ["walk-2", "walk"]);
}

/// E11c: a preset that leaves no legal name (empty) names the clip by its
/// place, so the caller gets the clip's own refusal, not a name it never sent.
#[test]
fn an_unnamed_clip_whose_preset_gives_no_name_is_named_by_its_place() {
    let r = animate_json(serde_json::json!([{ "name": "a", "preset": "mock:walk" }, { "preset": "" }]));
    let err = validate_model3d(&real("mock/animate-3d"), r).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_enum_mismatch", Some("animations")), "{}", err.message);
    assert!(err.message.contains("'clip-2'"), "{}", err.message);
}

/// E11c: a clip's refusal says which clip, by its place in the list.
#[test]
fn a_clips_refusal_names_its_place_in_the_list() {
    let mut timed = clip("b", Some("walk"), None);
    timed.duration_s = Some(3.0);
    let err = animate_err(vec![clip("a", Some("walk"), None), timed]);
    assert_eq!(err.code, "animation_clip_invalid", "{}", err.message);
    assert!(err.message.contains("clip 2"), "{}", err.message);
    let err = animate_err(vec![clip("a", Some("walk"), None), clip("a", Some("run"), None)]);
    assert_eq!(err.code, "animation_name_invalid", "{}", err.message);
    assert!(err.message.contains("clip 2"), "{}", err.message);
}

#[test]
fn a_clip_is_exactly_one_of_a_preset_or_a_prompt() {
    for c in [clip("both", Some("walk"), Some("a cheer")), clip("neither", None, None)] {
        let err = animate_err(vec![c]);
        assert_eq!((err.code.as_str(), err.param.as_deref()), ("animation_clip_invalid", Some("animations")));
    }
    let mut timed = clip("walk", Some("walk"), None);
    timed.duration_s = Some(3.0);
    assert_eq!(animate_err(vec![timed]).code, "animation_clip_invalid", "a preset's length is the preset's");
}

#[test]
fn a_prompt_clip_lasts_within_the_models_text_to_motion_range() {
    let mut cheer = clip("cheer", None, Some("raises both fists and cheers"));
    cheer.duration_s = Some(3.0);
    assert!(validate_model3d(&real("mock/animate-3d"), animate_request(vec![cheer.clone()])).is_ok());
    for d in [0.5, 10.5, f64::NAN] {
        cheer.duration_s = Some(d);
        let err = animate_err(vec![cheer.clone()]);
        assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_out_of_range", Some("animations")), "{d}");
    }
}

#[test]
fn a_prompt_clip_needs_a_model_that_makes_motion_from_text() {
    let mut schema = real("mock/animate-3d");
    if let Some(ParamSpec::AnimationList(a)) = schema.params.get_mut("animations") {
        a.text_to_motion = None;
    }
    let err = validate_model3d(&schema, animate_request(vec![clip("cheer", None, Some("cheers"))])).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_unsupported", Some("animations")));
}

#[test]
fn a_clip_list_is_never_empty_nor_longer_than_the_model_allows() {
    assert_eq!(animate_err(vec![]).code, "param_out_of_range");
    let six: Vec<AnimationRequest> = (0..6).map(|i| clip(&format!("c{i}"), Some("walk"), None)).collect();
    let err = animate_err(six);
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_too_many", Some("animations")));
}

#[test]
fn fps_on_an_animation_stays_in_its_range() {
    let mut r = animate_request(vec![clip("walk", Some("walk"), None)]);
    r.fps = Some(61);
    let err = validate_model3d(&real("mock/animate-3d"), r).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_out_of_range", Some("fps")));
}

#[test]
fn rodins_seed_ceiling_is_its_u16_maximum() {
    // Hyper3dRodinInput.seed is 0..=65535; fal answers more with a 422.
    let schema = real("fal/hyper3d-rodin");
    let mut r = valid_for(&schema, true);
    r.base.seed = Some(65_535);
    assert!(validate_model3d(&schema, r).is_ok());
    let mut r = valid_for(&schema, true);
    r.base.seed = Some(65_536);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "param_out_of_range");
    assert_eq!(err.param.as_deref(), Some("seed"));
}

#[test]
fn rodins_prompt_limit_is_1024_characters_not_bytes() {
    // Hyper3dRodinInput.prompt is `maxLength: 1024`, which JSON Schema counts
    // in characters. A byte count would refuse a non-ASCII prompt fal accepts.
    let schema = real("fal/hyper3d-rodin");
    let mut r = valid_for(&schema, true);
    r.base.prompt = "é".repeat(1024); // 2048 bytes, 1024 characters
    assert!(validate_model3d(&schema, r).is_ok(), "1024 characters is within the limit");
    let mut r = valid_for(&schema, true);
    r.base.prompt = "a".repeat(1025);
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "prompt_too_long");
}

#[test]
fn image_only_models_take_no_prompt() {
    // TrellisInput and Hunyuan3dV2Input define no prompt field. A prompt sent
    // there would have gone nowhere while the call answered 200.
    for id in ["fal/trellis", "fal/hunyuan3d-v2"] {
        let schema = real(id);
        assert_eq!(schema.prompt.max_length, Some(0), "{id}");

        let mut r = valid_for(&schema, true);
        r.base.prompt = "a fox".into();
        let err = validate_model3d(&schema, r).unwrap_err();
        assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_unsupported", Some("prompt")), "{id}");

        let mut r = valid_for(&schema, false);
        r.base.prompt = "a fox".into();
        let out = validate_model3d(&schema, r).unwrap();
        assert!(out.dropped.iter().any(|d| d == "prompt"), "{id}: {:?}", out.dropped);
        assert!(out.request.base.prompt.is_empty(), "{id}: a dropped prompt is cleared");
    }
}

#[test]
fn image_only_models_require_their_image() {
    for id in ["fal/trellis", "fal/hunyuan3d-v2"] {
        let schema = real(id);
        let mut r = valid_for(&schema, true);
        r.base.reference_images.clear();
        let err = validate_model3d(&schema, r).unwrap_err();
        assert_eq!(err.code, "ref_role_required", "{id}: {}", err.message);
    }
}

#[test]
fn text_to_3d_needs_a_prompt_even_where_the_prompt_is_optional() {
    // Rodin's prompt is optional because images make it so — but a request
    // with neither has nothing to generate from and fal would refuse it.
    let schema = real("fal/hyper3d-rodin");
    assert!(!schema.prompt.required, "fixture assumption");

    let mut r = valid_for(&schema, true);
    r.base.prompt = "  ".into();
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("prompt_required", Some("prompt")));

    let mut r = valid_for(&schema, true);
    r.base.prompt = String::new();
    r.base.reference_images = vec![image_ref()];
    assert!(validate_model3d(&schema, r).is_ok(), "image-to-3D needs no prompt");
}

#[test]
fn rodin_serves_the_derivable_set_from_one_job_but_not_two_native_formats() {
    let schema = real("fal/hyper3d-rodin");
    let ask = |formats: &[&str]| {
        let mut r = valid_for(&schema, true);
        r.output_formats = Some(formats.iter().map(|f| f.to_string()).collect());
        validate_model3d(&schema, r)
    };
    assert!(ask(&["glb", "obj", "stl", "ply"]).is_ok(), "one glb, three derived");
    assert!(ask(&["fbx"]).is_ok(), "one native fbx");
    assert!(ask(&["usdz"]).is_ok(), "one native usdz");
    // The budget follows what the converter can make. While fbx cannot be
    // derived, glb + fbx needs two Rodin jobs and a scalar field gives one;
    // once it can, one Rodin job (fbx) serves both.
    if is_derivable("fbx") {
        assert!(ask(&["glb", "fbx"]).is_ok(), "fbx from Rodin, glb derived from it");
    } else {
        assert_eq!(ask(&["glb", "fbx"]).unwrap_err().code, "param_too_many", "two vendor jobs");
        assert_eq!(ask(&["fbx", "obj"]).unwrap_err().code, "param_too_many", "obj cannot be derived from fbx");
    }
    let threemf = ask(&["3mf"]);
    if is_derivable("3mf") {
        assert!(threemf.is_ok(), "derived from the glb");
    } else {
        assert_eq!(threemf.unwrap_err().code, "param_enum_mismatch", "Rodin cannot emit 3mf and we cannot derive it");
    }
}

#[test]
fn glb_only_models_deliver_the_whole_derivable_set() {
    for id in ["fal/trellis", "fal/hunyuan3d-v2", "mock/mesh-3d"] {
        let schema = real(id);
        let mut r = valid_for(&schema, true);
        r.output_formats = Some(vec!["obj".into(), "stl".into(), "ply".into()]);
        assert!(validate_model3d(&schema, r).is_ok(), "{id}");

        // Every container the converter makes, fbx and usdz included.
        let mut r = valid_for(&schema, true);
        r.output_formats = Some(litegen::proxy::model3d_convert::derivable_formats());
        assert!(validate_model3d(&schema, r).is_ok(), "{id}: the whole derivable set");

        let mut r = valid_for(&schema, true);
        r.output_formats = Some(vec!["blend".into()]);
        let err = validate_model3d(&schema, r).unwrap_err();
        assert_eq!(err.code, "param_enum_mismatch", "{id}");
        assert!(err.message.contains("ply"), "{id}: the error lists what is deliverable: {}", err.message);
    }
}

#[test]
fn texture_and_pbr_go_only_where_the_vendor_has_a_field_for_them() {
    // Hunyuan3D maps `texture` onto `textured_mesh`; Rodin maps `pbr` onto
    // `material`. Neither has the other's knob.
    let hunyuan = real("fal/hunyuan3d-v2");
    let mut r = valid_for(&hunyuan, true);
    r.texture = Some(true);
    assert!(validate_model3d(&hunyuan, r).is_ok());
    let mut r = valid_for(&hunyuan, true);
    r.pbr = Some(true);
    assert_eq!(validate_model3d(&hunyuan, r).unwrap_err().param.as_deref(), Some("pbr"));

    let rodin = real("fal/hyper3d-rodin");
    let mut r = valid_for(&rodin, true);
    r.pbr = Some(false);
    assert!(validate_model3d(&rodin, r).is_ok());
    let mut r = valid_for(&rodin, true);
    r.texture = Some(true);
    assert_eq!(validate_model3d(&rodin, r).unwrap_err().param.as_deref(), Some("texture"));
}

#[test]
fn a_vendor_field_outside_the_allowlist_is_refused_in_strict_mode() {
    // `extra` is the escape hatch for endpoint fields the canonical vocabulary
    // does not cover — bounded by each model's extra_allowlist.
    let schema = real("fal/trellis");
    let mut r = valid_for(&schema, true);
    r.base.extra = Some(serde_json::json!({ "mesh_simplify": 0.95, "texture_size": 2048 }));
    assert!(validate_model3d(&schema, r).is_ok());
    let mut r = valid_for(&schema, true);
    r.base.extra = Some(serde_json::json!({ "geometry_file_format": "fbx" }));
    let err = validate_model3d(&schema, r).unwrap_err();
    assert_eq!(err.code, "extra_key_unsupported");
    assert_eq!(err.param.as_deref(), Some("extra.geometry_file_format"));
}

// ─── source_model (3D doc §3A) ───────────────────────────────────────────────

fn rig_schema() -> ModelSchema {
    let mut s = schema_with(BTreeMap::from([(
        "source_model".to_string(),
        ParamSpec::SourceModel(ParamSpecSourceModel { formats: vec!["glb".into()], ..Default::default() }),
    )]));
    s.id = "mock/rig-3d".into();
    s.task = ModelTask::Rig;
    s.capabilities = ModelCapabilityFlags::default();
    s.prompt = PromptSpec { required: false, min_length: None, max_length: Some(0), required_for_text_to_video: false };
    s
}

fn source(kind: SourceKind, value: &str, format: Option<&str>) -> SourceRef {
    SourceRef { kind, value: value.into(), format: format.map(str::to_string) }
}

fn rig_req(src: Option<SourceRef>) -> Model3dGenerationRequest {
    let mut r = req(true);
    r.base.model = "mock/rig-3d".into();
    r.base.prompt = String::new();
    r.source_model = src;
    r
}

#[test]
fn source_model_is_refused_in_strict_and_dropped_in_lax_where_undeclared() {
    let schema = schema_with(BTreeMap::new());
    let mut strict = req(true);
    strict.source_model = Some(source(SourceKind::Generation, "litegen-3d-x", None));
    let err = validate_model3d(&schema, strict).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_unsupported", Some("source_model")));

    let mut lax = req(false);
    lax.source_model = Some(source(SourceKind::Generation, "litegen-3d-x", None));
    let out = validate_model3d(&schema, lax).unwrap();
    assert!(out.request.source_model.is_none());
    assert!(out.dropped.contains(&"source_model".to_string()));
}

#[test]
fn an_operation_without_its_source_is_refused() {
    let err = validate_model3d(&rig_schema(), rig_req(None)).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("source_model_required", Some("source_model")));
}

#[test]
fn a_url_or_base64_source_needs_its_format() {
    for kind in [SourceKind::Url, SourceKind::Base64] {
        let err = validate_model3d(&rig_schema(), rig_req(Some(source(kind, "x", None)))).unwrap_err();
        assert_eq!(err.code, "source_format_required", "{kind:?}");
    }
    // A generation is read from its own record; its format is known.
    assert!(validate_model3d(&rig_schema(), rig_req(Some(source(SourceKind::Generation, "litegen-3d-x", None)))).is_ok());
}

#[test]
fn a_source_format_outside_the_vocabulary_is_refused() {
    let err = validate_model3d(&rig_schema(), rig_req(Some(source(SourceKind::Url, "https://x/a.blend", Some("blend"))))).unwrap_err();
    assert_eq!(err.code, "source_format_unsupported");
}

#[test]
fn an_operation_needs_neither_a_prompt_nor_a_reference_image() {
    // The text-to-3D checks belong to generation, which infers its mode from
    // references; an operation's input is its source.
    let out = validate_model3d(&rig_schema(), rig_req(Some(source(SourceKind::Generation, "litegen-3d-x", None)))).unwrap();
    assert_eq!(out.request.source_model.unwrap().value, "litegen-3d-x");
}

/// 3D doc §3B: every naming scheme but `vendor` names humanoid bones, so it
/// cannot apply to a quadruped's rig.
#[test]
fn a_humanoid_naming_scheme_on_another_skeleton_is_refused() {
    let schema = real("meshy/rig");
    let mut r = rig_request(false);
    r.base.model = "meshy/rig".into();
    r.skeleton = Some("quadruped".into());
    r.joint_naming = Some("vrm".into());
    let err = validate_model3d(&schema, r.clone()).unwrap_err();
    assert_eq!((err.code.as_str(), err.param.as_deref()), ("param_conflict", Some("joint_naming")));
    r.joint_naming = Some("vendor".into());
    assert!(validate_model3d(&schema, r.clone()).is_ok());
    r.skeleton = None;
    r.joint_naming = Some("unity".into());
    assert!(validate_model3d(&schema, r).is_ok(), "the row's default skeleton is humanoid");
}

/// The 2026-10-31 audit: a model declaring `height_m` with no ceiling of its
/// own (`meshy/rig`, `fal/meshy-rig`) let any height through — 1e9 m passed —
/// though litegen's own placement stops at 10,000 m.
#[test]
fn a_model_declared_height_with_no_ceiling_still_meets_litegens() {
    let mut params = BTreeMap::new();
    params.insert(
        "height_m".to_string(),
        ParamSpec::Float(ParamSpecFloat { min: Some(0.1), max: None, default: None, values: vec![], label: None, description: None }),
    );
    let schema = schema_with(params);
    let mut r = req(true);
    r.height_m = Some(1e9);
    let e = validate_model3d(&schema, r.clone()).unwrap_err();
    assert_eq!(e.code, "param_out_of_range");
    r.height_m = Some(1.8);
    assert!(validate_model3d(&schema, r).is_ok());
}

/// The 2026-10-31 audit: an animate model accepted a request naming no clip
/// and completed with none (Meshy's adapter refuses at submit).
#[test]
fn an_animate_model_needs_a_clip() {
    let mut schema = schema_with(BTreeMap::new());
    schema.task = ModelTask::Animate;
    let e = validate_model3d(&schema, req(true)).unwrap_err();
    assert_eq!((e.code.as_str(), e.param.as_deref()), ("param_required", Some("animations")));
}
