//! Base64 references for URL-only vendors (PixelGenie L4): a caller with no
//! public host sends its image inline; a vendor that refuses `data:` URIs gets
//! it at an unguessable litegen URL that answers for an hour and outlives the
//! request; one that takes `data:` URIs keeps getting them.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use litegen::db::testing::TestStore;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::harness;

fn png() -> Vec<u8> {
    litegen::providers::image::visual_mock::generate_visual_image_png("a knight")
}

async fn post(app: &axum::Router, at: &str, body: Value) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(Request::post(at).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn with_ref(model: &str, image: &[u8]) -> Value {
    json!({
        "model": model,
        "prompt": "the same knight, at dusk",
        "reference_images": [{ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(image), "role": "init" }],
    })
}

#[tokio::test]
async fn a_url_only_vendor_fetches_the_upload_from_an_unguessable_litegen_url() {
    let dir = tempfile::tempdir().unwrap().keep();
    let (app, _db) = harness::app_with(&dir, |cfg| cfg.server.public_base_url = Some("https://litegen.example.com".into())).await;
    let image = png();
    let (status, resp) = post(&app, "/v1/images/generations", with_ref("mock/url-only-image", &image)).await;
    assert_eq!(status, StatusCode::OK, "{resp}");

    let url = litegen::providers::image::mock::last_ref_url().expect("the vendor got a URL");
    let token = url.strip_prefix("https://litegen.example.com/v1/refs/").unwrap_or_else(|| panic!("{url}"));
    assert!(token.len() >= 40, "unguessable: {token}");
    let expiry: i64 = token.split('-').next().unwrap().parse().unwrap();
    assert!(expiry <= chrono::Utc::now().timestamp() + 3600, "within the hour");

    // After the request returned, as an async vendor fetches it.
    let resp = app.clone().oneshot(Request::get(format!("/v1/refs/{token}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    // Served on litegen's own origin, so never as anything but the image its
    // bytes are: no sniffing, and sandboxed if a browser renders it.
    let h = resp.headers().clone();
    assert_eq!(h.get("content-type").and_then(|v| v.to_str().ok()), Some("image/png"));
    assert_eq!(h.get("x-content-type-options").and_then(|v| v.to_str().ok()), Some("nosniff"));
    assert_eq!(h.get("content-security-policy").and_then(|v| v.to_str().ok()), Some("sandbox"));
    assert_eq!(resp.headers()["content-type"], "image/png");
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    assert_eq!(bytes.as_ref(), image.as_slice());

    let resp = app.clone().oneshot(Request::get("/v1/refs/1-guessed.png").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// A vendor that asks for a part of a published image, as one that takes up a
/// download again does, gets that part, as from every other file route.
#[tokio::test]
async fn a_published_reference_answers_a_range_as_every_file_does() {
    let dir = tempfile::tempdir().unwrap();
    let token = format!("{}-{}.png", chrono::Utc::now().timestamp() + 600, "x".repeat(43));
    std::fs::create_dir_all(dir.path().join("litegen/refs")).unwrap();
    std::fs::write(dir.path().join("litegen/refs").join(&token), png()).unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let whole = png();
    for (range, status, content_range, bytes) in [
        ("bytes=1-3", StatusCode::PARTIAL_CONTENT, format!("bytes 1-3/{}", whole.len()), Some(&whole[1..=3])),
        ("bytes=99999999-", StatusCode::RANGE_NOT_SATISFIABLE, format!("bytes */{}", whole.len()), None),
    ] {
        let resp = app.clone().oneshot(Request::get(format!("/v1/refs/{token}")).header("range", range).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!((resp.status(), resp.headers().get("content-range").and_then(|v| v.to_str().ok())), (status, Some(content_range.as_str())), "{range}");
        let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
        assert!(bytes.is_none_or(|bytes| body.as_ref() == bytes), "{range}: {body:?}");
    }
}

#[tokio::test]
async fn with_no_public_address_a_url_only_vendor_is_refused_before_billing() {
    let (app, db) = harness::app_with_mock_3d().await; // http://127.0.0.1:…
    let (status, resp) = post(&app, "/v1/images/generations", with_ref("mock/url-only-image", &png())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert!(resp.to_string().contains("public"), "{resp}");
    assert_eq!(db.get_request_logs(1, 10).await.unwrap().0.len(), 0);
}

#[tokio::test]
async fn fal_trellis_still_receives_the_upload_inline_as_a_data_uri() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/fal-ai/trellis"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "r-1" })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap().keep();
    let uri = server.uri();
    let (app, _db) = harness::app_with(&dir, move |cfg| {
        cfg.providers.insert("fal".into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": uri })).unwrap());
    })
    .await;
    let (status, resp) = post(
        &app,
        "/v1/models3d/generations",
        json!({
            "model": "fal/trellis",
            "reference_images": [{ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(png()), "role": "init" }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let sent: Vec<_> = server.received_requests().await.unwrap().into_iter().filter(|r| r.url.path() == "/fal-ai/trellis").collect();
    let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert!(body["image_url"].as_str().is_some_and(|u| u.starts_with("data:image/png;base64,")), "{body}");
}

/// A published reference is never reachable through the asset route, which
/// checks no expiry; and that route serves only litegen's own result files,
/// never anything else under the asset directory or in the bucket.
#[tokio::test]
async fn only_litegens_own_result_files_are_served_from_the_asset_route() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("private")).unwrap();
    std::fs::write(dir.path().join("private/notes.txt"), b"not an asset").unwrap();
    std::fs::create_dir_all(dir.path().join("litegen/refs")).unwrap();
    std::fs::write(dir.path().join("litegen/refs/1-expired.png"), b"\x89PNG").unwrap();
    let (app, _db) = harness::app_with_mock_3d_assets_in(dir.path()).await;
    for key in ["private/notes.txt", "litegen/refs/1-expired.png"] {
        let resp = app.clone().oneshot(Request::get(format!("/v1/models3d/assets/{key}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{key}");
    }
}

/// Any number of references may name one file of a form. The form
/// is charged once, as it arrives, and each copy made of its file for the
/// vendor takes a share of its own.
#[tokio::test]
async fn every_copy_of_a_forms_file_takes_its_share_of_the_servers_memory() {
    let dir = tempfile::tempdir().unwrap();
    // Room for 25 MiB of bodies, and so for 12.5 MiB of what a request names.
    let (app, _db) = harness::app_with(dir.path(), |c| c.backpressure.memory_mb = Some(1)).await;
    let mut file = png();
    file.resize(4 * 1024 * 1024, 0);
    let send = async |views: &[&str]| {
        let refs: Vec<Value> = views.iter().map(|view| json!({ "type": "blob", "value": "photo", "role": format!("view-{view}") })).collect();
        let request = json!({ "model": "mock/all-params-3d", "prompt": "a chair", "reference_images": refs });
        let mut form = format!(
            "--B\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{request}\r\n\
             --B\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .into_bytes();
        form.extend_from_slice(&file);
        form.extend_from_slice(b"\r\n--B--\r\n");
        let req = Request::post("/v1/models3d/generations").header("content-type", "multipart/form-data; boundary=B").body(Body::from(form)).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
    };
    let (status, resp) = send(&["front", "back"]).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let (status, resp) = send(&["front", "back", "left", "right", "top"]).await;
    assert_eq!((status, resp["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_too_large")), "{resp}");
    let (status, resp) = send(&["front", "back"]).await;
    assert_eq!(status, StatusCode::OK, "the refused request gave back what it held: {resp}");
}

/// A picture sent as a `data:` URI under `type: url` is the picture: it is
/// quoted, made and recorded as one sent under `base64`. The job doesn't keep
/// the whole of it as its "URL".
#[tokio::test]
async fn a_data_uri_under_url_is_recorded_as_the_picture_it_is() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let image = png();
    let uri = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&image));
    let ask = json!({ "model": "mock/url-refs-image", "prompt": "at dusk", "reference_images": [{ "type": "url", "value": uri, "role": "init" }] });
    let (status, quote) = post(&app, "/v1/images/cost", ask.clone()).await;
    assert_eq!(status, StatusCode::OK, "{quote}");
    let (status, made) = post(&app, "/v1/images/generations", ask).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let row = Request::get(format!("/v1/generations/{}", made["id"].as_str().unwrap())).body(Body::empty()).unwrap();
    let row: Value = serde_json::from_slice(&axum::body::to_bytes(app.oneshot(row).await.unwrap().into_body(), 1 << 20).await.unwrap()).unwrap();
    let kept = &row["metadata"]["request"]["reference_images"][0];
    assert_eq!(
        (kept["type"].as_str(), kept["bytes"].as_u64(), kept.get("url")),
        (Some("base64"), Some(image.len() as u64), None),
        "{}",
        &row.to_string()[..row.to_string().len().min(800)]
    );
}

// ─── A link of litegen's own, given back to it ───────────────────────────────

/// The first thing in `message` that is JSON: what it says to send instead.
fn way_out(message: &str) -> Value {
    let json = message.find('{').map(|at| &message[at..]).unwrap_or_else(|| panic!("no way out in: {message}"));
    serde_json::Deserializer::from_str(json).into_iter::<Value>().next().unwrap().unwrap_or_else(|e| panic!("{e}: {message}"))
}

async fn finished(app: &axum::Router, at: &str, body: Value) -> Value {
    let (status, made) = post(app, at, body).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    for _ in 0..100 {
        let id = made["id"].as_str().unwrap();
        let resp = app.clone().oneshot(Request::get(format!("{}/{id}", at.trim_end_matches("/generations"))).body(Body::empty()).unwrap()).await.unwrap();
        let now = harness::json_body(resp).await;
        if now["status"] == "completed" {
            return now;
        }
        assert_ne!(now["status"], "failed", "{now}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("it never finished: {made}");
}

/// On one's own computer the link to a picture names that computer, which litegen fetches nothing from. It said only that
/// the address is private. It is still refused, and says how to name the file: by its generation, in every place that
/// litegen reads one, and whoever does as it says gets what they asked for.
#[tokio::test]
async fn a_link_to_a_file_litegen_keeps_is_refused_with_the_way_to_name_it() {
    use litegen::access::AccessMode;
    for mode in [AccessMode::Public, AccessMode::Signed, AccessMode::Private] {
        let dir = tempfile::tempdir().unwrap();
        let (app, _db) = harness::app_with(dir.path(), |cfg| cfg.storage_access.mode = mode).await;
        let (_, picture) = post(&app, "/v1/images/generations", json!({ "model": "mock/image-gen", "prompt": "a knight" })).await;
        let (id, link) = (picture["id"].clone(), picture["data"][0]["url"].clone());
        assert!(link.as_str().is_some_and(|link| link.starts_with("http://127.0.0.1:4000/")), "{mode:?}: {picture}");
        for model in ["mock/base64-refs-image", "mock/multipart-refs-image", "mock/image-gen"] {
            let edit = |reference: &Value| {
                let mut reference = reference.clone();
                reference["role"] = json!("init");
                json!({ "model": model, "prompt": "at dusk", "reference_images": [reference] })
            };
            let (status, refused) = post(&app, "/v1/images/generations", edit(&json!({ "type": "url", "value": link }))).await;
            let error = &refused["error"];
            assert_eq!(
                (status, &error["code"], &error["param"]),
                (StatusCode::BAD_REQUEST, &json!("validation_error"), &json!("reference_images")),
                "{mode:?}, {model}: {refused}"
            );
            let instead = way_out(error["message"].as_str().unwrap());
            assert_eq!(instead, json!({ "type": "generation", "value": id }), "{mode:?}, {model}: {refused}");
            let (status, made) = post(&app, "/v1/images/generations", edit(&instead)).await;
            assert_eq!(status, StatusCode::OK, "{mode:?}, {model}: {made}");
        }

        let clip = finished(&app, "/v1/videos/generations", json!({ "model": "mock/sprite-video", "prompt": "a knight walks", "duration_seconds": 2 })).await;
        let mesh = finished(&app, "/v1/models3d/generations", json!({ "model": "mock/mesh-3d", "prompt": "a crate" })).await;
        for (at, param, link, id, body) in [
            (
                "/v1/videos/generations",
                "source_video",
                &clip["video_url"],
                &clip["id"],
                json!({ "model": "mock/extend-video", "prompt": "he walks on", "direction": "forward", "duration_seconds": 1 }),
            ),
            ("/v1/models3d/generations", "source_model", &mesh["assets"][0]["url"], &mesh["id"], json!({ "model": "mock/rig-3d" })),
        ] {
            let with = |source: Value| {
                let mut body = body.clone();
                body[param] = source;
                body
            };
            let format = if param == "source_video" { "gif" } else { "glb" };
            let (status, refused) = post(&app, at, with(json!({ "type": "url", "value": link, "format": format }))).await;
            let error = &refused["error"];
            assert_eq!(
                (status, &error["code"], &error["param"]),
                (StatusCode::UNPROCESSABLE_ENTITY, &json!("source_unreachable"), &json!(param)),
                "{mode:?}: {refused}"
            );
            let instead = way_out(error["message"].as_str().unwrap());
            assert_eq!(instead, json!({ "type": "generation", "value": id }), "{mode:?}: {refused}");
            let (status, made) = post(&app, at, with(instead)).await;
            assert_eq!(status, StatusCode::OK, "{mode:?}, {param}: {made}");
        }
    }
}

/// A generation's id stands for its first picture. Another one of its pictures is named by an upload, or the edit would
/// be of the wrong one, and nobody told. Any other address is refused as before, and names its field too.
#[tokio::test]
async fn a_link_to_a_later_picture_is_not_said_to_be_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let views = json!({
        "model": "mock/multiview-image", "prompt": "a knight", "views": ["front", "left"],
        "reference_images": [{ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(png()), "role": "init" }],
    });
    let (status, made) = post(&app, "/v1/images/generations", views).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let edit = async |link: &str| {
        let body = json!({ "model": "mock/base64-refs-image", "prompt": "at dusk", "reference_images": [{ "type": "url", "value": link, "role": "init" }] });
        let (status, refused) = post(&app, "/v1/images/generations", body).await;
        assert_eq!((status, &refused["error"]["param"]), (StatusCode::BAD_REQUEST, &json!("reference_images")), "{link}: {refused}");
        refused["error"]["message"].as_str().unwrap().to_string()
    };
    let [first, second] = [0, 1].map(|i| made["data"][i]["url"].as_str().unwrap_or_else(|| panic!("two pictures: {made}")).to_string());
    assert_eq!(way_out(&edit(&first).await), json!({ "type": "generation", "value": made["id"] }));
    let said = edit(&second).await;
    assert!(said.contains("POST /v1/uploads") && !said.contains("\"generation\""), "{said}");
    for elsewhere in ["http://127.0.0.1:9/fox.png", "http://127.0.0.1:4000/v1/models", "http://10.0.0.7/v1/generations/litegen-img-1/assets/0"] {
        assert!(!edit(elsewhere).await.contains("generation"), "{elsewhere}");
    }
}
