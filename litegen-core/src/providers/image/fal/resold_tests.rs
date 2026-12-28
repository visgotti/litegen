//! The image models other vendors make and fal resells, against a mock fal:
//! the queue they run on, the endpoint each request picks, and every field it
//! sends there. Endpoints, fields and limits are fal's published schemas',
//! `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<endpoint>`,
//! read 2026-12-23.

use base64::Engine;
use serde_json::{json, Value};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::FalProvider;
use crate::capabilities::{CapabilityRegistry, ModelSchema};
use crate::providers::{BaseGenerationRequest, GenerationOutput, ImageExtras, ImageJobPoll, ImageProvider, Made, ProviderError, ProviderInstanceConfig};
use crate::proxy::materializer::{MaterializedRef, MaterializedRefForm, MaterializedRequest};

fn catalog() -> CapabilityRegistry {
    CapabilityRegistry::shipped()
}

fn row(reg: &CapabilityRegistry, id: &str) -> ModelSchema {
    reg.get(id).unwrap_or_else(|| panic!("{id} is not in the catalog")).clone()
}

/// A provider whose queue is `server`. Its results are on loopback, so the
/// public-address check is off.
fn provider(server: &MockServer) -> FalProvider {
    let mut p = FalProvider::new();
    p.configure(ProviderInstanceConfig { api_key: "test-key".into(), api_base: Some(server.uri()), ..Default::default() });
    p.public_assets_only = false;
    p.queue_poll = std::time::Duration::from_millis(5);
    p
}

/// A request, as litegen hands it to the adapter: `fields` by their litegen
/// names, `extra` among them.
fn request(id: &str, prompt: &str, fields: Value) -> (BaseGenerationRequest, ImageExtras) {
    let base = BaseGenerationRequest {
        prompt: prompt.into(),
        model: id.into(),
        // The number that would bill three more images if it were ever sent.
        n: 4,
        negative_prompt: fields["negative_prompt"].as_str().map(str::to_string),
        seed: fields["seed"].as_i64(),
        reference_images: vec![],
        strict: true,
        extra: None,
        metadata: None,
    };
    let text = |k: &str| fields[k].as_str().map(str::to_string);
    let extras = ImageExtras {
        vendor_job: Default::default(),
        size: text("size"),
        aspect_ratio: text("aspect_ratio"),
        resolution: text("resolution"),
        quality: text("quality"),
        style: text("style"),
        steps: fields["steps"].as_u64().map(|v| v as u32),
        guidance_scale: fields["guidance_scale"].as_f64(),
        strength: fields["strength"].as_f64(),
        response_format: "url".into(),
        extra: fields.get("extra").cloned(),
        output_format: text("output_format"),
        background: text("background"),
        expand: fields.get("expand").map(|e| serde_json::from_value(e.clone()).expect("an expand")),
        edit: None,
        views: Vec::new(),
        layout: None,
        mask_prompt: None,
        preserve_unmasked: None,
        feather_px: None,
        palette: None,
        directions: None,
    };
    (base, extras)
}

fn at(role: &str, url: &str) -> MaterializedRef {
    MaterializedRef { role: role.into(), form: MaterializedRefForm::Url(url.into()), time_s: None }
}

/// A PNG of this size, inline.
fn inline(role: &str, w: u32, h: u32) -> MaterializedRef {
    let mut png = Vec::new();
    image::GrayImage::new(w, h).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    MaterializedRef { role: role.into(), form: MaterializedRefForm::Base64(base64::engine::general_purpose::STANDARD.encode(png)), time_s: None }
}

/// An inline image as fal is sent it.
fn data_uri(image: &MaterializedRef) -> String {
    match &image.form {
        MaterializedRefForm::Base64(b64) => format!("data:image/png;base64,{b64}"),
        _ => panic!("not inline"),
    }
}

fn with(refs: Vec<MaterializedRef>) -> MaterializedRequest {
    MaterializedRequest { refs }
}

/// A mock fal queue: every submit is taken as request `r1`, which is done at
/// the first look. Its result names one file both ways fal's image endpoints
/// do, `images` and `image`.
async fn images_queue() -> MockServer {
    let server = MockServer::start().await;
    let file = json!({ "url": format!("{}/out.png", server.uri()), "content_type": "image/png" });
    let uri = server.uri();
    let base = format!("{uri}/fal-ai/app/requests/r1");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r1", "status_url": format!("{base}/status"), "response_url": base })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fal-ai/app/requests/r1/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/fal-ai/app/requests/r1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [file.clone()], "image": file })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/out.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\nX".to_vec()))
        .mount(&server)
        .await;
    server
}

/// The last submit: its endpoint and its body.
async fn submitted(server: &MockServer) -> (String, Value) {
    let received = server.received_requests().await.unwrap();
    let post = received.iter().rev().find(|r| r.method == wiremock::http::Method::POST).expect("a submit");
    (post.url.path().trim_start_matches('/').to_string(), serde_json::from_slice(&post.body).unwrap())
}

async fn posts(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().iter().filter(|r| r.method == wiremock::http::Method::POST).count()
}

// ─── The queue ────────────────────────────────────────────────────────────────

/// "Submit requests to queue.fal.run, then poll or stream the status
/// (IN_QUEUE, IN_PROGRESS, COMPLETED), fetch the result": the submit is sent
/// once, its request id is recorded for a later look, each status is asked
/// until the run is done, and only then the result, whose file is downloaded
/// without the key.
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-23)
#[tokio::test]
async fn a_resold_model_is_submitted_once_polled_and_downloaded() {
    let server = MockServer::start().await;
    let cdn = MockServer::start().await;
    let base = format!("{}/bytedance/seedream/requests/r1", server.uri());
    Mock::given(method("POST"))
        .and(path("/bytedance/seedream/v5.5/text-to-image"))
        .and(header("authorization", "Key test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r1", "status_url": format!("{base}/status"), "response_url": base })))
        .expect(1)
        .mount(&server)
        .await;
    for (state, priority) in [("IN_QUEUE", 1), ("IN_PROGRESS", 2)] {
        Mock::given(method("GET"))
            .and(path("/bytedance/seedream/requests/r1/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": state })))
            .up_to_n_times(1)
            .with_priority(priority)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/bytedance/seedream/requests/r1/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" })))
        .with_priority(3)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bytedance/seedream/requests/r1"))
        .and(header("authorization", "Key test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{}/out.png", cdn.uri()), "content_type": "image/png" }] })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/out.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"PNGBYTES".to_vec())).mount(&cdn).await;

    let id = "fal/seedream-5.5";
    let (b, e) = request(id, "a lighthouse", json!({}));
    let out = provider(&server).generate(&row(&catalog(), id), &b, &e, &with(vec![])).await.expect("generated");
    assert_eq!((out.data.as_slice(), out.content_type.as_str()), (&b"PNGBYTES"[..], "image/png"));
    assert_eq!(e.vendor_job.get().as_deref(), Some("r1"), "the router never sends an accepted job again");
    let asked = server.received_requests().await.unwrap().iter().filter(|r| r.url.path().ends_with("/status")).count();
    assert_eq!(asked, 3, "one look per state");
    assert!(cdn.received_requests().await.unwrap()[0].headers.get("authorization").is_none(), "no key to the CDN");
}

/// A queue URL on another host never gets the key: it is rebuilt on the
/// configured base, from the endpoint's owner and app alone ("These URLs use
/// only the owner and the app (`fal-ai/flux`), not the full model ID").
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-23)
#[tokio::test]
async fn a_queue_url_elsewhere_is_rebuilt_on_the_configured_base() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "request_id": "r9", "status_url": "https://elsewhere.example/requests/r9/status", "response_url": "https://elsewhere.example/requests/r9"
        })))
        .mount(&server)
        .await;
    let file = json!({ "url": format!("{}/out.png", server.uri()), "content_type": "image/png" });
    Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r9/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [file] })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/out.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"PNG".to_vec())).mount(&server).await;
    let id = "fal/gpt-image-2.6-flare";
    let (b, e) = request(id, "a lighthouse", json!({}));
    provider(&server).generate(&row(&catalog(), id), &b, &e, &with(vec![])).await.expect("generated");
}

/// What is noted of a job for a later look is what fal said of it, and the endpoint it runs on. The base it is asked at is
/// the operator's: behind a proxy that asks for a password it holds that, and the note is on the job's row.
#[tokio::test]
async fn a_jobs_note_holds_no_address_of_the_operators() {
    let server = MockServer::start().await;
    // As fal answers through a proxy: with addresses of its own.
    let fals = "https://queue.fal.run/openai/gpt-image-2.6/requests/r1";
    let answers = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    Mock::given(method("POST"))
        .respond_with(answers(json!({ "request_id": "r1", "status_url": format!("{fals}/status"), "response_url": fals })))
        .mount(&server)
        .await;
    let file = json!({ "url": format!("{}/out.png", server.uri()), "content_type": "image/png" });
    Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r1/status"))
        .respond_with(answers(json!({ "status": "COMPLETED" })))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/openai/gpt-image-2.6/requests/r1")).respond_with(answers(json!({ "images": [file] }))).mount(&server).await;
    Mock::given(method("GET")).and(path("/out.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"PNG".to_vec())).mount(&server).await;
    let mut p = provider(&server);
    let behind_a_password = server.uri().replace("http://", "http://operator:proxy-pass@");
    p.configure(ProviderInstanceConfig { api_key: "test-key".into(), api_base: Some(behind_a_password), ..Default::default() });
    let id = "fal/gpt-image-2.6-flare";
    let (b, e) = request(id, "a lighthouse", json!({}));
    p.generate(&row(&catalog(), id), &b, &e, &with(vec![])).await.expect("generated");

    let note = e.vendor_job.resume().expect("a note for a later look");
    assert!(!note.to_string().contains("proxy-pass") && !note.to_string().contains(&server.address().to_string()), "{note}");
    assert_eq!((note["status_url"].as_str(), note["response_url"].as_str()), (Some(&*format!("{fals}/status")), Some(fals)), "{note}");
    let look = p.poll_job(id, "r1", Some(&note)).await;
    assert!(matches!(&look, Ok(ImageJobPoll::Done(image)) if image.data == b"PNG"), "it is enough to follow the job by: {look:?}");
}

/// What ends a job, and what is only asked again: a failed run is COMPLETED
/// with `error` and `error_type`, a refused one stores a 422 as its result,
/// and both are final (fal took the job); a gateway's page is asked past; and
/// a submit fal turned away for a moment may be sent again.
/// @see <https://fal.ai/docs/documentation/model-apis/inference/queue> (2026-12-23)
/// @see <https://fal.ai/docs/documentation/model-apis/errors> (2026-12-23)
#[tokio::test]
async fn a_job_fal_took_is_never_sent_again() {
    let reg = catalog();
    let id = "fal/seedream-5.5";
    let accepted = |server: &MockServer| {
        let base = format!("{}/bytedance/seedream/requests/r1", server.uri());
        ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r1", "status_url": format!("{base}/status"), "response_url": base }))
    };
    let failed = json!({ "status": "COMPLETED", "error": "Runner disconnected", "error_type": "runner_disconnected" });
    let refused =
        |says: &str, kind: &str| ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "loc": ["body", "prompt"], "msg": says, "type": kind }] }));
    let done = json!({ "status": "COMPLETED" });
    // fal never bills an error of its own, nor a field refused before anything ran; it may bill a run whose image it
    // withholds. A question it turns down says nothing of the run.
    for (status, result, says, made) in [
        (ResponseTemplate::new(200).set_body_json(failed), ResponseTemplate::new(500), "Runner disconnected (runner_disconnected)", Made::Nothing),
        (
            ResponseTemplate::new(200).set_body_json(&done),
            refused("The content was flagged", "content_policy_violation"),
            "body.prompt: The content was flagged",
            Made::Maybe,
        ),
        (ResponseTemplate::new(200).set_body_json(&done), refused("Field required", "missing"), "body.prompt: Field required", Made::Nothing),
        (
            ResponseTemplate::new(200).set_body_json(&done),
            ResponseTemplate::new(404).set_body_json(json!({ "detail": "Result expired" })),
            "Result expired",
            Made::Maybe,
        ),
        (ResponseTemplate::new(404).set_body_json(json!({ "detail": "Request not found" })), ResponseTemplate::new(500), "Request not found", Made::Maybe),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST")).respond_with(accepted(&server)).expect(1).mount(&server).await;
        Mock::given(method("GET")).and(path("/bytedance/seedream/requests/r1/status")).respond_with(status).mount(&server).await;
        Mock::given(method("GET")).and(path("/bytedance/seedream/requests/r1")).respond_with(result).mount(&server).await;
        let (b, e) = request(id, "a lighthouse", json!({}));
        let err = provider(&server).generate(&row(&reg, id), &b, &e, &with(vec![])).await.expect_err(says);
        assert!(err.to_string().contains(says) && !err.is_retryable(), "{says}: {err:?}");
        assert_eq!(err.made(true), made, "{says}: {err:?}");
    }

    // A status and a result that fail in passing are asked again.
    let server = MockServer::start().await;
    let page = || ResponseTemplate::new(502).set_body_string("<html>Bad Gateway</html>");
    let file = json!({ "url": format!("{}/out.png", server.uri()), "content_type": "image/png" });
    Mock::given(method("POST")).respond_with(accepted(&server)).expect(1).mount(&server).await;
    for (at, answer) in
        [("/bytedance/seedream/requests/r1/status", json!({ "status": "COMPLETED" })), ("/bytedance/seedream/requests/r1", json!({ "images": [file] }))]
    {
        Mock::given(method("GET")).and(path(at)).respond_with(page()).up_to_n_times(1).with_priority(1).mount(&server).await;
        Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_json(answer)).with_priority(2).mount(&server).await;
    }
    Mock::given(method("GET")).and(path("/out.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"PNG".to_vec())).mount(&server).await;
    let (b, e) = request(id, "a lighthouse", json!({}));
    assert_eq!(provider(&server).generate(&row(&reg, id), &b, &e, &with(vec![])).await.expect("asked past both pages").data, b"PNG");

    // Refused at the door: nothing was taken, so nothing is recorded and the call may be repeated.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503).set_body_json(json!({ "detail": "no runner", "error_type": "runner_scheduling_failure" })))
        .mount(&server)
        .await;
    let (b, e) = request(id, "a lighthouse", json!({}));
    let err = provider(&server).generate(&row(&reg, id), &b, &e, &with(vec![])).await.expect_err("503");
    assert!(err.is_retryable() && e.vendor_job.get().is_none(), "{err:?}");
}

/// A job that outlasts the call is asked about later by `poll_job`, from the
/// queue URLs its submit recorded: running, done with its image, or failed.
#[tokio::test]
async fn a_job_that_outlasts_the_call_is_delivered_later() {
    let reg = catalog();
    let id = "fal/gpt-image-2.6-sunburst";
    let schema = row(&reg, id);
    let server = MockServer::start().await;
    let base = format!("{}/openai/gpt-image-2.6/requests/r1", server.uri());
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r1", "status_url": format!("{base}/status"), "response_url": base })))
        .expect(1)
        .mount(&server)
        .await;
    let running = Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r1/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "IN_PROGRESS" })))
        .mount_as_scoped(&server)
        .await;
    let p = provider(&server);
    assert!(p.resumable(&schema) && !p.resumable(&row(&reg, "fal/flux-dev")), "only the queued models can be asked about again");
    let (b, e) = request(id, "a lighthouse", json!({}));
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    let err = crate::providers::with_deadline(deadline, p.generate(&schema, &b, &e, &with(vec![]))).await.expect_err("still running");
    assert!(matches!(err, ProviderError::Timeout { .. }), "{err:?}");
    let (job, resume) = (e.vendor_job.get().expect("the job"), e.vendor_job.resume().expect("its queue URLs"));
    assert!(matches!(p.poll_job(id, &job, Some(&resume)).await, Ok(ImageJobPoll::Running)));
    drop(running);
    Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r1/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" })))
        .mount(&server)
        .await;
    let result = Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": format!("{}/out.png", server.uri()), "content_type": "image/webp" }] })),
        )
        .mount_as_scoped(&server)
        .await;
    Mock::given(method("GET")).and(path("/out.png")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"LATE".to_vec())).mount(&server).await;
    // Without its URLs (an older record), they are rebuilt from the row's endpoint.
    for resume in [Some(&resume), None] {
        match p.poll_job(id, &job, resume).await {
            Ok(ImageJobPoll::Done(GenerationOutput { data, content_type, .. })) => {
                assert_eq!((data.as_slice(), content_type.as_str()), (&b"LATE"[..], "image/webp"))
            }
            other => panic!("{resume:?}: {other:?}"),
        }
    }
    drop(result);
    Mock::given(method("GET"))
        .and(path("/openai/gpt-image-2.6/requests/r1"))
        .respond_with(ResponseTemplate::new(422).set_body_json(json!({ "detail": [{ "loc": ["body"], "msg": "moderated" }] })))
        .mount(&server)
        .await;
    assert!(matches!(p.poll_job(id, &job, Some(&resume)).await, Ok(ImageJobPoll::Failed(why)) if why.contains("moderated")));
}

/// FLUX 3 and 3.1 Image run on the queue too, with the bodies of their own
/// they always had: "4k can take several minutes", past what a call waits for,
/// and a queued image is delivered late where a dropped call would be billed
/// and lost. Klein answers in seconds and stays on the synchronous host.
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=blackforestlabs/flux-3/text-to-image> (2026-12-23)
#[tokio::test]
async fn flux_3_and_3_1_image_run_on_the_queue() {
    let reg = catalog();
    let server = images_queue().await;
    let p = provider(&server);
    for (id, base) in [
        ("fal/flux-3-image", "blackforestlabs/flux-3"),
        ("fal/flux-3.1-image", "blackforestlabs/flux-3.1"),
        ("fal/flux-3.1-image-fast", "blackforestlabs/flux-3.1/fast"),
    ] {
        let schema = row(&reg, id);
        assert!(p.resumable(&schema), "{id}: a job that outlasts the call can be asked about again");
        for (refs, twin, images) in [(vec![], "text-to-image", None), (vec![at("init", A), at("init", B)], "edit-image", Some(json!([A, B])))] {
            let (b, e) = request(id, "a canyon", json!({ "resolution": "4K" }));
            p.generate(&schema, &b, &e, &with(refs)).await.unwrap_or_else(|err| panic!("{id}: {err:?}"));
            assert_eq!(e.vendor_job.get().as_deref(), Some("r1"), "{id}: the router never sends an accepted job again");
            let mut body = json!({ "prompt": "a canyon", "resolution": "4k" });
            if let Some(images) = images {
                body["image_urls"] = images;
            }
            assert_eq!(submitted(&server).await, (format!("{base}/{twin}"), body), "{id}");
        }
    }
    assert!(!p.resumable(&row(&reg, "fal/flux-3-image-klein")));
}

/// `providers.fal.api_base` is fal's queue host for video and 3D, and so it
/// is here; fal's own sync host means its queue host, as the reverse does for
/// the models that run in one call.
#[test]
fn resold_models_run_on_fals_queue_host() {
    let on = |base: Option<&str>| {
        let mut p = FalProvider::new();
        p.configure(ProviderInstanceConfig { api_key: "k".into(), api_base: base.map(str::to_string), ..Default::default() });
        p.queue_base()
    };
    assert_eq!(on(None), "https://queue.fal.run");
    assert_eq!(on(Some("https://fal.run")), "https://queue.fal.run");
    assert_eq!(on(Some("https://queue.fal.run/")), "https://queue.fal.run");
    assert_eq!(on(Some("https://fal-proxy.example/fal")), "https://fal-proxy.example/fal");
}

/// Every resold model in the adapter's table is a catalog row, and every one
/// of its endpoints is named once.
#[test]
fn every_resold_model_is_a_catalog_row() {
    let reg = catalog();
    let mut seen = std::collections::BTreeSet::new();
    for m in super::resold::MODELS {
        assert!(reg.get(&format!("fal/{}", m.id)).is_some(), "fal/{} is not in the catalog", m.id);
        assert!(seen.insert(m.id), "{} is listed twice", m.id);
    }
}

// ─── What each model is sent ──────────────────────────────────────────────────

const A: &str = "https://cdn.example/a.png";
const B: &str = "https://cdn.example/b.png";
const M: &str = "https://cdn.example/m.png";

/// (id, the request's fields, its images, the endpoint it goes to, the whole
/// body sent there). Every request asks for 4 images, which is never sent:
/// fal would make, and bill, 4.
type Case = (&'static str, Value, Vec<MaterializedRef>, &'static str, Value);

async fn sends(cases: Vec<Case>) {
    let reg = catalog();
    let server = images_queue().await;
    let p = provider(&server);
    for (id, fields, refs, endpoint, body) in cases {
        let schema = row(&reg, id);
        let prompt = if schema.prompt.max_length == Some(0) { "" } else { "a lighthouse" };
        let (b, e) = request(id, prompt, fields.clone());
        p.generate(&schema, &b, &e, &with(refs)).await.unwrap_or_else(|err| panic!("{id} {fields}: {err:?}"));
        assert_eq!(submitted(&server).await, (endpoint.to_string(), body), "{id} {fields}");
    }
}

/// (id, the request's fields, its images, words of the refusal). Nothing is
/// sent, and the quote's preflight says the same words.
type Refusal = (&'static str, Value, Vec<MaterializedRef>, &'static str);

async fn refuses(cases: Vec<Refusal>) {
    let reg = catalog();
    let server = images_queue().await;
    let p = provider(&server);
    for (id, fields, refs, says) in cases {
        let schema = row(&reg, id);
        let (b, e) = request(id, "a lighthouse", fields.clone());
        let roles: Vec<String> = refs.iter().map(|r| r.role.clone()).collect();
        let roles: Vec<&str> = roles.iter().map(String::as_str).collect();
        let quoted = p.preflight(&schema, &b, &e, &roles);
        assert!(matches!(&quoted, Err(ProviderError::InvalidRequest(why)) if why.contains(says)), "{id} {fields} at the quote: {quoted:?}");
        let sent = p.generate(&schema, &b, &e, &with(refs)).await;
        assert!(matches!(&sent, Err(ProviderError::InvalidRequest(why)) if why.contains(says)), "{id} {fields} at submit: {:?}", sent.err());
    }
    assert_eq!(posts(&server).await, 0, "nothing was sent");
}

/// Google's Nano Banana on fal: the tier as `resolution` ("1K", "2K", "4K";
/// Nano Banana 2 also "0.5K"), and images, which go to the `/edit` endpoint, as
/// `image_urls`. Nano Banana 3 alone takes a `background` and a `mask_url`
/// ("White pixels (>127) are editable").
#[tokio::test]
async fn nano_banana_on_fal_is_sent_googles_fields() {
    sends(vec![
        (
            "fal/nano-banana-3",
            json!({ "resolution": "2K", "aspect_ratio": "21:9", "output_format": "png", "background": "transparent", "seed": 7, "extra": { "thinking_level": "minimal", "safety_tolerance": "2" } }),
            vec![],
            "google/nano-banana-3",
            json!({ "prompt": "a lighthouse", "resolution": "2K", "aspect_ratio": "21:9", "output_format": "png", "background": "transparent", "seed": 7, "thinking_level": "minimal", "safety_tolerance": "2" }),
        ),
        ("fal/nano-banana-3", json!({}), vec![at("init", A), at("mask", M), at("init", B)], "google/nano-banana-3/edit", json!({ "prompt": "a lighthouse", "image_urls": [A, B], "mask_url": M })),
        ("fal/nano-banana-2.1", json!({ "resolution": "4K" }), vec![at("init", A)], "google/nano-banana-2.1/edit", json!({ "prompt": "a lighthouse", "resolution": "4K", "image_urls": [A] })),
        ("fal/nano-banana-lite", json!({ "aspect_ratio": "1:8" }), vec![], "google/nano-banana-lite", json!({ "prompt": "a lighthouse", "aspect_ratio": "1:8" })),
        ("fal/nano-banana-lite", json!({}), vec![at("init", A)], "google/nano-banana-lite/edit", json!({ "prompt": "a lighthouse", "image_urls": [A] })),
        (
            "fal/nano-banana-2",
            json!({ "resolution": "0.5K", "extra": { "enable_web_search": true, "thinking_level": "high" } }),
            vec![],
            "fal-ai/nano-banana-2",
            json!({ "prompt": "a lighthouse", "resolution": "0.5K", "enable_web_search": true, "thinking_level": "high" }),
        ),
        ("fal/nano-banana-pro", json!({ "resolution": "4K", "output_format": "webp" }), vec![at("init", A), at("init", B)], "fal-ai/nano-banana-pro/edit", json!({ "prompt": "a lighthouse", "resolution": "4K", "output_format": "webp", "image_urls": [A, B] })),
    ])
    .await;
    refuses(vec![
        // "masked edits always keep the dimensions of the base image".
        ("fal/nano-banana-3", json!({ "resolution": "4K" }), vec![at("init", A), at("mask", M)], "with a mask the output keeps the image's own size"),
        ("fal/nano-banana-3", json!({ "aspect_ratio": "1:1" }), vec![at("init", A), at("mask", M)], "with a mask the output keeps the image's own size"),
        // "`transparent` requires `output_format='png'`".
        ("fal/nano-banana-3", json!({ "background": "transparent", "output_format": "webp" }), vec![], "a transparent background needs output_format png"),
    ])
    .await;
}

/// OpenAI's GPT Image on fal: `image_size` as width and height, `quality`,
/// and on an edit up to 16 `image_urls` and a `mask_url` where "White marks
/// regions to edit". An edit that names no size keeps the source's shape at
/// about a megapixel, the size it is priced at, rather than fal's `auto`,
/// which has no price of its own.
#[tokio::test]
async fn gpt_image_on_fal_is_sent_a_size_it_was_priced_at() {
    let sized = |w: u32, h: u32| json!({ "width": w, "height": h });
    let (id, edit) = ("fal/gpt-image-2.6-sunburst", "openai/gpt-image-2.6/sunburst/edit");
    let photo = || inline("init", 1600, 900);
    let sent = data_uri(&photo());
    sends(vec![
        (
            id,
            json!({ "size": "2048x2048", "quality": "low", "background": "transparent", "output_format": "webp", "extra": { "output_compression": 80, "reasoning_effort": "low" } }),
            vec![],
            "openai/gpt-image-2.6/sunburst/text-to-image",
            json!({ "prompt": "a lighthouse", "image_size": sized(2048, 2048), "quality": "low", "background": "transparent", "output_format": "webp", "output_compression": 80, "reasoning_effort": "low" }),
        ),
        // Text with no size: fal's own default, "landscape_4_3", which the row is priced at.
        (id, json!({}), vec![], "openai/gpt-image-2.6/sunburst/text-to-image", json!({ "prompt": "a lighthouse" })),
        (id, json!({ "quality": "max" }), vec![photo()], edit, json!({ "prompt": "a lighthouse", "quality": "max", "image_urls": [sent.clone()], "image_size": sized(1360, 768) })),
        (id, json!({ "size": "1024x1024" }), vec![photo()], edit, json!({ "prompt": "a lighthouse", "image_urls": [sent], "image_size": sized(1024, 1024) })),
    ])
    .await;
    for (id, app) in [
        ("fal/gpt-image-2.6-flare", "openai/gpt-image-2.6/flare"),
        ("fal/gpt-image-2.5-sunburst", "openai/gpt-image-2.5/sunburst"),
        ("fal/gpt-image-2.5-flare", "openai/gpt-image-2.5/flare"),
    ] {
        sends(vec![(
            id,
            json!({ "size": "1024x768" }),
            vec![],
            format!("{app}/text-to-image").leak(),
            json!({ "prompt": "a lighthouse", "image_size": sized(1024, 768) }),
        )])
        .await;
    }
    // GPT Image 2's text endpoint has no `/text-to-image`; a mask goes as `mask_url`, and a tall
    // panorama is kept within OpenAI's 3:1.
    let server = images_queue().await;
    let reg = catalog();
    let id = "fal/gpt-image-2";
    let (b, e) = request(id, "a red door", json!({}));
    provider(&server).generate(&row(&reg, id), &b, &e, &with(vec![inline("init", 100, 900), at("mask", M)])).await.expect("edit");
    let (endpoint, body) = submitted(&server).await;
    assert_eq!((endpoint.as_str(), &body["mask_url"], &body["image_size"]), ("openai/gpt-image-2/edit", &json!(M), &sized(592, 1760)), "{body}");
    let (b, e) = request(id, "a red door", json!({}));
    provider(&server).generate(&row(&reg, id), &b, &e, &with(vec![])).await.expect("text");
    assert_eq!(submitted(&server).await.0, "openai/gpt-image-2");
}

/// ByteDance's Seedream on fal: a tier is a value of `image_size`
/// ("auto_1K", "auto_1.5K", "auto_2K"; 5.0 Lite "auto_2K", "auto_3K"; 4.5
/// "auto_2K", "auto_4K"), so it can't go with an exact size.
#[tokio::test]
async fn seedream_on_fal_takes_its_tier_as_an_image_size() {
    sends(vec![
        (
            "fal/seedream-5.5",
            json!({ "resolution": "1.5K", "background": "transparent", "output_format": "png", "extra": { "watermark": true } }),
            vec![],
            "bytedance/seedream/v5.5/text-to-image",
            json!({ "prompt": "a lighthouse", "image_size": "auto_1.5K", "background": "transparent", "output_format": "png", "watermark": true }),
        ),
        (
            "fal/seedream-5.5",
            json!({ "size": "3840x2160" }),
            vec![at("init", A), at("init", B)],
            "bytedance/seedream/v5.5/edit",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 3840, "height": 2160 }, "image_urls": [A, B] }),
        ),
        (
            "fal/seedream-5-pro",
            json!({ "resolution": "1K", "extra": { "enhance_prompt_mode": "fast" } }),
            vec![at("init", A)],
            "bytedance/seedream/v5/pro/edit",
            json!({ "prompt": "a lighthouse", "image_size": "auto_1K", "enhance_prompt_mode": "fast", "image_urls": [A] }),
        ),
        ("fal/seedream-5-flash", json!({}), vec![], "bytedance/seedream/v5/flash/text-to-image", json!({ "prompt": "a lighthouse" })),
        (
            "fal/seedream-5-lite",
            json!({ "resolution": "3K" }),
            vec![],
            "bytedance/seedream/v5/lite/text-to-image",
            json!({ "prompt": "a lighthouse", "image_size": "auto_3K" }),
        ),
        (
            "fal/seedream-4.5",
            json!({ "resolution": "4K", "seed": 3 }),
            vec![at("init", A)],
            "fal-ai/bytedance/seedream/v4.5/edit",
            json!({ "prompt": "a lighthouse", "image_size": "auto_4K", "seed": 3, "image_urls": [A] }),
        ),
    ])
    .await;
    refuses(vec![("fal/seedream-5.5", json!({ "resolution": "2K", "size": "2048x2048" }), vec![], "send a size or a resolution, not both")]).await;
}

/// Ideogram on fal: the image to edit alone as `image_url`, up to four others
/// as `reference_image_urls`, and a mask as `mask_url` ("Black edits, white
/// preserves"). "Outputs larger than 2048x2048 in area are billed at the 4K
/// price", and an edit takes its source's size unless told one, so a source
/// over that is asked for its own shape at it.
#[tokio::test]
async fn ideogram_on_fal_names_the_image_it_edits() {
    let (id, text, edit) = ("fal/ideogram-4.6", "ideogram/v4.6", "ideogram/v4.6/edit");
    let (small, large) = (|| inline("init", 640, 480), || inline("init", 4000, 3000));
    sends(vec![
        (
            id,
            json!({ "size": "4096x2304", "quality": "high", "background": "opaque", "seed": 7, "extra": { "enable_prompt_expansion": false } }),
            vec![],
            text,
            json!({ "prompt": "a lighthouse", "image_size": { "width": 4096, "height": 2304 }, "quality": "high", "background": "opaque", "seed": 7, "enable_prompt_expansion": false }),
        ),
        (id, json!({ "quality": "very_low" }), vec![at("reference", B), small()], edit, json!({ "prompt": "a lighthouse", "quality": "very_low", "image_url": data_uri(&small()), "reference_image_urls": [B] })),
        (id, json!({ "extra": { "edit_precision": "high" } }), vec![small(), at("mask", M)], edit, json!({ "prompt": "a lighthouse", "edit_precision": "high", "image_url": data_uri(&small()), "mask_url": M })),
        // 4000 x 3000 at 2048² in area is 2364.8 x 1773.6: 4:3 or squarer, in multiples of 32.
        (id, json!({}), vec![large()], edit, json!({ "prompt": "a lighthouse", "image_url": data_uri(&large()), "image_size": { "width": 2336, "height": 1760 } })),
        // Its size changes no price on 4.5.
        ("fal/ideogram-4.5", json!({}), vec![at("init", A), at("reference", B)], "ideogram/v4.5/edit", json!({ "prompt": "a lighthouse", "image_url": A, "reference_image_urls": [B] })),
        ("fal/ideogram-4.5", json!({ "size": "2560x1440", "quality": "low" }), vec![], "ideogram/v4.5", json!({ "prompt": "a lighthouse", "image_size": { "width": 2560, "height": 1440 }, "quality": "low" })),
    ])
    .await;
    refuses(vec![
        (id, json!({}), vec![at("reference", B)], "send the image to edit with role init"),
        (id, json!({ "size": "1024x1024" }), vec![small(), at("mask", M)], "with a mask the output keeps the image's own size"),
        (id, json!({ "quality": "very_low", "size": "4096x2304" }), vec![], "quality very_low makes at most 2048x2048 pixels"),
        (id, json!({ "extra": { "enable_prompt_expansion": true } }), vec![small()], "an edit takes no enable_prompt_expansion"),
        (id, json!({ "extra": { "edit_precision": "high" } }), vec![], "edit_precision is for an edit"),
        (id, json!({ "size": "1024x1024", "extra": { "edit_precision": "high" } }), vec![small()], "edit_precision high keeps the image's size"),
        ("fal/ideogram-4.5", json!({ "quality": "very_low" }), vec![], "quality very_low is for an edit"),
    ])
    .await;
    // Only its bytes show a masked source is larger than 2K, and fal lets no size go with a mask.
    let server = images_queue().await;
    let (b, e) = request(id, "a red door", json!({}));
    let err = provider(&server).generate(&row(&catalog(), id), &b, &e, &with(vec![large(), at("mask", M)])).await.expect_err("a masked 12 MP source");
    assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains("at most 4194304 pixels")), "{err:?}");
    assert_eq!(posts(&server).await, 0);
}

/// Meta's Muse Image 2 on fal: an exact `image_size` "Takes precedence over
/// `aspect_ratio`", so the two don't go together.
#[tokio::test]
async fn muse_image_on_fal_takes_a_size_or_a_ratio() {
    sends(vec![
        (
            "fal/muse-image-2",
            json!({ "aspect_ratio": "16:9", "output_format": "png" }),
            vec![],
            "meta/muse-image-2",
            json!({ "prompt": "a lighthouse", "aspect_ratio": "16:9", "output_format": "png" }),
        ),
        (
            "fal/muse-image-2",
            json!({ "size": "1024x1536" }),
            vec![at("init", A)],
            "meta/muse-image-2/edit",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 1024, "height": 1536 }, "image_urls": [A] }),
        ),
    ])
    .await;
    refuses(vec![("fal/muse-image-2", json!({ "aspect_ratio": "16:9", "size": "1024x1024" }), vec![], "send a size or an aspect_ratio, not both")]).await;
}

/// xAI's Grok Imagine on fal: the tier in lower case ("1k", "2k"), and the
/// images to edit as `image_urls`.
#[tokio::test]
async fn grok_imagine_on_fal_takes_a_lower_case_tier() {
    sends(vec![
        (
            "fal/grok-imagine-image-2.0",
            json!({ "resolution": "2K", "quality": "low", "aspect_ratio": "19.5:9", "output_format": "png" }),
            vec![],
            "xai/grok-imagine-image/v2.0/text-to-image",
            json!({ "prompt": "a lighthouse", "resolution": "2k", "quality": "low", "aspect_ratio": "19.5:9", "output_format": "png" }),
        ),
        (
            "fal/grok-imagine-image-2.0",
            json!({}),
            vec![at("init", A), at("init", B)],
            "xai/grok-imagine-image/v2.0/edit",
            json!({ "prompt": "a lighthouse", "image_urls": [A, B] }),
        ),
        (
            "fal/grok-imagine-image-quality",
            json!({ "resolution": "1K" }),
            vec![at("init", A)],
            "xai/grok-imagine-image/quality/edit",
            json!({ "prompt": "a lighthouse", "resolution": "1k", "image_urls": [A] }),
        ),
    ])
    .await;
}

/// Alibaba's image models on fal. Qwen-Image 3's price turns on its size, so
/// an edit that names none is asked for its image's shape at 1K. Wan 2.7 costs
/// one price, and only its edits take `enable_prompt_expansion`.
#[tokio::test]
async fn qwen_image_and_wan_on_fal_are_sent_dashscopes_fields() {
    let photo = || inline("init", 1600, 900);
    sends(vec![
        (
            "fal/qwen-image-3",
            json!({ "size": "2048x2048", "negative_prompt": "fog", "seed": 7, "output_format": "webp", "extra": { "enable_prompt_expansion": false } }),
            vec![],
            "alibaba/qwen-image-3/text-to-image",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 2048, "height": 2048 }, "negative_prompt": "fog", "seed": 7, "output_format": "webp", "enable_prompt_expansion": false }),
        ),
        ("fal/qwen-image-3", json!({}), vec![photo()], "alibaba/qwen-image-3/edit", json!({ "prompt": "a lighthouse", "image_urls": [data_uri(&photo())], "image_size": { "width": 1360, "height": 768 } })),
        ("fal/wan-2.7-image", json!({ "size": "1536x1024", "negative_prompt": "fog" }), vec![], "fal-ai/wan/v2.7/text-to-image", json!({ "prompt": "a lighthouse", "image_size": { "width": 1536, "height": 1024 }, "negative_prompt": "fog" })),
        ("fal/wan-2.7-image-pro", json!({ "extra": { "enable_prompt_expansion": false } }), vec![at("init", A), at("init", B)], "fal-ai/wan/v2.7/pro/edit", json!({ "prompt": "a lighthouse", "image_urls": [A, B], "enable_prompt_expansion": false })),
    ])
    .await;
    refuses(vec![("fal/wan-2.7-image", json!({ "extra": { "enable_prompt_expansion": true } }), vec![], "enable_prompt_expansion is for an edit")]).await;
}

/// Kling's image models on fal: 4.0 and O3 take a list, 3.0 one `image_url`,
/// and 3.0's negative prompt is its text endpoint's alone. With 8 or more
/// images 4.0's prompt is held to 4,200 characters, which it takes in any
/// language.
#[tokio::test]
async fn kling_images_on_fal_go_to_each_versions_own_endpoint() {
    sends(vec![
        (
            "fal/kling-image-v4",
            json!({ "resolution": "4K", "aspect_ratio": "21:9" }),
            vec![],
            "kling/v4/text-to-image",
            json!({ "prompt": "a lighthouse", "resolution": "4K", "aspect_ratio": "21:9" }),
        ),
        (
            "fal/kling-image-v4",
            json!({}),
            vec![at("init", A), at("init", B)],
            "kling/v4/image-to-image",
            json!({ "prompt": "a lighthouse", "image_urls": [A, B] }),
        ),
        (
            "fal/kling-image-v3",
            json!({ "resolution": "2K", "negative_prompt": "fog", "output_format": "webp" }),
            vec![],
            "fal-ai/kling-image/v3/text-to-image",
            json!({ "prompt": "a lighthouse", "resolution": "2K", "negative_prompt": "fog", "output_format": "webp" }),
        ),
        (
            "fal/kling-image-v3",
            json!({ "aspect_ratio": "3:2" }),
            vec![at("init", A)],
            "fal-ai/kling-image/v3/image-to-image",
            json!({ "prompt": "a lighthouse", "aspect_ratio": "3:2", "image_url": A }),
        ),
        (
            "fal/kling-image-o3",
            json!({ "resolution": "4K" }),
            vec![at("init", A), at("init", B)],
            "fal-ai/kling-image/o3/image-to-image",
            json!({ "prompt": "a lighthouse", "resolution": "4K", "image_urls": [A, B] }),
        ),
    ])
    .await;
    refuses(vec![("fal/kling-image-v3", json!({ "negative_prompt": "fog" }), vec![at("init", A)], "an edit takes no negative_prompt")]).await;
    let (server, schema) = (images_queue().await, row(&catalog(), "fal/kling-image-v4"));
    let p = provider(&server);
    for (images, long, taken) in [(7, 4201, true), (8, 4200, true), (8, 4201, false)] {
        let (b, e) = request(&schema.id, &"y".repeat(long), json!({}));
        let answer = p.generate(&schema, &b, &e, &with((0..images).map(|_| at("init", A)).collect())).await;
        assert_eq!(answer.is_ok(), taken, "{images} images, {long} characters: {:?}", answer.err());
    }
}

/// Microsoft's MAI-Image on fal: "Each side must be at least 768 pixels", so
/// an edit that names no size keeps its image's shape up to 16:9.
#[tokio::test]
async fn mai_image_on_fal_keeps_an_edit_to_sizes_it_makes() {
    let (id, edit) = ("fal/mai-image-2.7", "microsoft/mai-image-2.7/edit");
    let tall = || inline("init", 500, 1500);
    sends(vec![
        (
            id,
            json!({ "size": "1536x1024", "background": "transparent", "output_format": "webp" }),
            vec![],
            "microsoft/mai-image-2.7/text-to-image",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 1536, "height": 1024 }, "background": "transparent", "output_format": "webp" }),
        ),
        (
            id,
            json!({}),
            vec![tall()],
            edit,
            json!({ "prompt": "a lighthouse", "image_urls": [data_uri(&tall())], "image_size": { "width": 768, "height": 1360 } }),
        ),
        ("fal/mai-image-2.7-flash", json!({}), vec![], "microsoft/mai-image-2.7/flash/text-to-image", json!({ "prompt": "a lighthouse" })),
        (
            "fal/mai-image-2.7-flash",
            json!({ "size": "2048x2048" }),
            vec![tall()],
            "microsoft/mai-image-2.7/flash/edit",
            json!({ "prompt": "a lighthouse", "image_urls": [data_uri(&tall())], "image_size": { "width": 2048, "height": 2048 } }),
        ),
    ])
    .await;
}

/// MiniMax's H3 Image and Krea on fal. H3's edit has no
/// `enable_prompt_expansion`; Krea 3's text-to-image has no `ultra`
/// reasoning; and Krea 2 takes images only as style references.
#[tokio::test]
async fn h3_image_and_krea_on_fal_are_sent_their_own_fields() {
    sends(vec![
        ("fal/minimax-h3-image", json!({ "size": "4096x4096", "output_format": "jpeg", "extra": { "enable_prompt_expansion": false } }), vec![], "minimax/h3-image/text-to-image", json!({ "prompt": "a lighthouse", "image_size": { "width": 4096, "height": 4096 }, "output_format": "jpeg", "enable_prompt_expansion": false })),
        ("fal/minimax-h3-image", json!({}), vec![at("init", A)], "minimax/h3-image/edit", json!({ "prompt": "a lighthouse", "image_urls": [A] })),
        ("fal/minimax-h3-image-highspeed", json!({}), vec![at("init", A)], "minimax/h3-image/highspeed/edit", json!({ "prompt": "a lighthouse", "image_urls": [A] })),
        (
            "fal/krea-3",
            json!({ "size": "1024x1024", "negative_prompt": "fog", "seed": 7, "extra": { "reasoning_level": "high" } }),
            vec![],
            "krea/v3/text-to-image",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 1024, "height": 1024 }, "negative_prompt": "fog", "seed": 7, "reasoning_level": "high" }),
        ),
        ("fal/krea-3", json!({ "extra": { "reasoning_level": "ultra" } }), vec![at("init", A), at("init", B)], "krea/v3/edit", json!({ "prompt": "a lighthouse", "image_urls": [A, B], "reasoning_level": "ultra" })),
        ("fal/krea-2-large", json!({ "aspect_ratio": "2.35:1", "extra": { "creativity": "high", "movement": -20 } }), vec![], "krea/v2/large/text-to-image", json!({ "prompt": "a lighthouse", "aspect_ratio": "2.35:1", "creativity": "high", "movement": -20 })),
        ("fal/krea-2-medium", json!({}), vec![at("style", A), at("style", B)], "krea/v2/medium/text-to-image", json!({ "prompt": "a lighthouse", "image_style_references": [{ "image_url": A }, { "image_url": B }] })),
        ("fal/krea-2-medium-turbo", json!({ "seed": 7 }), vec![], "krea/v2/medium/turbo/text-to-image", json!({ "prompt": "a lighthouse", "seed": 7 })),
    ])
    .await;
    refuses(vec![
        ("fal/minimax-h3-image", json!({ "extra": { "enable_prompt_expansion": false } }), vec![at("init", A)], "an edit takes no enable_prompt_expansion"),
        ("fal/krea-3", json!({ "extra": { "reasoning_level": "ultra" } }), vec![], "reasoning_level ultra is for an edit"),
    ])
    .await;
}

/// Luma's Uni-1 on fal: references alone guide a new image, on the text
/// endpoint; beside an image to edit they go to its edit endpoint, which has
/// no `aspect_ratio`.
#[tokio::test]
async fn uni_1_on_fal_edits_only_an_init_image() {
    sends(vec![
        (
            "fal/luma-uni-1",
            json!({ "aspect_ratio": "3:1", "style": "manga", "output_format": "png" }),
            vec![],
            "luma/agent/uni-1/v1/text-to-image",
            json!({ "prompt": "a lighthouse", "aspect_ratio": "3:1", "style": "manga", "output_format": "png" }),
        ),
        (
            "fal/luma-uni-1",
            json!({ "aspect_ratio": "2:3" }),
            vec![at("reference", A), at("reference", B)],
            "luma/agent/uni-1/v1/text-to-image",
            json!({ "prompt": "a lighthouse", "aspect_ratio": "2:3", "reference_image_urls": [A, B] }),
        ),
        (
            "fal/luma-uni-1-max",
            json!({}),
            vec![at("reference", B), at("init", A)],
            "luma/agent/uni-1/v1/max/edit",
            json!({ "prompt": "a lighthouse", "image_url": A, "reference_image_urls": [B] }),
        ),
        ("fal/luma-uni-1-max", json!({}), vec![], "luma/agent/uni-1/v1/max", json!({ "prompt": "a lighthouse" })),
    ])
    .await;
    refuses(vec![("fal/luma-uni-1", json!({ "aspect_ratio": "2:3" }), vec![at("init", A)], "an edit takes no aspect_ratio")]).await;
}

/// The models fal bills by the megapixel are never left to pick their own
/// size: a request that names none asks for about one. Hunyuan Image 3's
/// `auto` would let the model choose, and Qwen-Image Edit and Z-Image would
/// take the image's own.
#[tokio::test]
async fn a_model_billed_by_the_megapixel_is_always_told_its_size() {
    let photo = || inline("init", 4000, 3000);
    let sent = data_uri(&photo());
    let shape = json!({ "width": 1168, "height": 880 });
    let square = json!({ "width": 1024, "height": 1024 });
    sends(vec![
        (
            "fal/hunyuan-image-3",
            json!({ "guidance_scale": 5.0 }),
            vec![],
            "fal-ai/hunyuan-image/v3/instruct/text-to-image",
            json!({ "prompt": "a lighthouse", "guidance_scale": 5.0, "image_size": square }),
        ),
        (
            "fal/hunyuan-image-3",
            json!({}),
            vec![photo()],
            "fal-ai/hunyuan-image/v3/instruct/edit",
            json!({ "prompt": "a lighthouse", "image_urls": [sent.clone()], "image_size": shape.clone() }),
        ),
        (
            "fal/qwen-image-edit-2511",
            json!({ "steps": 20, "negative_prompt": "fog" }),
            vec![photo()],
            "fal-ai/qwen-image-edit-2511",
            json!({ "prompt": "a lighthouse", "num_inference_steps": 20, "negative_prompt": "fog", "image_urls": [sent.clone()], "image_size": shape.clone() }),
        ),
        (
            "fal/z-image-turbo",
            json!({ "strength": 0.4 }),
            vec![photo()],
            "fal-ai/z-image/turbo/image-to-image",
            json!({ "prompt": "a lighthouse", "strength": 0.4, "image_url": sent.clone(), "image_size": shape.clone() }),
        ),
        (
            "fal/z-image-turbo",
            json!({}),
            vec![at("mask", M), photo()],
            "fal-ai/z-image/turbo/inpaint",
            json!({ "prompt": "a lighthouse", "image_url": sent, "mask_image_url": M, "image_size": shape }),
        ),
        (
            "fal/z-image-turbo",
            json!({ "size": "1536x1024", "extra": { "enable_prompt_expansion": true } }),
            vec![],
            "fal-ai/z-image/turbo",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 1536, "height": 1024 }, "enable_prompt_expansion": true }),
        ),
        (
            "fal/qwen-image-2512",
            json!({ "size": "2048x1024", "seed": 7 }),
            vec![],
            "fal-ai/qwen-image-2512",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 2048, "height": 1024 }, "seed": 7 }),
        ),
    ])
    .await;
    refuses(vec![("fal/z-image-turbo", json!({ "strength": 0.4 }), vec![], "strength is for an edit")]).await;
}

/// The rest of the open models, and Vidu, each with its own name for its
/// references.
#[tokio::test]
async fn vidu_hidream_and_ernie_on_fal_are_sent_their_own_fields() {
    sends(vec![
        (
            "fal/vidu-q2-image",
            json!({ "aspect_ratio": "9:16", "seed": 7 }),
            vec![],
            "fal-ai/vidu/q2/text-to-image",
            json!({ "prompt": "a lighthouse", "aspect_ratio": "9:16", "seed": 7 }),
        ),
        (
            "fal/vidu-q2-image",
            json!({}),
            vec![at("reference", A), at("reference", B)],
            "fal-ai/vidu/q2/reference-to-image",
            json!({ "prompt": "a lighthouse", "reference_image_urls": [A, B] }),
        ),
        (
            "fal/hidream-o1-image",
            json!({ "steps": 40, "guidance_scale": 4.0 }),
            vec![],
            "fal-ai/hidream-o1-image",
            json!({ "prompt": "a lighthouse", "num_inference_steps": 40, "guidance_scale": 4.0 }),
        ),
        (
            "fal/hidream-o1-image-dev",
            json!({ "extra": { "keep_original_aspect": true } }),
            vec![at("init", A)],
            "fal-ai/hidream-o1-image/dev/edit",
            json!({ "prompt": "a lighthouse", "keep_original_aspect": true, "reference_image_urls": [A] }),
        ),
        ("fal/ernie-image", json!({ "negative_prompt": "fog" }), vec![], "fal-ai/ernie-image", json!({ "prompt": "a lighthouse", "negative_prompt": "fog" })),
        (
            "fal/ernie-image-turbo",
            json!({ "size": "1024x2048" }),
            vec![],
            "fal-ai/ernie-image/turbo",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 1024, "height": 2048 } }),
        ),
    ])
    .await;
}

// ─── Operations on one image ──────────────────────────────────────────────────

/// Topaz's upscalers on fal take a factor (1 to 4), and bill by the output's
/// megapixels, which only the image's bytes can tell. litegen's tier picks the
/// factor: the output is 2K or 4K whatever the image's size, at the tier's
/// price, and never more than 4 times as wide. An image already that large is
/// refused, as is one the fixed 4x of the transparent upscaler would take past
/// the 24 megapixels its price is for.
#[tokio::test]
async fn topaz_on_fal_is_told_the_factor_that_makes_the_tier() {
    let of = |w: u32, h: u32| inline("init", w, h);
    let sent = |w: u32, h: u32| data_uri(&inline("init", w, h));
    sends(vec![
        // 1000 x 750 to 3.96 megapixels is 2.297x.
        (
            "fal/topaz-upscale-precision",
            json!({ "extra": { "model": "Text Refine", "sharpen": 0.5 } }),
            vec![of(1000, 750)],
            "topaz/upscale/image/precision",
            json!({ "image_url": sent(1000, 750), "upscale_factor": 2.297, "model": "Text Refine", "sharpen": 0.5 }),
        ),
        // 2000 x 1500 to 15.9 megapixels is 2.302x.
        (
            "fal/topaz-upscale-creative",
            json!({ "resolution": "4K", "output_format": "png", "extra": { "creativity": 3 } }),
            vec![of(2000, 1500)],
            "topaz/upscale/image/creative",
            json!({ "image_url": sent(2000, 1500), "upscale_factor": 2.302, "output_format": "png", "creativity": 3 }),
        ),
        // 100 x 100 can only be 400 x 400.
        (
            "fal/topaz-upscale-generative",
            json!({ "resolution": "4K" }),
            vec![of(100, 100)],
            "topaz/upscale/image/generative",
            json!({ "image_url": sent(100, 100), "upscale_factor": 4.0 }),
        ),
        ("fal/topaz-upscale-transparent", json!({}), vec![of(1024, 1024)], "topaz/upscale/image/transparent", json!({ "image_url": sent(1024, 1024) })),
    ])
    .await;
    let reg = catalog();
    let server = images_queue().await;
    for (id, fields, image, says) in [
        ("fal/topaz-upscale-precision", json!({}), of(2048, 2048), "is already 2K: ask for 4K"),
        ("fal/topaz-upscale-creative", json!({ "resolution": "4K" }), of(4096, 4096), "is already 4K"),
        ("fal/topaz-upscale-transparent", json!({}), of(1300, 1300), "at most 1500000 pixels"),
    ] {
        let (b, e) = request(id, "", fields);
        let err = provider(&server).generate(&row(&reg, id), &b, &e, &with(vec![image])).await.expect_err(says);
        assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains(says)), "{id}: {err:?}");
    }
    assert_eq!(posts(&server).await, 0, "nothing was sent");
}

/// The other operations: Nano Banana 3's upsampler takes a list of one image,
/// Ideogram's object removal an image and a mask whose "White pixels are
/// removed", Ideogram's background replacement its speed in upper case, and
/// Pixelcut's expander the pixels to add on each side under their own names.
#[tokio::test]
async fn operations_on_fal_are_sent_only_their_own_fields() {
    sends(vec![
        (
            "fal/nano-banana-3-upscale",
            json!({ "resolution": "4K", "output_format": "webp" }),
            vec![at("init", A)],
            "google/nano-banana-3/upsample",
            json!({ "resolution": "4K", "output_format": "webp", "image_urls": [A] }),
        ),
        (
            "fal/ideogram-object-removal",
            json!({}),
            vec![at("mask", M), at("init", A)],
            "fal-ai/ideogram/object-removal",
            json!({ "image_url": A, "mask_url": M }),
        ),
        (
            "fal/ideogram-replace-background",
            json!({ "quality": "turbo", "seed": 7 }),
            vec![at("style", B), at("init", A)],
            "fal-ai/ideogram/v3/replace-background",
            json!({ "prompt": "a lighthouse", "rendering_speed": "TURBO", "seed": 7, "image_url": A, "image_urls": [B] }),
        ),
        (
            "fal/pixelcut-expand",
            json!({ "expand": { "left": 64, "bottom": 32 }, "output_format": "png" }),
            vec![at("init", A)],
            "pixelcut/expand",
            json!({ "image_url": A, "left": 64, "top": 0, "right": 0, "bottom": 32, "output_format": "png" }),
        ),
        (
            "fal/google-virtual-try-on",
            json!({}),
            vec![at("reference", B), at("init", A)],
            "google/virtual-try-on",
            json!({ "person_image_url": A, "product_image_url": B }),
        ),
    ])
    .await;
    refuses(vec![
        ("fal/ideogram-object-removal", json!({}), vec![at("init", A)], "send a mask, or a region to edit"),
        ("fal/pixelcut-expand", json!({}), vec![at("init", A)], "at least one side"),
        ("fal/pixelcut-expand", json!({ "expand": { "left": 0 } }), vec![at("init", A)], "at least one side"),
    ])
    .await;
}

/// Pixelcut's and Ideogram's background removal run in one call, as the other
/// cutouts on fal do, and are sent only the image.
#[tokio::test]
async fn pixelcut_and_ideogram_cutouts_on_fal_run_in_one_call() {
    let server = MockServer::start().await;
    let reg = catalog();
    let cutout = json!({ "image": { "url": "data:image/png;base64,Q1VU", "content_type": "image/png" } });
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(cutout)).mount(&server).await;
    for (id, endpoint) in
        [("fal/pixelcut-remove-background", "pixelcut/background-removal"), ("fal/ideogram-remove-background", "fal-ai/ideogram/remove-background")]
    {
        let schema = row(&reg, id);
        let p = provider(&server);
        assert!(!p.resumable(&schema), "{id} answers in the call");
        let (b, e) = request(id, "", json!({}));
        assert_eq!(p.generate(&schema, &b, &e, &with(vec![at("init", A)])).await.expect(id).data, b"CUT");
        assert_eq!(submitted(&server).await, (endpoint.to_string(), json!({ "image_url": A, "sync_mode": true })), "{id}");
    }
}

/// Nano Banana 3 segments by name: the prompt's words go as one of `objects`,
/// and the cutout comes back where it was ("`original` preserves canvas
/// coordinates"). Its alpha is the mask: a dark object is as selected as a
/// bright one. Points and boxes, which only SAM takes, never reach it.
#[tokio::test]
async fn nano_banana_3_on_fal_segments_what_a_prompt_names() {
    use crate::providers::SegmentationInput;
    let id = "fal/nano-banana-3-segment";
    let schema = row(&catalog(), id);
    // A black object, 2 x 2, in the corner of a transparent 4 x 4 cutout.
    let cutout = image::RgbaImage::from_fn(4, 4, |x, y| image::Rgba([0, 0, 0, if x < 2 && y < 2 { 255 } else { 0 }]));
    let mut png = Vec::new();
    cutout.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let server = MockServer::start().await;
    let base = format!("{}/google/nano-banana-3/requests/r1", server.uri());
    Mock::given(method("POST"))
        .and(path("/google/nano-banana-3/segment"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r1", "status_url": format!("{base}/status"), "response_url": base })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/google/nano-banana-3/requests/r1/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "COMPLETED" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/google/nano-banana-3/requests/r1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "images": [{ "url": format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png)) }], "description": "" }),
        ))
        .mount(&server)
        .await;
    let input = |prompts: Value| SegmentationInput {
        image: png.clone().into(),
        content_type: "image/png".into(),
        width: 4,
        height: 4,
        prompts: serde_json::from_value(prompts).unwrap(),
        max_masks: 1,
    };
    let masks = provider(&server).segment(&schema, &input(json!([{ "type": "text", "text": "the red car" }]))).await.expect("segmented");
    assert_eq!(masks.len(), 1);
    let mask = image::load_from_memory(&masks[0].bytes).unwrap().to_luma8();
    assert_eq!(mask.enumerate_pixels().map(|(x, y, p)| (p[0] > 127) == (x < 2 && y < 2)).filter(|right| *right).count(), 16, "white where the object is");
    let (_, body) = submitted(&server).await;
    assert!(body["image_url"].as_str().unwrap().starts_with("data:image/png;base64,"), "{body}");
    assert_eq!((&body["objects"], &body["placement"], &body["resolution"]), (&json!(["the red car"]), &json!("original"), &json!("2K")), "{body}");
    let err = provider(&server).segment(&schema, &input(json!([{ "type": "point", "x": 1, "y": 1 }]))).await.unwrap_err();
    assert!(matches!(&err, ProviderError::InvalidRequest(why) if why.contains("text prompt")), "{err:?}");
}

/// Kling 4.0's long page is one endpoint with two skills: product photos
/// (init) make an "ecommerce" page of a chosen length, and anything else a
/// "webpage", after a style and around a subject.
#[tokio::test]
async fn klings_long_page_on_fal_picks_its_skill_from_the_images() {
    let (id, at_fal) = ("fal/kling-image-v4-long", "kling/v4/long-image");
    sends(vec![
        (id, json!({}), vec![], at_fal, json!({ "prompt": "a lighthouse", "skill": "webpage" })),
        (
            id,
            json!({ "extra": { "length": "long" } }),
            vec![at("init", A), at("init", B)],
            at_fal,
            json!({ "prompt": "a lighthouse", "skill": "ecommerce", "length": "long", "image_urls": [A, B] }),
        ),
        (
            id,
            json!({}),
            vec![at("subject", B), at("style", A)],
            at_fal,
            json!({ "prompt": "a lighthouse", "skill": "webpage", "style_image_url": A, "subject_image_url": B }),
        ),
    ])
    .await;
    refuses(vec![
        (id, json!({ "extra": { "length": "short" } }), vec![], "length is an ecommerce page's"),
        (id, json!({ "extra": { "length": "short" } }), vec![at("style", A)], "length is an ecommerce page's"),
    ])
    .await;
}

/// Ideogram Vector, which draws and traces SVGs, and the open models beside
/// the ones above: Krea 2 Turbo, whose style references have an endpoint of
/// their own, and Z-Image Base, which takes none.
#[tokio::test]
async fn ideogram_vector_and_the_open_bases_on_fal_are_sent_their_own_fields() {
    sends(vec![
        (
            "fal/ideogram-vector",
            json!({ "quality": "high", "aspect_ratio": "16:10", "seed": 7 }),
            vec![at("init", A), at("init", B)],
            "ideogram/vector/text-to-vector",
            json!({ "prompt": "a lighthouse", "quality": "high", "aspect_ratio": "16:10", "seed": 7, "image_urls": [A, B] }),
        ),
        ("fal/ideogram-vector", json!({}), vec![], "ideogram/vector/text-to-vector", json!({ "prompt": "a lighthouse" })),
        (
            "fal/ideogram-vectorize",
            json!({ "extra": { "mode": "simple" } }),
            vec![at("init", A)],
            "ideogram/vector/image-to-vector",
            json!({ "image_url": A, "mode": "simple" }),
        ),
        (
            "fal/krea-2-turbo",
            json!({ "size": "1536x1024" }),
            vec![],
            "fal-ai/krea-2/turbo",
            json!({ "prompt": "a lighthouse", "image_size": { "width": 1536, "height": 1024 } }),
        ),
        (
            "fal/krea-2-turbo",
            json!({ "extra": { "style_scale": 2.0 } }),
            vec![at("style", A), at("style", B)],
            "fal-ai/krea-2/turbo/style",
            json!({ "prompt": "a lighthouse", "style_scale": 2.0, "reference_image_urls": [A, B] }),
        ),
        (
            "fal/z-image-base",
            json!({ "steps": 40, "guidance_scale": 5.0, "negative_prompt": "fog" }),
            vec![],
            "fal-ai/z-image/base",
            json!({ "prompt": "a lighthouse", "num_inference_steps": 40, "guidance_scale": 5.0, "negative_prompt": "fog" }),
        ),
    ])
    .await;
    refuses(vec![("fal/krea-2-turbo", json!({ "extra": { "style_scale": 2.0 } }), vec![], "style_scale is for an edit")]).await;
}

/// `extra` can't replace a field the adapter writes, and the filter that keeps
/// it out is silent: a row that lets one through would lose it.
#[test]
fn no_resold_row_lets_through_a_field_the_adapter_writes() {
    let reg = catalog();
    for m in super::resold::MODELS {
        let row = row(&reg, &format!("fal/{}", m.id));
        let lost: Vec<&String> = row.extra_allowlist.iter().filter(|k| super::OWNED_FIELDS.contains(&k.as_str())).collect();
        assert!(lost.is_empty(), "{}: {lost:?} would never be sent", row.id);
    }
}
