//! `GET /v1/generations/{id}/assets/{index}?thumbnail=true`: a kept picture, small enough for the row of a list.

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use litegen::db::prelude::*;
use litegen::types::AppFileAccessUpsert;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "sk-thumbnails-master";

async fn call(app: &Router, method: &str, uri: &str, key: &str, body: Option<Value>) -> (StatusCode, HeaderMap, Bytes) {
    let request = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {key}"));
    let request = match body {
        Some(body) => request.header("content-type", "application/json").body(Body::from(body.to_string())).unwrap(),
        None => request.body(Body::empty()).unwrap(),
    };
    let answer = app.clone().oneshot(request).await.unwrap();
    let (status, headers) = (answer.status(), answer.headers().clone());
    (status, headers, axum::body::to_bytes(answer.into_body(), 64 << 20).await.unwrap())
}

async fn json_of(app: &Router, method: &str, uri: &str, key: &str, body: Option<Value>) -> Value {
    let (status, _, bytes) = call(app, method, uri, key, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

/// The gateway, a key of its own, and a picture that key made: 512 pixels wide and high.
async fn with_a_picture() -> (Router, std::sync::Arc<litegen::db::sqlite::SqliteDatabase>, String, String) {
    let dir = tempfile::tempdir().unwrap().keep();
    let (app, db) = harness::app_with_hooks(&dir, Some(MASTER), Vec::new()).await;
    let key = json_of(&app, "POST", "/v1/keys", MASTER, Some(json!({ "name": "maker" }))).await["key"].as_str().unwrap().to_string();
    let made = json_of(&app, "POST", "/v1/images/generations", &key, Some(json!({ "model": "mock/visual-image-gen", "prompt": "a boat" }))).await;
    let file = format!("/v1/generations/{}/assets/0", made["id"].as_str().unwrap());
    (app, db, key, file)
}

/// The Generations page brought 25 whole pictures, 47 MB of them, to show each 48 pixels wide.
#[tokio::test]
async fn a_list_asks_for_its_pictures_small() {
    let (app, _db, key, file) = with_a_picture().await;
    let (_, _, whole) = call(&app, "GET", &file, &key, None).await;
    let whole = image::load_from_memory(&whole).unwrap();
    assert_eq!((whole.width(), whole.height()), (512, 512));
    let expected = whole.thumbnail(96, 96).to_rgb8();
    for again in [false, true] {
        let (status, headers, small) = call(&app, "GET", &format!("{file}?thumbnail=true"), &key, None).await;
        assert_eq!(status, StatusCode::OK, "{again}");
        let shown = image::load_from_memory(&small).unwrap().to_rgb8();
        assert_eq!((shown.dimensions(), headers["content-type"].to_str().unwrap()), ((96, 96), "image/jpeg"), "{again}");
        assert!(small.len() < 8 * 1024, "{} bytes", small.len());
        assert_eq!(headers["cache-control"], "private, max-age=86400");
        // The same picture, not any small one.
        let apart: u64 = expected.as_raw().iter().zip(shown.as_raw()).map(|(there, here)| u64::from(there.abs_diff(*here))).sum();
        assert!(apart / (expected.as_raw().len() as u64) < 8, "{again}: {apart}");
    }
    let (_, _, asked_not_to) = call(&app, "GET", &format!("{file}?thumbnail=false"), &key, None).await;
    assert_eq!(image::load_from_memory(&asked_not_to).unwrap(), whole);
}

/// It is the file, for who may have the file: nobody else's key, and nobody once it is deleted, though it was made
/// small before.
#[tokio::test]
async fn a_small_picture_is_for_whoever_may_have_the_whole_one() {
    let (app, db, key, file) = with_a_picture().await;
    let small = format!("{file}?thumbnail=true");
    let private = AppFileAccessUpsert {
        app_id: litegen::api::middleware::DEFAULT_APP_ID.into(),
        mode: Some("private".into()),
        owner_scope: Some("key".into()),
        signed_url_ttl_seconds: None,
        keep_outputs: None,
        retention_days: None,
        signed_links: None,
    };
    db.put_app_file_access(&private).await.unwrap();
    let other = json_of(&app, "POST", "/v1/keys", MASTER, Some(json!({ "name": "another" }))).await["key"].as_str().unwrap().to_string();
    let (status, headers, _) = call(&app, "GET", &small, &key, None).await;
    assert_eq!((status, headers["content-type"].to_str().unwrap()), (StatusCode::OK, "image/jpeg"));
    let (status, _, said) = call(&app, "GET", &small, &other, None).await;
    assert_eq!((status, String::from_utf8_lossy(&said).contains("not_file_owner")), (StatusCode::FORBIDDEN, true));

    let generation = file.strip_suffix("/assets/0").unwrap();
    json_of(&app, "DELETE", generation, &key, None).await;
    let (status, _, said) = call(&app, "GET", &small, &key, None).await;
    assert_eq!((status, String::from_utf8_lossy(&said).contains("files_deleted")), (StatusCode::GONE, true));
}

/// What isn't a picture comes as it is, and so does one that is as small already.
#[tokio::test]
async fn what_has_no_small_picture_comes_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let mesh = harness::submit(&app, "mock/mesh-3d", "a chair").await;
    harness::poll_until_terminal(&app, &mesh).await;
    let dot = json_of(&app, "POST", "/v1/images/generations", MASTER, Some(json!({ "model": "mock/image-gen", "prompt": "a dot" }))).await;
    for (id, kind) in [(mesh.as_str(), "model/gltf-binary"), (dot["id"].as_str().unwrap(), "image/png")] {
        let file = format!("/v1/generations/{id}/assets/0");
        let (_, _, whole) = call(&app, "GET", &file, MASTER, None).await;
        let (status, headers, asked_small) = call(&app, "GET", &format!("{file}?thumbnail=true"), MASTER, None).await;
        assert_eq!((status, headers["content-type"].to_str().unwrap()), (StatusCode::OK, kind));
        assert_eq!(asked_small, whole, "{kind}");
    }
}
