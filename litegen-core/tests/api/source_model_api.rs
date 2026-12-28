//! `source_model` (PixelGenie 3D doc §3A): an operation names the mesh it
//! works on by generation id, URL or base64; litegen reads it, refuses what the
//! vendor would refuse before anything is billed, converts it to a container
//! the vendor takes, and records the lineage on the operation's row.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use litegen::db::prelude::*;
use litegen::db::testing::TestStore;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

async fn post(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::post("/v1/models3d/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn finished_mesh(app: &axum::Router) -> String {
    let (status, sub) = post(app, json!({ "model": "mock/mesh-3d", "prompt": "a crate" })).await;
    assert_eq!(status, StatusCode::OK, "{sub}");
    let id = sub["id"].as_str().unwrap().to_string();
    let done = harness::poll_until_terminal(app, &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    id
}

#[tokio::test]
async fn a_rig_chained_by_generation_id_records_its_lineage() {
    let (app, db) = harness::app_with_mock_3d().await;
    let source = finished_mesh(&app).await;
    let source_row = db.get_generation(&source).await.unwrap().unwrap();
    let source_sha = source_row.metadata.as_ref().unwrap()["assets"].as_array().unwrap().iter().find(|a| a["kind"] == "mesh" && a["format"] == "glb").unwrap()
        ["sha256"]
        .clone();

    let (status, sub) = post(&app, json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": source } })).await;
    assert_eq!(status, StatusCode::OK, "{sub}");
    let id = sub["id"].as_str().unwrap().to_string();
    let done = harness::poll_until_terminal(&app, &id).await;
    assert_eq!(done["status"], "completed", "{done}");

    let row = db.get_generation(&id).await.unwrap().unwrap();
    let src = &row.metadata.unwrap()["source"];
    assert_eq!(src["generation_id"], source, "{src}");
    assert_eq!(src["sha256"], source_sha, "{src}");
    assert_eq!(src["format"], "glb", "{src}");
    // Same vendor, same account: the vendor's own task id, not a re-upload.
    assert_eq!(src["delivery"], "vendor_task", "{src}");
}

/// An animation's own task is no rig: animating an animation again animates
/// the rig it came from, so the vendor gets that rig's task, however deep the
/// chain of animations.
#[tokio::test]
async fn animating_an_animation_animates_its_rig() {
    let (app, db) = harness::app_with_mock_3d().await;
    let done = |body: Value| {
        let app = app.clone();
        async move {
            let (status, sub) = post(&app, body).await;
            assert_eq!(status, StatusCode::OK, "{sub}");
            let id = sub["id"].as_str().unwrap().to_string();
            let done = harness::poll_until_terminal(&app, &id).await;
            assert_eq!(done["status"], "completed", "{done}");
            id
        }
    };
    let mesh = finished_mesh(&app).await;
    let rig = done(json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": mesh } })).await;
    let clip = json!([{ "name": "walk", "preset": "walk" }]);
    let first = done(json!({ "model": "mock/animate-3d", "source_model": { "type": "generation", "value": rig }, "animations": clip })).await;
    let again = done(json!({ "model": "mock/animate-3d", "source_model": { "type": "generation", "value": first }, "animations": clip })).await;
    let third = done(json!({ "model": "mock/animate-3d", "source_model": { "type": "generation", "value": again }, "animations": clip })).await;
    for id in [&first, &again, &third] {
        let src = &db.get_generation(id).await.unwrap().unwrap().metadata.unwrap()["source"];
        assert_eq!(src["delivery"], "vendor_task", "{id}: the rig's own task reached the vendor: {src}");
    }
    let src = &db.get_generation(&again).await.unwrap().unwrap().metadata.unwrap()["source"];
    assert_eq!(src["generation_id"], first.as_str(), "the lineage names the source the caller sent: {src}");
}

#[tokio::test]
async fn a_source_another_org_owns_is_not_found() {
    let (app, db) = harness::app_with_mock_3d().await;
    db.insert_generation("litegen-3d-theirs", None, "mock/mesh-3d", "mock", "model3d", Some("j"), 0.0, Some("another-org"), Some("another-app")).await.unwrap();
    let (status, body) = post(&app, json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": "litegen-3d-theirs" } })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "source_not_found", "{body}");
    assert_eq!(body["error"]["param"], "source_model", "{body}");
}

#[tokio::test]
async fn a_source_still_running_is_not_ready() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (_, sub) = post(&app, json!({ "model": "mock/mesh-3d", "prompt": "a crate" })).await;
    let (status, body) = post(&app, json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": sub["id"] } })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "source_not_ready", "{body}");
}

/// An OBJ of `n` separate triangles.
fn obj_with_triangles(n: usize) -> String {
    let mut s = String::with_capacity(n * 60);
    for i in 0..n {
        let x = i as f32 * 0.001;
        s.push_str(&format!("v {x} 0 0\nv {x} 1 0\nv {x} 0 1\n"));
    }
    for i in 0..n {
        let b = i * 3 + 1;
        s.push_str(&format!("f {} {} {}\n", b, b + 1, b + 2));
    }
    s
}

#[tokio::test]
async fn a_refused_source_bills_nothing() {
    let (app, db) = harness::app_with_mock_3d().await;
    let obj = base64::engine::general_purpose::STANDARD.encode(obj_with_triangles(20_001));
    let (status, body) = post(&app, json!({ "model": "mock/rig-3d", "source_model": { "type": "base64", "value": obj, "format": "obj" } })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "source_too_many_faces", "{body}");
    assert_eq!(db.get_request_logs(1, 10).await.unwrap().0.len(), 0, "nothing ran, nothing billed");
    assert_eq!(db.count_generations().await.unwrap(), 0);
}

#[tokio::test]
async fn a_base64_source_in_another_container_reaches_a_glb_only_model_as_glb() {
    let (app, db) = harness::app_with_mock_3d().await;
    let cube = litegen::providers::model3d::glb::generate_cube_glb("a crate");
    let fbx = litegen::mesh::convert(&cube, litegen::mesh::MeshFormat::Glb, litegen::mesh::MeshFormat::Fbx).unwrap();
    let (status, sub) = post(
        &app,
        json!({
            "model": "mock/rig-3d",
            "source_model": { "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(&fbx), "format": "fbx" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sub}");
    let row = db.get_generation(sub["id"].as_str().unwrap()).await.unwrap().unwrap();
    let src = &row.metadata.unwrap()["source"];
    assert_eq!(src["received_format"], "fbx", "{src}");
    assert_eq!(src["format"], "glb", "converted for the vendor: {src}");
    assert_eq!(src["delivery"], "data_uri", "{src}");
    assert!(src["generation_id"].is_null(), "{src}");
}

/// A source of several files comes as a zip of them, under the format of the
/// model in it. Whatever the vendor takes, it gets one file with everything in
/// it, never the zip.
#[tokio::test]
async fn a_zipped_source_reaches_the_vendor_as_one_file() {
    use litegen::mesh::{self, MeshFormat};
    let (app, db) = harness::app_with_mock_3d().await;
    let options = mesh::WriteOptions { self_contained: false, ..Default::default() };
    let package = mesh::write_scene(&mesh::fixtures::textured(), MeshFormat::Obj, options).unwrap().package;
    let zip = mesh::zip::write_package(&package).unwrap();
    let (status, sub) = post(
        &app,
        json!({
            "model": "mock/rig-3d",
            "source_model": { "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(&zip), "format": "obj" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sub}");
    let row = db.get_generation(sub["id"].as_str().unwrap()).await.unwrap().unwrap();
    let src = &row.metadata.unwrap()["source"];
    assert_eq!((&src["received_format"], &src["format"]), (&json!("obj"), &json!("glb")), "{src}");
    assert_eq!(src["facts"]["textured"], true, "its textures came along: {src}");
}

/// A source litegen reads is read under the server's `mesh.draco` settings,
/// as the converter and delivery read theirs. A base64 source is read the way
/// a URL's bytes and a stored generation's mesh are. The source is
/// `mock/draco-3d`'s vendor GLB: the skinned fixture as glTF-Transform's
/// `draco` writes it, one Draco primitive whose header declares 768 faces.
/// With Draco off it's refused before anything is billed: 422
/// `source_format_unsupported`, naming the setting. Under a lowered limit the
/// refusal names the limit. Under the default config the same source is
/// animated.
#[tokio::test]
async fn a_draco_source_is_read_under_the_servers_draco_settings() {
    type Tweak = fn(&mut litegen::config::AppConfig);
    let draco = base64::engine::general_purpose::STANDARD.encode(include_bytes!("../../src/providers/model3d/mock_data/skinned.draco.glb"));
    let body = json!({
        "model": "mock/animate-3d",
        "source_model": { "type": "base64", "value": draco, "format": "glb" },
        "animations": [{ "name": "walk", "preset": "walk" }],
    });
    let cases: [(Tweak, &[&str]); 2] = [
        (|c| c.mesh.draco.enabled = false, &["is Draco-compressed (KHR_draco_mesh_compression)", "mesh.draco.enabled", "LITEGEN__MESH__DRACO__ENABLED"]),
        (|c| c.mesh.draco.max_faces = 767, &["declares 768 faces, past this reader's limit of 767"]),
    ];
    for (tweak, says) in cases {
        let assets = tempfile::tempdir().unwrap();
        let (app, db) = harness::app_with(assets.path(), tweak).await;
        let (status, resp) = post(&app, body.clone()).await;
        assert_eq!((status, resp["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_format_unsupported")), "{says:?}: {resp}");
        assert_eq!(resp["error"]["param"], "source_model", "{resp}");
        let message = resp["error"]["message"].as_str().unwrap_or_default();
        assert!(says.iter().all(|s| message.contains(s)), "{says:?}: {message}");
        assert_eq!(db.get_request_logs(1, 10).await.unwrap().0.len(), 0, "{says:?}: nothing ran, nothing billed");
        assert_eq!(db.count_generations().await.unwrap(), 0, "{says:?}");
    }
    let (app, _db) = harness::app_with_mock_3d().await;
    let (status, sub) = post(&app, body).await;
    assert_eq!(status, StatusCode::OK, "Draco on, the default: {sub}");
    let done = harness::poll_until_terminal(&app, sub["id"].as_str().unwrap()).await;
    assert_eq!(done["status"], "completed", "{done}");
}

// ─── reference_images by generation id (3D doc §2 rule 2) ────────────────────

async fn post_to(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(Request::post(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_stored_image_is_a_reference_by_its_generation_id() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (_, img) = post_to(&app, "/v1/images/generations", json!({ "model": "mock/image-gen", "prompt": "a hero", "response_format": "b64_json" })).await;
    let image_id = img["id"].as_str().unwrap();
    let as_ref = json!([{ "type": "generation", "value": image_id, "role": "init" }]);

    let (s, body) =
        post_to(&app, "/v1/images/generations", json!({ "model": "mock/base64-refs-image", "prompt": "the hero, waving", "reference_images": as_ref })).await;
    assert_eq!(s, StatusCode::OK, "an image edit from a stored image: {body}");
    let (s, body) = post(&app, json!({ "model": "mock/mesh-3d", "prompt": "the hero in 3D", "reference_images": as_ref })).await;
    assert_eq!(s, StatusCode::OK, "image-to-3D from a stored image: {body}");
}

#[tokio::test]
async fn an_image_reference_another_org_owns_is_not_found() {
    let (app, db) = harness::app_with_mock_3d().await;
    db.insert_generation("litegen-img-theirs", None, "mock/image-gen", "mock", "image", None, 0.0, Some("another-org"), Some("another-app")).await.unwrap();
    let (s, body) = post_to(
        &app,
        "/v1/images/generations",
        json!({
            "model": "mock/base64-refs-image", "prompt": "x",
            "reference_images": [{ "type": "generation", "value": "litegen-img-theirs", "role": "init" }],
        }),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "source_not_found", "{body}");
    assert_eq!(body["error"]["param"], "reference_images", "{body}");
}

#[tokio::test]
async fn a_mesh_is_not_an_image_reference() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let mesh = finished_mesh(&app).await;
    let (s, body) = post_to(
        &app,
        "/v1/images/generations",
        json!({
            "model": "mock/base64-refs-image", "prompt": "x",
            "reference_images": [{ "type": "generation", "value": mesh, "role": "init" }],
        }),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "source_not_found", "{body}");
}

/// Whoever converts for free and downloads slowly keeps nobody out: neither the
/// next conversion, though more files wait to be read than the converter ever
/// has slots (eight), nor an operation that is paid for, whose source is read
/// in slots of its own.
#[tokio::test]
async fn a_paid_operation_waits_for_no_download_from_the_converter() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let source = finished_mesh(&app).await;
    let cube = litegen::providers::model3d::glb::generate_cube_glb("a crate");
    let mut not_downloaded = Vec::new();
    for _ in 0..12 {
        let convert = Request::post("/v1/utils/models3d/convert?from=glb&to=obj").body(Body::from(cube.clone())).unwrap();
        let resp = app.clone().oneshot(convert).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{} files not downloaded yet", not_downloaded.len());
        not_downloaded.push(resp);
    }
    let (status, sub) = post(&app, json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": source } })).await;
    assert_eq!(status, StatusCode::OK, "with {} files not downloaded yet: {sub}", not_downloaded.len());
}
