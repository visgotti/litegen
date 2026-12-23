//! Live 3D provider tests — they hit fal.ai, Runway and Tencent TokenHub for
//! real and are BILLED.
//!
//! Every test is `#[ignore]`d AND self-skips when its key (`FAL_KEY`,
//! `RUNWAY_API_KEY`, `TOKENHUB_API_KEY`) is absent, so a plain `cargo test`
//! never runs one. To run them (fal's TRELLIS is the cheapest 3D endpoint in
//! the catalog, $0.02 a generation on 2026-10-12; Runway's TRELLIS 2 is $0.25
//! at its smallest resolution and TokenHub's white Hy3D 3.6 flash $0.27 from
//! text, both on 2026-12-23):
//!
//!     cargo test -p litegen --test live_model3d -- --ignored --nocapture
//!
//! Put the key in `litegen-core/.env` (see `.env.example`).
//!
//! What only a live run proves, and the wiremock suites in
//! `providers/model3d/` cannot: that the vendor's real queue still answers in
//! the shapes those tests mock, that its CDN URLs pass the public-address
//! guard, and that the GLB it returns is one litegen's converter can read.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use litegen::capabilities::CapabilityRegistry;
use litegen::providers::model3d::fal::FalModel3dProvider;
use litegen::providers::model3d::runway::RunwayModel3dProvider;
use litegen::providers::model3d::tokenhub::TokenHubModel3dProvider;
use litegen::providers::{Model3dExtras, Model3dProvider, ProviderInstanceConfig};
use litegen::proxy::materializer::{Cleanup, MaterializedRef, MaterializedRefForm, MaterializedRequest};
use litegen::proxy::model3d_deliver::{deliver_with, DeliveryPlan};
use litegen::types::{BaseGenerationRequest, GenerationStatus, Model3dAssetKind};

/// fal's own example input for TRELLIS, from `TrellisInput.image_url.examples`
/// in <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis>.
const TRELLIS_EXAMPLE_IMAGE: &str =
    "https://storage.googleapis.com/falserverless/web-examples/rodin3d/warriorwoman.png";

fn key(var: &str) -> Option<String> {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push(".env");
    let _ = dotenvy::from_path(&p);
    std::env::var(var).ok().filter(|k| !k.is_empty())
}

fn schema(id: &str) -> litegen::capabilities::ModelSchema {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.push("models");
    CapabilityRegistry::from_dir(&p).expect("load models").get(id).expect("model").clone()
}

#[tokio::test]
#[ignore = "live and billed ($0.02): set FAL_KEY"]
async fn live_fal_trellis_delivers_four_containers_from_one_glb() {
    let Some(key) = key("FAL_KEY") else {
        eprintln!("skip: FAL_KEY not set");
        return;
    };
    delivers_four_containers_from_one_glb(FalModel3dProvider::new(), key, "fal/trellis", "", no_extras()).await;
}

/// TRELLIS 2 at its smallest geometry: "25 at `resolution: 512`".
/// @see <https://docs.dev.runwayml.com/guides/pricing.md> (2026-12-23)
#[tokio::test]
#[ignore = "live and billed ($0.25): set RUNWAY_API_KEY"]
async fn live_runway_trellis_2_delivers_four_containers_from_one_glb() {
    let Some(key) = key("RUNWAY_API_KEY") else {
        eprintln!("skip: RUNWAY_API_KEY not set");
        return;
    };
    let small = serde_json::json!({ "resolution": 512, "textureSize": 1024 });
    delivers_four_containers_from_one_glb(RunwayModel3dProvider::new(), key, "runway/trellis_2", "", Model3dExtras { extra: Some(small), ..no_extras() }).await;
}

/// Hy3D 3.6 flash's white model: "文生高模几何 （prompt） | generate_type=Geometry | 15"
/// credits, at "1积分对应0.12元". From text, since Tencent's own servers would
/// fetch the example image.
/// @see <https://cloud.tencent.com/document/product/1823/130055> (2026-12-23)
#[tokio::test]
#[ignore = "live and billed ($0.27): set TOKENHUB_API_KEY"]
async fn live_tokenhub_hy3d_delivers_four_containers_from_one_glb() {
    let Some(key) = key("TOKENHUB_API_KEY") else {
        eprintln!("skip: TOKENHUB_API_KEY not set");
        return;
    };
    let white = Model3dExtras { texture: Some(false), ..no_extras() };
    delivers_four_containers_from_one_glb(TokenHubModel3dProvider::new(), key, "tokenhub/hy-3d-3.6-flash", "a small ceramic teapot", white).await;
}

/// Nothing asked for beyond the model's own output.
fn no_extras() -> Model3dExtras {
    Model3dExtras {
        output_formats: Vec::new(),
        texture: None, pbr: None, target_polycount: None,
        symmetry: None, topology: None, rig: None, extra: None,
        source: None,
        animations: Vec::new(), fps: None,
        skeleton: None, joint_naming: None, height_m: None, preflight: None, fbx_color_space: None, fbx_light_units: None, usd_light_units: None, dae_morphs: None, usdz_root: None, usd_clips: None, format_source: None,output_packages: None, ktx2_textures: None,
        texture_resolution: None, keep_uvs: None,
        ground: None, center: None,
    }
}

/// `prompt`, or the example image when it is empty, through `id`, polled to
/// its GLB, which litegen's delivery step turns into every other container
/// asked for.
async fn delivers_four_containers_from_one_glb(mut provider: impl Model3dProvider, key: String, id: &str, prompt: &str, extras: Model3dExtras) {
    let mut cfg = ProviderInstanceConfig { api_key: key.clone(), ..Default::default() };
    cfg.credentials.api_key = Some(key);
    provider.configure(cfg);

    let model = schema(id);
    let base = BaseGenerationRequest {
        prompt: prompt.into(),
        model: model.id.clone(),
        n: 1,
        negative_prompt: None,
        seed: Some(42),
        reference_images: vec![],
        strict: true,
        extra: None,
        metadata: None,
    };
    let requested: Vec<String> = ["glb", "obj", "stl", "ply"].map(String::from).to_vec();
    let extras = Model3dExtras { output_formats: requested.clone(), ..extras };
    let image = MaterializedRef { role: "init".into(), form: MaterializedRefForm::Url(TRELLIS_EXAMPLE_IMAGE.into()), time_s: None };
    let refs = MaterializedRequest { refs: if prompt.is_empty() { vec![image] } else { Vec::new() }, cleanup: Cleanup::empty() };

    let handle = provider.generate(&model, &base, &extras, &refs).await.expect("the vendor accepted the submit");
    eprintln!("submitted {id} job {}", handle.provider_job_id);

    let deadline = Instant::now() + Duration::from_secs(600);
    let done = loop {
        match provider.poll_status(&handle).await {
            Ok(p) if p.status.is_terminal() => break p,
            Ok(p) => eprintln!("… {:?} ({}%)", p.status, p.progress),
            Err(e) if e.is_retryable() => eprintln!("… transient: {e}"),
            Err(e) => panic!("poll failed for good: {e}"),
        }
        assert!(Instant::now() < deadline, "{id} did not finish within 10 minutes");
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);

    let mesh = done.files.iter().find(|f| f.kind == Model3dAssetKind::Mesh).expect("a mesh");
    assert_eq!(mesh.format, "glb");
    assert_eq!(&mesh.bytes[0..4], b"glTF", "a real binary glTF");

    // Only a glb is asked of each vendor; the rest must come out of litegen's
    // delivery step, as production derives them (under the default `mesh.draco`), each
    // read back into its manifest.
    let draco = litegen::config::DracoConfig::default().options();
    let delivered = deliver_with(done.files.clone(), &DeliveryPlan { requested_formats: requested.clone(), ..Default::default() }, draco);
    assert!(delivered.fatal.is_none() && delivered.failures.is_empty(), "{:?} {:?}", delivered.fatal, delivered.failures);
    for f in &requested {
        let m = delivered
            .files
            .iter()
            .find(|x| x.kind == Model3dAssetKind::Mesh && &x.format == f)
            .unwrap_or_else(|| panic!("{f} was not delivered"));
        assert!(m.manifest.is_some(), "{f} did not read back");
    }
}
