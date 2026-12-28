//! On a machine with little memory, work that takes much of it for a moment (a
//! picture decoded, a mesh read and written) runs one piece after another,
//! whichever kind it is, and everybody is served.
//!
//! Its own test binary: what is set aside for such work is the process's. A
//! test that holds all of it shows who waits for it. What each piece takes of it
//! is `shared_machine.rs`'s.

mod harness; // see harness/mod.rs — real create_router + in-memory sqlite
mod mcp_support;

use std::future::Future;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use base64::Engine;
use litegen::util::heavy;
use serde_json::{json, Value};
use tower::ServiceExt;

/// What a machine of 400 MiB sets aside: enough for the files here, and less
/// than would let anybody send larger ones than the least that is always taken.
const SET_ASIDE: u64 = 200 << 20;

async fn app() -> (Router, tempfile::TempDir) {
    heavy::set_aside(SET_ASIDE);
    let dir = tempfile::tempdir().unwrap();
    (harness::app_with(dir.path(), |_| {}).await.0, dir)
}

/// What `work` comes to, once it is shown to wait while other work has all the
/// memory there is.
async fn after_waiting<T: Send + 'static>(what: &str, work: impl Future<Output = T> + Send + 'static) -> T {
    let everything = heavy::share(u64::MAX).await;
    let working = tokio::spawn(work);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!working.is_finished(), "{what} didn't wait for the memory it takes");
    drop(everything);
    tokio::time::timeout(Duration::from_secs(60), working).await.unwrap_or_else(|_| panic!("{what} never had its turn")).unwrap()
}

async fn post(app: Router, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::post(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let answer = app.oneshot(request).await.unwrap();
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// A 64 × 64 picture of one colour, in base64.
fn picture(rgb: [u8; 3]) -> String {
    let image = image::RgbImage::from_pixel(64, 64, image::Rgb(rgb));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(png.into_inner())
}

fn edit() -> Value {
    let refs = json!([{ "type": "base64", "value": picture([9, 90, 200]), "role": "init" }, { "type": "base64", "value": picture([255; 3]), "role": "mask" }]);
    json!({ "model": "mock/inpainting-image", "prompt": "make it glow", "reference_images": refs, "preserve_unmasked": true })
}

fn convert(app: &Router) -> impl Future<Output = axum::response::Response> {
    let glb = litegen::providers::model3d::glb::generate_cube_glb("a cube");
    let request = Request::post("/v1/utils/models3d/convert?from=glb&to=obj").body(Body::from(glb)).unwrap();
    let app = app.clone();
    async move { app.oneshot(request).await.unwrap() }
}

#[tokio::test]
async fn pictures_wait_for_the_memory_they_take() {
    let (app, _dir) = app().await;
    let (status, body) = after_waiting("a partial edit", post(app.clone(), "/v1/images/generations", edit())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cut = json!({ "model": "mock/segment-image", "image": picture([9, 90, 200]), "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 9, "h": 9 }] });
    let (status, body) = after_waiting("a segmentation", post(app, "/v1/images/segmentations", cut)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_agents_previews_wait_for_the_memory_they_take() {
    heavy::set_aside(SET_ASIDE);
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let made = after_waiting("a preview", async move {
        mcp_support::Mcp::new(&app, "/mcp").call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" })).await
    })
    .await;
    assert!(made["content"].as_array().unwrap().iter().any(|block| block["type"] == "image"), "{made}");
}

#[tokio::test]
async fn a_source_mesh_waits_for_the_memory_it_takes() {
    let (app, _dir) = app().await;
    let mesh = base64::engine::general_purpose::STANDARD.encode(litegen::providers::model3d::glb::generate_cube_glb("a cube"));
    let ask = json!({ "model": "mock/remesh-3d", "source_model": { "type": "base64", "value": mesh, "format": "glb" } });
    let (status, body) = after_waiting("a source mesh", post(app, "/v1/models3d/generations", ask)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// A finished job's files are put together in the poll that sees it finish.
#[tokio::test]
async fn a_delivery_waits_for_the_memory_it_takes() {
    let (app, _dir) = app().await;
    let (status, job) =
        post(app.clone(), "/v1/models3d/generations", json!({ "model": "mock/mesh-3d", "prompt": "a crate", "output_formats": ["glb", "obj"] })).await;
    assert_eq!(status, StatusCode::OK, "{job}");
    let id = job["id"].as_str().unwrap().to_string();
    let done = after_waiting("a delivery", async move { harness::poll_until_terminal(&app, &id).await }).await;
    assert_eq!(done["status"], "completed", "{done}");
}

/// Send `file` to a link of its own: what litegen says of it.
async fn upload(app: Router, file: Vec<u8>) -> Value {
    let (status, link) = post(app.clone(), "/v1/uploads", json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{link}");
    let url = link["upload_url"].as_str().unwrap();
    let send = Request::put(&url[url.find("/v1/").unwrap()..]).body(Body::from(file)).unwrap();
    harness::json_body(app.oneshot(send).await.unwrap()).await
}

/// Some pictures are read whole to be measured, so an upload's is too in its
/// turn. The file has arrived by then, and is stored whatever comes of it. A PNG
/// says its size in its first bytes, and waits for nobody.
#[tokio::test]
async fn an_uploaded_picture_waits_for_the_memory_it_takes_to_measure() {
    let (app, _dir) = app().await;
    let is_measured = |kept: Value| assert_eq!((&kept["kind"], &kept["width"], &kept["height"]), (&json!("image"), &json!(64), &json!(64)), "{kept}");
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 64, image::Rgb([9, 90, 200])).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    is_measured(after_waiting("an upload", upload(app.clone(), jpeg.into_inner())).await);

    let png = base64::engine::general_purpose::STANDARD.decode(picture([9, 90, 200])).unwrap();
    let everything = heavy::share(u64::MAX).await;
    let kept = tokio::time::timeout(Duration::from_secs(10), tokio::spawn(upload(app, png))).await;
    drop(everything);
    is_measured(kept.expect("a PNG doesn't wait").unwrap());
}

/// A conversion waits as the others do. With no memory to be had for long, the
/// answer is what it is with every slot taken.
#[tokio::test]
async fn a_conversion_waits_for_the_memory_it_takes() {
    let (app, _dir) = app().await;
    let made = after_waiting("a conversion", convert(&app)).await;
    assert_eq!(made.status(), StatusCode::OK);
    let read = axum::body::to_bytes(made.into_body(), usize::MAX).await.unwrap();
    assert!(read.starts_with(b"#") || read.windows(3).any(|w| w == b"\nf "), "an OBJ");

    let everything = heavy::share(u64::MAX).await;
    tokio::time::pause();
    let refused = convert(&app).await;
    tokio::time::resume();
    drop(everything);
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()["retry-after"], "1");
    let body = harness::json_body(refused).await;
    assert_eq!(body["error"]["code"], "server_at_capacity", "{body}");
}

/// Somebody downloads a large converted file over a slow line. Everybody else
/// converts theirs meanwhile; only another large file finds no room on its way
/// out, until the first has been read.
#[tokio::test]
async fn a_slow_download_keeps_nobody_out_of_the_converter() {
    let (app, _dir) = app().await;
    // 13 MiB of texture, which a .gltf holds as text: over half of the 25 MiB
    // there are here for the converter's files on their way out.
    let mut scene = litegen::mesh::fixtures::textured();
    scene.images[0].data = [&b"\x89PNG\r\n\x1a\n"[..], &vec![7; 13 << 20]].concat();
    let glb = litegen::mesh::glb::write_scene(&scene).unwrap();
    let large = async || {
        let request = Request::post("/v1/utils/models3d/convert?from=glb&to=gltf").body(Body::from(glb.clone())).unwrap();
        app.clone().oneshot(request).await.unwrap()
    };
    let first = large().await;
    assert_eq!(first.status(), StatusCode::OK);
    assert!(first.headers()["content-length"].to_str().unwrap().parse::<usize>().unwrap() > 16 << 20);
    for _ in 0..10 {
        let made = convert(&app).await;
        assert_eq!(made.status(), StatusCode::OK, "nobody has read the first file yet");
    }
    let second = large().await;
    assert_eq!((second.status(), &second.headers()["retry-after"]), (StatusCode::SERVICE_UNAVAILABLE, &"1".parse().unwrap()));
    let read = axum::body::to_bytes(first.into_body(), usize::MAX).await.unwrap();
    assert!(read.len() > 16 << 20 && read.starts_with(b"{"));
    let made = async {
        loop {
            let again = large().await;
            if again.status() == StatusCode::OK {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), made).await.expect("there is room again");
}

/// The largest 3D file that is read is one that can be converted in the memory
/// there is: a client is told so beforehand, and one that sends more is refused
/// by its size.
#[tokio::test]
async fn the_largest_file_is_one_that_fits() {
    let (app, _dir) = app().await;
    let formats = app.clone().oneshot(Request::get("/v1/utils/models3d/formats").body(Body::empty()).unwrap()).await.unwrap();
    let most = harness::json_body(formats).await["max_input_bytes"].as_u64().unwrap();
    assert_eq!(most, 16 << 20, "the least it ever is");

    let larger = vec![0u8; most as usize + 1];
    let source = json!({ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(&larger), "format": "glb" });
    let (status, body) = post(app.clone(), "/v1/models3d/generations", json!({ "model": "mock/remesh-3d", "source_model": source })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("source_too_large")), "{body}");
    let refused = loop {
        let request = Request::post("/v1/utils/models3d/convert?from=glb&to=obj").body(Body::from(larger.clone())).unwrap();
        let answer = app.clone().oneshot(request).await.unwrap();
        // With other tests' conversions in every slot nobody looks at the file.
        if answer.status() != StatusCode::SERVICE_UNAVAILABLE {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body = harness::json_body(refused).await;
    assert_eq!(body["error"]["code"], "body_too_large", "{body}");
}

/// Where a client looks up what a model takes, it finds how large a source mesh
/// may be on this server. So does an agent.
#[tokio::test]
async fn a_models_schema_says_how_large_a_source_mesh_may_be_here() {
    let (app, _dir) = app().await;
    let model = app.oneshot(Request::get("/v1/models/mock/remesh-3d").body(Body::empty()).unwrap()).await.unwrap();
    let model = harness::json_body(model).await;
    assert_eq!(model["params"]["source_model"]["max_bytes"], 16 << 20, "{model}");
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let told = mcp_support::Mcp::new(&app, "/mcp").call("get_model", json!({ "id": "mock/remesh-3d" })).await;
    assert!(told.to_string().contains(&(16 << 20).to_string()), "{told}");
}

/// The one file under `dir` whose name ends in `suffix`.
fn only_file(dir: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let (mut found, mut dirs) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            if entry.path().is_dir() {
                dirs.push(entry.path())
            } else {
                found.push(entry.path())
            }
        }
    }
    found.retain(|path| path.to_string_lossy().ends_with(suffix));
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// What a vendor made has been paid for: litegen works on it however large it
/// is and however small the machine, where it refuses as much from a caller.
#[tokio::test]
async fn what_was_made_here_is_worked_on_however_large_it_is() {
    let (app, dir) = app().await;
    let (status, job) = post(app.clone(), "/v1/models3d/generations", json!({ "model": "mock/mesh-3d", "prompt": "a crate" })).await;
    assert_eq!(status, StatusCode::OK, "{job}");
    let id = job["id"].as_str().unwrap().to_string();
    assert_eq!(harness::poll_until_terminal(&app, &id).await["status"], "completed");
    // The mock's own are small. This one is over the 16 MiB a caller may send.
    let mut scene = litegen::mesh::fixtures::textured();
    scene.images[0].data = [&b"\x89PNG\r\n\x1a\n"[..], &vec![7; 17 << 20]].concat();
    let large = litegen::mesh::glb::write_scene(&scene).unwrap();
    std::fs::write(only_file(dir.path(), ".glb"), &large).unwrap();
    let remesh = |source: Value| post(app.clone(), "/v1/models3d/generations", json!({ "model": "mock/remesh-3d", "source_model": source }));
    let (status, body) = remesh(json!({ "type": "generation", "value": id })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = remesh(json!({ "type": "base64", "format": "glb", "value": base64::engine::general_purpose::STANDARD.encode(&large) })).await;
    assert_eq!(body["error"]["code"], "source_too_large", "{body}");
}

/// So with a picture. This one says that it is over the 20 megapixels a caller
/// may send here, and has none of them: it is looked at, not refused by its
/// size.
#[tokio::test]
async fn a_picture_made_here_is_edited_however_large_it_is() {
    let (app, dir) = app().await;
    let (status, made) = post(app.clone(), "/v1/images/generations", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" })).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let mut large = base64::engine::general_purpose::STANDARD.decode(picture([9, 90, 200])).unwrap();
    large.truncate(large.len() / 2);
    large[16..24].copy_from_slice(&[0, 0, 0x13, 0x88, 0, 0, 0x0f, 0xa1]); // 5000 x 4001
    std::fs::write(only_file(dir.path(), ".png"), &large).unwrap();
    let region = json!({ "x": 0, "y": 0, "w": 9, "h": 9 });
    let edit = |init: Value| {
        post(
            app.clone(),
            "/v1/images/generations",
            json!({ "model": "mock/inpainting-image", "prompt": "make it glow", "region": region, "reference_images": [init] }),
        )
    };
    let (status, body) = edit(json!({ "type": "generation", "value": made["id"], "role": "init" })).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::BAD_REQUEST, &json!("image_unreadable")), "{body}");
    let (status, body) = edit(json!({ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(&large), "role": "init" })).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::BAD_REQUEST, &json!("image_too_large")), "{body}");
}

/// The largest picture a caller may send is one that fits too: one that is
/// larger is refused by the size its header gives, and the answer says how large
/// one may be.
#[tokio::test]
async fn the_largest_picture_is_one_that_fits() {
    let (app, _dir) = app().await;
    let sized = |width: u16, height: u16| {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::GrayImage::new(16, 16).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let mut jpeg = jpeg.into_inner();
        // The frame's header: its marker, its length, the bits of a sample, then the size.
        let at = jpeg.windows(2).position(|marker| marker == [0xff, 0xc0]).expect("a frame") + 5;
        jpeg[at..at + 2].copy_from_slice(&height.to_be_bytes());
        jpeg[at + 2..at + 4].copy_from_slice(&width.to_be_bytes());
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    };
    let refs = json!([{ "type": "base64", "value": sized(5000, 4001), "role": "init" }, { "type": "base64", "value": picture([255; 3]), "role": "mask" }]);
    let (status, body) =
        post(app.clone(), "/v1/images/generations", json!({ "model": "mock/inpainting-image", "prompt": "make it glow", "reference_images": refs })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("image_too_large")), "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("over 20 megapixels"), "{body}");
    let cut = json!({ "model": "mock/segment-image", "image": sized(5000, 4001), "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 9, "h": 9 }] });
    let (status, body) = post(app, "/v1/images/segmentations", cut).await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("image_unreadable")), "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("over 20 megapixels"), "{body}");
}

/// However many come at once, all are served, one after another.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn everybody_has_a_turn() {
    let (app, _dir) = app().await;
    let mesh = base64::engine::general_purpose::STANDARD.encode(litegen::providers::model3d::glb::generate_cube_glb("a cube"));
    let work = (0..12).map(|n| {
        let app = app.clone();
        let remesh = json!({ "model": "mock/remesh-3d", "source_model": { "type": "base64", "value": mesh, "format": "glb" } });
        tokio::spawn(async move {
            if n % 2 == 0 {
                post(app, "/v1/images/generations", edit()).await
            } else {
                post(app, "/v1/models3d/generations", remesh).await
            }
        })
    });
    for one in work.collect::<Vec<_>>() {
        let (status, body) = tokio::time::timeout(Duration::from_secs(60), one).await.expect("a turn").unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}
