#[cfg(test)]
mod tests {
    use crate::capabilities::*;

    fn yaml(s: &str) -> Result<CapabilityRegistry, LoadError> {
        CapabilityRegistry::from_yaml_strs(&[("test.yaml", s)])
    }

    #[test]
    fn loads_single_model() {
        let r = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r.get("x/m").unwrap().id, "x/m");
    }

    /// A row may name a setting its provider needs beside the key. It is a
    /// field's name, as `GET /v1/providers` lists it, not a sentence about one.
    #[test]
    fn needs_setting_is_the_name_of_a_setting() {
        let row = |needs: &str| {
            yaml(&format!(
                "models:\n  - id: x/m\n    provider: x\n    media_type: video\n    display_name: M\n    pricing: {{ base_cost_usd: 0.01 }}\n    capabilities: {{ text_to_video: true }}\n    prompt: {{ required: true }}\n    needs_setting: {needs}\n"
            ))
        };
        let served = serde_json::to_value(row("s3_output_uri").expect("a setting's name").get("x/m").unwrap()).unwrap();
        assert_eq!(served["needs_setting"], "s3_output_uri");
        for bad in ["\"\"", "\"the bucket\"", "S3_OUTPUT_URI", "workspace-id", "_id", "2_buckets"] {
            let err = row(bad).expect_err(bad).to_string();
            assert!(err.contains("needs_setting") && err.contains("x/m"), "{bad}: {err}");
        }
    }

    #[test]
    fn rejects_duplicate_id() {
        let err = CapabilityRegistry::from_yaml_strs(&[
            ("a.yaml", "models:\n  - id: x/m\n    provider: x\n    media_type: image\n    display_name: M\n    pricing: { base_cost_usd: 0.01 }\n    capabilities: { text_to_image: true }\n    prompt: { required: true }\n"),
            ("b.yaml", "models:\n  - id: x/m\n    provider: x\n    media_type: image\n    display_name: M\n    pricing: { base_cost_usd: 0.01 }\n    capabilities: { text_to_image: true }\n    prompt: { required: true }\n"),
        ]).unwrap_err();
        let s = err.to_string();
        assert!(s.contains("duplicate"));
        assert!(s.contains("x/m"));
    }

    #[test]
    fn rejects_provider_id_mismatch() {
        let err = yaml(
            r#"
models:
  - id: foo/m
    provider: x
    media_type: image
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("provider prefix"));
    }

    #[test]
    fn rejects_unknown_param_key() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
    params:
      unknown_param:
        kind: int
"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("unknown_param"));
    }

    #[test]
    fn rejects_field_map_undeclared_role() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format:
        form: multipart
        field_map: { init: image, ghost: mask }
      roles:
        init: { required: false, min_count: 0, max_count: 1 }
"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("ghost"));
    }

    #[test]
    fn rejects_freeform_min_gt_max() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
    params:
      size:
        kind: size
        mode: freeform
        min_width: 1000
        max_width: 100
        min_height: 100
        max_height: 1000
"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("min_width"));
    }

    // ─── output_formats ─────────────────────────────────────────────────────
    //
    // These checks are what keep a model from advertising a container its
    // provider cannot emit — the failure this param exists to close, and one
    // that is otherwise invisible until a caller is billed for a generation
    // whose promised format never arrives.

    fn model3d_yaml(params: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/m
    provider: x
    media_type: model3d
    display_name: M
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_3d: true }}
    prompt: {{ required: true }}
    params:
{params}
"#
        ))
    }

    #[test]
    fn accepts_a_well_formed_output_formats_spec() {
        let r =
            model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb, obj]\n        max_items: 2\n        default: [glb]\n")
                .unwrap();
        let spec = r.get("x/m").unwrap().output_formats_spec().unwrap();
        assert_eq!(spec.enum_values, vec!["glb", "obj"]);
        assert_eq!(spec.max_items, Some(2));
    }

    #[test]
    fn rejects_output_formats_declared_with_the_wrong_kind() {
        // `output_formats_spec` reads a kind mismatch as "no spec at all", which
        // would quietly disable format validation for the whole model — so the
        // catalog must not load in the first place.
        let err = model3d_yaml("      output_formats:\n        kind: string\n        enum_values: [glb]\n").unwrap_err();
        assert!(err.to_string().contains("string_array"), "{err}");
    }

    #[test]
    fn rejects_an_output_formats_spec_without_glb() {
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [obj, stl]\n").unwrap_err();
        assert!(err.to_string().contains("glb"), "{err}");
    }

    #[test]
    fn rejects_max_items_larger_than_the_declared_formats() {
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb]\n        max_items: 3\n").unwrap_err();
        assert!(err.to_string().contains("max_items"), "{err}");
    }

    #[test]
    fn rejects_zero_max_items() {
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb]\n        max_items: 0\n").unwrap_err();
        assert!(err.to_string().contains("max_items"), "{err}");
    }

    #[test]
    fn rejects_a_default_outside_the_declared_formats() {
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb]\n        default: [fbx]\n").unwrap_err();
        assert!(err.to_string().contains("default"), "{err}");
    }

    #[test]
    fn rejects_a_default_longer_than_max_items() {
        let err = model3d_yaml(
            "      output_formats:\n        kind: string_array\n        enum_values: [glb, obj]\n        max_items: 1\n        default: [glb, obj]\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("default"), "{err}");
    }

    #[test]
    fn accepts_containers_one_vendor_job_returns_together() {
        let r = model3d_yaml(
            "      output_formats:\n        kind: string_array\n        enum_values: [glb, fbx]\n        max_items: 1\n        returned_together: [glb, fbx]\n",
        )
        .unwrap();
        assert_eq!(r.get("x/m").unwrap().output_formats_spec().unwrap().returned_together, vec!["glb", "fbx"]);
    }

    /// The keep-nothing rule promises what `returned_together` names, so it
    /// must name containers the vendor makes, its glb among them.
    #[test]
    fn rejects_returned_together_the_vendor_does_not_make() {
        for (together, named) in [("[glb, obj]", "obj"), ("[fbx]", "glb")] {
            let loaded = model3d_yaml(&format!(
                "      output_formats:\n        kind: string_array\n        enum_values: [glb, fbx]\n        max_items: 1\n        returned_together: {together}\n",
            ));
            let err = loaded.err().map(|e| e.to_string()).unwrap_or_default();
            assert!(err.contains("returned_together") && err.contains(named), "{together}: {err:?}");
        }
    }

    #[test]
    fn rejects_a_model_carrying_both_format_spellings() {
        let err = model3d_yaml(
            "      output_formats:\n        kind: string_array\n        enum_values: [glb]\n      output_format:\n        kind: string\n        enum_values: [glb]\n",
        ).unwrap_err();
        assert!(err.to_string().contains("superseded"), "{err}");
    }

    #[test]
    fn the_superseded_scalar_spelling_still_loads_on_its_own() {
        // A deployment pointing at its own models dir must keep booting across
        // the release that introduces the plural.
        let r = model3d_yaml("      output_format:\n        kind: string\n        enum_values: [glb, obj]\n        default: glb\n").unwrap();
        let spec = r.get("x/m").unwrap().output_formats_spec().unwrap();
        assert_eq!(spec.enum_values, vec!["glb", "obj"]);
        // A scalar vendor field can only ever produce one container per job.
        assert_eq!(spec.max_items, Some(1));
        assert_eq!(spec.default, vec!["glb"]);
    }

    #[test]
    fn rejects_a_canonical_param_declared_with_the_wrong_kind() {
        // It would load, `supports_pbr` would say yes, and the validator — which
        // reads `pbr` only as a Bool — would refuse it on every request.
        let err = model3d_yaml("      pbr: { kind: string, enum_values: [on, off] }\n").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("'pbr'") && msg.contains("kind: bool"), "{msg}");
    }

    #[test]
    fn duration_seconds_may_be_a_float_or_an_int() {
        for kind in ["float", "int"] {
            let r = yaml(&format!(
                r#"
models:
  - id: x/v
    provider: x
    media_type: video
    display_name: V
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_video: true }}
    prompt: {{ required: true }}
    params:
      duration_seconds: {{ kind: {kind}, min: 1, max: 10 }}
"#
            ));
            assert!(r.is_ok(), "{kind}: {:?}", r.err());
        }
    }

    #[test]
    fn rejects_a_docs_url_that_is_not_absolute_https() {
        for bad in ["http://fal.ai/models/x/api", "fal.ai/models/x/api", "/models/x/api", "https://"] {
            let err = yaml(&format!(
                r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    docs_url: "{bad}"
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true }}
    prompt: {{ required: true }}
"#
            ))
            .unwrap_err();
            assert!(err.to_string().contains("docs_url"), "{bad}: {err}");
        }
    }

    /// A `docs_url:` written into the middle of a wrapped `description:` takes
    /// the description's next line as part of the URL (YAML folds the plain
    /// scalar): "https://docs.bfl.ml/… generation and multi-reference editing."
    /// `Url::parse` percent-encodes the spaces and accepts it, so the loader
    /// refuses whitespace itself.
    #[test]
    fn rejects_a_docs_url_that_swallowed_the_next_line() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    description: A model that is the default for image
    docs_url: https://docs.bfl.ml/api-reference/models/x
      generation and multi-reference editing.
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("docs_url"), "{err}");
    }

    #[test]
    fn an_https_docs_url_loads_and_is_kept() {
        let r = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    docs_url: https://fal.ai/models/fal-ai/trellis/api
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap();
        assert_eq!(r.get("x/m").unwrap().docs_url.as_deref(), Some("https://fal.ai/models/fal-ai/trellis/api"),);
    }

    #[test]
    fn rejects_an_output_format_outside_the_3d_vocabulary() {
        // A typo here would advertise a container no observer of completion
        // could ever find, failing every generation that asked for it.
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb, gbl]\n").unwrap_err();
        assert!(err.to_string().contains("'gbl'"), "{err}");
    }

    #[test]
    fn the_3d_vocabulary_is_spelled_canonically() {
        // Validation folds case, but the catalog is what clients are served.
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb, OBJ]\n").unwrap_err();
        assert!(err.to_string().contains("'OBJ'"), "{err}");
    }

    #[test]
    fn rejects_topology_and_symmetry_outside_their_vocabularies() {
        let err = model3d_yaml("      topology: { kind: string, enum_values: [triangle, voxel] }\n").unwrap_err();
        assert!(err.to_string().contains("'voxel'"), "{err}");
        let err = model3d_yaml("      symmetry: { kind: string, enum_values: [off, mirror] }\n").unwrap_err();
        assert!(err.to_string().contains("'mirror'"), "{err}");
    }

    #[test]
    fn rejects_skeleton_and_joint_naming_outside_their_vocabularies() {
        // 3D doc §3B: Tripo's rig_type values with its biped named humanoid,
        // and the joint conventions a vendor or litegen can produce.
        let err = model3d_yaml("      skeleton: { kind: string, enum_values: [humanoid, dragon] }\n").unwrap_err();
        assert!(err.to_string().contains("'dragon'"), "{err}");
        let err = model3d_yaml("      joint_naming: { kind: string, enum_values: [vendor, blender] }\n").unwrap_err();
        assert!(err.to_string().contains("'blender'"), "{err}");
        assert!(model3d_yaml(
            "      skeleton: { kind: string, enum_values: [humanoid, quadruped, hexapod, octopod, avian, serpentine, aquatic, other] }\n      joint_naming: { kind: string, enum_values: [vendor, vrm, mixamo, unity, unreal] }\n      height_m: { kind: float, min: 0.1, max: 10.0 }\n",
        ).is_ok());
    }

    #[test]
    fn height_m_is_a_float() {
        // Dashboard-server review #4: a 3D row's own `height_m` of any other
        // kind would be served as declared while the validator, which reads
        // only a float spec, applied litegen's bound instead.
        for spec in ["{ kind: int, min: 1, max: 3 }", "{ kind: string, enum_values: [tall] }"] {
            let err = model3d_yaml(&format!("      height_m: {spec}\n")).unwrap_err();
            assert!(err.to_string().contains("declares 'height_m' as kind:") && err.to_string().contains("it must be kind: float"), "{spec}: {err}");
        }
    }

    #[test]
    fn rejects_a_required_prompt_that_may_not_be_sent() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: model3d
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { image_to_3d: true }
    prompt: { required: true, max_length: 0 }
"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("max_length is 0"), "{err}");
    }

    #[test]
    fn derivable_values_cannot_be_set_from_yaml() {
        // It is computed by the server from what the vendor emits; a catalog
        // that could set it could promise conversions litegen cannot perform.
        let err = model3d_yaml("      output_formats:\n        kind: string_array\n        enum_values: [glb]\n        derivable_values: [fbx]\n").unwrap_err();
        assert!(err.to_string().contains("derivable_values"), "{err}");
    }

    #[test]
    fn required_for_text_to_video_is_a_video_text_mode_rule() {
        // N3: it refuses a text-to-video request with no prompt, so it goes
        // on a video model that has a text-to-video mode.
        let row = |media: &str, caps: &str, refs: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/m
    provider: x
    media_type: {media}
    display_name: M
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ {caps} }}
    prompt: {{ required: false, required_for_text_to_video: true }}
{refs}
"#
            ))
        };
        let frames = "    ref_inputs:\n      max_total: 1\n      default_role: first_frame\n      provider_format: { form: url }\n      roles:\n        first_frame: { required: false, min_count: 0, max_count: 1 }";
        let ok = row("video", "text_to_video: true, image_to_video: true", frames);
        assert!(ok.is_ok(), "{:?}", ok.err());
        for (media, caps, refs) in [("image", "text_to_image: true", ""), ("video", "image_to_video: true", frames)] {
            let err = row(media, caps, refs).unwrap_err().to_string();
            assert!(err.contains("required_for_text_to_video") && err.contains("text-to-video mode"), "{media} {caps}: {err}");
        }
    }

    #[test]
    fn needs_first_frame_is_a_video_last_frame_rule() {
        // FU-LASTFRAME: it refuses a last frame sent without a first, so it
        // goes on a video model's `last_frame` role, beside a role that
        // starts the clip (`first_frame`, or `init` on older rows).
        let row = |media: &str, caps: &str, roles: &[(&str, bool)]| {
            let mut block = String::new();
            for (name, needs) in roles {
                let flag = if *needs { ", needs_first_frame: true" } else { "" };
                block.push_str(&format!("        {name}: {{ required: false, min_count: 0, max_count: 1{flag} }}\n"));
            }
            yaml(&format!(
                "models:\n  - id: x/m\n    provider: x\n    media_type: {media}\n    display_name: M\n    pricing: {{ base_cost_usd: 0.01 }}\n    capabilities: {{ {caps} }}\n    prompt: {{ required: true }}\n    ref_inputs:\n      max_total: 2\n      default_role: {}\n      provider_format: {{ form: url }}\n      roles:\n{block}",
                roles[0].0
            ))
        };
        let video = "text_to_video: true, image_to_video: true";
        for roles in [&[("first_frame", false), ("last_frame", true)][..], &[("init", false), ("last_frame", true)][..]] {
            let ok = row("video", video, roles);
            assert!(ok.is_ok(), "{roles:?}: {:?}", ok.err());
        }
        for (media, caps, roles) in [
            ("video", video, &[("first_frame", true), ("last_frame", false)][..]),
            ("video", video, &[("last_frame", true), ("reference", false)][..]),
            ("image", "text_to_image: true, image_to_image: true", &[("init", false), ("last_frame", true)][..]),
        ] {
            let err = row(media, caps, roles).expect_err(&format!("{media} {roles:?}")).to_string();
            assert!(err.contains("needs_first_frame") && err.contains("x/m"), "{media} {roles:?}: {err}");
        }
    }

    /// One row of `roles` (name, the rest of its spec after `max_count`), the
    /// first role the default; `media` and `caps` as YAML.
    fn roles_row(media: &str, caps: &str, roles: &[(&str, &str)]) -> Result<CapabilityRegistry, LoadError> {
        let mut block = String::new();
        for (name, more) in roles {
            block.push_str(&format!("        {name}: {{ required: false, min_count: 0, max_count: 1{more} }}\n"));
        }
        yaml(&format!(
            "models:\n  - id: x/m\n    provider: x\n    media_type: {media}\n    display_name: M\n    pricing: {{ base_cost_usd: 0.01 }}\n    capabilities: {{ {caps} }}\n    prompt: {{ required: true }}\n    ref_inputs:\n      max_total: 3\n      default_role: {}\n      provider_format: {{ form: url }}\n      roles:\n{block}",
            roles[0].0
        ))
    }

    #[test]
    fn needs_first_frame_goes_on_a_video_reference_role_beside_a_start_frame() {
        // catalog-rules: Runway's Kling O3 takes reference images on
        // image-to-video only, so its `reference` role says it needs a first
        // frame too; on a row with no role that starts the clip, or off a
        // video model, it would refuse every reference.
        let video = "text_to_video: true, image_to_video: true";
        let needs = ", needs_first_frame: true";
        for roles in [
            &[("first_frame", ""), ("reference", needs)][..],
            &[("init", ""), ("reference", needs)][..],
            &[("first_frame", ""), ("last_frame", needs), ("reference", needs)][..],
        ] {
            let ok = roles_row("video", video, roles);
            assert!(ok.is_ok(), "{roles:?}: {:?}", ok.err());
        }
        for (media, caps, roles) in [
            ("video", video, &[("reference", needs)][..]),
            ("video", video, &[("last_frame", ""), ("reference", needs)][..]),
            ("image", "text_to_image: true, image_to_image: true", &[("init", ""), ("reference", needs)][..]),
        ] {
            let err = roles_row(media, caps, roles).expect_err(&format!("{media} {roles:?}")).to_string();
            assert!(err.contains("needs_first_frame") && err.contains("x/m"), "{media} {roles:?}: {err}");
        }
    }

    #[test]
    fn a_role_that_needs_a_first_frame_can_be_sent_with_one() {
        // catalog-rules: a role that goes only beside a first frame, but that
        // `not_with` keeps from every role that starts the clip (named either
        // way round), could never be sent.
        let video = "text_to_video: true, image_to_video: true";
        let needs = ", needs_first_frame: true";
        for roles in [
            &[("first_frame", ""), ("init", ""), ("reference", ", needs_first_frame: true, not_with: [init]")][..],
            &[("first_frame", ""), ("last_frame", ""), ("reference", ", needs_first_frame: true, not_with: [last_frame]")][..],
        ] {
            let ok = roles_row("video", video, roles);
            assert!(ok.is_ok(), "{roles:?}: {:?}", ok.err());
        }
        for roles in [
            &[("first_frame", ""), ("reference", ", needs_first_frame: true, not_with: [first_frame]")][..],
            &[("first_frame", ", not_with: [reference]"), ("reference", needs)][..],
            &[("first_frame", ""), ("last_frame", ", needs_first_frame: true, not_with: [first_frame]")][..],
        ] {
            let err = roles_row("video", video, roles).expect_err(&format!("{roles:?}")).to_string();
            assert!(err.contains("needs_first_frame") && err.contains("not_with") && err.contains("x/m"), "{roles:?}: {err}");
        }
    }

    #[test]
    fn a_role_can_name_the_roles_it_is_never_sent_with() {
        // vidu-mix: Vidu takes first/last frames or reference images, never
        // both in one request, so its `reference` role names the frame roles.
        let r = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: video
    display_name: M
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_video: true, image_to_video: true }
    prompt: { required: true }
    ref_inputs:
      max_total: 3
      default_role: first_frame
      provider_format: { form: url }
      roles:
        first_frame: { required: false, min_count: 0, max_count: 1 }
        last_frame: { required: false, min_count: 0, max_count: 1, needs_first_frame: true }
        reference: { required: false, min_count: 0, max_count: 1, not_with: [first_frame, last_frame] }
"#,
        );
        assert!(r.is_ok(), "the rule loads: {:?}", r.as_ref().err());
        let r = r.unwrap();
        let roles = &r.get("x/m").unwrap().ref_inputs.as_ref().unwrap().roles;
        let served = |role: &str| serde_json::to_value(&roles[role]).unwrap();
        assert_eq!(served("reference")["not_with"], serde_json::json!(["first_frame", "last_frame"]));
        assert!(served("first_frame").get("not_with").is_none(), "an empty list is left out: {}", served("first_frame"));
    }

    #[test]
    fn not_with_names_another_optional_role_of_the_model() {
        // vidu-mix: `not_with` names another role the row declares, and
        // neither of the two is required: then the other could never be sent.
        let row = |first: &str, reference: &str| {
            yaml(&format!(
                "models:\n  - id: x/m\n    provider: x\n    media_type: video\n    display_name: M\n    pricing: {{ base_cost_usd: 0.01 }}\n    capabilities: {{ text_to_video: true, image_to_video: true }}\n    prompt: {{ required: true }}\n    ref_inputs:\n      max_total: 2\n      default_role: first_frame\n      provider_format: {{ form: url }}\n      roles:\n        first_frame: {{ {first} }}\n        reference: {{ {reference} }}\n"
            ))
        };
        let optional = "required: false, min_count: 0, max_count: 1";
        let required = "required: true, min_count: 1, max_count: 1";
        let ok = row(optional, &format!("{optional}, not_with: [first_frame]"));
        assert!(ok.is_ok(), "{:?}", ok.err());
        for (first, reference, named) in [
            (optional, format!("{optional}, not_with: [last_frame]"), "last_frame"),
            (optional, format!("{optional}, not_with: [reference]"), "reference"),
            (required, format!("{optional}, not_with: [first_frame]"), "first_frame"),
            (optional, format!("{required}, not_with: [first_frame]"), "first_frame"),
        ] {
            let res = row(first, &reference);
            assert!(res.is_err(), "first_frame {{ {first} }}, reference {{ {reference} }} loads");
            let err = res.err().unwrap().to_string();
            assert!(err.contains("not_with") && err.contains(&format!("'{named}'")) && err.contains("x/m"), "{reference}: {err}");
        }
    }

    #[test]
    fn a_leonardo_video_row_cannot_take_an_image_id_in_extra() {
        // FU-LEO2: Leonardo video starts from the request's own image, which
        // litegen uploads; an image id passed in `extra` would animate any
        // image on the gateway's Leonardo account. A custom models folder or a
        // runtime model may still allowlist it (an older copy of models/ did).
        let row = |id: &str, provider: &str, key: &str| {
            yaml(&format!(
                r#"
models:
  - id: {id}
    provider: {provider}
    media_type: video
    display_name: V
    pricing: {{ base_cost_usd: 0.5 }}
    capabilities: {{ text_to_video: true }}
    prompt: {{ required: true }}
    extra_allowlist: [promptEnhance, {key}]
"#
            ))
        };
        assert!(row("leonardo/v", "leonardo", "motionStrength").is_ok(), "a vendor knob loads");
        assert!(row("x/v", "x", "imageId").is_ok(), "another vendor's imageId is that vendor's field");
        for key in ["imageId", "imageType", "image_id", "ImageType"] {
            let err = row("leonardo/v", "leonardo", key).expect_err(key).to_string();
            assert!(err.contains("'leonardo/v'") && err.contains(&format!("'{key}'")), "{key}: {err}");
        }
    }

    #[test]
    fn litegen_params_cannot_be_set_from_yaml() {
        // E11a: the server computes them from what litegen applies itself; a
        // row that could set them would serve bounds the validator does not
        // keep. The loader's own refusal, not serde's unknown field.
        let err = model3d_yaml("      texture: { kind: bool }\n    litegen_params:\n      ground: { kind: bool }\n").unwrap_err().to_string();
        assert!(err.contains("litegen_params") && err.contains("which the server computes"), "{err}");
    }

    #[test]
    fn a_row_has_no_markup_of_its_own() {
        // It would say so, and be charged without.
        let row = "models:\n  - id: x/m\n    provider: x\n    media_type: image\n    display_name: M\n    pricing: { base_cost_usd: 0.01, markup_percent: 20 }\n    capabilities: { text_to_image: true }\n    prompt: { required: true }\n";
        let err = yaml(row).unwrap_err().to_string();
        assert!(err.contains("'x/m'") && err.contains("cost_markup_percent"), "{err}");
    }

    #[test]
    fn for_provider_groups_correctly() {
        let r = CapabilityRegistry::from_yaml_strs(&[
            ("a.yaml", "models:\n  - id: x/a\n    provider: x\n    media_type: image\n    display_name: A\n    pricing: { base_cost_usd: 0.01 }\n    capabilities: { text_to_image: true }\n    prompt: { required: true }\n  - id: x/b\n    provider: x\n    media_type: image\n    display_name: B\n    pricing: { base_cost_usd: 0.01 }\n    capabilities: { text_to_image: true }\n    prompt: { required: true }\n"),
            ("c.yaml", "models:\n  - id: y/c\n    provider: y\n    media_type: image\n    display_name: C\n    pricing: { base_cost_usd: 0.01 }\n    capabilities: { text_to_image: true }\n    prompt: { required: true }\n"),
        ]).unwrap();
        assert_eq!(r.for_provider("x").count(), 2);
        assert_eq!(r.for_provider("y").count(), 1);
        assert_eq!(r.for_provider("z").count(), 0);
    }

    // ─── task (3D doc §2 rule 1) ────────────────────────────────────────────

    fn model3d(task_line: &str, caps: &str, params: &str) -> String {
        format!(
            r#"
models:
  - id: x/op
    provider: x
    media_type: model3d
    display_name: Op
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {caps}
    prompt: {{ required: false }}
{task_line}
{params}
"#
        )
    }

    #[test]
    fn task_defaults_to_generate() {
        let r = yaml(&model3d("", "{ image_to_3d: true }", "")).unwrap();
        assert_eq!(r.get("x/op").unwrap().task, ModelTask::Generate);
    }

    #[test]
    fn loads_a_3d_operation_task() {
        let r = yaml(&model3d("    task: rig", "{}", RIG_SOURCE)).unwrap();
        assert_eq!(r.get("x/op").unwrap().task, ModelTask::Rig);
    }

    #[test]
    fn rejects_a_task_from_another_modality() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    task: extend
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("task 'extend'") && err.contains("image"), "{err}");
    }

    #[test]
    fn rejects_to_3d_flags_on_a_non_generate_task() {
        // The flags say how a GENERATION is driven; an operation takes a mesh.
        let err = yaml(&model3d("    task: rig", "{ image_to_3d: true }", RIG_SOURCE)).unwrap_err().to_string();
        assert!(err.contains("image_to_3d") && err.contains("generate"), "{err}");
    }

    #[test]
    fn rejects_an_unknown_task() {
        let err = yaml(&model3d("    task: teleport", "{}", RIG_SOURCE)).unwrap_err().to_string();
        assert!(err.contains("teleport"), "{err}");
    }

    // ─── source_model (3D doc §3A) ──────────────────────────────────────────

    const RIG_SOURCE: &str = "    params:\n      source_model: { kind: source_model, formats: [glb, fbx], max_bytes: 104857600, max_faces: 300000, requires_skin: false, requires_texture: true }";

    #[test]
    fn a_3d_operation_declares_what_source_it_takes() {
        let r = yaml(&model3d("    task: rig", "{}", RIG_SOURCE)).unwrap();
        match r.get("x/op").unwrap().params.get("source_model") {
            Some(ParamSpec::SourceModel(s)) => {
                assert_eq!(s.formats, vec!["glb".to_string(), "fbx".to_string()]);
                assert_eq!(s.max_bytes, Some(104_857_600));
                assert_eq!(s.max_faces, Some(300_000));
                assert!(!s.requires_skin && s.requires_texture);
            }
            other => panic!("source_model is {other:?}"),
        }
    }

    #[test]
    fn a_3d_operation_without_a_source_model_is_refused() {
        let err = yaml(&model3d("    task: animate", "{}", "")).unwrap_err().to_string();
        assert!(err.contains("source_model") && err.contains("animate"), "{err}");
    }

    #[test]
    fn source_model_formats_come_from_the_mesh_vocabulary() {
        let bad = "    params:\n      source_model: { kind: source_model, formats: [blend] }";
        let err = yaml(&model3d("    task: rig", "{}", bad)).unwrap_err().to_string();
        assert!(err.contains("blend"), "{err}");
        let empty = "    params:\n      source_model: { kind: source_model, formats: [] }";
        let err = yaml(&model3d("    task: rig", "{}", empty)).unwrap_err().to_string();
        assert!(err.contains("formats"), "{err}");
    }

    // ─── native_orientation (3D doc §2 rule 3) ──────────────────────────────

    fn oriented(line: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&model3d(line, "{ image_to_3d: true }", ""))
    }

    #[test]
    fn a_3d_model_declares_its_proven_orientation() {
        let r = oriented("    native_orientation: { up: \"+y\", front: \"+x\", evidence: \"a live run's sample\" }").unwrap();
        let o = r.get("x/op").unwrap().native_orientation.clone().unwrap();
        assert_eq!((o.up.as_str(), o.front.as_str(), o.evidence.as_str()), ("+y", "+x", "a live run's sample"));
        assert!(oriented("").unwrap().get("x/op").unwrap().native_orientation.is_none(), "unproven is the default");
    }

    #[test]
    fn native_orientation_axes_are_signed_axes_at_right_angles() {
        for (line, needle) in [
            ("    native_orientation: { up: \"y\", front: \"+z\", evidence: \"e\" }", "'y'"),
            ("    native_orientation: { up: \"+y\", front: \"forward\", evidence: \"e\" }", "'forward'"),
            ("    native_orientation: { up: \"+y\", front: \"-y\", evidence: \"e\" }", "right angles"),
        ] {
            let err = oriented(line).unwrap_err().to_string();
            assert!(err.contains(needle), "{line}: {err}");
        }
    }

    #[test]
    fn native_orientation_names_its_evidence() {
        let err = oriented("    native_orientation: { up: \"+y\", front: \"+z\", evidence: \"  \" }").unwrap_err().to_string();
        assert!(err.contains("evidence"), "{err}");
    }

    #[test]
    fn native_orientation_is_a_3d_field() {
        let err = yaml(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    native_orientation: { up: "+y", front: "+z", evidence: "e" }
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("native_orientation") && err.contains("model3d"), "{err}");
    }

    // ─── animations (3D doc §3C) ────────────────────────────────────────────

    const ANIMATIONS: &str = "      source_model: { kind: source_model, formats: [glb], requires_skin: true }\n      animations:\n        kind: animation_list\n        max_items: 5\n        presets:\n          - { id: \"preset:walk\", canonical: walk, loopable: true }\n          - { id: \"preset:slash\", canonical: attack_melee }\n          - { id: \"preset:dive\" }\n        text_to_motion: { min_duration_s: 4, max_duration_s: 10 }\n        in_place: native\n";

    fn animate(params: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&model3d("    task: animate", "{}", &format!("    params:\n{params}")))
    }

    #[test]
    fn an_animate_model_declares_its_presets_and_motion_limits() {
        let r = animate(ANIMATIONS).unwrap();
        match r.get("x/op").unwrap().params.get("animations") {
            Some(ParamSpec::AnimationList(a)) => {
                assert_eq!(a.max_items, 5);
                assert_eq!(a.presets.len(), 3);
                assert_eq!(a.presets[0].canonical.as_deref(), Some("walk"));
                assert!(a.presets[0].loopable);
                assert_eq!(a.presets[2].canonical, None, "a vendor id with no canonical twin");
                let t = a.text_to_motion.as_ref().unwrap();
                assert_eq!((t.min_duration_s, t.max_duration_s), (4.0, 10.0));
                assert_eq!(a.in_place, InPlaceMode::Native);
            }
            other => panic!("animations is {other:?}"),
        }
    }

    #[test]
    fn a_preset_tagged_outside_the_canonical_vocabulary_is_refused() {
        let bad = ANIMATIONS.replace("canonical: attack_melee", "canonical: moonwalk");
        let err = animate(&bad).unwrap_err().to_string();
        assert!(err.contains("moonwalk"), "{err}");
    }

    #[test]
    fn preset_ids_are_unique_and_limits_are_sane() {
        let dup = ANIMATIONS.replace("preset:dive", "preset:walk");
        assert!(animate(&dup).unwrap_err().to_string().contains("preset:walk"));
        let none = ANIMATIONS.replace("max_items: 5", "max_items: 0");
        assert!(animate(&none).unwrap_err().to_string().contains("max_items"));
        let backwards = ANIMATIONS.replace("min_duration_s: 4, max_duration_s: 10", "min_duration_s: 10, max_duration_s: 4");
        assert!(animate(&backwards).unwrap_err().to_string().contains("text_to_motion"));
    }

    #[test]
    fn an_operation_may_keep_its_sources_orientation() {
        let line = "    task: animate\n    native_orientation: { up: source, front: source, evidence: \"returns the source mesh\" }".to_string();
        let r = yaml(&model3d(&line, "{}", &format!("    params:\n{ANIMATIONS}"))).unwrap();
        let o = r.get("x/op").unwrap().native_orientation.clone().unwrap();
        assert_eq!((o.up.as_str(), o.front.as_str()), ("source", "source"));
        // Only an operation has a source to keep, and both axes go together.
        let err = oriented("    native_orientation: { up: source, front: source, evidence: \"e\" }").unwrap_err().to_string();
        assert!(err.contains("source"), "{err}");
        let half = "    task: animate\n    native_orientation: { up: \"+y\", front: source, evidence: \"e\" }".to_string();
        assert!(yaml(&model3d(&half, "{}", &format!("    params:\n{ANIMATIONS}"))).is_err());
    }

    // ─── partial image edits (3D doc §4) ────────────────────────────────────

    fn editor(roles: &str, extra: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/edit
    provider: x
    media_type: image
    display_name: Edit
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: false, image_to_image: true, inpainting: true }}
    prompt: {{ required: true }}
{extra}
    ref_inputs:
      max_total: 2
      default_role: init
      provider_format: {{ form: base64 }}
      roles:
        init: {{ required: true, min_count: 1, max_count: 1 }}
{roles}
"#
        ))
    }

    #[test]
    fn a_mask_role_names_its_vendors_convention() {
        let r = editor("        mask: { required: false, min_count: 0, max_count: 1, convention: black_edits }", "").unwrap();
        let m = r.get("x/edit").unwrap();
        let role = &m.ref_inputs.as_ref().unwrap().roles["mask"];
        assert_eq!(role.convention, Some(MaskConvention::BlackEdits));
        let err = editor("        mask: { required: false, min_count: 0, max_count: 1 }", "").unwrap_err().to_string();
        assert!(err.contains("convention"), "{err}");
    }

    #[test]
    fn native_grow_and_a_convention_belong_to_the_mask_role_only() {
        let err = editor("        mask: { required: false, min_count: 0, max_count: 1, convention: white_edits }\n        style: { required: false, min_count: 0, max_count: 1, native_grow: true }", "").unwrap_err().to_string();
        assert!(err.contains("native_grow") || err.contains("style"), "{err}");
    }

    #[test]
    fn a_region_model_declares_how_it_takes_the_region() {
        let params = "    params:\n      region: { kind: region, input: box, min_window_px: 256, max_aspect: 6.0 }\n    preserves_unmasked: exact";
        let r = editor("        mask: { required: false, min_count: 0, max_count: 1, convention: black_edits }", params).unwrap();
        let m = r.get("x/edit").unwrap();
        match m.params.get("region") {
            Some(ParamSpec::Region(s)) => assert_eq!((s.input, s.min_window_px, s.max_aspect), (RegionInput::Box, Some(256), Some(6.0))),
            other => panic!("{other:?}"),
        }
        assert_eq!(m.preserves_unmasked, Some(PreservesUnmasked::Exact));
    }

    #[test]
    fn preserves_unmasked_is_for_models_that_edit_part_of_an_image() {
        let err = yaml(
            r#"
models:
  - id: x/gen
    provider: x
    media_type: image
    display_name: Gen
    preserves_unmasked: exact
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_image: true }
    prompt: { required: true }
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("preserves_unmasked"), "{err}");
    }

    #[test]
    fn preserves_unmasked_is_an_image_models_promise() {
        // E11a: the loader, the validator and the listing share one predicate,
        // `ModelSchema::edits_part_of_an_image`, so a mask role on another
        // family does not make it an image edit.
        let err = yaml(
            r#"
models:
  - id: x/vid
    provider: x
    media_type: video
    display_name: Vid
    preserves_unmasked: exact
    pricing: { base_cost_usd: 0.01 }
    capabilities: { text_to_video: true, image_to_video: true }
    prompt: { required: true }
    ref_inputs:
      max_total: 2
      default_role: first_frame
      provider_format: { form: url }
      roles:
        first_frame: { required: false, min_count: 0, max_count: 1 }
        mask: { required: false, min_count: 0, max_count: 1, convention: white_edits }
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("preserves_unmasked") && err.contains("edits no part of an image"), "{err}");
    }

    // ─── Views (3D doc §3E) ──────────────────────────────────────────────────

    fn multiview_3d(roles: &str, view_order: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/mv
    provider: x
    media_type: model3d
    display_name: MV
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ multiview_to_3d: true }}
    prompt: {{ required: false, max_length: 0 }}
    ref_inputs:
      max_total: 4
      provider_format: {{ form: url }}
{view_order}
      roles:
{roles}
"#
        ))
    }

    const FRONT_LEFT: &str =
        "        view-front: { required: true, min_count: 1, max_count: 1 }\n        view-left: { required: false, min_count: 0, max_count: 1 }";

    #[test]
    fn view_roles_come_from_the_one_view_vocabulary() {
        assert!(multiview_3d(FRONT_LEFT, "").is_ok());
        let err = multiview_3d(
            "        view-front: { required: true, min_count: 1, max_count: 1 }\n        view-sideways: { required: false, min_count: 0, max_count: 1 }",
            "",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("view-sideways"), "{err}");
    }

    #[test]
    fn a_view_order_names_only_views_the_model_takes_once_each() {
        let r = multiview_3d(FRONT_LEFT, "      view_order: [front, left]").unwrap();
        assert_eq!(r.get("x/mv").unwrap().ref_inputs.as_ref().unwrap().view_order, ["front", "left"]);
        for order in ["      view_order: [front, back]", "      view_order: [front, left, front]", "      view_order: [front, sideways]"] {
            let err = multiview_3d(FRONT_LEFT, order).unwrap_err().to_string();
            assert!(err.contains("view_order"), "{order}: {err}");
        }
    }

    fn multiview_image(params: &str, roles: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/views
    provider: x
    media_type: image
    task: multiview
    display_name: Views
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_image: true }}
    prompt: {{ required: false, max_length: 0 }}
    params:
{params}
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format: {{ form: base64 }}
      roles:
{roles}
"#
        ))
    }

    const INIT: &str = "        init: { required: true, min_count: 1, max_count: 1 }";

    #[test]
    fn a_multiview_image_model_names_the_views_it_makes_and_takes_an_init_image() {
        let views = "      views: { kind: string_array, enum_values: [front, back], default: [front, back] }";
        assert!(multiview_image(views, INIT).is_ok());
        let err = multiview_image("      views: { kind: string_array, enum_values: [front, upside-down] }", INIT).unwrap_err().to_string();
        assert!(err.contains("upside-down"), "{err}");
        let err = multiview_image("      views: { kind: string, enum_values: [front] }", INIT).unwrap_err().to_string();
        assert!(err.contains("string_array"), "{err}");
        let err = multiview_image("      seed: { kind: seed, min: 0, max: 10 }", INIT).unwrap_err().to_string();
        assert!(err.contains("multiview"), "no views: {err}");
        let err = multiview_image(views, "        style: { required: true, min_count: 1, max_count: 1 }").unwrap_err().to_string();
        assert!(err.contains("multiview"), "no init role: {err}");
    }

    // ─── Keyframes (3D doc §5) ───────────────────────────────────────────────

    fn keyframe_video(media_type: &str, roles: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/kf
    provider: x
    media_type: {media_type}
    display_name: KF
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_video: true }}
    prompt: {{ required: true }}
    ref_inputs:
      max_total: 8
      provider_format: {{ form: url }}
      roles:
{roles}
"#
        ))
    }

    #[test]
    fn a_keyframe_role_says_how_its_times_are_placed() {
        let r = keyframe_video("video", "        keyframe: { required: false, min_count: 2, max_count: 8, timing: any, time_step_s: 1.0 }").unwrap();
        let k = &r.get("x/kf").unwrap().ref_inputs.as_ref().unwrap().roles["keyframe"];
        assert_eq!((k.timing, k.time_step_s), (Some(KeyframeTiming::Any), Some(1.0)));
        for (media, roles, needle) in [
            ("video", "        keyframe: { required: false, min_count: 0, max_count: 8 }", "timing"),
            ("video", "        first_frame: { required: false, min_count: 0, max_count: 1, timing: any }", "timing"),
            ("video", "        keyframe: { required: false, min_count: 0, max_count: 8, timing: even, time_step_s: 0 }", "time_step_s"),
            ("image", "        keyframe: { required: false, min_count: 0, max_count: 8, timing: any }", "keyframe"),
        ] {
            let err = keyframe_video(media, roles).unwrap_err().to_string();
            assert!(err.contains(needle), "{roles}: {err}");
        }
    }

    // ─── Pricing rules (3D doc §3G, L14) ──────────────────────────────────────

    fn priced(media: &str, params: &str, rules: &str) -> Result<CapabilityRegistry, LoadError> {
        let caps = match media {
            "video" => "text_to_video: true",
            "model3d" => "text_to_3d: true",
            _ => "text_to_image: true",
        };
        yaml(&format!(
            r#"
models:
  - id: x/p
    provider: x
    media_type: {media}
    display_name: P
    pricing:
      base_cost_usd: 0.5
      variable_pricing:
{rules}
    capabilities: {{ {caps} }}
    prompt: {{ required: true }}
    params:
{params}
    extra_allowlist: [addons]
    extra_params:
      addons: {{ kind: string }}
"#
        ))
    }

    #[test]
    fn a_pricing_rule_names_one_effect_over_facts_the_request_has() {
        let video = "      duration_seconds: { kind: float, min: 1, max: 10, default: 5 }\n      resolution: { kind: string, enum_values: [720p, 1080p] }";
        assert!(priced("video", video, "        - { per_second_usd: 0.1 }\n        - { when: { resolution: 1080p, extra.addons: x }, multiply: 2 }").is_ok());
        assert!(priced("image", "      {}", "        - { when: { megapixels: { gt: 1, lte: 2 } }, usd: 1 }").is_ok(), "a range");
        for (media, rules, needle) in [
            ("video", "        - { per_second_usd: 0.1, multiply: 2 }", "one effect"),
            ("video", "        - { when: { resolution: 1080p } }", "one effect"),
            ("video", "        - { per_item_usd: 0.1 }", "per_item"),
            ("video", "        - { add_per_item_usd: 0.1 }", "per_item"),
            ("video", "        - { add_per_item_usd: 0.1, per_item_usd: 0.1, per_item: references }", "one effect"),
            ("video", "        - { add_per_item_usd: -0.1, per_item: references }", "negative"),
            ("video", "        - { add_per_item_usd: 0.1, per_item: source_seconds }", "source_video"),
            ("video", "        - { when: { source_megapixels: { gt: 1 } }, usd: 1 }", "source_video"),
            ("video", "        - { when: { quality: hd }, multiply: 2 }", "quality"),
            ("video", "        - { when: { extra.tier: x }, multiply: 2 }", "extra.tier"),
            ("image", "        - { per_second_usd: 0.1 }", "per_second_usd"),
            ("video", "        - { per_megapixel_usd: 0.1 }", "per_megapixel_usd"),
            ("video", "        - { usd: -1 }", "negative"),
            ("image", "        - { when: { megapixels: { between: 1 } }, usd: 1 }", "range"),
            ("image", "        - { when: { megapixels: { gt: big } }, usd: 1 }", "range"),
            ("image", "        - { when: { megapixels: {} }, usd: 1 }", "range"),
        ] {
            let params = if media == "video" { video } else { "      {}" };
            let err = priced(media, params, rules).unwrap_err().to_string();
            assert!(err.contains(needle), "{rules}: {err}");
        }
    }

    // ─── Lifecycle (L14) ──────────────────────────────────────────────────────

    fn dated(fields: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/d
    provider: x
    media_type: image
    display_name: D
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true }}
    prompt: {{ required: true }}
{fields}
"#
        ))
    }

    #[test]
    fn lifecycle_dates_are_calendar_days_and_a_model_is_not_its_own_replacement() {
        assert!(dated("    deprecated_at: 2026-10-06\n    retires_at: 2027-03-15\n    replaced_by: x/e").is_ok());
        for (fields, needle) in [
            ("    retires_at: 15 March 2027", "retires_at"),
            ("    deprecated_at: 2026-13-01", "deprecated_at"),
            ("    replaced_by: x/d", "replaced_by"),
            ("    deprecated_at: 2027-01-01\n    retires_at: 2026-01-01", "retires_at"),
        ] {
            let err = dated(fields).unwrap_err().to_string();
            assert!(err.contains(needle), "{fields}: {err}");
        }
    }

    // ─── Segmentation (PixelGenie L7) ─────────────────────────────────────────

    fn segment_image(task: &str, caps: &str, params: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/seg
    provider: x
    media_type: image
{task}
    display_name: Seg
    pricing: {{ base_cost_usd: 0.005 }}
    capabilities: {caps}
    prompt: {{ required: false, max_length: 0 }}
    params:
{params}
"#
        ))
    }

    const PROMPTS: &str = "      prompts: { kind: segmentation_prompts, types: [point, box, text], max_items: 16, max_masks: 32 }";

    #[test]
    fn a_segmentation_model_says_which_prompts_it_takes_and_makes_nothing_else() {
        let r = segment_image("    task: segment", "{}", PROMPTS).unwrap();
        let m = r.get("x/seg").unwrap();
        assert_eq!(m.task, ModelTask::Segment);
        match m.params.get("prompts") {
            Some(ParamSpec::SegmentationPrompts(p)) => assert_eq!(
                (p.types.clone(), p.max_items, p.max_masks),
                (vec![SegmentationPromptType::Point, SegmentationPromptType::Box, SegmentationPromptType::Text], 16, 32)
            ),
            other => panic!("{other:?}"),
        }
        for (task, caps, params, needle) in [
            ("    task: segment", "{}", "      seed: { kind: seed, min: 0, max: 10 }", "prompts"),
            ("", "{ text_to_image: true }", PROMPTS, "segment"),
            ("    task: segment", "{ text_to_image: true }", PROMPTS, "text_to_image"),
            ("    task: segment", "{}", "      prompts: { kind: segmentation_prompts, types: [], max_items: 16, max_masks: 32 }", "types"),
            ("    task: segment", "{}", "      prompts: { kind: segmentation_prompts, types: [point], max_items: 0, max_masks: 32 }", "max_items"),
            ("    task: segment", "{}", "      prompts: { kind: segmentation_prompts, types: [point], max_items: 4, max_masks: 0 }", "max_masks"),
            ("    task: segment", "{}", "      prompts: { kind: segmentation_prompts, types: [point, lasso], max_items: 4, max_masks: 1 }", "lasso"),
        ] {
            let err = segment_image(task, caps, params).unwrap_err().to_string();
            assert!(err.contains(needle), "{task} {caps} {params}: {err}");
        }
    }

    // ─── Background removal (PixelGenie L8) ───────────────────────────────────

    fn matting(caps: &str, prompt: &str, params: &str, init: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/rmbg
    provider: x
    media_type: image
    display_name: RMBG
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {caps}
    prompt: {prompt}
    params:
{params}
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format: {{ form: base64 }}
      roles:
        init: {init}
"#
        ))
    }

    #[test]
    fn a_background_removal_model_takes_one_init_image_and_nothing_else() {
        const CAPS: &str = "{ background_removal: true }";
        const NO_PROMPT: &str = "{ required: false, max_length: 0 }";
        const INIT: &str = "{ required: true, min_count: 1, max_count: 1 }";
        const PNG: &str = "      output_format: { kind: string, enum_values: [png, webp], default: png }";
        let r = matting(CAPS, NO_PROMPT, PNG, INIT).unwrap();
        assert!(r.get("x/rmbg").unwrap().capabilities.background_removal);
        for (caps, prompt, params, init, needle) in [
            ("{ background_removal: true, image_to_image: true }", NO_PROMPT, PNG, INIT, "image_to_image"),
            (CAPS, "{ required: false, max_length: 100 }", PNG, INIT, "prompt"),
            (CAPS, NO_PROMPT, PNG, "{ required: false, min_count: 0, max_count: 1 }", "init"),
            (CAPS, NO_PROMPT, "      output_format: { kind: string, enum_values: [png, jpeg] }", INIT, "jpeg"),
        ] {
            let err = matting(caps, prompt, params, init).unwrap_err().to_string();
            assert!(err.contains(needle) && err.contains("background_removal"), "{caps} {prompt} {params} {init}: {err}");
        }
    }

    // ─── Texture operations (3D doc §3F) ──────────────────────────────────────

    #[test]
    fn a_texture_resolution_lists_the_sizes_the_model_paints_at() {
        let row = |spec: &str| yaml(&model3d("    task: texture", "{}", &format!("{RIG_SOURCE}\n      texture_resolution: {spec}")));
        assert!(row("{ kind: int, values: [1024, 2048] }").is_ok());
        let err = row("{ kind: int, min: 256, max: 4096 }").unwrap_err().to_string();
        assert!(err.contains("texture_resolution") && err.contains("values"), "{err}");
    }

    // ─── Expand (3D doc §4, P2) ───────────────────────────────────────────────

    #[test]
    fn an_expand_model_takes_the_init_image_it_grows() {
        let row = |roles: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/expand
    provider: x
    media_type: image
    display_name: Expand
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_image: true }}
    prompt: {{ required: false }}
    params:
      expand: {{ kind: expand, max_px: 100 }}
    ref_inputs:
      max_total: 1
      provider_format: {{ form: base64 }}
      roles:
{roles}
"#
            ))
        };
        assert!(row("        init: { required: true, min_count: 1, max_count: 1 }").is_ok());
        let err = row("        style: { required: false, min_count: 0, max_count: 1 }").unwrap_err().to_string();
        assert!(err.contains("expand") && err.contains("init"), "{err}");
    }

    #[test]
    fn only_an_expand_says_it_is_required() {
        // round 3: an outpaint row grows a canvas and nothing else, so its
        // `expand` is required (the validator refuses a request without one);
        // no other param kind takes `required`.
        let row = |params: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/expand
    provider: x
    media_type: image
    display_name: Expand
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_image: true }}
    prompt: {{ required: false }}
    params:
{params}
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format: {{ form: base64 }}
      roles:
        init: {{ required: true, min_count: 1, max_count: 1 }}
"#
            ))
        };
        let served = |r: &CapabilityRegistry| serde_json::to_value(&r.get("x/expand").unwrap().params["expand"]).unwrap();
        let r = row("      expand: { kind: expand, max_px: 100, required: true }").expect("a required expand loads");
        assert_eq!(served(&r)["required"], serde_json::json!(true), "{}", served(&r));
        let r = row("      expand: { kind: expand, max_px: 100 }").expect("an optional expand loads");
        assert!(served(&r).get("required").is_none(), "false is left out: {}", served(&r));
        for other in ["      seed: { kind: seed, min: 0, max: 10, required: true }", "      steps: { kind: int, min: 1, max: 50, required: true }"] {
            let err = row(other).expect_err(other).to_string();
            assert!(err.contains("required"), "{other}: {err}");
        }
    }

    // ─── Layout (3D doc §4, P2) ───────────────────────────────────────────────

    #[test]
    fn a_layout_model_composes_text_to_image_boxes_of_kinds_it_names() {
        let row = |caps: &str, spec: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/layout
    provider: x
    media_type: image
    display_name: Layout
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {caps}
    prompt: {{ required: true }}
    params:
      layout: {spec}
"#
            ))
        };
        assert!(row("{ text_to_image: true }", "{ kind: layout, kinds: [object], max_items: 4 }").is_ok());
        for (caps, spec) in [
            ("{ image_to_image: true }", "{ kind: layout, kinds: [object], max_items: 4 }"),
            ("{ text_to_image: true }", "{ kind: layout, kinds: [], max_items: 4 }"),
            ("{ text_to_image: true }", "{ kind: layout, kinds: [text], max_items: 0 }"),
        ] {
            let err = row(caps, spec).unwrap_err().to_string();
            assert!(err.contains("layout"), "{caps} {spec}: {err}");
        }
    }

    // ─── Background swap (3D doc §4, P2) ──────────────────────────────────────

    #[test]
    fn a_background_swap_model_takes_an_init_image_and_a_prompt() {
        let row = |prompt: &str, init: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/swap
    provider: x
    media_type: image
    task: background_swap
    display_name: Swap
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_image: true }}
    prompt: {prompt}
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format: {{ form: base64 }}
      roles:
        init: {init}
"#
            ))
        };
        const INIT: &str = "{ required: true, min_count: 1, max_count: 1 }";
        assert!(row("{ required: true }", INIT).is_ok());
        for (prompt, init) in [("{ required: false, max_length: 0 }", INIT), ("{ required: true }", "{ required: false, min_count: 0, max_count: 1 }")] {
            let err = row(prompt, init).unwrap_err().to_string();
            assert!(err.contains("background_swap"), "{prompt} {init}: {err}");
        }
    }

    // ─── Video operations (3D doc §5, P2) ─────────────────────────────────────

    #[test]
    fn every_video_operation_names_its_source_and_only_those_do() {
        let row = |task: &str, params: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/vop
    provider: x
    media_type: video
{task}
    display_name: Vop
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_video: true }}
    prompt: {{ required: true }}
    params:
{params}
"#
            ))
        };
        const SRC: &str = "      source_video: { kind: source_video, formats: [mp4] }";
        const EXTEND_SRC: &str = "      source_video: { kind: source_video, formats: [mp4], extend_output: added }";
        const WINDOW: &str = "      time_range: { kind: time_range, min_window_s: 2 }";
        assert!(row("    task: extend", EXTEND_SRC).is_ok());
        assert!(row("    task: retake", &format!("{SRC}\n{WINDOW}")).is_ok());
        assert!(row("    task: video_edit", SRC).is_ok());
        for (task, params, needle) in [
            ("    task: extend", "      seed: { kind: seed, min: 0, max: 9 }", "source_video"),
            ("    task: extend", SRC, "extend_output"),
            ("    task: retake", SRC, "time_range"),
            (
                "    task: retake",
                format!("{SRC}\n      time_range: {{ kind: time_range, min_window_s: 9, max_window_s: 8 }}").as_str(),
                "min_window_s 9 is over max_window_s 8",
            ),
            ("", SRC, "source_video"),
            ("    task: video_edit", "      source_video: { kind: source_video, formats: [] }", "formats"),
            ("    task: video_edit", "      source_video: { kind: source_video, formats: [mp4], min_duration_s: 9, max_duration_s: 8 }", "min_duration_s"),
            ("    task: video_edit", "      source_video: { kind: source_video, formats: [mp4], max_bytes: 0 }", "max_bytes"),
        ] {
            let err = row(task, params).unwrap_err().to_string();
            assert!(err.contains(needle), "{task} {params}: {err}");
        }
    }

    /// D2: a key the catalog schema does not name is refused, naming it, at
    /// every level: a typo, or the rest of a description a flow mapping cut
    /// at ", " (fal.yaml:244 and ideogram.yaml:379 as they were).
    #[test]
    fn a_catalog_key_the_schema_does_not_know_is_refused() {
        const BASE: &str = r#"
models:
  - id: x/e
    provider: x
    media_type: image
    display_name: E
    pricing: { base_cost_usd: 0.1 }
    capabilities: { text_to_image: true, image_to_image: true }
    prompt: { required: true }
    params:
      seed: { kind: seed, min: 0, max: 9 }
    ref_inputs:
      max_total: 2
      default_role: init
      provider_format: { form: url }
      roles:
        init: { required: false, min_count: 0, max_count: 1 }
    extra_allowlist: [x]
"#;
        assert!(yaml(BASE).is_ok(), "the base row loads");
        let seed = "seed: { kind: seed, min: 0, max: 9 }";
        for (from, to, key) in [
            (
                seed,
                "region: { kind: region, input: mask, label: Region, description: The rectangle to edit, sent drawn as the mask. }",
                "sent drawn as the mask.",
            ),
            (seed, "mask_prompt: { kind: string, description: What to replace, named. }", "named."),
            ("extra_allowlist: [x]", "extra_alowlist: [x]", "extra_alowlist"),
            ("max_count: 1 }", "max_count: 1, convnetion: white_edits }", "convnetion"),
            ("prompt: { required: true }", "prompt: { required: true, max_lenght: 10 }", "max_lenght"),
            ("image_to_image: true }", "image_to_image: true, text_to_imgae: true }", "text_to_imgae"),
            (seed, "aspect_ratio: { kind: aspect_ratio, allowed: [\"16:9\"], frames_set_shap: always }", "frames_set_shap"),
            (seed, "size: { kind: size, mode: freeform, min_width: 64, max_width: 1024, min_height: 64, max_height: 1024, multiple: 8 }", "multiple"),
            ("pricing: { base_cost_usd: 0.1 }", "pricing: { base_cost_usd: 0.1, variable_pricng: [] }", "variable_pricng"),
            ("default_role: init", "default_role: init\n      defualt_role: init", "defualt_role"),
            ("provider_format: { form: url }", "provider_format: { form: multipart, field_map: { init: image }, fieldmap: {} }", "fieldmap"),
        ] {
            assert_eq!(BASE.matches(from).count(), 1, "{from}");
            let err = yaml(&BASE.replace(from, to)).expect_err(key).to_string();
            assert!(err.contains(key), "{key}: {err}");
        }
    }

    // ─── Typed extras (E4b) ───────────────────────────────────────────────────

    fn typed(extra: &str) -> Result<CapabilityRegistry, LoadError> {
        yaml(&format!(
            r#"
models:
  - id: x/m
    provider: x
    media_type: image
    display_name: M
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true }}
    prompt: {{ required: true }}
    params:
      steps: {{ kind: int, min: 1, max: 50 }}
{extra}
"#
        ))
    }

    /// N5: a `url` or `base64` provider format takes no other key (a
    /// `field_map` there was ignored), as a multipart one takes no unknown key.
    #[test]
    fn a_provider_format_takes_only_its_own_keys() {
        let row = |format: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/r
    provider: x
    media_type: image
    display_name: R
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true, image_to_image: true }}
    prompt: {{ required: true }}
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format: {format}
      roles:
        init: {{ required: false, min_count: 0, max_count: 1 }}
"#
            ))
        };
        for ok in ["{ form: url }", "{ form: base64 }", "{ form: multipart, field_map: { init: image } }"] {
            assert!(row(ok).is_ok(), "{ok}: {:?}", row(ok).err());
        }
        for (bad, key) in [("{ form: url, field_map: { init: image } }", "field_map"), ("{ form: base64, quality: 90 }", "quality")] {
            let err = row(bad).expect_err(bad).to_string();
            assert!(err.contains(key), "{bad}: {err}");
        }
    }

    /// N4: a `pattern` is a regular expression, checked when the catalog
    /// loads, on a param and on a typed extra alike.
    #[test]
    fn a_pattern_that_is_no_regular_expression_is_refused() {
        assert!(typed("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: string, pattern: \"^[a-z]+$\" }").is_ok());
        let err = typed("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: string, pattern: \"([a-z\" }").expect_err("extra").to_string();
        assert!(err.contains("pattern") && err.contains("([a-z"), "{err}");
        let param = |pattern: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/s
    provider: x
    media_type: image
    display_name: S
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true }}
    prompt: {{ required: true }}
    params:
      style: {{ kind: string, pattern: "{pattern}" }}
"#
            ))
        };
        assert!(param("^[a-z]+$").is_ok());
        let err = param("([a-z").expect_err("param").to_string();
        assert!(err.contains("pattern") && err.contains("([a-z"), "{err}");
    }

    /// E4b: an allowlisted key may carry the vendor's type, which is served
    /// with the model.
    #[test]
    fn a_typed_extra_loads_and_is_served() {
        let r = typed(
            r#"    extra_allowlist: [safety_tolerance, enhance_prompt]
    extra_params:
      safety_tolerance: { kind: string, enum_values: ["1", "2"], default: "2", description: "How permissive the vendor's filter is." }"#,
        )
        .unwrap();
        let served = serde_json::to_value(r.get("x/m").unwrap()).unwrap();
        assert_eq!(served["extra_params"]["safety_tolerance"]["kind"], "string", "{served}");
        assert_eq!(served["extra_params"]["safety_tolerance"]["enum_values"], serde_json::json!(["1", "2"]), "{served}");
        assert!(served["extra_params"].get("enhance_prompt").is_none(), "an untyped key stays untyped: {served}");
    }

    /// E4b: a type is for an allowlisted key, is a plain JSON kind, is not
    /// one of the row's own params, and its listed values and default lie
    /// inside its own bounds.
    #[test]
    fn a_typed_extra_is_allowlisted_plain_and_not_a_param() {
        assert!(typed("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: int, min: 0, max: 4, default: 2 }").is_ok());
        for (extra, needle) in [
            ("    extra_allowlist: [x]\n    extra_params:\n      tier: { kind: string }", "not on the allowlist"),
            ("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: region, input: mask }", "kind `region`"),
            ("    extra_allowlist: [steps]\n    extra_params:\n      steps: { kind: int }", "is one of the row's params"),
            ("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: int, min: 0, max: 4, values: [9] }", "outside its min/max"),
            ("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: string, enum_values: [a], default: b }", "default"),
            ("    extra_allowlist: [x]\n    extra_params:\n      x: { kind: int, min: 0, max: 4, default: 7 }", "default"),
        ] {
            let err = typed(extra).expect_err(needle).to_string();
            assert!(err.contains(needle), "{extra}: {err}");
        }
    }

    /// A rule that charges for a long prompt is for a model that takes one.
    #[test]
    fn a_price_counts_the_prompt_of_a_model_that_takes_one() {
        let row = |prompt: &str| {
            yaml(&format!(
                "models:\n  - id: x/m\n    provider: x\n    media_type: image\n    display_name: M\n    pricing: {{ base_cost_usd: 0.01, variable_pricing: [{{ add_per_item_usd: 0.000005, per_item: prompt_tokens_over_1000 }}] }}\n    capabilities: {{ image_to_image: true }}\n    prompt: {prompt}\n"
            ))
        };
        row("{ required: true }").expect("a model that takes a prompt");
        let err = row("{ required: false, max_length: 0 }").expect_err("a model that takes none").to_string();
        assert!(err.contains("prompt_tokens_over_1000") && err.contains("takes no prompt"), "{err}");
    }

    /// E4b, N3: a price that reads an extra compares JSON exactly, so the
    /// extra must be typed and the rule's value must be one a request could
    /// send: `"*"` (any value), a range for a number, or a value of the type.
    #[test]
    fn a_price_that_reads_an_extra_needs_its_type() {
        let rule = |extra: &str, when: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/p
    provider: x
    media_type: video
    display_name: P
    pricing:
      base_cost_usd: 0.5
      variable_pricing:
        - {{ when: {{ {when} }}, multiply: 2 }}
    capabilities: {{ text_to_video: true }}
    prompt: {{ required: true }}
    extra_allowlist: [draft, n, tier]
{extra}
"#
            ))
        };
        let typed = "    extra_params:\n      draft: { kind: bool }\n      n: { kind: int, min: 0, max: 9 }\n      tier: { kind: string, enum_values: [a, b] }";
        for when in ["extra.draft: true", "extra.draft: \"*\"", "extra.n: { gt: 1 }", "extra.n: 3", "extra.tier: b"] {
            assert!(rule(typed, when).is_ok(), "{when}: {:?}", rule(typed, when).err());
        }
        let err = rule("", "extra.draft: true").expect_err("untyped").to_string();
        assert!(err.contains("type it in extra_params"), "{err}");
        for when in ["extra.draft: \"yes\"", "extra.draft: { gt: 1 }", "extra.n: 1.5", "extra.n: 12", "extra.tier: c"] {
            let err = rule(typed, when).expect_err(when).to_string();
            assert!(err.contains("`when` value") && err.contains("extra takes"), "{when}: {err}");
        }
    }

    /// E4a: no row, file or runtime model, can let a caller set where the
    /// vendor sends a result or whether it publishes it.
    #[test]
    fn an_extra_allowlist_cannot_name_a_field_litegen_owns() {
        let row = |key: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/v
    provider: x
    media_type: video
    display_name: V
    pricing: {{ base_cost_usd: 0.5 }}
    capabilities: {{ text_to_video: true }}
    prompt: {{ required: true }}
    extra_allowlist: [watermark, {key}]
"#
            ))
        };
        assert!(row("enhance_prompt").is_ok(), "a vendor knob loads");
        for key in ["callback_url", "isPublic", "CallbackUrl", "webhook_url", "public", "status_callback"] {
            let err = row(key).expect_err(key).to_string();
            assert!(err.contains(&format!("'{key}'")) && err.contains("litegen"), "{key}: {err}");
        }
    }

    #[test]
    fn a_values_entry_outside_min_max_is_refused_on_any_number_param() {
        let err = yaml(
            r#"
models:
  - id: n/vid
    provider: n
    media_type: video
    display_name: Vid
    pricing: { base_cost_usd: 0.5 }
    capabilities: { text_to_video: true }
    prompt: { required: true, max_length: 100 }
    params:
      fps: { kind: int, min: 24, max: 50, values: [24, 60] }
"#,
        )
        .expect_err("a value outside min/max is refused");
        assert!(err.to_string().contains("fps value 60"), "{err}");
    }

    // ─── Mistakes that misprice or mis-serve a model ───────────────

    /// The params an image row prices by.
    const PRICED_PARAMS: &str = "      resolution: { kind: string, enum_values: [1K, 2K, 4K], default: 1K }
      quality: { kind: string, enum_values: [low, high] }
      aspect_ratio: { kind: aspect_ratio, allowed: [\"1:1\", \"16:9\"] }
      steps: { kind: int, min: 1, max: 50 }
      size: { kind: size, mode: freeform, min_width: 256, max_width: 4096, min_height: 256, max_height: 4096, multiple_of: 16, max_pixels: 4194304 }";

    /// A price compares a param exactly, as it compares an extra: a rule whose
    /// value no request can send never applies, and every request it was
    /// written for bills at the base price.
    #[test]
    fn a_price_rule_names_only_a_value_a_request_can_send() {
        let rule = |when: &str| priced("image", PRICED_PARAMS, &format!("        - {{ when: {{ {when} }}, usd: 1 }}"));
        for when in [
            "resolution: 4K",
            "resolution: \"*\"",
            "quality: high",
            "aspect_ratio: \"16:9\"",
            "steps: 20",
            "steps: { gt: 20 }",
            "size: \"*\"",
            "size: 1024x1024",
        ] {
            assert!(rule(when).is_ok(), "{when}: {:?}", rule(when).err());
        }
        for when in [
            "resolution: 4k",
            "resolution: { gt: 1 }",
            "quality: ultra",
            "aspect_ratio: \"16:10\"",
            "steps: 99",
            "steps: \"20\"",
            "size: 1024X1024",
            "size: 01024x1024",
            "size: 1000x1000",
            "size: 4096x4096",
            "size: { gt: 1 }",
        ] {
            let err = rule(when).expect_err(when).to_string();
            assert!(err.contains("`when` value"), "{when}: {err}");
        }
        let sized = |values: &str| {
            priced("image", &format!("      size: {{ kind: size, mode: enum, values: {values} }}"), "        - { when: { size: 1024x1024 }, usd: 1 }")
        };
        assert!(sized("[[1024, 1024], [1536, 1024]]").is_ok());
        assert!(sized("[[1536, 1024]]").expect_err("a size the row doesn't list").to_string().contains("`when` value"));
    }

    /// A param's default is sent, and priced, like a value a caller chose, so
    /// it is one a caller could choose. Only a typed extra's and an
    /// `output_format`'s were checked.
    #[test]
    fn a_params_default_is_a_value_it_takes() {
        let with = |param: &str| priced("image", &format!("      {param}"), "        - { when: { references: 1 }, add_usd: 1 }");
        for ok in [
            "resolution: { kind: string, enum_values: [1K, 2K], default: 2K }",
            "aspect_ratio: { kind: aspect_ratio, allowed: [\"1:1\"], default: \"1:1\" }",
            "steps: { kind: int, min: 1, max: 50, default: 50 }",
            "guidance_scale: { kind: float, min: 0.5, max: 3, default: 1 }",
        ] {
            assert!(with(ok).is_ok(), "{ok}: {:?}", with(ok).err());
        }
        for (param, name) in [
            ("resolution: { kind: string, enum_values: [1K, 2K], default: 2k }", "resolution"),
            ("aspect_ratio: { kind: aspect_ratio, allowed: [\"1:1\"], default: \"4:3\" }", "aspect_ratio"),
            ("steps: { kind: int, min: 1, max: 50, default: 60 }", "steps"),
            ("guidance_scale: { kind: float, min: 0.5, max: 3, default: 7 }", "guidance_scale"),
        ] {
            let err = with(param).expect_err(param).to_string();
            assert!(err.contains(name) && err.contains("default"), "{param}: {err}");
        }
    }

    /// A size no request can have, or that divides by zero on each one.
    #[test]
    fn a_size_or_a_seed_with_nothing_in_it_is_refused() {
        let with = |param: &str| priced("image", &format!("      {param}"), "        - { when: { references: 1 }, add_usd: 1 }");
        const SIZE: &str = "size: { kind: size, mode: freeform, min_width: 256, max_width: 2048, min_height: 256, max_height: 2048";
        assert!(with(&format!("{SIZE}, multiple_of: 8 }}")).is_ok());
        for (param, needle) in [
            (format!("{SIZE}, multiple_of: 0 }}"), "multiple_of"),
            (format!("{SIZE}, min_pixels: 2000000, max_pixels: 1000000 }}"), "min_pixels"),
            ("size: { kind: size, mode: enum, values: [] }".to_string(), "values"),
            ("aspect_ratio: { kind: aspect_ratio, allowed: [] }".to_string(), "allowed"),
            ("seed: { kind: seed, min: 10, max: 1 }".to_string(), "seed"),
        ] {
            let err = with(&param).expect_err(&param).to_string();
            assert!(err.contains(needle), "{param}: {err}");
        }
    }

    /// Reference roles no request could satisfy, or whose image would have no
    /// field to go in: every request is refused after it passed the schema.
    #[test]
    fn a_reference_role_can_be_sent_and_has_a_field() {
        let row = |max_total: u32, format: &str, roles: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/r
    provider: x
    media_type: image
    display_name: R
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ text_to_image: true, image_to_image: true, inpainting: true }}
    prompt: {{ required: true }}
    ref_inputs:
      max_total: {max_total}
      default_role: init
      provider_format: {format}
      roles:
{roles}
"#
            ))
        };
        const URL: &str = "{ form: url }";
        const BOTH: &str = "{ form: multipart, field_map: { init: image, mask: mask } }";
        let init = "        init: { required: true, min_count: 1, max_count: 1 }";
        let mask = "        mask: { required: false, min_count: 0, max_count: 1, convention: white_edits }";
        let two = format!("{init}\n{mask}");
        assert!(row(2, BOTH, &two).is_ok(), "{:?}", row(2, BOTH, &two).err());
        for (max_total, format, roles, needle) in [
            (4, URL, "        init: { required: false, min_count: 3, max_count: 2 }".to_string(), "min_count"),
            (2, URL, "        init: { required: true, min_count: 3, max_count: 4 }".to_string(), "max_total"),
            (0, URL, init.to_string(), "max_total"),
            (2, "{ form: multipart, field_map: { init: image } }", two.clone(), "field_map"),
        ] {
            let err = row(max_total, format, &roles).expect_err(needle).to_string();
            assert!(err.contains(needle), "{needle}: {err}");
        }
    }

    /// What a vendor bills beside its image is often one role's count: a
    /// reference's price, and not the mask's.
    #[test]
    fn a_price_counts_one_roles_images() {
        let row = |per_item: &str| {
            yaml(&format!(
                r#"
models:
  - id: x/r
    provider: x
    media_type: image
    display_name: R
    pricing:
      base_cost_usd: 1
      variable_pricing:
        - {{ add_per_item_usd: 0.25, per_item: {per_item} }}
    capabilities: {{ text_to_image: true, image_to_image: true, inpainting: true }}
    prompt: {{ required: true }}
    ref_inputs:
      max_total: 5
      default_role: init
      provider_format: {{ form: url }}
      roles:
        init: {{ required: false, min_count: 0, max_count: 4 }}
        mask: {{ required: false, min_count: 0, max_count: 1, convention: white_edits }}
"#
            ))
        };
        let r = row("references.init").expect("a role of the row");
        let price = |refs: serde_json::Value| {
            let base = serde_json::from_value(serde_json::json!({ "model": "x/r", "prompt": "p", "reference_images": refs })).unwrap();
            crate::capabilities::pricing::request_price_usd(r.get("x/r").unwrap(), &base, &serde_json::json!({}))
        };
        let image = |role: Option<&str>| serde_json::json!({ "type": "url", "value": "https://x/a.png", "role": role });
        assert_eq!(price(serde_json::json!([])), 1.0);
        assert_eq!(price(serde_json::json!([image(None), image(Some("init")), image(Some("mask"))])), 1.5, "two images, and a mask that costs nothing");
        for other in ["references.style", "references."] {
            assert!(row(other).expect_err(other).to_string().contains("counts"), "{other}");
        }
    }
}
