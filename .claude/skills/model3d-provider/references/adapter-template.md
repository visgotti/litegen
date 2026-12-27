# 3D adapter template

The shortest adapter is `litegen-core/src/providers/model3d/runway.rs`; the
fullest is `model3d/fal.rs`, whose comments explain every vendor trap it
handles. Read one of them first. This file condenses them into a
vendor-neutral skeleton, with the pieces every 3D adapter needs and the
places where vendors differ.
"Acme" is a placeholder.

## Contents

- [Adapter skeleton](#adapter-skeleton)
- [Tests](#tests)
- [Catalog row](#catalog-row)
- [Live structural checks](#live-structural-checks)

## Adapter skeleton

```rust
//! Acme 3D (mesh) generation provider.
//!
//! Async: POST {api_base}/v1/{endpoint} → {task_id}; GET {api_base}/v1/tasks/{task_id}
//! until status is terminal; the result lists per-format mesh URLs that EXPIRE
//! ~5 min after success, so they are downloaded in the poll that sees success.
//!
//! @see <https://docs.acme.example/3d/quick-start>        — submit/poll, auth
//!   Verbatim: "Authorization: Bearer <token>"
//!   Verbatim: "Model URLs expire after 5 minutes. Download immediately after the task succeeds."
//! @see <https://docs.acme.example/3d/errors>             — error envelope
//! @see <https://docs.acme.example/3d/openapi.json> (2026-10-12) — every request/response type

use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

// Shared by every adapter, never written again: the vendor's API with its key
// (`providers/vendor_api.rs`), sending a call and reading its answer
// (`providers/vendor_call.rs`), and how a 3D job ends
// (`providers/model3d/download.rs`).
use super::download::{Part, ResultFile, ResultFiles};
use crate::capabilities::ModelSchema;
use crate::providers::auth::AuthSpec;
use crate::providers::vendor_api::VendorApi;
use crate::providers::vendor_call::{job_id, send, Call};
use crate::providers::{
    BaseGenerationRequest, Failure, KeyCheck, Model3dExtras,
    Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider,
    ProviderError, ProviderInstanceConfig,
};
use crate::proxy::materializer::MaterializedRequest;
use crate::types::*;

/// What ONE endpoint's schema accepts. Read every field from that endpoint's
/// own schema. Vendors (aggregators especially) don't share a vocabulary.
struct EndpointSpec {
    text_to_3d: &'static str,          // "" = no text mode → InvalidRequest without a ref
    image_to_3d: &'static str,         // "" = no image mode
    image_field: &'static str,         // spelling differs per endpoint
    image_is_array: bool,
    format_field: &'static str,        // "" = emits a fixed container; send NO field
    format_values: &'static [&'static str],
    seed_max: Option<i64>,             // None = endpoint takes no seed
    texture_field: &'static str,
}

const UNSUPPORTED: EndpointSpec = EndpointSpec {
    text_to_3d: "", image_to_3d: "", image_field: "", image_is_array: false,
    format_field: "", format_values: &[], seed_max: None, texture_field: "",
};

pub struct AcmeModel3dProvider {
    api: VendorApi,
    /// Where its result files come from: public addresses only, with no key.
    /// A test whose mock vendor runs on loopback sets `files.public_only`.
    files: ResultFiles,
}

impl AcmeModel3dProvider {
    pub fn new() -> Self {
        Self {
            api: VendorApi::new("acme", "https://api.acme.example/v1", AuthSpec::bearer(), Duration::from_secs(300)),
            files: ResultFiles::of("Acme"),
        }
    }

    /// A task as Acme reports it. A question is `Call::Free`: whatever became
    /// of its answer, it may be asked again.
    async fn task(&self, id: &str) -> Result<Value, ProviderError> {
        send(self.api.get(&format!("tasks/{id}"))?, "Acme", Call::Free).await?.json()
    }

    /// One arm per model3d row in models/acme.yaml.
    fn resolve_spec(model: &str) -> EndpointSpec {
        match model {
            // @see <https://docs.acme.example/3d/models/mesh-2> — API page
            // @see <https://docs.acme.example/3d/openapi.json> (2026-10-12) — Mesh2Input / Mesh2Output
            // @see <https://acme.example/pricing.md> (2026-10-12) — "20 credits ($0.20) per generation"
            "acme/mesh-2" => EndpointSpec {
                text_to_3d: "generation/text-to-model",
                image_to_3d: "generation/image-to-model",
                image_field: "image_url",
                image_is_array: false,
                format_field: "output_format",                 // Mesh2Input.output_format (scalar)
                format_values: &["glb", "fbx", "usdz"],
                seed_max: Some(i64::from(u32::MAX)),
                texture_field: "texture",
            },
            _ => UNSUPPORTED,
        }
    }

    /// Ask the vendor for exactly ONE container (see SKILL.md, "The output_formats promise").
    /// `source` is the request's `format_source`: with `glb`, a promised fbx or
    /// usdz is made here from the vendor's glb, so only what litegen can't
    /// derive is asked for.
    fn vendor_format(spec: &EndpointSpec, requested: &[String], source: Option<Model3dFormatSource>) -> Option<String> {
        if spec.format_values.is_empty() {
            return None;
        }
        let offers = |f: &str| spec.format_values.iter().any(|v| v.eq_ignore_ascii_case(f));
        // Never test derivability directly: the seam also keeps fbx/usdz
        // vendor-made, and reads format_source.
        if let Some(native_only) = requested.iter().find(|r| crate::proxy::model3d_convert::asks_vendor_for(r, source) && offers(r)) {
            return Some(native_only.clone());                   // fbx or usdz (unless source is glb), or anything litegen can't derive
        }
        if offers(DEFAULT_MODEL3D_FORMAT) {
            return Some(DEFAULT_MODEL3D_FORMAT.to_string());    // glb: the conversion source
        }
        requested.iter().find(|r| offers(r)).cloned().or_else(|| spec.format_values.first().map(|s| s.to_string()))
    }
}

/// The files a finished task names, of the containers its job wants, or why it
/// has failed. `Part` says what one that is gone costs the job (SKILL.md,
/// "Poll"); a `None` format is read off the link, then the content type.
fn files_of(task: &Value) -> Result<Vec<ResultFile>, String> {
    let link = |v: &Value| v.as_str().filter(|url| !url.is_empty()).map(str::to_string);
    let output = &task["output"];
    let glb = link(&output["model_urls"]["glb"]).ok_or("Acme's task finished without a glb")?;
    let mut files = vec![ResultFile::new(Part::Mesh, Some("glb"), &glb)];
    files.extend(link(&output["model_urls"]["fbx"]).map(|url| ResultFile::new(Part::Container, Some("fbx"), &url)));
    files.extend(link(&output["thumbnail_url"]).map(|url| ResultFile::new(Part::Preview, None, &url)));
    Ok(files)
}

#[async_trait]
impl Model3dProvider for AcmeModel3dProvider {
    fn name(&self) -> &str { "acme" }

    fn configure(&mut self, config: ProviderInstanceConfig) {
        self.api.configure(config);
    }

    fn is_configured(&self) -> bool {
        self.api.is_configured()
    }

    async fn generate(
        &self,
        model: &ModelSchema,
        base: &BaseGenerationRequest,
        extras: &Model3dExtras,
        materialized: &MaterializedRequest,
    ) -> Result<Model3dGenerationHandle, ProviderError> {
        let spec = Self::resolve_spec(&model.id);

        // Mode from refs. An uploaded image comes as a data URI. If Acme takes
        // only links, the row says `data_uri: false` in `ref_inputs`, and
        // litegen publishes the upload first (`proxy/ref_publish.rs`).
        let images: Vec<String> = materialized.refs.iter().filter(|r| r.role == "init").map(|r| r.form.to_url()).collect();
        let endpoint = match (images.is_empty(), spec.text_to_3d, spec.image_to_3d) {
            (true, "", _) => return Err(ProviderError::InvalidRequest(format!("'{}' is image-to-3D only; supply an init image", model.id))),
            (true, t, _) => t,
            (false, _, "") => return Err(ProviderError::InvalidRequest(format!("'{}' does not accept a reference image", model.id))),
            (false, _, i) => i,
        };

        // extra FIRST, through `providers::extra_fields`: never a field the
        // endpoint spec maps, nor one litegen keeps for itself (vendor
        // callbacks, storage, publishing). Everything we own is written after it.
        let owned = |k: &str| ["prompt", "seed", spec.image_field, spec.format_field, spec.texture_field].contains(&k);
        let mut body = Value::Object(
            crate::providers::extra_fields(extras.extra.as_ref(), owned).map(|(k, v)| (k.clone(), v.clone())).collect(),
        );
        if !base.prompt.trim().is_empty() { body["prompt"] = json!(base.prompt); }
        if !images.is_empty() {
            body[spec.image_field] = if spec.image_is_array { json!(images) } else { json!(images[0]) };
        }
        if let Some(fmt) = Self::vendor_format(&spec, &extras.output_formats, extras.format_source) {
            body[spec.format_field] = json!(fmt);
        }
        if let (Some(seed), Some(max)) = (base.seed, spec.seed_max) {
            if seed < 0 || seed > max {
                return Err(ProviderError::InvalidRequest(format!("'{}' accepts a seed in 0..={max}; got {seed}", model.id)));
            }
            body["seed"] = json!(seed);
        }
        if let (false, Some(t)) = (spec.texture_field.is_empty(), extras.texture) { body[spec.texture_field] = json!(t); }

        // `Call::Billed`: once it may have reached Acme it is never sent again.
        // A vendor that refuses in a 200's body, or with codes of its own,
        // reads them in `json_unless` (tripo.rs, meshy.rs).
        let task = send(self.api.post(endpoint)?.json(&body), "Acme", Call::Billed).await?.json()?;
        let task_id = job_id(&task, "/task_id", "Acme")?;
        Ok(Model3dGenerationHandle {
            provider_job_id: task_id.clone(),
            provider: "acme".into(),
            model: model.id.clone(),
            // Persisted on the row at submit; the poller rebuilds the handle from it after a restart.
            stage_context: Some(json!({ "task_id": task_id })),
        })
    }

    async fn poll_status(&self, handle: &Model3dGenerationHandle) -> Result<Model3dGenerationPollResult, ProviderError> {
        self.poll_status_gated(handle, &crate::providers::AlwaysFetch).await
    }

    /// The poll itself. `gate` is for `ResultFiles::deliver`, which asks it
    /// whether this observer delivers the job before it downloads anything.
    async fn poll_status_gated(
        &self,
        handle: &Model3dGenerationHandle,
        gate: &dyn crate::providers::FetchGate,
    ) -> Result<Model3dGenerationPollResult, ProviderError> {
        // The id is on the row even when the context isn't yet.
        let ctx = handle.stage_context.as_ref();
        let id = ctx.and_then(|c| c["task_id"].as_str()).unwrap_or(&handle.provider_job_id);
        let task = self.task(id).await?;
        let meta = HashMap::from([("provider".to_string(), json!("acme")), ("task_id".to_string(), json!(id))]);
        let failed = |why: Failure| Model3dGenerationPollResult::failed(why, meta.clone());
        Ok(match task["status"].as_str() {
            Some("queued") => Model3dGenerationPollResult::at(GenerationStatus::Pending, 5, meta),
            Some("running") => {
                let progress = task["progress"].as_u64().map_or(50, |p| p.min(99) as u8);
                Model3dGenerationPollResult::at(GenerationStatus::Processing, progress, meta)
            }
            Some("success") => match files_of(&task) {
                Ok(named) => {
                    // Run only when this observer waited so long for its turn
                    // that a signed link may have expired.
                    let again = async { Ok::<_, ProviderError>(files_of(&self.task(id).await?).ok()) };
                    return self.files.deliver(gate, named, again, meta).await;
                }
                // It may have made one, and bill it: words alone.
                Err(why) => failed(why.into()),
            },
            // By Acme's own word it made nothing, and bills nothing (its
            // pricing page, quoted here).
            Some("failed" | "cancelled" | "banned") => failed(Failure::by_vendor(format!("Acme's task failed: {}", task["error"]))),
            // Undocumented (or none): fail now, naming it — never poll it to
            // the reaper's maximum age.
            other => failed(crate::providers::video::unknown_state_message("acme", other).into()),
        })
    }

    /// The question every Acme adapter asks about a key (rule 19). A vendor
    /// with only 3D has its `KEY_QUESTION` here, as in the image template.
    async fn check_key(&self) -> KeyCheck {
        self.api.check_key(&crate::providers::image::acme::KEY_QUESTION).await
    }
}
```

For what the skeleton leaves out, `fal.rs` has the fullest versions: the
error-envelope parser, and `trusted_queue_url` for status and result URLs the
vendor returns. Lift what fits.

## Tests

Use the helper shapes from `.claude/skills/image-provider/references/adapter-template.md`,
then add the 3D cases:

`Model3dExtras` has about thirty fields and no `Default`, so build a test's
extras with `Model3dExtras::for_formats` (`providers/mod.rs`, test builds
only): the formats you pass and every option unset. Set what a test needs
with struct update syntax.

```rust
fn make_extras(formats: &[&str]) -> Model3dExtras {
    Model3dExtras::for_formats(formats)
}

fn rigged_extras() -> Model3dExtras {
    Model3dExtras { rig: Some(true), skeleton: Some("humanoid".into()), ..make_extras(&["glb", "fbx"]) }
}

#[test]
fn every_catalogued_acme_3d_model_resolves_to_an_endpoint() {
    let reg = registry();
    let rows: Vec<_> = reg.for_provider("acme").filter(|m| m.media_type == MediaType::Model3d).collect();
    assert!(!rows.is_empty());
    for m in rows {
        let spec = AcmeModel3dProvider::resolve_spec(&m.id);
        assert!(!spec.text_to_3d.is_empty() || !spec.image_to_3d.is_empty(), "{} resolves to no endpoint", m.id);
        // The YAML must not promise a mode the table lacks.
        assert_eq!(m.capabilities.text_to_3d, !spec.text_to_3d.is_empty(), "{} text_to_3d", m.id);
        assert_eq!(m.capabilities.image_to_3d, !spec.image_to_3d.is_empty(), "{} image_to_3d", m.id);
    }
}

#[test]
fn a_format_only_the_vendor_can_make_is_asked_for_and_derivable_ones_source_from_glb() {
    let spec = AcmeModel3dProvider::resolve_spec("acme/mesh-2");
    assert_eq!(AcmeModel3dProvider::vendor_format(&spec, &["fbx".into()], None), Some("fbx".into()));
    assert_eq!(AcmeModel3dProvider::vendor_format(&spec, &["obj".into(), "stl".into()], None), Some("glb".into()));
    // format_source: glb wants litegen's fbx, made from the vendor's glb.
    assert_eq!(AcmeModel3dProvider::vendor_format(&spec, &["fbx".into()], Some(Model3dFormatSource::Glb)), Some("glb".into()));
}

#[tokio::test]
async fn completion_downloads_every_mesh_and_tags_its_format() {
    // Serve a tiny but VALID glb (copy one from providers/model3d/glb.rs's writer
    // or the dashboard fixtures) at a URL whose extension is .glb, with an
    // application/octet-stream content type, and assert format == "glb".
}

#[tokio::test]
async fn success_without_a_mesh_is_failed_with_a_reason() { /* … */ }

#[tokio::test]
async fn a_preview_that_404s_does_not_fail_a_good_mesh() { /* … */ }

#[tokio::test]
async fn an_oversized_asset_is_refused_before_buffering() { /* Content-Length > p.files.most */ }

#[tokio::test]
async fn a_text_only_request_to_an_image_only_row_never_reaches_the_vendor() { /* zero received requests */ }

#[tokio::test]
async fn a_handle_rebuilt_from_the_row_polls_the_stored_status_url() {
    // Build Model3dGenerationHandle { provider_job_id, provider, model, stage_context } by hand,
    // the way the poller does from gen.metadata["stage_context"].
}

/// A delivery gate that always says another observer delivers.
struct Refuse;

#[async_trait]
impl crate::providers::FetchGate for Refuse {
    async fn ask(&self) -> crate::providers::Fetch {
        crate::providers::Fetch::StandAside
    }
}

#[tokio::test]
async fn a_gate_that_says_stand_aside_downloads_nothing() {
    // A finished task with its mesh URLs mounted: poll_status_gated(&handle, &Refuse)
    // answers Processing, progress < 100, no files and no error, and the CDN
    // paths received no request (as tripo.rs, meshy.rs and fal.rs test it).
}

#[tokio::test]
async fn links_are_read_again_after_a_long_wait_for_the_delivery() {
    // A gate answering Fetch::Go { waited } at or past REFRESH_LINKS_AFTER: the task
    // is read a second time and its fresh URL downloaded, never the stale one (tripo.rs).
}

#[tokio::test]
async fn a_job_that_keeps_nothing_checks_each_link_and_downloads_nothing() {
    // A gate answering Fetch::LinksOnly { waited: Duration::ZERO }: the CDN paths get one
    // GET each with `Range: bytes=0-0` (answer 206 with a Content-Range), every file comes
    // back with its source_url, its size_bytes and no bytes, and a dead mesh link is
    // Failed (as tripo.rs, meshy.rs and fal.rs test it).
}
```

## Catalog row

```yaml
  # ─── 3D (mesh) ────────────────────────────────────────────────────────────
  # Every field below was read from the endpoint's own schema
  # (https://docs.acme.example/3d/openapi.json, 2026-10-12).
  # `output_formats` declares only what ACME emits natively. litegen derives
  # the other containers locally from a readable vendor file, so the API
  # advertises a wider set (model3d_convert::derivable_formats()).
  - id: acme/mesh-2
    provider: acme
    media_type: model3d
    display_name: Acme Mesh 2
    description: Acme Mesh 2 text- or image-to-3D, with fbx and usdz straight from the vendor.
    docs_url: https://docs.acme.example/3d/models/mesh-2
    # "20 credits ($0.20) per generation"; a textured mesh is "+10 credits" (×1.5).
    # @see https://acme.example/pricing.md (2026-10-12)
    pricing:
      base_cost_usd: 0.20
      variable_pricing:
        - { when: { texture: true }, multiply: 1.5 }
    capabilities: { text_to_3d: true, image_to_3d: true }
    prompt: { required: false, max_length: 1024 }
    params:
      output_formats:
        kind: string_array
        # Mesh2Input.output_format is a SCALAR → one vendor job → max_items 1.
        enum_values: [glb, fbx, usdz]
        max_items: 1
        # A job returns the one container it is asked for, so no returned_together
        # (Meshy's rig, one job naming a glb and an fbx, sets returned_together: [glb, fbx]).
        default: [glb]
        label: Output formats
      texture:
        kind: bool
        default: true
        label: Textured mesh
        description: Sends `texture`. Acme charges 1.5× for a textured mesh.
      # Mesh2Input.seed: "minimum: 0, maximum: 4294967295"
      seed: { kind: seed, min: 0, max: 4294967295 }
    ref_inputs:
      max_total: 1
      default_role: init
      provider_format: { form: url }
      roles:
        init: { required: false, min_count: 0, max_count: 1 }
    extra_allowlist: [texture_quality, face_limit]
    extra_params:
      # From Mesh2Input: texture_quality "string", face_limit "integer" (no bounds stated).
      texture_quality: { kind: string }
      face_limit: { kind: int }
    tags: [3d, mesh]
```

## Live structural checks

After a live run, download every asset and check it. The fal runs used
checks like these:

```rust
fn assert_valid_glb(b: &[u8]) {
    assert!(b.len() >= 20, "glb too short");
    assert_eq!(&b[0..4], b"glTF", "glb magic");
    assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 2, "glTF version");
    assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize, b.len(), "declared length == actual length");
}
fn assert_valid_binary_stl(b: &[u8]) {
    assert!(!b.starts_with(b"solid"), "binary STL must not look like ASCII");
    let n = u32::from_le_bytes(b[80..84].try_into().unwrap()) as usize;
    assert_eq!(b.len(), 84 + 50 * n, "stl size is 84 + 50n");
}
fn assert_fbx(b: &[u8]) { assert!(b.starts_with(b"Kaydara FBX Binary"), "genuine FBX header"); }
```

Also check that the obj has no `mtllib` or `usemtl` lines, that the ply
header says `binary_little_endian` with counts matching the data, and that
triangle and vertex counts agree across every derived format. Give the date,
cost and results in the report.
