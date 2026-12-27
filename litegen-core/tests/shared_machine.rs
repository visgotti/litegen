//! On a machine with some memory to share, work on 3D files takes what each file
//! takes: a small one runs beside other work, one that turns out to take more
//! has more, and one that takes more than there is is refused by that.
//!
//! Its own test binary: what is set aside for such work is the process's, 200
//! MiB here. The tests hold parts of it, so they run one at a time.

mod harness; // see harness/mod.rs — real create_router + in-memory sqlite

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use base64::Engine;
use litegen::mesh::{self, fixtures, scene::ImageFormat, MeshFormat};
use litegen::util::heavy;
use serde_json::{json, Value};
use tower::ServiceExt;

/// A tokio lock: the guard is held across awaits.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn app() -> (Router, tempfile::TempDir) {
    heavy::set_aside(200 << 20);
    let dir = tempfile::tempdir().unwrap();
    (harness::app_with(dir.path(), |_| {}).await.0, dir)
}

async fn convert(app: &Router, query: &str, file: Vec<u8>) -> axum::response::Response {
    let request = Request::post(format!("/v1/utils/models3d/convert?{query}")).body(Body::from(file)).unwrap();
    app.clone().oneshot(request).await.unwrap()
}

/// A mock model's operation on a mesh.
async fn remesh(app: &Router, source: Value) -> (StatusCode, Value) {
    let ask = json!({ "model": "mock/remesh-3d", "source_model": source });
    let request = Request::post("/v1/models3d/generations").header("content-type", "application/json").body(Body::from(ask.to_string())).unwrap();
    let answer = app.clone().oneshot(request).await.unwrap();
    (answer.status(), harness::json_body(answer).await)
}

fn sent(glb: &[u8]) -> Value {
    json!({ "type": "base64", "format": "glb", "value": base64::engine::general_purpose::STANDARD.encode(glb) })
}

/// A textured model whose texture is a WebP of one colour, `side` pixels wide
/// and high.
fn with_a_webp(side: u32) -> Vec<u8> {
    let mut webp = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(side, side, image::Rgba([9, 90, 200, 255])).write_to(&mut webp, image::ImageFormat::WebP).unwrap();
    let mut scene = fixtures::textured();
    (scene.images[0].format, scene.images[0].data) = (ImageFormat::Webp, webp.into_inner());
    mesh::glb::write_scene(&scene).unwrap()
}

/// A cube in a file of 1.8 MB that is counted for more than 200 MiB: it holds a
/// quarter of a million tiny objects, in a part of a glTF that means nothing.
fn a_cube_that_takes_much() -> Vec<u8> {
    let cube = mesh::glb::write_scene(&fixtures::cube()).unwrap();
    let json_len = u32::from_le_bytes(cube[12..16].try_into().unwrap()) as usize;
    let (json, rest) = cube[20..].split_at(json_len);
    let mut json = String::from_utf8(json.to_vec()).unwrap().trim_end().strip_suffix('}').unwrap().to_string();
    json += &format!(r#","extras":[0{}]}}"#, r#",{"":0}"#.repeat(250_000));
    json += &" ".repeat(json.len().next_multiple_of(4) - json.len());
    let len = |bytes: usize| (bytes as u32).to_le_bytes();
    [&cube[..8], &len(20 + json.len() + rest.len()), &len(json.len()), &cube[16..20], json.as_bytes(), rest].concat()
}

/// A small file has no need of the whole machine: it is converted, or read for
/// an operation, while other work has half of the memory.
#[tokio::test]
async fn a_small_3d_file_is_worked_on_beside_other_work() {
    let _one = ONE_AT_A_TIME.lock().await;
    let (app, _dir) = app().await;
    let cube = litegen::providers::model3d::glb::generate_cube_glb("a cube");
    let _others = heavy::share(100 << 20).await;
    let served = async {
        let made = convert(&app, "from=glb&to=obj", cube.clone()).await;
        assert_eq!(made.status(), StatusCode::OK);
        let (status, body) = remesh(&app, sent(&cube)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    };
    tokio::time::timeout(Duration::from_secs(10), served).await.expect("there is room for it");
}

/// What a file takes shows only as it is read. One that takes more than its
/// size says has more, and becomes what it would with memory to spare.
#[tokio::test]
async fn a_file_that_turns_out_to_take_more_has_more() {
    let _one = ONE_AT_A_TIME.lock().await;
    let (app, _dir) = app().await;
    let made = convert(&app, "from=glb&to=glb", with_a_webp(2_000)).await;
    assert_eq!(made.status(), StatusCode::OK);
    assert!(made.headers().get("x-litegen-conversion-losses").is_none());
    let made = axum::body::to_bytes(made.into_body(), usize::MAX).await.unwrap();
    let scene = mesh::read_scene(&made, MeshFormat::Glb, &mesh::NoSidecars).unwrap().scene;
    assert_eq!(scene.images[0].format, ImageFormat::Png);
}

/// One that takes more than there is is refused before it takes it, and the
/// answer says so.
#[tokio::test]
async fn a_file_that_takes_more_than_there_is_is_refused_by_that() {
    let _one = ONE_AT_A_TIME.lock().await;
    let (app, _dir) = app().await;
    // The texture's own header, now of 4096 x 4096 pixels.
    let mut large = with_a_webp(16);
    let at = large.windows(4).position(|chunk| chunk == b"VP8L").unwrap() + 9;
    large[at..at + 4].copy_from_slice(&(4095u32 | (4095 << 14)).to_le_bytes());
    let refused = convert(&app, "from=glb&to=glb", large).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = harness::json_body(refused).await;
    assert_eq!(body["error"]["code"], "mesh_unsupported", "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("too large to work on here: it takes "), "{body}");

    let (status, body) = remesh(&app, sent(&a_cube_that_takes_much())).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::UNPROCESSABLE_ENTITY, &json!("source_too_large")), "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("and there are 209 MB for it"), "{body}");
}

/// A vendor's mesh has been paid for: it is worked on whatever it takes, with
/// all the memory there is to itself.
#[tokio::test]
async fn what_was_made_here_is_worked_on_whatever_it_takes() {
    let _one = ONE_AT_A_TIME.lock().await;
    let (app, dir) = app().await;
    let ask = json!({ "model": "mock/mesh-3d", "prompt": "a crate" });
    let request = Request::post("/v1/models3d/generations").header("content-type", "application/json").body(Body::from(ask.to_string())).unwrap();
    let job = harness::json_body(app.clone().oneshot(request).await.unwrap()).await;
    let id = job["id"].as_str().unwrap();
    assert_eq!(harness::poll_until_terminal(&app, id).await["status"], "completed");
    let kept = harness::kept_file(dir.path(), "litegen/3d", id, "glb").expect("on disk");
    std::fs::write(kept, a_cube_that_takes_much()).unwrap();
    let (status, body) = remesh(&app, json!({ "type": "generation", "value": id })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
