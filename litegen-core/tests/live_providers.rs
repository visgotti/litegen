//! Live provider integration tests.
//!
//! These hit REAL provider APIs and cost real money, so every test is
//! `#[ignore]`d AND self-skips (early return) when its credential env var(s)
//! are absent. Normal `cargo test` never runs them. To run the ones you have
//! keys for:
//!
//!     cargo test -p litegen --test live_providers -- --ignored --nocapture
//!
//! Put credentials in `litegen-core/.env` (see `.env.example`); they're loaded
//! automatically below. A test with missing keys prints "skip:" and returns Ok.
//!
//! Each test exercises the real generate (and, for video, poll-to-completion)
//! path and asserts a non-empty image or a result video URL.

use std::path::PathBuf;
use std::time::Duration;

use litegen::capabilities::CapabilityRegistry;
use litegen::providers::{ImageExtras, ImageProvider, ProviderInstanceConfig, VideoExtras, VideoGenerationHandle, VideoProvider};
use litegen::proxy::materializer::MaterializedRequest;
use litegen::types::{BaseGenerationRequest, GenerationStatus};

// ─── Helpers ────────────────────────────────────────────────────────────────

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// Load .env once (best-effort) so credentials are available.
fn load_env() {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push(".env");
    let _ = dotenvy::from_path(&p);
}

fn schema(id: &str) -> litegen::capabilities::ModelSchema {
    CapabilityRegistry::shipped().get(id).unwrap_or_else(|| panic!("model {id} not found in registry")).clone()
}

fn base(prompt: &str, model: &str) -> BaseGenerationRequest {
    BaseGenerationRequest {
        prompt: prompt.to_string(),
        model: model.to_string(),
        n: 1,
        negative_prompt: None,
        seed: None,
        reference_images: vec![],
        strict: true,
        extra: None,
        metadata: None,
    }
}

fn img_extras() -> ImageExtras {
    ImageExtras {
        vendor_job: Default::default(),
        size: None,
        resolution: None,
        aspect_ratio: Some("1:1".to_string()),
        quality: None,
        style: None,
        steps: None,
        guidance_scale: None,
        strength: None,
        response_format: "url".to_string(),
        edit: None,
        views: Vec::new(),
        extra: None,
        output_format: None,
        background: None,
        expand: None,
        layout: None,
        mask_prompt: None,
        preserve_unmasked: None,
        feather_px: None,
        palette: None,
        directions: None,
    }
}

fn vid_extras() -> VideoExtras {
    VideoExtras {
        duration_seconds: 5.0,
        aspect_ratio: Some("16:9".to_string()),
        resolution: None,
        fps: None,
        extra: None,
        camera: None,
        audio: None,
        r#loop: None,
        source: None,
        direction: None,
        time_range: None,
        replace: None,
    }
}

fn empty_mat() -> MaterializedRequest {
    MaterializedRequest { refs: vec![] }
}

fn api_key_cfg(key: &str) -> ProviderInstanceConfig {
    let mut cfg = ProviderInstanceConfig::default();
    cfg.credentials.api_key = Some(key.to_string());
    cfg
}

fn keypair_cfg(key_id: &str, key_secret: &str, region: Option<&str>) -> ProviderInstanceConfig {
    let mut cfg = ProviderInstanceConfig::default();
    cfg.credentials.key_id = Some(key_id.to_string());
    cfg.credentials.key_secret = Some(key_secret.to_string());
    cfg.credentials.region = region.map(|s| s.to_string());
    cfg
}

/// Poll a submitted video job to a terminal state (≤ ~6 min) and return the URL.
async fn drive_video(provider: &dyn VideoProvider, handle: VideoGenerationHandle) -> Option<String> {
    for _ in 0..72 {
        tokio::time::sleep(Duration::from_secs(5)).await;
        match provider.poll_status(&handle).await {
            Ok(p) if p.status == GenerationStatus::Completed => return p.video_url,
            Ok(p) if p.status == GenerationStatus::Failed => {
                panic!("video generation failed: {:?}", p.error)
            }
            Ok(_) => continue,
            Err(e) => panic!("poll_status error: {e}"),
        }
    }
    panic!("video generation did not complete within timeout")
}

macro_rules! skip_if_missing {
    ($($var:expr),+) => {{
        load_env();
        let mut missing = vec![];
        $( if env($var).is_none() { missing.push($var); } )+
        if !missing.is_empty() {
            eprintln!("skip: missing env {:?}", missing);
            return;
        }
    }};
}

// ─── Image providers ──────────────────────────────────────────────────────

#[tokio::test]
#[ignore = "live: set GOOGLE_API_KEY"]
async fn live_google_image() {
    skip_if_missing!("GOOGLE_API_KEY");
    let mut p = litegen::providers::image::google::GoogleProvider::new();
    p.configure(api_key_cfg(&env("GOOGLE_API_KEY").unwrap()));
    let out = p
        .generate(&schema("google/gemini-2.5-flash-image"), &base("a red apple on a table", "google/gemini-2.5-flash-image"), &img_extras(), &empty_mat())
        .await
        .expect("google image");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set LUMA_API_KEY"]
async fn live_luma_photon_image() {
    skip_if_missing!("LUMA_API_KEY");
    let mut p = litegen::providers::image::luma::LumaImageProvider::new();
    p.configure(api_key_cfg(&env("LUMA_API_KEY").unwrap()));
    let out = p.generate(&schema("luma/photon-1"), &base("a serene lake", "luma/photon-1"), &img_extras(), &empty_mat()).await.expect("luma photon");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set RUNWAY_API_KEY"]
async fn live_runway_image() {
    skip_if_missing!("RUNWAY_API_KEY");
    let mut p = litegen::providers::image::runway::RunwayImageProvider::new();
    p.configure(api_key_cfg(&env("RUNWAY_API_KEY").unwrap()));
    let out = p.generate(&schema("runway/gen4_image"), &base("a neon city", "runway/gen4_image"), &img_extras(), &empty_mat()).await.expect("runway image");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set BFL_API_KEY"]
async fn live_bfl_image() {
    skip_if_missing!("BFL_API_KEY");
    let mut p = litegen::providers::image::bfl::BflProvider::new();
    p.configure(api_key_cfg(&env("BFL_API_KEY").unwrap()));
    let out = p.generate(&schema("bfl/flux-pro-1.1"), &base("a cyberpunk fox", "bfl/flux-pro-1.1"), &img_extras(), &empty_mat()).await.expect("bfl");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set IDEOGRAM_API_KEY"]
async fn live_ideogram_image() {
    skip_if_missing!("IDEOGRAM_API_KEY");
    let mut p = litegen::providers::image::ideogram::IdeogramProvider::new();
    p.configure(api_key_cfg(&env("IDEOGRAM_API_KEY").unwrap()));
    let out =
        p.generate(&schema("ideogram/ideogram-v3"), &base("a vintage poster", "ideogram/ideogram-v3"), &img_extras(), &empty_mat()).await.expect("ideogram");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set RECRAFT_API_TOKEN"]
async fn live_recraft_image() {
    skip_if_missing!("RECRAFT_API_TOKEN");
    let mut p = litegen::providers::image::recraft::RecraftProvider::new();
    p.configure(api_key_cfg(&env("RECRAFT_API_TOKEN").unwrap()));
    let out = p.generate(&schema("recraft/recraftv3"), &base("a robot mascot", "recraft/recraftv3"), &img_extras(), &empty_mat()).await.expect("recraft");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set MINIMAX_API_KEY"]
async fn live_minimax_image() {
    skip_if_missing!("MINIMAX_API_KEY");
    let mut p = litegen::providers::image::minimax::MiniMaxImageProvider::new();
    p.configure(api_key_cfg(&env("MINIMAX_API_KEY").unwrap()));
    let out = p.generate(&schema("minimax/image-01"), &base("a koi pond", "minimax/image-01"), &img_extras(), &empty_mat()).await.expect("minimax");
    assert!(!out.data.is_empty());
}

/// H3-Image's cheapest image: 1K, $0.0218.
#[tokio::test]
#[ignore = "live: set MINIMAX_API_KEY"]
async fn live_minimax_h3_image() {
    skip_if_missing!("MINIMAX_API_KEY");
    let mut p = litegen::providers::image::minimax::MiniMaxImageProvider::new();
    p.configure(api_key_cfg(&env("MINIMAX_API_KEY").unwrap()));
    let extras = ImageExtras { resolution: Some("1K".to_string()), ..img_extras() };
    let out = p
        .generate(&schema("minimax/MiniMax-H3-Image"), &base("a koi pond", "minimax/MiniMax-H3-Image"), &extras, &empty_mat())
        .await
        .expect("minimax h3 image");
    assert!(!out.data.is_empty());
}

/// Vidu Q2 at 1080p, from text: $0.03.
#[tokio::test]
#[ignore = "live: set VIDU_API_KEY"]
async fn live_vidu_image() {
    skip_if_missing!("VIDU_API_KEY");
    let mut p = litegen::providers::image::vidu::ViduImageProvider::new();
    p.configure(api_key_cfg(&env("VIDU_API_KEY").unwrap()));
    let out =
        p.generate(&schema("vidu/image-viduq2"), &base("a lantern festival", "vidu/image-viduq2"), &img_extras(), &empty_mat()).await.expect("vidu image");
    assert!(!out.data.is_empty());
}

/// What a row quotes for a request, in xAI's unit ("one US dollar equals
/// 10,000,000,000 ticks"): xAI's answers say what it charged in the same.
/// @see <https://docs.grok.com/openapi.json> (MediaUsage, 2026-12-23)
fn xai_quote(id: &str, mut request: serde_json::Value, roles: &[&str]) -> serde_json::Value {
    use litegen::capabilities::pricing::{unit_price_usd, PriceFacts};
    request["model"] = id.into();
    request["prompt"] = "x".into();
    request["reference_images"] = roles.iter().map(|role| serde_json::json!({ "type": "url", "value": "https://x/a.png", "role": role })).collect();
    let base: BaseGenerationRequest = serde_json::from_value(request.clone()).unwrap();
    let m = schema(id);
    let usd = unit_price_usd(&m, &PriceFacts::new(&m, &base, &request));
    serde_json::json!((usd * 1e10).round() as i64)
}

/// A drawn picture for each `(role, time_s)`.
fn xai_images(images: &[(&str, Option<f64>)]) -> MaterializedRequest {
    use base64::Engine;
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    let refs = images
        .iter()
        .enumerate()
        .map(|(i, (role, time_s))| {
            let png = litegen::providers::image::visual_mock::generate_visual_image_png(&format!("picture {i}"));
            let form = MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(png));
            MaterializedRef { role: role.to_string(), form, time_s: *time_s }
        })
        .collect();
    MaterializedRequest { refs }
}

/// The key, asked about for free; then each image model at 1K from text, from
/// one image and from two. Image 1.0's three cost $0.066 and 2.0's $0.15.
#[tokio::test]
#[ignore = "live: set XAI_API_KEY"]
async fn live_xai_images() {
    skip_if_missing!("XAI_API_KEY");
    let mut p = litegen::providers::image::xai::XaiImageProvider::new();
    p.configure(api_key_cfg(&env("XAI_API_KEY").unwrap()));
    let key = p.check_key().await;
    assert_eq!(key.verdict, litegen::providers::key_check::KeyVerdict::Accepted, "{}", key.message);
    for id in ["xai/grok-imagine-image", "xai/grok-imagine-image-2.0"] {
        for count in 0..=2 {
            // An edit of one image keeps its shape.
            let extras = ImageExtras { aspect_ratio: (count != 1).then(|| "1:1".to_string()), ..img_extras() };
            let out = p
                .generate(&schema(id), &base("a paper boat on a pond", id), &extras, &xai_images(&vec![("init", None); count]))
                .await
                .unwrap_or_else(|e| panic!("{id} from {count} images: {e:?}"));
            assert!(!out.data.is_empty() && out.content_type.starts_with("image/"), "{id} from {count} images: {}", out.content_type);
            assert_eq!(out.metadata["xai_usage"]["cost_in_usd_ticks"], xai_quote(id, serde_json::json!({}), &vec!["init"; count]), "{id} from {count} images");
        }
    }
}

/// Alibaba's key, with its region and workspace where they are set.
fn alibaba_cfg() -> ProviderInstanceConfig {
    let mut credential = serde_json::json!({ "api_key": env("DASHSCOPE_API_KEY").unwrap() });
    for (field, var) in [("region", "DASHSCOPE_REGION"), ("workspace_id", "DASHSCOPE_WORKSPACE")] {
        if let Some(value) = env(var) {
            credential[field] = value.into();
        }
    }
    ProviderInstanceConfig::default().with_credentials(litegen::providers::ProviderCredentials::from_json(&credential))
}

/// The key, asked about for free; then one image from each of Alibaba's image
/// APIs, at the size litegen asked for: Qwen-Image 2.1 Turbo and Z-Image from
/// text, Qwen-Image 3.0 from two images at 2K, and Wan 2.7 as a task. $0.097 in all.
#[tokio::test]
#[ignore = "live: set DASHSCOPE_API_KEY"]
async fn live_alibaba_images() {
    skip_if_missing!("DASHSCOPE_API_KEY");
    let mut p = litegen::providers::image::alibaba::AlibabaImageProvider::new();
    p.configure(alibaba_cfg());
    let key = p.check_key().await;
    assert_eq!(key.verdict, litegen::providers::key_check::KeyVerdict::Accepted, "{}", key.message);
    for (id, ratio, tier, count, size) in [
        ("alibaba/qwen-image-2.1-turbo", "16:9", "1K", 0, (1360, 768)),
        ("alibaba/z-image-turbo", "2:3", "1K", 0, (832, 1248)),
        ("alibaba/qwen-image-3.0", "1:1", "2K", 2, (2048, 2048)),
        ("alibaba/wan2.7-image", "4:3", "1K", 0, (1168, 880)),
    ] {
        let extras = ImageExtras { aspect_ratio: Some(ratio.into()), resolution: Some(tier.into()), ..img_extras() };
        let out = p
            .generate(&schema(id), &base("a paper boat on a pond", id), &extras, &xai_images(&vec![("init", None); count]))
            .await
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        let made = image::load_from_memory(&out.data).unwrap_or_else(|e| panic!("{id}, {}: {e}", out.content_type));
        // Wan's "may differ slightly from the specified pixel values".
        let off = made.width().abs_diff(size.0).max(made.height().abs_diff(size.1));
        assert!(off <= 16, "{id} {ratio} {tier}: {}x{}, not {size:?}", made.width(), made.height());
        assert!(!out.metadata.contains_key("revised_prompt"), "{id}: the prompt went as written");
    }
}

/// What fal resells, run as jobs on its queue, as cheap as it comes: Z-Image
/// Turbo from text ($0.005) and inside a mask ($0.01), Nano Banana Lite
/// ($0.0421), Pixelcut's expand ($0.02) and Nano Banana 3's cutout ($0.0632).
/// $0.14 in all. The mask's half also says which color Z-Image edits, which
/// its schema doesn't.
#[tokio::test]
#[ignore = "live: set FAL_KEY"]
async fn live_fal_resold_images() {
    use base64::Engine;
    use litegen::proxy::materializer::MaterializedRefForm;
    skip_if_missing!("FAL_KEY");
    let mut p = litegen::providers::image::fal::FalProvider::new();
    p.configure(ProviderInstanceConfig { api_key: env("FAL_KEY").unwrap(), ..Default::default() });
    let key = p.check_key().await;
    assert_eq!(key.verdict, litegen::providers::key_check::KeyVerdict::Accepted, "{}", key.message);
    let png = |mask: image::GrayImage| {
        let mut bytes = Vec::new();
        mask.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    };
    let plain = || ImageExtras { aspect_ratio: None, ..img_extras() };
    // The left half white, which is to change, and the right half black, which is to stay.
    let mut masked = xai_images(&[("init", None), ("mask", None)]);
    let half = png(image::GrayImage::from_fn(512, 512, |x, _| image::Luma([if x < 256 { 255 } else { 0 }])));
    masked.refs[1].form = MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(half));
    let sides = litegen::types::Expand { left: 64, top: 0, right: 64, bottom: 0 };
    let mut made = Vec::new();
    for (id, prompt, extras, images) in [
        ("fal/z-image-turbo", "a paper boat on a pond", ImageExtras { size: Some("768x1024".into()), ..plain() }, empty_mat()),
        ("fal/z-image-turbo", "a basket of red apples", plain(), masked),
        ("fal/nano-banana-lite", "a paper boat on a pond", img_extras(), empty_mat()),
        ("fal/pixelcut-expand", "", ImageExtras { expand: Some(sides), ..plain() }, xai_images(&[("init", None)])),
    ] {
        let out = p.generate(&schema(id), &base(prompt, id), &extras, &images).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
        made.push(image::load_from_memory(&out.data).unwrap_or_else(|e| panic!("{id}, {}: {e}", out.content_type)).to_rgb8());
    }
    let sizes: Vec<(u32, u32)> = made.iter().map(|m| m.dimensions()).collect();
    assert_eq!((sizes[0], sizes[1], sizes[3]), ((768, 1024), (1024, 1024), (640, 512)), "{sizes:?}");
    assert_eq!(sizes[2].0, sizes[2].1, "1:1: {sizes:?}");

    let picture = litegen::providers::image::visual_mock::generate_visual_image_png("picture 0");
    let before = image::load_from_memory(&picture).unwrap().to_rgb8();
    let after = image::imageops::resize(&made[1], 512, 512, image::imageops::FilterType::Triangle);
    let change = |from: u32| {
        let near = |x: u32, y: u32| before.get_pixel(x, y).0.iter().zip(after.get_pixel(x, y).0).map(|(a, b)| f64::from(a.abs_diff(b))).sum::<f64>();
        (0..512).flat_map(|y| (from..from + 256).map(move |x| (x, y))).map(|(x, y)| near(x, y)).sum::<f64>() / (512.0 * 256.0 * 3.0)
    };
    assert!(change(0) > 2.0 * change(256), "white changed by {:.1}, black by {:.1}", change(0), change(256));

    let id = "fal/nano-banana-3-segment";
    let prompts = vec![litegen::types::SegmentationPrompt::Text { text: "the larger circle".into() }];
    let input =
        litegen::providers::SegmentationInput { image: picture.into(), content_type: "image/png".into(), width: 512, height: 512, prompts, max_masks: 1 };
    let masks = p.segment(&schema(id), &input).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
    let mask = image::load_from_memory(&masks.first().expect("one mask").bytes).unwrap().to_luma8();
    let selected = mask.pixels().filter(|p| p[0] >= 128).count() as f64 / f64::from(mask.width() * mask.height());
    assert!(selected > 0.005 && selected < 0.6, "the circle is {selected} of the mask");
}

#[tokio::test]
#[ignore = "live: set BYTEDANCE_API_KEY"]
async fn live_bytedance_seedream_image() {
    skip_if_missing!("BYTEDANCE_API_KEY");
    let mut p = litegen::providers::image::bytedance::ByteDanceImageProvider::new();
    p.configure(api_key_cfg(&env("BYTEDANCE_API_KEY").unwrap()));
    let out = p
        .generate(&schema("bytedance/seedream-4-0-250828"), &base("an ornate map", "bytedance/seedream-4-0-250828"), &img_extras(), &empty_mat())
        .await
        .expect("seedream");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set LEONARDO_API_KEY"]
async fn live_leonardo_image() {
    skip_if_missing!("LEONARDO_API_KEY");
    let mut p = litegen::providers::image::leonardo::LeonardoImageProvider::new();
    p.configure(api_key_cfg(&env("LEONARDO_API_KEY").unwrap()));
    let out = p
        .generate(&schema("leonardo/diffusion-xl"), &base("an enchanted forest", "leonardo/diffusion-xl"), &img_extras(), &empty_mat())
        .await
        .expect("leonardo");
    assert!(!out.data.is_empty());
}

#[tokio::test]
#[ignore = "live: set KLING_API_KEY"]
async fn live_kling_image() {
    skip_if_missing!("KLING_API_KEY");
    let mut p = litegen::providers::image::kling::KlingImageProvider::new();
    p.configure(api_key_cfg(&env("KLING_API_KEY").unwrap()));
    let out = p.generate(&schema("kling/kling-v2-1"), &base("a jade dragon", "kling/kling-v2-1"), &img_extras(), &empty_mat()).await.expect("kling image");
    assert!(!out.data.is_empty());
}

/// Kling's current image design (`POST /image-generation/<model>`, `GET
/// /tasks`), which Image 2.1 above does not use.
#[tokio::test]
#[ignore = "live: set KLING_API_KEY"]
async fn live_kling_image_on_the_current_design() {
    skip_if_missing!("KLING_API_KEY");
    let mut p = litegen::providers::image::kling::KlingImageProvider::new();
    p.configure(api_key_cfg(&env("KLING_API_KEY").unwrap()));
    let out =
        p.generate(&schema("kling/kling-v3-omni"), &base("a jade dragon", "kling/kling-v3-omni"), &img_extras(), &empty_mat()).await.expect("kling image");
    assert!(!out.data.is_empty());
}

/// Tencent's own model, answered at once (1K, $0.0225), and a resold one that
/// is polled (2K, $0.0599).
#[tokio::test]
#[ignore = "live: set TOKENHUB_API_KEY"]
async fn live_tokenhub_images() {
    skip_if_missing!("TOKENHUB_API_KEY");
    let mut p = litegen::providers::image::tokenhub::TokenHubImageProvider::new();
    p.configure(api_key_cfg(&env("TOKENHUB_API_KEY").unwrap()));
    for (id, tier) in [("tokenhub/hy-image-v3.5", "1K"), ("tokenhub/kling-image-v4", "2K")] {
        let extras = ImageExtras { resolution: Some(tier.to_string()), ..img_extras() };
        let out = p.generate(&schema(id), &base("a tranquil zen garden", id), &extras, &empty_mat()).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert!(!out.data.is_empty(), "{id}");
    }
}

// ─── Video providers ──────────────────────────────────────────────────────

#[tokio::test]
#[ignore = "live: set LUMA_API_KEY"]
async fn live_luma_video() {
    skip_if_missing!("LUMA_API_KEY");
    let mut p = litegen::providers::video::luma::LumaProvider::new();
    p.configure(api_key_cfg(&env("LUMA_API_KEY").unwrap()));
    let h = p.generate(&schema("luma/ray-2"), &base("a sunset over the ocean", "luma/ray-2"), &vid_extras(), &empty_mat()).await.expect("luma submit");
    assert!(drive_video(&p, h).await.is_some());
}

#[tokio::test]
#[ignore = "live: set MINIMAX_API_KEY"]
async fn live_minimax_video() {
    skip_if_missing!("MINIMAX_API_KEY");
    let mut p = litegen::providers::video::minimax::MiniMaxVideoProvider::new();
    p.configure(api_key_cfg(&env("MINIMAX_API_KEY").unwrap()));
    // Hailuo makes 6 or 10 s.
    let extras = VideoExtras { duration_seconds: 6.0, ..vid_extras() };
    let h = p
        .generate(&schema("minimax/MiniMax-Hailuo-02"), &base("a drone shot over a canyon", "minimax/MiniMax-Hailuo-02"), &extras, &empty_mat())
        .await
        .expect("minimax submit");
    assert!(drive_video(&p, h).await.is_some());
}

/// The cheapest H3 clip: 4 s at 480P on the NC variant, $0.088.
#[tokio::test]
#[ignore = "live: set MINIMAX_API_KEY"]
async fn live_minimax_h3_video() {
    skip_if_missing!("MINIMAX_API_KEY");
    let mut p = litegen::providers::video::minimax::MiniMaxVideoProvider::new();
    p.configure(api_key_cfg(&env("MINIMAX_API_KEY").unwrap()));
    let extras = VideoExtras { duration_seconds: 4.0, resolution: Some("480P".to_string()), audio: Some(false), ..vid_extras() };
    let h = p
        .generate(&schema("minimax/MiniMax-H3-NC"), &base("a paper boat drifts across a pond", "minimax/MiniMax-H3-NC"), &extras, &empty_mat())
        .await
        .expect("h3 submit");
    assert!(drive_video(&p, h).await.is_some());
}

/// A draft, BFL's cheapest clip: 5 s at $0.06 a second.
#[tokio::test]
#[ignore = "live: set BFL_API_KEY"]
async fn live_bfl_video() {
    skip_if_missing!("BFL_API_KEY");
    let mut p = litegen::providers::video::bfl::BflVideoProvider::new();
    p.configure(api_key_cfg(&env("BFL_API_KEY").unwrap()));
    let mut extras = vid_extras();
    extras.extra = Some(serde_json::json!({ "draft": true }));
    let h =
        p.generate(&schema("bfl/flux-3-video"), &base("a fox running through dawn mist", "bfl/flux-3-video"), &extras, &empty_mat()).await.expect("bfl submit");
    assert!(drive_video(&p, h).await.is_some());
}

#[tokio::test]
#[ignore = "live: set VIDU_API_KEY"]
async fn live_vidu_video() {
    skip_if_missing!("VIDU_API_KEY");
    let mut p = litegen::providers::video::vidu::ViduProvider::new();
    p.configure(api_key_cfg(&env("VIDU_API_KEY").unwrap()));
    let h = p.generate(&schema("vidu/viduq1"), &base("a hummingbird in slow motion", "vidu/viduq1"), &vid_extras(), &empty_mat()).await.expect("vidu submit");
    assert!(drive_video(&p, h).await.is_some());
}

/// One short clip a mode, at 480p: Lite from text and from a frame, 1.0 from
/// two references, and 1.5 with three frames pinned and with a voice. $0.374 in
/// all. Each link is fetched without the key, as litegen and a caller would.
#[tokio::test]
#[ignore = "live: set XAI_API_KEY"]
async fn live_xai_videos() {
    skip_if_missing!("XAI_API_KEY");
    let mut p = litegen::providers::video::xai::XaiVideoProvider::new();
    p.configure(api_key_cfg(&env("XAI_API_KEY").unwrap()));
    let voice = serde_json::json!({ "reference_audios": [{ "voice_id": "eve" }] });
    for (id, seconds, images, extra) in [
        ("xai/grok-imagine-video-1.5-lite", 1, vec![], None),
        ("xai/grok-imagine-video-1.5-lite", 1, vec![("first_frame", None)], None),
        ("xai/grok-imagine-video", 1, vec![("reference", None), ("reference", None)], None),
        ("xai/grok-imagine-video-1.5", 2, vec![("first_frame", None), ("keyframe", Some(1.0)), ("last_frame", None)], None),
        ("xai/grok-imagine-video-1.5", 1, vec![], Some(voice)),
    ] {
        let what = format!("{id}, {seconds} s, {images:?}, {extra:?}");
        // The clip takes a first frame's shape.
        let ratio = (images.first() != Some(&("first_frame", None))).then(|| "16:9".to_string());
        let extras = VideoExtras { duration_seconds: f64::from(seconds), aspect_ratio: ratio, extra, ..vid_extras() };
        let handle = p
            .generate(&schema(id), &base("a paper boat drifts across a pond", id), &extras, &xai_images(&images))
            .await
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let mut polls = 0;
        let done = loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let poll = p.poll_status(&handle).await.unwrap_or_else(|e| panic!("{what}: {e:?}"));
            polls += 1;
            assert!(polls < 120, "{what}: still {:?} after ten minutes", poll.status);
            if poll.status.is_terminal() {
                break poll;
            }
        };
        assert_eq!(done.status, GenerationStatus::Completed, "{what}: {:?}", done.error);
        let roles: Vec<&str> = images.iter().map(|(role, _)| *role).collect();
        let quote = xai_quote(id, serde_json::json!({ "duration_seconds": seconds }), &roles);
        assert_eq!(done.metadata["xai_usage"]["cost_in_usd_ticks"], quote, "{what}");
        let clip = reqwest::get(done.video_url.expect("a link")).await.expect("the link answers");
        let kind = clip.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        assert!(clip.status().is_success() && kind.starts_with("video/"), "{what}: HTTP {}, {kind}", clip.status());
    }
}

/// Each family's shortest clip at its lowest resolution: HappyHorse from text and
/// from a frame, Wan 3.0 from two references, Wan 2.7 from two frames, and HappyWan
/// from its last frame where the key's workspace is named. $0.82 in all, $0.72
/// without HappyWan. Each link is fetched without the key, as litegen and a
/// caller would.
#[tokio::test]
#[ignore = "live: set DASHSCOPE_API_KEY"]
async fn live_alibaba_videos() {
    skip_if_missing!("DASHSCOPE_API_KEY");
    let mut p = litegen::providers::video::alibaba::AlibabaVideoProvider::new();
    p.configure(alibaba_cfg());
    let mut clips = vec![
        ("alibaba/happyhorse-1.1", 3, "480P", vec![]),
        ("alibaba/happyhorse-1.1", 3, "480P", vec!["first_frame"]),
        ("alibaba/wan3.0-video", 2, "480P", vec!["reference", "reference"]),
        ("alibaba/wan2.7-video", 2, "720P", vec!["first_frame", "last_frame"]),
    ];
    match env("DASHSCOPE_WORKSPACE") {
        Some(_) => clips.push(("alibaba/happywan", 2, "480P", vec!["last_frame"])),
        None => eprintln!("skip: alibaba/happywan needs DASHSCOPE_WORKSPACE"),
    }
    for (id, seconds, resolution, roles) in clips {
        let what = format!("{id}, {seconds} s, {roles:?}");
        let images: Vec<(&str, Option<f64>)> = roles.iter().map(|role| (*role, None)).collect();
        let extras = VideoExtras { duration_seconds: f64::from(seconds), resolution: Some(resolution.into()), ..vid_extras() };
        let handle = p
            .generate(&schema(id), &base("a paper boat drifts across a pond", id), &extras, &xai_images(&images))
            .await
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let link = drive_video(&p, handle).await.unwrap_or_else(|| panic!("{what}: no link"));
        let clip = reqwest::get(link).await.expect("the link answers");
        let kind = clip.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        assert!(clip.status().is_success() && kind.starts_with("video/"), "{what}: HTTP {}, {kind}", clip.status());
    }
}

/// The edits and extensions billed by the clip they are given: each vendor's
/// cheapest, for every vendor whose key is set, on the clip `LITEGEN_LIVE_CLIP`
/// names. For a 4 s clip at 480p, as `ffmpeg -f lavfi -i
/// testsrc2=size=854x480:rate=24 -t 4 -pix_fmt yuv420p clip.mp4` makes: xAI
/// $0.24 and $0.14, fal $0.12 and $0.40, BFL $0.12, Alibaba $0.40 and $0.30. xAI
/// says what it charged, which also answers what its pages don't: whether an extension
/// bills the source's own seconds as video made.
#[tokio::test]
#[ignore = "live: set LITEGEN_LIVE_CLIP, and any of XAI_API_KEY, FAL_KEY, BFL_API_KEY, DASHSCOPE_API_KEY with DASHSCOPE_WORKSPACE"]
async fn live_clip_edits_and_extensions() {
    use litegen::api::middleware::validator::{validate_video, video_extras};
    use litegen::providers::video::{alibaba::AlibabaVideoProvider, bfl::BflVideoProvider, fal::FalVideoProvider, xai::XaiVideoProvider};
    use serde_json::json;
    skip_if_missing!("LITEGEN_LIVE_CLIP");
    let bytes = std::fs::read(env("LITEGEN_LIVE_CLIP").unwrap()).expect("the clip");
    let media = litegen::proxy::video_probe::measure(&bytes).expect("a clip a price can be read from");
    let source = litegen::providers::VideoSource {
        bytes: bytes.into(),
        content_type: "video/mp4".into(),
        duration_s: media.duration_s.unwrap(),
        fps: media.fps,
        width: media.width,
        height: media.height,
    };
    let mut asked: Vec<(Box<dyn VideoProvider>, &str, serde_json::Value)> = Vec::new();
    let configured = |mut p: Box<dyn VideoProvider>, cfg: ProviderInstanceConfig| {
        p.configure(cfg);
        p
    };
    if let Some(key) = env("XAI_API_KEY") {
        for (id, fields) in [("xai/grok-imagine-edit-video", json!({})), ("xai/grok-imagine-extend-video", json!({ "duration_seconds": 2 }))] {
            asked.push((configured(Box::new(XaiVideoProvider::new()), api_key_cfg(&key)), id, fields));
        }
    }
    if let Some(key) = env("FAL_KEY") {
        for (id, fields) in
            [("fal/flux-3-edit-video", json!({})), ("fal/ltx-2.3-retake-video", json!({ "time_range": { "start_s": 1, "end_s": 3 }, "replace": "video" }))]
        {
            asked.push((configured(Box::new(FalVideoProvider::new()), api_key_cfg(&key)), id, fields));
        }
    }
    if let Some(key) = env("BFL_API_KEY") {
        asked.push((configured(Box::new(BflVideoProvider::new()), api_key_cfg(&key)), "bfl/flux-3-edit-video", json!({})));
    }
    if env("DASHSCOPE_API_KEY").is_some() && env("DASHSCOPE_WORKSPACE").is_some() {
        for (id, fields) in [
            ("alibaba/happywan-edit-video", json!({ "resolution": "480P" })),
            ("alibaba/happywan-extend-video", json!({ "resolution": "480P", "duration_seconds": 2 })),
        ] {
            asked.push((configured(Box::new(AlibabaVideoProvider::new()), alibaba_cfg()), id, fields));
        }
    }
    for (p, id, fields) in asked {
        let m = schema(id);
        let mut request = json!({ "model": id, "prompt": "make it a rainy night", "source_video": { "type": "url", "value": "https://cdn.example/clip.mp4", "format": "mp4" } });
        request.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        let request = validate_video(&m, serde_json::from_value(request).unwrap()).unwrap_or_else(|e| panic!("{id}: {e:?}")).request;
        let extras = video_extras(&m, &request, Some(source.clone()));
        let quote = litegen::capabilities::pricing::request_price_usd(&m, &request.base, &serde_json::to_value(&extras).unwrap());
        let handle = p.generate(&m, &request.base, &extras, &empty_mat()).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
        let mut polls = 0;
        let done = loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let poll = p.poll_status(&handle).await.unwrap_or_else(|e| panic!("{id}: {e:?}"));
            polls += 1;
            assert!(polls < 120, "{id}: still {:?} after ten minutes", poll.status);
            if poll.status.is_terminal() {
                break poll;
            }
        };
        assert_eq!(done.status, GenerationStatus::Completed, "{id}: {:?}", done.error);
        if id.starts_with("xai/") {
            assert_eq!(done.metadata["xai_usage"]["cost_in_usd_ticks"], json!((quote * 1e10).round() as i64), "{id}: quoted ${quote}");
        }
        let made = reqwest::get(done.video_url.expect("a link")).await.expect("the link answers").bytes().await.expect("the clip");
        let seconds = litegen::proxy::video_probe::probe(&made).duration_s.expect("a clip litegen can read");
        println!("{id}: quoted ${quote:.4} for {} s given; {seconds} s came back", source.duration_s);
    }
}

#[tokio::test]
#[ignore = "live: set PIXVERSE_API_KEY"]
async fn live_pixverse_video() {
    skip_if_missing!("PIXVERSE_API_KEY");
    let mut p = litegen::providers::video::pixverse::PixverseProvider::new();
    p.configure(api_key_cfg(&env("PIXVERSE_API_KEY").unwrap()));
    let h =
        p.generate(&schema("pixverse/v4.5"), &base("a paper airplane gliding", "pixverse/v4.5"), &vid_extras(), &empty_mat()).await.expect("pixverse submit");
    assert!(drive_video(&p, h).await.is_some());
}

/// V7 through Fusion with two uploaded references: 3 s at 480p, 24 credits ($0.11).
#[tokio::test]
#[ignore = "live: set PIXVERSE_API_KEY"]
async fn live_pixverse_v7_references() {
    use litegen::proxy::materializer::{MaterializedRef, MaterializedRefForm};
    skip_if_missing!("PIXVERSE_API_KEY");
    let mut p = litegen::providers::video::pixverse::PixverseProvider::new();
    p.configure(api_key_cfg(&env("PIXVERSE_API_KEY").unwrap()));
    let refs = ["a red kite", "a stone tower"]
        .iter()
        .map(|name| MaterializedRef {
            role: "reference".to_string(),
            form: MaterializedRefForm::MultipartField {
                field_name: "image".to_string(),
                bytes: litegen::providers::image::visual_mock::generate_visual_image_png(name).into(),
                content_type: "image/png".to_string(),
            },
            time_s: None,
        })
        .collect();
    let extras = VideoExtras { duration_seconds: 3.0, resolution: Some("480p".to_string()), ..vid_extras() };
    let h = p
        .generate(&schema("pixverse/v7"), &base("the kite from image 1 circles the tower from image 2", "pixverse/v7"), &extras, &MaterializedRequest { refs })
        .await
        .expect("pixverse v7 submit");
    assert!(drive_video(&p, h).await.is_some());
}

#[tokio::test]
#[ignore = "live: set BYTEDANCE_API_KEY"]
async fn live_bytedance_seedance_video() {
    skip_if_missing!("BYTEDANCE_API_KEY");
    let mut p = litegen::providers::video::bytedance::ByteDanceVideoProvider::new();
    p.configure(api_key_cfg(&env("BYTEDANCE_API_KEY").unwrap()));
    let h = p
        .generate(
            &schema("bytedance/doubao-seedance-1-0-pro-250528"),
            &base("a timelapse of city traffic", "bytedance/doubao-seedance-1-0-pro-250528"),
            &vid_extras(),
            &empty_mat(),
        )
        .await
        .expect("seedance submit");
    assert!(drive_video(&p, h).await.is_some());
}

#[tokio::test]
#[ignore = "live: set KLING_API_KEY"]
async fn live_kling_video() {
    skip_if_missing!("KLING_API_KEY");
    let mut p = litegen::providers::video::kling::KlingVideoProvider::new();
    p.configure(api_key_cfg(&env("KLING_API_KEY").unwrap()));
    let h = p
        .generate(&schema("kling/video-kling-v2-6"), &base("a phoenix rising", "kling/video-kling-v2-6"), &vid_extras(), &empty_mat())
        .await
        .expect("kling submit");
    assert!(drive_video(&p, h).await.is_some());
}

/// `POST /omni-video/<model>`, the only endpoint of Kling 3.0 Omni and O1.
#[tokio::test]
#[ignore = "live: set KLING_API_KEY"]
async fn live_kling_omni_video() {
    skip_if_missing!("KLING_API_KEY");
    let mut p = litegen::providers::video::kling::KlingVideoProvider::new();
    p.configure(api_key_cfg(&env("KLING_API_KEY").unwrap()));
    let h = p
        .generate(&schema("kling/video-kling-o1"), &base("a phoenix rising", "kling/video-kling-o1"), &vid_extras(), &empty_mat())
        .await
        .expect("kling submit");
    assert!(drive_video(&p, h).await.is_some());
}

/// The cheapest H3 clip there is: 4 s of H3 Lite at 480P, $0.096. TokenHub
/// answers its polls with one `task` object.
#[tokio::test]
#[ignore = "live: set TOKENHUB_API_KEY"]
async fn live_tokenhub_video() {
    skip_if_missing!("TOKENHUB_API_KEY");
    let mut p = litegen::providers::video::tokenhub::TokenHubVideoProvider::new();
    p.configure(api_key_cfg(&env("TOKENHUB_API_KEY").unwrap()));
    let id = "tokenhub/minimax-video-h3-lite";
    let extras = VideoExtras { duration_seconds: 4.0, resolution: Some("480P".to_string()), ..vid_extras() };
    let h = p.generate(&schema(id), &base("a paper boat drifts across a pond", id), &extras, &empty_mat()).await.expect("tokenhub submit");
    assert!(drive_video(&p, h).await.is_some());
}

#[tokio::test]
#[ignore = "live: set TENCENT_SECRET_ID + TENCENT_SECRET_KEY"]
async fn live_hunyuan_video() {
    skip_if_missing!("TENCENT_SECRET_ID", "TENCENT_SECRET_KEY");
    let region = env("TENCENT_REGION").unwrap_or_else(|| "ap-guangzhou".to_string());
    let mut p = litegen::providers::video::hunyuan::HunyuanVideoProvider::new();
    p.configure(keypair_cfg(&env("TENCENT_SECRET_ID").unwrap(), &env("TENCENT_SECRET_KEY").unwrap(), Some(&region)));
    let h = p
        .generate(&schema("hunyuan/hunyuan-video"), &base("a calligraphy brush coming alive", "hunyuan/hunyuan-video"), &vid_extras(), &empty_mat())
        .await
        .expect("hunyuan submit");
    assert!(drive_video(&p, h).await.is_some());
}
