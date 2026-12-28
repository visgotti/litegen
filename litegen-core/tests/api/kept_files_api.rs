//! What litegen keeps, it finds again and deletes (docs/storage-access.md, docs/uploads.md): after its own address changed,
//! in an app's own bucket and where the app no longer uses that, and for an image asked for as base64. And its public route
//! serves only the files a generation names.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use base64::Engine;
use litegen::access::present::Presenting;
use litegen::api::middleware::{AppState, DEFAULT_APP_ID, DEFAULT_ORG_ID};
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::proxy::{retention, tenant_files};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

/// litegen's address before and after it is put behind a proxy.
const OLD: &str = "http://127.0.0.1:4000";
const NEW: &str = "https://litegen.example.com/api";

struct Reply {
    status: u16,
    headers: axum::http::HeaderMap,
    body: Value,
    bytes: Vec<u8>,
}

async fn send(app: &Router, method: &str, path: &str, body: Option<Value>) -> Reply {
    let req = Request::builder().method(method).uri(path);
    let req = match body {
        Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap().to_vec();
    Reply { status, headers, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null), bytes }
}

/// A litegen deployment: its database and its asset directory, which outlive a restart.
struct Deployment {
    db: Arc<SqliteDatabase>,
    /// Plain SQL on the same database: what moves a row's clock.
    side: sqlx::SqlitePool,
    dir: tempfile::TempDir,
}

impl Deployment {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
        let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
        Self { db, side: sqlx::SqlitePool::connect(&url).await.unwrap(), dir }
    }

    /// It started with `origin` as its public address.
    async fn at(&self, origin: &str) -> (Router, Arc<AppState>) {
        harness::app_and_state_over_with(self.db.clone(), self.dir.path(), |c| {
            c.server.public_base_url = Some(origin.into());
            // What an app's own bucket is stored with.
            c.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode([7u8; 32]));
        })
        .await
    }

    /// Every file it keeps whose path names `part`.
    fn files(&self, part: &str) -> Vec<PathBuf> {
        let (mut found, mut dirs) = (Vec::new(), vec![self.dir.path().join("litegen")]);
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                if e.path().is_dir() {
                    dirs.push(e.path());
                } else if e.path().to_string_lossy().contains(part) {
                    found.push(e.path());
                }
            }
        }
        found.sort();
        found
    }

    /// The time of every file waiting to be deleted has come, and a worker of `state`'s passes by.
    async fn a_worker_passes(&self, state: &Arc<AppState>) -> tenant_files::DeletionReport {
        sqlx::query("UPDATE tenant_file_deletions SET next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now', '-1 seconds')").execute(&self.side).await.unwrap();
        tenant_files::delete_all_due(&Presenting::of(state), None, tenant_files::BATCH).await
    }
}

/// A finished mesh: its generation's id.
async fn mesh(app: &Router) -> String {
    let id = harness::submit(app, "mock/mesh-3d", "a teapot").await;
    let done = harness::poll_until_terminal(app, &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    id
}

fn picture() -> Vec<u8> {
    litegen::providers::image::visual_mock::generate_visual_image_png("a knight")
}

/// A row knows its file by the URL it had, so once `server.public_base_url` changed, every file kept before was a
/// stranger: the file route sent the caller to the old address, no job took it as an input, and a delete said the files
/// were gone and left them.
#[tokio::test]
async fn a_change_of_address_loses_no_file() {
    let d = Deployment::new().await;
    let (before, _) = d.at(OLD).await;
    let id = mesh(&before).await;
    let kept = d.files(&id);
    assert!(!kept.is_empty());

    let (now, _) = d.at(NEW).await;
    let assets = send(&now, "GET", &format!("/v1/generations/{id}/assets"), None).await.body["data"].as_array().unwrap().clone();
    let at = assets.iter().position(|a| a["kind"] == "mesh").unwrap();
    let file = send(&now, "GET", &format!("/v1/generations/{id}/assets/{at}"), None).await;
    assert_eq!(file.status, 200, "{}", String::from_utf8_lossy(&file.bytes));
    assert!(kept.iter().any(|path| std::fs::read(path).unwrap() == file.bytes), "the mesh itself");
    let url = assets[at]["url"].as_str().unwrap();
    assert!(url.starts_with(&format!("{NEW}/v1/models3d/assets/")), "handed out at the address it has now: {url}");
    let reused =
        send(&now, "POST", "/v1/models3d/generations", Some(json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": id } }))).await;
    assert_eq!(reused.status, 200, "{}", reused.body);

    let deleted = send(&now, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.body);
    assert!(deleted.body["files_deleted_at"].is_string(), "{}", deleted.body);
    assert_eq!(d.files(&id), Vec::<PathBuf>::new(), "what is said to be deleted is");
}

/// A file in a bucket the app has given up can't be deleted, and the answer must not say it was.
#[tokio::test]
async fn a_file_out_of_reach_is_counted_not_called_deleted() {
    let d = Deployment::new().await;
    let (app, _) = d.at(OLD).await;
    let id = mesh(&app).await;
    let there = "https://their-old-bucket.s3.us-east-1.amazonaws.com/litegen/3d/x/preview.png";
    let mut meta = d.db.get_generation(&id).await.unwrap().unwrap().metadata.unwrap();
    meta["assets"].as_array_mut().unwrap().push(json!({ "kind": "preview", "format": "png", "url": there }));
    sqlx::query("UPDATE generations SET metadata = ? WHERE id = ?").bind(meta.to_string()).bind(&id).execute(&d.side).await.unwrap();

    let deleted = send(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!((deleted.status, deleted.body["files_left"].as_u64()), (200, Some(1)), "{}", deleted.body);
    assert_eq!(d.files(&id), Vec::<PathBuf>::new(), "the files litegen can reach are deleted");
    let gone = send(&app, "GET", &format!("/v1/generations/{id}/assets/0"), None).await;
    assert_eq!((gone.status, gone.body["error"]["code"].as_str()), (410, Some("files_deleted")), "{}", gone.body);
    assert!(gone.body["error"]["message"].as_str().unwrap().contains("1 file"), "{}", gone.body);
}

/// An upload is deleted a day later by the URL it had, which was no longer the store's.
#[tokio::test]
async fn an_upload_goes_when_its_day_is_over_whatever_litegens_address_is_then() {
    let d = Deployment::new().await;
    let (before, _) = d.at(OLD).await;
    let link = send(&before, "POST", "/v1/uploads", Some(json!({}))).await.body;
    let url = link["upload_url"].as_str().unwrap().strip_prefix(OLD).unwrap();
    let sent = before.clone().oneshot(Request::put(url).body(Body::from(picture())).unwrap()).await.unwrap();
    assert_eq!(sent.status(), 201);
    assert_eq!(d.files("uploads").len(), 1);

    let (_, now) = d.at(NEW).await;
    let pass = d.a_worker_passes(&now).await;
    assert_eq!((d.files("uploads").len(), pass.deleted, pass.let_go), (0, 1, 0), "{pass:?}");
}

/// In a bucket, an image asked for as `b64_json` was stored twice, and the row named only the second copy, so the
/// first outlived every delete.
#[tokio::test]
async fn an_image_asked_for_as_base64_is_stored_once_and_goes_with_its_generation() {
    let d = Deployment::new().await;
    let (app, _) = d.at(OLD).await;
    let (_server, bucket) = OwnBucket::of_the_app(&app).await;
    let made =
        send(&app, "POST", "/v1/images/generations", Some(json!({ "model": "mock/image-gen", "prompt": "a crane", "response_format": "b64_json" }))).await;
    assert_eq!(made.status, 200, "{}", made.body);
    let image = base64::engine::general_purpose::STANDARD.decode(made.body["data"][0]["b64_json"].as_str().expect("the bytes")).unwrap();
    assert!(bucket.holds(&image) && bucket.paths().len() == 1, "one image, one file: {:?}", bucket.paths());
    let id = made.body["id"].as_str().unwrap();
    let asset = &send(&app, "GET", &format!("/v1/generations/{id}/assets"), None).await.body["data"][0];
    assert_eq!((asset["url"].as_str(), asset["size_bytes"].as_u64()), (made.body["data"][0]["url"].as_str(), Some(image.len() as u64)), "{asset}");

    let deleted = send(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.body);
    assert_eq!(bucket.paths(), Vec::<String>::new(), "nothing is left of it");
}

/// A reference published for a vendor that takes only URLs was deleted by the sweep of the asset directory,
/// so never from a bucket. It is recorded as a file to delete at its expiry, like an upload.
#[tokio::test]
async fn a_published_reference_is_deleted_once_it_has_expired() {
    let d = Deployment::new().await;
    let (app, state) = d.at("https://litegen.example.com").await;
    let photo = base64::engine::general_purpose::STANDARD.encode(picture());
    let body = json!({ "model": "mock/url-only-image", "prompt": "at dusk", "reference_images": [{ "type": "base64", "value": photo, "role": "init" }] });
    let made = send(&app, "POST", "/v1/images/generations", Some(body)).await;
    assert_eq!(made.status, 200, "{}", made.body);
    assert_eq!(d.files("litegen/refs").len(), 1);
    let due: Option<f64> =
        sqlx::query_scalar("SELECT (julianday(next_attempt_at) - julianday('now')) * 86400 FROM tenant_file_deletions WHERE url LIKE '%litegen/refs/%'")
            .fetch_optional(&d.side)
            .await
            .unwrap();
    assert!(due.is_some_and(|s| (3500.0..=3600.0).contains(&s)), "deleted when it stops answering, in an hour: {due:?}");
    d.a_worker_passes(&state).await;
    assert_eq!(d.files("litegen/refs"), Vec::<PathBuf>::new());
}

/// A vendor that takes only links gets the caller's picture at one of litegen's own, for which litegen's store keeps it and its
/// database notes it. While one of them is out nothing is wrong with the picture, whichever row of a route needs the link: asked again
/// a moment later, the same request works.
#[tokio::test]
async fn a_picture_that_cannot_be_published_now_is_not_called_unusable() {
    let d = Deployment::new().await;
    let (app, _) = d.at("https://litegen.example.com").await;
    let (by_link, routed) = ("mock/url-only-image", "mock/base64-refs-image");
    let routes = json!({ "routes": [{ "model": routed, "strategy": "fallback", "deployments": [{ "provider": "mock", "model": by_link }] }] });
    let saved = send(&app, "PUT", "/v1/admin/routes", Some(routes)).await;
    assert_eq!(saved.status, 200, "{}", saved.body);
    let ask = async |model: &str, picture: &[u8]| {
        let image = json!({ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(picture), "role": "init" });
        send(&app, "POST", "/v1/images/generations", Some(json!({ "model": model, "prompt": "at dusk", "reference_images": [image] }))).await
    };
    let told_to_come_back = async |out: &str| {
        for model in [by_link, routed] {
            let refused = ask(model, &picture()).await;
            assert_eq!((refused.status, refused.body["error"]["code"].as_str()), (503, Some("source_unavailable")), "{out}, {model}: {}", refused.body);
            assert!(refused.headers.contains_key("retry-after"), "{out}, {model}");
        }
    };
    let folder = d.dir.path().join("litegen/refs");
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::write(&folder, b"no folder").unwrap();
    told_to_come_back("the store").await;
    std::fs::remove_file(&folder).unwrap();
    sqlx::query("ALTER TABLE tenant_file_deletions RENAME TO tenant_file_deletions_away").execute(&d.side).await.unwrap();
    told_to_come_back("the database").await;
    sqlx::query("ALTER TABLE tenant_file_deletions_away RENAME TO tenant_file_deletions").execute(&d.side).await.unwrap();
    for model in [by_link, routed] {
        let made = ask(model, &picture()).await;
        assert_eq!(made.status, 200, "{model}: {}", made.body);
        // What is wrong with the picture itself stays so.
        let refused = ask(model, b"no picture at all").await;
        assert_eq!(refused.status, 400, "{model}: {}", refused.body);
    }
}

/// The public route serves the files a generation names, and none it doesn't: what a cancelled job's delivery left,
/// or a file its owner had deleted. Anyone can build such a path from the generation's id.
#[tokio::test]
async fn the_asset_route_serves_only_the_files_a_generation_names_and_still_keeps() {
    let d = Deployment::new().await;
    let (app, _) = d.at(OLD).await;
    let id = mesh(&app).await;
    let route = |path: &Path| format!("/v1/models3d/assets/{}", path.strip_prefix(d.dir.path()).unwrap().display());
    let named = d.files(&id);
    for file in &named {
        assert_eq!(send(&app, "GET", &route(file), None).await.status, 200, "{file:?}");
    }
    let stray = named[0].with_file_name("left-over.glb");
    std::fs::write(&stray, b"glTF").unwrap();
    assert_eq!(send(&app, "GET", &route(&stray), None).await.status, 404, "no row names it");

    // A job that ended without its file.
    let cancelled = "litegen-vid-cancelled";
    d.db.insert_generation(cancelled, None, "mock/video-gen", "mock", "video", Some("j"), 0.0, Some(DEFAULT_ORG_ID), Some(DEFAULT_APP_ID)).await.unwrap();
    d.db.update_generation_if_active(cancelled, "cancelled", 0, None, None, Some(chrono::Utc::now()), None).await.unwrap();
    let clip = d.dir.path().join("litegen/video").join(cancelled).join("video.mp4");
    std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
    std::fs::write(&clip, b"\0\0\0\x18ftypisom").unwrap();
    assert_eq!(send(&app, "GET", &route(&clip), None).await.status, 404, "the job was cancelled");

    // Deleted, though its file came back (a restored backup, say).
    let bytes = std::fs::read(&named[0]).unwrap();
    assert_eq!(send(&app, "DELETE", &format!("/v1/generations/{id}"), None).await.status, 200);
    std::fs::create_dir_all(named[0].parent().unwrap()).unwrap();
    std::fs::write(&named[0], bytes).unwrap();
    assert_eq!(send(&app, "GET", &route(&named[0]), None).await.status, 404, "its files were deleted");
}

/// An app's own bucket, as S3 has one: what is put in it, by path, until it is deleted.
#[derive(Clone, Default)]
struct OwnBucket {
    kept: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    /// It answers 503 to everything.
    down: Arc<AtomicBool>,
}

impl wiremock::Respond for OwnBucket {
    fn respond(&self, request: &wiremock::Request) -> wiremock::ResponseTemplate {
        let answer = wiremock::ResponseTemplate::new;
        if self.down.load(Ordering::SeqCst) {
            return answer(503);
        }
        let (path, mut kept) = (request.url.path().to_string(), self.kept.lock().unwrap());
        match request.method.as_str() {
            "PUT" => {
                kept.insert(path, request.body.clone());
                answer(200)
            }
            "DELETE" => {
                kept.remove(&path);
                answer(204)
            }
            _ => match kept.get(&path) {
                // The first byte: litegen asks whether an object is there.
                Some(bytes) if request.headers.contains_key("range") => {
                    answer(206).insert_header("content-range", format!("bytes 0-0/{}", bytes.len())).set_body_bytes(bytes[..1].to_vec())
                }
                Some(bytes) => answer(200).set_body_bytes(bytes.clone()),
                None => answer(404),
            },
        }
    }
}

impl OwnBucket {
    /// The default app's, from now on. The server lives as long as what is returned.
    async fn of_the_app(app: &Router) -> (wiremock::MockServer, Self) {
        let (server, bucket) = (wiremock::MockServer::start().await, Self::default());
        wiremock::Mock::given(wiremock::matchers::any()).respond_with(bucket.clone()).mount(&server).await;
        let settings = json!({ "bucket_name": "theirs", "endpoint_url": server.uri(), "access_key_id": "AKIATEST", "secret_access_key": "secret" });
        let saved = send(app, "PUT", &format!("/v1/apps/{DEFAULT_APP_ID}/storage"), Some(settings)).await;
        assert_eq!(saved.status, 200, "{}", saved.body);
        (server, bucket)
    }

    fn paths(&self) -> Vec<String> {
        self.kept.lock().unwrap().keys().cloned().collect()
    }

    fn holds(&self, bytes: &[u8]) -> bool {
        self.kept.lock().unwrap().values().any(|kept| kept == bytes)
    }
}

/// An image in the given form: its generation's id.
async fn image(app: &Router, response_format: &str) -> String {
    let body = json!({ "model": "mock/image-gen", "prompt": "a crane", "response_format": response_format });
    let made = send(app, "POST", "/v1/images/generations", Some(body)).await;
    assert_eq!(made.status, 200, "{}", made.body);
    made.body["id"].as_str().unwrap().to_string()
}

/// A finished clip of two seconds: its generation's id.
async fn clip(app: &Router) -> String {
    let body = json!({ "model": "mock/sprite-video", "prompt": "a knight walks", "duration_seconds": 2 });
    let made = send(app, "POST", "/v1/videos/generations", Some(body)).await;
    let id = made.body["id"].as_str().unwrap_or_else(|| panic!("{}", made.body)).to_string();
    for _ in 0..50 {
        let now = send(app, "GET", &format!("/v1/videos/{id}"), None).await;
        if now.body["status"] == "completed" {
            return id;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the clip never finished");
}

/// A delete, and an app's retention, delete what was kept in the app's own bucket. Nothing checked it, and a file they
/// miss is a file its owner was told is gone. So does a worker, for a job that ended without it.
#[tokio::test]
async fn files_in_an_apps_own_bucket_are_found_and_deleted_there() {
    let d = Deployment::new().await;
    let (app, state) = d.at(OLD).await;
    let (_server, bucket) = OwnBucket::of_the_app(&app).await;

    let made = [mesh(&app).await, image(&app, "url").await, image(&app, "b64_json").await];
    assert!(made.iter().all(|id| d.files(id).is_empty()), "none of it in litegen's own store");
    let kept = bucket.paths().len();
    for id in &made {
        let file = send(&app, "GET", &format!("/v1/generations/{id}/assets/0"), None).await;
        assert!(file.status == 200 && bucket.holds(&file.bytes), "{id}: {} {}", file.status, file.body);
        let deleted = send(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
        assert_eq!((deleted.status, &deleted.body["files_left"]), (200, &Value::Null), "{}", deleted.body);
    }
    assert_eq!(bucket.paths(), Vec::<String>::new(), "of {kept}");

    for id in [mesh(&app).await, image(&app, "b64_json").await] {
        assert!(!bucket.paths().is_empty(), "{id}");
    }
    let policy = send(&app, "PUT", &format!("/v1/apps/{DEFAULT_APP_ID}/access"), Some(json!({ "retention_days": 1 }))).await;
    assert_eq!(policy.status, 200, "{}", policy.body);
    let swept = retention::sweep_retention_once(&Presenting::of(&state), chrono::Utc::now() + chrono::Duration::days(2), 500).await;
    assert_eq!((swept.generations, swept.left, swept.failed), (2, 0, 0), "{swept:?}");
    assert_eq!(bucket.paths(), Vec::<String>::new());

    let id = mesh(&app).await;
    let row = d.db.get_generation(&id).await.unwrap().unwrap();
    let files = litegen::store::kept_files(row.result_url.as_deref(), row.metadata.as_ref());
    d.db.record_tenant_file_deletions("generation", DEFAULT_APP_ID, &id, &files, chrono::Duration::zero()).await.unwrap();
    let pass = d.a_worker_passes(&state).await;
    assert_eq!((bucket.paths(), pass.deleted, pass.failed), (Vec::new(), files.len(), 0), "{pass:?}");
}

/// An image is kept as every other file is, once, in its generation's folder. One whose generation can't be recorded
/// goes out inline, and leaves the bucket: nothing would find it there again.
#[tokio::test]
async fn an_image_lies_in_its_generations_folder_or_not_in_the_bucket_at_all() {
    let d = Deployment::new().await;
    let (app, _) = d.at(OLD).await;
    let (_server, bucket) = OwnBucket::of_the_app(&app).await;
    let made = [image(&app, "url").await, image(&app, "b64_json").await];
    let mut folders = made.map(|id| format!("/theirs/litegen/images/{id}"));
    folders.sort();
    let kept = bucket.paths();
    assert!(kept.iter().all(|path| harness::is_called(path, "image_0", "png")), "{kept:?}");
    assert_eq!(kept.iter().map(|path| path.rsplit_once('/').unwrap().0).collect::<Vec<_>>(), folders);

    sqlx::query("ALTER TABLE generations RENAME TO generations_away").execute(&d.side).await.unwrap();
    let body = json!({ "model": "mock/image-gen", "prompt": "a crane", "response_format": "url" });
    let made = send(&app, "POST", "/v1/images/generations", Some(body)).await;
    let image = &made.body["data"][0];
    assert!(made.status == 200 && image["url"].is_null() && image["b64_json"].is_string(), "{}: {}", made.status, made.body);
    assert_eq!(bucket.paths(), kept, "a file that no row names is gone");
}

/// A store that doesn't answer, a bucket that can't be used or a database that can't be read says nothing of whether a
/// file is there. The caller was told that it was gone (404), and paid for another; one that is told to try again does.
#[tokio::test]
async fn a_file_that_cannot_be_read_now_is_not_called_gone() {
    let d = Deployment::new().await;
    let (app, _) = d.at(OLD).await;
    let own = mesh(&app).await;
    let (_server, bucket) = OwnBucket::of_the_app(&app).await;
    let (still, solid) = (image(&app, "url").await, mesh(&app).await);
    let clip = clip(&app).await;
    let on = |id: &str| json!({ "type": "generation", "value": id });
    let edit =
        json!({ "model": "mock/base64-refs-image", "prompt": "at dusk", "reference_images": [{ "type": "generation", "value": still, "role": "init" }] });
    let uses = [
        ("/v1/images/generations", edit),
        (
            "/v1/videos/generations",
            json!({ "model": "mock/extend-video", "prompt": "he walks on", "source_video": on(&clip), "direction": "forward", "duration_seconds": 1 }),
        ),
        ("/v1/models3d/generations", json!({ "model": "mock/rig-3d", "source_model": on(&solid) })),
    ];
    let unavailable = async |why: &str| {
        for (route, body) in &uses {
            let refused = send(&app, "POST", route, Some(body.clone())).await;
            assert_eq!((refused.status, refused.body["error"]["code"].as_str()), (503, Some("source_unavailable")), "{why}, {route}: {}", refused.body);
            assert!(refused.headers.contains_key("retry-after"), "{why}, {route}");
        }
    };

    bucket.down.store(true, Ordering::SeqCst);
    unavailable("the bucket answers 503").await;
    let file = send(&app, "GET", &format!("/v1/generations/{still}/assets/0"), None).await;
    assert_eq!(file.status, 502, "{}", file.body);
    bucket.down.store(false, Ordering::SeqCst);
    sqlx::query("UPDATE app_storage_credentials SET secret_ciphertext = 'no longer'").execute(&d.side).await.unwrap();
    unavailable("its key can't be read").await;

    // litegen's own store, on the public route.
    let path = d.files(&own).into_iter().find(|path| path.extension().is_some_and(|e| e == "glb")).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let route = format!("/v1/models3d/assets/{}", path.strip_prefix(d.dir.path()).unwrap().display());
    let file = send(&app, "GET", &route, None).await;
    assert_eq!(file.status, 502, "what is there can't be read: {}", file.body);

    sqlx::query("ALTER TABLE generations RENAME TO generations_away").execute(&d.side).await.unwrap();
    unavailable("the generation can't be looked up").await;
}
