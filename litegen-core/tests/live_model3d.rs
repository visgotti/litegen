//! Live 3D provider tests — they hit fal.ai, Runway, Tencent TokenHub and Meshy
//! for real and are BILLED.
//!
//! Every test is `#[ignore]`d AND self-skips when its key (`FAL_KEY`,
//! `RUNWAY_API_KEY`, `TOKENHUB_API_KEY`, `MESHY_API_KEY`) is absent, so a plain
//! `cargo test` never runs one. To run them (fal's TRELLIS is the cheapest 3D
//! endpoint in the catalog, $0.02 a generation on 2026-10-12; Runway's TRELLIS 2
//! is $0.25 at its smallest resolution and TokenHub's white Hy3D 3.6 flash $0.27
//! from text, both on 2026-12-23):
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
use litegen::providers::{Model3dExtras, Model3dGenerationHandle, Model3dGenerationPollResult, Model3dProvider, ProviderInstanceConfig, SourceInput};
use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
use litegen::proxy::model3d_deliver::{deliver_with, DeliveryPlan};
use litegen::types::{BaseGenerationRequest, GenerationStatus, Model3dAssetKind};

/// fal's own example input for TRELLIS, from `TrellisInput.image_url.examples`
/// in <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/trellis>.
const TRELLIS_EXAMPLE_IMAGE: &str = "https://storage.googleapis.com/falserverless/web-examples/rodin3d/warriorwoman.png";

fn key(var: &str) -> Option<String> {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push(".env");
    let _ = dotenvy::from_path(&p);
    std::env::var(var).ok().filter(|k| !k.is_empty())
}

fn schema(id: &str) -> litegen::capabilities::ModelSchema {
    CapabilityRegistry::shipped().get(id).expect("model").clone()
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

/// What no page says of the remeshes and the splits, and their rows call
/// unproven: that a result lies the way its source does, and how many parts a
/// split's file holds apart. litegen's own box humanoid, 1.5 m wide, 1.75 m tall
/// and 0.22 m deep, goes to each whose key is set: Meshy's remesh ($0.10), and
/// on fal Hyper3D's ($0.20) and Hi3D's two splits ($0.40 each).
#[tokio::test]
#[ignore = "live and billed ($1.10 in all): set MESHY_API_KEY, FAL_KEY or both"]
async fn live_a_remeshed_or_split_mesh_lies_as_its_source_does() {
    use litegen::mesh::{inspect, package::NoSidecars, read_scene, MeshFormat};
    use litegen::providers::model3d::humanoid::{rigged_humanoid_glb, MOCK_JOINTS};
    use litegen::providers::model3d::meshy::MeshyModel3dProvider;
    /// How wide and how deep it is for its height, and in how many parts.
    fn shape(glb: &[u8]) -> ([f64; 2], usize) {
        let scene = read_scene(glb, MeshFormat::Glb, &NoSidecars).expect("a glb litegen reads").scene;
        let (lo, hi) = inspect::inspect(&scene).expect("a mesh it can measure").bounds.expect("a mesh with a size");
        let [x, y, z] = [0, 1, 2].map(|axis| f64::from(hi[axis] - lo[axis]));
        ([x / y, z / y], inspect::parts(&scene).expect("a mesh it can take apart").len())
    }
    let source = rigged_humanoid_glb(&MOCK_JOINTS);
    let (as_sent, _) = shape(&source);
    let mut asked: Vec<(Box<dyn Model3dProvider>, String, &str)> = Vec::new();
    match key("MESHY_API_KEY") {
        Some(key) => asked.push((Box::new(MeshyModel3dProvider::new()), key, "meshy/remesh")),
        None => eprintln!("skip: MESHY_API_KEY not set"),
    }
    match key("FAL_KEY") {
        Some(key) => asked.extend(
            ["fal/hyper3d-lowpoly-remesh", "fal/hi3d-split", "fal/hi3d-character-split"]
                .map(|id| (Box::new(FalModel3dProvider::new()) as Box<dyn Model3dProvider>, key.clone(), id)),
        ),
        None => eprintln!("skip: FAL_KEY not set"),
    }
    for (mut provider, key, id) in asked {
        let mut cfg = ProviderInstanceConfig { api_key: key.clone(), ..Default::default() };
        cfg.credentials.api_key = Some(key);
        provider.configure(cfg);
        let sent = SourceInput {
            bytes: source.clone().into(),
            format: "glb".into(),
            sha256: String::new(),
            facts: litegen::proxy::model3d_source::SourceFacts { triangles: 84, skinned: true, textured: false },
            vendor_task_id: None,
            vendor_key: Default::default(),
            front: None,
            joint_naming: None,
            delivered: Default::default(),
        };
        let extras = Model3dExtras { output_formats: vec!["glb".into()], source: Some(sent), ..no_extras() };
        let base = BaseGenerationRequest {
            prompt: String::new(),
            model: id.into(),
            n: 1,
            negative_prompt: None,
            seed: None,
            reference_images: vec![],
            strict: true,
            extra: None,
            metadata: None,
        };
        let handle = provider.generate(&schema(id), &base, &extras, &MaterializedRequest::default()).await.expect("the vendor accepted the submit");
        let done = finished(provider.as_ref(), &handle).await;
        let mesh = done.files.iter().find(|f| f.kind == Model3dAssetKind::Mesh).expect("a mesh");
        let (came_back, parts) = shape(&mesh.bytes);
        println!("{id}: {as_sent:.2?} for its height as sent, {came_back:.2?} as it came back, in {parts} part(s)");
        for (sent, back) in as_sent.iter().zip(came_back) {
            assert!((sent - back).abs() < 0.1, "{id}: it was turned: {as_sent:?} came back as {came_back:?}");
        }
        assert!(parts > 1 || !id.contains("split"), "{id}: its parts don't lie apart");
    }
}

/// `handle`'s job, once it has ended well.
async fn finished(provider: &dyn Model3dProvider, handle: &Model3dGenerationHandle) -> Model3dGenerationPollResult {
    eprintln!("submitted {} job {}", handle.model, handle.provider_job_id);
    let deadline = Instant::now() + Duration::from_secs(600);
    let done = loop {
        match provider.poll_status(handle).await {
            Ok(p) if p.status.is_terminal() => break p,
            Ok(p) => eprintln!("… {:?} ({}%)", p.status, p.progress),
            Err(e) if e.is_retryable() => eprintln!("… transient: {e}"),
            Err(e) => panic!("poll failed for good: {e}"),
        }
        assert!(Instant::now() < deadline, "{} did not finish within 10 minutes", handle.model);
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    assert_eq!(done.status, GenerationStatus::Completed, "{:?}", done.error);
    done
}

/// Nothing asked for beyond the model's own output.
fn no_extras() -> Model3dExtras {
    Model3dExtras {
        output_formats: Vec::new(),
        texture: None,
        pbr: None,
        target_polycount: None,
        symmetry: None,
        topology: None,
        rig: None,
        extra: None,
        source: None,
        animations: Vec::new(),
        fps: None,
        skeleton: None,
        joint_naming: None,
        height_m: None,
        preflight: None,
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
    let refs = MaterializedRequest { refs: if prompt.is_empty() { vec![image] } else { Vec::new() } };

    let handle = provider.generate(&model, &base, &extras, &refs).await.expect("the vendor accepted the submit");
    let done = finished(&provider, &handle).await;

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
        let m = delivered.files.iter().find(|x| x.kind == Model3dAssetKind::Mesh && &x.format == f).unwrap_or_else(|| panic!("{f} was not delivered"));
        assert!(m.manifest.is_some(), "{f} did not read back");
    }
}
