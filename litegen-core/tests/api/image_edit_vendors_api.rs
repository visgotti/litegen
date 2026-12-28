//! Partial image edits reaching real vendors' wire formats (PixelGenie 3D doc
//! §4): one white-edits mask, converted to each vendor's own convention, and a
//! region sent as each vendor's own box. The app runs with OpenAI, BFL,
//! Google, Ideogram and fal pointed at a local stand-in that records what
//! arrives.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use image::{ImageBuffer, Rgba, RgbaImage};
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::harness;

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn init_png(w: u32, h: u32) -> Vec<u8> {
    png(&ImageBuffer::from_fn(w, h, |x, y| Rgba([(x % 256) as u8, (y % 256) as u8, 9, 255])))
}

/// A white-edits mask: white inside `(x, y, w, h)`.
fn mask_png(w: u32, h: u32, r: (u32, u32, u32, u32)) -> Vec<u8> {
    png(&ImageBuffer::from_fn(
        w,
        h,
        |x, y| {
            if x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 255])
            }
        },
    ))
}

/// The bytes of one part of a multipart body.
fn part(body: &[u8], name: &str) -> Option<Vec<u8>> {
    let marker = format!("name=\"{name}\"");
    let start = body.windows(marker.len()).position(|w| w == marker.as_bytes())?;
    let rest = &body[start..];
    let data_at = rest.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let data = &rest[data_at..];
    let end = data.windows(4).position(|w| w == b"\r\n--")?;
    Some(data[..end].to_vec())
}

fn text_part(body: &[u8], name: &str) -> Option<String> {
    part(body, name).map(|b| String::from_utf8_lossy(&b).into_owned())
}

async fn app_with_vendors(server: &MockServer) -> axum::Router {
    let dir = tempfile::tempdir().unwrap().keep();
    let uri = server.uri();
    let (app, _db) = harness::app_with(&dir, move |cfg| {
        for (name, base) in
            [("openai", format!("{uri}/v1/images/generations")), ("bfl", uri.clone()), ("google", uri.clone()), ("ideogram", uri.clone()), ("fal", uri.clone())]
        {
            cfg.providers.insert(name.to_string(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": base })).unwrap());
        }
    })
    .await;
    app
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

fn edit_body(model: &str, init: &[u8], mask: Option<&[u8]>, extra: Value) -> Value {
    let mut refs = vec![json!({ "type": "base64", "value": b64(init), "role": "init" })];
    if let Some(m) = mask {
        refs.push(json!({ "type": "base64", "value": b64(m), "role": "mask" }));
    }
    let mut body = json!({ "model": model, "prompt": "make the visor glow cyan", "reference_images": refs, "response_format": "b64_json" });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    body
}

async fn sent_to(server: &MockServer, at: &str) -> Vec<u8> {
    let reqs: Vec<_> = server.received_requests().await.unwrap().into_iter().filter(|r| r.url.path() == at).collect();
    assert_eq!(reqs.len(), 1, "one call to {at}");
    reqs[0].body.clone()
}

#[tokio::test]
async fn openai_receives_the_mask_transparent_where_the_caller_painted_white() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/images/edits"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "b64_json": b64(&init_png(32, 32)) }] })))
        .mount(&server)
        .await;
    let app = app_with_vendors(&server).await;
    let (s, resp) = post(&app, edit_body("openai/gpt-image-2", &init_png(32, 32), Some(&mask_png(32, 32, (4, 4, 8, 8))), json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    let body = sent_to(&server, "/v1/images/edits").await;
    let mask = image::load_from_memory(&part(&body, "mask").expect("a mask part")).unwrap().to_rgba8();
    assert_eq!(mask.dimensions(), (32, 32));
    for (x, y, p) in mask.enumerate_pixels() {
        let inside = (4..12).contains(&x) && (4..12).contains(&y);
        assert_eq!(p[3], if inside { 0 } else { 255 }, "alpha at {x},{y}");
    }
}

/// An image out of a JSON body, sent as base64 or as a data URI.
fn json_image(v: &Value) -> RgbaImage {
    let sent = v.as_str().unwrap_or_else(|| panic!("no image: {v}"));
    let data = sent.split_once(";base64,").map_or(sent, |(_, data)| data);
    image::load_from_memory(&base64::engine::general_purpose::STANDARD.decode(data).unwrap()).unwrap().to_rgba8()
}

/// FLUX 3.1 Image's `mask`: "white may change, black is kept", beside the
/// image it edits, "the first of `images`". A region is drawn as that mask.
/// @see <https://docs.bfl.ml/api-reference/utility/generate-an-image-with-flux-3-1.md> (2026-12-23)
#[tokio::test]
async fn bfl_receives_a_white_mask_as_sent_and_a_region_drawn_as_one() {
    for by_region in [false, true] {
        let server = MockServer::start().await;
        // What BFL is sent is all that matters: it takes no job.
        Mock::given(method("POST"))
            .and(path("/v1/flux-3.1-image"))
            .respond_with(ResponseTemplate::new(422).set_body_json(json!({ "detail": "stop" })))
            .mount(&server)
            .await;
        let app = app_with_vendors(&server).await;
        let init = init_png(32, 32);
        let body = if by_region {
            edit_body("bfl/flux-3.1-image", &init, None, json!({ "region": { "x": 4, "y": 4, "w": 8, "h": 8 } }))
        } else {
            edit_body("bfl/flux-3.1-image", &init, Some(&mask_png(32, 32, (4, 4, 8, 8))), json!({}))
        };
        let _ = post(&app, body).await;
        let sent: Value = serde_json::from_slice(&sent_to(&server, "/v1/flux-3.1-image").await).unwrap();
        let mask = json_image(&sent["mask"]);
        assert_eq!(mask.dimensions(), (32, 32));
        for (x, y, p) in mask.enumerate_pixels() {
            let inside = (4..12).contains(&x) && (4..12).contains(&y);
            assert_eq!(p[0] >= 128, inside, "white edits at {x},{y} (region: {by_region})");
        }
        assert_eq!(sent["images"].as_array().map(Vec::len), Some(1), "the mask is not one of the images: {sent}");
        assert_eq!(json_image(&sent["images"][0]), image::load_from_memory(&init).unwrap().to_rgba8());
        assert_eq!(sent["prompt"], "make the visor glow cyan");
    }
}

/// Gemini Nano Banana 3's hard mask, "White pixels (> 127) are editable": a PNG
/// marked `MASK` beside the `BASE_IMAGE` it edits. A region is drawn as that
/// mask. This would catch a mask left out, inverted, mislabelled or sent as one
/// more reference, each of which Google would still answer with an image.
/// @see <https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing> (2026-12-23)
#[tokio::test]
async fn google_receives_a_white_mask_as_sent_and_a_region_drawn_as_one() {
    const AT: &str = "/models/gemini-nano-banana-3:generateContent";
    for by_region in [false, true] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(AT))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "candidates": [{ "content": { "parts": [
                { "inlineData": { "mimeType": "image/png", "data": b64(&init_png(32, 32)) } }
            ] } }] })))
            .mount(&server)
            .await;
        let app = app_with_vendors(&server).await;
        let init = init_png(32, 32);
        let body = if by_region {
            edit_body("google/gemini-nano-banana-3", &init, None, json!({ "region": { "x": 4, "y": 4, "w": 8, "h": 8 } }))
        } else {
            edit_body("google/gemini-nano-banana-3", &init, Some(&mask_png(32, 32, (4, 4, 8, 8))), json!({}))
        };
        let (s, resp) = post(&app, body).await;
        assert_eq!(s, StatusCode::OK, "{resp}");
        let sent: Value = serde_json::from_slice(&sent_to(&server, AT).await).unwrap();
        let images: Vec<&Value> = sent["contents"][0]["parts"].as_array().unwrap().iter().filter(|p| p["inlineData"].is_object()).collect();
        assert_eq!(images.len(), 2, "the image and its mask: {sent}");
        let named = |kind: &str| images.iter().find(|p| p["imageMetadata"]["referenceType"] == kind).unwrap_or_else(|| panic!("no {kind}: {sent}"));
        assert_eq!(json_image(&named("BASE_IMAGE")["inlineData"]["data"]), image::load_from_memory(&init).unwrap().to_rgba8());
        assert_eq!(named("MASK")["inlineData"]["mimeType"], "image/png");
        let mask = json_image(&named("MASK")["inlineData"]["data"]);
        assert_eq!(mask.dimensions(), (32, 32));
        for (x, y, p) in mask.enumerate_pixels() {
            let inside = (4..12).contains(&x) && (4..12).contains(&y);
            assert_eq!(p[0] >= 128, inside, "white edits at {x},{y} (region: {by_region})");
        }
    }
}

/// FLUX erase on fal, answering with the image inline. It grows masks itself:
/// `dilate_pixels`, "Number of pixels to expand the mask edges by" (0 to 100,
/// "default": 10), beside a mask where "white (255) marks pixels to erase".
/// @see <https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=fal-ai/flux-pro/v1/erase> (2026-12-23)
async fn mount_fal_erase(server: &MockServer) {
    let made = format!("data:image/png;base64,{}", b64(&init_png(32, 32)));
    Mock::given(method("POST"))
        .and(path("/fal-ai/flux-pro/v1/erase"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "images": [{ "url": made, "content_type": "image/png" }] })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn fal_erase_receives_the_white_mask_as_sent_and_an_explicit_growth() {
    let server = MockServer::start().await;
    mount_fal_erase(&server).await;
    let app = app_with_vendors(&server).await;
    let sent_mask = mask_png(32, 32, (4, 4, 8, 8));
    // Erase takes no prompt.
    let (s, resp) = post(&app, edit_body("fal/flux-pro-erase", &init_png(32, 32), Some(&sent_mask), json!({ "prompt": "" }))).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    let body: Value = serde_json::from_slice(&sent_to(&server, "/fal-ai/flux-pro/v1/erase").await).unwrap();
    assert_eq!(body["dilate_pixels"], 0, "explicit: fal's default is 10");
    for (x, y, p) in json_image(&body["mask_url"]).enumerate_pixels() {
        let inside = (4..12).contains(&x) && (4..12).contains(&y);
        assert_eq!(p[0] >= 128, inside, "white edits at {x},{y}");
    }
    assert_eq!(json_image(&body["image_url"]).dimensions(), (32, 32));
    assert!(body.get("prompt").is_none(), "{body}");
}

/// fal fetches its images itself, but for a partial edit litegen reads them as well. A link of its own to a picture on
/// this computer is refused with the way to name that picture, before fal is asked.
#[tokio::test]
async fn a_partial_edit_of_a_picture_of_litegens_own_is_told_how_to_name_it() {
    let server = MockServer::start().await;
    mount_fal_erase(&server).await;
    let app = app_with_vendors(&server).await;
    let (_, picture) = post(&app, json!({ "model": "mock/image-gen", "prompt": "a knight" })).await;
    let mut edit = edit_body("fal/flux-pro-erase", &[], Some(&mask_png(32, 32, (4, 4, 8, 8))), json!({ "prompt": "" }));
    edit["reference_images"][0] = json!({ "type": "url", "value": picture["data"][0]["url"], "role": "init" });
    let (status, refused) = post(&app, edit).await;
    let error = &refused["error"];
    assert_eq!((status, &error["code"], &error["param"]), (StatusCode::BAD_REQUEST, &json!("image_unreadable"), &json!("reference_images")), "{refused}");
    let way = format!("{{\"type\": \"generation\", \"value\": {}}}", picture["id"]);
    assert!(error["message"].as_str().is_some_and(|said| said.contains(&way)), "{refused}");
    assert!(server.received_requests().await.unwrap().is_empty(), "fal wasn't asked");
}

#[tokio::test]
async fn fal_erase_grows_its_own_mask_when_asked() {
    let server = MockServer::start().await;
    mount_fal_erase(&server).await;
    let app = app_with_vendors(&server).await;
    let (s, resp) =
        post(&app, edit_body("fal/flux-pro-erase", &init_png(32, 32), Some(&mask_png(32, 32, (4, 4, 8, 8))), json!({ "prompt": "", "mask_grow_px": 6 }))).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    let body: Value = serde_json::from_slice(&sent_to(&server, "/fal-ai/flux-pro/v1/erase").await).unwrap();
    assert_eq!(body["dilate_pixels"], 6);
    assert!(json_image(&body["mask_url"]).get_pixel(2, 4)[0] < 128, "litegen did not grow it too");
}

async fn mount_ideogram(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v2/image/precise-edit/ideogram-4-5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "generation_kind": "sampling",
            "generation_id": "g-1",
            "data": [{ "url": format!("{}/out.png", server.uri()), "seed": 7, "is_image_safe": true, "resolution": "1024x768" }],
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/out.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(init_png(1024, 768)).insert_header("content-type", "image/png"))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_region_reaches_ideogram_as_its_exact_context_window() {
    let server = MockServer::start().await;
    mount_ideogram(&server).await;
    let app = app_with_vendors(&server).await;
    let (s, resp) = post(
        &app,
        edit_body("ideogram/ideogram-4-5-precise-edit", &init_png(1024, 768), None, json!({ "region": { "x": 384, "y": 256, "w": 300, "h": 260 } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    let body = sent_to(&server, "/v2/image/precise-edit/ideogram-4-5").await;
    assert_eq!(text_part(&body, "context_window").as_deref(), Some("256,384,516,684"), "y_min,x_min,y_max,x_max, ends exclusive");
    assert!(part(&body, "mask").is_none(), "the box says it all");
    assert_eq!(text_part(&body, "prompt").as_deref(), Some("make the visor glow cyan"));
}

#[tokio::test]
async fn a_small_region_reaches_ideogram_as_a_256_window_and_its_exact_area_in_black() {
    let server = MockServer::start().await;
    mount_ideogram(&server).await;
    let app = app_with_vendors(&server).await;
    let (s, resp) =
        post(&app, edit_body("ideogram/ideogram-4-5-precise-edit", &init_png(1024, 768), None, json!({ "region": { "x": 384, "y": 256, "w": 128, "h": 64 } })))
            .await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    let body = sent_to(&server, "/v2/image/precise-edit/ideogram-4-5").await;
    assert_eq!(text_part(&body, "context_window").as_deref(), Some("160,320,416,576"));
    let mask = image::load_from_memory(&part(&body, "mask").expect("the exact area")).unwrap().to_luma8();
    for (x, y) in [(384, 256), (511, 319)] {
        assert!(mask.get_pixel(x, y)[0] < 128, "black edits at {x},{y}");
    }
    for (x, y) in [(383, 256), (512, 300), (400, 320)] {
        assert!(mask.get_pixel(x, y)[0] >= 128, "white keeps at {x},{y}");
    }
}
