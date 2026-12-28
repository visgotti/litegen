//! What requests may hold in memory together (`backpressure.memory_mb`), and
//! that it is another thing than how many run at once
//! (`backpressure.max_in_flight`): on a small machine many requests wait for
//! their vendors, and few large bodies are read.

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use futures::StreamExt as _;
use litegen::config::AppConfig;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::{harness, mcp_support};

const MIB: usize = 1024 * 1024;

/// The least there can be: one whole body in each pool, 25 MiB of the API's
/// and 16 of MCP's. As many requests may run as ever.
fn least(config: &mut AppConfig) {
    config.backpressure.memory_mb = Some(1);
}

/// Send `mib` MiB of a body to `path`, and nothing more until the client hangs
/// up, when what this returns is dropped. Returns once the server has taken in
/// all of it.
async fn holding(app: &Router, path: &str, mib: usize) -> tokio::sync::oneshot::Sender<()> {
    use futures::StreamExt;
    let (taken_in, is_taken_in) = tokio::sync::oneshot::channel::<()>();
    let (client, hangs_up) = tokio::sync::oneshot::channel::<()>();
    let chunks = futures::stream::iter((0..mib).map(|_| Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![b' '; MIB]))));
    let rest = futures::stream::once(async move {
        let _ = taken_in.send(());
        let _ = hangs_up.await;
        Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset))
    });
    let request =
        Request::post(path).header("host", "localhost").header("content-type", "application/json").body(Body::from_stream(chunks.chain(rest))).unwrap();
    tokio::spawn(app.clone().oneshot(request));
    tokio::time::timeout(Duration::from_secs(30), is_taken_in).await.expect("the body is read").expect("all of it");
    client
}

async fn post(app: &Router, path: &str, body: &Value) -> (StatusCode, Value) {
    let request = Request::post(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let answer = app.clone().oneshot(request).await.unwrap();
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// An image request with `mib` MiB of nothing in it.
fn padded(mib: usize) -> Value {
    json!({ "model": "mock/image-gen", "prompt": "a fox", "strict": false, "pad": "x".repeat(mib * MIB) })
}

/// The bodies of the API's requests share what there is for them.
#[tokio::test]
async fn bodies_past_the_memory_for_requests_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), least).await;
    let held = holding(&app, "/v1/images/generations", 24).await;
    let (status, body) = post(&app, "/v1/images/generations", &padded(2)).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("server_at_capacity")), "{body}");
    let (status, body) = post(&app, "/v1/images/generations", &json!({ "model": "mock/image-gen", "prompt": "a fox" })).await;
    assert_eq!(status, StatusCode::OK, "a prompt fits into what is left: {body}");
    drop(held);
    let deadline = Instant::now() + Duration::from_secs(10);
    while post(&app, "/v1/images/generations", &padded(2)).await.0 != StatusCode::OK {
        assert!(Instant::now() < deadline, "what was held is given back");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// So do the bodies of the routes that take a little JSON, which may be of 2
/// MiB each where an operator sends a document.
#[tokio::test]
async fn the_bodies_of_every_route_share_the_memory_for_requests() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), least).await;
    let mut held = Vec::new();
    for _ in 0..12 {
        held.push(holding(&app, "/v1/admin/models", 2).await);
    }
    let (status, body) = post(&app, "/v1/admin/models", &json!({ "id": "x".repeat(3 * MIB / 2) })).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("server_at_capacity")), "{body}");
    let (status, body) = post(&app, "/v1/keys", &json!({ "name": "ci", "nmae": 1 })).await;
    assert_eq!((status, &body["error"]["code"]), (StatusCode::BAD_REQUEST, &json!("unknown_field")), "a small one is read: {body}");
    drop(held);
    for (path, limit) in [("/v1/keys", "131072"), ("/v1/admin/models", "2097152")] {
        let (status, body) = post(&app, path, &json!({ "name": "x".repeat(2 * MIB) })).await;
        assert_eq!((status, &body["error"]["code"]), (StatusCode::PAYLOAD_TOO_LARGE, &json!("body_too_large")), "{path}: {body}");
        assert!(body["error"]["message"].as_str().unwrap().contains(&format!("{limit}-byte limit")), "{path}: {body}");
    }
}

/// Whichever route it is for, a body has so long to arrive. Nobody holds what
/// is there for others by sending one that never ends.
#[tokio::test]
async fn the_bodies_of_every_route_have_to_arrive_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |config| config.server.request_body_timeout_secs = Some(1)).await;
    for path in ["/v1/keys", "/v1/orgs", "/v1/auth/login", "/v1/images/generations"] {
        let begins = futures::stream::iter([Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{"))]);
        let request = Request::post(path).header("content-type", "application/json").body(Body::from_stream(begins.chain(futures::stream::pending()))).unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(5), app.clone().oneshot(request)).await.unwrap_or_else(|_| panic!("{path} still waits")).unwrap();
        assert_eq!(answer.status(), StatusCode::REQUEST_TIMEOUT, "{path}");
        assert_eq!(harness::json_body(answer).await["error"]["code"], "body_timeout", "{path}");
    }
}

/// What a request's JSON is parsed into takes far more memory than its text,
/// and shares it with the bodies, on every route that reads one: 20,000 values
/// are 40 KB, and 12.5 MiB.
#[tokio::test]
async fn what_json_is_parsed_into_shares_the_memory_for_requests_on_every_route() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), least).await;
    let held = holding(&app, "/v1/images/generations", 20).await;
    let many = json!({ "model": "mock/image-gen", "prompt": "a fox", "strict": false, "pad": vec![0; 20_000] });
    for path in ["images/generations", "images/cost", "images/segmentations", "videos/generations", "videos/cost", "models3d/generations", "models3d/cost"] {
        let (status, body) = post(&app, &format!("/v1/{path}"), &many).await;
        assert_eq!((status, &body["error"]["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("server_at_capacity")), "{path}: {body}");
    }
    drop(held);
}

/// A picture to segment and a mesh to work on go to their vendors as text
/// inside a JSON, which holds each of them twice more. With no room for that
/// the request is told so, before anything is paid for.
#[tokio::test]
async fn what_a_vendor_is_sent_of_a_file_shares_the_memory_for_requests() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(least).await;
    let encode = |file: &[u8]| base64::engine::general_purpose::STANDARD.encode(file);
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255])).write_to(&mut picture, image::ImageFormat::Png).unwrap();
    let mut picture = picture.into_inner();
    picture.resize(3 * MIB, 0);
    let segment = json!({ "model": "mock/segment-image", "image": encode(&picture), "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 4, "h": 4 }] });
    let remesh =
        json!({ "model": "mock/remesh-3d", "target_polycount": 100, "source_model": { "type": "base64", "format": "glb", "value": encode(&a_large_mesh()) } });
    for (path, request) in [("/v1/images/segmentations", segment), ("/v1/models3d/generations", remesh)] {
        let text = request.to_string().len();
        assert!((3 * MIB..5 * MIB).contains(&text), "{path}: {text} bytes");
        // Room for the body, and for no copy of the file.
        let others = holding(&app, "/v1/images/generations", 17).await;
        let (status, body) = post(&app, path, &request).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("server_at_capacity")), "{path}: {body}");
        drop(others);
        let patience = Instant::now() + Duration::from_secs(20);
        loop {
            let (status, body) = post(&app, path, &request).await;
            if status.is_success() {
                break;
            }
            assert!(status == StatusCode::SERVICE_UNAVAILABLE && Instant::now() < patience, "{path}: {body}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// A grid of 135,200 triangles, as a glb of some 3 MB.
fn a_large_mesh() -> Vec<u8> {
    use litegen::mesh;
    const SIDE: usize = 260;
    let mut obj = String::new();
    for i in 0..=SIDE {
        for j in 0..=SIDE {
            obj.push_str(&format!("v {} {} {}\n", i as f32 / 7.0, j as f32 / 7.0, ((i * j) % 13) as f32 / 9.0));
        }
    }
    let at = |i: usize, j: usize| i * (SIDE + 1) + j + 1;
    for i in 0..SIDE {
        for j in 0..SIDE {
            obj.push_str(&format!("f {0} {1} {2}\nf {0} {2} {3}\n", at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)));
        }
    }
    mesh::convert(obj.as_bytes(), mesh::MeshFormat::Obj, mesh::MeshFormat::Glb).unwrap()
}

/// So do MCP's messages, in a pool of their own.
#[tokio::test]
async fn messages_past_mcps_share_of_the_memory_are_refused() {
    let (app, _db, _dir) = mcp_support::app(least).await;
    let mcp = mcp_support::Mcp::new(&app, "/mcp");
    let held = holding(&app, "/mcp", 15).await;
    let refused = mcp.rpc("tools/list", json!({ "pad": "x".repeat(2 * MIB) })).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE, "{}", refused.body);
    assert!(refused.body.contains("server_at_capacity"), "{}", refused.body);
    assert_eq!(mcp.rpc("tools/list", json!({})).await.status, StatusCode::OK, "a small one fits");
    let (status, body) = post(&app, "/v1/images/generations", &padded(20)).await;
    assert_eq!(status, StatusCode::OK, "the API's bodies have theirs: {body}");
    drop(held);
}

/// So do the bodies hooks are shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bodies_past_the_hooks_share_of_the_memory_are_refused() {
    if !std::process::Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("SKIPPED: python3 not installed");
        return;
    }
    const KEY: &str = "test-master";
    let hook = json!({ "path": "pre_only.py", "env": { "HOOK_LABEL": "python", "TEST_LITEGEN_KEY": KEY } });
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with_hooks_tweaked(dir.path(), Some(KEY), vec![serde_json::from_value(hook).unwrap()], least).await;
    let ask = |body: Value| {
        let request = Request::post("/v1/images/generations").header("content-type", "application/json").header("authorization", format!("Bearer {KEY}"));
        app.clone().oneshot(request.body(Body::from(body.to_string())).unwrap())
    };
    let held = holding(&app, "/v1/images/generations", 24).await;
    let refused = ask(padded(2)).await.unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    let small = ask(json!({ "model": "mock/image-gen", "prompt": "a fox" })).await.unwrap();
    assert_eq!(small.status(), StatusCode::OK);
    drop(held);
}

/// An answer that is made whole in memory lies there until its caller has read
/// it, and its request is over by then. All of them have so much room, 25 MiB
/// at the least. Whoever asks for many keeps those they have, and is told to ask
/// for the next one later.
#[tokio::test]
async fn answers_nobody_has_read_yet_have_so_much_room() {
    const LARGE: usize = 6 * MIB;
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.unwrap());
    let app = harness::app_over(db, dir.path(), least).await;
    // An answer sent again: any size there may be, for nothing. Of one that keeps nothing its key's record is the answer itself.
    let ask = || {
        let request = Request::post("/v1/images/generations")
            .header("content-type", "application/json")
            .header("idempotency-key", "a-hill")
            .header("x-litegen-keep-outputs", "false");
        app.clone().oneshot(request.body(Body::from(json!({ "model": "mock/image-gen", "prompt": "a hill" }).to_string())).unwrap())
    };
    assert_eq!(ask().await.unwrap().status(), StatusCode::OK);
    let raw = sqlx::SqlitePool::connect(&url).await.unwrap();
    let grown = sqlx::query("UPDATE idempotency_keys SET response_body = zeroblob(?)").bind(LARGE as i64).execute(&raw).await.unwrap();
    assert_eq!(grown.rows_affected(), 1);

    // Room for four.
    let mut unread = Vec::new();
    for _ in 0..4 {
        let answer = ask().await.unwrap();
        assert_eq!((answer.status(), answer.headers()["content-length"].to_str().unwrap()), (StatusCode::OK, LARGE.to_string().as_str()));
        unread.push(answer.into_body());
    }
    let one_more = ask().await.unwrap();
    assert_eq!((one_more.status(), one_more.headers()["retry-after"].to_str().unwrap()), (StatusCode::SERVICE_UNAVAILABLE, "1"));
    for answer in unread {
        assert_eq!(axum::body::to_bytes(answer, usize::MAX).await.unwrap().len(), LARGE);
    }
    assert_eq!(ask().await.unwrap().status(), StatusCode::OK, "once they are read");
}

/// Whoever asks again and again, and reads nothing, is told to wait once there
/// is no more room. Somebody else comes in all the same, and keeps what they had,
/// though they have read nothing of it either.
#[tokio::test]
async fn a_flood_of_answers_keeps_out_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let app = harness::app_over_with(db, dir.path(), least, Some("test-master"), litegen::config::Mode::Hosted).await;
    let sign_up = async |name: &str| {
        let account = json!({ "email": format!("{name}@example.com"), "password": "a-long-password-1", "org_name": name });
        let request = Request::post("/v1/auth/signup").header("content-type", "application/json").body(Body::from(account.to_string())).unwrap();
        let signed_up = app.clone().oneshot(request).await.unwrap();
        assert_eq!(signed_up.status(), StatusCode::OK);
        let mut cookies = signed_up.headers().get_all("set-cookie").iter().filter_map(|c| c.to_str().ok()?.split(';').next());
        cookies.find(|c| c.starts_with("litegen_session=")).expect("they are signed in").to_string()
    };
    let list =
        async |session: &str| app.clone().oneshot(Request::get("/v1/models?all=true").header("cookie", session).body(Body::empty()).unwrap()).await.unwrap();
    let whole = async |answer: axum::response::Response| axum::body::to_bytes(answer.into_body(), usize::MAX).await.is_ok_and(|all| all.len() > MIB);
    let (one, another) = (sign_up("one").await, sign_up("another").await);
    let theirs = list(&one).await;
    let mut flood = Vec::new();
    let refused = loop {
        let answer = list(&another).await;
        if answer.status() != StatusCode::OK {
            break answer;
        }
        flood.push(answer);
        assert!(flood.len() < 25, "25 MiB are all there is");
    };
    assert_eq!((refused.status(), refused.headers()["retry-after"].to_str().unwrap()), (StatusCode::SERVICE_UNAVAILABLE, "1"));
    let next = list(&one).await;
    assert_eq!(next.status(), StatusCode::OK, "whoever has less comes in");
    assert!(whole(theirs).await && whole(next).await);
    let mut cut_off = 0;
    for answer in flood {
        cut_off += usize::from(!whole(answer).await);
    }
    assert_eq!(cut_off, 1, "for the one that came in");
}

/// Nobody asked for more, and still it doesn't lie there for good.
#[tokio::test]
async fn an_answer_nobody_reads_is_let_go_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |_| {}).await;
    let all = async || app.clone().oneshot(Request::get("/v1/models?all=true").body(Body::empty()).unwrap()).await.unwrap();
    let len = axum::body::to_bytes(all().await.into_body(), usize::MAX).await.unwrap().len();
    assert!(len > MIB, "{len}");
    let (unread, read) = (all().await, all().await);
    tokio::time::pause();
    let mut read = read.into_body().into_data_stream();
    let mut in_all = 0;
    while let Some(piece) = read.next().await {
        in_all += piece.unwrap().len();
        tokio::time::advance(Duration::from_secs(20)).await;
    }
    assert_eq!(in_all, len, "a slow reader has all of it, after more than five minutes");
    assert!(axum::body::to_bytes(unread.into_body(), usize::MAX).await.is_err(), "nobody read this one");
}

/// Where there is memory to spare, as many requests run at once as may, though
/// each has a picture in it. One takes its body's room four times over while its
/// vendor works: its text is copied, and twice more for what the vendor is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn as_many_requests_run_at_once_as_may_with_pictures_in_them() {
    const AT_ONCE: usize = 2;
    let small = {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(4, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png.into_inner())
    };
    // A vendor that answers nobody before all are with it, or half a minute later.
    let all = std::sync::Arc::new(tokio::sync::Barrier::new(AT_ONCE));
    let answer = json!({ "candidates": [{ "content": { "parts": [{ "inlineData": { "mimeType": "image/png", "data": small } }] }, "finishReason": "STOP" }] });
    let works = move |_all_of_it: axum::body::Bytes| {
        let (all, answer) = (all.clone(), answer.clone());
        async move {
            let _ = tokio::time::timeout(Duration::from_secs(30), all.wait()).await;
            axum::Json(answer)
        }
    };
    let vendor = Router::new().fallback(works).layer(axum::extract::DefaultBodyLimit::disable());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let google = json!({ "enabled": true, "api_key": "k", "api_base": format!("http://{}/v1beta", listener.local_addr().unwrap()) });
    tokio::spawn(async move { axum::serve(listener, vendor).await });

    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |c| {
        c.backpressure.max_in_flight = AT_ONCE;
        c.providers.insert("google".into(), serde_json::from_value(google).unwrap());
    })
    .await;
    // The bytes of a PNG's start, then of nothing: no one here decodes it.
    let picture = format!("iVBORw0KGgoAAAAN{}", "A".repeat(8 * MIB - 16));
    let body =
        json!({ "model": "google/gemini-2.5-flash-image", "prompt": "a fox", "reference_images": [{ "type": "base64", "value": picture, "role": "init" }] });
    let body = std::sync::Arc::new(body);
    let asked: Vec<_> = (0..AT_ONCE)
        .map(|_| {
            let (app, body) = (app.clone(), body.clone());
            tokio::spawn(async move { post(&app, "/v1/images/generations", &body).await })
        })
        .collect();
    for one in asked {
        let (status, answer) = one.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{}", answer["error"]);
    }
}

/// How little memory there is says nothing of how many requests run: one that
/// waits for its vendor holds a prompt.
#[tokio::test]
async fn many_requests_wait_for_their_vendors_on_a_small_machine() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), least).await;
    let prompt = format!("a slow fox {}", uuid::Uuid::new_v4().simple());
    let waiting: Vec<_> = (0..40)
        .map(|_| {
            let (app, body) = (app.clone(), json!({ "model": "mock/slow-image", "prompt": prompt }));
            tokio::spawn(async move { post(&app, "/v1/images/generations", &body).await })
        })
        .collect();
    let deadline = Instant::now() + Duration::from_secs(30);
    while litegen::providers::image::mock::slow_image_calls(&prompt) < 40 {
        assert!(Instant::now() < deadline, "{} of 40 are with their vendor", litegen::providers::image::mock::slow_image_calls(&prompt));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (status, body) = post(&app, "/v1/images/generations", &json!({ "model": "mock/image-gen", "prompt": "a fox" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for one in waiting {
        one.abort();
    }
}
