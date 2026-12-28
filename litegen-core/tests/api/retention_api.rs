//! Retention and deletion of kept outputs (docs/storage-access.md): the
//! sweep deletes an app's files after its `retention_days`, and the row says
//! so.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use litegen::access::present::Presenting;
use litegen::api::middleware::{AppState, DEFAULT_APP_ID};
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use std::sync::Arc;
use tower::ServiceExt;

use crate::harness;

const DAY: chrono::Duration = chrono::Duration::days(1);

async fn app() -> (Router, Arc<AppState>, Arc<SqliteDatabase>, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("asset dir").keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over(db.clone(), &dir).await;
    (app, state, db, dir)
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
    let req = Request::builder().method(method).uri(uri);
    let req = match body {
        Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())).unwrap(),
        None => req.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

async fn set_retention(app: &Router, days: serde_json::Value) {
    let (s, v) = call(app, "PUT", &format!("/v1/apps/{DEFAULT_APP_ID}/access"), Some(serde_json::json!({ "retention_days": days }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// A finished mesh of the default app, kept in the local store.
async fn mesh(app: &Router) -> String {
    let id = harness::submit(app, "mock/mesh-3d", "a cube").await;
    let done = harness::poll_until_terminal(app, &id).await;
    assert_eq!(done["status"], "completed", "{done}");
    id
}

fn files_for(dir: &std::path::Path, id: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.to_string_lossy().contains(id) {
                found.push(path);
            }
        }
    }
    found
}

async fn sweep(state: &Arc<AppState>, now: chrono::DateTime<chrono::Utc>, limit: usize) -> litegen::proxy::retention::SweepReport {
    litegen::proxy::retention::sweep_retention_once(&Presenting::of(state), now, limit).await
}

async fn generation(app: &Router, id: &str) -> serde_json::Value {
    let (s, v) = call(app, "GET", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v
}

#[tokio::test]
async fn files_older_than_the_apps_retention_are_deleted() {
    let (app, state, _db, dir) = app().await;
    set_retention(&app, 1.into()).await;
    let id = mesh(&app).await;
    assert!(!files_for(&dir, &id).is_empty());

    // Half a day on, it is within the retention.
    sweep(&state, chrono::Utc::now() + DAY / 2, 500).await;
    assert!(!files_for(&dir, &id).is_empty(), "kept a day");
    assert!(generation(&app, &id).await["files_deleted_at"].is_null());

    // Two days on, it is past it.
    let report = sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert_eq!(report.generations, 1, "{report:?}");
    assert!(files_for(&dir, &id).is_empty(), "deleted: {:?}", files_for(&dir, &id));
    let gen = generation(&app, &id).await;
    assert!(gen["files_deleted_at"].is_string(), "{gen}");
    assert_eq!(gen["status"], "completed", "the row stays: {gen}");
    let (s, v) = call(&app, "GET", &format!("/v1/generations/{id}/assets/0"), None).await;
    assert_eq!(s, StatusCode::GONE, "{v}");
    assert_eq!(v["error"]["code"], "files_deleted", "{v}");
    assert!(v["error"]["message"].as_str().is_some_and(|m| m.contains("retention")), "{v}");

    // Swept once: the next sweep has nothing to do.
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 3, 500).await.generations, 0);
}

#[tokio::test]
async fn retention_zero_keeps_everything() {
    let (app, state, _db, dir) = app().await;
    set_retention(&app, 0.into()).await;
    let id = mesh(&app).await;
    let report = sweep(&state, chrono::Utc::now() + DAY * 365 * 50, 500).await;
    assert_eq!(report.generations, 0, "{report:?}");
    assert!(!files_for(&dir, &id).is_empty());
}

#[tokio::test]
async fn an_app_override_beats_the_gateway_default() {
    let (app, state, _db, dir) = app().await;
    let (s, v) = call(&app, "PUT", "/v1/admin/settings", Some(serde_json::json!({ "storage_access_retention_days": 1 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    set_retention(&app, 0.into()).await;
    let id = mesh(&app).await;
    sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert!(!files_for(&dir, &id).is_empty(), "the app keeps its files until deleted");
    set_retention(&app, serde_json::Value::Null).await;
    sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert!(files_for(&dir, &id).is_empty(), "the gateway's day applies again");
}

// ─── litegen's own disk ─────────────────────────────────────────────────────

/// What `path` answers says of the time litegen's own disk keeps a file.
async fn local_store_days(app: &Router, path: &str, effective: &str) -> serde_json::Value {
    let (s, v) = call(app, "GET", path, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let settings = v[effective].as_object().unwrap_or_else(|| panic!("{v}"));
    settings.get("local_store_days").unwrap_or_else(|| panic!("{path} doesn't say: {v}")).clone()
}

/// With nothing set, litegen's own disk keeps a file for a week. It went without a word: the settings said it was kept
/// until deleted, and the generation went on naming a file that wasn't there.
#[tokio::test]
async fn what_nobody_set_a_time_for_leaves_litegens_own_disk_after_a_week_and_the_row_says_so() {
    let (app, state, _db, dir) = app().await;
    let gateway = ("/v1/admin/settings", "effective_storage_access");
    let own = format!("/v1/apps/{DEFAULT_APP_ID}/access");
    for (path, effective) in [gateway, (&own, "effective")] {
        assert_eq!(local_store_days(&app, path, effective).await, 7, "{path}");
    }
    let id = mesh(&app).await;
    let (_, _, picture) = image(&app, "a red cube").await;
    let picture = picture["id"].as_str().unwrap().to_string();
    let kept = |id: &str| !files_for(&dir, id).is_empty();
    assert!(kept(&id) && kept(&picture));

    sweep(&state, chrono::Utc::now() + DAY * 6, 500).await;
    assert!(kept(&id) && kept(&picture), "a week is not over");
    let report = sweep(&state, chrono::Utc::now() + DAY * 8, 500).await;
    assert_eq!((report.generations, report.failed), (2, 0), "{report:?}");
    for id in [&id, &picture] {
        assert!(!kept(id), "{:?}", files_for(&dir, id));
        let gen = generation(&app, id).await;
        assert!(gen["files_deleted_at"].is_string(), "{gen}");
        assert_eq!(gen["files_deleted_reason"], "local_store", "nobody set a retention: {gen}");
        let (s, v) = call(&app, "GET", &format!("/v1/generations/{id}/assets/0"), None).await;
        assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::GONE, Some("files_deleted")), "{v}");
        assert!(v["error"]["message"].as_str().unwrap().contains("7 days"), "{v}");
    }
    // Whoever works on it by its id learns why it can't be done.
    let rig = serde_json::json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": id } });
    let (s, v) = call(&app, "POST", "/v1/models3d/generations", Some(rig)).await;
    assert!(s.is_client_error() && v["error"]["message"].as_str().unwrap().contains("were deleted"), "{s}: {v}");
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 9, 500).await.generations, 0, "swept once");
}

/// A time somebody set is the time, on litegen's own disk too: the gateway's operator, or whoever looks after an app; longer than
/// a week, or 0 for until it is deleted.
#[tokio::test]
async fn a_retention_somebody_set_governs_litegens_own_disk() {
    let (app, state, _db, dir) = app().await;
    let own = format!("/v1/apps/{DEFAULT_APP_ID}/access");
    let id = mesh(&app).await;
    for days in [365, 0] {
        for (set, body) in
            [("/v1/admin/settings", serde_json::json!({ "storage_access_retention_days": days })), (&*own, serde_json::json!({ "retention_days": days }))]
        {
            let (s, v) = call(&app, "PUT", set, Some(body)).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            assert!(local_store_days(&app, &own, "effective").await.is_null(), "{days} days are set at {set}");
            let report = sweep(&state, chrono::Utc::now() + DAY * 30, 500).await;
            assert_eq!(report.generations, 0, "{days} days are set at {set}: {report:?}");
            let (s, v) = call(&app, "PUT", set, Some(serde_json::json!({}))).await;
            assert_eq!(s, StatusCode::OK, "{v}");
        }
    }
    assert!(!files_for(&dir, &id).is_empty() && generation(&app, &id).await["files_deleted_at"].is_null());
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 30, 500).await.generations, 1, "nothing is set any more");
}

// ─── Until when ─────────────────────────────────────────────────────────────

/// A time in an answer.
fn time_of(value: &serde_json::Value) -> Option<chrono::DateTime<chrono::Utc>> {
    value.as_str().map(|text| chrono::DateTime::parse_from_rfc3339(text).unwrap().to_utc())
}

/// A picture, a clip and a mesh, finished: where each is read by its medium, its id, and the answer that first said it was done.
async fn one_of_each(app: &Router) -> [(&'static str, String, serde_json::Value); 3] {
    let (_, _, picture) = image(app, "a red cube").await;
    let (_, sent) = call(app, "POST", "/v1/videos/generations", Some(serde_json::json!({ "model": "mock/visual-video-gen", "prompt": "a wave" }))).await;
    let clip = sent["id"].as_str().unwrap_or_else(|| panic!("{sent}")).to_string();
    let mut film = sent;
    for _ in 0..10 {
        film = call(app, "GET", &format!("/v1/videos/{clip}"), None).await.1;
        if film["status"] == "completed" {
            break;
        }
    }
    let cube = harness::submit(app, "mock/mesh-3d", "a cube").await;
    let done = harness::poll_until_terminal(app, &cube).await;
    [("images", picture["id"].as_str().unwrap().to_string(), picture), ("videos", clip, film), ("models3d", cube, done)]
}

/// What every answer about generation `id` has in `field`: by its medium, whole, its files, and its row in the list.
async fn everywhere(app: &Router, route: &str, id: &str, field: &str) -> Vec<serde_json::Value> {
    let mut said = Vec::new();
    for path in [format!("/v1/{route}/{id}"), format!("/v1/generations/{id}"), format!("/v1/generations/{id}/assets")] {
        let (s, answer) = call(app, "GET", &path, None).await;
        assert_eq!(s, StatusCode::OK, "{path}: {answer}");
        said.push(answer[field].clone());
    }
    let (_, list) = call(app, "GET", "/v1/generations?per_page=100", None).await;
    said.push(list["data"].as_array().unwrap().iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{list}"))[field].clone());
    said
}

/// On litegen's own disk a picture is deleted after a week, and nobody who looked at it read that before it was gone. Every answer
/// says until when the files are kept, whoever set the time, from the one that first has them on. The sweep goes by the same: up to
/// then it deletes nothing, and after it all of them.
#[tokio::test]
async fn every_answer_says_until_when_files_are_kept_and_the_sweep_goes_by_the_same() {
    let (app, state, _db, dir) = app().await;
    let minute = chrono::Duration::minutes(1);
    for (gateways, apps, days) in
        [(None, None, Some(7)), (Some(30), None, Some(30)), (Some(30), Some(2), Some(2)), (Some(30), Some(0), None), (Some(0), None, None)]
    {
        let (s, v) = call(&app, "PUT", "/v1/admin/settings", Some(serde_json::json!({ "storage_access_retention_days": gateways }))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        set_retention(&app, serde_json::json!(apps)).await;
        let set = format!("the gateway's {gateways:?}, the application's {apps:?}");

        let made = one_of_each(&app).await;
        let mut until = Vec::new();
        for (route, id, first) in &made {
            let made_at = time_of(&generation(&app, id).await["created_at"]).unwrap();
            let kept = days.map(|days| made_at + DAY * days);
            for said in everywhere(&app, route, id, "files_kept_until").await {
                assert_eq!(time_of(&said), kept, "{set}, {route}: {said}");
            }
            // A picture's row is written once its files are, a moment after its answer was made.
            let at_first = time_of(&first["files_kept_until"]);
            let early = kept.zip(at_first).map(|(kept, first)| kept - first);
            assert!(at_first.is_some() == kept.is_some() && early.is_none_or(|early| (0..=5).contains(&early.num_seconds())), "{set}, {route}: {first}");
            until.extend(kept);
        }
        let there = || made.iter().filter(|(_, id, _)| !files_for(&dir, id).is_empty()).count();
        let (Some(first), Some(last)) = (until.iter().min(), until.iter().max()) else {
            sweep(&state, chrono::Utc::now() + DAY * 365 * 50, 500).await;
            assert_eq!(there(), 3, "{set}: half a century on");
            continue;
        };
        sweep(&state, *first - minute, 500).await;
        assert_eq!(there(), 3, "{set}: a minute before");
        sweep(&state, *last + minute, 500).await;
        assert_eq!(there(), 0, "{set}: a minute after");
        for (route, id, _) in &made {
            assert!(everywhere(&app, route, id, "files_deleted_at").await.iter().all(|at| at.is_string()), "{set}, {route}");
            assert_eq!(everywhere(&app, route, id, "files_kept_until").await, vec![serde_json::Value::Null; 4], "{set}, {route}: they are gone");
        }
    }
}

/// Who wants files to stay for good may write a number of days that no calendar reaches. It is taken for a hundred years: every
/// answer can say a time, and the sweep goes on.
#[tokio::test]
async fn a_number_of_days_that_no_calendar_reaches_is_a_hundred_years() {
    let dir = tempfile::tempdir().expect("asset dir").keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over_with(db, &dir, |config| config.image_storage.retention_days = Some(99_999_999)).await;
    let (s, _, picture) = image(&app, "a red cube").await;
    assert_eq!(s, StatusCode::OK, "made, charged and not handed out: {picture}");
    for (route, id, _) in &one_of_each(&app).await {
        let made = time_of(&generation(&app, id).await["created_at"]).unwrap();
        for said in everywhere(&app, route, id, "files_kept_until").await {
            assert_eq!(time_of(&said), Some(made + DAY * 36_500), "{route}: {said}");
        }
    }
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 8, 500).await.generations, 0);
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 36_501, 500).await.generations, 4);
}

/// Of files that litegen has none of there is nothing to say: a request that kept nothing, a job that isn't done.
#[tokio::test]
async fn what_keeps_nothing_says_no_time() {
    let (app, _state, _db, _dir) = app().await;
    set_retention(&app, 1.into()).await;
    for (path, body) in [
        ("/v1/images/generations", serde_json::json!({ "model": "mock/image-gen", "prompt": "a cube" })),
        ("/v1/models3d/generations", serde_json::json!({ "model": "mock/mesh-3d", "prompt": "a cube" })),
    ] {
        let req = Request::post(path)
            .header("content-type", "application/json")
            .header("x-litegen-keep-outputs", "false")
            .body(Body::from(body.to_string()))
            .unwrap();
        let first = harness::json_body(app.clone().oneshot(req).await.unwrap()).await;
        let id = first["id"].as_str().unwrap_or_else(|| panic!("{first}")).to_string();
        let (route, done) = if path.contains("images") { ("images", first) } else { ("models3d", harness::poll_until_terminal(&app, &id).await) };
        assert!(done.get("files_kept_until").is_none(), "{done}");
        assert_eq!(everywhere(&app, route, &id, "files_kept_until").await, vec![serde_json::Value::Null; 4]);
    }
    let (_, running) = call(&app, "POST", "/v1/videos/generations", Some(serde_json::json!({ "model": "mock/video-gen", "prompt": "a wave" }))).await;
    assert!(running.get("files_kept_until").is_none(), "{running}");
    let row = generation(&app, running["id"].as_str().unwrap()).await;
    assert!(row["status"] != "completed" && row.get("files_kept_until").is_none(), "{row}");
}

/// The week is litegen's own disk's. What it kept nothing of, or keeps elsewhere, is not its to call deleted.
#[tokio::test]
async fn the_week_is_for_litegens_own_disk_alone() {
    let (app, state, db, dir) = app().await;
    let elsewhere = "https://bucket.example/renders/g/video.mp4";
    let vendors = "https://cdn.vendor.example/v.mp4";
    let assets = |url: &str, place: serde_json::Value, kept: bool| serde_json::json!({ "assets": [{ "index": 0, "kind": "video", "format": "mp4", "url": url, "kept": kept, "place": place }] });
    for (id, status, url, meta) in [
        (
            "g-in-the-apps-bucket",
            "completed",
            Some(elsewhere),
            Some(assets(elsewhere, serde_json::json!({ "store": "s3:bucket.example/b", "key": "renders/g/video.mp4" }), true)),
        ),
        ("g-at-the-vendor", "completed", Some(vendors), Some(assets(vendors, serde_json::Value::Null, false))),
        ("g-failed", "failed", None, None),
    ] {
        db.insert_generation(id, None, "mock/video-gen", "mock", "video", None, 0.0, Some(litegen::api::middleware::DEFAULT_ORG_ID), Some(DEFAULT_APP_ID))
            .await
            .unwrap();
        db.update_generation_if_active(id, status, 100, url, None, Some(chrono::Utc::now()), meta.as_ref()).await.unwrap();
    }
    for other in ["g-in-the-apps-bucket", "g-at-the-vendor", "g-failed"] {
        assert!(generation(&app, other).await.get("files_kept_until").is_none(), "{other}: nobody set a time");
    }
    // A time somebody set is the bucket's too, and never the vendor's.
    set_retention(&app, 30.into()).await;
    for (other, says) in [("g-in-the-apps-bucket", true), ("g-at-the-vendor", false), ("g-failed", false)] {
        assert_eq!(generation(&app, other).await["files_kept_until"].is_string(), says, "{other}: 30 days are set");
    }
    set_retention(&app, serde_json::Value::Null).await;
    let id = mesh(&app).await;
    // A disk that lost its files (a container that was made anew) says so too, a week on.
    for file in files_for(&dir, &id) {
        let _ = std::fs::remove_file(file);
    }
    let report = sweep(&state, chrono::Utc::now() + DAY * 8, 500).await;
    assert_eq!((report.generations, report.failed, report.left), (1, 0, 0), "{report:?}");
    assert!(generation(&app, &id).await["files_deleted_at"].is_string());
    for other in ["g-in-the-apps-bucket", "g-at-the-vendor", "g-failed"] {
        assert!(generation(&app, other).await["files_deleted_at"].is_null(), "{other}");
    }
}

/// The request log has a retention of its own, and keeps its copy of an image that litegen's disk let go. A retention somebody sets
/// later is a promise about that copy too, for the generations whose files are gone already as for the others.
#[tokio::test]
async fn a_retention_set_later_clears_the_logs_copy_of_what_the_disk_let_go() {
    let (app, state, db, _dir) = app().await;
    let id = mesh(&app).await;
    // In the log it holds a copy, as an image's from before may.
    while db.get_request_artifact(&id).await.unwrap().is_none() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    db.forget_request_rows(None, &id).await.unwrap();
    let artifact = litegen::types::RequestArtifact {
        request_id: id.clone(),
        media_type: "image".into(),
        prompt: Some("a red cube".into()),
        negative_prompt: None,
        params_json: None,
        refs_meta_json: None,
        output_kind: "b64".into(),
        output_value: Some("aGVsbG8=".into()),
        output_mime: Some("image/png".into()),
        output_truncated: false,
        error_message: None,
        created_at: chrono::Utc::now(),
        org_id: None,
        app_id: None,
    };
    db.insert_request_artifact(&artifact).await.unwrap();
    let copy = async || db.get_request_artifact(&id).await.unwrap().unwrap().output_kind;
    let (s, reason) = (sweep(&state, chrono::Utc::now() + DAY * 8, 500).await, generation(&app, &id).await);
    assert_eq!((s.generations, reason["files_deleted_reason"].as_str(), copy().await.as_str()), (1, Some("local_store"), "b64"), "{reason}");

    set_retention(&app, 30.into()).await;
    sweep(&state, chrono::Utc::now() + DAY * 20, 500).await;
    assert_eq!(copy().await, "b64", "30 days are not over");
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 31, 500).await.generations, 1);
    let after = generation(&app, &id).await;
    assert_eq!((copy().await.as_str(), after["files_deleted_reason"].as_str()), ("deleted", Some("retention")), "{after}");
    assert_eq!(after["files_deleted_at"], reason["files_deleted_at"], "they went when they went");
    assert_eq!(sweep(&state, chrono::Utc::now() + DAY * 32, 500).await.generations, 0, "swept once");
}

#[tokio::test]
async fn a_failed_delete_is_retried_next_sweep() {
    let (app, state, _db, dir) = app().await;
    set_retention(&app, 1.into()).await;
    let id = mesh(&app).await;
    // A directory where the mesh was: deleting it fails.
    let mesh_file = files_for(&dir, &id).into_iter().find(|p| p.to_string_lossy().ends_with(".glb")).expect("the mesh");
    std::fs::remove_file(&mesh_file).unwrap();
    std::fs::create_dir(&mesh_file).unwrap();
    std::fs::write(mesh_file.join("blocker"), b"x").unwrap();
    let report = sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert_eq!((report.generations, report.failed), (0, 1), "{report:?}");
    assert!(generation(&app, &id).await["files_deleted_at"].is_null(), "not marked: tried again next time");
    std::fs::remove_dir_all(&mesh_file).unwrap();
    let report = sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert_eq!(report.generations, 1, "{report:?}");
    assert!(generation(&app, &id).await["files_deleted_at"].is_string());
}

/// A delete that keeps failing (a bucket that refuses, a file that can't be
/// removed) must not hold up the generations behind it (P12): the rows that
/// failed go behind the ones not yet tried.
#[tokio::test]
async fn failed_deletes_do_not_hold_up_newer_generations() {
    let (app, state, _db, dir) = app().await;
    set_retention(&app, 1.into()).await;
    let older = [mesh(&app).await, mesh(&app).await];
    // SQLite keeps whole seconds: the newest is made a second later.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let newest = mesh(&app).await;
    // A directory where each older mesh was: deleting it fails, every time.
    for id in &older {
        let mesh_file = files_for(&dir, id).into_iter().find(|p| p.to_string_lossy().ends_with(".glb")).expect("the mesh");
        std::fs::remove_file(&mesh_file).unwrap();
        std::fs::create_dir(&mesh_file).unwrap();
        std::fs::write(mesh_file.join("blocker"), b"x").unwrap();
    }
    let later = chrono::Utc::now() + DAY * 2;
    let first = sweep(&state, later, 2).await;
    assert_eq!((first.generations, first.failed), (0, 2), "the two oldest fail: {first:?}");
    let second = sweep(&state, later, 2).await;
    assert!(generation(&app, &newest).await["files_deleted_at"].is_string(), "the newest was not swept: {second:?}");
    assert_eq!((second.generations, second.failed), (1, 1), "the newest, then one of the two that fail: {second:?}");
}

/// A sweep keeps going while it deletes (P12, NEW 1): a backlog larger than
/// one batch is worked off in one sweep, not one batch an hour.
#[tokio::test]
async fn a_sweep_keeps_going_while_it_deletes() {
    let (app, state, _db, _dir) = app().await;
    set_retention(&app, 1.into()).await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(mesh(&app).await);
    }
    let report =
        litegen::proxy::retention::sweep_until_done(&Presenting::of(&state), chrono::Utc::now() + DAY * 2, 2, std::time::Duration::from_secs(60)).await;
    assert_eq!((report.generations, report.failed), (5, 0), "{report:?}");
    for id in &ids {
        assert!(generation(&app, id).await["files_deleted_at"].is_string(), "{id} was swept");
    }
}

/// ...within its time budget: the first batch always runs, and no further
/// one starts once the budget is spent.
#[tokio::test]
async fn a_sweep_stops_at_its_time_budget() {
    let (app, state, _db, _dir) = app().await;
    set_retention(&app, 1.into()).await;
    for _ in 0..5 {
        mesh(&app).await;
    }
    let report = litegen::proxy::retention::sweep_until_done(&Presenting::of(&state), chrono::Utc::now() + DAY * 2, 2, std::time::Duration::ZERO).await;
    assert_eq!(report.generations, 2, "one batch: {report:?}");
}

/// An app of the default org with a retention of its own.
async fn app_with_retention(app: &Router, name: &str, days: u32) -> String {
    let (s, created) =
        call(app, "POST", &format!("/v1/orgs/{}/apps", litegen::api::middleware::DEFAULT_ORG_ID), Some(serde_json::json!({ "name": name }))).await;
    assert!(s.is_success(), "{created}");
    let app_id = created["id"].as_str().unwrap().to_string();
    let (s, v) = call(app, "PUT", &format!("/v1/apps/{app_id}/access"), Some(serde_json::json!({ "retention_days": days }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    app_id
}

/// A finished mesh of `app_id` (a request makes only the default app's), kept
/// in litegen's store. Returns its file.
async fn kept_mesh_of(state: &Arc<AppState>, db: &SqliteDatabase, dir: &std::path::Path, app_id: &str, id: &str) -> std::path::PathBuf {
    let url =
        state.router.model3d_store.put(&format!("litegen/3d/{id}/model.glb"), &bytes::Bytes::from_static(b"glTF-ish"), "model/gltf-binary").await.unwrap();
    db.insert_generation(id, None, "mock/mesh-3d", "mock", "model3d", None, 0.0, Some(litegen::api::middleware::DEFAULT_ORG_ID), Some(app_id)).await.unwrap();
    let meta = serde_json::json!({ "assets": [{ "index": 0, "kind": "mesh", "format": "glb", "url": url }] });
    db.update_generation_if_active(id, "completed", 100, Some(&url), None, Some(chrono::Utc::now()), Some(&meta)).await.unwrap();
    let mut files = files_for(dir, id);
    assert_eq!(files.len(), 1, "{files:?}");
    files.pop().unwrap()
}

/// A pass whose deletes all fail sits out the rest of the sweep (P12 NEW 1,
/// review M1): while another pass works off its backlog, an app whose bucket
/// refuses is tried once a sweep, not once a batch (each try resolves its
/// stores again and sends it deletes that fail).
#[tokio::test]
async fn a_pass_whose_deletes_fail_is_tried_once_while_another_works_off_its_backlog() {
    let (app, state, db, dir) = app().await;
    let refusing = app_with_retention(&app, "refusing", 1).await;
    let stuck = "litegen-3d-retention-refused";
    let file = kept_mesh_of(&state, &db, &dir, &refusing, stuck).await;
    // A directory where the mesh was: deleting it fails, every time.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("blocker"), b"x").unwrap();
    set_retention(&app, 1.into()).await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(mesh(&app).await);
    }
    let report =
        litegen::proxy::retention::sweep_until_done(&Presenting::of(&state), chrono::Utc::now() + DAY * 2, 2, std::time::Duration::from_secs(60)).await;
    assert_eq!((report.generations, report.failed), (5, 1), "the default app's 5, two at a time, and the refused one tried once: {report:?}");
    for id in &ids {
        assert!(generation(&app, id).await["files_deleted_at"].is_string(), "{id} was swept");
    }
    assert!(db.get_generation(stuck).await.unwrap().unwrap().files_deleted_at.is_none(), "the refused row is not marked");
}

/// ...and the passes take turns: a sweep whose budget is spent has still given
/// every pass a batch, so one app's backlog can't hold up the gateway's pass
/// (which comes last).
#[tokio::test]
async fn every_pass_gets_a_batch_before_the_budget_ends() {
    let (app, state, db, dir) = app().await;
    let (s, v) = call(&app, "PUT", "/v1/admin/settings", Some(serde_json::json!({ "storage_access_retention_days": 1 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let busy = app_with_retention(&app, "busy", 1).await;
    for i in 0..3 {
        kept_mesh_of(&state, &db, &dir, &busy, &format!("litegen-3d-retention-busy-{i}")).await;
    }
    // The default app has no retention of its own: the gateway's pass.
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(mesh(&app).await);
    }
    let report = litegen::proxy::retention::sweep_until_done(&Presenting::of(&state), chrono::Utc::now() + DAY * 2, 2, std::time::Duration::ZERO).await;
    assert_eq!((report.generations, report.failed), (4, 0), "a batch of 2 for the busy app's pass and one for the gateway's: {report:?}");
    let mut swept = 0;
    for id in &ids {
        if generation(&app, id).await["files_deleted_at"].is_string() {
            swept += 1;
        }
    }
    assert_eq!(swept, 2, "the gateway's pass had its batch");
}

#[tokio::test]
async fn a_backlog_is_swept_in_batches() {
    let (app, state, _db, _dir) = app().await;
    set_retention(&app, 1.into()).await;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(mesh(&app).await);
    }
    let later = chrono::Utc::now() + DAY * 2;
    let mut marked = Vec::new();
    for _ in 0..3 {
        sweep(&state, later, 2).await;
        let mut n = 0;
        for id in &ids {
            if generation(&app, id).await["files_deleted_at"].is_string() {
                n += 1;
            }
        }
        marked.push(n);
    }
    assert_eq!(marked, [2, 4, 5], "two at a time");
}

#[tokio::test]
async fn kept_false_assets_are_not_deleted_anywhere() {
    let (app, state, db, _dir) = app().await;
    set_retention(&app, 1.into()).await;
    let id = "litegen-vid-retention-vendor";
    db.insert_generation(id, None, "mock/video-gen", "mock", "video", None, 0.0, Some(litegen::api::middleware::DEFAULT_ORG_ID), Some(DEFAULT_APP_ID))
        .await
        .unwrap();
    let meta = serde_json::json!({ "keep_outputs": false, "assets": [{ "index": 0, "kind": "video", "format": "mp4", "url": "https://cdn.vendor.example/v.mp4", "kept": false }] });
    db.update_generation_if_active(id, "completed", 100, Some("https://cdn.vendor.example/v.mp4"), None, Some(chrono::Utc::now()), Some(&meta)).await.unwrap();
    let report = sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert_eq!((report.generations, report.failed), (1, 0), "{report:?}");
    assert!(generation(&app, id).await["files_deleted_at"].is_string());
}

// ─── Deleting ───────────────────────────────────────────────────────────────

async fn artifact_status(app: &Router, id: &str) -> StatusCode {
    call(app, "GET", &format!("/v1/logs/{id}/artifact"), None).await.0
}

#[tokio::test]
async fn deleting_a_generation_deletes_its_files_and_request() {
    let (app, _state, _db, dir) = app().await;
    let id = mesh(&app).await;
    for _ in 0..100 {
        if artifact_status(&app, &id).await == StatusCode::OK {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(artifact_status(&app, &id).await, StatusCode::OK, "the request log holds the prompt");
    let before = generation(&app, &id).await;
    assert!(before["metadata"]["request"].is_object(), "{before}");

    let (s, v) = call(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["files_deleted_at"].is_string(), "{v}");
    assert_eq!(v["files_deleted_reason"], "deleted", "{v}");
    assert!(files_for(&dir, &id).is_empty(), "the files are gone");
    let after = generation(&app, &id).await;
    assert!(after["metadata"]["request"].is_null(), "the prompt and params are gone: {after}");
    assert_eq!(after["cost_usd"], before["cost_usd"], "the billing record stays");
    assert_eq!(artifact_status(&app, &id).await, StatusCode::NOT_FOUND, "the request log's copy is gone too");
    let (s, v) = call(&app, "GET", &format!("/v1/generations/{id}/assets/0"), None).await;
    assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::GONE, Some("files_deleted")), "{v}");
}

/// A link litegen signed to a file since deleted answers as the file route
/// does, 410 `files_deleted`, as its OpenAPI entry says (round 3): the link
/// still checks out, its file is gone.
#[tokio::test]
async fn a_signed_link_to_deleted_files_answers_410() {
    let (app, _state, _db, _dir) = app().await;
    let (s, v) =
        call(&app, "PUT", &format!("/v1/apps/{DEFAULT_APP_ID}/access"), Some(serde_json::json!({ "mode": "signed", "signed_links": "litegen" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = mesh(&app).await;
    let gen = generation(&app, &id).await;
    let url = gen["metadata"]["assets"][0]["url"].as_str().unwrap_or_default().to_string();
    let link = url.find("/v1/").map(|i| url[i..].to_string()).unwrap_or_default();
    assert!(link.contains("/assets/0/signed?"), "litegen's own link: {gen}");
    let (s, _) = call(&app, "GET", &link, None).await;
    assert_eq!(s, StatusCode::OK, "the link works before the delete");
    let (s, v) = call(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&app, "GET", &link, None).await;
    assert_eq!((s, v["error"]["code"].as_str()), (StatusCode::GONE, Some("files_deleted")), "{v}");
}

#[tokio::test]
async fn a_running_generation_is_not_deleted() {
    let (app, _state, _db, _dir) = app().await;
    let (s, v) = call(&app, "POST", "/v1/videos/generations", Some(serde_json::json!({ "model": "mock/video-gen", "prompt": "a wave" }))).await;
    assert!(s.is_success(), "{v}");
    let id = v["id"].as_str().unwrap();
    let (s, v) = call(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(v["error"]["code"], "generation_running", "{v}");
}

#[tokio::test]
async fn deleting_needs_the_delete_permission() {
    const MASTER: &str = "sk-retention-master";
    let dir = tempfile::tempdir().unwrap().keep();
    let (app, _db) = harness::app_with_hooks_tweaked(&dir, Some(MASTER), Vec::new(), |_| {}).await;
    let as_key = |key: &str| format!("Bearer {key}");
    let send = |method: &'static str, uri: String, auth: String, body: Option<serde_json::Value>| {
        let app = app.clone();
        async move {
            let req = Request::builder().method(method).uri(uri).header("authorization", auth);
            let req = match body {
                Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())).unwrap(),
                None => req.body(Body::empty()).unwrap(),
            };
            let resp = app.oneshot(req).await.unwrap();
            let s = resp.status();
            let b = axum::body::to_bytes(resp.into_body(), 1 << 24).await.unwrap();
            (s, serde_json::from_slice::<serde_json::Value>(&b).unwrap_or_default())
        }
    };
    let key = |name: &'static str| send("POST", "/v1/keys".into(), as_key(MASTER), Some(serde_json::json!({ "name": name })));
    let maker = key("maker").await.1["key"].as_str().unwrap().to_string();
    let other = key("other").await.1["key"].as_str().unwrap().to_string();
    let (s, v) =
        send("POST", "/v1/models3d/generations".into(), as_key(&maker), Some(serde_json::json!({ "model": "mock/mesh-3d", "prompt": "a cube" }))).await;
    assert!(s.is_success(), "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    for _ in 0..20 {
        if send("GET", format!("/v1/models3d/{id}"), as_key(&maker), None).await.1["status"] == "completed" {
            break;
        }
    }
    let (s, v) = send("DELETE", format!("/v1/generations/{id}"), as_key(&other), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "another key, under the default owner scope `key`: {v}");
    let (s, v) = send("DELETE", format!("/v1/generations/{id}"), as_key(&maker), None).await;
    assert_eq!(s, StatusCode::OK, "the key that made it: {v}");
}

#[tokio::test]
async fn deleting_an_app_deletes_its_files_in_litegens_store() {
    let (app, state, db, dir) = app().await;
    let (s, created) =
        call(&app, "POST", &format!("/v1/orgs/{}/apps", litegen::api::middleware::DEFAULT_ORG_ID), Some(serde_json::json!({ "name": "short-lived" }))).await;
    assert!(s.is_success(), "{created}");
    let app_id = created["id"].as_str().unwrap().to_string();
    let id = "litegen-3d-app-going";
    let url =
        state.router.model3d_store.put(&format!("litegen/3d/{id}/model.glb"), &bytes::Bytes::from_static(b"glTF-ish"), "model/gltf-binary").await.unwrap();
    db.insert_generation(id, None, "mock/mesh-3d", "mock", "model3d", None, 0.0, Some(litegen::api::middleware::DEFAULT_ORG_ID), Some(&app_id)).await.unwrap();
    let meta = serde_json::json!({ "assets": [{ "index": 0, "kind": "mesh", "format": "glb", "url": url }] });
    db.update_generation_if_active(id, "completed", 100, Some(&url), None, Some(chrono::Utc::now()), Some(&meta)).await.unwrap();
    assert_eq!(files_for(&dir, id).len(), 1);

    let (s, v) = call(&app, "DELETE", &format!("/v1/apps/{app_id}"), None).await;
    assert!(s.is_success(), "{s} {v}");
    for _ in 0..250 {
        if files_for(&dir, id).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(files_for(&dir, id).is_empty(), "the app's files in litegen's store went with it");
}

// ─── No copy of a deleted image survives: the request log, the cache ───────

/// [`app`] with the image cache on.
async fn caching_app() -> (Router, Arc<AppState>) {
    let dir = tempfile::tempdir().expect("asset dir").keep();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    harness::app_and_state_over_with(db, &dir, |c| c.cache.enabled = true).await
}

/// A `mock/image-gen` image for `prompt` (inline `b64_json`: the harness has
/// no object storage): its status, its `X-Litegen-Cache` and its body.
async fn image(app: &Router, prompt: &str) -> (StatusCode, String, serde_json::Value) {
    let body = serde_json::json!({ "model": "mock/image-gen", "prompt": prompt });
    let req = Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let cache = resp.headers().get("x-litegen-cache").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, cache, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

/// Retention deletes an image's files, and with them what the request log has
/// of the image, a link to them or a copy: the output goes
/// (`output_kind: "deleted"`, no value), the prompt and params stay.
/// Retention promises files; deleting the generation removes its request.
#[tokio::test]
async fn a_sweep_clears_the_request_logs_copy_of_an_image_whose_files_it_deletes() {
    let (app, state, _db, _dir) = app().await;
    set_retention(&app, 1.into()).await;
    let (s, _, made) = image(&app, "a red cube").await;
    assert_eq!(s, StatusCode::OK, "{made}");
    let id = made["id"].as_str().unwrap().to_string();
    let (s, before) = call(&app, "GET", &format!("/v1/logs/{id}/artifact"), None).await;
    assert_eq!((s, before["output_kind"].as_str()), (StatusCode::OK, Some("url")), "the log names the image: {before}");

    let report = sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert_eq!(report.generations, 1, "{report:?}");
    let (s, after) = call(&app, "GET", &format!("/v1/logs/{id}/artifact"), None).await;
    assert_eq!(s, StatusCode::OK, "the request log's row stays: {after}");
    assert_eq!(after["output_kind"], "deleted", "{after}");
    assert!(after["output_value"].is_null(), "no copy of the image is left: {after}");
    assert_eq!(after["prompt"], "a red cube", "the prompt stays: {after}");
    assert_eq!(after["params_json"], before["params_json"], "and the params");
}

/// A deleted generation's image is never handed out again from the cache:
/// the same request after `DELETE /v1/generations/{id}` is a miss the vendor
/// answers afresh, not the deleted bytes.
#[tokio::test]
async fn a_deleted_generations_cached_answer_is_never_served() {
    let (app, _state) = caching_app().await;
    let (s, cache, first) = image(&app, "a red cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{first}");
    assert_eq!(image(&app, "a red cube").await.1, "hit", "cached");
    let id = first["id"].as_str().unwrap();
    let (s, v) = call(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    let (s, cache, again) = image(&app, "a red cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{again}");
    assert_ne!(again["id"], first["id"], "the vendor answered afresh: {again}");
    assert_eq!(image(&app, "a red cube").await.1, "hit", "and its answer is cached in place of the deleted one");
}

/// The same once retention has deleted the generation's files.
#[tokio::test]
async fn a_cached_answer_whose_files_retention_deleted_is_never_served() {
    let (app, state) = caching_app().await;
    set_retention(&app, 1.into()).await;
    let (s, cache, first) = image(&app, "a blue cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{first}");
    let report = sweep(&state, chrono::Utc::now() + DAY * 2, 500).await;
    assert_eq!(report.generations, 1, "{report:?}");

    let (s, cache, again) = image(&app, "a blue cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{again}");
    assert_ne!(again["id"], first["id"], "the vendor answered afresh: {again}");
}

/// And once the generation's row is gone (its org or app was deleted, or
/// its write failed): the answer is not served, and no row is written again
/// under the gone generation's id.
#[tokio::test]
async fn a_cached_answer_whose_generation_row_is_gone_is_never_served() {
    let (app, state) = caching_app().await;
    let (s, cache, first) = image(&app, "a grey cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{first}");
    let id = first["id"].as_str().unwrap();
    state.db.forget_request_rows(Some(id), id).await.unwrap();

    let (s, cache, again) = image(&app, "a grey cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{again}");
    assert_ne!(again["id"], first["id"], "the vendor answered afresh: {again}");
    assert!(state.db.get_generation(id).await.unwrap().is_none(), "the gone row stays gone");
}

/// The ids of the request log's rows that were cache hits.
async fn hit_rows(app: &Router) -> Vec<String> {
    let (s, logs) = call(app, "GET", "/v1/logs?page=1&per_page=100", None).await;
    assert_eq!(s, StatusCode::OK, "{logs}");
    logs["data"].as_array().unwrap().iter().filter(|r| r["cache_hit"] == true).map(|r| r["id"].as_str().unwrap().to_string()).collect()
}

/// Deleting a generation deletes the request-log copies of the cache hits it
/// answered too: a hit's artifact names the generation and carries its
/// prompt and params, the same request. The hits' log rows (their billing
/// records) stay.
#[tokio::test]
async fn deleting_a_generation_deletes_the_request_log_copies_of_its_hits() {
    let (app, _state) = caching_app().await;
    let (s, cache, first) = image(&app, "a pink cube").await;
    assert_eq!((s, cache.as_str()), (StatusCode::OK, "miss"), "{first}");
    assert_eq!(image(&app, "a pink cube").await.1, "hit");
    let hits = hit_rows(&app).await;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(artifact_status(&app, &hits[0]).await, StatusCode::OK, "the hit's artifact, before the delete");

    let id = first["id"].as_str().unwrap();
    let (s, v) = call(&app, "DELETE", &format!("/v1/generations/{id}"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(artifact_status(&app, &hits[0]).await, StatusCode::NOT_FOUND, "the hit's copy of the request is gone");
    assert_eq!(hit_rows(&app).await, hits, "its log row, the billing record, stays");
}

/// A file that is gone was still named by its address beside `completed`: of all the answers about a generation, one alone
/// said that its files had been deleted.
#[tokio::test]
async fn every_answer_about_a_generation_says_that_its_files_are_gone() {
    let (app, _state, _db, _dir) = app().await;
    let picture = image(&app, "a cube").await.2["id"].as_str().unwrap().to_string();
    let (_, clip) = call(&app, "POST", "/v1/videos/generations", Some(serde_json::json!({ "model": "mock/visual-video-gen", "prompt": "a wave" }))).await;
    let clip = clip["id"].as_str().unwrap_or_else(|| panic!("{clip}")).to_string();
    for _ in 0..10 {
        call(&app, "GET", &format!("/v1/videos/{clip}"), None).await;
    }
    for (route, id) in [("images", picture), ("videos", clip), ("models3d", mesh(&app).await)] {
        let answers = [format!("/v1/{route}/{id}"), format!("/v1/generations/{id}/assets"), format!("/v1/generations/{id}")];
        for answer in &answers {
            let (s, there) = call(&app, "GET", answer, None).await;
            assert!(s.is_success() && there.get("files_deleted_at").is_none(), "{answer}: {there}");
        }
        assert_eq!(call(&app, "DELETE", &answers[2], None).await.0, StatusCode::OK);
        for answer in &answers {
            let (s, gone) = call(&app, "GET", answer, None).await;
            assert!(s.is_success() && gone["files_deleted_at"].is_string(), "{answer}: {gone}");
        }
    }
}

/// The answers that keys keep for a day go with the hourly round. Only the next request with a key took them away, so the last of
/// them stayed for good.
#[tokio::test]
async fn the_answers_of_yesterdays_keys_go_with_the_hourly_round() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let (_app, state) = harness::app_and_state_over(Arc::new(SqliteDatabase::connect(&url).await.unwrap()), dir.path()).await;
    let side = sqlx::SqlitePool::connect(&url).await.unwrap();
    let now = chrono::Utc::now();
    let at = |hours: i64| now - chrono::Duration::hours(hours);
    let made = (0..250).map(|n| (format!("old-{n}"), at(25))).chain([("fresh".to_string(), at(23))]);
    for (key, at) in made {
        sqlx::query("INSERT INTO idempotency_keys (scope, idem_key, request_hash, state, created_at) VALUES ('s', ?, 'h', 'completed', ?)")
            .bind(key)
            .bind(at)
            .execute(&side)
            .await
            .unwrap();
    }
    litegen::proxy::retention::retention_round(&Presenting::of(&state)).await;
    let left: Vec<String> = sqlx::query_scalar("SELECT idem_key FROM idempotency_keys").fetch_all(&side).await.unwrap();
    assert_eq!(left, ["fresh"]);
}
