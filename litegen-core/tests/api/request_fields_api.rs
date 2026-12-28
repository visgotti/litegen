//! Fields a request has no name for (E2): refused with `param_unsupported`
//! when `strict` (the default), and dropped and named in
//! `X-Litegen-Dropped-Params` when `strict: false`, on every generation and
//! quote route, at the top level and inside the request's objects (N6). A
//! field the model passes through (its `extra_allowlist`) is forwarded as if
//! sent in `extra`, which keeps an OpenAI SDK's `user` working. And every
//! 2xx that can drop something says what it dropped (N1). All of these used
//! to be ignored, `strict: true` included.

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use base64::Engine;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::harness;

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn post(app: &axum::Router, at: &str, body: Value) -> (StatusCode, HeaderMap, Value) {
    call(app, Request::post(at).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await
}

/// The dropped-params header. It must be visible ASCII: the MCP note and the
/// SDKs read it with `to_str()`.
fn dropped(headers: &HeaderMap) -> Option<String> {
    headers.get("x-litegen-dropped-params").map(|v| v.to_str().expect("visible ASCII").to_string())
}

/// `(code, param)` of an error answer.
fn refusal(resp: &Value) -> (Option<&str>, Option<&str>) {
    (resp["error"]["code"].as_str(), resp["error"]["param"].as_str())
}

/// Each route, a model it serves, and a field its request has no name for.
fn routes() -> Vec<(&'static str, &'static str, &'static str, Value)> {
    vec![
        ("/v1/images/generations", "mock/image-gen", "colour", json!("red")),
        ("/v1/images/cost", "mock/image-gen", "colour", json!("red")),
        ("/v1/videos/generations", "mock/video-gen", "duration", json!(10)),
        ("/v1/videos/cost", "mock/video-gen", "duration", json!(10)),
        ("/v1/models3d/generations", "mock/mesh-3d", "texture_quality", json!("high")),
        ("/v1/models3d/cost", "mock/mesh-3d", "texture_quality", json!("high")),
    ]
}

#[tokio::test]
async fn an_unknown_field_is_refused_in_strict_mode_on_every_route() {
    let (app, _db) = harness::app_with_mock_3d().await;
    for (at, model, field, value) in routes() {
        let mut body = json!({ "model": model, "prompt": "a red cube" });
        body[field] = value;
        let (s, _, resp) = post(&app, at, body).await;
        assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("param_unsupported"), Some(field))), "{at}: {resp}");
    }
}

#[tokio::test]
async fn an_unknown_field_is_dropped_and_named_in_lax_mode_on_every_route() {
    let (app, _db) = harness::app_with_mock_3d().await;
    for (at, model, field, value) in routes() {
        let mut body = json!({ "model": model, "prompt": "a red cube", "strict": false });
        body[field] = value;
        let (s, h, resp) = post(&app, at, body).await;
        assert_eq!(s, StatusCode::OK, "{at}: {resp}");
        assert_eq!(dropped(&h).as_deref(), Some(field), "{at}: {resp}");
    }
}

/// An image field on a video request is no video field: refused, naming the
/// first in key order and both in the message, which says whose they are.
#[tokio::test]
async fn another_familys_field_is_unknown_here() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let body = json!({ "model": "mock/video-gen", "prompt": "a red cube", "size": "1024x1024", "quality": "hd", "strict": true });
    let (s, _, resp) = post(&app, "/v1/videos/generations", body).await;
    assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("param_unsupported"), Some("quality"))), "{resp}");
    let message = resp["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("`quality`") && message.contains("`size`") && message.contains("an image request field"), "{message}");
}

/// A field sent as `null` asks for nothing, known or not, so a client that
/// writes out its unset optional fields keeps working. (Green before E2 too;
/// it guards the null rule.)
#[tokio::test]
async fn a_field_sent_as_null_asks_for_nothing() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let body = json!({ "model": "mock/video-gen", "prompt": "a red cube", "duration_seconds": null, "aspect_ratio": null, "duration": null });
    let (s, h, resp) = post(&app, "/v1/videos/generations", body).await;
    assert_eq!((s, dropped(&h)), (StatusCode::OK, None), "{resp}");
}

/// A model of another family is the mistake to report, before any field.
/// (Green before E2 too; it guards the order.)
#[tokio::test]
async fn the_wrong_family_is_still_reported_first() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (s, _, resp) = post(&app, "/v1/videos/generations", json!({ "model": "mock/image-gen", "prompt": "a red cube", "colour": "red" })).await;
    assert_eq!((s, refusal(&resp).0), (StatusCode::BAD_REQUEST, Some("model_media_type_mismatch")), "{resp}");
}

#[tokio::test]
async fn a_multipart_request_part_is_checked_too() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let part = json!({ "model": "mock/video-gen", "prompt": "a red cube", "duration": 10 });
    let body = format!("--XBOUNDARY\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{part}\r\n--XBOUNDARY--\r\n");
    let req = Request::post("/v1/videos/generations").header("content-type", "multipart/form-data; boundary=XBOUNDARY").body(Body::from(body)).unwrap();
    let (s, _, resp) = call(&app, req).await;
    assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("param_unsupported"), Some("duration"))), "{resp}");
}

/// A quoted boundary is legal, and what .NET's client sends.
#[tokio::test]
async fn a_multipart_boundary_may_be_quoted() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let part = json!({ "model": "mock/image-gen", "prompt": "a red cube" });
    for content_type in ["multipart/form-data; boundary=\"XBOUNDARY\"", "Multipart/Form-Data; charset=utf-8; Boundary=XBOUNDARY"] {
        let body =
            format!("--XBOUNDARY\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{part}\r\n--XBOUNDARY--\r\n");
        let req = Request::post("/v1/images/cost").header("content-type", content_type).body(Body::from(body)).unwrap();
        let (s, _, resp) = call(&app, req).await;
        assert_eq!(s, StatusCode::OK, "{content_type}: {resp}");
    }
}

/// A boundary with a character such as `=` in it has to be quoted. Clients
/// send it bare all the same, and the version before took it.
#[tokio::test]
async fn a_boundary_left_unquoted_is_taken_as_it_stands() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let part = json!({ "model": "mock/image-gen", "prompt": "a red cube" });
    let body =
        format!("--===17660===\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{part}\r\n--===17660===--\r\n");
    for content_type in ["multipart/form-data; boundary====17660===", "multipart/form-data; Boundary====17660=== ; charset=utf-8"] {
        let req = Request::post("/v1/images/cost").header("content-type", content_type).body(Body::from(body.clone())).unwrap();
        let (s, _, resp) = call(&app, req).await;
        assert_eq!(s, StatusCode::OK, "{content_type}: {resp}");
    }
}

/// A body of many small values costs a hundred times its size in
/// memory once parsed, so it is refused before anything is built from it. It
/// is under 200 KiB here: the limit is on values, not bytes.
#[tokio::test]
async fn a_body_of_too_many_values_is_refused() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let many = format!("{{\"model\":\"mock/image-gen\",\"prompt\":\"a red cube\",\"extra\":{{\"x\":[{}0]}}}}", "0,".repeat(60_000));
    for route in ["/v1/images/cost", "/v1/images/generations", "/v1/videos/cost", "/v1/models3d/cost", "/v1/images/segmentations"] {
        let req = Request::post(route).header("content-type", "application/json").body(Body::from(many.clone())).unwrap();
        let (s, _, resp) = call(&app, req).await;
        assert_eq!((s, refusal(&resp).0), (StatusCode::PAYLOAD_TOO_LARGE, Some("too_many_values")), "{route}: {resp}");
    }
    // Commas and brackets inside a string are no values.
    let long = json!({ "model": "mock/image-gen", "prompt": "[,{,".repeat(30_000) }).to_string();
    let req = Request::post("/v1/images/cost").header("content-type", "application/json").body(Body::from(long)).unwrap();
    let (s, _, resp) = call(&app, req).await;
    assert_ne!(refusal(&resp).0, Some("too_many_values"), "{s}: {resp}");
}

/// Postgres can't store U+0000, and one kept in `metadata` made an
/// org's log filters answer 500 from then on. It is refused wherever it
/// sits, by the field that holds it.
#[tokio::test]
async fn a_nul_character_is_refused_by_the_field_that_holds_it() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let body = |more: serde_json::Value| {
        let mut body = json!({ "model": "mock/image-gen", "prompt": "a red cube" });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    };
    for (more, field) in [
        (json!({ "prompt": "a red\u{0} cube" }), "prompt"),
        (json!({ "metadata": { "job": "a\u{0}" } }), "metadata.job"),
        (json!({ "metadata": { "a\u{0}": "b" } }), "metadata"),
        (json!({ "extra": { "list": ["fine", "a\u{0}"] } }), "extra.list[1]"),
        (json!({ "strict": false, "never heard of": "a\u{0}" }), "never heard of"),
    ] {
        let (s, _, resp) = post(&app, "/v1/images/generations", body(more)).await;
        assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("nul_character"), Some(field))), "{field}: {resp}");
    }
    let (s, _, resp) = post(&app, "/v1/images/cost", body(json!({ "prompt": "a backslash and u0000: \\u0000" }))).await;
    assert_eq!(s, StatusCode::OK, "the six characters are no NUL: {resp}");
}

/// A U+0000 is looked for in time that grows with the body, however
/// long the names are that lead to it, and refused by its path, with a long
/// name cut to 64 characters, as an unknown field's is.
#[tokio::test]
async fn a_nul_character_is_found_and_named_whatever_the_length_of_a_name() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let mut list = vec![json!(0); 10_000];
    list.push(json!("a\u{0}"));
    let body = json!({ "model": "mock/image-gen", "prompt": "a red cube", "metadata": { ("n".repeat(8 * 1024 * 1024)): list } });
    let started = std::time::Instant::now();
    let (s, _, resp) = post(&app, "/v1/images/cost", body).await;
    let took = started.elapsed();
    let (code, param) = refusal(&resp);
    assert_eq!((s, code), (StatusCode::BAD_REQUEST, Some("nul_character")));
    let (param, message) = (param.unwrap_or_default(), resp["error"]["message"].as_str().unwrap_or_default());
    assert!(took < std::time::Duration::from_secs(4) && message.len() < 300, "refused after {took:?}, in a message of {} bytes", message.len());
    assert_eq!(param, format!("metadata.{}...[10000]", "n".repeat(64)));
    assert!(message.starts_with(param), "{message}");
}

/// A 4×4 PNG, base64: a reference image that needs no network.
fn png() -> String {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out)
}

/// Unknown keys inside the request's objects (N6) are named by their path.
#[tokio::test]
async fn an_unknown_key_inside_a_requests_object_is_named_by_its_path() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let refs = json!([{ "type": "base64", "value": png(), "role": "first_frame", "weight": 2 }]);
    let (s, _, resp) = post(&app, "/v1/videos/generations", json!({ "model": "mock/video-gen", "prompt": "a red cube", "reference_images": refs })).await;
    assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("param_unsupported"), Some("reference_images[0].weight"))), "{resp}");
    let lax = json!({ "model": "mock/video-gen", "prompt": "a red cube", "reference_images": refs, "strict": false });
    let (s, h, resp) = post(&app, "/v1/videos/cost", lax).await;
    assert_eq!((s, dropped(&h).as_deref()), (StatusCode::OK, Some("reference_images[0].weight")), "{resp}");
}

/// A quote drops what the generation would, and says so (N1): the three
/// `/cost` routes never sent the header.
#[tokio::test]
async fn the_cost_routes_report_what_they_dropped() {
    let (app, _db) = harness::app_with_mock_3d().await;
    for (at, model, param, value) in [
        ("/v1/videos/cost", "mock/priced-video", "fps", json!(24)),
        ("/v1/images/cost", "mock/image-gen", "guidance_scale", json!(7.5)),
        ("/v1/models3d/cost", "mock/mesh-3d", "rig", json!(true)),
    ] {
        let mut body = json!({ "model": model, "prompt": "a red cube", "strict": false });
        body[param] = value;
        let (s, h, resp) = post(&app, at, body).await;
        assert_eq!(s, StatusCode::OK, "{at}: {resp}");
        assert_eq!(dropped(&h).as_deref(), Some(param), "{at}: {resp}");
    }
}

/// An image answered 202 (`Prefer: respond-async`) says what it dropped,
/// as its 200 does (N1).
#[tokio::test]
async fn an_image_answered_202_reports_what_it_dropped() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let body = json!({ "model": "mock/priced-image", "prompt": "a lighthouse job_ms=150", "strict": false, "style": "noir" });
    let req = Request::post("/v1/images/generations")
        .header("content-type", "application/json")
        .header("prefer", "respond-async")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (s, h, resp) = call(&app, req).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{resp}");
    assert_eq!(dropped(&h).as_deref(), Some("style"), "{resp}");
}

/// The `curl` examples of the README and of the guides to the API with a JSON
/// body (`-d '…'`): `(page, path, body)`.
fn documented_examples() -> Vec<(&'static str, String, Value)> {
    let mut out = Vec::new();
    for page in ["README.md", "docs/api.md", "docs/3d.md"] {
        let text = std::fs::read_to_string(format!("{}/../{page}", env!("CARGO_MANIFEST_DIR"))).unwrap_or_else(|e| panic!("{page}: {e}"));
        for command in text.split("curl ").skip(1) {
            let command = command.split("```").next().unwrap_or_default();
            let (Some((_, address)), Some((_, body))) = (command.split_once("http://localhost:4000"), command.split_once("-d '")) else { continue };
            let route = address.split_whitespace().next().unwrap_or_default().to_string();
            let body = body.split('\'').next().unwrap_or_default();
            let json = serde_json::from_str(body).unwrap_or_else(|e| panic!("{page}: the body for {route} is no JSON ({e}): {body}"));
            out.push((page, route, json));
        }
    }
    out
}

/// The generation examples of the documents are requests litegen takes (N4).
/// Each is quoted on its family's `/cost` route, which checks a body as the
/// generation does and calls no vendor. The first example used to send
/// gpt-image-2 `quality: hd`, a value it does not take (400
/// `param_enum_mismatch`). Segmentation, which has no quote route and whose
/// example carries a placeholder image, is left out.
#[tokio::test]
async fn the_documented_example_requests_are_valid() {
    let dir = tempfile::tempdir().unwrap().keep();
    let (app, _db) = harness::app_with(&dir, |cfg| {
        for vendor in ["openai", "runway"] {
            cfg.providers.insert(vendor.to_string(), serde_json::from_value(json!({ "enabled": true, "api_key": "not-a-real-key" })).unwrap());
        }
    })
    .await;
    let mut quoted = std::collections::BTreeMap::new();
    for (page, route, body) in documented_examples() {
        if !route.ends_with("/generations") && !route.ends_with("/cost") {
            continue;
        }
        let quote = route.replace("/generations", "/cost");
        let (s, h, resp) = post(&app, &quote, body.clone()).await;
        assert_eq!((s, dropped(&h)), (StatusCode::OK, None), "{page}, the example for {route} ({quote}): {body}: {resp}");
        *quoted.entry(page).or_insert(0) += 1;
    }
    assert!(quoted.len() == 3 && quoted["docs/api.md"] >= 4, "each page has examples: {quoted:?}");
}

/// Passthrough review #6: a field the model passes through, sent at the top
/// level with a value its type refuses, is refused under the name the caller
/// sent (`moderation`), in both modes. It was named `extra.moderation`, a
/// field the caller never sent. Sent inside `extra`, it is `extra.moderation`.
#[tokio::test]
async fn a_top_level_field_is_refused_under_its_own_name() {
    let (app, _db) = harness::app_with_mock_3d().await;
    for strict in [true, false] {
        let body = json!({ "model": "openai/gpt-image-2", "prompt": "a red cube", "moderation": "strict", "strict": strict });
        let (s, _, resp) = post(&app, "/v1/images/cost", body).await;
        assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("param_enum_mismatch"), Some("moderation"))), "strict={strict}: {resp}");
        assert!(!resp["error"]["message"].as_str().unwrap_or_default().contains("extra.moderation"), "strict={strict}: {resp}");
    }
    let body = json!({ "model": "openai/gpt-image-2", "prompt": "a red cube", "extra": { "moderation": "strict" } });
    let (s, _, resp) = post(&app, "/v1/images/cost", body).await;
    assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("param_enum_mismatch"), Some("extra.moderation"))), "{resp}");
}

/// The OpenAI SDK sends `user` and `moderation` at the top level. On a row
/// that passes them through (`extra_allowlist`), they reach the vendor as if
/// sent in `extra`, under the default `strict`, instead of being dropped
/// unseen (E2 ruling a).
#[tokio::test]
async fn a_field_the_model_passes_through_reaches_the_vendor_from_the_top_level() {
    let server = MockServer::start().await;
    let image = base64::engine::general_purpose::STANDARD.encode(b"fake-png-bytes");
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": image }] })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap().keep();
    let base = format!("{}/v1/images/generations", server.uri());
    let (app, _db) = harness::app_with(&dir, move |cfg| {
        cfg.providers.insert("openai".to_string(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": base })).unwrap());
    })
    .await;
    let body = json!({ "model": "openai/gpt-image-2", "prompt": "a red cube", "response_format": "b64_json", "user": "u1", "moderation": "low" });
    let (s, h, resp) = post(&app, "/v1/images/generations", body).await;
    assert_eq!((s, dropped(&h)), (StatusCode::OK, None), "{resp}");
    let sent: Vec<Value> = server.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice(&r.body).unwrap()).collect();
    assert_eq!(sent.len(), 1, "one vendor call");
    assert_eq!((sent[0]["user"].as_str(), sent[0]["moderation"].as_str()), (Some("u1"), Some("low")), "{}", sent[0]);
}

// ─── A value serde can't read names its field (round 3, 2026-11-15) ──────────

/// `(code, param, message)` of a refusal to a body sent as is.
async fn refused_raw(app: &axum::Router, at: &str, body: &str) -> (StatusCode, Option<String>, Option<String>, String) {
    let (status, _, resp) = call(app, Request::post(at).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()).await;
    let text = |k: &str| resp["error"][k].as_str().map(str::to_string);
    (status, text("code"), text("param"), text("message").unwrap_or_default())
}

/// A value serde can't read is a 400 `malformed_request` that names its
/// field by its path on the wire, in `param` and at the head of the message:
/// a field of the request's own (`feather_px`), one of the fields every
/// generation request shares (`n`, read through a flattened part), and one
/// inside an array's object (`reference_images[0].time_s`). It named none:
/// `param: null` and a bare "invalid value: integer `-8`, expected u32".
#[tokio::test]
async fn a_value_serde_cannot_read_is_refused_naming_its_field() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let image = |field: &str, value: Value| {
        let mut body = json!({ "model": "mock/image-gen", "prompt": "a red cube" });
        body[field] = value;
        body.to_string()
    };
    let reference = json!([{ "type": "url", "value": "https://example.com/a.png", "time_s": "soon" }]);
    let cases = [
        ("feather_px", image("feather_px", json!(-8)), "invalid value: integer `-8`, expected u32"),
        ("n", image("n", json!(-8)), "invalid value: integer `-8`, expected u32"),
        ("reference_images[0].time_s", image("reference_images", reference), "invalid type: string \"soon\", expected f64"),
    ];
    for at in ["/v1/images/generations", "/v1/images/cost"] {
        for (field, body, why) in &cases {
            let (status, code, param, message) = refused_raw(&app, at, body).await;
            assert_eq!(
                (status, code.as_deref(), param.as_deref()),
                (StatusCode::BAD_REQUEST, Some("malformed_request"), Some(*field)),
                "{at} {field}: {message}"
            );
            assert_eq!(message, format!("{field}: {why}"), "{at} {field}");
        }
    }
    // The other routes read their bodies the same way.
    for (at, model) in [
        ("/v1/videos/generations", "mock/video-gen"),
        ("/v1/videos/cost", "mock/video-gen"),
        ("/v1/models3d/generations", "mock/mesh-3d"),
        ("/v1/models3d/cost", "mock/mesh-3d"),
    ] {
        let body = json!({ "model": model, "prompt": "a red cube", "n": -8 }).to_string();
        let (status, code, param, message) = refused_raw(&app, at, &body).await;
        assert_eq!((status, code.as_deref(), param.as_deref()), (StatusCode::BAD_REQUEST, Some("malformed_request"), Some("n")), "{at}: {message}");
    }
    let body = json!({ "model": "mock/segment-image", "image": "x", "prompts": [], "strict": "yes" }).to_string();
    let (status, code, param, message) = refused_raw(&app, "/v1/images/segmentations", &body).await;
    assert_eq!((status, code.as_deref(), param.as_deref()), (StatusCode::BAD_REQUEST, Some("malformed_request"), Some("strict")), "{message}");
}

/// A body that isn't JSON at all keeps serde_json's line and column, with no
/// field to name.
#[tokio::test]
async fn a_body_that_is_not_json_says_where_it_stopped() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (status, code, param, message) = refused_raw(&app, "/v1/images/generations", "{\"model\": \"mock/image-gen\",\n \"prompt\": ").await;
    assert_eq!((status, code.as_deref(), param), (StatusCode::BAD_REQUEST, Some("malformed_request"), None), "{message}");
    assert!(message.contains("line 2 column"), "{message}");
}

/// OpenAI's own SDK types list `auto` for a size, a background and a quality, and many clients send it. A model without
/// such a value is asked for nothing, and quotes what it quotes then.
#[tokio::test]
async fn auto_asks_for_nothing_where_the_model_has_no_such_value() {
    let (app, _db) = harness::app_with_mock_3d().await;
    for (at, plain, auto) in [
        (
            "/v1/images",
            json!({ "model": "mock/priced-image", "prompt": "a red cube" }),
            json!({ "size": "auto", "background": "auto", "quality": "auto", "output_format": "auto", "style": "auto" }),
        ),
        (
            "/v1/images",
            json!({ "model": "mock/all-params-image", "prompt": "a red cube" }),
            json!({ "aspect_ratio": "auto", "resolution": "auto", "size": "auto" }),
        ),
        (
            "/v1/videos",
            json!({ "model": "mock/priced-video", "prompt": "a red cube" }),
            json!({ "aspect_ratio": "auto", "resolution": "auto", "camera": "auto" }),
        ),
        ("/v1/models3d", json!({ "model": "mock/mesh-3d", "prompt": "a red cube" }), json!({ "symmetry": "auto" })),
    ] {
        let mut asked = plain.clone();
        asked.as_object_mut().unwrap().extend(auto.as_object().unwrap().clone());
        let (s, _, want) = post(&app, &format!("{at}/cost"), plain).await;
        assert_eq!(s, StatusCode::OK, "{want}");
        let (s, h, got) = post(&app, &format!("{at}/cost"), asked.clone()).await;
        assert_eq!((s, dropped(&h), &got["total_cost_usd"]), (StatusCode::OK, None, &want["total_cost_usd"]), "{asked}: {got}");
        let (s, h, made) = post(&app, &format!("{at}/generations"), asked.clone()).await;
        assert_eq!((s, dropped(&h)), (StatusCode::OK, None), "{asked}: {made}");
    }
    // Any other word is still a mistake.
    let (s, _, resp) = post(&app, "/v1/images/cost", json!({ "model": "mock/priced-image", "prompt": "a red cube", "size": "automatic" })).await;
    assert_eq!((s, refusal(&resp).1), (StatusCode::BAD_REQUEST, Some("size")), "{resp}");
}

/// A model with an `auto` of its own is sent it.
#[tokio::test]
async fn a_models_own_auto_reaches_the_vendor() {
    let server = MockServer::start().await;
    let image = base64::engine::general_purpose::STANDARD.encode(b"fake-png-bytes");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": image }] })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap().keep();
    let base = format!("{}/v1/images/generations", server.uri());
    let (app, _db) = harness::app_with(&dir, move |cfg| {
        cfg.providers.insert("openai".to_string(), serde_json::from_value(json!({ "enabled": true, "api_key": "k", "api_base": base })).unwrap());
    })
    .await;
    let body =
        json!({ "model": "openai/gpt-image-2.5-flare", "prompt": "a red cube", "size": "auto", "background": "auto", "quality": "auto", "stream": false });
    let plain = json!({ "model": "openai/gpt-image-2.5-flare", "prompt": "a red cube", "quality": "auto" });
    for body in [body, plain] {
        let (s, h, resp) = post(&app, "/v1/images/generations", body).await;
        assert_eq!((s, dropped(&h)), (StatusCode::OK, None), "{resp}");
    }
    let sent: Vec<Value> = server.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice(&r.body).unwrap()).collect();
    assert_eq!(sent[0]["quality"], "auto", "the model's own");
    assert_eq!(sent[0], sent[1], "a size or a background that is `auto` is one left out");
}

/// Most who write a model's id without its provider mean one that litegen has: the refusal names it, on every route that
/// takes an id.
#[tokio::test]
async fn an_unknown_model_is_told_with_those_it_may_mean() {
    let (app, _db) = harness::app_with_mock_3d().await;
    for (asked, meant) in [
        ("gpt-image-2.6-flare", "openai/gpt-image-2.6-flare"),
        // By another vendor's name, in another case, in another order, a letter off.
        ("somewhere/GPT-Image-2.6-Flare", "openai/gpt-image-2.6-flare"),
        ("gpt-image-flare-2.6", "openai/gpt-image-2.6-flare"),
        ("openai/gpt-image-2.6-flair", "openai/gpt-image-2.6-flare"),
        // Dated, as vendors date theirs.
        ("openai/gpt-image-2.6-flare-2026-12-01", "openai/gpt-image-2.6-flare"),
    ] {
        for (at, body) in [("/v1/images/generations", json!({ "model": asked, "prompt": "x" })), ("/v1/images/cost", json!({ "model": asked, "prompt": "x" }))]
        {
            let (s, _, resp) = post(&app, at, body).await;
            let message = resp["error"]["message"].as_str().unwrap();
            assert_eq!((s, refusal(&resp)), (StatusCode::NOT_FOUND, (Some("model_not_found"), Some("model"))), "{resp}");
            assert!(message.starts_with(&format!("model '{asked}' not found. Did you mean ")) && message.contains(meant), "{message}");
        }
        let (s, _, resp) = call(&app, Request::get(format!("/v1/models/{asked}")).body(Body::empty()).unwrap()).await;
        assert_eq!((s, refusal(&resp).0), (StatusCode::NOT_FOUND, Some("model_not_found")), "{resp}");
        assert!(resp["error"]["message"].as_str().unwrap().contains(meant), "{resp}");
        // Where models are listed for others to use.
        let (s, _, resp) = post(&app, "/v1/keys", json!({ "name": "k", "limits": { "allowed_models": [asked] } })).await;
        assert_eq!((s, refusal(&resp).0), (StatusCode::BAD_REQUEST, Some("unknown_model")), "{resp}");
        assert!(resp["error"]["message"].as_str().unwrap().contains(meant), "{resp}");
    }
    let (_, _, resp) = post(&app, "/v1/images/generations", json!({ "model": "nothing-like-it", "prompt": "x" })).await;
    assert_eq!(resp["error"]["message"], "model 'nothing-like-it' not found. GET /v1/models lists those there are");
}

/// It names no model that the caller may not use.
#[tokio::test]
async fn an_unknown_model_names_none_that_the_caller_may_not_use() {
    let dir = tempfile::tempdir().unwrap().keep();
    let db = std::sync::Arc::new(litegen::db::sqlite::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let app = harness::app_over_with(db, &dir, |_| {}, Some("master"), litegen::config::Mode::SingleTenant).await;
    let ask = |bearer: String, at: &'static str, body: Value| {
        call(
            &app,
            Request::post(at)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {bearer}"))
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
    };
    let (s, _, made) = ask("master".into(), "/v1/keys", json!({ "name": "k", "limits": { "allowed_models": ["mock/image-gen"] } })).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let secret = made["key"].as_str().unwrap().to_string();
    let (_, _, resp) = ask(secret.clone(), "/v1/images/generations", json!({ "model": "gpt-image-2.6-flare", "prompt": "x" })).await;
    assert_eq!(resp["error"]["message"], "model 'gpt-image-2.6-flare' not found. GET /v1/models lists those there are");
    let (_, _, resp) = ask(secret, "/v1/images/generations", json!({ "model": "image-gen", "prompt": "x" })).await;
    assert_eq!(resp["error"]["message"], "model 'image-gen' not found. Did you mean mock/image-gen?");
}

/// A picture sent as its address alone is the commonest slip in `reference_images`: the refusal shows how one is written.
#[tokio::test]
async fn a_reference_that_is_no_object_is_shown_how_one_is_written() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (s, _, resp) =
        post(&app, "/v1/images/generations", json!({ "model": "mock/image-gen", "prompt": "x", "reference_images": ["https://example.com/a.png"] })).await;
    assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("malformed_request"), Some("reference_images[0]"))), "{resp}");
    assert!(resp["error"]["message"].as_str().unwrap().ends_with(r#"expected an object: {"type": "url", "value": "https://…", "role": "init"}"#), "{resp}");
    let (s, _, resp) =
        post(&app, "/v1/videos/generations", json!({ "model": "mock/edit-video", "prompt": "x", "source_video": "https://example.com/a.mp4" })).await;
    assert_eq!((s, refusal(&resp)), (StatusCode::BAD_REQUEST, (Some("malformed_request"), Some("source_video"))), "{resp}");
    assert!(resp["error"]["message"].as_str().unwrap().ends_with(r#"expected an object: {"type": "url", "value": "https://…", "format": "mp4"}"#), "{resp}");
}

/// A gateway without a key for a model's vendor says how to have one.
#[tokio::test]
async fn a_provider_that_is_not_set_up_is_told_how_to_be() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let (s, _, resp) = post(&app, "/v1/images/generations", json!({ "model": "openai/gpt-image-2.6-flare", "prompt": "x" })).await;
    assert_eq!((s, refusal(&resp).0), (StatusCode::BAD_REQUEST, Some("provider_not_configured")), "{resp}");
    assert_eq!(
        resp["error"]["message"],
        "no key for 'openai' is set up: add one in the dashboard, under Providers, or set OPENAI_API_KEY and start litegen again"
    );
}
