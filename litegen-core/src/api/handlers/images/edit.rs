use super::*;
use crate::api::middleware::validator::{err_body, ValidationRejection};
use crate::capabilities::MaskConvention;
use crate::proxy::image_edit::EditError;
use crate::proxy::materializer::MaterializeError;
use crate::proxy::model3d_source::SourceError;
use crate::proxy::ref_publish::PublishError;
use crate::proxy::router::{MakeReady, NotReady, Reading, ReadyImage};
use crate::util::room::Room;

#[async_trait::async_trait]
impl MakeReady<ImageGenerationRequest, ReadyImage> for ForAnotherRow<'_> {
    async fn make_ready(&self, reading: &Reading<ImageGenerationRequest>) -> Result<ReadyImage, NotReady> {
        let (schema, request) = (&*reading.schema, &reading.request);
        let ready = async {
            let mut materialized = self.references(schema, &request.base.reference_images, &reading.references).await?;
            let mut extras = crate::api::middleware::validator::image_extras(schema, request);
            extras.edit =
                apply_image_edit(schema, request, &mut materialized, self.state.materializer.publisher(), &self.ctx.room.for_copies(), self.ctx.marks).await?;
            Ok(ReadyImage { extras, materialized })
        };
        self.fetched(ready).await
    }
}

/// Why an edit isn't prepared.
#[derive(Debug)]
pub(super) enum EditRefusal {
    /// It can't be made, of these images or on this row.
    Edit(ValidationRejection),
    /// One of its images can't be read or stored just now, or there is no room
    /// for it.
    Source(SourceError),
    /// One of its images can't be fetched from `url`.
    Unfetched { url: String, why: String },
}

impl From<ValidationRejection> for EditRefusal {
    fn from(refused: ValidationRejection) -> Self {
        Self::Edit(refused)
    }
}

impl From<SourceError> for EditRefusal {
    fn from(e: SourceError) -> Self {
        Self::Source(e)
    }
}

/// Why a route's deployment is passed over.
impl From<EditRefusal> for NotReady {
    fn from(refused: EditRefusal) -> Self {
        match refused {
            EditRefusal::Edit(refused) => NotReady::Ever(refused.message().to_string()),
            EditRefusal::Source(e) => not_ready(&e),
            EditRefusal::Unfetched { why, .. } => NotReady::Ever(why),
        }
    }
}

impl EditRefusal {
    /// The answer to a caller who asked `model` for the edit.
    pub(super) fn answer(self, state: &AppState, model: &str) -> ValidationRejection {
        match self {
            Self::Edit(refused) => refused,
            Self::Source(e) => source_refusal(&e, "reference_images", model),
            Self::Unfetched { url, why } => refusal_of(EditError::ImageUnreadable(unfetched(state, &url, &why, true)), model),
        }
    }
}

/// What is wrong with an edit, as its caller gets it.
fn refusal_of(e: EditError, model: &str) -> ValidationRejection {
    let status = StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_REQUEST);
    ValidationRejection(status, err_body(e.code(), &e.message(), Some(e.param()), model))
}

/// The largest init or mask litegen downloads to check a partial edit: more
/// than a reference it sends on itself (`MAX_REF_IMAGE_BYTES`), since the
/// vendor fetches this one from the caller's URL.
const MAX_EDIT_IMAGE_BYTES: u64 = 50 * 1024 * 1024;

/// One reference's bytes, whatever form the materializer gave it. One the
/// vendor will fetch from its URL is held here too, in `room`.
async fn materialized_bytes(form: &crate::proxy::materializer::MaterializedRefForm, room: &Room) -> Result<bytes::Bytes, MaterializeError> {
    use crate::proxy::materializer::MaterializedRefForm;
    match form {
        MaterializedRefForm::MultipartField { bytes, .. } => Ok(bytes.clone()),
        MaterializedRefForm::Url(u) if !u.starts_with("data:") => {
            let fetched = crate::util::ssrf::fetch(u, MAX_EDIT_IMAGE_BYTES, crate::util::ssrf::time_for(MAX_EDIT_IMAGE_BYTES), room).await;
            fetched.map(|(bytes, _)| bytes.into()).map_err(|e| MaterializeError::unfetched(u, e))
        }
        MaterializedRefForm::Base64(s) | MaterializedRefForm::Url(s) => {
            crate::util::content::decode_base64(s).map(bytes::Bytes::from).map_err(|e| MaterializeError::Decode(format!("not base64: {e}")))
        }
    }
}

/// A partial edit (3D doc §4): the init image and mask read from the
/// materialized references, checked (`proxy::image_edit::prepare`), and the
/// mask replaced — or, for a region drawn as one, added — in the model's own
/// convention and form. The box and the vendor's growth travel in the
/// returned `ImageEdit`. `marks` is how the caller's mask says what to edit.
/// Refused before billing.
pub(super) async fn apply_image_edit(
    schema: &crate::capabilities::ModelSchema,
    req: &ImageGenerationRequest,
    materialized: &mut crate::proxy::materializer::MaterializedRequest,
    publisher: Option<&Arc<crate::proxy::ref_publish::RefPublisher>>,
    room: &Room,
    marks: MaskConvention,
) -> Result<Option<crate::providers::ImageEdit>, EditRefusal> {
    use crate::api::middleware::validator::{failed_inside, role_of};
    use crate::capabilities::{ParamSpec, RefProviderFormat, RegionInput};
    use crate::proxy::image_edit::{prepare, EditRequest, EditTarget, RegionTarget};
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    use crate::types::RefImageKind;
    let has_mask = materialized.refs.iter().any(|r| r.role == "mask");
    if req.region.is_none() && !has_mask {
        return Ok(None);
    }
    let refuse = |e: EditError| refusal_of(e, &schema.id);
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
        return Err(refuse(EditError::ImageUnreadable("a mask or region edits an init image; send one with role init".into())).into());
    };
    let unread = |what: &str, e: MaterializeError| match e {
        MaterializeError::Source(e) => EditRefusal::Source(e),
        MaterializeError::Fetch { url, why } => EditRefusal::Unfetched { url, why: format!("{what} could not be read: {why}") },
        MaterializeError::Decode(why) | MaterializeError::Ref(why) => refuse(EditError::ImageUnreadable(format!("{what} could not be read: {why}"))).into(),
    };
    // Decoded from base64 it is a copy, which nothing counts yet.
    let copied = !init_ref.form.is_link() && !matches!(init_ref.form, MaterializedRefForm::MultipartField { .. });
    let init = materialized_bytes(&init_ref.form, room).await.map_err(|e| unread("the init image", e))?;
    let mask = match materialized.refs.iter().find(|r| r.role == "mask") {
        Some(m) => Some(materialized_bytes(&m.form, room).await.map_err(|e| unread("the mask", e))?),
        None => None,
    };
    // What a caller sends is held to what fits here. What litegen kept of a
    // generation has been paid for, and is worked on however large it is.
    for (role, image) in [("init", Some(&init)), ("mask", mask.as_ref())] {
        let kept = req.base.reference_images.iter().find(|r| role_of(schema, r) == Some(role)).is_some_and(|r| r.kind == RefImageKind::Generation);
        if let Some(why) = image.filter(|_| !kept).and_then(|image| crate::util::content::too_many_pixels(image)) {
            return Err(refuse(EditError::ImageTooLarge(format!("the {role} image {why}"))).into());
        }
    }
    let (region, grow_px) = (req.region, req.mask_grow_px.unwrap_or(0));
    let preserve_init = (req.preserve_unmasked == Some(true)).then(|| init.clone());
    let memory = crate::util::content::picture_memory(std::iter::once(&init[..]).chain(mask.as_deref()));
    let prepared =
        crate::util::blocking::image_work(memory, move || prepare(&EditRequest { init: &init, mask: mask.as_deref(), region, grow_px, marks }, &target))
            .await
            .map_err(|e| failed_inside("preparing an edit", &e))?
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
                let unpublishable = |m: String| ValidationRejection(StatusCode::BAD_REQUEST, err_body("validation_error", &m, None, &schema.id));
                let publisher = publisher
                    .ok_or_else(|| unpublishable("this model fetches its mask by URL and litegen cannot publish one here; send a public mask URL".into()))?;
                MaterializedRefForm::Url(publisher.publish(&png, "image/png").await.map_err(|e| match e {
                    PublishError::Refused(why) => unpublishable(why).into(),
                    PublishError::NotNow => EditRefusal::Source(SourceError::Unavailable(e.to_string())),
                })?)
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
            if let Some((w, h)) = req.size.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            {
                if (w, h) != (width, height) {
                    let msg = format!("preserve_unmasked keeps the init's {width}x{height}; size {w}x{h} would not");
                    return Err(ValidationRejection(StatusCode::BAD_REQUEST, err_body("param_conflict", &msg, Some("size"), &schema.id)).into());
                }
            }
            // Kept until the vendor has answered, however small the init's file.
            let again = if copied { init.len() } else { 0 };
            room.copy((again + area.len()) as u64).map_err(SourceError::from)?;
            Some(Arc::new(crate::proxy::preserve::Preserve {
                init,
                width,
                height,
                area,
                feather_px: req.feather_px.unwrap_or(0),
                webp: req.output_format.as_deref() == Some("webp"),
            }))
        }
        _ => None,
    };
    Ok(Some(crate::providers::ImageEdit { window: prepared.window, vendor_grow_px: prepared.vendor_grow_px, preserve }))
}

#[cfg(test)]
mod edit_mask_tests {
    use super::*;
    use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};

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
        MaterializedRequest { refs: vec![r("init", png_uri([10, 20, 30, 255])), r("mask", png_uri([255, 255, 255, 255]))] }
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
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let publisher = Arc::new(crate::proxy::ref_publish::RefPublisher::new(store, base.into(), Arc::new(crate::proxy::tenant_files::FileQueue(db))));
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "t/url-mask", "prompt": "p" })).unwrap();

        let mut published = refs();
        apply_image_edit(&schema(false), &req, &mut published, Some(&publisher), &Room::default(), MaskConvention::WhiteEdits).await.unwrap();
        assert!(mask_url(&published).starts_with(base), "{}", mask_url(&published));

        let mut inline = refs();
        apply_image_edit(&schema(true), &req, &mut inline, Some(&publisher), &Room::default(), MaskConvention::WhiteEdits).await.unwrap();
        assert!(mask_url(&inline).starts_with("data:image/png;base64,"));
    }

    /// A mask that can't be stored for its vendor just now says nothing against
    /// the edit: its caller is told to come back, and so is a route's.
    #[tokio::test]
    async fn a_prepared_mask_that_cannot_be_stored_now_is_no_fault_of_the_edit() {
        let base = "https://litegen.example.com";
        let no_folder = tempfile::NamedTempFile::new().unwrap();
        let store: Arc<dyn crate::proxy::storage::ImageStorage> =
            Arc::new(crate::proxy::storage::LocalModel3dStorage::new(no_folder.path().to_path_buf(), base.into()));
        let db = Arc::new(crate::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        let publisher = Arc::new(crate::proxy::ref_publish::RefPublisher::new(store, base.into(), Arc::new(crate::proxy::tenant_files::FileQueue(db))));
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({ "model": "t/url-mask", "prompt": "p" })).unwrap();
        let edit =
            async || apply_image_edit(&schema(false), &req, &mut refs(), Some(&publisher), &Room::default(), MaskConvention::WhiteEdits).await.unwrap_err();
        let refused = edit().await;
        assert!(matches!(&refused, EditRefusal::Source(why) if (why.status(), why.code()) == (503, "source_unavailable")), "{refused:?}");
        let why = NotReady::from(edit().await);
        assert!(matches!(why, NotReady::Now(crate::proxy::router::LeftAlone::Unreadable, _)), "{why:?}");
    }

    /// What `preserve_unmasked` pastes back is kept until the vendor has
    /// answered, and takes room like a file: the area, a byte a pixel, however
    /// small the image's file is, and the init where it is a copy of what the
    /// vendor is sent. One that goes to the vendor as the file it is isn't.
    #[tokio::test]
    async fn what_a_preserved_edit_keeps_takes_its_room() {
        let req: ImageGenerationRequest =
            serde_json::from_value(serde_json::json!({ "model": "t/url-mask", "prompt": "p", "preserve_unmasked": true })).unwrap();
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let room = Room::new({
            let asked = asked.clone();
            move |from, to| {
                asked.lock().unwrap().push((from, to));
                Ok(())
            }
        });
        let as_files = || {
            let file = |role: &str, uri: String| {
                let form = MaterializedRefForm::MultipartField {
                    field_name: role.into(),
                    bytes: MaterializedRefForm::Url(uri).bytes().unwrap(),
                    content_type: "image/png".into(),
                };
                MaterializedRef { role: role.into(), form, time_s: None }
            };
            MaterializedRequest { refs: vec![file("init", png_uri([10, 20, 30, 255])), file("mask", png_uri([255, 255, 255, 255]))] }
        };
        for (mut sent, copied) in [(refs(), true), (as_files(), false)] {
            let edit = apply_image_edit(&schema(true), &req, &mut sent, None, &room, MaskConvention::WhiteEdits).await.unwrap().unwrap();
            let init = edit.preserve.expect("what is pasted back").init.len() as u64;
            assert_eq!(asked.lock().unwrap().drain(..).collect::<Vec<_>>(), [(0, 64 * 64 + if copied { init } else { 0 })]);
        }
        // It is no file that the request names, so there are never too many.
        struct NoFileMore;
        impl crate::util::room::Holder for NoFileMore {
            fn grow(&self, _: u64, _: u64) -> Result<(), crate::util::room::NoRoom> {
                Err(crate::util::room::NoRoom::ForOneRequest { most: 0 })
            }
            fn copy(&self, _: u64) -> Result<(), crate::util::room::NoRoom> {
                Ok(())
            }
        }
        let kept = apply_image_edit(&schema(true), &req, &mut refs(), None, &Room::new(NoFileMore), MaskConvention::WhiteEdits).await;
        assert!(kept.is_ok_and(|edit| edit.unwrap().preserve.is_some()));
        let full = Room::new(|_, _| Err(crate::util::room::NoRoom::Now));
        let refused = apply_image_edit(&schema(true), &req, &mut refs(), None, &full, MaskConvention::WhiteEdits).await.unwrap_err();
        assert!(matches!(&refused, EditRefusal::Source(why) if why.status() == 503), "{refused:?}");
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
        let mut refs = MaterializedRequest { refs: vec![r("style", png(8, 8)), r("init", png(64, 48))] };
        let req: ImageGenerationRequest = serde_json::from_value(serde_json::json!({
            "model": "t/styled-edit", "prompt": "p", "region": { "x": 20, "y": 10, "w": 30, "h": 20 },
        }))
        .unwrap();
        let edit = apply_image_edit(&schema, &req, &mut refs, None, &Room::default(), MaskConvention::WhiteEdits).await;
        assert!(edit.is_ok(), "the region lies inside the 64x48 init, not the 8x8 style image: {:?}", edit.err());
    }
}
