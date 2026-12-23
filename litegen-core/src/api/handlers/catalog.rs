use super::*;

/// Optional filters for `GET /v1/models`.
#[derive(serde::Deserialize)]
pub struct ListModelsQuery {
    /// Optional `image` | `video` | `model3d` filter.
    #[serde(default)]
    pub media_type: Option<String>,
    /// Only the models of this provider, by its name in an id (`fal/…`).
    #[serde(default)]
    pub provider: Option<String>,
    /// List every model the gateway serves, not only the ones the caller's
    /// org pool, app access and limits allow (generations still enforce all
    /// three). The dashboard's Providers page edits the org's pool from this
    /// list.
    #[serde(default)]
    pub all: bool,
    /// List only the models whose provider is set up for the caller, so a
    /// generation would reach a vendor.
    #[serde(default)]
    pub available: bool,
}

/// GET /v1/models — The models the caller may use (`?all=true`: every model the gateway serves).
#[utoipa::path(
    get,
    path = "/v1/models",
    params(
        ("media_type" = Option<String>, Query, description = "Only this medium: `image`, `video` or `model3d`."),
        ("provider" = Option<String>, Query, description = "Only this provider's models, by its name in an id: `fal` for `fal/flux-2-pro`."),
        ("all" = Option<bool>, Query, description = "true: every model the gateway serves, including those the caller's org pool, app access or limits leave out, which generations still enforce. Default: only the models the caller may use."),
        ("available" = Option<bool>, Query, description = "true: only the models whose provider is set up for the caller (`is_available`), so a generation would reach a vendor. Default: those whose provider isn't set up too."),
    ),
    responses(
        (status = 200, description = "List of available models", body = ModelListResponse),
        (status = 400, description = "`invalid_media_type`: `media_type` names no medium. `unknown_provider`: litegen has no provider by that name; the message lists them", body = ErrorResponse),
    ),
    tag = "Models"
)]
pub async fn list_models(
    State(state): State<Arc<AppState>>,
    OptionalKeyContext(key_ctx): OptionalKeyContext,
    Query(q): Query<ListModelsQuery>,
) -> impl IntoResponse {
    // An unknown medium would list nothing, as if there were no such model.
    let media_type = match q.media_type.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        None => None,
        Some(name) => match serde_json::from_value::<MediaType>(name.into()) {
            Ok(m) => Some(m),
            Err(_) => return super::management::bad_request("invalid_media_type", "media_type must be image, video or model3d"),
        },
    };
    let provider = q.provider.as_deref().map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty());
    if let Some(name) = provider.as_deref().filter(|p| !crate::management::runtime::known_provider(p)) {
        let known = crate::management::runtime::all_provider_names().join(", ");
        return super::management::bad_request("unknown_provider", &format!("litegen has no provider '{name}'. It has: {known}"));
    }
    // Only the models this caller may generate with (org pool, app access,
    // and the allowlists of the limits that apply to them).
    let allowed = match crate::management::enforce::caller_model_filter(&state, key_ctx.as_ref()).await {
        Ok(a) => a,
        Err(e) => {
            tracing::error!(error = %e, "model access lookup failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response("internal server error", 500))).into_response();
        }
    };
    let mut served = state.registry.served();
    served.sort_by(|a, b| a.id.cmp(&b.id));
    // Available means a generation would reach a vendor (L14): the test the
    // generation and quote routes make before they answer
    // provider_not_configured (`Reach`), with the providers the caller's org
    // stored its own credential for and the gateway's instances. A model
    // route in effect decides by its deployments (FU-ROUTE).
    let own: std::collections::HashSet<String> = match (key_ctx.as_ref().and_then(|c| c.org_id.as_deref()), state.secrets_key) {
        (Some(org), Some(_)) => match state.db.list_org_provider_credentials(org).await {
            Ok(creds) => creds.into_iter().map(|c| c.provider).collect(),
            Err(e) => {
                tracing::warn!(error = %e, "provider credential lookup failed; listing platform availability only");
                Default::default()
            }
        },
        _ => Default::default(),
    };
    let mut reach = crate::proxy::router::Reach::new(&state.router, |p: &str| own.contains(p));
    let mut models: Vec<ModelInfo> = Vec::new();
    let wanted = |m: &&crate::capabilities::ModelSchema| {
        (q.all || allowed.as_ref().is_none_or(|set| set.contains(&m.id))) && provider.as_ref().is_none_or(|p| *p == m.provider)
    };
    for m in served.iter().filter(wanted) {
        let info = project_model_info(m);
        if media_type.is_none_or(|want| info.media_type == want) {
            let is_available = reach.serves(m).await.is_ok();
            if is_available || !q.available {
                models.push(ModelInfo { is_available, ..info });
            }
        }
    }
    Json(ModelListResponse { object: "list".to_string(), data: models, catalog_version: state.registry.catalog_version().to_string() }).into_response()
}

/// GET /v1/models/{id} — Full schema for one model, as a caller should read it.
///
/// Served, not raw. `params.output_formats` lists every container a caller may
/// request — the vendor's own plus what litegen derives locally — with
/// `derivable_values` saying which share one vendor job (see
/// `ParamSpecStringArray`). A model still declaring the superseded scalar
/// `output_format` is served under the canonical plural, so a client only ever
/// has one spelling to render.
#[utoipa::path(
    get,
    path = "/v1/models/{id}",
    params(("id" = String, Path, description = "Model ID (may contain slashes, e.g. 'openai/dall-e-3')")),
    responses(
        (status = 200, description = "Model schema", body = crate::capabilities::ModelSchema),
        (status = 404, description = "Not found", body = ErrorResponse),
        (status = 410, description = "Retired: `model_retired`, with `replaced_by` naming its successor", body = ErrorResponse),
    ),
    tag = "Models"
)]
pub async fn get_model_schema(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.registry.resolve(&id) {
        Some(schema) => (
            StatusCode::OK,
            Json(serde_json::to_value(served_model_schema(&schema)).unwrap()),
        ).into_response(),
        None => match state.registry.retired(&id) {
            Some(m) => (StatusCode::GONE, Json(crate::api::middleware::validator::retired_body(&m))).into_response(),
            None => (
                StatusCode::NOT_FOUND,
                Json(error_response(&format!("model '{}' not found", id), 404)),
            ).into_response(),
        },
    }
}

/// A catalog entry as the API presents it: `output_formats` widened from what
/// the vendor emits to what a caller may request, with the default a request
/// that leaves it out resolves to (never empty); the fields litegen applies
/// itself in `litegen_params`; and a declared `height_m` with the ceiling the
/// validator holds it to. Everything else verbatim.
pub(crate) fn served_model_schema(
    schema: &crate::capabilities::ModelSchema,
) -> crate::capabilities::ModelSchema {
    use crate::api::middleware::validator;
    let mut served = schema.clone();
    served.status = schema.status();
    served.litegen_params = validator::litegen_params(schema);
    if schema.media_type == crate::capabilities::MediaType::Model3d {
        // E11a: a model's own range with no ceiling still gets litegen's
        // placement ceiling (the validator's `unwrap_or`), so serve it.
        if let Some(crate::capabilities::ParamSpec::Float(h)) = served.params.get_mut("height_m") {
            h.max.get_or_insert(validator::MAX_PLACEMENT_HEIGHT_M);
        }
    }
    if let Some(native) = schema.output_formats_spec() {
        served.params.remove("output_format");
        let mut spec = crate::proxy::model3d_convert::served_output_formats_spec(&native);
        // E11d: the router's own resolver, so the served default and what an
        // omitted param gets cannot drift (a row with no default gets glb).
        spec.default = schema.resolve_output_formats(None);
        served.params.insert("output_formats".to_string(), crate::capabilities::ParamSpec::StringArray(spec));
    }
    served
}

fn project_model_info(s: &crate::capabilities::ModelSchema) -> ModelInfo {
    let region = match s.params.get("region") {
        Some(crate::capabilities::ParamSpec::Region(r)) => Some(r),
        _ => None,
    };
    let takes_mask = s.ref_inputs.as_ref().is_some_and(|r| r.roles.contains_key("mask"));
    let keyframes = s.ref_inputs.as_ref().and_then(|r| r.roles.get("keyframe"));
    // An image model's containers (PixelGenie L9): its output_format values.
    let image_formats: Vec<String> = match s.params.get("output_format") {
        Some(crate::capabilities::ParamSpec::String(f)) if s.media_type == crate::capabilities::MediaType::Image => f.enum_values.clone(),
        _ => Vec::new(),
    };
    ModelInfo {
        status: s.status(),
        deprecated_at: s.deprecated_at.clone(),
        retires_at: s.retires_at.clone(),
        replaced_by: s.replaced_by.clone(),
        id: s.id.clone(),
        name: s.display_name.clone(),
        description: s.description.clone(),
        provider: s.provider.clone(),
        media_type: match s.media_type {
            crate::capabilities::MediaType::Image => MediaType::Image,
            crate::capabilities::MediaType::Video => MediaType::Video,
            crate::capabilities::MediaType::Model3d => MediaType::Model3d,
        },
        is_available: true,
        capabilities: ModelCapabilities {
            task: s.task,
            supports_text_to_image: s.capabilities.text_to_image,
            supports_image_to_image: s.capabilities.image_to_image,
            // "Takes a mask" (3D doc §4), read the way the validator reads it.
            supports_inpainting: takes_mask,
            supports_text_to_video: s.capabilities.text_to_video,
            supports_image_to_video: s.capabilities.image_to_video,
            supports_first_frame: s.ref_inputs.as_ref().is_some_and(|ri| ri.roles.contains_key("first_frame")),
            supports_last_frame: s.ref_inputs.as_ref().is_some_and(|ri| ri.roles.contains_key("last_frame")),
            supported_sizes: extract_sizes(s),
            max_reference_images: s.ref_inputs.as_ref().map(|ri| ri.max_total).unwrap_or(1),
            max_images: s.ref_inputs.as_ref().map(|ri| ri.max_total).unwrap_or(1),
            // N2: the limit the validated extractors read a body to.
            max_request_bytes: crate::api::middleware::body::MAX_GENERATION_BODY as u64,
            max_duration_seconds: match s.params.get("duration_seconds") {
                Some(crate::capabilities::ParamSpec::Float(f)) => f.max,
                Some(crate::capabilities::ParamSpec::Int(i)) => i.max.map(|m| m as f64),
                _ => None,
            },
            supports_text_to_3d: s.capabilities.text_to_3d,
            supports_image_to_3d: s.capabilities.image_to_3d,
            supports_multiview_to_3d: s.capabilities.multiview_to_3d,
            // Read the way the validator reads them — a declared Bool — so a
            // capability can never say yes to a param the validator refuses.
            supports_pbr: declares_bool(s, "pbr"),
            supports_rig: declares_bool(s, "rig"),
            supports_animation: matches!(s.params.get("animations"), Some(crate::capabilities::ParamSpec::AnimationList(_))),
            supports_skeleton: s.params.contains_key("skeleton"),
            supports_joint_naming: s.params.contains_key("joint_naming"),
            supports_texture: declares_bool(s, "texture"),
            supports_source_model: matches!(s.params.get("source_model"), Some(crate::capabilities::ParamSpec::SourceModel(_))),
            output_formats: if s.media_type == crate::capabilities::MediaType::Image { image_formats.clone() } else { extract_output_formats(s) },
            max_polycount: extract_max_polycount(s),
            supports_region_edit: region.is_some(),
            region_input: region.map(|r| r.input),
            preserves_unmasked: s.preserves_unmasked,
            mask_convention: takes_mask.then_some(crate::capabilities::MaskConvention::WhiteEdits),
            supports_keyframes: keyframes.is_some(),
            max_keyframes: keyframes.map(|k| k.max_count),
            keyframe_timing: keyframes.and_then(|k| k.timing),
            supports_transparent_background: matches!(
                s.params.get("background"),
                Some(crate::capabilities::ParamSpec::String(b)) if b.enum_values.iter().any(|v| v == "transparent")
            ),
            lossy_only: !image_formats.is_empty() && !image_formats.iter().any(|f| f == "png"),
            supports_fixed_camera: matches!(
                s.params.get("camera"),
                Some(crate::capabilities::ParamSpec::String(c)) if c.enum_values.iter().any(|v| v == "fixed")
            ),
            supports_audio_toggle: matches!(s.params.get("audio"), Some(crate::capabilities::ParamSpec::Bool(_))),
            supports_loop: matches!(s.params.get("loop"), Some(crate::capabilities::ParamSpec::Bool(_))),
            duration_values: match s.params.get("duration_seconds") {
                Some(crate::capabilities::ParamSpec::Float(f)) => f.values.clone(),
                Some(crate::capabilities::ParamSpec::Int(i)) => i.values.iter().map(|v| *v as f64).collect(),
                _ => Vec::new(),
            },
            supports_background_removal: s.capabilities.background_removal,
            texture_resolutions: match s.params.get("texture_resolution") {
                Some(crate::capabilities::ParamSpec::Int(i)) => i.values.iter().map(|v| *v as u32).collect(),
                _ => Vec::new(),
            },
            supports_keep_uvs: declares_bool(s, "keep_uvs"),
            supports_placement: s.media_type == crate::capabilities::MediaType::Model3d,
            supports_expand: matches!(s.params.get("expand"), Some(crate::capabilities::ParamSpec::Expand(_))),
            supports_layout: matches!(s.params.get("layout"), Some(crate::capabilities::ParamSpec::Layout(_))),
            layout_kinds: match s.params.get("layout") {
                Some(crate::capabilities::ParamSpec::Layout(l)) => l.kinds.clone(),
                _ => Vec::new(),
            },
            supports_mask_prompt: matches!(s.params.get("mask_prompt"), Some(crate::capabilities::ParamSpec::String(_))),
            supports_preserve_unmasked: s.edits_part_of_an_image(),
            supports_mask_grow: s.edits_part_of_an_image(),
            supports_source_video: matches!(s.params.get("source_video"), Some(crate::capabilities::ParamSpec::SourceVideo(_))),
            native_pixel_art: s.capabilities.native_pixel_art,
            pixel_size: match s.params.get("size") {
                Some(crate::capabilities::ParamSpec::Size(crate::capabilities::SizeSpec::Freeform(f))) if s.capabilities.native_pixel_art => {
                    Some(crate::types::PixelSize { min: f.min_width.min(f.min_height), max: f.max_width.max(f.max_height) })
                }
                _ => None,
            },
            supports_palette: matches!(s.params.get("palette"), Some(crate::capabilities::ParamSpec::Palette(_))),
            supports_forced_palette: matches!(s.params.get("palette"), Some(crate::capabilities::ParamSpec::Palette(p)) if p.forced),
            directions: match s.params.get("directions") {
                Some(crate::capabilities::ParamSpec::Int(i)) => i.values.iter().map(|v| *v as u32).collect(),
                _ => Vec::new(),
            },
            extend_output: match s.params.get("source_video") {
                Some(crate::capabilities::ParamSpec::SourceVideo(v)) if s.task == crate::capabilities::ModelTask::Extend => v.extend_output,
                _ => None,
            },
            supports_time_range: matches!(s.params.get("time_range"), Some(crate::capabilities::ParamSpec::TimeRange(_))),
            // PixelGenie L7, read the way the segmentation endpoint reads it.
            supports_segmentation: segmentation_prompts(s).is_some(),
            segmentation_prompts: segmentation_prompts(s).map(|p| p.types.clone()).unwrap_or_default(),
        },
        pricing: Some(ModelPricing {
            base_cost_usd: s.pricing.base_cost_usd,
            variable_pricing: s.pricing.variable_pricing.clone(),
        }),
        tags: s.tags.clone(),
    }
}

/// A segmentation model's prompt spec (PixelGenie L7): `None` for any other
/// model.
fn segmentation_prompts(s: &crate::capabilities::ModelSchema) -> Option<&crate::capabilities::ParamSpecSegmentationPrompts> {
    match s.params.get("prompts") {
        Some(crate::capabilities::ParamSpec::SegmentationPrompts(p)) if s.task == crate::capabilities::ModelTask::Segment => Some(p),
        _ => None,
    }
}

fn extract_sizes(s: &crate::capabilities::ModelSchema) -> Vec<String> {
    match s.params.get("size") {
        Some(crate::capabilities::ParamSpec::Size(crate::capabilities::SizeSpec::Enum(e))) => {
            e.values.iter().map(|(w, h)| format!("{}x{}", w, h)).collect()
        }
        _ => Vec::new(),
    }
}

fn declares_bool(s: &crate::capabilities::ModelSchema, param: &str) -> bool {
    matches!(s.params.get(param), Some(crate::capabilities::ParamSpec::Bool(_)))
}

/// Every container a caller may request: the same list, in the same order, as
/// `GET /v1/models/{id}` serves under `params.output_formats.enum_values`.
fn extract_output_formats(s: &crate::capabilities::ModelSchema) -> Vec<String> {
    // Goes through `output_formats_spec` so both the canonical plural and the
    // superseded scalar spelling advertise correctly. Reading one variant
    // directly is how this silently returned `[]` for every 3D model the day
    // the spec kind changed.
    //
    // Advertises what the model can DELIVER, including containers litegen
    // derives locally — the validator accepts exactly this set, and a
    // capability list narrower than what the API accepts would send clients
    // looking for a vendor that emits obj when we can make one from the glb.
    s.output_formats_spec()
        .map(|sp| crate::proxy::model3d_convert::served_output_formats_spec(&sp).enum_values)
        .unwrap_or_default()
}

/// `max_polycount` mirrors the upper bound of the `target_polycount` param.
fn extract_max_polycount(s: &crate::capabilities::ModelSchema) -> Option<u32> {
    match s.params.get("target_polycount") {
        Some(crate::capabilities::ParamSpec::Int(i)) => i.max.map(|m| m.max(0) as u32),
        _ => None,
    }
}

// ─── Providers ────────────────────────────────────────────────────────────────

/// GET /v1/providers — Catalog of supported providers and the credential fields
/// each one needs. Drives the dashboard's dynamic credential form.
/// Live: `curl https://app.litegen.ai/api/v1/providers -H "Authorization: Bearer sk_live_..."`
#[utoipa::path(
    get,
    path = "/v1/providers",
    responses(
        (status = 200, description = "Provider catalog", body = [crate::types::ProviderCatalogEntry]),
    ),
    tag = "Providers"
)]
pub async fn list_providers() -> impl IntoResponse {
    Json(crate::proxy::registry::provider_catalog())
}

#[cfg(test)]
mod model_info_tests {
    use super::*;
    use crate::capabilities::CapabilityRegistry;

    fn shipped_registry() -> CapabilityRegistry {
        // <repo>/models, mirroring build_test_state() in key_endpoint_tests.
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("models");
        CapabilityRegistry::from_dir(&p).expect("load shipped models")
    }

    #[test]
    fn max_images_reflects_ref_inputs_max_total() {
        let reg = shipped_registry();

        // Multi-image model: ByteDance Seedream accepts up to 6 init images.
        let seedream = reg
            .get("bytedance/seedream-4-0-250828")
            .expect("seedream present");
        assert!(
            project_model_info(seedream).capabilities.max_images >= 2,
            "multi-image model must report max_images >= 2"
        );

        // Single-ref model: FLUX.1 dev on Replicate caps at one init image.
        let flux = reg.get("replicate/flux-dev").expect("flux-dev present");
        assert_eq!(project_model_info(flux).capabilities.max_images, 1);

        // No-ref model: Recraft v3 has no ref_inputs → defaults to 1.
        let recraft = reg.get("recraft/recraftv3").expect("recraftv3 present");
        assert_eq!(project_model_info(recraft).capabilities.max_images, 1);
    }

    #[test]
    fn the_listing_carries_each_models_task() {
        let reg = shipped_registry();
        let trellis = reg.get("fal/trellis").expect("fal/trellis present");
        let info = serde_json::to_value(project_model_info(trellis)).unwrap();
        assert_eq!(info["capabilities"]["task"], "generate", "{info}");
    }
}

#[cfg(test)]
mod served_schema_tests {
    use super::served_model_schema;
    use crate::capabilities::{CapabilityRegistry, ParamSpec};

    fn one(yaml_params: &str) -> CapabilityRegistry {
        CapabilityRegistry::from_yaml_strs(&[(
            "x.yaml",
            format!(
                "models:\n  - id: x/m\n    provider: x\n    media_type: model3d\n    display_name: M\n    \
                 pricing: {{ base_cost_usd: 0.01 }}\n    capabilities: {{ text_to_3d: true }}\n    \
                 prompt: {{ required: true }}\n    params:\n{yaml_params}"
            )
            .as_str(),
        )])
        .unwrap()
    }

    #[test]
    fn a_legacy_scalar_format_spec_is_served_as_the_canonical_plural() {
        // A deployment's own models dir may still say `output_format`; a client
        // must only ever have one spelling to render.
        let r = one("      output_format:\n        kind: string\n        enum_values: [glb, obj]\n        default: glb\n");
        let served = served_model_schema(r.get("x/m").unwrap());
        assert!(!served.params.contains_key("output_format"));
        match served.params.get("output_formats") {
            Some(ParamSpec::StringArray(s)) => {
                let native = ["glb".to_string(), "obj".to_string()];
                assert_eq!(s.enum_values, crate::proxy::model3d_convert::deliverable_formats(&native));
                assert_eq!(s.derivable_values, crate::proxy::model3d_convert::derivable_formats());
                assert_eq!(s.max_items, Some(1), "a scalar vendor field is one job");
                assert_eq!(s.default, ["glb"]);
            }
            other => panic!("expected a string_array output_formats, got {other:?}"),
        }
    }

    /// E11d: a row whose yaml sets no `output_formats` default gets what the
    /// router resolves for a request that leaves the param out, so a client
    /// renders the served default and invents none.
    #[test]
    fn an_unset_format_default_is_served_as_what_omitting_it_gets() {
        let r = one("      output_formats:\n        kind: string_array\n        enum_values: [glb, obj]\n");
        let m = r.get("x/m").unwrap();
        match served_model_schema(m).params.get("output_formats") {
            Some(ParamSpec::StringArray(s)) => {
                assert_eq!(s.default, m.resolve_output_formats(None), "served as the resolver's own answer");
                assert_eq!(s.default, ["glb"]);
            }
            other => panic!("expected a string_array output_formats, got {other:?}"),
        }
        // A declared default is served as declared.
        let r = one("      output_formats:\n        kind: string_array\n        enum_values: [glb, obj]\n        default: [obj]\n");
        match served_model_schema(r.get("x/m").unwrap()).params.get("output_formats") {
            Some(ParamSpec::StringArray(s)) => assert_eq!(s.default, ["obj"]),
            other => panic!("expected a string_array output_formats, got {other:?}"),
        }
    }

    #[test]
    fn a_model_without_formats_is_served_verbatim() {
        let r = one("      texture: { kind: bool }\n");
        let m = r.get("x/m").unwrap();
        let served = served_model_schema(m);
        assert!(!served.params.contains_key("output_formats"));
        assert_eq!(served.params.len(), m.params.len());
    }
}
