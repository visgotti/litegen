use super::*;

/// The largest init or mask litegen downloads to check a partial edit.
const MAX_EDIT_IMAGE_BYTES: usize = 50 * 1024 * 1024;

/// One reference's bytes, whatever form the materializer gave it.
async fn materialized_bytes(form: &crate::proxy::materializer::MaterializedRefForm) -> Result<Vec<u8>, String> {
    use crate::proxy::materializer::MaterializedRefForm;
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|e| format!("not base64: {e}"));
    match form {
        MaterializedRefForm::Base64(s) => b64(s.rsplit_once(',').map_or(s.as_str(), |(_, d)| d)),
        MaterializedRefForm::MultipartField { bytes, .. } => Ok(bytes.to_vec()),
        MaterializedRefForm::Url(u) if u.starts_with("data:") => b64(u.split_once(',').map_or("", |(_, d)| d)),
        MaterializedRefForm::Url(u) => {
            use crate::util::ssrf::CappedDownloadError;
            crate::util::ssrf::check_public_url(u).await.map_err(|e| format!("the image URL was refused: {e}"))?;
            // A public host must not 3xx this fetch into a private one after
            // the check above, nor may its name resolve to one at connect.
            let client = crate::util::ssrf::public_only_download_client(std::time::Duration::from_secs(60), std::time::Duration::from_secs(30));
            match crate::util::ssrf::download_capped(&client, u, MAX_EDIT_IMAGE_BYTES as u64).await {
                Ok((bytes, _)) => Ok(bytes),
                Err(CappedDownloadError::Transport(why)) => Err(format!("the image could not be fetched: {why}")),
                Err(CappedDownloadError::Status(status)) => Err(format!("the image URL answered HTTP {status}")),
                Err(CappedDownloadError::TooLarge { .. }) => Err(format!("the image is over {MAX_EDIT_IMAGE_BYTES} bytes")),
            }
        }
    }
}

/// A partial edit (3D doc §4): the init image and mask read from the
/// materialized references, checked (`proxy::image_edit::prepare`), and the
/// mask replaced — or, for a region drawn as one, added — in the model's own
/// convention and form. The box and the vendor's growth travel in the
/// returned `ImageEdit`. An error is the caller's answer, before billing.
pub(super) async fn apply_image_edit(
    schema: &crate::capabilities::ModelSchema,
    req: &ImageGenerationRequest,
    materialized: &mut crate::proxy::materializer::MaterializedRequest,
    publisher: Option<&Arc<crate::proxy::ref_publish::RefPublisher>>,
) -> Result<Option<crate::providers::ImageEdit>, axum::response::Response> {
    use crate::capabilities::{MaskConvention, ParamSpec, RefProviderFormat, RegionInput};
    use crate::proxy::image_edit::{prepare, EditError, EditRequest, EditTarget, RegionTarget};
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    let has_mask = materialized.refs.iter().any(|r| r.role == "mask");
    if req.region.is_none() && !has_mask {
        return Ok(None);
    }
    let refuse = |e: EditError| {
        let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_REQUEST);
        (status, Json(crate::api::middleware::validator::err_body(e.code(), &e.message(), Some(e.param()), &schema.id))).into_response()
    };
    let refs = schema.ref_inputs.as_ref();
    let mask_role = refs.and_then(|r| r.roles.get("mask"));
    let target = EditTarget {
        convention: mask_role.and_then(|r| r.convention).unwrap_or(MaskConvention::WhiteEdits),
        native_grow: mask_role.is_some_and(|r| r.native_grow),
        region: match schema.params.get("region") {
            Some(ParamSpec::Region(r)) if r.input == RegionInput::Box => Some(RegionTarget {
                min_window_px: r.min_window_px.unwrap_or(1),
                max_aspect: r.max_aspect.unwrap_or(f64::INFINITY),
                takes_mask: mask_role.is_some(),
            }),
            _ => None,
        },
    };
    // The init: the image whose role, resolved through `default_role` by the
    // materializer, is `init`, as the validator reads it (`is_init`), never
    // just any image of the default role.
    let Some(init_ref) = materialized.refs.iter().find(|r| r.role == "init") else {
        return Err(refuse(EditError::ImageUnreadable("a mask or region edits an init image; send one with role init".into())));
    };
    let init = materialized_bytes(&init_ref.form).await.map_err(|m| refuse(EditError::ImageUnreadable(format!("the init image could not be read: {m}"))))?;
    let mask = match materialized.refs.iter().find(|r| r.role == "mask") {
        Some(m) => Some(materialized_bytes(&m.form).await.map_err(|e| refuse(EditError::ImageUnreadable(format!("the mask could not be read: {e}"))))?),
        None => None,
    };
    let (region, grow_px) = (req.region, req.mask_grow_px.unwrap_or(0));
    let preserve_init = (req.preserve_unmasked == Some(true)).then(|| init.clone());
    let prepared = tokio::task::spawn_blocking(move || {
        prepare(&EditRequest { init: &init, mask: mask.as_deref(), region, grow_px }, &target)
    })
    .await
    .map_err(|e| refuse(EditError::ImageUnreadable(format!("the edit could not be prepared: {e}"))))?
    .map_err(refuse)?;
    if let Some(png) = prepared.mask_png {
        use base64::Engine;
        let form = match refs.map(|r| &r.provider_format) {
            Some(RefProviderFormat::Multipart(m)) => MaterializedRefForm::MultipartField {
                field_name: m.field_map.get("mask").cloned().unwrap_or_else(|| "mask".into()),
                bytes: bytes::Bytes::from(png),
                content_type: "image/png".into(),
            },
            // Inline where the vendor takes a `data:` URI, else published at
            // litegen's own URL, as an uploaded reference is (L4).
            Some(RefProviderFormat::Url) if refs.is_none_or(|r| r.data_uri) => {
                MaterializedRefForm::Url(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png)))
            }
            Some(RefProviderFormat::Url) => {
                let unpublishable = |m: String| validation_rejection_response(&m, 400, &schema.id);
                let publisher = publisher.ok_or_else(|| {
                    unpublishable("this model fetches its mask by URL and litegen cannot publish one here; send a public mask URL".into())
                })?;
                MaterializedRefForm::Url(publisher.publish(&png, "image/png").await.map_err(unpublishable)?)
            }
            _ => MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(&png)),
        };
        match materialized.refs.iter_mut().find(|r| r.role == "mask") {
            Some(r) => r.form = form,
            None => materialized.refs.push(MaterializedRef { role: "mask".into(), form, time_s: None }),
        }
    }
    // 3D doc §4: preservation pastes the init back, so the output must be the
    // init's size — a `size` asking for another is refused before billing.
    let preserve = match (preserve_init, prepared.area) {
        (Some(init), Some((width, height, area))) => {
            if let Some((w, h)) = req.size.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))) {
                if (w, h) != (width, height) {
                    let msg = format!("preserve_unmasked keeps the init's {width}x{height}; size {w}x{h} would not");
                    return Err((StatusCode::BAD_REQUEST, Json(crate::api::middleware::validator::err_body("param_conflict", &msg, Some("size"), &schema.id))).into_response());
                }
            }
            Some(crate::proxy::preserve::Preserve {
                init,
                width,
                height,
                area,
                feather_px: req.feather_px.unwrap_or(0),
                webp: req.output_format.as_deref() == Some("webp"),
            })
        }
        _ => None,
    };
    Ok(Some(crate::providers::ImageEdit { window: prepared.window, vendor_grow_px: prepared.vendor_grow_px, preserve }))
}

#[cfg(test)]
mod edit_mask_tests {
    use super::*;
    use crate::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm, MaterializedRequest};

    fn schema(data_uri: bool) -> crate::capabilities::ModelSchema {
        let yaml = format!(
            r#"
models:
  - id: t/url-mask
    provider: t
    media_type: image
    display_name: T
    pricing: {{ base_cost_usd: 0.01 }}
    capabilities: {{ image_to_image: true }}
    prompt: {{ required: true }}
    ref_inputs:
      max_total: 2
      default_role: init
      provider_format: {{ form: url }}
      data_uri: {data_uri}
      roles:
        init: {{ required: true, min_count: 1, max_count: 1 }}
        mask: {{ required: false, min_count: 0, max_count: 1, convention: white_edits }}
"#
        );
        crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", &yaml)]).unwrap().get("t/url-mask").unwrap().clone()
    }

    fn png_uri(rgba: [u8; 4]) -> String {
        use base64::Engine;
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba(rgba));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
    }

    fn refs() -> MaterializedRequest {
        let r = |role: &str, uri: String| MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(uri), time_s: None };
        MaterializedRequest { refs: vec![r("init", png_uri([10, 20, 30, 255])), r("mask", png_uri([255, 255, 255, 255]))], cleanup: Cleanup::empty() }
    }

    fn mask_url(m: &MaterializedRequest) -> String {
        match &m.refs.iter().find(|r| r.role == "mask").unwrap().form {
            MaterializedRefForm::Url(u) => u.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// A vendor that takes no `data:` URI gets the prepared mask at
    /// litegen's own URL, as an uploaded reference is (L4).
    #[tokio::test]
    async fn a_prepared_mask_for_a_vendor_without_data_uris_is_published() {
        let base = "https://litegen.example.com";
        let dir = tempfile::tempdir().unwrap();
        let store: Arc<dyn crate::proxy::storage::ImageStorage> =
            Arc::new(crate::proxy::storage::LocalModel3dStorage::new(dir.path().to_path_buf(), base.into()));
        let publisher = Arc::new(crate::proxy::ref_publish::RefPublisher::new(store, base.into()));
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "t/url-mask", "prompt": "p" })).unwrap();

        let mut published = refs();
        apply_image_edit(&schema(false), &req, &mut published, Some(&publisher)).await.unwrap();
        assert!(mask_url(&published).starts_with(base), "{}", mask_url(&published));

        let mut inline = refs();
        apply_image_edit(&schema(true), &req, &mut inline, Some(&publisher)).await.unwrap();
        assert!(mask_url(&inline).starts_with("data:image/png;base64,"));
    }

    /// round 3: the edit applies to the image whose role, resolved through
    /// `default_role` by the materializer, is `init`, as the validator reads
    /// it: on a row whose default role is `style`, a style image sent first
    /// is not the image the region is checked against and drawn on.
    #[tokio::test]
    async fn the_edit_applies_to_the_init_image_not_one_of_the_default_role() {
        let yaml = r#"
models:
  - id: t/styled-edit
    provider: t
    media_type: image
    display_name: T
    pricing: { base_cost_usd: 0.01 }
    capabilities: { image_to_image: true, inpainting: true }
    prompt: { required: true }
    params:
      region: { kind: region, input: mask }
    ref_inputs:
      max_total: 3
      default_role: style
      provider_format: { form: url }
      roles:
        init: { required: false, min_count: 0, max_count: 1 }
        style: { required: false, min_count: 0, max_count: 1 }
        mask: { required: false, min_count: 0, max_count: 1, convention: white_edits }
"#;
        let schema = crate::capabilities::CapabilityRegistry::from_yaml_strs(&[("t.yaml", yaml)]).unwrap().get("t/styled-edit").unwrap().clone();
        let png = |w: u32, h: u32| {
            use base64::Engine;
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
            format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
        };
        let r = |role: &str, uri: String| MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(uri), time_s: None };
        let mut refs = MaterializedRequest { refs: vec![r("style", png(8, 8)), r("init", png(64, 48))], cleanup: Cleanup::empty() };
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({
            "model": "t/styled-edit", "prompt": "p", "region": { "x": 20, "y": 10, "w": 30, "h": 20 },
        }))
        .unwrap();
        let edit = apply_image_edit(&schema, &req, &mut refs, None).await;
        assert!(edit.is_ok(), "the region lies inside the 64x48 init, not the 8x8 style image: {:?}", edit.err().map(|e| e.status()));
    }
}
