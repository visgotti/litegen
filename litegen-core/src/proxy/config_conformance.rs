//! Every adapter honors the operator's provider config
//! (docs/superpowers/specs/2026-11-03-provider-config-design.md): each
//! catalog row's generation, or the operation it is on a clip, a mesh or an
//! image, goes to one mock vendor (`api_base`), and every
//! request it makes there carries the operator's `extra_headers` and the
//! adapter's auth, and names the model the operator mapped the row to.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::capabilities::{MediaType, ModelSchema, ModelTask, ParamSpec, RefProviderFormat};
use crate::providers::Made;
use crate::providers::{
    AnimationClip, ImageExtras, Model3dExtras, ProviderCredentials, ProviderError, ProviderInstanceConfig, SegmentationInput, SourceInput, VideoExtras,
    VideoSource,
};
use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};
use crate::proxy::registry::{build_image_provider, build_model3d_provider, build_video_provider, IMAGE_PROVIDERS, MODEL3D_PROVIDERS, VIDEO_PROVIDERS};
use crate::types::BaseGenerationRequest;

const HEADER: &str = "x-litegen-conformance";
const MAPPED: &str = "litegen-mapped-model";
/// A reference image the mock vendor serves, for adapters that fetch one.
const REF_PATH: &str = "/conformance/ref.png";
/// Where the mock vendor has adapters upload a reference (a presigned
/// storage URL): not the vendor's API, so it never gets `extra_headers`.
const UPLOAD_PATH: &str = "/conformance/upload";
/// The smallest valid PNG (1×1, transparent).
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06,
    0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01,
    0x7a, 0x5e, 0xab, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

use crate::providers::NO_MODEL_ID;

fn catalog() -> crate::capabilities::CapabilityRegistry {
    crate::capabilities::CapabilityRegistry::shipped()
}

fn config(server: &MockServer, model_id: &str) -> ProviderInstanceConfig {
    config_at(&server.uri(), model_id)
}

/// [`config`], for a vendor at `base`.
fn config_at(base: &str, model_id: &str) -> ProviderInstanceConfig {
    let credentials = ProviderCredentials {
        api_key: Some("conformance-key".into()),
        key_id: Some("AKIDCONFORMANCE".into()),
        key_secret: Some("conformance-secret".into()),
        region: Some("us-east-1".into()),
        // Bedrock video writes its output to the operator's bucket.
        extra: [("s3_output_uri".to_string(), "s3://conformance/out/".to_string())].into_iter().collect(),
        ..Default::default()
    };
    ProviderInstanceConfig {
        api_key: "conformance-key".into(),
        api_base: Some(base.to_string()),
        extra_headers: [(HEADER.to_string(), "yes".to_string())].into_iter().collect(),
        model_mapping: [(model_id.to_string(), MAPPED.to_string())].into_iter().collect(),
        options: Some(json!({ "platform_api_base": base, "sync_api_base": base })),
        credentials,
        ..Default::default()
    }
}

/// The refs a row's required roles need, in the form its vendor takes.
fn refs(row: &ModelSchema, server: &MockServer) -> MaterializedRequest {
    refs_at(row, &server.uri())
}

/// [`refs`], for a vendor at `base`.
fn refs_at(row: &ModelSchema, base: &str) -> MaterializedRequest {
    let mut refs = Vec::new();
    if let Some(spec) = &row.ref_inputs {
        let c = &row.capabilities;
        let text_mode = match row.media_type {
            MediaType::Image => c.text_to_image,
            MediaType::Video => c.text_to_video,
            _ => c.text_to_3d,
        };
        let mut roles: Vec<(&String, u32)> = spec.roles.iter().filter(|(_, r)| r.required).map(|(k, r)| (k, r.min_count.max(1))).collect();
        // A row with no text mode needs its start image even where the role
        // isn't required (it also takes other roles).
        if roles.is_empty() && !text_mode {
            if let Some((role, _)) = spec.roles.iter().find(|(k, _)| *k == "first_frame").or_else(|| spec.roles.iter().find(|(k, _)| *k == "init")) {
                roles.push((role, 1));
            }
        }
        roles.sort_by(|a, b| a.0.cmp(b.0));
        let form = |role: &str| match &spec.provider_format {
            RefProviderFormat::Url => MaterializedRefForm::Url(format!("{base}{REF_PATH}")),
            RefProviderFormat::Base64 => MaterializedRefForm::Base64(base64_png()),
            RefProviderFormat::Multipart(m) => MaterializedRefForm::MultipartField {
                field_name: m.field_map.get(role).cloned().unwrap_or_else(|| role.to_string()),
                bytes: bytes::Bytes::from_static(PNG),
                content_type: "image/png".into(),
            },
        };
        for (role, count) in roles {
            for i in 0..count {
                // Keyframes a second apart, the first where the clip starts.
                let time_s = (role == "keyframe").then_some(f64::from(i));
                refs.push(MaterializedRef { role: role.clone(), form: form(role), time_s });
            }
        }
        // An edit row with no text mode whose mask is optional (a region can
        // stand in for it) is sent one: fal's fill and erase refuse a request
        // without `mask_url`.
        if !text_mode && c.inpainting && spec.roles.get("mask").is_some_and(|m| !m.required) {
            refs.push(MaterializedRef { role: "mask".into(), form: form("mask"), time_s: None });
        }
    }
    MaterializedRequest { refs }
}

fn base64_png() -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(PNG)
}

fn base(row: &ModelSchema) -> BaseGenerationRequest {
    let prompt = if row.prompt.max_length == Some(0) { "" } else { "a lighthouse at dusk" };
    serde_json::from_value(json!({ "prompt": prompt, "model": row.id })).unwrap()
}

/// What a row's own params need for a request to be made at all: an
/// outpainting row's `expand` (one that adds nothing is refused), and the
/// style Recraft's V4 Styles "**always** require", as a `style_id`.
fn image_extras(row: &ModelSchema) -> ImageExtras {
    ImageExtras {
        vendor_job: Default::default(),
        size: None,
        resolution: None,
        aspect_ratio: None,
        quality: None,
        style: None,
        steps: None,
        guidance_scale: None,
        strength: None,
        response_format: "b64_json".to_string(),
        edit: None,
        views: Vec::new(),
        output_format: None,
        background: None,
        extra: row.id.starts_with("recraft/recraftv4_styles").then(|| json!({ "style_id": "conformance-style" })),
        expand: row.params.contains_key("expand").then_some(crate::types::Expand { left: 64, ..Default::default() }),
        layout: None,
        mask_prompt: None,
        preserve_unmasked: None,
        feather_px: None,
        palette: None,
        directions: None,
    }
}

/// With the clip an operation works on, the way an extension grows it, the
/// window a retake makes again, and the shape a reframe gives it (any the row
/// takes: others take one too).
fn video_extras(row: &ModelSchema) -> VideoExtras {
    let shape = match row.params.get("aspect_ratio") {
        Some(ParamSpec::AspectRatio(ratio)) if row.params.contains_key("source_video") => ratio.allowed.first().cloned(),
        _ => None,
    };
    let clip = || VideoSource {
        bytes: b"MP4".to_vec().into(),
        content_type: "video/mp4".into(),
        duration_s: 5.0,
        fps: Some(24.0),
        width: Some(1280),
        height: Some(720),
    };
    VideoExtras {
        duration_seconds: crate::api::middleware::validator::resolve_duration_seconds(row, None),
        aspect_ratio: shape,
        resolution: None,
        fps: None,
        extra: None,
        camera: None,
        audio: None,
        r#loop: None,
        source: row.params.contains_key("source_video").then(clip),
        direction: row.string_default("direction").map(str::to_string),
        time_range: row.params.contains_key("time_range").then_some(crate::types::TimeRange { start_s: 1.0, end_s: 3.0 }),
        replace: None,
    }
}

/// With the mesh an operation works on, the caller's own but for an animation,
/// which Tripo and Meshy make only of a rig of theirs, and the clip it asks.
fn model3d_extras(row: &ModelSchema) -> Model3dExtras {
    let mesh = || SourceInput {
        bytes: crate::providers::model3d::glb::generate_cube_glb("a knight").into(),
        format: "glb".into(),
        sha256: "00".into(),
        facts: crate::proxy::model3d_source::SourceFacts { triangles: 12, skinned: row.task == ModelTask::Animate, textured: true },
        vendor_task_id: (row.task == ModelTask::Animate).then(|| "rig-1".to_string()),
        vendor_key: Default::default(),
        front: None,
        joint_naming: None,
        delivered: Default::default(),
    };
    let clips = match row.params.get("animations") {
        Some(ParamSpec::AnimationList(list)) => list.presets.iter().take(1).map(|p| p.id.clone()).collect(),
        _ => Vec::new(),
    };
    Model3dExtras {
        source: row.params.contains_key("source_model").then(mesh),
        animations: clips
            .into_iter()
            .map(|id| AnimationClip { name: "walk".into(), preset: Some(id), prompt: None, duration_s: None, in_place: None, loop_requested: None })
            .collect(),
        ..Model3dExtras::for_formats(&["glb"])
    }
}

/// A segmentation of [`PNG`], which its row runs in place of a generation.
fn segmentation() -> SegmentationInput {
    SegmentationInput {
        image: bytes::Bytes::from_static(PNG),
        content_type: "image/png".into(),
        width: 1,
        height: 1,
        prompts: vec![crate::types::SegmentationPrompt::Text { text: "the lighthouse".into() }],
        max_masks: 1,
    }
}

/// Ask `row`'s adapter, configured by `cfg`, for what the row makes.
async fn submit(row: &ModelSchema, cfg: &ProviderInstanceConfig, refs: &MaterializedRequest) -> Result<(), ProviderError> {
    let (base, vendor) = (base(row), row.provider.as_str());
    match row.media_type {
        MediaType::Image => {
            let p = build_image_provider(vendor, cfg).unwrap();
            if row.task == ModelTask::Segment {
                return p.segment(row, &segmentation()).await.map(drop);
            }
            p.generate(row, &base, &image_extras(row), refs).await.map(drop)
        }
        MediaType::Video => uploading_video_provider(vendor, cfg).unwrap().generate(row, &base, &video_extras(row), refs).await.map(drop),
        MediaType::Model3d => build_model3d_provider(vendor, cfg).unwrap().generate(row, &base, &model3d_extras(row), refs).await.map(drop),
    }
}

/// [`build_video_provider`], except that Leonardo may upload its start frame,
/// and Alibaba the clip it works on, to the mock's loopback [`UPLOAD_PATH`]:
/// their guard refuses an upload URL that isn't a public address (SEC-LEONARDO,
/// pinned by their own tests), which would stop those rows before the create
/// this harness checks.
fn uploading_video_provider(name: &str, cfg: &ProviderInstanceConfig) -> Option<Box<dyn crate::providers::VideoProvider>> {
    use crate::providers::VideoProvider;
    if name == "alibaba" {
        let mut p = crate::providers::video::alibaba::AlibabaVideoProvider::new();
        p.configure(cfg.clone());
        p.studio.public_uploads_only = false;
        p.studio.uploads = reqwest::Client::new();
        return Some(Box::new(p));
    }
    if name == "leonardo" {
        let mut p = crate::providers::video::leonardo::LeonardoVideoProvider::new();
        p.configure(cfg.clone());
        p.public_assets_only = false;
        return Some(Box::new(p));
    }
    build_video_provider(name, cfg)
}

/// Alibaba's answer to a clip it is asked to store: the form to fill in, and
/// where to send it.
fn alibabas_form(base: &str) -> serde_json::Value {
    json!({ "data": {
        "upload_host": format!("{base}{UPLOAD_PATH}"), "upload_dir": "clips", "max_file_size_mb": 100, "policy": "p", "signature": "s",
        "oss_access_key_id": "k", "x_oss_object_acl": "private", "x_oss_forbid_overwrite": "true",
    } })
}

/// What one row's generation sent the mock vendor.
struct Sent {
    row: String,
    provider: String,
    media_type: MediaType,
    requests: Vec<wiremock::Request>,
    /// The adapter's answer, for the report.
    outcome: String,
}

/// Run `row`'s generation against a fresh mock vendor that answers every
/// call 503, and keep what reached it (the reference image excepted).
async fn send(row: &ModelSchema) -> Sent {
    send_answering(row, ResponseTemplate::new(503).set_body_json(json!({ "error": "conformance" }))).await
}

/// [`send`], with the vendor's API answering every call with `answer`.
async fn send_answering(row: &ModelSchema, answer: ResponseTemplate) -> Sent {
    send_configured(row, answer, config_at).await
}

/// [`send_answering`], through an adapter configured by `configured` (its
/// vendor's base, and the row's id).
async fn send_configured(row: &ModelSchema, answer: ResponseTemplate, configured: fn(&str, &str) -> ProviderInstanceConfig) -> Sent {
    send_with(row, answer, configured, |base| refs_at(row, base)).await
}

/// [`send_configured`], with the images `refs` makes for a vendor at its base.
async fn send_with(
    row: &ModelSchema,
    answer: ResponseTemplate,
    configured: fn(&str, &str) -> ProviderInstanceConfig,
    refs: impl FnOnce(&str) -> MaterializedRequest,
) -> Sent {
    // A row refused before any call does no I/O, so nothing here yields. A
    // long run of them (the rows of an adapter still being written) spends
    // tokio's coop budget, and wiremock's `Drop` then waits forever, as
    // `every_resumable_image_job_is_read_by_poll_job` explains: each row
    // starts with a fresh one (2026-12-23).
    tokio::task::yield_now().await;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(REF_PATH))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(PNG))
        .mount(&server)
        .await;
    // Leonardo uploads a reference first: its API hands out a presigned URL.
    Mock::given(method("POST"))
        .and(path("/init-image"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "uploadInitImage": { "id": "init-1", "url": format!("{}{UPLOAD_PATH}", server.uri()), "fields": "{\"key\":\"k\"}" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path(UPLOAD_PATH)).respond_with(ResponseTemplate::new(204)).mount(&server).await;
    Mock::given(method("GET")).and(path("/uploads")).respond_with(ResponseTemplate::new(200).set_body_json(alibabas_form(&server.uri()))).mount(&server).await;
    // PixVerse names an image by the id its upload answers, Tripo an image or a
    // mesh by a token.
    Mock::given(method("POST"))
        .and(path("/openapi/v2/image/upload"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "ErrCode": 0, "Resp": { "img_id": 1 } })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "code": 0, "data": { "file_token": "file-1" } })))
        .mount(&server)
        .await;
    Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&server).await;
    let cfg = configured(&server.uri(), &row.id);
    let answered = tokio::time::timeout(Duration::from_secs(20), submit(row, &cfg, &refs(&server.uri()))).await;
    let outcome = format!("{:?}", answered.map(|r| r.err()));
    let requests = server.received_requests().await.unwrap_or_default().into_iter().filter(|r| r.url.path() != REF_PATH).collect();
    Sent { row: row.id.clone(), provider: row.provider.clone(), media_type: row.media_type, requests, outcome }
}

/// Every catalog row of every adapter but the mocks, generations and
/// operations alike.
fn rows() -> Vec<ModelSchema> {
    let mut rows: Vec<ModelSchema> = catalog()
        .all()
        .filter(|r| r.provider != "mock")
        .filter(|r| {
            let names = match r.media_type {
                MediaType::Image => IMAGE_PROVIDERS,
                MediaType::Video => VIDEO_PROVIDERS,
                MediaType::Model3d => MODEL3D_PROVIDERS,
            };
            names.contains(&r.provider.as_str())
        })
        .cloned()
        .collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

/// The rows an image adapter makes with `generate`: a segmentation is a call of
/// its own.
fn image_rows() -> Vec<ModelSchema> {
    rows().into_iter().filter(|r| r.media_type == MediaType::Image && r.task != ModelTask::Segment).collect()
}

async fn sent_by_every_row() -> Vec<Sent> {
    let mut all = Vec::new();
    for row in rows() {
        all.push(send(&row).await);
    }
    all
}

fn has_auth(r: &wiremock::Request) -> bool {
    ["authorization", "x-key", "x-api-key", "api-key", "x-goog-api-key"].iter().any(|h| r.headers.contains_key(*h))
        || r.url.query_pairs().any(|(k, _)| k == "key")
}

#[tokio::test]
async fn every_adapter_sends_extra_headers_and_auth_to_its_api() {
    let sent = sent_by_every_row().await;
    let mut problems = Vec::new();
    let mut reached = std::collections::BTreeSet::new();
    for s in &sent {
        if s.requests.is_empty() {
            problems.push(format!("{}: no request reached the configured api_base ({})", s.row, s.outcome));
            continue;
        }
        reached.insert((s.media_type.as_str(), s.provider.as_str()));
        for r in &s.requests {
            if r.url.path() == UPLOAD_PATH {
                if r.headers.contains_key(HEADER) {
                    problems.push(format!("{}: the upload to presigned storage carries {HEADER}", s.row));
                }
                continue;
            }
            if r.headers.get(HEADER).map(|v| v.as_bytes()) != Some(b"yes".as_slice()) {
                problems.push(format!("{}: {} {} has no {HEADER}", s.row, r.method, r.url.path()));
            }
            if !has_auth(r) {
                problems.push(format!("{}: {} {} has no auth", s.row, r.method, r.url.path()));
            }
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    let built = [(MediaType::Image, IMAGE_PROVIDERS), (MediaType::Video, VIDEO_PROVIDERS), (MediaType::Model3d, MODEL3D_PROVIDERS)];
    let built = built.into_iter().flat_map(|(family, names)| names.iter().map(move |name| (family.as_str(), *name)));
    let unasked: Vec<_> = built.filter(|(family, name)| *name != "mock" && !reached.contains(&(*family, *name))).collect();
    assert!(unasked.is_empty(), "adapters no row ran: {unasked:?}");
    let operations = catalog().all().filter(|r| r.provider != "mock" && r.task != ModelTask::Generate).count();
    assert!(operations > 50 && sent.len() > 600, "{} rows ran, {operations} of them operations", sent.len());
}

#[tokio::test]
async fn every_adapter_sends_the_mapped_model_id() {
    let sent = sent_by_every_row().await;
    let exempt: HashMap<&str, &str> = NO_MODEL_ID.iter().copied().collect();
    let mut problems = Vec::new();
    for s in &sent {
        if exempt.contains_key(s.provider.as_str()) || exempt.contains_key(s.row.as_str()) || s.requests.is_empty() {
            continue;
        }
        let named = s.requests.iter().any(|r| r.url.as_str().contains(MAPPED) || String::from_utf8_lossy(&r.body).contains(MAPPED));
        if !named {
            let first = &s.requests[0];
            problems.push(format!("{}: no request names {MAPPED} (first: {} {})", s.row, first.method, first.url));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// Adapter sources, outside their `#[cfg(test)]` modules.
fn adapter_sources() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/providers");
    let mut out = Vec::new();
    for family in ["image", "video", "model3d"] {
        let mut files: Vec<_> = std::fs::read_dir(root.join(family)).unwrap().flatten().map(|e| e.path()).collect();
        files.retain(|p| p.is_file() && p.extension().is_some_and(|e| e == "rs"));
        files.sort();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            let shipped = text.split("#[cfg(test)]").next().unwrap_or_default().to_string();
            out.push((format!("{family}/{}", f.file_name().unwrap().to_string_lossy()), shipped));
        }
    }
    out
}

/// Whether `source` puts the `Authorization` header on a request itself, however the call is laid out.
fn writes_its_own_auth(source: &str) -> bool {
    let source: String = source.split_whitespace().collect();
    source.contains(".header(\"Authorization\"") || source.contains(".bearer_auth(")
}

#[test]
fn an_auth_header_written_by_hand_is_found_in_any_layout() {
    for by_hand in [
        "c.get(u).header(\"Authorization\", k)",
        "c.get(u)\n    .header(\n        \"Authorization\",\n        format!(\"Key {k}\"),\n    )",
        "c.get(u).bearer_auth(k)",
    ] {
        assert!(writes_its_own_auth(by_hand), "{by_hand}");
    }
    assert!(!writes_its_own_auth("c.get(u)\n    .header(\n        \"Accept\",\n        \"Authorization\",\n    )"));
}

#[test]
fn no_adapter_writes_its_own_auth_header() {
    let offenders: Vec<String> = adapter_sources().into_iter().filter(|(_, src)| writes_its_own_auth(src)).map(|(name, _)| name).collect();
    assert!(offenders.is_empty(), "auth written by hand instead of AuthSpec + auth::apply: {offenders:?}");
}

/// What a request does at its vendor: its method and path, and Tencent's
/// action, since every Tencent call is `POST /`.
fn operation(r: &wiremock::Request) -> String {
    let action = r.headers.get("x-tc-action").and_then(|v| v.to_str().ok()).unwrap_or_default();
    format!("{} {} {action}", r.method, r.url.path()).trim_end().to_string()
}

/// The settings `row`'s provider may be given beside its key.
fn settings_of(row: &ModelSchema) -> Vec<String> {
    let entry = crate::proxy::registry::provider_catalog().into_iter().find(|p| p.name == row.provider);
    entry.map(|p| p.settings.into_iter().map(|f| f.key).collect()).unwrap_or_default()
}

/// A row that can't run on the key alone says what it needs beside it
/// (`needs_setting`), and any other runs: what the listing, the quote and the
/// generation go by. Behind them each adapter refuses such a call itself,
/// before its vendor is asked, as a provider that isn't set up.
#[tokio::test]
async fn a_row_says_which_setting_its_adapter_asks_for() {
    /// A key with nothing beside it. `api_base` stays: it leads to the mock.
    fn key_alone(base: &str, model_id: &str) -> ProviderInstanceConfig {
        let mut cfg = config_at(base, model_id);
        cfg.credentials.extra.clear();
        cfg
    }
    let mut problems = Vec::new();
    let mut needing = 0;
    for row in rows().into_iter().filter(|r| !settings_of(r).is_empty()) {
        let says = row.needs_setting.clone();
        let mut sent = send_configured(&row, ResponseTemplate::new(503), key_alone).await;
        // A workspace names Alibaba's host, so behind an `api_base` nobody asks
        // for one. Without it the row's own refusal is what keeps this call
        // from leaving the machine, so only a row that has one is asked.
        if says.as_deref() == Some("workspace_id") {
            let direct = ProviderInstanceConfig { api_base: None, ..key_alone("http://127.0.0.1:9", &row.id) };
            let refused = submit(&row, &direct, &refs_at(&row, "http://127.0.0.1:9")).await;
            sent = Sent { requests: Vec::new(), outcome: format!("{:?}", refused.err()), ..sent };
        }
        match (sent.requests.is_empty(), says) {
            (true, Some(setting)) if sent.outcome.contains("NotConfigured") && sent.outcome.contains(&setting) => needing += 1,
            (true, says) => problems.push(format!("{}: nothing was sent, and the row says it needs {says:?}: {}", row.id, sent.outcome)),
            (false, Some(setting)) => problems.push(format!("{}: sent without {setting}, which the row says it needs", row.id)),
            (false, None) => {}
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert_eq!(needing, 7, "Luma Ray 2 on Bedrock and Alibaba's six HappyWan rows");
}

/// Every provider's key check (`providers::key_check`), whichever of its
/// adapters is asked, is one request to its configured `api_base`, with its
/// auth and the operator's `extra_headers`. It is none of the operations its
/// adapters generate with, so a check can't start a job. A 401 refuses the
/// key.
#[tokio::test]
async fn every_provider_checks_its_key_with_one_request_that_generates_nothing() {
    use std::collections::{BTreeMap, BTreeSet};
    let mut generates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for s in sent_by_every_row().await {
        generates.entry(s.provider).or_default().extend(s.requests.iter().map(operation));
    }
    let mut problems = Vec::new();
    let mut checked = BTreeSet::new();
    for (family, names) in [("image", IMAGE_PROVIDERS), ("video", VIDEO_PROVIDERS), ("3D", MODEL3D_PROVIDERS)] {
        for name in names.iter().copied().filter(|n| *n != "mock") {
            let server = MockServer::start().await;
            let refusal = ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": "no such key" } }));
            Mock::given(wiremock::matchers::any()).respond_with(refusal).mount(&server).await;
            let cfg = config(&server, name);
            let check = match family {
                "image" => build_image_provider(name, &cfg).unwrap().check_key().await,
                "video" => build_video_provider(name, &cfg).unwrap().check_key().await,
                _ => build_model3d_provider(name, &cfg).unwrap().check_key().await,
            };
            let mut wrong = |what: String| problems.push(format!("{name} ({family}): {what}"));
            let requests = server.received_requests().await.unwrap_or_default();
            if requests.len() != 1 {
                wrong(format!("{} requests reached the configured api_base, not one ({})", requests.len(), check.message));
            }
            for r in &requests {
                if r.headers.get(HEADER).map(|v| v.as_bytes()) != Some(b"yes".as_slice()) {
                    wrong(format!("{} has no {HEADER}", operation(r)));
                }
                if !has_auth(r) {
                    wrong(format!("{} has no auth", operation(r)));
                }
                if generates.get(name).is_some_and(|ops| ops.contains(&operation(r))) {
                    wrong(format!("{} is what it generates with", operation(r)));
                }
            }
            if check.verdict != crate::providers::KeyVerdict::Refused {
                wrong(format!("a 401 read as {:?}: {}", check.verdict, check.message));
            }
            checked.insert(name);
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(checked.iter().all(|n| generates.contains_key(*n)), "no generation to compare with: {checked:?} against {:?}", generates.keys());
}

/// One rule says what a vendor's lost answer means, for every adapter
/// (`providers::vendor_call`): a call an adapter sent by itself would need a
/// rule of its own. The exceptions reach no vendor's API: the hosts of result
/// files, and the storage a vendor names for an upload.
#[test]
fn no_adapter_sends_a_call_by_itself() {
    const NO_API: &[&str] = &["model3d/download.rs", "image/alibaba.rs", "image/leonardo.rs"];
    let offenders: Vec<String> =
        adapter_sources().into_iter().filter(|(name, src)| src.contains(".send()") && !NO_API.contains(&name.as_str())).map(|(name, _)| name).collect();
    assert!(offenders.is_empty(), "send it through vendor_call::send: {offenders:?}");
}

#[test]
fn result_downloads_never_use_the_api_client() {
    // A download through the API client would carry the operator's
    // extra_headers (and skip the public-address check) to a CDN.
    let offenders: Vec<String> = adapter_sources()
        .into_iter()
        .filter(|(_, src)| src.contains("self.client.get(url).send()") || src.contains("self.client.get(u).send()"))
        .map(|(name, _)| name)
        .collect();
    assert!(offenders.is_empty(), "result downloads through the API client: {offenders:?}");
}

/// A vendor's rate limit reaches the retry policy with the vendor's own wait
/// (docs/gateway-settings.md): every submit answered 429 with `Retry-After`
/// is `RateLimited` carrying it, so a retry waits at least that long.
#[tokio::test]
async fn every_submit_reads_a_429s_retry_after() {
    let mut problems = Vec::new();
    for row in rows() {
        let answer =
            ResponseTemplate::new(429).insert_header("retry-after", "7").set_body_json(json!({ "error": { "message": "slow down" }, "detail": "slow down" }));
        let sent = send_answering(&row, answer).await;
        if !(sent.outcome.contains("RateLimited") && sent.outcome.contains("retry_after_ms: 7000")) {
            problems.push(format!("{}: {}", sent.row, sent.outcome.chars().take(160).collect::<String>()));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// "a `408` or a `429` on a submit is retried"
/// (docs/provider-config.md), whichever image vendor answers it: the call was
/// turned away before anything ran.
#[tokio::test]
async fn every_image_submit_turned_away_by_a_408_may_be_sent_again() {
    let mut problems = Vec::new();
    let mut checked = 0;
    for row in rows().into_iter().filter(|r| r.media_type == MediaType::Image) {
        let answer = ResponseTemplate::new(408).set_body_string("<html>Request Timeout</html>");
        let sent = send_answering(&row, answer).await;
        checked += 1;
        if !sent.outcome.contains("retryable: true") {
            problems.push(format!("{}: {}", sent.row, sent.outcome.chars().take(160).collect::<String>()));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(checked > 100, "only {checked} rows were asked");
}

/// The files of a multipart request: each one's name, type and bytes.
async fn files_of(r: &wiremock::Request) -> Vec<(String, String, bytes::Bytes)> {
    use axum::extract::{FromRequest, Multipart};
    let mut files = Vec::new();
    let Some(kind) = r.headers.get("content-type") else { return files };
    let request = axum::http::Request::post("/").header("content-type", kind).body(axum::body::Body::from(r.body.clone())).unwrap();
    let Ok(mut form) = Multipart::from_request(request, &()).await else { return files };
    while let Some(field) = form.next_field().await.unwrap() {
        if let Some(name) = field.file_name().map(str::to_string) {
            let kind = field.content_type().unwrap_or("no type").to_string();
            files.push((name, kind, field.bytes().await.unwrap()));
        }
    }
    files
}

/// A vendor that takes its images as files gets each one typed and
/// named as the image it is, though the caller sent nothing but base64. It
/// went as `application/octet-stream`, which OpenAI's edits refuse ("Invalid
/// file 'image': unsupported mimetype ('application/octet-stream')") and
/// PixVerse rules out ("an image MIME type, not application/octet-stream").
///
/// Leonardo is left out: its upload names the image's type in two calls, and
/// goes to no loopback address (`image/leonardo.rs` has the tests of both).
/// @see <https://community.openai.com/t/1363591>
/// @see <https://docs.platform.pixverse.ai/upload-image-13016631e0.md> (2026-12-23)
#[tokio::test]
async fn every_image_sent_as_a_file_is_typed_and_named_as_the_image_it_is() {
    use crate::proxy::materializer::{sniff_image_mime, Materializer};
    use crate::types::{RefImageKind, ReferenceImage};
    use base64::Engine;
    let mut jpeg = Vec::new();
    image::GrayImage::new(64, 64).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
    let jpeg = base64::engine::general_purpose::STANDARD.encode(jpeg);
    let materializer = Materializer::new();
    let (mut wrong, mut without) = (std::collections::BTreeSet::new(), Vec::new());
    let mut checked = 0;
    for row in catalog().all().filter(|r| !matches!(r.provider.as_str(), "mock" | "leonardo")) {
        let Some(spec) = row.ref_inputs.as_ref().filter(|s| matches!(s.provider_format, RefProviderFormat::Multipart(_))) else { continue };
        // The images the row can't do without, or one where it needs none.
        let mut roles: Vec<(&str, u32)> = spec.roles.iter().filter(|(_, r)| r.required).map(|(role, r)| (role.as_str(), r.min_count.max(1))).collect();
        if roles.is_empty() {
            roles.extend(spec.default_role.as_deref().map(|role| (role, 1)));
        }
        let image = |role: &str, n: u32| ReferenceImage {
            kind: RefImageKind::Base64,
            value: jpeg.clone(),
            role: Some(role.to_string()),
            time_s: (role == "keyframe").then_some(f64::from(n) * 2.0),
        };
        let refs = roles.iter().flat_map(|(role, count)| (0..*count).map(move |n| image(role, n))).collect();
        let materialized = materializer.materialize(row, refs, &Default::default()).await.unwrap();
        let sent = send_with(row, ResponseTemplate::new(503), config_at, |_| materialized).await;
        let mut files = 0;
        for request in &sent.requests {
            for (name, kind, bytes) in files_of(request).await {
                files += 1;
                let is = sniff_image_mime(&bytes).unwrap_or("no image");
                if kind != is || !name.ends_with(&format!(".{}", crate::store::image_format(is))) {
                    wrong.insert(format!("{} {:?}: a file of {is} went as {kind}, `{name}`", row.provider, row.media_type));
                }
            }
        }
        if files == 0 {
            without.push(format!("{}: {}", row.id, sent.outcome.chars().take(160).collect::<String>()));
        }
        checked += 1;
    }
    assert!(without.is_empty(), "{} rows sent no file:\n{}", without.len(), without.join("\n"));
    assert!(wrong.is_empty(), "{}", wrong.into_iter().collect::<Vec<_>>().join("\n"));
    assert!(checked > 20, "only {checked} rows take files");
}

/// litegen's own limit (`vendor_timeout_seconds`, up to 3600 s) is
/// what ends an image call. An adapter whose client gave up sooner turned a
/// slow image into a transport error, billed by the vendor and refunded,
/// whatever its operator had allowed.
///
/// The clock is paused, so it jumps to whichever limit comes first. Tripo is
/// left out: its calls are an upload, a submit and polls, all answered at once,
/// and its views are waited for between them.
#[tokio::test(start_paused = true)]
async fn every_image_call_waits_as_long_as_litegen_lets_it() {
    // Takes every connection and never answers.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((sock, _)) = listener.accept().await {
            open.push(sock);
        }
    });
    let longest = Duration::from_secs(3599);
    let mut gave_up: std::collections::BTreeMap<String, String> = Default::default();
    let mut waited = 0;
    for row in rows().into_iter().filter(|r| r.media_type == MediaType::Image && r.provider != "tripo") {
        let (cfg, refs) = (config_at(&silent, &row.id), refs_at(&row, &silent));
        let started = tokio::time::Instant::now();
        match tokio::time::timeout(longest, submit(&row, &cfg, &refs)).await {
            Err(_) => waited += 1,
            Ok(answer) => {
                let e = answer.expect_err("nothing answers");
                gave_up.entry(row.provider.clone()).or_insert_with(|| format!("{} after {} s: {e}", row.id, started.elapsed().as_secs()));
            }
        }
    }
    let gave_up: Vec<String> = gave_up.into_values().collect();
    assert!(gave_up.is_empty(), "{} adapters gave up before litegen did:\n{}", gave_up.len(), gave_up.join("\n"));
    assert!(waited > 100, "only {waited} calls waited");
}

/// A redirect to another host isn't followed: the vendor's key
/// would go along in any header but `Authorization`, and so would the
/// operator's `extra_headers`.
#[tokio::test]
async fn no_call_follows_a_redirect_to_another_host() {
    let elsewhere = MockServer::start().await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200)).mount(&elsewhere).await;
    let mut asked = 0;
    for row in rows() {
        let away = ResponseTemplate::new(307).insert_header("location", format!("{}/{}", elsewhere.uri(), row.id).as_str());
        asked += usize::from(!send_answering(&row, away).await.requests.is_empty());
    }
    let followed: std::collections::BTreeSet<String> =
        elsewhere.received_requests().await.unwrap_or_default().iter().map(|r| r.url.path().trim_start_matches('/').to_string()).collect();
    assert!(followed.is_empty(), "{} rows followed it: {followed:?}", followed.len());
    assert!(asked > 200, "only {asked} rows were redirected");
}

// ─── One key for a job's whole life ──────────────────────────────

/// [`config_at`] with a pool of two keys, `a` and `b`, in place of its one:
/// for the adapters that send a key, and for those that sign with one.
fn pooled_at(base: &str, model_id: &str) -> ProviderInstanceConfig {
    let mut cfg = config_at(base, model_id);
    let named = |which: char| format!("conformance-pool-{which}");
    cfg.api_keys = ['a', 'b'].map(|which| crate::types::ApiKeyEntry { key: named(which), weight: 1, label: None }).into();
    cfg.credentials.api_keys = cfg.api_keys.clone();
    cfg.credentials.credential_sets = ['a', 'b']
        .map(|which| crate::types::CredentialEntry { key_id: named(which), key_secret: "secret".into(), region: None, weight: 1, label: None })
        .into();
    cfg.api_key.clear();
    (cfg.credentials.api_key, cfg.credentials.key_id, cfg.credentials.key_secret) = (None, None, None);
    cfg
}

/// Which of [`pooled_at`]'s keys these requests went out on: the key itself,
/// or its id in a signature. One that carries neither isn't the vendor's (a
/// reference fetched, a file put in presigned storage).
fn keys_of(requests: &[wiremock::Request]) -> std::collections::BTreeSet<char> {
    let sent = requests.iter().flat_map(|r| r.headers.values().filter_map(|v| v.to_str().ok()).chain([r.url.as_str()]));
    sent.filter_map(|v| v.split("conformance-pool-").nth(1)?.chars().next()).collect()
}

/// What a replica that has only the row of `row`'s job asks its vendor: how
/// the job is doing, and to stop it.
async fn asked_later(row: &ModelSchema) -> Vec<wiremock::Request> {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(503)).mount(&server).await;
    let cfg = pooled_at(&server.uri(), &row.id);
    let provider = row.provider.clone();
    match row.media_type {
        MediaType::Image => {
            let p = build_image_provider(&provider, &cfg).unwrap();
            if p.resumable(row) {
                let resume = (provider == "bfl").then(|| json!({ "polling_url": format!("{}/v1/get_result?id=t1", server.uri()) }));
                let _ = p.poll_job(&row.id, "t1", resume.as_ref()).await;
            }
        }
        MediaType::Video => {
            let p = build_video_provider(&provider, &cfg).unwrap();
            let job = crate::providers::VideoGenerationHandle { provider_job_id: job_id(row), provider, model: row.id.clone() };
            let _ = p.poll_status(&job).await;
            let _ = p.cancel(&job).await;
        }
        MediaType::Model3d => {
            let p = build_model3d_provider(&provider, &cfg).unwrap();
            let stage_context = Some(json!({ "endpoint": "fal-ai/trellis" }));
            let job = crate::providers::Model3dGenerationHandle { provider_job_id: "r1".into(), provider, model: row.id.clone(), stage_context };
            let _ = p.poll_status(&job).await;
            let _ = p.cancel(&job).await;
        }
    }
    server.received_requests().await.unwrap_or_default()
}

/// A pool's keys may be of several accounts, and a vendor knows a job, or a
/// file it was sent for one, on one of them. So whatever an adapter sends for
/// a job goes out on one key: the uploads and the submit, and, from another
/// instance of the adapter that knows only what the job's row records, the
/// polls and the cancel. It fails for an adapter that keeps a key of its own,
/// or takes one anywhere but from its pool.
#[tokio::test]
async fn whatever_an_adapter_sends_for_one_job_goes_out_on_one_key() {
    use crate::providers::JobKey;
    use std::collections::{BTreeMap, BTreeSet};
    let mut problems = Vec::new();
    let mut taken: BTreeMap<String, (usize, BTreeSet<char>)> = BTreeMap::new();
    let mut later = BTreeSet::new();
    for row in rows() {
        let job = JobKey::default();
        let sent = job.scope(send_configured(&row, ResponseTemplate::new(503), pooled_at)).await;
        let on = keys_of(&sent.requests);
        let (jobs, keys) = taken.entry(row.provider.clone()).or_default();
        *jobs += 1;
        keys.extend(&on);
        let Some(recorded) = job.fingerprint().filter(|_| on.len() == 1) else {
            problems.push(format!("{}: submitted on {on:?} ({})", row.id, sent.outcome));
            continue;
        };
        // One row of each poll loop.
        if !later.insert((row.media_type.as_str(), poll_family(&row))) {
            continue;
        }
        let asked = JobKey::recorded(Some(&recorded)).scope(asked_later(&row)).await;
        if !asked.is_empty() && keys_of(&asked) != on {
            problems.push(format!("{}: submitted on {on:?}, asked about on {:?}", row.id, keys_of(&asked)));
        }
        if asked.is_empty() && row.media_type != MediaType::Image {
            problems.push(format!("{}: nothing was asked about its job", row.id));
        }
    }
    for (provider, (jobs, keys)) in &taken {
        if *jobs > 1 && keys.len() != 2 {
            problems.push(format!("{provider}: {jobs} jobs, all on {keys:?}: its pool never turned"));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(taken.len() > 15 && later.len() > 30, "{} providers, {} poll loops", taken.len(), later.len());
}

/// The same of an image adapter that waits for its job inside the call: the
/// polls go out on the submit's key.
#[tokio::test]
async fn an_image_call_polls_its_job_on_the_key_that_submitted_it() {
    let mut seen = std::collections::BTreeSet::new();
    let picked: Vec<ModelSchema> = image_rows().into_iter().filter(|r| image_job_flow(r, "").is_some() && seen.insert(poll_family(r))).collect();
    let outcomes = futures::future::join_all(picked.into_iter().map(|row| async move {
        let server = MockServer::start().await;
        let (submitted, finished) = image_job_flow(&row, &server.uri()).unwrap();
        let materialized = refs(&row, &server);
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(finished)).with_priority(1).mount(&server).await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(submitted)).with_priority(2).mount(&server).await;
        let p = build_image_provider(&row.provider, &pooled_at(&server.uri(), &row.id)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let (base, extras) = (base(&row), image_extras(&row));
        let call = p.generate(&row, &base, &extras, &materialized);
        let _ = crate::providers::JobKey::default().scope(crate::providers::with_deadline(deadline, call)).await;
        let requests = server.received_requests().await.unwrap_or_default();
        let wrong = requests.len() < 2 || keys_of(&requests).len() != 1;
        Some(wrong.then(|| format!("{}: {} requests on {:?}", row.id, requests.len(), keys_of(&requests))))
    }))
    .await;
    let checked = outcomes.iter().filter(|o| o.is_some()).count();
    let problems: Vec<String> = outcomes.into_iter().flatten().flatten().collect();
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(checked >= 9, "only {checked} vendors ran");
}

// ─── Answers lost on the way ──────────────────────────

/// A vendor that takes every call and whose answer is then lost: the status
/// and the headers arrive, and the connection closes on half the body. The
/// free steps before a create (a reference fetched, an upload) it answers as a
/// working vendor does, so what is lost is the create's or the poll's own
/// answer. Handed back with how many answers it lost.
async fn losing_its_answers() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use crate::providers::vendor_call::{raw_ok, raw_vendor};
    let lost = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = lost.clone();
    let at = raw_vendor(move |head| {
        let json = |v: serde_json::Value| raw_ok("application/json", v.to_string().as_bytes());
        let own = head.lines().find_map(|line| line.strip_prefix("host: ")).unwrap_or_default();
        match head.split([' ', '?']).nth(1).unwrap_or("") {
            REF_PATH => raw_ok("image/png", PNG),
            // Leonardo's upload, in its two steps; Alibaba's, in as many;
            // PixVerse's; Tripo's.
            "/uploads" => json(alibabas_form(&format!("http://{own}"))),
            "/init-image" => json(json!({ "uploadInitImage": { "id": "init-1", "url": format!("http://{own}{UPLOAD_PATH}"), "fields": "{\"key\":\"k\"}" } })),
            UPLOAD_PATH => raw_ok("text/plain", b""),
            "/openapi/v2/image/upload" => json(json!({ "ErrCode": 0, "Resp": { "img_id": 1 } })),
            "/files" => json(json!({ "code": 0, "data": { "file_token": "file-1" } })),
            _ => {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 4096\r\n\r\n{\"id\": \"job-".to_vec()
            }
        }
    })
    .await;
    (at, lost)
}

/// A submit the vendor answered 2xx was taken, and will be billed, whatever
/// became of the answer: no adapter lets it be sent again.
#[tokio::test]
async fn no_submit_is_sent_again_once_its_answer_was_lost() {
    let mut problems = Vec::new();
    let mut checked = 0;
    for row in rows() {
        // A fresh coop budget for each row, as in `send_answering`.
        tokio::task::yield_now().await;
        let (at, lost) = losing_its_answers().await;
        let error = submit(&row, &config_at(&at, &row.id), &refs_at(&row, &at)).await.err();
        if lost.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            continue;
        }
        checked += 1;
        if !error.as_ref().is_some_and(|e| !e.is_retryable()) {
            problems.push(format!("{}: {error:?}", row.id));
        }
    }
    assert!(problems.is_empty(), "{} submits could be sent, and billed, twice:\n{}", problems.len(), problems.join("\n"));
    assert!(checked > 200, "only {checked} submits lost their answer");
}

/// A status answer that breaks off, or a gateway's page in its place, says
/// nothing about the job: every video and 3D poll asks again, and never ends a
/// job the vendor will finish and bill.
#[tokio::test]
async fn every_poll_asks_again_when_its_answer_says_nothing() {
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let page = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "text/html").set_body_string("<html>back in a minute</html>"))
        .mount(&page)
        .await;
    let all = catalog().all().filter(|r| r.provider != "mock").cloned().collect::<Vec<_>>();
    for row in all.into_iter().filter(|r| matches!(r.media_type, MediaType::Video | MediaType::Model3d)) {
        if !seen.insert((format!("{:?}", row.media_type), poll_family(&row))) {
            continue;
        }
        let (broken, _) = losing_its_answers().await;
        for (what, at) in [("an answer that broke off", broken), ("a web page", page.uri())] {
            let cfg = config_at(&at, &row.id);
            let got = match row.media_type {
                MediaType::Video => {
                    let h = crate::providers::VideoGenerationHandle { provider_job_id: job_id(&row), provider: row.provider.clone(), model: row.id.clone() };
                    build_video_provider(&row.provider, &cfg).unwrap().poll_status(&h).await.map(|r| format!("{:?} {:?}", r.status, r.error))
                }
                _ => {
                    let h = crate::providers::Model3dGenerationHandle {
                        provider_job_id: "r1".into(),
                        provider: row.provider.clone(),
                        model: row.id.clone(),
                        stage_context: Some(json!({ "endpoint": "fal-ai/trellis" })),
                    };
                    build_model3d_provider(&row.provider, &cfg).unwrap().poll_status(&h).await.map(|r| format!("{:?} {:?}", r.status, r.error))
                }
            };
            if !matches!(&got, Err(e) if e.is_retryable()) {
                problems.push(format!("{}, {what}: {got:?}", row.id));
            }
        }
    }
    assert!(problems.is_empty(), "{} polls would end a running job:\n{}", problems.len(), problems.join("\n"));
    assert!(seen.len() > 25, "only {} poll loops ran", seen.len());
}

/// The same of an image job, as the poller asks about it (`poll_job`).
#[tokio::test]
async fn every_late_image_is_asked_about_again_when_an_answer_says_nothing() {
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let page = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "text/html").set_body_string("<html>back in a minute</html>"))
        .mount(&page)
        .await;
    for row in image_rows().into_iter().filter(|r| job_answers(r, "").is_some()) {
        if !seen.insert(poll_family(&row)) {
            continue;
        }
        let (broken, _) = losing_its_answers().await;
        for (what, at) in [("an answer that broke off", broken), ("a web page", page.uri())] {
            let p = build_image_provider(&row.provider, &config_at(&at, &row.id)).unwrap();
            let resume = (row.provider == "bfl").then(|| json!({ "polling_url": format!("{at}/v1/get_result?id=t1") }));
            match p.poll_job(&row.id, "t1", resume.as_ref()).await {
                Ok(crate::providers::ImageJobPoll::Running) => {}
                Err(e) if e.is_retryable() => {}
                other => problems.push(format!("{}, {what}: {other:?}", row.id)),
            }
        }
    }
    assert!(problems.is_empty(), "{} polls would end a running job:\n{}", problems.len(), problems.join("\n"));
    assert!(seen.len() > 12, "only {} poll loops ran", seen.len());
}

// ─── Vendor job states (known-gaps: unknown states) ──────────────────────────

/// An undocumented state, as each vendor would spell one.
fn unknown_state(row: &ModelSchema) -> serde_json::Value {
    // PixVerse's status is a number, direct and resold on TokenHub.
    if row.provider == "pixverse" || row.id.starts_with("tokenhub/pixverse-") {
        json!(99)
    } else {
        json!("litegen_unknown_state")
    }
}

/// Whether a fal image row runs on fal's queue: the models other vendors make.
/// The rest are answered in the call.
fn fal_queued(row: &ModelSchema) -> bool {
    row.provider == "fal" && crate::providers::image::fal::FalProvider::queued(&row.id)
}

/// Whether an Ideogram image row runs as a job (`async`, or an endpoint that
/// is nothing else).
fn ideogram_job(row: &ModelSchema) -> bool {
    let jobs = ["ideogram/ideogram-4-5", "ideogram/ideogram-4-6", "ideogram/ideogram-vector-1", "ideogram/ideogram-3-replace-background"];
    jobs.iter().any(|p| row.id.starts_with(p))
}

/// Whether an Alibaba image row runs as a task: Wan's and Vidu's models. The rest
/// are answered in the call.
fn alibaba_task(row: &ModelSchema) -> bool {
    row.id.starts_with("alibaba/wan2.7-image") || row.id == "alibaba/vidu-image"
}

/// Each vendor's status answer with `state` where the job's state goes
/// (`uri` is the mock vendor, for answers that name a URL to poll), and the
/// states its docs say are still in progress. `None` for a vendor whose
/// answer has no state field.
fn state_answer(row: &ModelSchema, state: &serde_json::Value, uri: &str) -> Option<(serde_json::Value, Vec<serde_json::Value>)> {
    let s = |v: &[&str]| v.iter().map(|x| json!(x)).collect::<Vec<_>>();
    Some(match (row.media_type, row.provider.as_str()) {
        // @see https://www.volcengine.com/docs/82379/1521309 — "queued, running, cancelled, succeeded, failed, expired"
        (MediaType::Video, "bytedance") => (json!({ "status": state }), s(&["queued", "running"])),
        // fal's queue: IN_QUEUE | IN_PROGRESS | COMPLETED.
        (MediaType::Video | MediaType::Model3d, "fal") => (json!({ "status": state }), s(&["IN_QUEUE", "IN_PROGRESS"])),
        (MediaType::Image, "fal") if fal_queued(row) => (json!({ "request_id": "r1", "status": state }), s(&["IN_QUEUE", "IN_PROGRESS"])),
        // Tencent VCLM: WAIT | RUN | FAIL | DONE.
        (MediaType::Video, "hunyuan") => (json!({ "Response": { "Status": state } }), s(&["WAIT", "RUN"])),
        // Kling video, current design: GET /tasks → data[]: submitted | processing | succeeded | failed.
        // @see https://kling.ai/document-api/api/video/3-0-omni/text-to-video.md (2026-11-03)
        (MediaType::Video, "kling") => (json!({ "code": 0, "data": [{ "id": "conformance-job", "status": state }] }), s(&["submitted", "processing"])),
        // Kling images on the current design: GET /tasks → data[], as Kling video.
        // @see https://kling.ai/document-api/api/image/4-0/image-generation.md (2026-12-23)
        (MediaType::Image, "kling") if kling_image_on_tasks(row) => {
            (json!({ "code": 0, "data": [{ "id": "t1", "status": state }] }), s(&["submitted", "processing"]))
        }
        // Kling image, legacy design: submitted | processing | succeed | failed.
        (_, "kling") => (json!({ "code": 0, "data": { "task_id": "t1", "task_status": state } }), s(&["submitted", "processing"])),
        // Leonardo job_status: PENDING | COMPLETE | FAILED.
        (_, "leonardo") => (
            json!({ "sdGenerationJob": { "generationId": "g1" }, "motionVideoGenerationJob": { "generationId": "g1" }, "generations_by_pk": { "status": state } }),
            s(&["PENDING"]),
        ),
        // Luma state: queued | dreaming | completed | failed.
        (_, "luma") => (json!({ "id": "g1", "state": state }), s(&["queued", "dreaming"])),
        // MiniMax: V1 Preparing | Queueing | Processing | Success | Fail; V2 queued | running | succeeded | failed (| cancelled).
        (MediaType::Video, "minimax") => {
            // The adapter's own list, so a new H3 model needs no second edit here.
            let v2 = crate::providers::video::minimax::MiniMaxVideoProvider::is_v2(&row.id);
            let running = if v2 { s(&["queued", "running"]) } else { s(&["Preparing", "Queueing", "Processing"]) };
            (json!({ "status": state, "base_resp": { "status_code": 0 }, "task": { "status": state } }), running)
        }
        // PixVerse Resp.status: 1 completed | 5 processing | 7 moderation failed | 8 failed.
        (MediaType::Video, "pixverse") => (json!({ "ErrCode": 0, "Resp": { "status": state } }), vec![json!(5)]),
        // Runway: PENDING | THROTTLED | CANCELLED | RUNNING | FAILED | SUCCEEDED.
        (_, "runway") => (json!({ "id": "t1", "status": state }), s(&["PENDING", "THROTTLED", "RUNNING"])),
        // TokenHub's resold images: Kling task_status submitted | processing | succeed | failed;
        // Vidu state created | queueing | processing | success | failed.
        // Kling 4.0 and 4.0 Long: status submitted | processing | succeeded | failed, on the task
        // their submit names in data.id.
        // @see https://cloud.tencent.com/document/product/1823/138803 (2026-12-23)
        // @see https://cloud.tencent.com/document/product/1823/135746 (2026-11-04)
        (MediaType::Image, "tokenhub") if row.id.starts_with("tokenhub/kling-image-v4") => {
            (json!({ "code": 0, "data": { "id": "t1", "status": state } }), s(&["submitted", "processing"]))
        }
        (MediaType::Image, "tokenhub") if row.id.starts_with("tokenhub/kling-image-") => {
            (json!({ "code": 0, "data": { "task_id": "t1", "task_status": state } }), s(&["submitted", "processing"]))
        }
        (MediaType::Image, "tokenhub") if row.id.starts_with("tokenhub/vidu-image-") => {
            (json!({ "task_id": "t1", "state": state }), s(&["created", "queueing", "processing"]))
        }
        // Ideogram 4.5, 4.6, its vectors and its new backgrounds are jobs, polled as its videos are; the rest are
        // answered in the call.
        // @see https://developer.ideogram.ai/openapi/ideogram-api-v2.json (2026-12-23) — GET /v2/generations/{generation_id}
        (MediaType::Image, "ideogram") if ideogram_job(row) => (json!({ "generation_id": "gen_1", "status": state }), s(&["pending"])),
        // TokenHub's resold Kling: Kling's own envelope, data[]: processing | succeeded | failed
        // (submit answers "submitted").
        // @see https://cloud.tencent.com/document/product/1823/135742 (2026-11-04)
        (MediaType::Video, "tokenhub") if row.id.starts_with("tokenhub/kling-") => {
            (json!({ "code": 0, "data": [{ "id": "conformance-job", "status": state }] }), s(&["submitted", "processing"]))
        }
        // TokenHub's resold MiniMax: v2.3 flat ("Preparing / Queueing / Processing / Success / Fail"),
        // H3 task.status ("queued / running / succeeded / failed / cancelled").
        // @see https://cloud.tencent.com/document/product/1823/135737 (2026-12-23)
        (MediaType::Video, "tokenhub") if row.id.starts_with("tokenhub/minimax-video-v2.3") => {
            (json!({ "task_id": "conformance-job", "status": state, "base_resp": { "status_code": 0 } }), s(&["Preparing", "Queueing", "Processing"]))
        }
        (MediaType::Video, "tokenhub") if row.id.starts_with("tokenhub/minimax-video-h3") => {
            (json!({ "task": { "id": "conformance-job", "status": state } }), s(&["queued", "running"]))
        }
        // TokenHub's resold MAGI: status queued | processing | succeeded | failed | canceled.
        // @see https://cloud.tencent.com/document/product/1823/142075 (2026-12-23)
        (MediaType::Video, "tokenhub") if row.id == "tokenhub/magi-video-v2" => {
            (json!({ "id": "conformance-job", "status": state }), s(&["queued", "processing"]))
        }
        // TokenHub's resold Vidu: state created | queueing | processing | success | failed.
        // @see https://cloud.tencent.com/document/product/1823/135756 (2026-11-04)
        (MediaType::Video, "tokenhub") if row.id.starts_with("tokenhub/vidu-video-") => {
            (json!({ "task_id": "conformance-job", "state": state }), s(&["created", "queueing", "processing"]))
        }
        // TokenHub's resold PixVerse: Resp.status 1 success | 5 processing | 6 deleted | 7 moderated | 8 failed.
        // @see https://cloud.tencent.com/document/product/1823/135325 (2026-11-04)
        (MediaType::Video, "tokenhub") if row.id.starts_with("tokenhub/pixverse-") => (json!({ "ErrCode": 0, "Resp": { "status": state } }), vec![json!(5)]),
        // TokenHub video: queued | running | succeeded | failed.
        // @see https://cloud.tencent.com/document/product/1823/137202 (2026-11-04)
        (MediaType::Video, "tokenhub") => (json!({ "task_id": "conformance-job", "status": state }), s(&["queued", "running"])),
        // Vidu state: created | queueing | processing | success | failed, for its videos and its images.
        (_, "vidu") => (json!({ "task_id": "t1", "state": state }), s(&["created", "queueing", "processing"])),
        // Bedrock GetAsyncInvoke: InProgress | Completed | Failed.
        (MediaType::Video, "bedrock") => (json!({ "invocationArn": "arn:1", "status": state }), s(&["InProgress"])),
        // @see https://developer.ideogram.ai/openapi/ideogram-api-v2.json — GET /v2/generations/{generation_id}: "pending", "completed", "failed"
        (MediaType::Video, "ideogram") => (json!({ "generation_id": "gen_1", "status": state }), s(&["pending"])),
        // Replicate: starting | processing | succeeded | failed | canceled | aborted.
        (_, "replicate") => (json!({ "id": "p1", "status": state, "urls": { "get": format!("{uri}/v1/predictions/p1") } }), s(&["starting", "processing"])),
        // xAI: pending | done | failed | expired (its images are answered in the call).
        // @see https://docs.grok.com/developers/model-capabilities/video/generation.md (2026-12-23)
        (MediaType::Video, "xai") => (json!({ "request_id": "conformance-job", "status": state }), s(&["pending"])),
        // Alibaba's tasks, videos and images alike: PENDING | RUNNING | SUCCEEDED | FAILED | CANCELED | UNKNOWN.
        // @see https://www.alibabacloud.com/help/en/model-studio/manage-asynchronous-tasks (2026-12-23)
        (MediaType::Video, "alibaba") => (json!({ "output": { "task_id": "conformance-job", "task_status": state } }), s(&["PENDING", "RUNNING"])),
        (MediaType::Image, "alibaba") if alibaba_task(row) => (json!({ "output": { "task_id": "t1", "task_status": state } }), s(&["PENDING", "RUNNING"])),
        // BFL: Pending | Reasoning | Generating | Ready | Error | moderated…, for its images and its videos.
        (_, "bfl") => (json!({ "id": "t1", "polling_url": format!("{uri}/v1/get_result?id=t1"), "status": state }), s(&["Pending", "Reasoning", "Generating"])),
        // Tripo's views: the task states below. (The answer serves its upload too.)
        (MediaType::Image, "tripo") => (json!({ "code": 0, "data": { "file_token": "f1", "task_id": "t1", "status": state } }), s(&["queued", "running"])),
        // Meshy: PENDING | IN_PROGRESS | SUCCEEDED | FAILED | CANCELED.
        (MediaType::Model3d, "meshy") => (json!({ "id": "m1", "status": state, "progress": 10 }), s(&["PENDING", "IN_PROGRESS"])),
        // Tripo: queued | running | success | failed | cancelled | banned | expired | unknown.
        (MediaType::Model3d, "tripo") => (json!({ "code": 0, "data": { "task_id": "t1", "status": state, "progress": 10 } }), s(&["queued", "running"])),
        // TokenHub's Hy3D: queued | in_progress | completed | failed (the /v1/api family).
        // @see https://cloud.tencent.com/document/product/1823/141364 (2026-12-23)
        (MediaType::Model3d, "tokenhub") => (json!({ "object": "3d_job", "status": state }), s(&["queued", "in_progress"])),
        _ => return None,
    })
}

/// Whether a Kling image row runs on Kling's current design
/// (`POST /image-generation/<model>`, `GET /tasks`), not the legacy one.
fn kling_image_on_tasks(row: &ModelSchema) -> bool {
    crate::providers::image::kling::path_model(&row.id).is_some()
}

/// A submit's own answer, where it has another shape than the status answer:
/// Kling's current design accepts with `data.id` and then lists `data[]`.
fn accepted_answer(row: &ModelSchema) -> Option<serde_json::Value> {
    kling_image_on_tasks(row).then(|| json!({ "code": 0, "data": { "id": "t1", "status": "submitted" } }))
}

/// The poll loop a row's jobs go through: its vendor's, but each TokenHub
/// route's (it resells another API) and Kling's two image designs apart.
fn poll_family(row: &ModelSchema) -> String {
    match row.provider.as_str() {
        "tokenhub" => row.id.clone(),
        "kling" if kling_image_on_tasks(row) => "kling/current".to_string(),
        provider => provider.to_string(),
    }
}

fn job_id(row: &ModelSchema) -> String {
    match row.provider.as_str() {
        "fal" => json!({ "request_id": "r1", "endpoint": "fal-ai/ltx-2.3/text-to-video", "status_url": "", "response_url": "" }).to_string(),
        "replicate" => json!({ "prediction_id": "p1" }).to_string(),
        _ => "conformance-job".to_string(),
    }
}

async fn answering_with(answer: &serde_json::Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200).set_body_json(answer.clone())).mount(&server).await;
    server
}

/// A vendor state litegen doesn't know fails the job at once, naming it
/// (it used to poll until the reaper's 2 h maximum age); every state the
/// vendor documents as in progress stays in progress.
#[tokio::test]
async fn every_video_and_3d_poll_fails_an_undocumented_state() {
    let mut problems = Vec::new();
    let mut checked = 0;
    // Every row, operations included: a poll reads the same states whatever
    // the job does.
    let all: Vec<ModelSchema> = catalog().all().filter(|r| r.provider != "mock").cloned().collect();
    for row in all.into_iter().filter(|r| matches!(r.media_type, MediaType::Video | MediaType::Model3d)) {
        let unknown = unknown_state(&row);
        let Some((_, running)) = state_answer(&row, &unknown, "") else { continue };
        for (state, should_fail) in std::iter::once((unknown.clone(), true)).chain(running.into_iter().map(|s| (s, false))) {
            let probe = MockServer::start().await;
            let (answer, _) = state_answer(&row, &state, &probe.uri()).unwrap();
            let server = answering_with(&answer).await;
            let cfg = config(&server, &row.id);
            let (status, error) = match row.media_type {
                MediaType::Video => {
                    let p = build_video_provider(&row.provider, &cfg).unwrap();
                    let h = crate::providers::VideoGenerationHandle { provider_job_id: job_id(&row), provider: row.provider.clone(), model: row.id.clone() };
                    match p.poll_status(&h).await {
                        Ok(r) => (Some(r.status), r.error),
                        Err(e) => (None, Some(format!("{e} retryable={}", e.is_retryable()).into())),
                    }
                }
                _ => {
                    let p = build_model3d_provider(&row.provider, &cfg).unwrap();
                    let h = crate::providers::Model3dGenerationHandle {
                        provider_job_id: "r1".into(),
                        provider: row.provider.clone(),
                        model: row.id.clone(),
                        stage_context: Some(json!({ "endpoint": "fal-ai/trellis" })),
                    };
                    match p.poll_status(&h).await {
                        Ok(r) => (Some(r.status), r.error),
                        Err(e) => (None, Some(format!("{e} retryable={}", e.is_retryable()).into())),
                    }
                }
            };
            checked += 1;
            use crate::types::GenerationStatus::*;
            let shown = state.as_str().map(str::to_string).unwrap_or_else(|| state.to_string());
            match (should_fail, status, error.as_deref()) {
                // What became of the job is anybody's guess, and its vendor's bill.
                (true, Some(Failed), Some(e)) if e.contains(&shown) && error.as_ref().is_some_and(|e| e.made() == Made::Maybe) => {}
                (false, Some(Pending | Processing), _) => {}
                (want, got, e) => {
                    problems.push(format!("{} state {shown}: wanted {}, got {got:?} {e:?}", row.id, if want { "Failed naming it" } else { "in progress" }))
                }
            }
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(checked > 60, "only {checked} polls ran");
}

/// What a row's vendor answers of a job it failed, and of one it calls done
/// without naming a file. No vendor is left out, so a new one is written here
/// before its adapter is.
fn ends(row: &ModelSchema) -> (serde_json::Value, serde_json::Value) {
    let id = row.id.as_str();
    let states = |failed: serde_json::Value, done: serde_json::Value| {
        let [failed, done] = [failed, done].map(|state| state_answer(row, &state, "").expect("a state to answer with").0);
        (failed, done)
    };
    let named = |failed: &str, done: &str| states(json!(failed), json!(done));
    match (row.media_type, row.provider.as_str()) {
        (_, "fal") => (json!({ "status": "COMPLETED", "error": "the vendor said no", "error_type": "runner_server_error" }), json!({ "status": "COMPLETED" })),
        (_, "pixverse") => states(json!(8), json!(1)),
        (_, "tokenhub") if id.starts_with("tokenhub/pixverse-") => states(json!(8), json!(1)),
        (_, "tokenhub") if id.starts_with("tokenhub/minimax-video-v2.3") => named("Fail", "Success"),
        (_, "minimax") if !crate::providers::video::minimax::MiniMaxVideoProvider::is_v2(id) => named("Fail", "Success"),
        (_, "vidu") => named("failed", "success"),
        (_, "tokenhub") if id.starts_with("tokenhub/vidu-video-") => named("failed", "success"),
        (MediaType::Model3d, "tripo") => named("failed", "success"),
        (MediaType::Model3d, "tokenhub") => named("failed", "completed"),
        (_, "luma" | "ideogram") => named("failed", "completed"),
        (_, "xai") => named("failed", "done"),
        (_, "hunyuan") => named("FAIL", "DONE"),
        (_, "leonardo") => named("FAILED", "COMPLETE"),
        (_, "bedrock") => named("Failed", "Completed"),
        (_, "bfl") => named("Error", "Ready"),
        (_, "runway" | "meshy" | "alibaba") => named("FAILED", "SUCCEEDED"),
        (_, "bytedance" | "kling" | "minimax" | "replicate" | "tokenhub") => named("failed", "succeeded"),
        (media, vendor) => panic!("{id}: say what {vendor} answers of a {media:?} job that it failed, and of one that is done with nothing to show"),
    }
}

/// What a job that its vendor failed may have cost, by that vendor's documents.
/// Failed is made of nothing everywhere but at PixVerse: "Qualifying failed,
/// moderated, or timed-out tasks may be refunded", and "Use the billing records
/// to check deductions or refunds rather than inferring them from a task state."
/// @see <https://docs.platform.pixverse.ai/faq-2394993m0.md> (2026-12-26)
/// @see <https://docs.platform.pixverse.ai/query-task-status-43051212e0.md> (2026-12-26)
fn a_failed_job_of(row: &ModelSchema) -> Made {
    if row.provider == "pixverse" {
        Made::Maybe
    } else {
        Made::Nothing
    }
}

/// How the adapter of `row`, a video's or a mesh's, reads `answer` to a poll:
/// the job's status, whether there is nothing to deliver, and why.
async fn end_of(row: &ModelSchema, answer: &serde_json::Value) -> (crate::types::GenerationStatus, bool, Option<crate::providers::Failure>) {
    let server = answering_with(answer).await;
    let cfg = config(&server, &row.id);
    if row.media_type == MediaType::Video {
        let h = crate::providers::VideoGenerationHandle { provider_job_id: job_id(row), provider: row.provider.clone(), model: row.id.clone() };
        let r = build_video_provider(&row.provider, &cfg).unwrap().poll_status(&h).await.unwrap_or_else(|e| panic!("{}: {e}", row.id));
        return (r.status, r.video_url.is_none() && r.video_data.is_none(), r.error);
    }
    let h = crate::providers::Model3dGenerationHandle {
        provider_job_id: "r1".into(),
        provider: row.provider.clone(),
        model: row.id.clone(),
        stage_context: Some(json!({ "endpoint": "fal-ai/trellis" })),
    };
    let r = build_model3d_provider(&row.provider, &cfg).unwrap().poll_status(&h).await.unwrap_or_else(|e| panic!("{}: {e}", row.id));
    (r.status, r.files.is_empty(), r.error)
}

/// The end of a job says what its vendor made of it, which is what the
/// gateway's operator pays for: nothing, when the vendor says that it failed
/// and doesn't bill that; and maybe something, when it calls the job done and
/// names no file. A new adapter is held to it here.
#[tokio::test]
async fn every_jobs_end_says_what_its_vendor_made() {
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let all = catalog().all().filter(|r| r.provider != "mock").cloned().collect::<Vec<_>>();
    for row in all.into_iter().filter(|r| matches!(r.media_type, MediaType::Video | MediaType::Model3d)) {
        let family = if row.provider == "minimax" { row.id.clone() } else { poll_family(&row) };
        if !seen.insert((format!("{:?}", row.media_type), family)) {
            continue;
        }
        let (failed, done) = ends(&row);
        for (answer, made) in [(failed, a_failed_job_of(&row)), (done, Made::Maybe)] {
            let (status, empty, error) = end_of(&row, &answer).await;
            use crate::types::GenerationStatus::{Completed, Failed};
            match (status, &error) {
                (Failed, Some(e)) if e.made() == made && !e.is_empty() => {}
                // Done, with nothing to deliver: its delivery fails it.
                (Completed, None) if made == Made::Maybe && empty => {}
                _ => problems.push(format!("{} answered {answer}: wanted {made:?}, got {status:?} {error:?}", row.id)),
            }
        }
    }
    assert!(problems.is_empty(), "{} ends say otherwise:\n{}", problems.len(), problems.join("\n"));
    assert!(seen.len() > 25, "only {} poll loops ran: {seen:?}", seen.len());
    // Every vendor of a clip or of a mesh.
    let held: std::collections::BTreeSet<_> = seen.iter().map(|(media, family)| (media.as_str(), family.split('/').next().unwrap_or_default())).collect();
    let vendors = |media: &'static str, names: &'static [&'static str]| names.iter().filter(|name| **name != "mock").map(move |name| (media, *name));
    let all: std::collections::BTreeSet<_> =
        vendors("Video", crate::proxy::registry::VIDEO_PROVIDERS).chain(vendors("Model3d", crate::proxy::registry::MODEL3D_PROVIDERS)).collect();
    assert_eq!(held, all, "a vendor's end isn't read here");
}

/// A vendor may make what it then withholds, and bill what it turns away. Its
/// documents say which, or say nothing (each adapter quotes them), whatever the
/// state is called. Only an end that they say costs nothing is the vendor's word
/// that it made nothing.
#[tokio::test]
async fn an_end_that_its_vendor_may_bill_is_no_word_that_it_made_nothing() {
    use Made::{Maybe, Nothing};
    let rows = catalog();
    for (id, answer, made) in [
        ("runway/gen4-turbo", json!({ "status": "FAILED", "failureCode": "SAFETY.INPUT.TEXT" }), Maybe),
        ("runway/gen4-turbo", json!({ "status": "FAILED", "failureCode": "SAFETY.OUTPUT.VIDEO" }), Nothing),
        ("runway/gen4-turbo", json!({ "status": "CANCELLED" }), Maybe),
        ("fal/ltx-2.3", json!({ "status": "COMPLETED", "error": "flagged", "error_type": "content_policy_violation" }), Maybe),
        ("fal/ltx-2.3", json!({ "status": "COMPLETED", "error": "no word of its type" }), Maybe),
        ("fal/trellis", json!({ "status": "COMPLETED", "error": "flagged", "error_type": "content_policy_violation" }), Maybe),
        ("bfl/flux-3-video", json!({ "status": "Content Moderated" }), Nothing),
        ("bfl/flux-3-video", json!({ "status": "Request Moderated" }), Nothing),
        ("bfl/flux-3-video", json!({ "status": "Task not found" }), Maybe),
        ("xai/grok-imagine-video-1.5", json!({ "status": "done", "video": { "url": null, "respect_moderation": false } }), Maybe),
        ("xai/grok-imagine-video-1.5", json!({ "status": "failed", "error": { "message": "The prompt violates our usage guidelines" } }), Maybe),
        ("xai/grok-imagine-video-1.5", json!({ "status": "failed", "error": { "message": "try again" } }), Nothing),
        ("xai/grok-imagine-video-1.5", json!({ "status": "expired" }), Maybe),
        ("minimax/MiniMax-Hailuo-02", json!({ "status": "Fail", "base_resp": { "status_code": 1027, "status_msg": "output" } }), Maybe),
        ("minimax/MiniMax-Hailuo-02", json!({ "status": "Fail", "base_resp": { "status_code": 1026, "status_msg": "input" } }), Nothing),
        ("minimax/MiniMax-H3", json!({ "task": { "status": "failed", "error": { "code": "1027", "message": "output" } } }), Maybe),
        ("minimax/MiniMax-H3", json!({ "task": { "status": "cancelled" } }), Nothing),
        ("vidu/viduq3-pro", json!({ "state": "failed", "err_code": "CreationPolicyViolation" }), Nothing),
        ("vidu/viduq3-pro", json!({ "state": "failed", "err_code": "TaskPromptPolicyViolation" }), Nothing),
        ("pixverse/v6", json!({ "ErrCode": 0, "Resp": { "status": 6 } }), Maybe),
        ("pixverse/v6", json!({ "ErrCode": 0, "Resp": { "status": 7 } }), Maybe),
        ("ideogram/kling-4", json!({ "status": "completed", "data": [{ "url": null, "is_image_safe": false }] }), Maybe),
        ("replicate/video", json!({ "status": "canceled" }), Maybe),
        ("replicate/video", json!({ "status": "aborted" }), Nothing),
        ("alibaba/wan3.0-video", json!({ "output": { "task_status": "CANCELED" } }), Nothing),
        ("alibaba/wan3.0-video", json!({ "output": { "task_status": "UNKNOWN" } }), Maybe),
        ("bytedance/dreamina-seedance-2-6-261215", json!({ "status": "cancelled" }), Nothing),
        ("bytedance/dreamina-seedance-2-6-261215", json!({ "status": "expired" }), Nothing),
        ("tokenhub/minimax-video-h3", json!({ "task": { "status": "cancelled" } }), Nothing),
        ("tokenhub/minimax-video-h3", json!({ "task": { "status": "failed", "error": { "code": "1027", "message": "output" } } }), Nothing),
        ("tokenhub/magi-video-v2", json!({ "id": "conformance-job", "status": "canceled" }), Nothing),
        ("tokenhub/vidu-video-q3-pro", json!({ "state": "failed", "err_code": "CreationPolicyViolation" }), Nothing),
        ("tokenhub/pixverse-video-v6.0", json!({ "ErrCode": 0, "Resp": { "status": 7 } }), Nothing),
        ("tokenhub/pixverse-video-v6.0", json!({ "ErrCode": 0, "Resp": { "status": 6 } }), Maybe),
        ("meshy/meshy-6-lite", json!({ "id": "r1", "status": "CANCELED" }), Nothing),
        ("runway/trellis_2", json!({ "id": "r1", "status": "FAILED", "failureCode": "SAFETY.INPUT.IMAGE" }), Maybe),
    ] {
        let Some(row) = rows.get(id) else { panic!("no model {id}") };
        let (status, empty, failure) = end_of(row, &answer).await;
        let failure = failure.unwrap_or_else(|| panic!("{id} answered {answer}: {status:?}, and no failure"));
        assert_eq!((status, empty, failure.made()), (crate::types::GenerationStatus::Failed, true, made), "{id} answered {answer}: {failure}");
    }
}

/// The image adapters that poll fail an undocumented state at once
/// (non-retryable: the vendor took the job), and keep polling a documented
/// in-progress one until litegen's deadline.
#[tokio::test]
async fn every_image_poll_fails_an_undocumented_state() {
    let mut problems = Vec::new();
    let mut checked = 0;
    // Cases run at once: an in-progress one waits out its deadline. Each runs
    // without tokio's coop budget: this many of them spend it within one poll,
    // and a server dropped then waits forever (wiremock's `Drop`, as below).
    let mut cases = Vec::new();
    for row in image_rows() {
        let unknown = unknown_state(&row);
        let Some((_, running)) = state_answer(&row, &unknown, "") else { continue };
        for (state, should_fail) in std::iter::once((unknown.clone(), true)).chain(running.into_iter().map(|s| (s, false))) {
            let row = row.clone();
            cases.push(tokio::task::coop::unconstrained(async move {
                let server = MockServer::start().await;
                let materialized = refs(&row, &server);
                let (answer, _) = state_answer(&row, &state, &server.uri()).unwrap();
                if let Some(accepted) = accepted_answer(&row) {
                    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(accepted)).with_priority(1).mount(&server).await;
                }
                Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
                let p = build_image_provider(&row.provider, &config(&server, &row.id)).unwrap();
                // An undocumented state ends the call at its first poll, so it
                // gets a long deadline (a loaded machine can be slow to submit);
                // a documented in-progress one must run out of a short one.
                let wait = if should_fail { Duration::from_secs(20) } else { Duration::from_millis(600) };
                let deadline = std::time::Instant::now() + wait;
                let got = crate::providers::with_deadline(deadline, p.generate(&row, &base(&row), &image_extras(&row), &materialized)).await;
                let shown = state.as_str().map(str::to_string).unwrap_or_else(|| state.to_string());
                Some(match (should_fail, got) {
                    (true, Err(crate::providers::ProviderError::Lost { message, unwell: false, .. })) if message.contains(&shown) => None,
                    (false, Err(crate::providers::ProviderError::Timeout { .. })) => None,
                    (want, got) => Some(format!(
                        "{} state {shown}: wanted {}, got {:?}",
                        row.id,
                        if want { "a final error naming it" } else { "a timeout (still polling)" },
                        got.err()
                    )),
                })
            }));
        }
    }
    for outcome in futures::future::join_all(cases).await.into_iter().flatten() {
        checked += 1;
        problems.extend(outcome);
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(checked > 20, "only {checked} image polls ran");
}

/// How each polling image vendor accepts a job and later reports it done.
fn image_job_flow(row: &ModelSchema, uri: &str) -> Option<(serde_json::Value, serde_json::Value)> {
    let img = format!("{uri}/conformance/result.png");
    // (submit answer, finished poll answer)
    Some(match row.provider.as_str() {
        "bfl" => (json!({ "id": "t1", "polling_url": format!("{uri}/v1/get_result?id=t1") }), json!({ "status": "Ready", "result": { "sample": img } })),
        "kling" if kling_image_on_tasks(row) => {
            (accepted_answer(row)?, json!({ "code": 0, "data": [{ "id": "t1", "status": "succeeded", "outputs": [{ "type": "image", "url": img }] }] }))
        }
        "kling" => (
            json!({ "code": 0, "data": { "task_id": "t1", "task_status": "submitted" } }),
            json!({ "code": 0, "data": { "task_id": "t1", "task_status": "succeed", "task_result": { "images": [{ "index": 0, "url": img }] } } }),
        ),
        "leonardo" => (
            json!({ "sdGenerationJob": { "generationId": "g1" } }),
            json!({ "generations_by_pk": { "status": "COMPLETE", "generated_images": [{ "url": img }] } }),
        ),
        "luma" => (json!({ "id": "g1", "state": "queued" }), json!({ "id": "g1", "state": "completed", "assets": { "image": img } })),
        "runway" => (json!({ "id": "t1" }), json!({ "id": "t1", "status": "SUCCEEDED", "output": [img] })),
        "replicate" => (
            json!({ "id": "p1", "status": "starting", "urls": { "get": format!("{uri}/v1/predictions/p1") } }),
            json!({ "id": "p1", "status": "succeeded", "output": [img] }),
        ),
        "vidu" => (json!({ "task_id": "t1", "state": "created" }), json!({ "id": "t1", "state": "success", "creations": [{ "id": "c1", "url": img }] })),
        // One answer serves the upload and the submit.
        "tripo" => (json!({ "code": 0, "data": { "file_token": "f1", "task_id": "t1" } }), tripo_views(&img)),
        "alibaba" if alibaba_task(row) => (
            json!({ "output": { "task_id": "t1", "task_status": "PENDING" } }),
            json!({ "output": { "task_id": "t1", "task_status": "SUCCEEDED", "choices": [{ "message": { "content": [{ "image": img }] } }] } }),
        ),
        // One answer serves the status and the stored result.
        "fal" if fal_queued(row) => (json!({ "request_id": "r1", "status": "IN_QUEUE" }), json!({ "status": "COMPLETED", "images": [{ "url": img }] })),
        _ => return None,
    })
}

/// Tripo's answer about a finished multiview task, every view at `img`.
fn tripo_views(img: &str) -> serde_json::Value {
    let views = json!({ "front_view_url": img, "left_view_url": img, "back_view_url": img, "right_view_url": img });
    json!({ "code": 0, "data": { "task_id": "t1", "status": "success", "output": { "generate_multiview_image": views } } })
}

/// A vendor has the job once it answers the submit: a poll that fails on
/// the way (a gateway's 503 page) is asked again, never the end of a job the
/// vendor will bill for (known-gaps: Luma image's unreadable answers).
#[tokio::test]
async fn every_image_poll_asks_again_after_a_passing_failure() {
    // One row per poll loop, all at once.
    let mut seen = std::collections::BTreeSet::new();
    let picked: Vec<ModelSchema> = image_rows().into_iter().filter(|r| image_job_flow(r, "").is_some() && seen.insert(poll_family(r))).collect();
    let outcomes = futures::future::join_all(picked.into_iter().map(|row| async move {
        let server = MockServer::start().await;
        let (submitted, finished) = image_job_flow(&row, &server.uri()).unwrap();
        let materialized = refs(&row, &server);
        let poll = || Mock::given(method("GET"));
        // Lower numbers win: the result file, then one failed poll, then the
        // finished answer, then the submit.
        poll()
            .respond_with(ResponseTemplate::new(503).set_body_string("<html>upstream unavailable</html>"))
            .up_to_n_times(1)
            .with_priority(2)
            .mount(&server)
            .await;
        poll().respond_with(ResponseTemplate::new(200).set_body_json(finished)).with_priority(3).mount(&server).await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(submitted)).with_priority(4).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/conformance/result.png"))
            .respond_with(ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(PNG))
            .with_priority(1)
            .mount(&server)
            .await;
        let p = build_image_provider(&row.provider, &config(&server, &row.id)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let got = crate::providers::with_deadline(deadline, p.generate(&row, &base(&row), &image_extras(&row), &materialized)).await;
        let polls = server
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.method.as_str() == "GET" && !r.url.path().starts_with("/conformance/"))
            .count();
        // The result is on loopback, which the default public-address check
        // refuses: reaching it at all proves the poll loop survived.
        let survived = polls >= 2 && !matches!(&got, Err(e) if e.to_string().contains("503"));
        Some((!survived).then(|| format!("{}: {polls} polls, then {:?}", row.id, got.err())))
    }))
    .await;
    let checked = outcomes.iter().filter(|o| o.is_some()).count();
    let problems: Vec<String> = outcomes.into_iter().flatten().flatten().collect();
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    assert!(checked >= 7, "only {checked} vendors ran");
}

// ─── Resumable image jobs (late delivery) ────────────────────────────────────

/// Each polling image vendor's status answer for job `t1` (`img` is the
/// result it names when done), as its poll reads it.
fn job_answers(row: &ModelSchema, img: &str) -> Option<(serde_json::Value, serde_json::Value, serde_json::Value)> {
    // (running, done, failed)
    Some(match row.provider.as_str() {
        // TokenHub's resold images run jobs; its Hy-Image and Seedream rows answer at once.
        "tokenhub" if row.id.starts_with("tokenhub/kling-image-v4") => (
            json!({ "code": 0, "data": [{ "id": "t1", "status": "processing", "message": "" }] }),
            json!({ "code": 0, "data": [{ "id": "t1", "status": "succeeded", "outputs": [{ "type": "image", "url": img }] }] }),
            json!({ "code": 0, "data": [{ "id": "t1", "status": "failed", "message": "the vendor said no" }] }),
        ),
        "tokenhub" if row.id.starts_with("tokenhub/kling-image-") => (
            json!({ "code": 0, "data": { "task_id": "t1", "task_status": "processing" } }),
            json!({ "code": 0, "data": { "task_id": "t1", "task_status": "succeed", "task_result": { "images": [{ "url": img }] } } }),
            json!({ "code": 0, "data": { "task_id": "t1", "task_status": "failed", "task_status_msg": "the vendor said no" } }),
        ),
        "tokenhub" if row.id.starts_with("tokenhub/vidu-image-") => (
            json!({ "task_id": "t1", "state": "processing" }),
            json!({ "task_id": "t1", "state": "success", "creations": [{ "url": img }] }),
            json!({ "task_id": "t1", "state": "failed", "err_code": "the vendor said no" }),
        ),
        "tokenhub" => return None,
        // Ideogram 4.5, 4.6, its vectors and its new backgrounds run jobs; the rest are answered in the call.
        "ideogram" if ideogram_job(row) => (
            json!({ "generation_id": "t1", "status": "pending" }),
            json!({ "generation_id": "t1", "status": "completed", "data": [{ "object_type": "svg.generation", "url": img, "mime_type": "image/svg+xml" }] }),
            json!({ "generation_id": "t1", "status": "failed", "failure_reason": "the vendor said no" }),
        ),
        "bfl" => (json!({ "status": "Pending" }), json!({ "status": "Ready", "result": { "sample": img } }), json!({ "status": "Error" })),
        "kling" if kling_image_on_tasks(row) => (
            json!({ "code": 0, "data": [{ "id": "t1", "status": "processing" }] }),
            json!({ "code": 0, "data": [{ "id": "t1", "status": "succeeded", "outputs": [{ "type": "image", "url": img }] }] }),
            json!({ "code": 0, "data": [{ "id": "t1", "status": "failed", "message": "the vendor said no" }] }),
        ),
        "kling" => (
            json!({ "code": 0, "data": { "task_status": "processing" } }),
            json!({ "code": 0, "data": { "task_status": "succeed", "task_result": { "images": [{ "url": img }] } } }),
            json!({ "code": 0, "data": { "task_status": "failed", "task_status_msg": "the vendor said no" } }),
        ),
        "leonardo" => (
            json!({ "generations_by_pk": { "status": "PENDING" } }),
            json!({ "generations_by_pk": { "status": "COMPLETE", "generated_images": [{ "url": img }] } }),
            json!({ "generations_by_pk": { "status": "FAILED" } }),
        ),
        "luma" => (
            json!({ "id": "t1", "state": "dreaming" }),
            json!({ "id": "t1", "state": "completed", "assets": { "image": img } }),
            json!({ "id": "t1", "state": "failed", "failure_reason": "the vendor said no" }),
        ),
        "runway" => (
            json!({ "id": "t1", "status": "RUNNING" }),
            json!({ "id": "t1", "status": "SUCCEEDED", "output": [img] }),
            json!({ "id": "t1", "status": "FAILED", "failure": "the vendor said no" }),
        ),
        "replicate" => (
            json!({ "id": "t1", "status": "processing" }),
            json!({ "id": "t1", "status": "succeeded", "output": [img] }),
            json!({ "id": "t1", "status": "failed", "error": "the vendor said no" }),
        ),
        "vidu" => (
            json!({ "id": "t1", "state": "processing" }),
            json!({ "id": "t1", "state": "success", "creations": [{ "id": "c1", "url": img }] }),
            json!({ "id": "t1", "state": "failed", "err_code": "the vendor said no" }),
        ),
        "tripo" => (
            json!({ "code": 0, "data": { "task_id": "t1", "status": "running" } }),
            tripo_views(img),
            json!({ "code": 0, "data": { "task_id": "t1", "status": "failed", "error_message": "the vendor said no" } }),
        ),
        "alibaba" if alibaba_task(row) => (
            json!({ "output": { "task_id": "t1", "task_status": "RUNNING" } }),
            json!({ "output": { "task_id": "t1", "task_status": "SUCCEEDED", "choices": [{ "message": { "content": [{ "image": img }] } }] } }),
            json!({ "output": { "task_id": "t1", "task_status": "FAILED", "code": "InternalError", "message": "the vendor said no" } }),
        ),
        // One answer serves the status and the stored result.
        "fal" if fal_queued(row) => (
            json!({ "status": "IN_PROGRESS" }),
            json!({ "status": "COMPLETED", "images": [{ "url": img }] }),
            json!({ "status": "COMPLETED", "error": "the vendor said no", "error_type": "runner_server_error" }),
        ),
        _ => return None,
    })
}

/// A job the vendor accepted can be asked about again after the call that
/// submitted it returned: `poll_job` reads it as the adapter's own poll loop
/// does — running, done (its result downloaded), failed, or a passing
/// failure to ask again — and only adapters that run jobs say `resumable`.
#[tokio::test]
async fn every_resumable_image_job_is_read_by_poll_job() {
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    // One server for every row's `resumable()` check, which sends nothing.
    // A server per row hung this test once fal had enough image rows in a
    // row: wiremock's `Drop` waits on a tokio lock through
    // `futures::executor::block_on`, and after enough starts and drops with
    // no await that yields, tokio's coop budget runs out. The lock's wake is
    // then deferred to a scheduler that never runs again (2026-11-04).
    let server = MockServer::start().await;
    for row in image_rows() {
        let resumable_vendor = job_answers(&row, "").is_some();
        let p = build_image_provider(&row.provider, &config(&server, &row.id)).unwrap();
        if p.resumable(&row) != resumable_vendor {
            problems.push(format!("{}: resumable() is {}", row.id, p.resumable(&row)));
        }
        if !resumable_vendor || !seen.insert(poll_family(&row)) {
            continue;
        }
        let img = format!("{}/conformance/result.png", server.uri());
        let (running, done, failed) = job_answers(&row, &img).unwrap();
        let resume = (row.provider == "bfl").then(|| json!({ "polling_url": format!("{}/v1/get_result?id=t1", server.uri()) }));
        let ask = |answer: ResponseTemplate| {
            let row = row.clone();
            let resume = resume.clone();
            async move {
                let server = MockServer::start().await;
                Mock::given(wiremock::matchers::any()).respond_with(answer).mount(&server).await;
                let mut cfg = config(&server, &row.id);
                cfg.model_mapping.clear();
                let p = build_image_provider(&row.provider, &cfg).unwrap();
                let resume = resume.map(|_| json!({ "polling_url": format!("{}/v1/get_result?id=t1", server.uri()) }));
                p.poll_job(&row.id, "t1", resume.as_ref()).await
            }
        };
        match ask(ResponseTemplate::new(200).set_body_json(running)).await {
            Ok(crate::providers::ImageJobPoll::Running) => {}
            other => problems.push(format!("{}: a running job read as {other:?}", row.id)),
        }
        // Done: the result is on the mock's loopback, which the default
        // public-address check refuses — reaching that refusal proves the
        // adapter read the job as done and went for its result. It goes for
        // it through `image::fetch_result`, which tells the poller its vendor
        // has answered, so the poller's budget never cuts the download
        // (follow-ups 2026-11-15).
        let downloading = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        match crate::providers::noting_result_download(downloading.clone(), ask(ResponseTemplate::new(200).set_body_json(done))).await {
            Ok(crate::providers::ImageJobPoll::Done(_)) => {}
            Err(e) if e.to_string().contains("could not be fetched") => {}
            Ok(crate::providers::ImageJobPoll::Failed(why)) if why.contains("could not be fetched") && why.made() == Made::Maybe => {}
            other => problems.push(format!("{}: a finished job read as {other:?}", row.id)),
        }
        if !downloading.load(std::sync::atomic::Ordering::SeqCst) {
            problems.push(format!("{}: a finished job's image was downloaded some other way than image::fetch_result", row.id));
        }
        match ask(ResponseTemplate::new(200).set_body_json(failed)).await {
            Ok(crate::providers::ImageJobPoll::Failed(why)) if why.made() == Made::Nothing => {}
            other => problems.push(format!("{}: a failed job read as {other:?}", row.id)),
        }
        match ask(ResponseTemplate::new(503).set_body_string("<html>upstream unavailable</html>")).await {
            Ok(crate::providers::ImageJobPoll::Running) => {}
            Err(e) if e.is_retryable() => {}
            other => problems.push(format!("{}: a passing failure read as {other:?}", row.id)),
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    // The vendors whose image jobs litegen can ask about again, and each
    // TokenHub route that resells one (2026-11-04).
    let want = [
        "alibaba",
        "bfl",
        "fal",
        "ideogram",
        "kling",
        "kling/current",
        "leonardo",
        "luma",
        "replicate",
        "runway",
        "tokenhub/kling-image-o1",
        "tokenhub/kling-image-v3",
        "tokenhub/kling-image-v3-omni",
        "tokenhub/kling-image-v4",
        "tokenhub/kling-image-v4-long",
        "tokenhub/vidu-image-q2",
        "tripo",
        "vidu",
    ];
    assert_eq!(seen.iter().map(String::as_str).collect::<Vec<_>>(), want, "{seen:?}");
}
