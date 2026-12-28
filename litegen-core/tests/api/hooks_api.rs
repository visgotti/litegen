//! `pre_call` through the real router: custom auth by an injected key,
//! refusals, rewrites that litegen still validates, multipart and converter
//! requests, failures and restarts, chains across runtimes, and the routes a
//! hook never sees. Each test runs over every installed runtime.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use axum::Router;
use litegen::hooks::HookConfig;
use serde_json::{json, Value};
use sha2::Digest;
use tower::ServiceExt;

use crate::harness;

const KEY: &str = "test-master";

struct Rt {
    label: &'static str,
    behaviour: &'static str,
    named: Option<&'static str>,
    program: &'static str,
}

const RUNTIMES: &[Rt] = &[
    Rt { label: "python", behaviour: "behaviour.py", named: None, program: "python3" },
    Rt { label: "node", behaviour: "behaviour.mjs", named: None, program: "node" },
    Rt { label: "bun", behaviour: "behaviour.mjs", named: Some("bun"), program: "bun" },
    Rt { label: "bun-ts", behaviour: "behaviour.ts", named: Some("bun"), program: "bun" },
];

fn installed(program: &str) -> bool {
    let ok = std::process::Command::new(program).arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !ok {
        eprintln!("SKIPPED: {program} not installed");
    }
    ok
}

fn runtimes() -> impl Iterator<Item = &'static Rt> {
    RUNTIMES.iter().filter(|rt| installed(rt.program))
}

fn hook(file: &str, named: Option<&str>, label: &str, extra: Value) -> HookConfig {
    let mut v = json!({ "path": file, "env": { "HOOK_LABEL": label, "TEST_LITEGEN_KEY": KEY } });
    if let Some(r) = named {
        v["runtime"] = json!(r);
    }
    for (k, val) in extra.as_object().cloned().unwrap_or_default() {
        v[k] = val;
    }
    serde_json::from_value(v).unwrap()
}

async fn app(hooks: Vec<HookConfig>) -> (Router, tempfile::TempDir) {
    let assets = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with_hooks(assets.path(), Some(KEY), hooks).await;
    (app, assets)
}

async fn behaviour_app(rt: &Rt, extra: Value) -> (Router, tempfile::TempDir) {
    app(vec![hook(rt.behaviour, rt.named, rt.label, extra)]).await
}

fn post(path: &str, body: Value, headers: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::post(path).header("content-type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    req.body(Body::from(body.to_string())).unwrap()
}

fn get(path: &str) -> Request<Body> {
    Request::get(path).header("authorization", format!("Bearer {KEY}")).body(Body::empty()).unwrap()
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = resp.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (parts.status, parts.headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn image(prompt: &str) -> Value {
    json!({ "model": "mock/visual-image-gen", "prompt": prompt })
}

/// The request as the generation's row recorded it.
async fn stored_request(app: &Router, id: &str) -> Value {
    let (status, _, row) = send(app, get(&format!("/v1/generations/{id}"))).await;
    assert_eq!(status, StatusCode::OK, "{row}");
    row["metadata"]["request"].clone()
}

fn png(width: u32, height: u32, noise: bool) -> Vec<u8> {
    let mut seed: u32 = 0x1234_5678;
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        if noise {
            // xorshift: incompressible, so the PNG is about width*height*3 bytes.
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            image::Rgb([seed as u8, (seed >> 8) as u8, (seed >> 16) as u8])
        } else {
            image::Rgb([(x * 30) as u8, (y * 30) as u8, 128])
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn multipart(request: &Value, file: &[u8]) -> (String, Vec<u8>) {
    let boundary = "hookboundary42";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{request}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"image_0\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn error_of(body: &Value) -> (&str, &str, &str) {
    let e = &body["error"];
    (e["code"].as_str().unwrap_or(""), e["message"].as_str().unwrap_or(""), e["hook"].as_str().unwrap_or(""))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_injected_key_authenticates_a_caller_with_no_litegen_key() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "inject")])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        assert!(body["id"].is_string(), "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_the_hook_leaves_alone_is_judged_by_litegens_own_auth() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[])).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{}: {body}", rt.label);
        let bearer = format!("Bearer {KEY}");
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &bearer)])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_raised_status_reaches_the_caller_as_that_status_with_its_headers() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, headers, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "refuse-status")])).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{}: {body}", rt.label);
        assert_eq!(headers.get("www-authenticate").and_then(|v| v.to_str().ok()), Some("Test"), "{}", rt.label);
        assert_eq!(error_of(&body), ("refused_by_hook", "who are you", rt.behaviour), "{}: {body}", rt.label);
        assert_eq!(body["error"]["type"], "hook_error", "{}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_returned_string_refuses_with_400() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "refuse-string")])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{}: {body}", rt.label);
        assert_eq!(error_of(&body), ("refused_by_hook", "not today", rt.behaviour), "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rewritten_body_is_what_the_handler_validates_and_runs() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "inject,rewrite-prompt")])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        let request = stored_request(&app, body["id"].as_str().unwrap()).await;
        assert_eq!(request["prompt"], "a fox (hooked)", "{}: {request}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rewrite_cannot_skip_validation() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "inject,n2")])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{}: {body}", rt.label);
        assert_eq!(body["error"]["code"], "param_out_of_range", "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_multipart_request_part_is_hooked_and_its_files_pass_through_intact() {
    let file = png(16, 16, false);
    let request = json!({
        "model": "mock/mesh-3d", "prompt": "a fox",
        "reference_images": [{ "type": "blob", "value": "image_0", "role": "init" }],
    });
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let call = |action: &'static str| {
            let (ct, body) = multipart(&request, &file);
            Request::post("/v1/models3d/generations").header("content-type", ct).header("x-test-action", action).body(Body::from(body)).unwrap()
        };

        let (status, _, body) = send(&app, call("report")).await;
        assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {body}", rt.label);
        let seen: Value = serde_json::from_str(error_of(&body).1).unwrap();
        assert_eq!(seen["body"]["prompt"], "a fox", "{}: {seen}", rt.label);
        let f = &seen["files"][0];
        assert_eq!(
            (f["name"].as_str(), f["filename"].as_str(), f["content_type"].as_str()),
            (Some("image_0"), Some("a.png"), Some("image/png")),
            "{}: {seen}",
            rt.label
        );
        assert_eq!(f["size"], json!(file.len()), "{}: {seen}", rt.label);

        let (status, _, body) = send(&app, call("inject,rewrite-prompt")).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        let stored = stored_request(&app, body["id"].as_str().unwrap()).await;
        assert_eq!(stored["prompt"], "a fox (hooked)", "{}: {stored}", rt.label);
        assert_eq!(stored["reference_images"][0]["sha256"], json!(hex::encode(sha2::Sha256::digest(&file))), "{}: {stored}", rt.label);
    }
}

/// The hook is shown the very `request` part litegen runs. Two
/// readings of a quoted boundary found two different parts in one body, so a
/// caller chose what a policy hook saw.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hook_sees_the_request_part_litegen_runs() {
    let part = |boundary: &str, prompt: &str| {
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{}\r\n--{boundary}--\r\n",
            image(prompt)
        )
    };
    let body = part("B", "shown to the hook") + &part("\"B\"", "never shown");
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let req = Request::post("/v1/images/generations")
            .header("content-type", "multipart/form-data; boundary=\"B\"")
            .header("x-test-action", "inject")
            .body(Body::from(body.clone()))
            .unwrap();
        let (status, _, answer) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{}: {answer}", rt.label);
        let stored = stored_request(&app, answer["id"].as_str().unwrap()).await;
        assert_eq!(stored["prompt"], "shown to the hook", "{}: {stored}", rt.label);
    }
}

/// A multipart body the hook layer can't read is refused there, as
/// the validator refuses it, rather than run after the hook saw nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_multipart_that_cannot_be_read_is_refused_before_a_hook_sees_nothing() {
    let (_, body) = multipart(&image("a fox"), &png(4, 4, false));
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        for content_type in ["multipart/form-data; boundary=another", "multipart/form-data"] {
            let req = Request::post("/v1/images/generations")
                .header("content-type", content_type)
                .header("x-test-action", "inject")
                .body(Body::from(body.clone()))
                .unwrap();
            let (status, _, answer) = send(&app, req).await;
            assert_eq!((status, error_of(&answer).0), (StatusCode::BAD_REQUEST, "malformed_multipart"), "{} {content_type}: {answer}", rt.label);
        }
    }
}

/// Where a hook runs, the hook layer reads a body before anybody is
/// signed in, so it is the first that has to count its values. It refuses too
/// many before anything is built of them and before a hook is asked. This
/// holds because it reads with the validator's own reader; with one of its own
/// anyone who reaches the port could have the whole body built.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_body_of_too_many_values_is_refused_before_a_hook_or_a_sign_in() {
    let many = json!({ "model": "mock/visual-image-gen", "prompt": "a fox", "extra": { "x": vec![0; 60_000] } });
    let (form_type, form) = multipart(&many, &png(4, 4, false));
    // No key is sent, and the hook would refuse with a 401 of its own.
    let asks_the_hook = ("x-test-action", "refuse-status");
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        for route in ["/v1/images/generations", "/v1/images/cost"] {
            let as_form =
                Request::post(route).header("content-type", &form_type).header(asks_the_hook.0, asks_the_hook.1).body(Body::from(form.clone())).unwrap();
            for req in [post(route, many.clone(), &[asks_the_hook]), as_form] {
                let (status, _, answer) = send(&app, req).await;
                assert_eq!((status, error_of(&answer).0), (StatusCode::PAYLOAD_TOO_LARGE, "too_many_values"), "{} {route}: {answer}", rt.label);
            }
        }
        let (status, _, answer) = send(&app, post("/v1/images/generations", image("a fox"), &[asks_the_hook])).await;
        assert_eq!((status, error_of(&answer).0), (StatusCode::UNAUTHORIZED, "refused_by_hook"), "{}: a body it reads does reach the hook: {answer}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_converter_route_shows_the_hook_headers_and_query_only() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let req = Request::post("/v1/utils/models3d/convert?from=glb&to=obj")
            .header("content-type", "model/gltf-binary")
            .header("x-test-action", "report")
            .body(Body::from(vec![0u8; 4096]))
            .unwrap();
        let (status, _, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {body}", rt.label);
        let seen: Value = serde_json::from_str(error_of(&body).1).unwrap();
        assert_eq!(seen["body"], Value::Null, "{}: {seen}", rt.label);
        assert_eq!(seen["query"], "from=glb&to=obj", "{}: {seen}", rt.label);

        // The upload streams through unread: one past the 25 MiB the hook layer
        // buffers still reaches the hook, rather than a 413.
        let big = Request::post("/v1/utils/models3d/convert?from=glb&to=obj")
            .header("content-type", "model/gltf-binary")
            .header("x-test-action", "report")
            .body(Body::from(vec![0u8; 26 * 1024 * 1024]))
            .unwrap();
        let (status, _, body) = send(&app, big).await;
        assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {body}", rt.label);
    }
}

/// litegen takes in a query what the route takes, once the hooks are done with it: a name of a hook's own is the hook's to take out.
/// (Not so on the routes that programs written for OpenAI call: those pass over a name they don't know.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_name_that_a_hook_reads_in_a_query_is_the_hooks_to_take_out() {
    if !installed("python3") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tenant.py");
    std::fs::write(
        &file,
        "def pre_call(request):\n    request['query'] = '&'.join(p for p in request['query'].split('&') if not p.startswith('tenant='))\n    return request\n",
    )
    .unwrap();
    let (app, _a) = app(vec![hook(file.to_str().unwrap(), None, "tenant", json!({}))]).await;
    let bearer = format!("Bearer {KEY}");
    for (query, status, unknown) in [("tenant=acme", 200, Value::Null), ("tenent=acme", 400, json!("tenent"))] {
        let clip = json!({ "model": "mock/video-gen", "prompt": "a fox" });
        let (answered, _, body) = send(&app, post(&format!("/v1/videos/generations?{query}"), clip, &[("authorization", &bearer)])).await;
        assert_eq!((answered.as_u16(), &body["error"]["param"]), (status, &unknown), "{query}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_timed_out_pre_call_refuses_with_503_hook_failed() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "timeout_ms": 200 })).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "sleep")])).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{}: {body}", rt.label);
        let (code, message, hook) = error_of(&body);
        assert_eq!((code, hook), ("hook_failed", rt.behaviour), "{}: {body}", rt.label);
        assert!(message.contains(rt.behaviour), "{}: {message}", rt.label);
    }
}

/// `pre_call` runs before authentication, so what went wrong inside
/// the operator's hook is for litegen's log. The caller learns that the hook
/// failed and how, never its traceback, its error's text, or what it printed
/// about someone else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_hook_tells_the_caller_nothing_of_its_own() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let call = |actions: &'static str| post("/v1/images/generations", image("a fox"), &[("x-test-action", actions)]);
        for (actions, says) in [("raise", "raised an error"), ("print-latin-1,crash", "crashed")] {
            let (status, _, body) = send(&app, call(actions)).await;
            let (code, message, hook) = error_of(&body);
            assert_eq!((status, code, hook), (StatusCode::SERVICE_UNAVAILABLE, "hook_failed", rt.behaviour), "{} {actions}: {body}", rt.label);
            assert!(message.contains(says), "{} {actions}: {message}", rt.label);
            for inside in ["10.0.0.7", "Traceback", "behaviour.py\"", "at pre_call", "caller A", "fixtures"] {
                assert!(!message.contains(inside), "{} {actions}: the caller is shown {inside:?}: {message}", rt.label);
            }
        }
    }
}

/// A line that isn't UTF-8 is logged as well as it can be, and the
/// hook goes on. It used to close the pipe a Python hook prints to, so every
/// call that printed failed from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn output_that_is_not_utf_8_does_not_break_a_hook() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        for round in 0..3 {
            let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "inject,print-latin-1,print")])).await;
            assert_eq!(status, StatusCode::OK, "{} round {round}: {body}", rt.label);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_on_error_allow_a_failed_pre_call_lets_the_request_through() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "timeout_ms": 200, "on_error": "allow" })).await;
        let bearer = format!("Bearer {KEY}");
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "sleep"), ("authorization", &bearer)])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crashed_pre_call_refuses_then_the_restarted_hook_serves() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "crash")])).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{}: {body}", rt.label);
        assert_eq!(error_of(&body).0, "hook_failed", "{}: {body}", rt.label);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "inject")])).await;
            if status == StatusCode::OK {
                break;
            }
            assert!(Instant::now() < deadline, "{}: not serving within 5 s: {status} {body}", rt.label);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_malformed_answer_is_a_hook_failure() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        for action in ["bad-shape", "change-path"] {
            let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", action)])).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{} {action}: {body}", rt.label);
            let (code, message, hook) = error_of(&body);
            assert_eq!((code, hook), ("hook_failed", rt.behaviour), "{} {action}: {body}", rt.label);
            assert!(message.contains(rt.behaviour), "{} {action}: {message}", rt.label);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hooks_run_in_order_and_the_first_refusal_stops_the_chain() {
    if !(installed("python3") && installed("node") && installed("bun")) {
        return;
    }
    let chain = vec![
        hook("behaviour.py", None, "python", json!({})),
        hook("behaviour.mjs", None, "node", json!({})),
        hook("behaviour.ts", Some("bun"), "bun-ts", json!({})),
    ];
    let (chained, _a) = app(chain).await;
    let (status, _, body) = send(&chained, post("/v1/images/generations", image("a fox"), &[("x-test-action", "inject,rewrite-prompt")])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let request = stored_request(&chained, body["id"].as_str().unwrap()).await;
    assert_eq!(request["prompt"], "a fox (hooked) (hooked) (hooked)", "{request}");

    let (refusing, _b) = app(vec![hook("refuse_all.py", None, "python", json!({})), hook("behaviour.mjs", None, "node", json!({}))]).await;
    let (status, _, body) = send(&refusing, post("/v1/images/generations", image("a fox"), &[("x-test-action", "report")])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_of(&body), ("refused_by_hook", "refused by refuse_all", "refuse_all.py"), "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn management_and_read_routes_never_reach_a_hook() {
    if !installed("python3") {
        return;
    }
    let (refusing, _a) = app(vec![hook("refuse_all.py", None, "python", json!({}))]).await;
    // The hook is live on a generation route...
    let bearer = format!("Bearer {KEY}");
    let (status, _, body) = send(&refusing, post("/v1/images/generations", image("a fox"), &[("authorization", &bearer)])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // ...and never consulted elsewhere.
    for path in ["/v1/keys", "/v1/models", "/v1/generations"] {
        let (status, _, body) = send(&refusing, get(path)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn headers_the_hook_did_not_touch_reach_litegen_unchanged() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let req = Request::post("/v1/images/generations")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {KEY}"))
            .header("x-raw", HeaderValue::from_bytes(&[0xff, 0xfe, b'a']).unwrap())
            .header("x-dup", "1")
            .header("x-dup", "2")
            .header("cookie", "a=1; b=2")
            .body(Body::from(image("a fox").to_string()))
            .unwrap();
        let (status, _, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_body_passes_through_an_untouched_hook_intact() {
    use base64::Engine as _;
    let file = png(1300, 1300, true);
    assert!(file.len() > 5_000_000, "{}", file.len());
    let b64 = base64::engine::general_purpose::STANDARD.encode(&file);
    let request = json!({
        "model": "mock/mesh-3d", "prompt": "a fox",
        "reference_images": [{ "type": "base64", "value": format!("data:image/png;base64,{b64}"), "role": "init" }],
    });
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let bearer = format!("Bearer {KEY}");
        let (status, _, body) = send(&app, post("/v1/models3d/generations", request.clone(), &[("authorization", &bearer)])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        let stored = stored_request(&app, body["id"].as_str().unwrap()).await;
        assert_eq!(stored["reference_images"][0]["bytes"], json!(file.len()), "{}: {stored}", rt.label);
        assert_eq!(stored["reference_images"][0]["sha256"], json!(hex::encode(sha2::Sha256::digest(&file))), "{}", rt.label);
    }
}

/// The spec's ~1 ms target, measured rather than asserted (a 10 KB cost
/// quote, which runs no vendor), run with
/// `cargo test --release --test api hooks_api:: -- --ignored pass_through_overhead --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn pass_through_overhead() {
    use base64::Engine as _;
    // About 10 KB of JSON: a 3D cost quote carrying a small inline image.
    let image = base64::engine::general_purpose::STANDARD.encode(png(50, 50, true));
    let body = json!({
        "model": "mock/mesh-3d", "prompt": "a fox",
        "reference_images": [{ "type": "base64", "value": format!("data:image/png;base64,{image}"), "role": "init" }],
    });
    assert!(body.to_string().len() > 9_000, "{}", body.to_string().len());
    let bearer = format!("Bearer {KEY}");
    async fn timings(app: &Router, body: &Value, bearer: &str) -> Vec<Duration> {
        let mut out = Vec::new();
        for _ in 0..200 {
            let t = Instant::now();
            let (status, _, b) = send(app, post("/v1/models3d/cost", body.clone(), &[("authorization", bearer)])).await;
            assert_eq!(status, StatusCode::OK, "{b}");
            out.push(t.elapsed());
        }
        out.sort();
        out
    }
    let pct = |v: &[Duration], p: f64| v[((v.len() as f64 - 1.0) * p) as usize];
    let (plain, _a) = app(Vec::new()).await;
    let base = timings(&plain, &body, &bearer).await;
    for rt in runtimes() {
        let (hooked, _b) = behaviour_app(rt, json!({})).await;
        let with = timings(&hooked, &body, &bearer).await;
        println!(
            "{:7} p50 +{:?}  p95 +{:?}  (no hook: p50 {:?}, p95 {:?})",
            rt.label,
            pct(&with, 0.5).saturating_sub(pct(&base, 0.5)),
            pct(&with, 0.95).saturating_sub(pct(&base, 0.95)),
            pct(&base, 0.5),
            pct(&base, 0.95),
        );
    }
}

#[allow(dead_code)]
fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hooks")
}

// ─── post_call ────────────────────────────────────────────────────────────────

fn bearer() -> String {
    format!("Bearer {KEY}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn post_call_sees_the_finished_image_response_and_can_rewrite_it() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let auth = bearer();
        let (status, headers, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth), ("x-test-post", "tag")])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        assert_eq!(body["hooked"], rt.label, "{}: {body}", rt.label);
        assert!(body["data"].is_array() && body["id"].is_string(), "{}: the finished images are still there: {body}", rt.label);
        assert_eq!(headers.get("x-hooked").and_then(|v| v.to_str().ok()), Some(rt.label), "{}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn post_call_sees_the_authenticated_caller() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        // A real API key, so the caller litegen authenticated has a key id.
        let auth = bearer();
        let (status, _, created) = send(&app, post("/v1/keys", json!({ "name": "hook-caller", "scopes": "generate" }), &[("authorization", &auth)])).await;
        assert_eq!(status, StatusCode::CREATED, "{}: {created}", rt.label);
        let key_auth = format!("Bearer {}", created["key"].as_str().unwrap());
        let headers = [("authorization", key_auth.as_str()), ("x-litegen-end-user", "alice"), ("x-test-post", "report")];
        let (status, h, body) = send(&app, post("/v1/images/generations", image("a fox"), &headers)).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        let caller: Value = serde_json::from_str(h.get("x-seen-caller").unwrap().to_str().unwrap()).unwrap();
        assert_eq!(caller["key_id"], created["id"], "{}: {caller}", rt.label);
        assert_eq!(caller["end_user"], "alice", "{}: {caller}", rt.label);
        assert_eq!(caller["user"], Value::Null, "{}: an API key has no session user: {caller}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn post_call_sees_each_video_and_3d_status_response_including_the_finished_one() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let auth = bearer();
        for (submit, model, status_route) in
            [("/v1/models3d/generations", "mock/mesh-3d", "/v1/models3d"), ("/v1/videos/generations", "mock/video-gen", "/v1/videos")]
        {
            let (status, _, body) =
                send(&app, post(submit, json!({ "model": model, "prompt": "a fox" }), &[("authorization", &auth), ("x-test-post", "tag")])).await;
            assert_eq!(status, StatusCode::OK, "{} {model}: {body}", rt.label);
            assert_eq!(body["hooked"], rt.label, "{} {model}: the submit answer: {body}", rt.label);
            let id = body["id"].as_str().unwrap().to_string();
            let mut last = Value::Null;
            for _ in 0..20 {
                let req = Request::get(format!("{status_route}/{id}")).header("authorization", &auth).header("x-test-post", "tag").body(Body::empty()).unwrap();
                let (status, _, body) = send(&app, req).await;
                assert_eq!(status, StatusCode::OK, "{} {model}: {body}", rt.label);
                assert_eq!(body["hooked"], rt.label, "{} {model}: every status answer: {body}", rt.label);
                last = body;
                if last["status"] == "completed" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(last["status"], "completed", "{} {model}: {last}", rt.label);
            let finished = if model == "mock/mesh-3d" { &last["assets"] } else { &last["video_url"] };
            assert!(!finished.is_null() && finished != &json!([]), "{} {model}: the finished result is there: {last}", rt.label);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_post_call_sends_litegens_response_unchanged_by_default() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let auth = bearer();
        let (status, headers, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth), ("x-test-post", "fail")])).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        assert!(body["data"].is_array() && body.get("hooked").is_none(), "{}: {body}", rt.label);
        assert!(headers.get("x-hooked").is_none(), "{}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_on_error_refuse_a_failing_post_call_answers_503() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "on_error": "refuse" })).await;
        let auth = bearer();
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth), ("x-test-post", "fail")])).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{}: {body}", rt.label);
        let (code, message, hook) = error_of(&body);
        assert_eq!((code, hook), ("hook_failed", rt.behaviour), "{}: {body}", rt.label);
        // What happened, and none of the hook's own words: those are logged.
        assert!(message.contains("raised an error") && !message.contains("boom"), "{}: {message}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn post_call_can_change_the_status() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let auth = bearer();
        let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth), ("x-test-post", "teapot")])).await;
        assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {body}", rt.label);
        assert!(body["data"].is_array(), "{}: the body is litegen's: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn post_call_sees_a_validation_error_response_too() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let auth = bearer();
        let mut invalid = image("a fox");
        invalid["n"] = json!(2);
        let (status, headers, body) = send(&app, post("/v1/images/generations", invalid, &[("authorization", &auth), ("x-test-post", "report")])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{}: {body}", rt.label);
        assert_eq!(body["error"]["code"], "param_out_of_range", "{}: {body}", rt.label);
        assert!(headers.get("x-seen-caller").is_some(), "{}: post_call ran on the 400", rt.label);
    }
}

async fn convert(app: &Router, glb: &[u8], headers: &[(&str, &str)]) -> (StatusCode, HeaderMap, Vec<u8>) {
    for _ in 0..200 {
        let mut req = Request::post("/v1/utils/models3d/convert?from=glb&to=obj").header("content-type", "model/gltf-binary");
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let resp = app.clone().oneshot(req.body(Body::from(glb.to_vec())).unwrap()).await.unwrap();
        let (parts, body) = resp.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap().to_vec();
        // The converter's slots are process-wide: a busy moment is a 503 to retry.
        if parts.status == StatusCode::SERVICE_UNAVAILABLE && String::from_utf8_lossy(&bytes).contains("server_at_capacity") {
            tokio::time::sleep(Duration::from_millis(10)).await;
            continue;
        }
        return (parts.status, parts.headers, bytes);
    }
    panic!("the converter stayed busy");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_converter_response_streams_through_post_call_untouched() {
    let glb = litegen::providers::model3d::glb::generate_cube_glb("a cube");
    let auth = bearer();
    let (plain, _p) = app(Vec::new()).await;
    let (status, _, want) = convert(&plain, &glb, &[("authorization", &auth)]).await;
    assert_eq!(status, StatusCode::OK);
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (status, headers, got) = convert(&app, &glb, &[("authorization", &auth), ("x-test-post", "tag")]).await;
        assert_eq!(status, StatusCode::OK, "{}", rt.label);
        assert_eq!(got, want, "{}: the converted file is byte for byte the hook-free one", rt.label);
        assert_eq!(headers.get("x-hooked").and_then(|v| v.to_str().ok()), Some(rt.label), "{}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idempotent_replay_passes_through_post_call_again() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let auth = bearer();
        let key = format!("hook-replay-{}", rt.label);
        let headers = [("authorization", auth.as_str()), ("x-test-post", "tag"), ("idempotency-key", key.as_str())];
        let (s1, h1, first) = send(&app, post("/v1/images/generations", image("a fox"), &headers)).await;
        let (s2, h2, second) = send(&app, post("/v1/images/generations", image("a fox"), &headers)).await;
        assert_eq!((s1, s2), (StatusCode::OK, StatusCode::OK), "{}: {first} {second}", rt.label);
        assert_eq!((first["hooked"].clone(), second["hooked"].clone()), (json!(rt.label), json!(rt.label)), "{}", rt.label);
        assert_eq!(first["id"], second["id"], "{}", rt.label);
        assert!(h1.get("idempotent-replayed").is_none(), "{}", rt.label);
        assert_eq!(h2.get("idempotent-replayed").and_then(|v| v.to_str().ok()), Some("true"), "{}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn past_max_in_flight_a_hook_layer_answers_503_at_once_rather_than_queueing() {
    if !installed("python3") {
        return;
    }
    let assets = tempfile::tempdir().unwrap();
    let hooks = vec![hook("behaviour.py", None, "python", json!({ "timeout_ms": 5000 }))];
    let (app, _db) = harness::app_with_hooks_tweaked(assets.path(), Some(KEY), hooks, |c| c.backpressure.max_in_flight = 2).await;
    // Two requests sit in the hook for 3 s, holding both slots.
    let parked: Vec<_> = (0..2)
        .map(|_| {
            let app = app.clone();
            tokio::spawn(async move { send(&app, post("/v1/images/generations", image("a fox"), &[("x-test-action", "sleep")])).await })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let started = Instant::now();
    let auth = bearer();
    let (status, headers, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth)])).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "server_at_capacity", "{body}");
    assert_eq!(headers.get("retry-after").and_then(|v| v.to_str().ok()), Some("1"));
    assert!(started.elapsed() < Duration::from_secs(1), "answered after {:?}: it queued", started.elapsed());
    for p in parked {
        p.await.unwrap();
    }
}

/// P9: a body still arriving holds none of the hook layer's slots, so an
/// unauthenticated client that stalls its body blocks no one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_unauthenticated_body_holds_no_hooked_route_slot() {
    use futures::StreamExt;
    if !installed("python3") {
        return;
    }
    let assets = tempfile::tempdir().unwrap();
    let hooks = vec![hook("pre_only.py", None, "python", json!({}))];
    let (app, _db) = harness::app_with_hooks_tweaked(assets.path(), Some(KEY), hooks, |c| c.backpressure.max_in_flight = 1).await;
    let (polled_tx, polled_rx) = tokio::sync::oneshot::channel::<()>();
    let first = futures::stream::once(async move {
        let _ = polled_tx.send(());
        Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{\"model\":"))
    });
    let stalled = Request::post("/v1/images/generations")
        .header("content-type", "application/json")
        .body(Body::from_stream(first.chain(futures::stream::pending())))
        .unwrap();
    let held = tokio::spawn(app.clone().oneshot(stalled));
    polled_rx.await.unwrap();
    let auth = bearer();
    let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth)])).await;
    let (read_status, _, read) = send(&app, get("/v1/videos/litegen-vid-none")).await;
    held.abort();
    assert_eq!(status, StatusCode::OK, "a stalled unauthenticated body held the hook layer's only slot: {body}");
    assert_eq!(read_status, StatusCode::NOT_FOUND, "{read}");
}

/// N3: the hook layer's slots bound the requests whose body it reads. A
/// status read never waits on them, even while every slot is taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_status_read_never_waits_on_the_hook_layers_slots() {
    if !installed("python3") {
        return;
    }
    let assets = tempfile::tempdir().unwrap();
    let hooks = vec![hook("behaviour.py", None, "python", json!({ "timeout_ms": 5000 }))];
    let (app, _db) = harness::app_with_hooks_tweaked(assets.path(), Some(KEY), hooks, |c| c.backpressure.max_in_flight = 1).await;
    // One request holds the only slot: the layer keeps it across the handler,
    // and `mock/slow-image` answers after a day. Its call is counted only once
    // it is inside the vendor call, so the slot is surely held from then on.
    let prompt = format!("a slow fox {}", uuid::Uuid::new_v4().simple());
    let parked = {
        let (app, prompt, auth) = (app.clone(), prompt.clone(), bearer());
        tokio::spawn(async move {
            send(&app, post("/v1/images/generations", json!({ "model": "mock/slow-image", "prompt": prompt }), &[("authorization", &auth)])).await
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while litegen::providers::image::mock::slow_image_calls(&prompt) == 0 {
        assert!(Instant::now() < deadline, "the parked request never reached the vendor call");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (status, _, body) = send(&app, get("/v1/videos/litegen-vid-none")).await;
    parked.abort();
    assert_eq!(status, StatusCode::NOT_FOUND, "a status read waited on the hook layer's slot: {body}");
}

// ─── file_access: the hook on litegen's file route ──────────────────────────

/// An image made as `auth` for `end_user`; its generation keeps the file.
async fn kept_image(app: &Router, auth: &str, end_user: &str) -> String {
    let (status, _, body) = send(app, post("/v1/images/generations", image("a kept fox"), &[("authorization", auth), ("x-litegen-end-user", end_user)])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["id"].as_str().unwrap().to_string()
}

/// `GET /v1/generations/{id}/assets/0` with these headers.
fn file_get(id: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::get(format!("/v1/generations/{id}/assets/0"));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    req.body(Body::empty()).unwrap()
}

/// A new API key: its bearer header and its id.
async fn api_key(app: &Router) -> (String, String) {
    let (status, _, created) = send(app, post("/v1/keys", json!({ "name": "file-caller" }), &[("authorization", &bearer())])).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    (format!("Bearer {}", created["key"].as_str().unwrap()), created["id"].as_str().unwrap().to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_access_sees_the_file_and_the_caller() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (key, key_id) = api_key(&app).await;
        let id = kept_image(&app, &key, "alice").await;
        let (status, _, body) = send(&app, file_get(&id, &[("authorization", &key), ("x-litegen-end-user", "carol"), ("x-test-file", "report")])).await;
        assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {body}", rt.label);
        let seen: Value = serde_json::from_str(body["error"]["message"].as_str().unwrap()).unwrap();
        let file = &seen["file"];
        assert_eq!(file["generation_id"], id.as_str(), "{}: {seen}", rt.label);
        assert_eq!(file["index"], 0, "{}: {seen}", rt.label);
        assert_eq!((&file["kind"], &file["media_type"]), (&json!("image"), &json!("image")), "{}: {seen}", rt.label);
        assert_eq!(file["created_by"]["key_id"], key_id.as_str(), "{}: {seen}", rt.label);
        assert_eq!(file["created_by"]["end_user"], "alice", "{}: who made it: {seen}", rt.label);
        assert_eq!(seen["caller"]["key_id"], key_id.as_str(), "{}: {seen}", rt.label);
        assert_eq!(seen["caller"]["end_user"], "carol", "{}: who is asking: {seen}", rt.label);
        let route = format!("/v1/generations/{id}/assets/0");
        assert_eq!((&seen["request"]["method"], &seen["request"]["path"]), (&json!("GET"), &json!(route)), "{}: the request it decides on: {seen}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_access_can_refuse_another_end_users_file() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let id = kept_image(&app, &bearer(), "alice").await;
        let auth = bearer();
        let fetch = |who: &str, action: &str| {
            let headers = [("authorization", auth.as_str()), ("x-litegen-end-user", who), ("x-test-file", action)];
            send(&app, file_get(&id, &headers))
        };
        let (status, _, body) = fetch("bob", "deny-other-end-user").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}: {body}", rt.label);
        assert_eq!((&body["error"]["code"], &body["error"]["message"]), (&json!("refused_by_hook"), &json!("not your file")), "{}: {body}", rt.label);
        assert_eq!(fetch("alice", "deny-other-end-user").await.0, StatusCode::OK, "{}: her own file", rt.label);
        // `false` and a string refuse too.
        assert_eq!(fetch("alice", "deny-false").await.0, StatusCode::FORBIDDEN, "{}", rt.label);
        let (status, _, body) = fetch("alice", "deny-string").await;
        assert_eq!((status, &body["error"]["message"]), (StatusCode::FORBIDDEN, &json!("files are closed today")), "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_file_access_refuses_unless_allowed() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let id = kept_image(&app, &bearer(), "alice").await;
        let (status, _, body) = send(&app, file_get(&id, &[("authorization", &bearer()), ("x-test-file", "fail")])).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{}: {body}", rt.label);
        assert_eq!(body["error"]["code"], "hook_failed", "{}: {body}", rt.label);

        let (app, _a) = behaviour_app(rt, json!({ "on_error": "allow" })).await;
        let id = kept_image(&app, &bearer(), "alice").await;
        let (status, _, body) = send(&app, file_get(&id, &[("authorization", &bearer()), ("x-test-file", "fail")])).await;
        assert_eq!(status, StatusCode::OK, "{}: on_error allow serves: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_access_cannot_open_a_file_the_scope_refuses() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let (maker, _) = api_key(&app).await;
        let (other, _) = api_key(&app).await;
        let id = kept_image(&app, &maker, "alice").await;
        // `report` answers 418 whenever the hook runs. It never runs for a
        // caller the owner scope (`key`, the default) already refused.
        let (status, _, body) = send(&app, file_get(&id, &[("authorization", &other), ("x-test-file", "report")])).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}: {body}", rt.label);
        assert_eq!(body["error"]["code"], "not_file_owner", "{}: {body}", rt.label);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pre_call_custom_auth_reaches_the_file_route() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let id = kept_image(&app, &bearer(), "alice").await;
        assert_eq!(send(&app, file_get(&id, &[])).await.0, StatusCode::UNAUTHORIZED, "{}: no key, no hook", rt.label);
        // No Authorization: the pre_call hook injects the key, as custom auth would.
        let (status, headers, _) = send(&app, file_get(&id, &[("x-test-action", "inject")])).await;
        assert_eq!(status, StatusCode::OK, "{}", rt.label);
        assert_eq!(headers["content-type"], "image/png", "{}: the file itself", rt.label);
        // post_call sees the file's answer too (its body is the file, so null).
        let (status, headers, _) = send(&app, file_get(&id, &[("x-test-action", "inject"), ("x-test-post", "tag")])).await;
        assert_eq!((status, headers.get("x-hooked").map(|v| v.to_str().unwrap())), (StatusCode::OK, Some(rt.label)), "{}", rt.label);
    }
}

/// A stored file goes past `post_call` unread, whatever type its store gives
/// it. The server behind an app's own bucket is a tenant's, and a file of a GiB
/// that it calls JSON would all be held here for a hook to see.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stored_file_goes_past_post_call_unread_whatever_its_store_calls_it() {
    const FILE: &str = r#"{"a":1}"#;
    let bucket = wiremock::MockServer::start().await;
    let answers = |method: &str, answer: wiremock::ResponseTemplate| wiremock::Mock::given(wiremock::matchers::method(method)).respond_with(answer);
    answers("PUT", wiremock::ResponseTemplate::new(200)).mount(&bucket).await;
    answers("GET", wiremock::ResponseTemplate::new(200).set_body_raw(FILE, "application/json")).mount(&bucket).await;
    let store: litegen::config::S3StorageConfig =
        serde_json::from_value(json!({ "bucket_name": "b", "access_key_id": "k", "secret_access_key": "s", "endpoint_url": bucket.uri() })).unwrap();
    for rt in runtimes() {
        let (assets, store) = (tempfile::tempdir().unwrap(), store.clone());
        let hooks = vec![hook(rt.behaviour, rt.named, rt.label, json!({}))];
        let (app, _db) = harness::app_with_hooks_tweaked(assets.path(), Some(KEY), hooks, move |c| {
            c.image_storage.backend = "s3".into();
            c.image_storage.s3 = Some(store);
        })
        .await;
        let id = kept_image(&app, &bearer(), "alice").await;
        let resp = app.clone().oneshot(file_get(&id, &[("authorization", &bearer()), ("x-test-post", "tag")])).await.unwrap();
        assert_eq!((resp.status(), resp.headers()["x-hooked"].to_str().unwrap()), (StatusCode::OK, rt.label), "the hook sees its headers");
        let bytes = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&bytes), FILE, "{}: the file itself", rt.label);
    }
}

// ─── file_access on a stored file a new job reads (review 2026-11-11 SEC-FILEHOOK) ──

/// A finished job (`kind` is `models3d` or `videos`) made with the master
/// key for `end_user`: its id.
async fn finished_for(app: &Router, kind: &str, body: Value, end_user: &str) -> String {
    let auth = bearer();
    let (status, _, made) =
        send(app, post(&format!("/v1/{kind}/generations"), body, &[("authorization", auth.as_str()), ("x-litegen-end-user", end_user)])).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let id = made["id"].as_str().unwrap().to_string();
    for _ in 0..20 {
        let (_, _, v) = send(app, get(&format!("/v1/{kind}/{id}"))).await;
        if v["status"] == "completed" {
            return id;
        }
        assert_ne!(v["status"], "failed", "{v}");
    }
    panic!("{kind} job {id} never finished");
}

/// A request naming a stored generation as its input reads that file, so the
/// operator's `file_access` hook decides, as on the file route: once the
/// file is chosen, with that file in its `file` view.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chaining_another_end_users_file_asks_file_access() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let image = kept_image(&app, &bearer(), "alice").await;
        let mesh = finished_for(&app, "models3d", json!({ "model": "mock/mesh-3d", "prompt": "a chair" }), "alice").await;
        let clip = finished_for(&app, "videos", json!({ "model": "mock/sprite-video", "prompt": "a knight walks", "duration_seconds": 2 }), "alice").await;
        let chains = [
            (
                "/v1/images/generations",
                &image,
                "image",
                json!({ "model": "mock/base64-refs-image", "prompt": "reuse", "reference_images": [{ "type": "generation", "value": image, "role": "init" }] }),
            ),
            ("/v1/models3d/generations", &mesh, "mesh", json!({ "model": "mock/rig-3d", "source_model": { "type": "generation", "value": mesh } })),
            (
                "/v1/videos/generations",
                &clip,
                "video",
                json!({ "model": "mock/extend-video", "prompt": "he keeps walking", "source_video": { "type": "generation", "value": clip }, "direction": "forward", "duration_seconds": 1 }),
            ),
            // A quote that reads the clip to price it asks as well.
            (
                "/v1/videos/cost",
                &clip,
                "video",
                json!({ "model": "mock/priced-edit-video", "prompt": "make it night", "source_video": { "type": "generation", "value": clip } }),
            ),
        ];
        let auth = bearer();
        for (uri, source, kind, body) in &chains {
            let as_ = |who: &'static str, action: &'static str| {
                post(uri, body.clone(), &[("authorization", auth.as_str()), ("x-litegen-end-user", who), ("x-test-file", action)])
            };
            let (status, _, refused) = send(&app, as_("bob", "deny-other-end-user")).await;
            assert_eq!(
                (status, &refused["error"]["code"], &refused["error"]["message"]),
                (StatusCode::FORBIDDEN, &json!("refused_by_hook"), &json!("not your file")),
                "{}: bob chains alice's file into {uri}: {refused}",
                rt.label
            );
            let (status, _, seen) = send(&app, as_("alice", "report")).await;
            assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {uri}: the hook runs: {seen}", rt.label);
            let seen: Value = serde_json::from_str(seen["error"]["message"].as_str().unwrap()).unwrap();
            assert_eq!(
                (&seen["file"]["generation_id"], &seen["file"]["kind"]),
                (&json!(source), &json!(kind)),
                "{}: {uri}: the file it reads: {seen}",
                rt.label
            );
            assert_eq!(
                (&seen["request"]["method"], &seen["request"]["path"]),
                (&json!("POST"), &json!(uri)),
                "{}: {uri}: the request it decides on: {seen}",
                rt.label
            );
            let (status, _, made) = send(&app, as_("alice", "deny-other-end-user")).await;
            assert_eq!(status, StatusCode::OK, "{}: alice chains her own file into {uri}: {made}", rt.label);
        }
    }
}

/// A route's deployment that runs a row of its own reads the image once more,
/// and asks the hook once more. A hook that fails then says nothing against the
/// request, on a route as anywhere: it is told when to come back, and the next
/// one is served.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_access_that_fails_for_a_deployments_own_row_is_no_refusal() {
    if !installed("python3") {
        return;
    }
    let (app, _a) = app(vec![hook("second_time.py", None, "python", json!({}))]).await;
    let (auth, asked) = (bearer(), "mock/base64-refs-image");
    let id = kept_image(&app, &auth, "alice").await;
    let routes =
        json!({ "routes": [{ "model": asked, "strategy": "fallback", "deployments": [{ "provider": "mock", "model": "mock/multipart-refs-image" }] }] });
    let saved = Request::put("/v1/admin/routes")
        .header("content-type", "application/json")
        .header("authorization", &auth)
        .body(Body::from(routes.to_string()))
        .unwrap();
    let (status, _, body) = send(&app, saved).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ask = || {
        post(
            "/v1/images/generations",
            json!({ "model": asked, "prompt": "reuse", "reference_images": [{ "type": "generation", "value": id, "role": "init" }] }),
            &[("authorization", &auth)],
        )
    };
    let (status, headers, body) = send(&app, ask()).await;
    assert_eq!((status, error_of(&body).0, body["error"]["retryable"].as_bool()), (StatusCode::SERVICE_UNAVAILABLE, "hook_failed", Some(true)), "{body}");
    assert!(headers.contains_key("retry-after"), "{headers:?}");
    let (status, _, body) = send(&app, ask()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

// ─── routes: the route groups a hook runs on ─────────────────────────────────

/// A request to each hooked route as the master key, with the group a hook
/// entry's `routes:` names it by (docs/hooks.md). The bodies needn't be
/// valid: a hook that runs refuses them before litegen reads them.
fn one_request_per_hooked_route() -> Vec<(&'static str, Request<Body>)> {
    let auth = bearer();
    let to = |path: &str| post(path, json!({}), &[("authorization", auth.as_str())]);
    let convert = Request::post("/v1/utils/models3d/convert?from=glb&to=obj")
        .header("authorization", auth.as_str())
        .header("content-type", "model/gltf-binary")
        .body(Body::from(vec![0u8; 16]))
        .unwrap();
    vec![
        ("generations", to("/v1/images/generations")),
        ("generations", to("/v1/images/segmentations")),
        ("generations", to("/v1/videos/generations")),
        ("generations", to("/v1/models3d/generations")),
        ("cost", to("/v1/images/cost")),
        ("cost", to("/v1/videos/cost")),
        ("cost", to("/v1/models3d/cost")),
        ("status", get("/v1/videos/litegen-vid-none")),
        ("status", get("/v1/models3d/litegen-3d-none")),
        ("convert", convert),
        ("files", get("/v1/generations/litegen-img-none/assets/0")),
        ("jobs", get("/v1/generations/litegen-img-none")),
        ("jobs", bare("PATCH", "/v1/generations/litegen-img-none", &[("authorization", &auth)])),
        ("jobs", bare("DELETE", "/v1/generations/litegen-img-none", &[("authorization", &auth)])),
        ("jobs", to("/v1/generations/litegen-img-none/revoke-links")),
        ("jobs", to("/v1/uploads")),
    ]
}

/// A request with no body.
fn bare(method: &str, path: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    req.body(Body::empty()).unwrap()
}

/// Every route group, as `routes:` names them.
const GROUPS: [&str; 6] = ["generations", "cost", "status", "convert", "files", "jobs"];

/// The hooked routes `app`'s hooks refused, as `METHOD /path`.
async fn routes_refused_by_hooks(app: &Router) -> Vec<String> {
    let mut refused = Vec::new();
    for (_, req) in one_request_per_hooked_route() {
        let route = format!("{} {}", req.method(), req.uri().path());
        let (_, _, body) = send(app, req).await;
        if error_of(&body).0 == "refused_by_hook" {
            refused.push(route);
        }
    }
    refused
}

/// The bug this option fixes: the dashboard's Playground asks `/cost` for a
/// price after each pause in typing, so a paid moderation or logging hook
/// was billed for every one. Limited to generations, it never sees a price
/// check, and litegen answers the quote itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hook_limited_to_generations_never_sees_a_price_check() {
    if !installed("python3") {
        return;
    }
    let (app, _a) = app(vec![hook("refuse_all.py", None, "python", json!({ "routes": ["generations"] }))]).await;
    let auth = bearer();
    let (status, _, quote) = send(&app, post("/v1/images/cost", image("a fox"), &[("authorization", &auth)])).await;
    assert_eq!((status, error_of(&quote).0), (StatusCode::OK, ""), "litegen's own quote: {quote}");
    let (status, _, body) = send(&app, post("/v1/images/generations", image("a fox"), &[("authorization", &auth)])).await;
    assert_eq!((status, error_of(&body).0), (StatusCode::FORBIDDEN, "refused_by_hook"), "the generation reaches the hook: {body}");
}

/// Each hooked route is in exactly one group, the one docs/hooks.md gives
/// it: a hook naming one group refuses that group's routes and no other's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hook_runs_only_on_the_route_groups_it_names() {
    if !installed("python3") {
        return;
    }
    for group in GROUPS {
        let (app, _a) = app(vec![hook("refuse_all.py", None, "python", json!({ "routes": [group] }))]).await;
        let wanted: Vec<String> =
            one_request_per_hooked_route().into_iter().filter(|(g, _)| *g == group).map(|(_, req)| format!("{} {}", req.method(), req.uri().path())).collect();
        assert_eq!(routes_refused_by_hooks(&app).await, wanted, "the routes a hook with routes: [{group}] refused");
    }
}

/// Without `routes:` a hook runs on every hooked route but the `jobs`. A
/// narrower default would send a custom-auth hook's callers' price checks,
/// status polls and file fetches to litegen without the key the hook injects.
/// A wider one would show a hook written before the group the dashboard's
/// reads of a generation, which the shipped `custom_auth.py` refuses: they
/// carry a session, not a token.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hook_without_routes_runs_on_every_group_but_the_jobs() {
    if !installed("python3") {
        return;
    }
    let (app, _a) = app(vec![hook("refuse_all.py", None, "python", json!({}))]).await;
    let every: Vec<String> =
        one_request_per_hooked_route().into_iter().filter(|(g, _)| *g != "jobs").map(|(_, req)| format!("{} {}", req.method(), req.uri().path())).collect();
    assert_eq!(routes_refused_by_hooks(&app).await, every);
}

/// A caller on custom auth can do what a `generate` key can with the
/// generations it made, once the hook names `jobs`: read one (an image that
/// ran on after its request is found nowhere else), withdraw its links, cancel
/// and delete it, and make a link that takes an input file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn custom_auth_that_names_jobs_covers_what_a_key_does_with_its_generations() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "routes": GROUPS })).await;
        let id = kept_image(&app, &bearer(), "alice").await;
        let one = format!("/v1/generations/{id}");
        assert_eq!(send(&app, bare("GET", &one, &[])).await.0, StatusCode::UNAUTHORIZED, "{}: no key, no hook", rt.label);
        let inject = [("x-test-action", "inject")];
        let (status, _, body) = send(&app, bare("GET", &one, &inject)).await;
        assert_eq!((status, &body["status"]), (StatusCode::OK, &json!("completed")), "{}: {body}", rt.label);
        let (status, _, body) = send(&app, bare("POST", "/v1/uploads", &inject)).await;
        assert_eq!(status, StatusCode::CREATED, "{}: {body}", rt.label);
        let (status, _, body) = send(&app, bare("POST", &format!("{one}/revoke-links"), &inject)).await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", rt.label);
        // Cancelling a finished one is refused by its state, not for want of a key.
        let cancel = Request::patch(&one).header("content-type", "application/json").header("x-test-action", "inject");
        let (status, _, body) = send(&app, cancel.body(Body::from(r#"{"status":"cancelled"}"#)).unwrap()).await;
        assert_eq!((status, &body["error"]["code"]), (StatusCode::CONFLICT, &json!("generation_finished")), "{}: {body}", rt.label);
        let (status, _, body) = send(&app, bare("DELETE", &one, &inject)).await;
        assert!(status.is_success(), "{}: {status} {body}", rt.label);
    }
}

/// `routes:` limits `post_call` as it does `pre_call`: a tagging hook limited
/// to generations leaves a price check's answer as litegen made it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_post_call_limited_to_generations_leaves_a_price_check_alone() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "routes": ["generations"] })).await;
        let auth = bearer();
        let tag = [("authorization", auth.as_str()), ("x-test-post", "tag")];
        let (status, headers, quote) = send(&app, post("/v1/images/cost", image("a fox"), &tag)).await;
        assert_eq!(status, StatusCode::OK, "{}: {quote}", rt.label);
        assert_eq!((headers.get("x-hooked"), quote.get("hooked")), (None, None), "{}: post_call ran on a price check: {quote}", rt.label);
        let (status, headers, made) = send(&app, post("/v1/images/generations", image("a fox"), &tag)).await;
        assert_eq!((status, headers.get("x-hooked").and_then(|v| v.to_str().ok())), (StatusCode::OK, Some(rt.label)), "{}: {made}", rt.label);
    }
}

/// `routes:` never limits `file_access`, which is asked wherever a stored
/// file is about to be read (docs/hooks.md): a hook naming only `cost` still
/// decides on the file route and on a stored file a new job reads. Were it
/// limited by the request's group, a file rule that names `files` alone
/// would let a customer chain another customer's file into a generation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn routes_never_limits_file_access() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "routes": ["cost"] })).await;
        let auth = bearer();
        let id = kept_image(&app, &auth, "alice").await;
        let deny = [("authorization", auth.as_str()), ("x-test-file", "deny-false")];
        let (status, _, body) = send(&app, file_get(&id, &deny)).await;
        assert_eq!((status, error_of(&body).0), (StatusCode::FORBIDDEN, "refused_by_hook"), "{}: the file route: {body}", rt.label);
        let reuse =
            json!({ "model": "mock/base64-refs-image", "prompt": "reuse", "reference_images": [{ "type": "generation", "value": id, "role": "init" }] });
        let (status, _, body) = send(&app, post("/v1/images/generations", reuse, &deny)).await;
        assert_eq!((status, error_of(&body).0), (StatusCode::FORBIDDEN, "refused_by_hook"), "{}: a stored file a new job reads: {body}", rt.label);
    }
}

/// The body `pre_call` sees on each hooked route: a POST's, except the
/// converter's upload, which streams through unread; a GET has none. The
/// route groups decide it, as they decide where a hook runs, so this pins
/// it route by route. Every POST sends the same JSON, the converter's too,
/// so a body the hook layer read would show.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pre_call_sees_the_body_of_each_hooked_post_but_the_converters() {
    let probe = json!({ "probe": 1 });
    let unread = Value::Null;
    let expected: Vec<(String, Value)> = [
        ("POST /v1/images/generations", &probe),
        ("POST /v1/images/segmentations", &probe),
        ("POST /v1/videos/generations", &probe),
        ("POST /v1/models3d/generations", &probe),
        ("POST /v1/images/cost", &probe),
        ("POST /v1/videos/cost", &probe),
        ("POST /v1/models3d/cost", &probe),
        ("GET /v1/videos/litegen-vid-none", &unread),
        ("GET /v1/models3d/litegen-3d-none", &unread),
        ("POST /v1/utils/models3d/convert", &unread),
        ("GET /v1/generations/litegen-img-none/assets/0", &unread),
        ("GET /v1/generations/litegen-img-none", &unread),
        ("PATCH /v1/generations/litegen-img-none", &unread),
        ("DELETE /v1/generations/litegen-img-none", &unread),
        ("POST /v1/generations/litegen-img-none/revoke-links", &probe),
        ("POST /v1/uploads", &probe),
    ]
    .into_iter()
    .map(|(route, body)| (route.to_string(), body.clone()))
    .collect();
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({ "routes": GROUPS })).await;
        let mut seen = Vec::new();
        for (_, sample) in one_request_per_hooked_route() {
            let route = format!("{} {}", sample.method(), sample.uri().path());
            let req = Request::builder()
                .method(sample.method().clone())
                .uri(sample.uri().clone())
                .header("authorization", bearer())
                .header("x-test-action", "report");
            let req = if sample.method() == axum::http::Method::POST {
                req.header("content-type", "application/json").body(Body::from(probe.to_string()))
            } else {
                req.body(Body::empty())
            };
            let (status, _, answer) = send(&app, req.unwrap()).await;
            assert_eq!(status, StatusCode::IM_A_TEAPOT, "{}: {route}: {answer}", rt.label);
            let view: Value = serde_json::from_str(error_of(&answer).1).unwrap();
            seen.push((route, view["body"].clone()));
        }
        assert_eq!(seen, expected, "{}: the body pre_call saw on each hooked route", rt.label);
    }
}

/// A hook is shown OpenAI's form for an edit as the request litegen makes of it, and what it changes is what runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hook_sees_an_openai_edit_as_a_request() {
    for rt in runtimes() {
        let (app, _a) = behaviour_app(rt, json!({})).await;
        let file = png(8, 8, false);
        let mut body = b"--b7\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nmock/inpainting-image\r\n--b7\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\na fox\r\n--b7\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
        body.extend_from_slice(&file);
        body.extend_from_slice(b"\r\n--b7--\r\n");
        let req = Request::post("/v1/images/edits")
            .header("content-type", "multipart/form-data; boundary=b7")
            .header("authorization", format!("Bearer {KEY}"))
            .header("x-test-action", "rewrite-prompt")
            .body(Body::from(body))
            .unwrap();
        let (status, _, resp) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{}: {resp}", rt.label);
        let asked = stored_request(&app, resp["id"].as_str().unwrap()).await;
        assert_eq!(asked["prompt"], "a fox (hooked)", "{}: {asked}", rt.label);
        assert_eq!(asked["reference_images"][0]["role"], "init", "{}: {asked}", rt.label);
    }
}
