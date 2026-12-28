//! How much memory serving and keeping large files takes (review 2026-11-11,
//! P6 and P4). A file litegen serves or keeps is streamed through a small
//! buffer, never held whole, so the heap a transfer raises stays far below
//! the file's size. And how much work on pictures takes, which on a small
//! machine is what they wait for.
//!
//! Its own test binary, because it counts every allocation of the process
//! (a `#[global_allocator]`): the tests take `ONE_AT_A_TIME` first so no two
//! measure at once, allocate their inputs before the window opens, and read
//! bodies chunk by chunk, never whole.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures::StreamExt;
use litegen::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
use litegen::db::prelude::*;
use litegen::mesh::{self, MeshError, MeshFormat, WriteOptions};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use tower::ServiceExt;

mod harness; // see harness/mod.rs — real create_router + in-memory sqlite

/// The system allocator, counting the bytes it has handed out (as
/// `examples/mesh_peak.rs` does).
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    let now = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(now, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, new_size) };
        if !q.is_null() {
            if new_size >= layout.size() {
                grew(new_size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Opens a measurement window: the peak becomes what is alive now.
fn reset_peak() -> usize {
    let now = LIVE.load(Relaxed);
    PEAK.store(now, Relaxed);
    now
}

/// How far the heap rose above `base` since [`reset_peak`].
fn grew_since(base: usize) -> usize {
    PEAK.load(Relaxed).saturating_sub(base)
}

/// The allocator counts every thread, so the tests measure one at a time.
/// A tokio lock: the guard is held across awaits.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The ways a container is written that differ in what they take.
fn ways(to: MeshFormat) -> Vec<(&'static str, WriteOptions)> {
    let file = WriteOptions::default();
    let every_clip = WriteOptions { usd_clips: Some(mesh::UsdClips::All), ..file };
    let mut ways = vec![("", file)];
    if to.writes_sidecars() {
        ways.push((" with its sidecars", WriteOptions { self_contained: false, ..file }));
    }
    match to {
        MeshFormat::Fbx => ways.push((" as text", WriteOptions { fbx_encoding: mesh::FbxEncoding::Ascii, ..file })),
        MeshFormat::Dae => ways.push((" with its morph targets", WriteOptions { dae_morphs: mesh::DaeMorphs::Keep, ..file })),
        MeshFormat::Usdz => ways.extend([(" with every clip", every_clip), (" as a crate", WriteOptions { usdz_root: mesh::UsdzRoot::Usdc, ..every_clip })]),
        _ => {}
    }
    ways
}

/// What a generation's files are called in the store.
fn names_under(medium: &str) -> litegen::store::FileNames {
    litegen::store::FileNames::of("g", medium, None, &litegen::access::signing::LinkSigner::from_secrets_key(None))
}

/// Reading a 3D file and writing one take no more memory than the library
/// counts for them, whatever there is much of in it. Whoever calls it shares
/// the machine's memory out by that ([`mesh::ReadOptions::memory`],
/// [`mesh::WriteOptions::memory`]): a file that took more than its share would
/// take it from everybody.
#[tokio::test]
async fn a_mesh_takes_no_more_memory_than_is_counted_for_it() {
    let _one = ONE_AT_A_TIME.lock().await;
    for (name, scene) in mesh::fixtures::all().into_iter().chain(mesh::fixtures::crowds(300)) {
        let base = reset_peak();
        let copy = scene.clone();
        let held = grew_since(base);
        drop(copy);
        for (to, (way, opts)) in MeshFormat::ALL.into_iter().flat_map(|to| ways(to).into_iter().map(move |way| (to, way))) {
            let what = format!("{name} as {to}{way}");
            let write = |memory: usize| mesh::write_scene(&scene, to, WriteOptions { memory: Some(memory), ..opts });
            let needs = match write(0) {
                Err(MeshError::Memory { needs, .. }) => needs,
                other => panic!("{what}, in no memory at all: {:?}", other.map(|_| "it was written")),
            };
            let base = reset_peak();
            let written = write(needs);
            let took = held + grew_since(base);
            assert!(took <= needs, "writing {what} took {took} bytes, and {needs} were counted");
            let bytes = written.unwrap_or_else(|e| panic!("{what}: {e}")).package.files.remove(0).bytes;
            if !opts.self_contained {
                continue;
            }

            // The least memory it is read in, to a quarter.
            let mut memory = bytes.len();
            loop {
                let base = reset_peak();
                let read = mesh::read_scene_with(&bytes, to, &mesh::NoSidecars, mesh::ReadOptions { memory: Some(memory), ..Default::default() });
                let took = grew_since(base);
                // Of a small file nobody counts every buffer.
                assert!(took <= memory + MIB / 2, "reading {what} in {memory} bytes took {took}");
                match read {
                    Ok(_) => break,
                    Err(MeshError::Memory { needs, .. }) => memory = needs.max(memory / 4 * 5),
                    Err(e) => panic!("{what}: {e}"),
                }
            }
        }
    }
}

/// A part turned by its angles, or about a pivot, is keyed anew as it is read,
/// tens of times a second, and a channel is made of the times for each way it
/// moves. That is most of what such a file takes, and it was counted at a seventh
/// of it: an FBX of a MB took 1.5 GB in a share of 0.3.
#[tokio::test]
async fn a_clip_that_is_keyed_as_it_is_read_takes_no_more_memory_than_is_counted() {
    let _one = ONE_AT_A_TIME.lock().await;
    for (what, from, file) in
        [("an FBX", MeshFormat::Fbx, turning_fbx(500)), ("a USDA", MeshFormat::Usda, turning_usda(40, 300)), ("a DAE", MeshFormat::Dae, moving_dae(10, 600))]
    {
        let mut memory = MIB;
        loop {
            let base = reset_peak();
            let read = mesh::read_scene_with(file.as_bytes(), from, &mesh::NoSidecars, mesh::ReadOptions { memory: Some(memory), ..Default::default() });
            let took = grew_since(base);
            assert!(took <= memory + MIB / 2, "reading {what} of {} KB in {memory} bytes took {took}", file.len() / 1000);
            match read {
                Ok(read) => {
                    let keys: usize = read.scene.animations.iter().flat_map(|a| &a.channels).map(|c| c.times.len()).sum();
                    assert!(keys > 50_000, "{what} has {keys} keys");
                    break;
                }
                Err(MeshError::Memory { needs, .. }) => memory = needs.max(memory / 20 * 21),
                Err(e) => panic!("{what}: {e}"),
            }
        }
    }
}

/// An FBX in text: a part about a pivot, whose X angle goes to 5,000 degrees and
/// back with every two of its `keys`, a second apart.
fn turning_fbx(keys: usize) -> String {
    let list = |of: &dyn Fn(usize) -> String| (0..keys).map(of).collect::<Vec<_>>().join(",");
    let times = list(&|k| (k as i64 * 46_186_158_000).to_string());
    let curve = |id: usize, most: &str| {
        let values = list(&|k| if k % 2 == 0 { "0".into() } else { most.into() });
        format!("AnimationCurve: {id}, \"AnimCurve::\", \"\" {{\nKeyTime: *{keys} {{\na: {times}\n}}\nKeyValueFloat: *{keys} {{\na: {values}\n}}\nKeyAttrFlags: *1 {{\na: 4\n}}\nKeyAttrDataFloat: *4 {{\na: 0,0,0,0\n}}\nKeyAttrRefCount: *1 {{\na: {keys}\n}}\n}}\n")
    };
    let curves = [curve(12, "5000"), curve(13, "0"), curve(14, "0")].concat();
    format!(
        r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {{
FBXVersion: 7400
}}
GlobalSettings:  {{
Properties70:  {{
P: "UnitScaleFactor", "double", "Number", "",100
}}
}}
Objects:  {{
Geometry: 1, "Geometry::tri", "Mesh" {{
Vertices: *9 {{
a: 0,0,0,1,0,0,0,1,0
}}
PolygonVertexIndex: *3 {{
a: 0,1,-3
}}
}}
Model: 2, "Model::m", "Mesh" {{
}}
AnimationStack: 3, "AnimStack::take", "" {{
}}
AnimationLayer: 4, "AnimLayer::base", "" {{
}}
Model: 10, "Model::p", "Null" {{
Properties70:  {{
P: "RotationActive", "bool", "", "",1
P: "RotationPivot", "Vector3D", "Vector", "",100,20,3
}}
}}
AnimationCurveNode: 11, "AnimCurveNode::R", "" {{
}}
{curves}}}
Connections:  {{
C: "OO",2,0
C: "OO",1,2
C: "OO",4,3
C: "OO",10,0
C: "OO",11,4
C: "OP",11,10,"Lcl Rotation"
C: "OP",12,11,"d|X"
C: "OP",13,11,"d|Y"
C: "OP",14,11,"d|Z"
}}
"#
    )
}

/// A USD layer of `parts` parts that each turn once by their angles, in so many
/// `seconds`.
fn turning_usda(parts: usize, seconds: usize) -> String {
    let part = |n: usize| {
        format!("def Xform \"N{n}\" {{\nfloat3 xformOp:rotateXYZ.timeSamples = {{ 0: (0, 0, 0), {}: (0, 90, {n}) }}\nuniform token[] xformOpOrder = [\"xformOp:rotateXYZ\"]\n}}\n", seconds * 24)
    };
    let mesh = "def Mesh \"M\" {\nint[] faceVertexCounts = [3]\nint[] faceVertexIndices = [0, 1, 2]\npoint3f[] points = [(1, 0, 0), (2, 0, 0), (1, 1, 0)]\n}\n";
    format!("#usda 1.0\n(\ndefaultPrim = \"R\"\ntimeCodesPerSecond = 24\n)\ndef Xform \"R\" {{\n{}{mesh}}}\n", (0..parts).map(part).collect::<String>())
}

/// A Collada file of `parts` parts that move, turn and grow, by two keys each,
/// so many `seconds` apart.
fn moving_dae(parts: usize, seconds: usize) -> String {
    let axes = |names: &str| names.split(',').map(|name| format!(r#"<param name="{name}" type="float"/>"#)).collect::<String>();
    let source = |id: &str, array: &str, count: usize, values: &str, stride: usize, params: &str| {
        format!(
            r##"<source id="{id}"><{array} id="{id}a" count="{count}">{values}</{array}><technique_common><accessor source="#{id}a" count="{}" stride="{stride}">{params}</accessor></technique_common></source>"##,
            count / stride
        )
    };
    let (mut nodes, mut moves) = (String::new(), String::new());
    for p in 0..parts {
        nodes += &format!(r#"<node id="n{p}"><translate sid="t">0 0 0</translate><rotate sid="r">0 1 0 0</rotate><scale sid="s">1 1 1</scale></node>"#);
        for (aim, params, values) in [("t", "X,Y,Z", "0 0 0 1 2 3"), ("r.ANGLE", "ANGLE", "0 170"), ("s", "X,Y,Z", "1 1 1 2 3 4")] {
            let (id, stride) = (format!("a{p}{}", &aim[..1]), params.split(',').count());
            let input = source(&format!("{id}i"), "float_array", 2, &format!("0 {seconds}"), 1, &axes("TIME"));
            let output = source(&format!("{id}o"), "float_array", 2 * stride, values, stride, &axes(params));
            let how = source(&format!("{id}p"), "Name_array", 2, "LINEAR LINEAR", 1, r#"<param name="INTERPOLATION" type="name"/>"#);
            moves += &format!(
                r##"<animation>{input}{output}{how}<sampler id="{id}s"><input semantic="INPUT" source="#{id}i"/><input semantic="OUTPUT" source="#{id}o"/><input semantic="INTERPOLATION" source="#{id}p"/></sampler><channel source="#{id}s" target="n{p}/{aim}"/></animation>"##
            );
        }
    }
    let points = source("gp", "float_array", 9, "0 0 0 1 0 0 0 1 0", 3, &axes("X,Y,Z"));
    format!(
        r##"<?xml version="1.0"?><COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1"><asset><up_axis>Y_UP</up_axis></asset><library_geometries><geometry id="g"><mesh>{points}<vertices id="gv"><input semantic="POSITION" source="#gp"/></vertices><triangles count="1"><input semantic="VERTEX" source="#gv" offset="0"/><p>0 1 2</p></triangles></mesh></geometry></library_geometries><library_animations>{moves}</library_animations><library_visual_scenes><visual_scene id="v"><node><instance_geometry url="#g"/></node>{nodes}</visual_scene></library_visual_scenes><scene><instance_visual_scene url="#v"/></scene></COLLADA>"##
    )
}

const MIB: usize = 1024 * 1024;
/// The file the tests move: far larger than any buffer a stream may hold.
const FILE: usize = 64 * MIB;
/// The most the heap may rise while a FILE-sized file moves through.
const BOUND: usize = 8 * MIB;

/// Write `len` bytes to `path` in 1 MiB writes from one buffer, so the test
/// never holds the file itself. The first four bytes are `glTF`.
fn write_big_file(path: &std::path::Path, len: usize) {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = std::fs::File::create(path).unwrap();
    let mut chunk = vec![7u8; MIB];
    chunk[..4].copy_from_slice(b"glTF");
    f.write_all(&chunk).unwrap();
    chunk[..4].copy_from_slice(&[7u8; 4]);
    for _ in 1..len / MIB {
        f.write_all(&chunk).unwrap();
    }
}

#[tokio::test]
async fn serving_a_stored_file_holds_only_a_slice_of_it_in_memory() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (app, db) = harness::app_with(dir.path(), |_| {}).await;
    let id = "litegen-3d-memcheck";
    let url = format!("http://127.0.0.1:4000/v1/models3d/assets/litegen/3d/{id}/model.glb");
    db.insert_generation(id, None, "mock/mesh-3d", "mock", "model3d", Some("j"), 0.0, Some(DEFAULT_ORG_ID), Some(DEFAULT_APP_ID)).await.unwrap();
    let metadata = serde_json::json!({ "assets": [{ "kind": "mesh", "format": "glb", "url": url }] });
    db.update_generation_if_active(id, "completed", 100, Some(&url), None, Some(chrono::Utc::now()), Some(&metadata)).await.unwrap();
    let kept = dir.path().join(format!("litegen/3d/{id}/model.glb"));
    write_big_file(&kept, FILE);
    // The same file as a reference published for a vendor, whose link anybody
    // who has it may open as often, and read as slowly, as they like.
    let token = format!("{}-{}.png", chrono::Utc::now().timestamp() + 600, "m".repeat(43));
    std::fs::create_dir_all(dir.path().join("litegen/refs")).unwrap();
    std::fs::hard_link(&kept, dir.path().join("litegen/refs").join(&token)).unwrap();

    for route in [format!("/v1/models3d/assets/litegen/3d/{id}/model.glb"), format!("/v1/generations/{id}/assets/0"), format!("/v1/refs/{token}")] {
        let base = reset_peak();
        let resp = app.clone().oneshot(Request::get(&route).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{route}");
        let mut body = resp.into_body().into_data_stream();
        let mut total = 0usize;
        while let Some(chunk) = body.next().await {
            total += chunk.unwrap().len();
        }
        let grew = grew_since(base);
        eprintln!("{route}: the heap rose {} KiB while 64 MiB went through", grew / 1024);
        assert_eq!(total, FILE, "{route} served the whole file");
        assert!(grew < BOUND, "serving a 64 MiB file through {route} raised the heap by {} MiB; it must stream", grew / MIB);
    }
}

/// What a host says of a file's length is only said. Whoever runs it could
/// otherwise have litegen set aside the most it takes, for each of many
/// requests, and send nothing.
#[tokio::test]
async fn a_length_that_is_only_said_sets_no_memory_aside() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _one = ONE_AT_A_TIME.lock().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/clip.mp4", listener.local_addr().unwrap());
    let host = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let _ = socket.read(&mut [0u8; 4096]).await;
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {FILE}\r\n\r\n");
        // Its beginning, and then it hangs up.
        socket.write_all(&[head.as_bytes(), b"glTF"].concat()).await.unwrap();
    });
    let client = reqwest::Client::new();
    let base = reset_peak();
    let read = litegen::util::ssrf::download_capped(&client, &url, FILE as u64).await;
    let grew = grew_since(base);
    assert!(read.is_err(), "it broke off");
    assert!(grew < BOUND, "four bytes of a file that says it is 64 MiB raised the heap by {} MiB", grew / MIB);
    host.await.unwrap();
}

#[tokio::test]
async fn keeping_a_video_handed_over_as_bytes_makes_no_copy_of_it() {
    use litegen::proxy::storage::{ImageStorage, LocalModel3dStorage};
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let store: std::sync::Arc<dyn ImageStorage> = std::sync::Arc::new(LocalModel3dStorage::new(dir.path(), "http://127.0.0.1:4000".into()));
    let data = vec![0u8; FILE];
    let base = reset_peak();
    let kept = litegen::proxy::router::rehost_video(
        &store,
        &names_under(litegen::store::VIDEO_PATH_PREFIX),
        Some(litegen::providers::VideoData::Bytes(data)),
        None,
        Some("video/mp4"),
        true,
        true,
    )
    .await;
    let grew = grew_since(base);
    eprintln!("keeping 64 MiB handed over as bytes: the heap rose {} KiB", grew / 1024);
    let kept = kept.unwrap_or_else(|e| panic!("the video was not kept: {e}"));
    assert_eq!(kept.asset.size_bytes, Some(FILE as u64));
    let file = harness::kept_file(dir.path(), "litegen/video", "g", "mp4").expect("on disk");
    assert_eq!(std::fs::metadata(file).unwrap().len(), FILE as u64);
    assert!(grew < BOUND, "keeping a 64 MiB video handed over as bytes raised the heap by {} MiB; it must not be copied", grew / MIB);
}

/// A vendor on 127.0.0.1 that answers any request with a `FILE`-byte video,
/// sent with its length from one buffer (`chunk`, repeated). Returns its link.
async fn video_host(chunk: Vec<u8>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let chunk = std::sync::Arc::new(chunk);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let chunk = chunk.clone();
            tokio::spawn(async move {
                let mut req = [0u8; 4096];
                let _ = sock.read(&mut req).await;
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {FILE}\r\n\r\n");
                if sock.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for _ in 0..FILE / chunk.len() {
                    if sock.write_all(&chunk).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    format!("http://{addr}/clip.mp4")
}

#[tokio::test]
async fn keeping_a_video_from_its_link_holds_only_a_slice_of_it_in_memory() {
    use litegen::proxy::storage::{ImageStorage, LocalModel3dStorage};
    use sha2::Digest;
    let _one = ONE_AT_A_TIME.lock().await;
    let chunk: Vec<u8> = (0..64 * 1024).map(|i| (i % 251) as u8).collect();
    let mut hasher = sha2::Sha256::new();
    for _ in 0..FILE / chunk.len() {
        hasher.update(&chunk);
    }
    let want = hex::encode(hasher.finalize());
    let url = video_host(chunk).await;
    let dir = tempfile::tempdir().unwrap();
    let store: std::sync::Arc<dyn ImageStorage> = std::sync::Arc::new(LocalModel3dStorage::new(dir.path(), "http://127.0.0.1:4000".into()));

    let base = reset_peak();
    let kept =
        litegen::proxy::router::rehost_video(&store, &names_under(litegen::store::VIDEO_PATH_PREFIX), None, Some(&url), Some("video/mp4"), true, false).await;
    let grew = grew_since(base);
    eprintln!("keeping 64 MiB from its link: the heap rose {} KiB", grew / 1024);
    let kept = kept.unwrap_or_else(|e| panic!("the video was not kept: {e}"));
    assert_eq!(kept.asset.size_bytes, Some(FILE as u64));
    assert_eq!(kept.asset.sha256.as_deref(), Some(want.as_str()), "the hash of what the vendor sent");
    let file = harness::kept_file(dir.path(), "litegen/video", "g", "mp4").expect("on disk");
    assert_eq!(std::fs::metadata(file).unwrap().len(), FILE as u64);
    assert!(grew < BOUND, "keeping a 64 MiB video from its link raised the heap by {} MiB; it must stream", grew / MIB);
}

/// Review 2026-11-11 P4, NEW 3: delivering a finished 3D job's files hands
/// their bytes to the store; it makes no copy of them.
#[tokio::test]
async fn keeping_3d_files_makes_no_copy_of_them() {
    use litegen::proxy::storage::{ImageStorage, LocalModel3dStorage};
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let store: std::sync::Arc<dyn ImageStorage> = std::sync::Arc::new(LocalModel3dStorage::new(dir.path(), "http://127.0.0.1:4000".into()));
    let mesh = litegen::providers::Model3dFile {
        kind: litegen::types::Model3dAssetKind::Mesh,
        format: "glb".into(),
        content_type: "model/gltf-binary".into(),
        bytes: vec![7u8; FILE],
        polycount: None,
        width: None,
        height: None,
        manifest: None,
        source_url: None,
        size_bytes: None,
    };
    let base = reset_peak();
    let kept = litegen::proxy::router::rehost_model3d_files(&store, &names_under(litegen::store::MODEL3D_PATH_PREFIX), vec![mesh]).await;
    let grew = grew_since(base);
    eprintln!("keeping a 64 MiB 3D file: the heap rose {} KiB", grew / 1024);
    let kept = kept.expect("kept");
    assert_eq!(kept[0].size_bytes, Some(FILE as u64));
    assert!(grew < BOUND, "keeping a 64 MiB 3D file raised the heap by {} MiB; it must not be copied", grew / MIB);
}

/// A Bedrock and its bucket on 127.0.0.1: it takes any job (`POST
/// /async-invoke`), reports it completed, and hands over a `FILE`-byte video
/// with its length, sent from one 64 KiB buffer (`GET …/output.mp4`). Returns
/// its base.
async fn bedrock_host() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let chunk = vec![7u8; 64 * 1024];
                let mut seen: Vec<u8> = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    // One request: its head, then its body by its length.
                    let end = loop {
                        if let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
                            break end;
                        }
                        let Ok(n) = sock.read(&mut buf).await else { return };
                        if n == 0 {
                            return;
                        }
                        seen.extend_from_slice(&buf[..n]);
                    };
                    let head = String::from_utf8_lossy(&seen[..end]).to_ascii_lowercase();
                    let body_len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                    seen.drain(..end + 4);
                    while seen.len() < body_len {
                        let Ok(n) = sock.read(&mut buf).await else { return };
                        if n == 0 {
                            return;
                        }
                        seen.extend_from_slice(&buf[..n]);
                    }
                    seen.drain(..body_len);
                    let line = head.lines().next().unwrap_or("").to_string();
                    if line.contains("/output.mp4") {
                        let start = format!("HTTP/1.1 200 OK\r\ncontent-type: video/mp4\r\ncontent-length: {FILE}\r\n\r\n");
                        if sock.write_all(start.as_bytes()).await.is_err() {
                            return;
                        }
                        for _ in 0..FILE / chunk.len() {
                            if sock.write_all(&chunk).await.is_err() {
                                return;
                            }
                        }
                        continue;
                    }
                    let json = if line.starts_with("post") {
                        r#"{"invocationArn":"arn:aws:bedrock:us-west-2:123456789012:async-invoke/mem"}"#
                    } else {
                        r#"{"status":"Completed","outputDataConfig":{"s3OutputDataConfig":{"s3Uri":"s3://clips/out/mem"}}}"#
                    };
                    let ok = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{json}", json.len());
                    if sock.write_all(ok.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    format!("http://{addr}")
}

/// A video its vendor hands only to the key goes to disk as it arrives, as one
/// behind a link does, on both paths that keep one: a client's poll (the
/// router) and the poller. It may be 1 GiB, and Bedrock's comes out of a bucket
/// whose owner can put anything there.
#[tokio::test]
async fn keeping_a_bedrock_video_on_either_path_holds_only_a_slice_of_it_in_memory() {
    use litegen::types::GenerationStatus;
    let _one = ONE_AT_A_TIME.lock().await;
    let base = bedrock_host().await;
    let dir = tempfile::tempdir().unwrap();
    let db = std::sync::Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over_with(db, dir.path(), |c| {
        let options = serde_json::json!({ "s3_api_base": base, "s3_output_uri": "s3://clips/out/" });
        let bedrock = serde_json::json!({ "enabled": true, "key_id": "AKIDEXAMPLE", "key_secret": "s", "api_base": base, "options": options });
        c.providers.insert("bedrock".to_string(), serde_json::from_value(bedrock).unwrap());
    })
    .await;
    let submit = || async {
        let body = serde_json::json!({ "model": "bedrock/luma.ray-v2:0", "prompt": "a wave" }).to_string();
        let req = Request::post("/v1/videos/generations").header("content-type", "application/json").body(Body::from(body)).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let body = harness::json_body(resp).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["id"].as_str().expect("an id").to_string()
    };
    let kept_len = |id: &str| Some(std::fs::metadata(harness::kept_file(dir.path(), "litegen/video", id, "mp4")?).unwrap().len());

    // A client's poll: the router keeps it.
    let id = submit().await;
    let start = reset_peak();
    let resp = app.clone().oneshot(Request::get(format!("/v1/videos/{id}")).body(Body::empty()).unwrap()).await.unwrap();
    let grew = grew_since(start);
    let polled = harness::json_body(resp).await;
    eprintln!("a client's poll kept a 64 MiB Bedrock video: the heap rose {} KiB", grew / 1024);
    assert_eq!(polled["status"], "completed", "{polled}");
    assert_eq!(kept_len(&id), Some(FILE as u64));
    assert!(grew < BOUND, "a client's poll kept a 64 MiB Bedrock video and raised the heap by {} MiB", grew / MIB);

    // The poller keeps it.
    let id = submit().await;
    let start = reset_peak();
    litegen::proxy::poller::poll_once_presenting(&state.db, &state.router.registry, state.secrets_key, state.mode, &state.router.model3d_store, None).await;
    let grew = grew_since(start);
    eprintln!("the poller kept a 64 MiB Bedrock video: the heap rose {} KiB", grew / 1024);
    let row = state.db.get_generation(&id).await.unwrap().expect("the row");
    assert_eq!(row.status, GenerationStatus::Completed, "{:?}", row.error_message);
    assert_eq!(kept_len(&id), Some(FILE as u64));
    assert!(grew < BOUND, "the poller kept a 64 MiB Bedrock video and raised the heap by {} MiB", grew / MIB);
}

/// A picture of `w` × `h` full of detail, which no codec makes much smaller,
/// and opaque.
fn scene(w: u32, h: u32) -> image::DynamicImage {
    let mut last = 0x2545_f491u32;
    let mut noise = || {
        last ^= last << 13;
        last ^= last >> 17;
        last ^= last << 5;
        last as u8
    };
    image::RgbaImage::from_fn(w, h, |_, _| image::Rgba([noise(), noise(), noise(), 255])).into()
}

fn png(picture: &image::DynamicImage) -> Vec<u8> {
    let mut file = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut file, image::ImageFormat::Png).unwrap();
    file.into_inner()
}

/// How many bytes `work` takes at its most for each of `pixels` pixels, beside
/// what it is handed.
fn bytes_a_pixel<T>(what: &'static str, pixels: u32, work: impl FnOnce() -> T) -> (&'static str, f64) {
    let base = reset_peak();
    let made = work();
    let took = grew_since(base) as f64 / f64::from(pixels);
    drop(made);
    eprintln!("{what}: {took:.1} bytes a pixel");
    (what, took)
}

/// Work on a picture takes no more memory than it waits for
/// (`util::content::BYTES_A_PIXEL`), whatever is done to it and whatever file
/// it comes in: 16 bits a channel, or a JPEG that comes in passes, whose
/// coefficients are all held until the last. It grows with the pixels, so a
/// small picture shows what the largest takes.
#[tokio::test]
async fn work_on_a_picture_takes_no_more_than_it_waits_for() {
    use base64::Engine;
    use litegen::capabilities::MaskConvention;
    use litegen::proxy::image_edit::{prepare, EditRequest, EditTarget};
    use litegen::proxy::preserve::{composite, Preserve};
    use litegen::proxy::segmentation::{masks, read_image};
    let _one = ONE_AT_A_TIME.lock().await;
    let (w, h) = (1024, 1024);
    let pixels = w * h;
    let (eight, sixteen) = (png(&scene(w, h)), png(&scene(w, h).to_rgba16().into()));
    let mask = png(&image::RgbaImage::from_fn(w, h, |x, _| if x > 200 { image::Rgba([255; 4]) } else { image::Rgba([0, 0, 0, 255]) }).into());
    let mask_16 = png(&image::load_from_memory(&mask).unwrap().to_rgba16().into());
    let nearly = png(&scene(w - 8, h - 8));
    let passes = include_str!("fixtures/progressive.jpg.b64").replace('\n', "");
    let passes = base64::engine::general_purpose::STANDARD.decode(passes).unwrap();

    let target = EditTarget { convention: MaskConvention::TransparentEdits, native_grow: false, region: None };
    let edit = |init: &[u8], mask: &[u8]| {
        prepare(&EditRequest { init, mask: Some(mask), region: None, grow_px: 100, marks: MaskConvention::WhiteEdits }, &target).unwrap()
    };
    let area: Vec<bool> = (0..pixels).map(|at| at % w > 900 && at / w > 900).collect();
    let keep = |init: &[u8], feather_px| Preserve { init: init.to_vec().into(), width: w, height: h, area: area.clone(), feather_px, webp: false };
    let (plain, feathered, deep) = (keep(&eight, 0), keep(&eight, 256), keep(&sixteen, 256));
    let vendors = |bytes: &[u8]| vec![litegen::providers::VendorMask { bytes: bytes.to_vec(), score: None }];
    let (same, scaled) = (vendors(&mask), vendors(&nearly));

    let took = [
        bytes_a_pixel("reading a PNG", pixels, || read_image(&eight).unwrap()),
        bytes_a_pixel("reading one of 16 bits", pixels, || read_image(&sixteen).unwrap()),
        bytes_a_pixel("reading a JPEG that comes in passes", 512 * 512, || read_image(&passes).unwrap()),
        bytes_a_pixel("an edit", pixels, || edit(&eight, &mask)),
        bytes_a_pixel("an edit of 16 bits", pixels, || edit(&sixteen, &mask_16)),
        bytes_a_pixel("a preserved edit", pixels, || composite(&eight, &plain).unwrap()),
        bytes_a_pixel("one of 16 bits", pixels, || composite(&eight, &deep).unwrap()),
        bytes_a_pixel("one whose picture is scaled", pixels, || composite(&nearly, &feathered).unwrap()),
        bytes_a_pixel("a mask", pixels, || masks(same, w, h, 1).unwrap()),
        bytes_a_pixel("a scaled mask", pixels, || masks(scaled, w, h, 1).unwrap()),
    ];
    // A buffer or two of the codecs' own is no matter of the picture's size.
    let most = litegen::util::content::BYTES_A_PIXEL as f64 + 0.3;
    for (what, took) in took {
        assert!(took <= most, "{what} takes {took:.1} bytes a pixel, and is counted for {most}");
    }
    let (_, took) = bytes_a_pixel("a feathered edit", pixels, || composite(&eight, &feathered).unwrap());
    assert!(took <= 16.5, "blending the edge of an edit takes {took:.1} bytes a pixel: more than encoding the result does");
}

/// A Gemini on 127.0.0.1 that takes in any request, holding none of it, and
/// answers with a small image once `after` has passed. Returns its API base.
async fn slow_gemini(after: std::time::Duration) -> String {
    use base64::Engine;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(4, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let json = serde_json::json!({ "candidates": [{ "content": { "parts": [{ "inlineData": { "mimeType": "image/png", "data": data } }] }, "finishReason": "STOP" }] }).to_string();
    let answer =
        std::sync::Arc::new(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{json}", json.len()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let answer = answer.clone();
            tokio::spawn(async move {
                let (mut head, mut buf) = (Vec::new(), vec![0u8; 64 * 1024]);
                let mut left = loop {
                    let Ok(n @ 1..) = sock.read(&mut buf).await else { return };
                    head.extend_from_slice(&buf[..n]);
                    let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let said = String::from_utf8_lossy(&head[..end]).to_ascii_lowercase();
                    let length: usize = said.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                    break length.saturating_sub(head.len() - end - 4);
                };
                while left > 0 {
                    let Ok(n @ 1..) = sock.read(&mut buf).await else { return };
                    left = left.saturating_sub(n);
                }
                tokio::time::sleep(after).await;
                let _ = sock.write_all(answer.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1beta")
}

/// A picture sent inside a request, as base64 in its JSON, is copied for its
/// vendor's request and held until that answers. What requests may hold
/// together (`backpressure.memory_mb`) counts every copy, so that many at once
/// are told to come back instead of taking a small machine's memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pictures_sent_inline_take_no_more_memory_than_requests_may_hold() {
    const PICTURE: usize = 8 * MIB;
    let _one = ONE_AT_A_TIME.lock().await;
    let vendor = slow_gemini(std::time::Duration::from_secs(2)).await;
    let dir = tempfile::tempdir().unwrap();
    let mut together = 0;
    let (app, _db) = harness::app_with(dir.path(), |c| {
        // The API has 151 MiB of it.
        c.backpressure.memory_mb = Some(194);
        c.providers.insert("google".into(), serde_json::from_value(serde_json::json!({ "enabled": true, "api_key": "k", "api_base": vendor })).unwrap());
        together = litegen::config::RequestMemory::of(c).api as usize;
    })
    .await;
    // The bytes of a PNG's start, then of nothing: no one here decodes it.
    let picture = format!("iVBORw0KGgoAAAAN{}", "A".repeat(PICTURE - 16));
    let request = serde_json::json!({ "model": "google/gemini-2.5-flash-image", "prompt": "a fox", "reference_images": [{ "type": "base64", "value": picture, "role": "init" }] });
    let body = axum::body::Bytes::from(request.to_string());
    drop((picture, request));

    let base = reset_peak();
    let asked: Vec<_> = (0..12)
        .map(|_| {
            let request = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(body.clone())).unwrap();
            let app = app.clone();
            tokio::spawn(async move {
                let answer = app.oneshot(request).await.unwrap();
                let status = answer.status();
                (status, String::from_utf8_lossy(&axum::body::to_bytes(answer.into_body(), MIB).await.unwrap()).to_string())
            })
        })
        .collect();
    let mut answers = Vec::new();
    for one in asked {
        answers.push(one.await.unwrap());
    }
    let grew = grew_since(base);
    let made = answers.iter().filter(|(status, _)| *status == StatusCode::OK).count();
    eprintln!("twelve pictures of 8 MiB at once: {made} made, and the heap rose {} MiB of {} that requests may hold", grew / MIB, together / MIB);
    for (status, text) in &answers {
        assert!(*status == StatusCode::OK || (*status == StatusCode::SERVICE_UNAVAILABLE && text.contains("server_at_capacity")), "{status} {text}");
    }
    assert!(made > 0, "some of them are made");
    // Beside that, for a moment, the text of a body that is being read into what it says.
    assert!(grew < together + 12 * PICTURE, "requests may hold {} MiB together, and these took {}", together / MIB, grew / MIB);
}

/// A picture goes to its vendor inside a JSON. Once that is written, it is all
/// that is held of what it was made from, while the vendor takes its minute.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_picture_is_held_once_in_what_its_vendor_is_sent() {
    const PICTURE: usize = 16 * MIB;
    let _one = ONE_AT_A_TIME.lock().await;
    let vendor = slow_gemini(std::time::Duration::from_secs(3)).await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with(dir.path(), |c| {
        c.providers.insert("google".into(), serde_json::from_value(serde_json::json!({ "enabled": true, "api_key": "k", "api_base": vendor })).unwrap());
    })
    .await;
    let picture = format!("iVBORw0KGgoAAAAN{}", "A".repeat(PICTURE - 16));
    let request = serde_json::json!({ "model": "google/gemini-2.5-flash-image", "prompt": "a fox", "reference_images": [{ "type": "base64", "value": picture, "role": "init" }] });
    let body = Body::from(request.to_string());
    drop((picture, request));

    // The body is counted here, and gone once it is read.
    let base = reset_peak() - PICTURE;
    let asked = tokio::spawn(app.oneshot(Request::post("/v1/images/generations").header("content-type", "application/json").body(body).unwrap()));
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let holds = LIVE.load(Relaxed).saturating_sub(base);
    assert!(!asked.is_finished(), "its vendor is at work");
    assert_eq!(asked.await.unwrap().unwrap().status(), StatusCode::OK);
    // The request's own, the one in its vendor's form, and that vendor's JSON.
    assert!(holds < 3 * PICTURE + PICTURE / 2, "a picture of {} MiB takes {} MiB while its vendor works", PICTURE / MIB, holds / MIB);
}

/// The retention sweep goes over 500 jobs at a time, and needs to know of each
/// which files it has. What was asked for stays in the database: with the longest
/// prompts it is a megabyte and more of a row.
#[tokio::test]
async fn a_sweep_reads_which_files_there_are_and_not_what_was_asked_for() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over(db.clone(), dir.path()).await;
    let access = Request::put(format!("/v1/apps/{DEFAULT_APP_ID}/access")).header("content-type", "application/json");
    let resp = app.clone().oneshot(access.body(Body::from(r#"{"retention_days":1}"#)).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    const JOBS: usize = 100;
    for n in 0..JOBS {
        let id = format!("g{n}");
        let key = format!("litegen/images/{id}/image_0.png");
        let url = state.router.model3d_store.put(&key, &bytes::Bytes::from_static(b"png"), "image/png").await.unwrap();
        db.insert_generation(&id, None, "mock/image-gen", "mock", "image", None, 0.0, Some(DEFAULT_ORG_ID), Some(DEFAULT_APP_ID)).await.unwrap();
        db.update_generation_status(&id, "completed", 100, Some(&url), None, Some(chrono::Utc::now())).await.unwrap();
        let metadata =
            serde_json::json!({ "request": { "prompt": "x".repeat(MIB / 2) }, "assets": [{ "index": 0, "kind": "image", "format": "png", "url": url }] });
        db.update_generation_metadata(&id, &metadata).await.unwrap();
    }
    let presenting = litegen::access::present::Presenting::of(&state);
    let base = reset_peak();
    let swept = litegen::proxy::retention::sweep_retention_once(&presenting, chrono::Utc::now() + chrono::Duration::days(2), 500).await;
    let took = grew_since(base);
    assert_eq!((swept.generations, swept.files, swept.failed, swept.left), (JOBS, JOBS, 0, 0));
    assert!(took < 10 * MIB, "a sweep of {JOBS} jobs took {} MiB", took / MIB);
    let row = db.get_generation("g7").await.unwrap().unwrap();
    assert!(row.files_deleted_at.is_some() && row.metadata.unwrap()["request"]["prompt"].is_string(), "the row keeps what was asked for");
}

/// Vendors that take any job, and two seconds to say anything of one.
async fn thinking_vendors() -> wiremock::MockServer {
    use serde_json::json;
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let vendor = MockServer::start().await;
    let running = json!({ "id": "job-1", "state": "dreaming", "status": "IN_PROGRESS", "progress": 40 });
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "job-1", "state": "queued", "result": "job-1" })))
        .mount(&vendor)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(running).set_delay(std::time::Duration::from_secs(2)))
        .mount(&vendor)
        .await;
    Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(204)).mount(&vendor).await;
    vendor
}

const LONG_PROMPT: usize = 8 * MIB;

/// How many bytes `request` holds while [`thinking_vendors`] think about a job
/// of `model` whose prompt has [`LONG_PROMPT`], and what it is answered.
async fn held_while_a_vendor_thinks(family: &str, model: &str, request: impl FnOnce(&str) -> Request<Body>) -> (usize, serde_json::Value) {
    use serde_json::json;
    let vendor = thinking_vendors().await;
    let dir = tempfile::tempdir().unwrap();
    let provider = model.split_once('/').unwrap().0;
    let (app, db) = harness::app_with(dir.path(), |c| {
        c.providers.insert(provider.into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": vendor.uri() })).unwrap());
    })
    .await;
    let body = json!({ "model": model, "prompt": "a wave", "metadata": { "shot": "12" } }).to_string();
    let submit = Request::post(format!("/v1/{family}/generations")).header("content-type", "application/json").body(Body::from(body)).unwrap();
    let submitted = harness::json_body(app.clone().oneshot(submit).await.unwrap()).await;
    let id = submitted["id"].as_str().unwrap_or_else(|| panic!("{submitted}")).to_string();
    let mut row = db.get_generation(&id).await.unwrap().unwrap().metadata.unwrap();
    row["request"]["prompt"] = "x".repeat(LONG_PROMPT).into();
    db.update_generation_metadata(&id, &row).await.unwrap();
    drop(row);

    let base = reset_peak();
    let asked = tokio::spawn(app.clone().oneshot(request(&id)));
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let holds = LIVE.load(Relaxed).saturating_sub(base);
    assert!(!asked.is_finished(), "{model}: its vendor is thinking");
    (holds, harness::json_body(asked.await.unwrap().unwrap()).await)
}

/// Whoever asks how a job is doing waits for its vendor. What was asked for may
/// be megabytes, and none of that is needed meanwhile but the `metadata` that is
/// given back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_poll_that_waits_for_its_vendor_holds_nothing_of_the_request() {
    use serde_json::json;
    let _one = ONE_AT_A_TIME.lock().await;
    for (family, model) in [("videos", "luma/ray-2"), ("models3d", "meshy/meshy-7.5")] {
        let poll = |id: &str| Request::get(format!("/v1/{family}/{id}")).body(Body::empty()).unwrap();
        let (holds, answer) = held_while_a_vendor_thinks(family, model, poll).await;
        assert_eq!((&answer["status"], &answer["metadata"]), (&json!("processing"), &json!({ "shot": "12" })), "{family}: {answer}");
        assert!(holds < LONG_PROMPT / 4, "{family}: a poll holds {} KiB while its vendor thinks", holds / 1024);
    }
}

/// Whoever cancels one is given the job back, and waits until its vendor was
/// asked to stop: what was asked for is there once, for the answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_that_waits_for_its_vendor_holds_the_job_once() {
    let _one = ONE_AT_A_TIME.lock().await;
    let cancel = |id: &str| {
        let body = Body::from(serde_json::json!({ "status": "cancelled" }).to_string());
        Request::patch(format!("/v1/generations/{id}")).header("content-type", "application/json").body(body).unwrap()
    };
    let (holds, answer) = held_while_a_vendor_thinks("videos", "runway/gen4.5", cancel).await;
    assert_eq!((&answer["status"], &answer["vendor_cancelled"]), (&"cancelled".into(), &true.into()));
    assert_eq!(answer["metadata"]["request"]["prompt"].as_str().map(str::len), Some(LONG_PROMPT));
    assert!(holds < LONG_PROMPT / 2 * 3, "a cancel holds {} KiB while its vendor thinks", holds / 1024);
}

/// A webhook waits for its receiver with what it sends, once. An organization
/// has sixteen turns, and a receiver that says nothing keeps each for half a
/// minute. Whatever waits for a turn meanwhile holds nothing of what was asked
/// for: that is read again when it is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_webhook_holds_what_it_sends_once_and_nothing_until_its_turn() {
    use serde_json::json;
    const AT_ONCE: usize = 16;
    const WAITING: usize = 24;
    let _one = ONE_AT_A_TIME.lock().await;
    let receiver = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = format!("http://{}/hook", receiver.local_addr().unwrap());
    let being_sent = std::sync::Arc::new(AtomicUsize::new(0));
    let _receiver = tokio::spawn({
        let being_sent = being_sent.clone();
        async move {
            let mut silent = Vec::new();
            while let Ok((socket, _)) = receiver.accept().await {
                silent.push(socket);
                being_sent.store(silent.len(), Relaxed);
            }
        }
    });
    let dir = tempfile::tempdir().unwrap();
    // Without a master key nobody is asked who they are, and no job has a key.
    let db = std::sync::Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let app = harness::app_over_with(db.clone(), dir.path(), |_| {}, Some("the-master-key"), litegen::config::Mode::SingleTenant).await;
    let send = async |request: Request<Body>| harness::json_body(app.clone().oneshot(request).await.unwrap()).await;
    let ask = |method: &str, path: &str, key: &str, body: serde_json::Value| {
        let request = Request::builder().method(method).uri(path).header("content-type", "application/json").header("authorization", format!("Bearer {key}"));
        request.body(Body::from(body.to_string())).unwrap()
    };
    let made = send(ask("POST", "/v1/keys", "the-master-key", json!({ "name": "k", "scopes": "generate,read", "webhook_url": hook }))).await;
    let key = made["key"].as_str().unwrap_or_else(|| panic!("{made}")).to_string();
    let mut jobs = Vec::new();
    for _ in 0..AT_ONCE + WAITING {
        let submitted = send(ask("POST", "/v1/videos/generations", &key, json!({ "model": "mock/held-video", "prompt": "a wave" }))).await;
        let id = submitted["id"].as_str().unwrap_or_else(|| panic!("{submitted}")).to_string();
        let mut row = db.get_generation(&id).await.unwrap().unwrap().metadata.unwrap();
        row["request"]["prompt"] = "x".repeat(MIB).into();
        db.update_generation_metadata(&id, &row).await.unwrap();
        jobs.push(id);
    }
    let cancel = async |id: &String| {
        let answer = send(ask("PATCH", &format!("/v1/generations/{id}"), &key, json!({ "status": "cancelled" }))).await;
        assert_eq!(answer["status"], "cancelled", "{:.300}", answer.to_string());
    };
    let base = LIVE.load(Relaxed);
    for id in &jobs[..AT_ONCE] {
        cancel(id).await;
    }
    for _ in 0..500 {
        if being_sent.load(Relaxed) == AT_ONCE {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(being_sent.load(Relaxed), AT_ONCE, "every turn is taken");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let sends = LIVE.load(Relaxed).saturating_sub(base);
    assert!(sends < AT_ONCE * MIB * 3 / 2, "{AT_ONCE} webhooks of 1 MiB that are being sent hold {} KiB", sends / 1024);
    let base = LIVE.load(Relaxed);
    for id in &jobs[AT_ONCE..] {
        cancel(id).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let holds = LIVE.load(Relaxed).saturating_sub(base);
    assert_eq!(being_sent.load(Relaxed), AT_ONCE, "the others wait");
    assert!(holds < WAITING * MIB / 4, "{WAITING} webhooks that wait hold {} KiB", holds / 1024);
}
