//! Uploads (docs/uploads.md): a one-use link takes a file from the caller's
//! machine, and `{ "type": "upload", "value": id }` is then an input anywhere
//! a reference image, a source clip or a source mesh goes. The file belongs to
//! the caller's app, is never served, and is gone a day later.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use image::{ImageBuffer, Rgba, RgbaImage};
use litegen::config::Mode;
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::testing::TestStore;
use litegen::proxy::tenant_files;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "uploads-master-key";
const MIB: usize = 1024 * 1024;

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * MIB).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn post_as(app: &axum::Router, key: Option<&str>, path: &str, body: Value) -> (StatusCode, Value) {
    let mut req = Request::post(path).header("content-type", "application/json");
    if let Some(key) = key {
        req = req.header("authorization", format!("Bearer {key}"));
    }
    call(app, req.body(Body::from(body.to_string())).unwrap()).await
}

/// `url` without its origin: what a request to the router names.
fn path_of(url: &str) -> String {
    let at = url.find("/v1/").unwrap_or_else(|| panic!("no path in {url}"));
    url[at..].to_string()
}

/// Send `file` to an upload link, with no credentials: the link is its own.
async fn put(app: &axum::Router, url: &str, file: impl Into<Body>) -> (StatusCode, Value) {
    call(app, Request::put(path_of(url)).body(file.into()).unwrap()).await
}

/// A new upload's id and link.
async fn link(app: &axum::Router, key: Option<&str>) -> (String, String) {
    let (s, up) = post_as(app, key, "/v1/uploads", json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{up}");
    (up["id"].as_str().unwrap().to_string(), up["upload_url"].as_str().unwrap().to_string())
}

/// `file` uploaded: the answer to the PUT.
async fn uploaded(app: &axum::Router, key: Option<&str>, file: Vec<u8>) -> Value {
    let (_, url) = link(app, key).await;
    let (s, up) = put(app, &url, file).await;
    assert_eq!(s, StatusCode::CREATED, "{up}");
    up
}

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn picture(w: u32, h: u32) -> RgbaImage {
    ImageBuffer::from_fn(w, h, |x, y| Rgba([(x * 3 % 256) as u8, (y * 5 % 256) as u8, ((x + y) % 256) as u8, 255]))
}

/// A request to edit the uploaded picture `id` inside a small box.
fn edit(id: &str) -> Value {
    json!({
        "model": "mock/inpainting-image", "prompt": "make it glow", "response_format": "b64_json",
        "region": { "x": 4, "y": 4, "w": 8, "h": 8 },
        "reference_images": [{ "type": "upload", "value": id, "role": "init" }],
    })
}

fn stored_uploads(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let (mut found, mut dirs) = (Vec::new(), vec![dir.join("litegen").join("uploads")]);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path())
            } else {
                found.push(e.path())
            }
        }
    }
    found
}

fn seconds_until(at: &Value) -> i64 {
    let at: chrono::DateTime<chrono::Utc> = at.as_str().unwrap_or_else(|| panic!("a time: {at}")).parse().unwrap();
    (at - chrono::Utc::now()).num_seconds()
}

struct Tenants {
    app: axum::Router,
    state: Arc<litegen::api::middleware::AppState>,
    db: Arc<SqliteDatabase>,
    dir: std::path::PathBuf,
    org: String,
    apps: [String; 2],
    keys: [String; 2],
    reader: String,
    db_url: String,
}

/// A hosted deployment with one org of two apps, a key in each, and a key
/// that only reads.
async fn tenants() -> Tenants {
    let dir = tempfile::tempdir().unwrap().keep();
    // On disk, so a test can move a row's clock from a connection of its own.
    let db_url = format!("sqlite://{}/uploads.db?mode=rwc", dir.display());
    let db = Arc::new(SqliteDatabase::connect(&db_url).await.unwrap());
    let (app, state) = harness::app_and_state_in(db.clone(), &dir, |_| {}, Some(MASTER), Mode::Hosted).await;
    let now = chrono::Utc::now();
    let org = litegen::types::Organization {
        id: "org-up".into(),
        name: "Up".into(),
        slug: "up".into(),
        plan: "free".into(),
        status: "active".into(),
        created_at: now,
        updated_at: now,
    };
    db.create_organization(&org).await.unwrap();
    let (mut apps, mut keys) = (Vec::new(), Vec::new());
    let mint = |app: String, scopes: &'static str| {
        let (db, org) = (db.clone(), org.id.clone());
        async move {
            let kp = litegen::auth::secrets::generate_key_pair();
            db.create_api_key_scoped(&org, &app, &kp.public_id, "k", &kp.secret_hash, &kp.prefix, None, None, scopes, None, None).await.unwrap();
            kp.secret
        }
    };
    for n in ["one", "two"] {
        let a = litegen::types::Application {
            id: format!("app-up-{n}"),
            org_id: org.id.clone(),
            name: n.into(),
            slug: n.into(),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        db.create_application(&a).await.unwrap();
        keys.push(mint(a.id.clone(), "generate").await);
        apps.push(a.id);
    }
    let reader = mint(apps[0].clone(), "read").await;
    Tenants { app, state, db, dir, org: org.id, apps: apps.try_into().unwrap(), keys: keys.try_into().unwrap(), reader, db_url }
}

#[tokio::test]
async fn a_picture_from_the_callers_machine_is_uploaded_and_edited() {
    let t = tenants().await;
    let key = Some(t.keys[0].as_str());
    let (s, up) = post_as(&t.app, key, "/v1/uploads", json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{up}");
    assert_eq!((up["object"].as_str(), up["max_bytes"].as_u64()), (Some("upload"), Some(256 * MIB as u64)), "{up}");
    let left = seconds_until(&up["upload_url_expires_at"]);
    assert!((880..=900).contains(&left), "the link works for 15 minutes: {left}");
    assert!(stored_uploads(&t.dir).is_empty(), "nothing is stored until the file arrives");

    let picture = picture(32, 24);
    let id = up["id"].as_str().unwrap();
    let (s, got) = put(&t.app, up["upload_url"].as_str().unwrap(), png(&picture)).await;
    assert_eq!(s, StatusCode::CREATED, "{got}");
    assert_eq!(
        (got["id"].as_str(), got["kind"].as_str(), got["content_type"].as_str(), got["format"].as_str()),
        (Some(id), Some("image"), Some("image/png"), Some("png")),
        "{got}"
    );
    assert_eq!((got["size_bytes"].as_u64(), got["width"].as_u64(), got["height"].as_u64()), (Some(png(&picture).len() as u64), Some(32), Some(24)), "{got}");
    assert_eq!(got["reference"], json!({ "type": "upload", "value": id }));
    let left = seconds_until(&got["expires_at"]);
    assert!((86_300..=86_400).contains(&left), "litegen keeps it a day: {left}");
    assert_eq!(stored_uploads(&t.dir).len(), 1);

    // The model gets exactly that picture: outside the box, every pixel is its own.
    let (s, made) = post_as(&t.app, key, "/v1/images/generations", edit(id)).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    let out = base64::engine::general_purpose::STANDARD.decode(made["data"][0]["b64_json"].as_str().unwrap()).unwrap();
    let out = image::load_from_memory(&out).unwrap().to_rgba8();
    assert_eq!(out.dimensions(), (32, 24));
    for (x, y, p) in out.enumerate_pixels() {
        let edited = (4..12).contains(&x) && (4..12).contains(&y);
        assert_eq!(p == picture.get_pixel(x, y), !edited, "at {x},{y}");
    }
    // It is still there for the next try, and the request's record names it.
    let (s, again) = post_as(&t.app, key, "/v1/images/generations", edit(id)).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    let recorded = t.db.get_generation(again["id"].as_str().unwrap()).await.unwrap().expect("its row").metadata.unwrap();
    assert!(recorded.to_string().contains(&format!("\"upload_id\":\"{id}\"")), "{recorded}");
}

#[tokio::test]
async fn an_uploaded_clip_or_mesh_is_a_source() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let mut clip = Vec::new();
    {
        let mut gif = image::codecs::gif::GifEncoder::new(&mut clip);
        for n in 0..4u8 {
            let frame = ImageBuffer::from_pixel(8, 8, Rgba([n * 40, 9, 9, 255]));
            gif.encode_frame(image::Frame::from_parts(frame, 0, 0, image::Delay::from_numer_denom_ms(250, 1))).unwrap();
        }
    }
    let clip = uploaded(&app, None, clip).await;
    let extend =
        |source: Value| json!({ "model": "mock/extend-video", "prompt": "it goes on", "source_video": source, "direction": "forward", "duration_seconds": 1 });
    let (s, job) = post_as(&app, None, "/v1/videos/generations", extend(json!({ "type": "upload", "value": clip["id"], "format": "gif" }))).await;
    assert_eq!(s, StatusCode::OK, "{job}");

    let mesh = uploaded(&app, None, b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n".to_vec()).await;
    assert_eq!((mesh["kind"].as_str(), mesh.get("format")), (Some("unknown"), None), "an OBJ can't be told from other text: {mesh}");
    let rig = |source: Value| json!({ "model": "mock/rig-3d", "source_model": source });
    let (s, job) = post_as(&app, None, "/v1/models3d/generations", rig(json!({ "type": "upload", "value": mesh["id"], "format": "obj" }))).await;
    assert_eq!(s, StatusCode::OK, "{job}");

    // As a url or base64 source does, an upload names its container.
    let (s, refused) = post_as(&app, None, "/v1/models3d/generations", rig(json!({ "type": "upload", "value": mesh["id"] }))).await;
    assert_eq!((s, refused["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("source_format_required")), "{refused}");
    // One that isn't there is refused before anything runs.
    let (s, refused) = post_as(&app, None, "/v1/videos/generations", extend(json!({ "type": "upload", "value": uuid::Uuid::new_v4(), "format": "gif" }))).await;
    assert_eq!((s, refused["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("source_not_found")), "{refused}");
}

#[tokio::test]
async fn an_upload_says_what_the_file_is_and_how_to_name_it() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let mp4 = [&[0u8, 0, 0, 24][..], b"ftypisom", &[0; 16]].concat();
    let mov = [&[0u8, 0, 0, 20][..], b"ftypqt  ", &[0; 16]].concat();
    let usdz = [&b"PK\x03\x04"[..], &[0; 22], &[9, 0, 0, 0], b"scene.usd", &[0; 8]].concat();
    for (file, kind, format) in [
        (mp4, "video", "mp4"),
        (mov, "video", "mov"),
        (b"\x1a\x45\xdf\xa3 webm".to_vec(), "video", "webm"),
        (b"glTF\x02\0\0\0".to_vec(), "model3d", "glb"),
        (b"Kaydara FBX Binary  \0\x1a\0".to_vec(), "model3d", "fbx"),
        (b"ply\nformat ascii 1.0\n".to_vec(), "model3d", "ply"),
        (usdz, "model3d", "usdz"),
    ] {
        let up = uploaded(&app, None, file).await;
        assert_eq!((up["kind"].as_str(), up["format"].as_str()), (Some(kind), Some(format)), "{up}");
        assert_eq!(up["reference"], json!({ "type": "upload", "value": up["id"], "format": format }), "ready to pass as a source");
    }
}

/// A phone's photo is a HEIC, which no model takes and whose first bytes are
/// a video's. It is refused as it arrives, saying what it is and how to
/// convert it, and the same link then takes the converted file at once.
#[tokio::test]
async fn an_image_no_model_takes_is_refused_with_the_way_to_convert_it() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (_, url) = link(&app, None).await;
    let boxed = |brand: &[u8]| [&[0u8, 0, 0, 24][..], b"ftyp", brand, &[0; 16]].concat();
    for (file, named) in [
        (boxed(b"heic"), "HEIC"),
        (boxed(b"mif1"), "HEIC"),
        (boxed(b"avif"), "AVIF"),
        (b"II*\0\x08\0\0\0 tiff".to_vec(), "TIFF"),
        (b"MM\0*\0\0\0\x08 tiff".to_vec(), "TIFF"),
    ] {
        let (s, e) = put(&app, &url, file).await;
        assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::UNSUPPORTED_MEDIA_TYPE, Some("upload_unsupported_image")), "{named}: {e}");
        let said = e["error"]["message"].as_str().unwrap();
        assert!(said.contains(named) && said.contains("PNG, JPEG, WebP or GIF") && said.contains("sips"), "{said}");
    }
    let (s, sent) = put(&app, &url, png(&picture(8, 8))).await;
    assert_eq!(s, StatusCode::CREATED, "{sent}");
}

/// `curl -F file=@photo.png` wraps the file in a form. That would be kept as a
/// file of no kind, and spend the link; it is refused, saying how to send the
/// file itself, and the link then takes it.
#[tokio::test]
async fn a_form_is_refused_with_the_way_to_send_the_file() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (_, url) = link(&app, None).await;
    let form = [
        &b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n"[..],
        &png(&picture(8, 8)),
        b"\r\n--b--\r\n",
    ]
    .concat();
    let sent_as = |kind: &str| Request::put(path_of(&url)).header("content-type", kind).body(Body::from(form.clone())).unwrap();
    let (s, e) = call(&app, sent_as("multipart/form-data; boundary=b")).await;
    assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::UNSUPPORTED_MEDIA_TYPE, Some("upload_is_form")), "{e}");
    assert!(e["error"]["message"].as_str().unwrap().contains("curl --fail-with-body -T"), "{e}");
    let (s, up) = put(&app, &url, png(&picture(8, 8))).await;
    assert_eq!((s, up["kind"].as_str()), (StatusCode::CREATED, Some("image")), "{up}");
}

#[tokio::test]
async fn a_link_works_once_for_its_own_upload_and_for_fifteen_minutes() {
    let t = tenants().await;
    let key = Some(t.keys[0].as_str());
    let (id, url) = link(&t.app, key).await;
    let (other_id, other_url) = link(&t.app, key).await;

    // Another upload's id, another app, a later expiry, another signature:
    // each is refused, and none of them spends the link.
    let expires = url.split("expires=").nth(1).unwrap().split('&').next().unwrap();
    let later = (expires.parse::<i64>().unwrap() + 3600).to_string();
    // Its last digit, changed to one it isn't.
    let (signed, last) = url.split_at(url.len() - 1);
    for forged in [
        url.replace(&id, &other_id),
        url.replace(&t.apps[0], &t.apps[1]),
        url.replace(expires, &later),
        format!("{signed}{}", if last == "0" { "1" } else { "0" }),
        url.split("&signature=").next().unwrap().to_string(),
        url.replace(&id, "..%2f..%2fescape"),
    ] {
        let (s, e) = put(&t.app, &forged, png(&picture(8, 8))).await;
        assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("upload_link_invalid")), "{forged}: {e}");
    }
    assert!(stored_uploads(&t.dir).is_empty());

    let (s, first) = put(&t.app, &url, png(&picture(8, 8))).await;
    assert_eq!(s, StatusCode::CREATED, "{first}");
    let (s, second) = put(&t.app, &url, png(&picture(9, 9))).await;
    assert_eq!((s, second["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("upload_already_used")), "{second}");
    let kept = image::open(&stored_uploads(&t.dir)[0]).err().map(|_| std::fs::read(&stored_uploads(&t.dir)[0]).unwrap());
    assert_eq!(kept.map(|b| image::load_from_memory(&b).unwrap().to_rgba8().dimensions()), Some((8, 8)), "the first file stands");

    // A body that breaks off or holds nothing is no file, and leaves the link
    // good for another try at once.
    for _ in 0..20 {
        let broken = futures::stream::iter([Ok(bytes::Bytes::from_static(b"\x89PNG\r\n\x1a\n")), Err(std::io::Error::other("the connection broke"))]);
        let (s, e) = put(&t.app, &other_url, Body::from_stream(broken)).await;
        assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("body_unreadable")), "{e}");
        let (s, empty) = put(&t.app, &other_url, Body::from_stream(futures::stream::empty::<Result<bytes::Bytes, std::io::Error>>())).await;
        assert_eq!((s, empty["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("upload_empty")), "{empty}");
    }
    let (s, retried) = put(&t.app, &other_url, png(&picture(8, 8))).await;
    assert_eq!(s, StatusCode::CREATED, "{retried}");
}

#[tokio::test]
async fn an_expired_link_says_so() {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over(db, &dir).await;
    let id = uuid::Uuid::new_v4().to_string();
    let query = state.router.link_signer.upload_query("platform", &id, chrono::Utc::now().timestamp() - 1);
    let (s, e) = put(&app, &format!("/v1/uploads/{id}?{query}"), png(&picture(8, 8))).await;
    assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::GONE, Some("upload_link_expired")), "{e}");
}

#[tokio::test]
async fn an_upload_is_its_own_apps_alone() {
    let t = tenants().await;
    let up = uploaded(&t.app, Some(&t.keys[0]), png(&picture(16, 16))).await;
    let id = up["id"].as_str().unwrap();
    let as_unknown = post_as(&t.app, Some(&t.keys[1]), "/v1/images/generations", edit(&uuid::Uuid::new_v4().to_string())).await;
    let theirs = post_as(&t.app, Some(&t.keys[1]), "/v1/images/generations", edit(id)).await;
    assert_eq!((theirs.0, theirs.1["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("source_not_found")), "{}", theirs.1);
    let without_ids =
        |v: &Value| v["error"]["message"].as_str().unwrap().split_whitespace().filter(|w| uuid::Uuid::parse_str(w).is_err()).collect::<Vec<_>>().join(" ");
    assert_eq!(without_ids(&theirs.1), without_ids(&as_unknown.1), "it isn't said to exist");
    for odd in ["", "../app-up-one/x", "%2e%2e/x", "not-an-id"] {
        let (s, e) = post_as(&t.app, Some(&t.keys[0]), "/v1/images/generations", edit(odd)).await;
        assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("source_not_found")), "{odd:?}: {e}");
    }
    // No route serves it, whatever the key in its path.
    let file = &stored_uploads(&t.dir)[0];
    let key = file.strip_prefix(&t.dir).unwrap().to_str().unwrap();
    let served = t.app.clone().oneshot(Request::get(format!("/v1/models3d/assets/{key}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(served.status(), StatusCode::NOT_FOUND);
    // Making one needs the scope a generation does.
    let (s, e) = post_as(&t.app, Some(&t.reader), "/v1/uploads", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");
    let (s, _) = post_as(&t.app, None, "/v1/uploads", json!({})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_upload_over_its_limit_is_refused_and_keeps_nothing() {
    let t = tenants().await;
    let key = Some(t.keys[0].as_str());
    // Said up front: refused before a byte of it is read.
    let (_, url) = link(&t.app, key).await;
    let huge = Request::put(path_of(&url)).header("content-length", (257 * MIB).to_string()).body(Body::empty()).unwrap();
    let (s, e) = call(&t.app, huge).await;
    assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("upload_too_large")), "{e}");
    // An image is held to what an image reference may be, as its bytes arrive.
    let mut file = png(&picture(8, 8));
    file.resize(20 * MIB + 1, 0);
    let chunks = file.chunks(MIB).map(|c| Ok::<_, std::io::Error>(bytes::Bytes::copy_from_slice(c))).collect::<Vec<_>>();
    let (s, e) = put(&t.app, &url, Body::from_stream(futures::stream::iter(chunks))).await;
    assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("upload_too_large")), "{e}");
    assert!(e["error"]["message"].as_str().unwrap().contains("20 MiB"), "{e}");
    assert!(stored_uploads(&t.dir).is_empty(), "nothing kept");
    let spool = std::fs::read_dir(t.dir.join("litegen").join(".spool")).map(|d| d.count()).unwrap_or(0);
    assert_eq!(spool, 0, "nor spooled");
    // Neither try holds space or spends the link.
    let (s, ok) = put(&t.app, &url, png(&picture(8, 8))).await;
    assert_eq!(s, StatusCode::CREATED, "{ok}");
}

#[tokio::test]
async fn an_app_holds_two_gibibytes_of_uploads_at_most() {
    let t = tenants().await;
    // Eight files of 256 MiB, as their reservations record them.
    let file = litegen::store::KeptFile { url: "http://x/y".into(), place: None };
    for n in 0..8 {
        let made =
            t.db.reserve_upload("app", &t.apps[0], &format!("full-{n}"), &file, 256 * MIB as i64, chrono::Duration::hours(24), 2048 * MIB as i64)
                .await
                .unwrap();
        assert!(matches!(made, litegen::db::UploadReservation::Reserved(_)), "{n}: {made:?}");
    }
    let (_, url) = link(&t.app, Some(&t.keys[0])).await;
    let (s, full) = put(&t.app, &url, png(&picture(8, 8))).await;
    assert_eq!((s, full["error"]["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("uploads_full")), "{full}");
    assert!(stored_uploads(&t.dir).is_empty());
    uploaded(&t.app, Some(&t.keys[1]), png(&picture(8, 8))).await; // the other app has its own room
}

#[tokio::test]
async fn an_upload_is_deleted_after_a_day_or_with_its_app() {
    let t = tenants().await;
    let worker = litegen::access::present::Presenting::of(&t.state);
    let first = uploaded(&t.app, Some(&t.keys[0]), png(&picture(8, 8))).await;
    tenant_files::delete_all_due(&worker, None, 10).await;
    assert_eq!(stored_uploads(&t.dir).len(), 1, "not due yet");
    let clock = sqlx::SqlitePool::connect(&t.db_url).await.unwrap();
    sqlx::query("UPDATE tenant_file_deletions SET next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', next_attempt_at, '-86400 seconds')")
        .execute(&clock)
        .await
        .unwrap();
    assert_eq!(tenant_files::delete_all_due(&worker, None, 10).await.deleted, 1, "a day later");
    assert!(stored_uploads(&t.dir).is_empty());
    let (s, gone) = post_as(&t.app, Some(&t.keys[0]), "/v1/images/generations", edit(first["id"].as_str().unwrap())).await;
    assert_eq!((s, gone["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("source_not_found")), "{gone}");
    assert!(gone["error"]["message"].as_str().unwrap().contains("24 hours"), "says why it may be gone: {gone}");

    // Deleting an app, or the org of the other, takes its uploads at once.
    for (n, uri) in [(0, format!("/v1/apps/{}", t.apps[0])), (1, format!("/v1/orgs/{}", t.org))] {
        let (_, unused) = link(&t.app, Some(&t.keys[n])).await;
        uploaded(&t.app, Some(&t.keys[n]), png(&picture(8, 8))).await;
        assert_eq!(stored_uploads(&t.dir).len(), 1);
        let (s, e) = call(&t.app, Request::delete(&uri).header("authorization", format!("Bearer {MASTER}")).body(Body::empty()).unwrap()).await;
        assert!(s.is_success(), "{uri}: {s} {e}");
        for _ in 0..500 {
            if stored_uploads(&t.dir).is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(stored_uploads(&t.dir).is_empty(), "{uri}: its uploads went with it");
        let (s, e) = put(&t.app, &unused, png(&picture(8, 8))).await;
        assert_eq!((s, e["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("upload_link_invalid")), "a deleted app's link takes nothing: {e}");
    }
}

/// An image a request only names is held in memory while the
/// request runs, once for each time it is named. Each copy takes its share of
/// the room litegen has for request bodies, half of it at most for one
/// request, and gives it back when the request ends. A request that names more
/// is told so: no wait would get it in.
#[tokio::test]
async fn every_image_a_request_names_takes_its_share_of_the_servers_memory() {
    // Room for 25 MiB of bodies, and so for 12.5 MiB of what a request names.
    let dir = tempfile::tempdir().unwrap();
    let (app, db) = harness::app_with(dir.path(), |c| c.backpressure.memory_mb = Some(1)).await;
    let image_of = async |bytes: usize| {
        let mut file = png(&picture(8, 8));
        file.resize(bytes, 0);
        uploaded(&app, None, file).await["id"].as_str().unwrap().to_string()
    };
    let views = async |id: &str, names: &[&str]| {
        let refs: Vec<Value> = names.iter().map(|view| json!({ "type": "upload", "value": id, "role": format!("view-{view}") })).collect();
        post_as(&app, None, "/v1/models3d/generations", json!({ "model": "mock/all-params-3d", "prompt": "a chair", "reference_images": refs })).await
    };
    let id = image_of(4 * MIB).await;
    let (s, v) = views(&id, &["front", "back"]).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let made = db.count_generations().await.unwrap();
    let (s, v) = views(&id, &["front", "back", "left", "right", "top"]).await;
    assert_eq!(
        (s, v["error"]["code"].as_str(), v["error"]["param"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("source_too_large"), Some("reference_images")),
        "{v}"
    );
    assert!(v["error"]["message"].as_str().is_some_and(|m| m.contains("13107200 bytes")), "it says how much a request may name: {v}");
    assert_eq!(db.count_generations().await.unwrap(), made, "nothing ran");
    let (s, v) = views(&id, &["front", "back"]).await;
    assert_eq!(s, StatusCode::OK, "the refused request gave back what it held: {v}");
    // A small server still takes one image larger than a request's half.
    let large = image_of(19 * MIB).await;
    let (s, v) = views(&large, &["front"]).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// However many values a request's JSON has, it may name a file: the first is
/// taken whole on the smallest server too. It was told that a file of 100 bytes
/// was too large.
#[tokio::test]
async fn a_request_of_many_values_may_name_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |c| c.backpressure.memory_mb = Some(1)).await;
    let id = uploaded(&app, None, png(&picture(8, 8))).await["id"].clone();
    for values in [10, 20_000, 20_600, 49_000] {
        let named = json!([{ "type": "upload", "value": id, "role": "init" }]);
        let ask = json!({ "model": "mock/base64-refs-image", "prompt": "x", "strict": false, "extra": { "pad": vec![0; values] }, "reference_images": named });
        let (s, v) = post_as(&app, None, "/v1/images/generations", ask).await;
        assert_eq!(s, StatusCode::OK, "{values} values: {v}");
    }
}

/// The smallest server takes the largest body there is, and the file it names:
/// told that a request may name 0 bytes, nobody could do anything about it.
#[tokio::test]
async fn the_smallest_server_takes_the_largest_body_and_a_file_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |c| c.backpressure.memory_mb = Some(1)).await;
    let id = uploaded(&app, None, png(&picture(8, 8))).await["id"].clone();
    let named = json!([{ "type": "upload", "value": id, "role": "init" }]);
    let ask = |pad: usize| json!({ "model": "mock/base64-refs-image", "prompt": "x", "strict": false, "extra": { "pad": "x".repeat(pad) }, "reference_images": named });
    let rest = ask(0).to_string().len();
    let (status, answer) = post_as(&app, None, "/v1/images/generations", ask(25 * 1024 * 1024 - 2048 - rest)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// A request that no vendor here could serve is refused before litegen reads
/// or stores a byte for it: whoever sends it pays nothing.
#[tokio::test]
async fn what_no_vendor_serves_is_refused_before_its_files_are_read() {
    let dir = tempfile::tempdir().unwrap().keep();
    let (app, _db) = harness::app_with(&dir, |_| {}).await;
    let named = |role: &str| json!([{ "type": "upload", "value": "gone", "role": role }]);
    for (path, model, role) in [
        ("/v1/images/generations", "openai/gpt-image-2", "init"),
        ("/v1/videos/generations", "runway/gen4.5", "first_frame"),
        ("/v1/models3d/generations", "tripo/h3.1", "init"),
    ] {
        let (s, v) = post_as(&app, None, path, json!({ "model": model, "prompt": "a chair", "reference_images": named(role) })).await;
        assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("provider_not_configured")), "{model}: {v}");
    }
}

/// An image litegen made and kept is an input whatever its size: the 20 MiB
/// one by link may have would shut out a 4K picture made here a minute ago.
#[tokio::test]
async fn an_image_litegen_kept_is_a_reference_whatever_its_size() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let (s, made) = post_as(&app, None, "/v1/images/generations", json!({ "model": "mock/image-gen", "prompt": "a fox" })).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    let id = made["id"].as_str().unwrap();
    let kept = files_under(dir.path())
        .into_iter()
        .find(|f| f.to_string_lossy().contains(id))
        .unwrap_or_else(|| panic!("no file of {id} in {:?}", files_under(dir.path())));
    std::fs::OpenOptions::new().write(true).open(kept).unwrap().set_len(30 * MIB as u64).unwrap();
    let again = json!({ "model": "mock/base64-refs-image", "prompt": "the same, at night", "reference_images": [{ "type": "generation", "value": id, "role": "init" }] });
    let (s, v) = post_as(&app, None, "/v1/images/generations", again).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// But whatever lies in a tenant's bucket under its name isn't litegen's
/// picture: a file that is none, or far larger than any, is refused, not held
/// in memory and sent on.
#[tokio::test]
async fn a_kept_file_that_is_no_picture_is_no_reference() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let (s, made) = post_as(&app, None, "/v1/images/generations", json!({ "model": "mock/image-gen", "prompt": "a fox" })).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    let id = made["id"].as_str().unwrap();
    let kept = files_under(dir.path()).into_iter().find(|f| f.to_string_lossy().contains(id)).unwrap();
    let ask = || json!({ "model": "mock/base64-refs-image", "prompt": "the same, at night", "reference_images": [{ "type": "generation", "value": id, "role": "init" }] });
    std::fs::OpenOptions::new().write(true).open(&kept).unwrap().set_len(65 * MIB as u64).unwrap();
    let (s, v) = post_as(&app, None, "/v1/images/generations", ask()).await;
    assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_too_large")), "{v}");
    std::fs::write(&kept, b"<html>moved</html>").unwrap();
    let (s, v) = post_as(&app, None, "/v1/images/generations", ask()).await;
    assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_format_unsupported")), "{v}");
}

/// A mesh past what litegen's reader takes is refused by its size, before it
/// is read, in a container its vendor takes as in one that it doesn't.
#[tokio::test]
async fn a_mesh_too_large_to_read_is_refused_by_its_size() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let id = uploaded(
        &app,
        None,
        b"v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3
"
        .to_vec(),
    )
    .await["id"]
        .clone();
    let file = files_under(dir.path()).into_iter().find(|f| f.to_string_lossy().contains(id.as_str().unwrap())).unwrap();
    std::fs::OpenOptions::new().write(true).open(file).unwrap().set_len(129 * MIB as u64).unwrap();
    let ask = json!({ "model": "mock/remesh-3d", "source_model": { "type": "upload", "value": id, "format": "obj" } });
    let (s, v) = post_as(&app, None, "/v1/models3d/generations", ask).await;
    assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_too_large")), "{v}");
}

fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    entries.flat_map(|p| if p.is_dir() { files_under(&p) } else { vec![p] }).collect()
}

/// A mesh in a container its vendor doesn't take is converted first, so what
/// it becomes is held to the size the vendor takes, not the file as sent: an
/// OBJ is text, three times and more what its GLB is.
#[tokio::test]
async fn a_mesh_that_is_converted_is_held_to_its_vendors_size_as_converted() {
    let (app, _db) = harness::app_with_mock_3d().await;
    // `mock/remesh-3d` takes a glb of up to 50 MiB.
    let mut obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 1 2 4\nf 1 3 4\nf 2 3 4\n#".to_vec();
    obj.resize(51 * MIB, b'x');
    let up = uploaded(&app, None, obj).await;
    let ask = json!({ "model": "mock/remesh-3d", "source_model": { "type": "upload", "value": up["id"], "format": "obj" } });
    let (s, v) = post_as(&app, None, "/v1/models3d/generations", ask).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}
