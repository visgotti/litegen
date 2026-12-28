//! Video operations (PixelGenie 3D doc §5, P2): `extend`, `retake` and
//! `video_edit` models work on a `source_video`; the job reports which
//! stretches came from the source and which were generated, and frames
//! outside the generated window are the source's own.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use image::AnimationDecoder;
use litegen::db::testing::TestStore;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    (status, axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap().to_vec())
}

async fn post(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let (s, b) =
        call(app, Request::post("/v1/videos/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await;
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn quote(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let (s, b) = call(app, Request::post("/v1/videos/cost").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await;
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn finished(app: &axum::Router, body: Value) -> Value {
    let (status, resp) = post(app, body).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let id = resp["id"].as_str().unwrap().to_string();
    for _ in 0..40 {
        let (_, b) = call(app, Request::get(format!("/v1/videos/{id}")).body(Body::empty()).unwrap()).await;
        let v: Value = serde_json::from_slice(&b).unwrap();
        if v["status"] == "completed" || v["status"] == "failed" {
            assert_eq!(v["status"], "completed", "{v}");
            return v;
        }
    }
    panic!("{id} never finished");
}

async fn frames(app: &axum::Router, id: &str) -> Vec<image::RgbaImage> {
    let (_, gif) = call(app, Request::get(format!("/v1/generations/{id}/assets/0")).body(Body::empty()).unwrap()).await;
    image::codecs::gif::GifDecoder::new(std::io::Cursor::new(gif))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap()
        .into_iter()
        .map(|f| f.into_buffer())
        .collect()
}

/// A finished 2 s, 10 fps mock clip: 20 frames.
async fn source(app: &axum::Router) -> Value {
    finished(app, json!({ "model": "mock/sprite-video", "prompt": "a knight walks", "duration_seconds": 2 })).await
}

fn on(src: &Value) -> Value {
    json!({ "type": "generation", "value": src["id"] })
}

fn close(a: &Value, b: f64) -> bool {
    (a.as_f64().unwrap() - b).abs() < 1e-6
}

#[tokio::test]
async fn extending_forward_keeps_the_source_frames_first_and_says_so() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let src = source(&app).await;
    let done = finished(
        &app,
        json!({
            "model": "mock/extend-video", "prompt": "he keeps walking", "source_video": on(&src),
            "direction": "forward", "duration_seconds": 1,
        }),
    )
    .await;
    assert!(close(&done["media"]["duration_s"], 3.0), "{done}");
    assert_eq!(
        done["segments"],
        json!([
            { "start_s": 0.0, "end_s": 2.0, "origin": "source" },
            { "start_s": 2.0, "end_s": 3.0, "origin": "generated" },
        ]),
        "{done}"
    );
    let (before, after) = (frames(&app, src["id"].as_str().unwrap()).await, frames(&app, done["id"].as_str().unwrap()).await);
    assert_eq!(after.len(), 30);
    assert!(before.iter().zip(&after[..20]).all(|(a, b)| a == b), "the source's frames, unchanged");
}

#[tokio::test]
async fn extending_backward_puts_the_new_frames_first() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let src = source(&app).await;
    let done = finished(
        &app,
        json!({
            "model": "mock/extend-video", "prompt": "he walks in", "source_video": on(&src),
            "direction": "backward", "duration_seconds": 1,
        }),
    )
    .await;
    assert_eq!(done["segments"][0], json!({ "start_s": 0.0, "end_s": 1.0, "origin": "generated" }), "{done}");
    let (before, after) = (frames(&app, src["id"].as_str().unwrap()).await, frames(&app, done["id"].as_str().unwrap()).await);
    assert!(before.iter().zip(&after[10..]).all(|(a, b)| a == b), "the source's frames, last");
}

#[tokio::test]
async fn a_retake_regenerates_only_its_window() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let src = source(&app).await;
    let done = finished(
        &app,
        json!({
            "model": "mock/retake-video", "prompt": "he stumbles", "source_video": on(&src),
            "time_range": { "start_s": 0.5, "end_s": 1.5 }, "replace": "video",
        }),
    )
    .await;
    assert_eq!(
        done["segments"],
        json!([
            { "start_s": 0.0, "end_s": 0.5, "origin": "source" },
            { "start_s": 0.5, "end_s": 1.5, "origin": "generated" },
            { "start_s": 1.5, "end_s": 2.0, "origin": "source" },
        ]),
        "{done}"
    );
    let (before, after) = (frames(&app, src["id"].as_str().unwrap()).await, frames(&app, done["id"].as_str().unwrap()).await);
    assert_eq!(after.len(), before.len());
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        let generated = (5..15).contains(&i);
        assert_eq!(a == b, !generated, "frame {i}");
    }
}

#[tokio::test]
async fn an_operation_the_source_or_model_cannot_serve_is_refused_before_billing() {
    let (app, db) = harness::app_with_mock_3d().await;
    let src = source(&app).await;
    let logged = db.get_request_logs(1, 100).await.unwrap().0.len();
    for (body, status, code) in [
        (json!({ "model": "mock/extend-video", "prompt": "x", "direction": "forward", "duration_seconds": 1 }), 400, "source_video_required"),
        (
            json!({ "model": "mock/extend-video", "prompt": "x", "source_video": on(&src), "direction": "sideways", "duration_seconds": 1 }),
            400,
            "param_enum_mismatch",
        ),
        (json!({ "model": "mock/retake-video", "prompt": "x", "source_video": on(&src) }), 400, "param_required"),
        (
            json!({ "model": "mock/retake-video", "prompt": "x", "source_video": on(&src), "time_range": { "start_s": 1.0, "end_s": 1.2 } }),
            400,
            "param_out_of_range",
        ),
        (
            json!({ "model": "mock/retake-video", "prompt": "x", "source_video": on(&src), "time_range": { "start_s": 1.0, "end_s": 2.5 } }),
            400,
            "param_out_of_range",
        ),
        (
            json!({ "model": "mock/retake-video", "prompt": "x", "source_video": { "type": "generation", "value": "litegen-vid-nope" }, "time_range": { "start_s": 0.0, "end_s": 1.0 } }),
            404,
            "source_not_found",
        ),
        (json!({ "model": "mock/video-gen", "prompt": "x", "source_video": on(&src) }), 400, "param_unsupported"),
    ] {
        let (s, resp) = post(&app, body.clone()).await;
        assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (status, Some(code)), "{body}: {resp}");
    }
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), logged, "nothing billed");
}

#[tokio::test]
async fn the_listing_says_what_each_operation_works_on() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (_, b) = call(&app, Request::get("/v1/models?media_type=video").body(Body::empty()).unwrap()).await;
    let list: Value = serde_json::from_slice(&b).unwrap();
    let caps = |id: &str| list["data"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("{id}"))["capabilities"].clone();
    let extend = caps("mock/extend-video");
    assert_eq!(
        (extend["task"].as_str(), extend["supports_source_video"].as_bool(), extend["extend_output"].as_str()),
        (Some("extend"), Some(true), Some("full")),
        "{extend}"
    );
    let retake = caps("mock/retake-video");
    assert_eq!((retake["task"].as_str(), retake["supports_time_range"].as_bool()), (Some("retake"), Some(true)), "{retake}");
    assert_eq!(caps("mock/video-gen")["supports_source_video"], false);
}

/// 3D doc §5: a whole-clip edit (`task: video_edit`) regenerates every frame
/// of its source, at the source's rate and length, and the job says the
/// whole clip was generated.
#[tokio::test]
async fn a_whole_clip_edit_regenerates_every_frame_of_its_source() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let src = source(&app).await;
    let done = finished(&app, json!({ "model": "mock/edit-video", "prompt": "make it night", "source_video": on(&src) })).await;
    assert!(close(&done["media"]["duration_s"], 2.0), "{done}");
    assert_eq!(done["segments"], json!([{ "start_s": 0.0, "end_s": 2.0, "origin": "generated" }]), "{done}");
    let (before, after) = (frames(&app, src["id"].as_str().unwrap()).await, frames(&app, done["id"].as_str().unwrap()).await);
    assert_eq!(after.len(), before.len());
    assert!(before.iter().zip(&after).all(|(a, b)| a != b), "every frame regenerated");
}

/// 3D doc §5: "Luma and Kling accept only their own earlier generations. So
/// for them, litegen accepts only sources made on that vendor account, and
/// refuses any other with `source_not_chainable`" — a URL or an upload is
/// never the vendor's own, and is refused before anything is fetched or
/// billed.
#[tokio::test]
async fn a_model_that_edits_only_its_own_generations_refuses_any_other_source() {
    let (app, db) = harness::app_with_mock_3d().await;
    let logged = db.get_request_logs(1, 100).await.unwrap().0.len();
    for source_video in [
        json!({ "type": "url", "value": "http://127.0.0.1:9/clip.gif", "format": "gif" }),
        json!({ "type": "base64", "value": "R0lGODlhAQABAAAAACw=", "format": "gif" }),
    ] {
        let (s, resp) = post(&app, json!({ "model": "mock/edit-video", "prompt": "x", "source_video": source_video })).await;
        assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (400, Some("source_not_chainable")), "{resp}");
    }
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), logged, "nothing billed");
}

/// A vendor that bills by the clip it is given is quoted by that clip
/// (docs/superpowers/specs/2026-12-23-source-priced-clips-design.md): the
/// quote reads and measures it as the generation does, however it is sent, so
/// what was quoted is what is charged. The job's record says what was measured.
#[tokio::test]
async fn an_edit_priced_by_its_source_is_quoted_and_charged_by_the_clip_it_is_given() {
    use base64::Engine;
    let (app, _db) = harness::app_with_mock_3d().await;
    let src = source(&app).await;
    let (_, gif) = call(&app, Request::get(format!("/v1/generations/{}/assets/0", src["id"].as_str().unwrap())).body(Body::empty()).unwrap()).await;
    let (_, link) = call(&app, Request::post("/v1/uploads").body(Body::empty()).unwrap()).await;
    let link: Value = serde_json::from_slice(&link).unwrap();
    let at = link["upload_url"].as_str().unwrap().split_once("/v1/").map(|(_, rest)| format!("/v1/{rest}")).unwrap();
    let (s, sent) = call(&app, Request::put(at).body(Body::from(gif.clone())).unwrap()).await;
    assert!(s.is_success(), "{}", String::from_utf8_lossy(&sent));
    for source_video in [
        on(&src),
        json!({ "type": "base64", "value": base64::engine::general_purpose::STANDARD.encode(&gif), "format": "gif" }),
        json!({ "type": "upload", "value": link["id"], "format": "gif" }),
    ] {
        let body = json!({ "model": "mock/priced-edit-video", "prompt": "make it night", "source_video": source_video });
        let (s, quote) = quote(&app, body.clone()).await;
        assert_eq!(s, StatusCode::OK, "{quote}");
        assert!(close(&quote["total_cost_usd"], 0.12), "2 s made × $0.05 + 2 s given × $0.01: {quote}");
        let done = finished(&app, body).await;
        assert!(close(&done["usage"]["cost_usd"], 0.12), "{done}");
        let (_, row) = call(&app, Request::get(format!("/v1/generations/{}", done["id"].as_str().unwrap())).body(Body::empty()).unwrap()).await;
        let row: Value = serde_json::from_slice(&row).unwrap();
        let params = &row["metadata"]["request"]["params"];
        assert!(close(&params["duration_seconds"], 2.0) && close(&params["source"]["duration_s"], 2.0), "what the price was read from: {row}");
        assert!(params["source"].get("bytes").is_none(), "never the clip itself: {params}");
    }
}

/// What the generation would refuse of the clip, the quote refuses too, before
/// anything is reserved. A model whose price doesn't follow its clip is quoted
/// without reading it.
#[tokio::test]
async fn a_clip_an_edit_cant_be_priced_by_is_refused_at_the_quote_as_at_the_generation() {
    use base64::Engine;
    let (app, db) = harness::app_with_mock_3d().await;
    let lasting = |ms: u32| {
        let mut gif = Vec::new();
        let frame = image::Frame::from_parts(image::RgbaImage::new(8, 8), 0, 0, image::Delay::from_numer_denom_ms(ms, 1));
        image::codecs::gif::GifEncoder::new(&mut gif).encode_frame(frame).unwrap();
        base64::engine::general_purpose::STANDARD.encode(gif)
    };
    let logged = db.get_request_logs(1, 100).await.unwrap().0.len();
    let gone = json!({ "type": "generation", "value": "litegen-vid-nope" });
    let heavy = base64::engine::general_purpose::STANDARD.encode(vec![0; 1_000_001]);
    for (source_video, status, code, words) in [
        (gone.clone(), 404, "source_not_found", "litegen-vid-nope"),
        (
            json!({ "type": "base64", "value": lasting(500), "format": "gif" }),
            422,
            "source_format_unsupported",
            "the source is 0.5 s; this model takes at least 1 s",
        ),
        (
            json!({ "type": "base64", "value": lasting(60_100), "format": "gif" }),
            422,
            "source_format_unsupported",
            "the source is 60.1 s; this model takes at most 60 s",
        ),
        (json!({ "type": "base64", "value": heavy, "format": "gif" }), 422, "source_too_large", "1000000"),
        (json!({ "type": "base64", "value": "bm90IGEgY2xpcA==", "format": "gif" }), 422, "source_format_unsupported", "length"),
        (Value::Null, 400, "source_video_required", "needs source_video"),
    ] {
        let mut body = json!({ "model": "mock/priced-edit-video", "prompt": "make it night" });
        if !source_video.is_null() {
            body["source_video"] = source_video;
        }
        for (at, (s, resp)) in [("cost", quote(&app, body.clone()).await), ("generations", post(&app, body.clone()).await)] {
            assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (status, Some(code)), "{at} {body}: {resp}");
            assert!(resp["error"]["message"].as_str().unwrap().contains(words), "{at}: {resp}");
        }
    }
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), logged, "nothing billed");

    // A clip made to last 60 s runs a frame over it.
    let over = json!({ "type": "base64", "value": lasting(60_040), "format": "gif" });
    let (s, resp) = quote(&app, json!({ "model": "mock/priced-edit-video", "prompt": "x", "source_video": over })).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    assert!(close(&resp["total_cost_usd"], 60.04 * 0.06), "{resp}");

    let (s, resp) =
        quote(&app, json!({ "model": "mock/extend-video", "prompt": "x", "source_video": gone, "direction": "forward", "duration_seconds": 1 })).await;
    assert_eq!(s, StatusCode::OK, "its price is the request's alone: {resp}");
}

/// A generation names no container, so only the stored clip says what it is:
/// one the model doesn't take is refused before anything is reserved, at the
/// quote where the price follows it, not by the adapter once it is.
#[tokio::test]
async fn a_generation_in_a_container_the_model_doesnt_take_is_refused_before_billing() {
    let dir = tempfile::tempdir().unwrap().keep();
    let (app, db) = harness::app_with(&dir, |cfg| {
        cfg.providers.insert("fal".into(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": "http://127.0.0.1:9" })).unwrap());
    })
    .await;
    let src = source(&app).await;
    let logged = db.get_request_logs(1, 100).await.unwrap().0.len();
    let edit = |model: &str, fields: Value| {
        let mut body = json!({ "model": model, "prompt": "make it night", "source_video": on(&src) });
        body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        body
    };
    let (by_clip, by_request) = (edit("fal/kling-o3-pro-edit-video", json!({})), edit("fal/veo-3.1-extend-video", json!({})));
    for (at, (s, resp)) in
        [("cost", quote(&app, by_clip.clone()).await), ("generations", post(&app, by_clip).await), ("generations", post(&app, by_request).await)]
    {
        assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (422, Some("source_format_unsupported")), "{at}: {resp}");
        assert!(resp["error"]["message"].as_str().unwrap().contains("is a gif; this model takes mp4"), "{at}: {resp}");
    }
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), logged, "nothing billed");
}
