//! Partial image edits (PixelGenie 3D doc §4): one white-edits mask, a
//! `region` box and `mask_grow_px`, checked against the init image and turned
//! into each model's own form before anything is billed.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use image::{ImageBuffer, Rgba, RgbaImage};
use litegen::db::testing::TestStore;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const FILL: [u8; 4] = [0xff, 0xcd, 0x75, 0xff];

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// A patterned init image: every pixel distinct enough to catch a change.
fn init_img(w: u32, h: u32) -> RgbaImage {
    ImageBuffer::from_fn(w, h, |x, y| Rgba([(x * 3 % 256) as u8, (y * 5 % 256) as u8, ((x + y) % 256) as u8, 255]))
}

/// An opaque white-edits mask: white inside `(x, y, w, h)`.
fn mask_img(w: u32, h: u32, r: (u32, u32, u32, u32)) -> RgbaImage {
    ImageBuffer::from_fn(w, h, |x, y| if x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3 { Rgba([255, 255, 255, 255]) } else { Rgba([0, 0, 0, 255]) })
}

async fn post(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::post("/v1/images/generations").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn edit(model: &str, init: &RgbaImage, mask: Option<&RgbaImage>, extra: Value) -> Value {
    let mut refs = vec![json!({ "type": "base64", "value": b64(&png(init)), "role": "init" })];
    if let Some(m) = mask {
        refs.push(json!({ "type": "base64", "value": b64(&png(m)), "role": "mask" }));
    }
    let mut body = json!({ "model": model, "prompt": "make it glow", "reference_images": refs, "response_format": "b64_json" });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    body
}

fn result_image(resp: &Value) -> RgbaImage {
    let data = resp["data"][0]["b64_json"].as_str().unwrap_or_else(|| panic!("no image: {resp}"));
    image::load_from_memory(&base64::engine::general_purpose::STANDARD.decode(data).unwrap()).unwrap().to_rgba8()
}

/// Every pixel inside `inside` is the fill; every other pixel is the init's.
fn assert_filled_exactly(out: &RgbaImage, init: &RgbaImage, inside: impl Fn(u32, u32) -> bool) {
    assert_eq!(out.dimensions(), init.dimensions());
    for (x, y, p) in out.enumerate_pixels() {
        if inside(x, y) {
            assert_eq!(p.0, FILL, "edited at {x},{y}");
        } else {
            assert_eq!(p, init.get_pixel(x, y), "kept at {x},{y}");
        }
    }
}

/// Half a megabyte of PNG can decode to gigabytes, so an image is
/// refused by the size its header gives, before memory is taken for it. The
/// two sent here are headers alone, of 9000 × 9000 pixels.
#[tokio::test]
async fn an_image_of_too_many_pixels_is_refused_from_its_header() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let small = init_img(64, 64);
    let huge = {
        let mut png = png(&init_img(1, 1));
        png[16..20].copy_from_slice(&9000u32.to_be_bytes());
        png[20..24].copy_from_slice(&9000u32.to_be_bytes());
        let crc = !png[12..29]
            .iter()
            .fold(u32::MAX, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), |c, _| if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }));
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        b64(&png)
    };
    for (role, init, mask) in [("init", huge.clone(), b64(&png(&mask_img(64, 64, (0, 0, 8, 8))))), ("mask", b64(&png(&small)), huge.clone())] {
        let refs = json!([{ "type": "base64", "value": init, "role": "init" }, { "type": "base64", "value": mask, "role": "mask" }]);
        let (status, resp) = post(&app, json!({ "model": "mock/inpainting-image", "prompt": "make it glow", "reference_images": refs })).await;
        assert_eq!((status, resp["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("image_too_large")), "{role}: {resp}");
        assert!(resp["error"]["message"].as_str().unwrap_or("").contains("67 megapixels"), "{role}: {resp}");
    }
    let segment = json!({ "model": "mock/segment-image", "image": huge, "prompts": [{ "type": "point", "x": 1, "y": 1, "label": 1 }] });
    let resp = app
        .clone()
        .oneshot(Request::post("/v1/images/segmentations").header("content-type", "application/json").body(Body::from(segment.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let resp: Value = serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!((status, resp["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("image_unreadable")), "{resp}");
    assert!(resp["error"]["message"].as_str().unwrap_or("").contains("67 megapixels"), "{resp}");
}

#[tokio::test]
async fn a_bad_edit_is_refused_before_anything_is_billed() {
    let (app, db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let mut translucent = mask_img(64, 48, (0, 0, 8, 8));
    translucent.put_pixel(63, 47, Rgba([0, 0, 0, 200]));
    let cases = [
        (json!({ "model": "mock/inpainting-image", "prompt": "x", "region": { "x": 0, "y": 0, "w": 4, "h": 4 } }), 400, "init_required"),
        (edit("mock/inpainting-image", &init, Some(&mask_img(32, 48, (0, 0, 4, 4))), json!({})), 400, "mask_size_mismatch"),
        (edit("mock/inpainting-image", &init, Some(&translucent), json!({})), 400, "mask_ambiguous"),
        (edit("mock/inpainting-image", &init, None, json!({ "region": { "x": 60, "y": 0, "w": 8, "h": 8 } })), 400, "region_out_of_bounds"),
        (edit("mock/region-image", &init_img(200, 200), None, json!({ "region": { "x": 10, "y": 10, "w": 20, "h": 20 } })), 422, "region_too_small"),
    ];
    for (body, status, code) in cases {
        let (s, resp) = post(&app, body).await;
        assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (status, Some(code)), "{resp}");
    }
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), 0, "nothing billed");
    assert_eq!(db.count_generations().await.unwrap(), 0);
}

async fn post_to(app: &axum::Router, at: &str, body: Value) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(Request::post(at).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// round 3 (found by the dashboard lane): the quote refuses the region the
/// generation refuses. A region with no area (w or h 0), one whose end runs
/// past any image, or one off the init image sent in the request was quoted
/// 200 by POST /v1/images/cost, then refused by the generation with 400
/// `region_out_of_bounds`. Both now refuse it at validation, in the same
/// words, before anything is quoted or billed. A region inside the init is
/// quoted; an `expand` that adds nothing was already refused by both.
#[tokio::test]
async fn the_quote_refuses_a_region_the_generation_refuses() {
    let (app, db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let region = |x: u32, y: u32, w: u32, h: u32| json!({ "region": { "x": x, "y": y, "w": w, "h": h } });
    let mut wrong = Vec::new();
    for extra in [region(0, 0, 0, 8), region(0, 0, 8, 0), region(60, 0, 8, 8), region(0, 44, 8, 8), region(u32::MAX - 2, 0, 8, 8)] {
        let body = edit("mock/inpainting-image", &init, None, extra.clone());
        let (cost, quoted) = post_to(&app, "/v1/images/cost", body.clone()).await;
        let (made, generated) = post_to(&app, "/v1/images/generations", body).await;
        let answer = |s: StatusCode, v: &Value| (s.as_u16(), v["error"]["code"].as_str().map(str::to_string), v["error"]["param"].as_str().map(str::to_string));
        let refused = (400, Some("region_out_of_bounds".to_string()), Some("region".to_string()));
        if answer(cost, &quoted) != refused || answer(made, &generated) != refused || quoted["error"]["message"] != generated["error"]["message"] {
            wrong.push(format!("{extra}: quoted {} {quoted}, generated {} {generated}", cost.as_u16(), made.as_u16()));
        }
    }
    assert!(wrong.is_empty(), "{} regions answered otherwise:\n{}", wrong.len(), wrong.join("\n"));
    let (s, resp) = post_to(&app, "/v1/images/cost", edit("mock/inpainting-image", &init, None, region(56, 40, 8, 8))).await;
    assert_eq!(s, StatusCode::OK, "a region inside the init: {resp}");
    let nothing = edit("mock/expand-image", &init, None, json!({ "expand": { "left": 0, "top": 0, "right": 0, "bottom": 0 } }));
    for at in ["/v1/images/cost", "/v1/images/generations"] {
        let (s, resp) = post_to(&app, at, nothing.clone()).await;
        assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (400, Some("param_out_of_range")), "an expand that adds nothing at {at}: {resp}");
    }
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), 0, "nothing billed");
    assert_eq!(db.count_generations().await.unwrap(), 0);
}

/// round 3: an outpaint row grows a canvas and nothing else (its `expand` is
/// `required`). A request without `expand` was quoted 200 by POST
/// /v1/images/cost, then refused by the adapter at the generation, after the
/// reservation. Both now refuse it at validation with `param_required`
/// (param `expand`); with `expand` it is quoted.
#[tokio::test]
async fn an_outpaint_without_expand_is_refused_by_the_quote_and_the_generation() {
    let (app, db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let body = edit("mock/expand-image", &init, None, json!({}));
    for at in ["/v1/images/cost", "/v1/images/generations"] {
        let (s, resp) = post_to(&app, at, body.clone()).await;
        assert_eq!(
            (s.as_u16(), resp["error"]["code"].as_str(), resp["error"]["param"].as_str()),
            (400, Some("param_required"), Some("expand")),
            "at {at}: {resp}"
        );
    }
    let grown = edit("mock/expand-image", &init, None, json!({ "expand": { "left": 8, "top": 0, "right": 0, "bottom": 0 } }));
    let (s, resp) = post_to(&app, "/v1/images/cost", grown).await;
    assert_eq!(s, StatusCode::OK, "with expand: {resp}");
    assert_eq!(db.get_request_logs(1, 100).await.unwrap().0.len(), 0, "nothing billed");
    assert_eq!(db.count_generations().await.unwrap(), 0);
}

#[tokio::test]
async fn the_inpainting_mock_fills_exactly_the_masked_area() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let (s, resp) = post(&app, edit("mock/inpainting-image", &init, Some(&mask_img(64, 48, (10, 5, 20, 7))), json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    assert_filled_exactly(&result_image(&resp), &init, |x, y| (10..30).contains(&x) && (5..12).contains(&y));
}

#[tokio::test]
async fn mask_grow_px_grows_the_edit_area() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let (s, resp) = post(&app, edit("mock/inpainting-image", &init, Some(&mask_img(64, 48, (10, 10, 4, 4))), json!({ "mask_grow_px": 2 }))).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    assert_filled_exactly(&result_image(&resp), &init, |x, y| (8..16).contains(&x) && (8..16).contains(&y));
}

#[tokio::test]
async fn a_region_on_a_mask_model_arrives_drawn_as_its_mask_and_overlaps_a_mask() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let (_, resp) = post(&app, edit("mock/inpainting-image", &init, None, json!({ "region": { "x": 3, "y": 4, "w": 5, "h": 6 } }))).await;
    assert_filled_exactly(&result_image(&resp), &init, |x, y| (3..8).contains(&x) && (4..10).contains(&y));
    let (_, resp) =
        post(&app, edit("mock/inpainting-image", &init, Some(&mask_img(64, 48, (0, 0, 6, 48))), json!({ "region": { "x": 3, "y": 4, "w": 5, "h": 6 } }))).await;
    assert_filled_exactly(&result_image(&resp), &init, |x, y| (3..6).contains(&x) && (4..10).contains(&y));
}

#[tokio::test]
async fn a_small_region_on_a_box_model_gets_its_minimum_window_and_its_exact_area() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let init = init_img(1024, 768);
    let (s, resp) = post(&app, edit("mock/region-image", &init, None, json!({ "region": { "x": 384, "y": 256, "w": 128, "h": 64 } }))).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    assert_eq!(
        litegen::providers::image::mock::last_region_window(),
        Some(litegen::types::Region { x: 320, y: 160, w: 256, h: 256 }),
        "the 256 px window, centred on the region"
    );
    assert_filled_exactly(&result_image(&resp), &init, |x, y| (384..512).contains(&x) && (256..320).contains(&y));
}

#[tokio::test]
async fn the_listing_says_how_each_model_edits_part_of_an_image() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let resp = app.clone().oneshot(Request::get("/v1/models?media_type=image").body(Body::empty()).unwrap()).await.unwrap();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    let list: Value = serde_json::from_slice(&bytes).unwrap();
    let caps = |id: &str| -> Value {
        list["data"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("{id} listed"))["capabilities"].clone()
    };
    let region = caps("mock/region-image");
    assert_eq!((region["supports_region_edit"].as_bool(), region["region_input"].as_str()), (Some(true), Some("box")), "{region}");
    assert_eq!((region["preserves_unmasked"].as_str(), region["mask_convention"].as_str()), (Some("exact"), Some("white_edits")), "{region}");
    let inpaint = caps("mock/inpainting-image");
    assert_eq!((inpaint["supports_inpainting"].as_bool(), inpaint["region_input"].as_str()), (Some(true), Some("mask")), "{inpaint}");
    // A caller always sends white-edits; OpenAI's own convention stays in the catalog row.
    let plain = caps("mock/image-gen");
    assert_eq!((plain["supports_region_edit"].as_bool(), plain.get("mask_convention")), (Some(false), None), "{plain}");
    // §2 rule 5: `mask_grow_px` is served as a flag wherever it is taken.
    assert_eq!(
        (region["supports_mask_grow"].as_bool(), inpaint["supports_mask_grow"].as_bool(), plain["supports_mask_grow"].as_bool()),
        (Some(true), Some(true), Some(false)),
    );
}

async fn get(app: &axum::Router, uri: &str) -> Value {
    let resp = app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "{uri}");
    serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap()).unwrap()
}

/// `POST /v1/images/cost`: validation only, no vendor is called.
async fn quote(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::post("/v1/images/cost").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// E11a: mask growth, kept pixels and their feather are litegen's own fields
/// on a model that edits part of an image, so `GET /v1/models/{id}` serves
/// them in `litegen_params` with the caps the validator keeps.
#[tokio::test]
async fn a_model_that_edits_part_of_an_image_serves_mask_growth_and_kept_pixels_with_their_caps() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let region = get(&app, "/v1/models/mock/region-image").await;
    let lp = &region["litegen_params"];
    let int = |f: &str| (lp[f]["kind"].as_str(), lp[f]["min"].as_i64(), lp[f]["max"].as_i64());
    assert_eq!(int("mask_grow_px"), (Some("int"), Some(0), Some(100)), "{region}");
    assert_eq!(int("feather_px"), (Some("int"), Some(0), Some(256)), "{region}");
    let keep = &lp["preserve_unmasked"];
    assert_eq!((keep["kind"].as_str(), keep["default"].as_bool()), (Some("bool"), Some(false)), "{region}");
    let plain = get(&app, "/v1/models/mock/image-gen").await;
    assert!(plain.get("litegen_params").is_none(), "{plain}");
    // The listing's flag and the served fields agree on every image model.
    let list = get(&app, "/v1/models?media_type=image").await;
    for m in list["data"].as_array().unwrap() {
        let id = m["id"].as_str().unwrap();
        let served = get(&app, &format!("/v1/models/{id}")).await;
        assert_eq!(served["litegen_params"].get("mask_grow_px").is_some(), m["capabilities"]["supports_mask_grow"] == true, "{id}: {served}");
    }
    // The served caps are the validator's.
    let body = |extra: Value| {
        let mut b = json!({ "model": "mock/region-image", "prompt": "make it glow", "reference_images": [
            { "type": "url", "value": "https://example.com/init.png", "role": "init" },
            { "type": "url", "value": "https://example.com/mask.png", "role": "mask" },
        ] });
        for (k, v) in extra.as_object().unwrap() {
            b[k] = v.clone();
        }
        b
    };
    let (grow, feather) = (int("mask_grow_px").2.unwrap(), int("feather_px").2.unwrap());
    for (at, over) in [
        (json!({ "mask_grow_px": grow }), json!({ "mask_grow_px": grow + 1 })),
        (json!({ "preserve_unmasked": true, "feather_px": feather }), json!({ "preserve_unmasked": true, "feather_px": feather + 1 })),
    ] {
        let (s, resp) = quote(&app, body(at.clone())).await;
        assert_eq!(s, StatusCode::OK, "{at}: {resp}");
        let (s, resp) = quote(&app, body(over.clone())).await;
        assert_eq!((s, resp["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("param_out_of_range")), "{over}: {resp}");
    }
}

// ─── OpenAI's own way to ask for an edit ─────────────────────────────────────

/// `POST /v1/images/edits` as OpenAI's SDKs send it: `(name, what it holds)`, a file where it is bytes.
enum Field<'a> {
    Text(&'a str),
    File(&'a [u8]),
}

fn openai_form(fields: &[(&str, Field)]) -> (String, Vec<u8>) {
    let mut body = Vec::new();
    for (name, field) in fields {
        body.extend_from_slice(format!("--formboundary7\r\nContent-Disposition: form-data; name=\"{name}\"").as_bytes());
        let data = match field {
            Field::Text(text) => text.as_bytes(),
            Field::File(file) => {
                body.extend_from_slice(b"; filename=\"a.png\"\r\nContent-Type: image/png");
                file
            }
        };
        body.extend_from_slice(b"\r\n\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--formboundary7--\r\n");
    ("multipart/form-data; boundary=formboundary7".to_string(), body)
}

async fn send_edit(app: &axum::Router, content_type: &str, body: Vec<u8>, headers: &[(&str, &str)]) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut req = Request::post("/v1/images/edits").header("content-type", content_type);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let resp = app.clone().oneshot(req.body(Body::from(body)).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn edit_as_openai(app: &axum::Router, fields: &[(&str, Field<'_>)]) -> (StatusCode, Value) {
    let (content_type, body) = openai_form(fields);
    let (status, _, answer) = send_edit(app, &content_type, body, &[]).await;
    (status, answer)
}

/// OpenAI's mask: transparent inside `(x, y, w, h)`, where the picture is to change, and opaque elsewhere.
fn openai_mask(w: u32, h: u32, r: (u32, u32, u32, u32)) -> RgbaImage {
    ImageBuffer::from_fn(w, h, |x, y| if x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3 { Rgba([9, 9, 9, 0]) } else { Rgba([255, 255, 255, 255]) })
}

/// Half of what apps do with OpenAI's image API is editing, and their client is pointed here. The mask marks what to
/// change by transparency there, and by white here.
#[tokio::test]
async fn an_edit_sent_as_openais_form_edits_the_transparent_part_of_its_mask() {
    let (app, db) = harness::app_with_mock_3d().await;
    let init = init_img(64, 48);
    let (picture, mask) = (png(&init), png(&openai_mask(64, 48, (8, 6, 20, 10))));
    let model = Field::Text("mock/inpainting-image");
    let fields = [
        ("model", model),
        ("prompt", Field::Text("make it glow")),
        ("n", Field::Text("1")),
        ("size", Field::Text("auto")),
        ("image", Field::File(&picture)),
        ("mask", Field::File(&mask)),
        ("response_format", Field::Text("b64_json")),
        ("metadata[project]", Field::Text("castle")),
    ];
    let (content_type, body) = openai_form(&fields);
    let keyed = [("idempotency-key", "edit-1"), ("x-litegen-end-user", "ada")];
    let (status, _, made) = send_edit(&app, &content_type, body.clone(), &keyed).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_filled_exactly(&result_image(&made), &init, |x, y| (8..28).contains(&x) && (6..16).contains(&y));
    assert_eq!(made["metadata"], json!({ "project": "castle" }), "an object, as a form has one");
    // The rest is an image request's like any other.
    let (status, headers, again) = send_edit(&app, &content_type, body, &keyed).await;
    assert_eq!((status, headers.get("idempotent-replayed").is_some(), &again["id"]), (StatusCode::OK, true, &made["id"]), "{again}");
    assert_eq!(db.count_generations().await.unwrap(), 1, "one edit, kept and billed once");
}

/// Several pictures come as `image[]`: the first is edited, and the others are what the model looks at.
#[tokio::test]
async fn the_first_of_several_pictures_is_the_one_edited() {
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    let answer = json!({ "created": 1, "data": [{ "b64_json": b64(&png(&init_img(8, 8))) }] });
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
    let dir = tempfile::tempdir().unwrap().keep();
    let base = format!("{}/v1/images/generations", server.uri());
    let (app, _db) = harness::app_with(&dir, move |cfg| {
        cfg.providers.insert("openai".to_string(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": base })).unwrap());
    })
    .await;
    let (first, second, third) = (png(&init_img(16, 16)), png(&init_img(17, 16)), png(&init_img(18, 16)));
    let shared = || {
        [
            ("model", Field::Text("openai/gpt-image-2.5-flare")),
            ("prompt", Field::Text("the same fox")),
            ("output_compression", Field::Text("80")),
            ("user", Field::Text("42")),
        ]
    };
    let mut fields = Vec::from([("image[]", Field::File(&first)), ("image[]", Field::File(&second)), ("image[]", Field::File(&third))]);
    fields.extend(shared());
    let (status, resp) = edit_as_openai(&app, &fields).await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    // By URL, which OpenAI's SDK sends as JSON.
    let images = [&first, &second, &third].map(|p| json!({ "image_url": format!("data:image/png;base64,{}", b64(p)) }));
    let by_url = json!({ "model": "openai/gpt-image-2.5-flare", "prompt": "the same fox", "output_compression": 80, "user": "42", "images": images });
    let (status, _, resp) = send_edit(&app, "application/json", by_url.to_string().into_bytes(), &[]).await;
    assert_eq!(status, StatusCode::OK, "{resp}");

    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 2);
    for request in &sent {
        let at = |needle: &[u8]| request.body.windows(needle.len()).position(|w| w == needle);
        let places = [&first, &second, &third].map(|p| at(p).unwrap_or_else(|| panic!("a picture is missing: {}", request.url)));
        assert!(request.url.path().ends_with("/edits") && places[0] < places[1] && places[1] < places[2], "{} {places:?}", request.url);
        for (name, value) in [("output_compression", "80"), ("user", "42")] {
            assert!(at(format!("name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes()).is_some(), "{name} goes on to the vendor");
        }
    }
}

/// What can't be an edit is refused before anything is billed, in words that fit what was sent.
#[tokio::test]
async fn an_openai_edit_that_cannot_be_one_says_why() {
    let (app, db) = harness::app_with_mock_3d().await;
    let (picture, opaque) = (png(&init_img(64, 48)), png(&mask_img(64, 48, (0, 0, 8, 8))));
    let model = || ("model", Field::Text("mock/inpainting-image"));
    let prompt = || ("prompt", Field::Text("make it glow"));
    for (fields, status, code, says) in [
        // White on black, as litegen's own route takes it.
        (vec![model(), prompt(), ("image", Field::File(&picture)), ("mask", Field::File(&opaque))], 400, "mask_ambiguous", "transparent"),
        (vec![model(), prompt()], 400, "init_required", "`image`"),
        (vec![model(), prompt(), ("image", Field::File(&picture)), ("n", Field::Text("2"))], 400, "param_out_of_range", "n 2"),
        (vec![model(), prompt(), ("image", Field::File(&picture)), ("n", Field::Text("two"))], 400, "malformed_request", "n"),
        (vec![prompt(), ("image", Field::File(&picture))], 400, "malformed_request", "model"),
        (vec![("model", Field::Text("mock/visual-image-gen")), prompt(), ("image", Field::File(&picture))], 400, "ref_role_unknown", "mock/visual-image-gen"),
    ] {
        let (s, resp) = edit_as_openai(&app, &fields).await;
        assert_eq!((s.as_u16(), resp["error"]["code"].as_str()), (status, Some(code)), "{resp}");
        assert!(resp["error"]["message"].as_str().unwrap().contains(says), "{code}: {resp}");
    }
    assert_eq!(db.count_generations().await.unwrap(), 0);
}
