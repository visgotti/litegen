//! LiteGen's MCP endpoints over the real route table: `/mcp` (the AI API) and
//! `/admin/mcp` (the management API), on both protocol revisions clients use.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use litegen::config::Mode;
use mcp_support::{Mcp, CURRENT, LEGACY};
use serde_json::json;
use tower::ServiceExt;

use crate::{harness, mcp_support};

const AI_INSTRUCTIONS: &str = "LiteGen generates images, video and 3D models";
const ADMIN_INSTRUCTIONS: &str = "LiteGen management";

fn initialize_params() -> serde_json::Value {
    json!({ "protocolVersion": LEGACY, "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } })
}

// ─── Task 1: the two endpoints answer ─────────────────────────────────────────

#[tokio::test]
async fn initialize_answers_on_both_endpoints_legacy() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;

    let ai = Mcp::new(&app, "/mcp").legacy().ok("initialize", initialize_params()).await;
    assert_eq!(ai["serverInfo"]["name"], "litegen");
    assert!(ai["instructions"].as_str().unwrap().starts_with(AI_INSTRUCTIONS), "{ai}");

    let admin = Mcp::new(&app, "/admin/mcp").legacy().ok("initialize", initialize_params()).await;
    assert_eq!(admin["serverInfo"]["name"], "litegen");
    assert!(admin["instructions"].as_str().unwrap().starts_with(ADMIN_INSTRUCTIONS), "{admin}");
}

#[tokio::test]
async fn discover_answers_on_current_protocol() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;

    let result = Mcp::new(&app, "/mcp").ok("server/discover", json!({})).await;
    assert!(result["instructions"].as_str().unwrap().starts_with(AI_INSTRUCTIONS), "{result}");
    let versions: Vec<&str> = result["supportedVersions"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(versions.contains(&CURRENT), "{versions:?}");
}

#[tokio::test]
async fn get_is_405() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let req = Request::builder().method("GET").uri("/mcp").header("host", "localhost").header("accept", "text/event-stream").body(Body::empty()).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn disabled_endpoints_are_404() {
    let (app, _db, _dir) = mcp_support::app(|c| c.mcp.enabled = false).await;
    assert_eq!(Mcp::new(&app, "/mcp").rpc("server/discover", json!({})).await.status, StatusCode::NOT_FOUND);

    let (app, _db, _dir) = mcp_support::app(|c| c.mcp.admin_enabled = false).await;
    assert_eq!(Mcp::new(&app, "/admin/mcp").rpc("server/discover", json!({})).await.status, StatusCode::NOT_FOUND);
    assert_eq!(Mcp::new(&app, "/mcp").rpc("server/discover", json!({})).await.status, StatusCode::OK);
}

// ─── Task 2: who is calling ───────────────────────────────────────────────────

#[tokio::test]
async fn hosted_without_credentials_is_401_with_challenge() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::Hosted).await;
    let rpc = Mcp::new(&app, "/mcp").rpc("server/discover", json!({})).await;
    assert_eq!(rpc.status, StatusCode::UNAUTHORIZED, "{}", rpc.body);
    let challenge = rpc.headers.get("www-authenticate").and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(challenge.starts_with("Bearer"), "www-authenticate: {challenge:?}");
}

#[tokio::test]
async fn invalid_key_is_401() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let rpc = Mcp::new(&app, "/mcp").bearer("sk_live_nope").rpc("server/discover", json!({})).await;
    assert_eq!(rpc.status, StatusCode::UNAUTHORIZED, "{}", rpc.body);
}

#[tokio::test]
async fn valid_key_initializes() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read").await;
    let result = Mcp::new(&app, "/mcp").bearer(&key).legacy().ok("initialize", initialize_params()).await;
    assert_eq!(result["serverInfo"]["name"], "litegen");
}

#[tokio::test]
async fn session_cookie_is_ignored() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::Hosted).await;
    let cookie = mcp_support::signup_cookie(&app).await;
    let rpc = Mcp::new(&app, "/mcp").header("cookie", &cookie).rpc("server/discover", json!({})).await;
    assert_eq!(rpc.status, StatusCode::UNAUTHORIZED, "a session cookie must not authenticate MCP: {}", rpc.body);
}

#[tokio::test]
async fn foreign_origin_is_403() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let rpc = Mcp::new(&app, "/mcp").header("origin", "https://evil.example").rpc("server/discover", json!({})).await;
    assert_eq!(rpc.status, StatusCode::FORBIDDEN, "{}", rpc.body);
    // Non-browser clients send no Origin at all and pass.
    assert_eq!(Mcp::new(&app, "/mcp").rpc("server/discover", json!({})).await.status, StatusCode::OK);
}

#[tokio::test]
async fn public_host_passes_and_foreign_host_is_403() {
    let (app, _db, _dir) = mcp_support::app(|c| c.server.public_base_url = Some("https://app.example.com/api".into())).await;
    let ok = Mcp::new(&app, "/mcp").host("app.example.com").rpc("server/discover", json!({})).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    let origin_ok = Mcp::new(&app, "/mcp").host("app.example.com").header("origin", "https://app.example.com").rpc("server/discover", json!({})).await;
    assert_eq!(origin_ok.status, StatusCode::OK, "the public origin itself is allowed: {}", origin_ok.body);
    let foreign = Mcp::new(&app, "/mcp").host("evil.example").rpc("server/discover", json!({})).await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN, "{}", foreign.body);
}

#[tokio::test]
async fn unknown_toolset_is_400() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let rpc = Mcp::new(&app, "/mcp?toolsets=images,nope").rpc("server/discover", json!({})).await;
    assert_eq!(rpc.status, StatusCode::BAD_REQUEST, "{}", rpc.body);
    let body: serde_json::Value = serde_json::from_str(&rpc.body).unwrap();
    assert_eq!(body["error"]["code"], "unknown_toolset");
    assert!(body["error"]["message"].as_str().unwrap().contains("'nope'"), "{body}");
}

/// With `?toolset=keys` an agent had every tool there is, and whoever wrote it meant to give it a few.
#[tokio::test]
async fn a_misspelt_toolsets_is_refused_and_opens_nothing() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    for path in ["/mcp?toolset=images", "/admin/mcp?toolset=keys", "/admin/mcp?toolsets=keys&tool=create_api_key"] {
        let rpc = Mcp::new(&app, path).rpc("tools/list", json!({})).await;
        assert_eq!(rpc.status, StatusCode::BAD_REQUEST, "{path}: {}", rpc.body);
        let body: serde_json::Value = serde_json::from_str(&rpc.body).unwrap();
        assert_eq!(body["error"]["code"], "unknown_field", "{path}: {body}");
        assert!(body["error"]["message"].as_str().unwrap().ends_with("It takes: toolsets"), "{path}: {body}");
    }
    let few = Mcp::new(&app, "/admin/mcp?toolsets=keys&_=1766812345").tool_names().await;
    assert!(few.contains(&"create_api_key".to_string()) && few.len() < 30, "{few:?}");
}

// ─── Task 5: tools/list per credential ────────────────────────────────────────

/// How many tools of the AI endpoint a key can see: all but those of a person.
fn ai_tools_for_keys() -> usize {
    use litegen::mcp::{catalog::Gate, tool_registry, Surface};
    tool_registry().specs().iter().filter(|s| s.def.surfaces.includes(Surface::Ai) && !matches!(s.def.gate, Gate::User)).count()
}

#[tokio::test]
async fn ai_key_is_exactly_ai() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate").await;

    let ai = Mcp::new(&app, "/mcp").bearer(&key).tool_names().await;
    assert_eq!(ai.len(), ai_tools_for_keys(), "{ai:?}");
    for tool in ["generate_image", "list_models", "wait_for_generation", "get_my_limits"] {
        assert!(ai.contains(&tool.to_string()), "{tool} missing: {ai:?}");
    }
    assert!(!ai.contains(&"get_current_user".to_string()), "a key is not a signed-in user");

    let admin = Mcp::new(&app, "/admin/mcp").bearer(&key).tool_names().await;
    assert_eq!(admin, ["list_models", "get_current_key", "get_my_limits"], "nothing that manages");
}

#[tokio::test]
async fn default_key_lists_ai_and_admin_reads() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read").await;

    assert_eq!(Mcp::new(&app, "/mcp").bearer(&key).tool_names().await.len(), ai_tools_for_keys());
    let admin = Mcp::new(&app, "/admin/mcp").bearer(&key).tool_names().await;
    assert!(admin.contains(&"get_spend_report".to_string()), "{admin:?}");
    assert!(admin.contains(&"list_request_logs".to_string()), "{admin:?}");
    assert!(!admin.contains(&"create_api_key".to_string()), "{admin:?}");
    assert!(!admin.contains(&"set_org_limits".to_string()), "{admin:?}");
}

#[tokio::test]
async fn admin_key_lists_key_tools() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read,admin").await;
    let admin = Mcp::new(&app, "/admin/mcp").bearer(&key).tool_names().await;
    for tool in ["create_api_key", "revoke_api_key", "set_key_limits", "set_org_limits", "list_audit_log"] {
        assert!(admin.contains(&tool.to_string()), "{tool} missing: {admin:?}");
    }
    // Org, app and member management needs a signed-in user, even for an admin key.
    assert!(!admin.contains(&"list_orgs".to_string()), "{admin:?}");
}

#[tokio::test]
async fn toolsets_filter() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let names = Mcp::new(&app, "/mcp?toolsets=images").tool_names().await;
    assert_eq!(names, vec!["create_upload", "get_generation_asset", "estimate_image_cost", "generate_image", "segment_image", "wait_for_generation"]);
}

#[tokio::test]
async fn annotations_are_explicit() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mut tools = Mcp::new(&app, "/mcp").tools().await;
    tools.extend(Mcp::new(&app, "/admin/mcp").tools().await);
    assert!(tools.len() > 100, "dev mode should list nearly everything: {}", tools.len());
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        assert!(tool["title"].as_str().is_some_and(|t| !t.is_empty()), "{name} has no title");
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()), "{name} has no description");
        for hint in ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"] {
            assert!(tool["annotations"][hint].is_boolean(), "{name} lacks {hint}");
        }
    }
    let find = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap_or_else(|| panic!("{n} not listed")).clone();
    assert_eq!(find("revoke_api_key")["annotations"]["destructiveHint"], true);
    assert_eq!(find("estimate_image_cost")["annotations"]["readOnlyHint"], true);
    assert_eq!(find("generate_image")["annotations"]["readOnlyHint"], false);
    assert_eq!(find("generate_image")["annotations"]["openWorldHint"], true);
    assert_eq!(find("wait_for_generation")["annotations"]["readOnlyHint"], true);
    assert_eq!(find("generate_3d_model")["title"], "Generate 3D model");
    // OpenAPI text is cleaned of internal plan references before clients see it.
    for tool in &tools {
        let description = tool["description"].as_str().unwrap();
        assert!(!description.contains("Live:") && !description.contains("```"), "{}: {description}", tool["name"]);
        assert!(description.chars().count() <= 1_200, "{} description is {} chars", tool["name"], description.len());
    }
}

#[tokio::test]
async fn legacy_and_current_protocols_list_tools() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read").await;

    let legacy = Mcp::new(&app, "/mcp").bearer(&key).legacy();
    legacy.ok("initialize", initialize_params()).await;
    let legacy_names = legacy.tool_names().await;
    let current_names = Mcp::new(&app, "/mcp").bearer(&key).tool_names().await;
    assert_eq!(legacy_names, current_names);
    assert_eq!(current_names.len(), ai_tools_for_keys());
}

// ─── Task 6: tools/call through the API router ────────────────────────────────

fn text_of(result: &serde_json::Value) -> String {
    result["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "text").filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
}

/// What a result says beside its data. It is in the data: a client that shows
/// the model the structured copy alone (Claude Code) drops any other text.
fn notes_of(result: &serde_json::Value) -> String {
    let notes = &result["structuredContent"]["_notes"];
    let said = notes.as_array().into_iter().flatten().filter_map(|n| n.as_str()).collect::<Vec<_>>().join("\n");
    let as_text: serde_json::Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap_or("null")).unwrap_or_default();
    assert_eq!(&as_text["_notes"], notes, "the text copy says the same");
    said
}

fn is_error(result: &serde_json::Value) -> bool {
    result["isError"].as_bool().unwrap_or(false)
}

#[tokio::test]
async fn generate_image_with_mock_returns_data() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read").await;
    let result =
        Mcp::new(&app, "/mcp").bearer(&key).call("generate_image", json!({ "model": "mock/image-gen", "prompt": "a red cube", "preview": false })).await;
    assert!(!is_error(&result), "{result}");
    let first = &result["structuredContent"]["data"][0];
    assert!(first.get("url").is_some() || first.get("b64_json").is_some(), "{result}");
    // The text block carries the same JSON, for clients that read only text.
    let text: serde_json::Value = serde_json::from_str(text_of(&result).lines().next().unwrap()).unwrap();
    assert_eq!(text["model"], result["structuredContent"]["model"]);
}

#[tokio::test]
async fn get_model_with_slash_id() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let models = mcp.call("list_models", json!({ "media_type": "image", "all": true })).await;
    let id = models["structuredContent"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .find(|id| id.contains('/') && !id.starts_with("mock/"))
        .expect("a catalog id with a slash")
        .to_string();
    let result = mcp.call("get_model", json!({ "id": id })).await;
    assert!(!is_error(&result), "{result}");
    assert_eq!(result["structuredContent"]["id"], id.as_str());
}

#[tokio::test]
async fn bad_arguments_return_api_error() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let rpc = Mcp::new(&app, "/mcp").rpc("tools/call", json!({ "name": "generate_image", "arguments": { "model": "mock/image-gen", "prompt": 5 } })).await;
    assert!(rpc.error.is_none(), "a bad argument is a tool error, not a protocol error: {}", rpc.body);
    let result = rpc.result.unwrap();
    assert!(is_error(&result), "{result}");
    assert!(text_of(&result).starts_with("HTTP 4"), "{result}");
}

#[tokio::test]
async fn unknown_model_is_api_error() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let result = Mcp::new(&app, "/mcp").call("generate_image", json!({ "model": "nope/nope", "prompt": "x" })).await;
    assert!(is_error(&result), "{result}");
    let code = result["structuredContent"]["error"]["code"].as_str().expect("the API's error code").to_string();
    assert!(text_of(&result).contains(&code), "{result}");
}

#[tokio::test]
async fn hidden_tool_call_is_refused() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate").await;
    let result = Mcp::new(&app, "/admin/mcp").bearer(&key).call("list_request_logs", json!({})).await;
    assert!(is_error(&result), "{result}");
    assert_eq!(text_of(&result), "Unknown tool: list_request_logs");
}

#[tokio::test]
async fn budget_is_enforced_through_mcp() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let admin_key = mcp_support::create_key(&app, "generate,read,admin").await;
    let (key_id, key) = mcp_support::create_key_with_id(&app, "generate").await;

    let set = Mcp::new(&app, "/admin/mcp").bearer(&admin_key).call("set_key_limits", json!({ "id": key_id, "max_budget_usd": 0.0000001 })).await;
    assert!(!is_error(&set), "{set}");

    let result = Mcp::new(&app, "/mcp").bearer(&key).call("generate_image", json!({ "model": "mock/expensive-image", "prompt": "x", "preview": false })).await;
    assert!(is_error(&result), "{result}");
    assert!(text_of(&result).contains("budget_exceeded"), "{result}");
}

/// Claude Code saves a result over 50,000 characters to a file instead of
/// showing it, and a hub alone has hundreds of models. The list stays under
/// that by saying less about each model, never by leaving one out.
#[tokio::test]
async fn list_models_fits() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let listed = async |args: serde_json::Value| {
        let result = mcp.call("list_models", args).await;
        assert!(!is_error(&result), "{result}");
        (text_of(&result).len(), result["structuredContent"].clone())
    };
    let every = |list: &serde_json::Value, field: &str| list["data"].as_array().unwrap().iter().all(|m| !m[field].is_null());

    let (chars, fal) = listed(json!({ "all": true, "provider": "fal" })).await;
    let models = fal["data"].as_array().unwrap();
    assert!(models.len() > 200 && models.iter().all(|m| m["id"].as_str().unwrap().starts_with("fal/")), "{} models", models.len());
    assert!(chars <= 45_000, "{chars} characters");
    assert!(every(&fal, "name") && every(&fal, "base_cost_usd") && every(&fal, "media_type"), "{}", fal["data"][0]);
    assert!(fal["_compact"].as_str().unwrap().contains("media_type"), "how to see the descriptions: {}", fal["_compact"]);

    // One medium of one provider has room for the descriptions.
    let (chars, videos) = listed(json!({ "all": true, "provider": "fal", "media_type": "video" })).await;
    assert!(chars <= 45_000 && every(&videos, "description"), "{chars} characters: {}", videos["data"][0]);

    // The whole catalog goes over it, and is all there.
    let (chars, all) = listed(json!({ "all": true })).await;
    let registry = litegen::capabilities::CapabilityRegistry::shipped();
    assert_eq!(all["data"].as_array().unwrap().len(), registry.served().len());
    assert!(all["_truncated"].is_null() && chars <= 100_000, "{chars} characters");
}

fn model_ids(result: &serde_json::Value) -> Vec<String> {
    let data = result["structuredContent"]["data"].as_array().unwrap_or_else(|| panic!("a model list: {result}"));
    data.iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
}

/// A list is made in a turn, two at a time for one organization, and a call
/// takes one for all it makes of the list: many at once wait for one another,
/// and each has its answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_lists_asked_for_at_once_take_turns() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read,admin").await;
    let mcp = Mcp::new(&app, "/admin/mcp").bearer(&key);
    // The key's own entry is written after the answer that brought the key.
    while mcp.call("list_audit_log", json!({})).await["structuredContent"]["data"] == json!([]) {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let calls = (0..8).map(|n| mcp.call(["list_api_keys", "list_audit_log"][n % 2], json!({})));
    let results = tokio::time::timeout(std::time::Duration::from_secs(20), futures::future::join_all(calls)).await.expect("none waits for itself");
    for result in results {
        assert!(!is_error(&result) && !result["structuredContent"]["data"].as_array().unwrap().is_empty(), "{result}");
    }
}

/// An agent picks a model from this list to generate with, so by default it
/// holds only the ones that would work: the key allows them and their
/// provider is set up. `all: true` lists the rest, marked.
#[tokio::test]
async fn list_models_offers_only_what_the_caller_can_use_now() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (id, key) = mcp_support::create_key_with_id(&app, "generate").await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&key);

    let usable = model_ids(&mcp.call("list_models", json!({})).await);
    assert!(usable.contains(&"mock/image-gen".to_string()), "{usable:?}");
    assert!(usable.iter().all(|m| m.starts_with("mock/")), "only the mock provider is set up: {usable:?}");

    let all = mcp.call("list_models", json!({ "all": true })).await;
    let entries = all["structuredContent"]["data"].as_array().unwrap();
    let openai = entries.iter().find(|m| m["id"].as_str().unwrap().starts_with("openai/")).expect("all: true lists every model");
    assert_eq!(openai["is_available"], false, "{openai}");
    assert!(model_ids(&mcp.call("list_models", json!({ "available": false })).await).len() > usable.len(), "an explicit argument is sent as given");

    let admin = mcp_support::create_key(&app, "generate,read,admin").await;
    let set = Mcp::new(&app, "/admin/mcp").bearer(&admin).call("set_key_limits", json!({ "id": id, "allowed_models": ["mock/visual-image-gen"] })).await;
    assert!(!is_error(&set), "{set}");
    assert_eq!(model_ids(&mcp.call("list_models", json!({})).await), ["mock/visual-image-gen"], "the key's own allowlist");
}

/// A model whose provider has a key, but not the setting the model needs
/// beside it, would refuse every request: it isn't offered, and among all the
/// models it says what it lacks.
#[tokio::test]
async fn list_models_leaves_out_a_model_whose_setting_is_missing() {
    let key = json!({ "key_id": "AKIAGATEWAY", "key_secret": "s", "region": "us-west-2" });
    let (app, _db, _dir) = mcp_support::app(|c| {
        c.providers.insert("bedrock".into(), serde_json::from_value(key).unwrap());
    })
    .await;
    let mcp = Mcp::new(&app, "/mcp");
    let usable = model_ids(&mcp.call("list_models", json!({ "provider": "bedrock" })).await);
    assert!(usable.contains(&"bedrock/stability.sd3-5-large-v1:0".to_string()), "{usable:?}");
    assert!(!usable.contains(&"bedrock/luma.ray-v2:0".to_string()), "{usable:?}");

    let all = mcp.call("list_models", json!({ "provider": "bedrock", "all": true })).await;
    let ray = all["structuredContent"]["data"].as_array().unwrap().iter().find(|m| m["id"] == "bedrock/luma.ray-v2:0").expect("all: true lists every model");
    assert_eq!((&ray["is_available"], &ray["needs_setting"]), (&json!(false), &json!("s3_output_uri")), "{ray}");
    let refused = mcp.call("generate_video", json!({ "model": "bedrock/luma.ray-v2:0", "prompt": "x" })).await;
    assert!(is_error(&refused) && text_of(&refused).contains("provider_not_configured") && text_of(&refused).contains("s3_output_uri"), "{refused}");
}

/// The list is what an agent chooses from, so each model is a line of facts
/// with its price; `get_model` has the rest. Whole entries cost an agent about
/// 2,000 characters a model.
#[tokio::test]
async fn list_models_is_a_short_list_to_choose_from() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let result = Mcp::new(&app, "/mcp").call("list_models", json!({})).await;
    let models = result["structuredContent"]["data"].as_array().unwrap();
    assert!(models.len() > 20, "{}", models.len());
    let kept = [
        "id",
        "name",
        "description",
        "provider",
        "media_type",
        "task",
        "status",
        "replaced_by",
        "is_available",
        "base_cost_usd",
        "tags",
        "needs_image",
        "usd_per_second",
        "default_seconds",
    ];
    // What nearly every model says is said once, for all of them.
    assert!(result["structuredContent"]["_compact"].as_str().unwrap().contains("unless it says otherwise"), "{result}");
    assert!(
        models.iter().any(|m| m["task"] == "segment") && models.iter().all(|m| m["task"] != "generate" && m["status"] != "active" && m["is_available"] != true)
    );
    // One that makes nothing from words alone says so, and a clip what its seconds cost.
    let one = |id: &str| models.iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("{id} isn't listed"));
    assert_eq!((&one("mock/remove-background")["needs_image"], &one("mock/image-gen")["needs_image"]), (&json!(true), &serde_json::Value::Null));
    let clip = one("mock/priced-video");
    assert_eq!((&clip["usd_per_second"], &clip["default_seconds"], &clip["base_cost_usd"]), (&json!(0.1), &json!(5.0), &json!(0.5)));
    for m in models {
        assert!(m["base_cost_usd"].is_number() && m["name"].is_string(), "{m}");
        let extra: Vec<&String> = m.as_object().unwrap().keys().filter(|k| !kept.contains(&k.as_str())).collect();
        assert!(extra.is_empty(), "{extra:?} belongs to get_model");
    }
    assert!(result["structuredContent"]["_compact"].as_str().unwrap().contains("get_model"), "{result}");
    let per_model = text_of(&result).len() / models.len();
    assert!(per_model < 500, "{per_model} characters a model");
}

/// An empty list says why it is empty and what to do, rather than leaving the
/// agent to guess.
#[tokio::test]
async fn an_empty_model_list_says_why() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (id, key) = mcp_support::create_key_with_id(&app, "generate").await;
    let admin = mcp_support::create_key(&app, "generate,read,admin").await;
    // The one model the key allows has no provider set up.
    Mcp::new(&app, "/admin/mcp").bearer(&admin).call("set_key_limits", json!({ "id": id, "allowed_models": ["openai/gpt-image-2"] })).await;
    let result = Mcp::new(&app, "/mcp").bearer(&key).call("list_models", json!({})).await;
    assert!(!is_error(&result), "{result}");
    assert!(model_ids(&result).is_empty(), "{result}");
    let said = notes_of(&result);
    assert!(said.contains("all: true") && said.contains("provider"), "{said}");
}

/// The two refusals an agent can answer by choosing another model name the
/// tool that lists the ones it may use.
#[tokio::test]
async fn a_model_the_caller_cannot_use_points_at_list_models() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (id, key) = mcp_support::create_key_with_id(&app, "generate").await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&key);

    let unset = mcp.call("generate_image", json!({ "model": "openai/gpt-image-2", "prompt": "x" })).await;
    assert!(is_error(&unset) && text_of(&unset).contains("provider_not_configured"), "{unset}");
    assert!(text_of(&unset).contains("list_models"), "{unset}");

    let admin = mcp_support::create_key(&app, "generate,read,admin").await;
    Mcp::new(&app, "/admin/mcp").bearer(&admin).call("set_key_limits", json!({ "id": id, "allowed_models": ["mock/visual-image-gen"] })).await;
    let refused = mcp.call("generate_image", json!({ "model": "mock/image-gen", "prompt": "x" })).await;
    assert!(is_error(&refused) && text_of(&refused).contains("model_not_allowed"), "{refused}");
    assert!(text_of(&refused).ends_with("allowlist. list_models shows the models you can use."), "{refused}");
}

/// The API's refusals name its routes and say in fields what an agent reads as text: here they name the tool, and say when
/// the call may be made again.
#[tokio::test]
async fn an_error_names_tools_and_says_what_may_be_sent_again() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let mcp = Mcp::new(&app, "/mcp");
    let refused = |tool: &'static str, args: serde_json::Value| {
        let mcp = &mcp;
        async move {
            let result = mcp.call(tool, args).await;
            assert!(is_error(&result), "{tool}: {result}");
            text_of(&result)
        }
    };
    let said = refused("generate_image", json!({ "model": "mock/video-gen", "prompt": "x" })).await;
    assert!(said.contains("generate_video") && !said.contains("/v1/"), "{said}");
    let said = refused("generate_video", json!({ "model": "mock/video-gen", "prompt": "x", "loop": true })).await;
    assert!(said.contains(r#"list_models {"supports": "loop"}"#) && !said.contains("/v1/"), "{said}");
    // Over HTTP these are headers, which no agent can send.
    for (theirs, ours) in [("user", "as `end_user`"), ("tag", "as `tags`"), ("idempotencyKey", "as `idempotency_key`")] {
        let said = refused("generate_image", json!({ "model": "mock/image-gen", "prompt": "x", theirs: "a" })).await;
        assert!(said.contains(ours) && !said.contains("header"), "{theirs}: {said}");
    }
    // It has named the model: the list of all of them would be a long way round.
    let said = refused("generate_image", json!({ "model": "gpt-image-2.6-flare", "prompt": "x" })).await;
    assert!(said.contains("Did you mean ") && said.contains("openai/gpt-image-2.6-flare") && !said.contains("list_models"), "{said}");
    let said = refused("generate_image", json!({ "model": "nothing-like-it", "prompt": "x" })).await;
    assert!(said.contains("list_models") && !said.contains("/v1/"), "{said}");
    let said = refused("generate_image", json!({ "model": "mock/rate-limited-image", "prompt": "wait=600000" })).await;
    assert!(said.contains("You can send it again"), "{said}");
}

#[tokio::test]
async fn generation_is_tagged_mcp() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read").await;
    let result = Mcp::new(&app, "/mcp")
        .bearer(&key)
        .call("generate_image", json!({ "model": "mock/image-gen", "prompt": "a red cube", "preview": false, "tags": ["campaign-7"] }))
        .await;
    assert!(!is_error(&result), "{result}");

    // The API writes a request's log row and its tags after responding, so
    // give that background write a moment.
    let mut groups: Vec<String> = Vec::new();
    for _ in 0..50 {
        let report = mcp_support::http_get(&app, "/v1/spend/report?group_by=tag", mcp_support::MASTER_KEY).await;
        groups = report["data"].as_array().unwrap().iter().filter_map(|r| r["group"].as_str().map(str::to_string)).collect();
        if groups.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(groups.contains(&"mcp".to_string()), "{groups:?}");
    assert!(groups.contains(&"campaign-7".to_string()), "{groups:?}");
}

// ─── Task 7: images, assets and mesh files ────────────────────────────────────

fn blocks<'a>(result: &'a serde_json::Value, kind: &str) -> Vec<&'a serde_json::Value> {
    result["content"].as_array().into_iter().flatten().filter(|c| c["type"] == kind).collect()
}

#[tokio::test]
async fn generate_image_includes_preview_and_link() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    // mock/visual-image-gen draws its picture (mock/image-gen's is one pixel);
    // 1024x1024 exercises the downscale.
    let result = Mcp::new(&app, "/mcp").call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "size": "1024x1024" })).await;
    assert!(!is_error(&result), "{result}");

    let images = blocks(&result, "image");
    assert!((1..=2).contains(&images.len()), "{result}");
    for image in images {
        assert_eq!(image["mimeType"], "image/jpeg");
        let bytes = base64::engine::general_purpose::STANDARD.decode(image["data"].as_str().unwrap()).unwrap();
        let decoded = image::load_from_memory(&bytes).expect("a decodable JPEG preview");
        assert!(decoded.width() <= 512 && decoded.height() <= 512, "{}x{}", decoded.width(), decoded.height());
    }
    if let Some(url) = result["structuredContent"]["data"][0]["url"].as_str() {
        let links = blocks(&result, "resource_link");
        assert!(links.iter().any(|l| l["uri"] == url), "a link to {url}: {result}");
    }
    // Base64 image data never floods the text the model reads.
    assert!(text_of(&result).len() < 20_000, "{}", text_of(&result).len());
}

/// The files a result embeds, decoded: `(uri, mime type, bytes)`.
fn embedded(result: &serde_json::Value) -> Vec<(String, String, Vec<u8>)> {
    use base64::Engine;
    blocks(result, "resource")
        .into_iter()
        .map(|b| {
            let r = &b["resource"];
            let bytes = base64::engine::general_purpose::STANDARD.decode(r["blob"].as_str().unwrap()).unwrap();
            (r["uri"].as_str().unwrap().to_string(), r["mimeType"].as_str().unwrap().to_string(), bytes)
        })
        .collect()
}

/// An image the vendor returns inline is kept on LiteGen, so the result links
/// the stored file: the agent has its URL without another call.
#[tokio::test]
async fn an_inline_image_comes_back_with_the_url_of_its_stored_file() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let result = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" })).await;
    assert!(!is_error(&result), "{result}");

    let id = result["structuredContent"]["id"].as_str().unwrap();
    let stored = mcp.call("list_generation_assets", json!({ "id": id })).await;
    let url = stored["structuredContent"]["data"][0]["url"].as_str().unwrap_or_else(|| panic!("the kept file: {stored}"));
    assert_eq!(result["structuredContent"]["data"][0]["url"], url, "{result}");
    assert!(blocks(&result, "resource_link").iter().any(|l| l["uri"] == url), "a link to {url}: {result}");
    assert!(result["structuredContent"]["data"][0].get("b64_json").is_none(), "the URL replaces the omitted base64: {result}");
    assert!(embedded(&result).is_empty(), "a linked file isn't embedded too: {result}");
}

/// Nothing of this image is stored anywhere, so the result is the only place
/// it can come back: whole, not only as a preview.
#[tokio::test]
async fn an_image_that_is_not_kept_comes_back_whole() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    for preview in [true, false] {
        let result =
            mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "keep_outputs": false, "preview": preview })).await;
        assert!(!is_error(&result), "{result}");
        let files = embedded(&result);
        assert_eq!(files.len(), 1, "preview {preview}: {result}");
        let (uri, mime, bytes) = &files[0];
        assert!(uri.starts_with("litegen://") && uri.ends_with(".png"), "{uri}");
        assert_eq!(mime, "image/png");
        let image = image::load_from_memory(bytes).expect("the image itself");
        assert_eq!((image.width(), image.height()), (512, 512), "full size");
        assert_eq!(blocks(&result, "image").len(), usize::from(preview), "{result}");
        assert!(!text_of(&result).contains("get_generation_asset"), "there is no stored copy to point at: {result}");
    }
}

/// An agent can't pass an image's bytes: a megabyte is over a million
/// characters of its context. It names the image, and LiteGen reads it.
#[tokio::test]
async fn segment_image_takes_the_image_by_generation_or_url() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "preview": false })).await;
    let id = made["structuredContent"]["id"].as_str().unwrap();
    let ask = |image: serde_json::Value| {
        let mut args = json!({ "model": "mock/segment-image", "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 64, "h": 64 }] });
        args.as_object_mut().unwrap().extend(image.as_object().unwrap().clone());
        args
    };

    let result = mcp.call("segment_image", ask(json!({ "image_generation_id": id }))).await;
    assert!(!is_error(&result), "{result}");
    let mask = image::load_from_memory(&embedded(&result)[0].2).unwrap();
    assert_eq!((mask.width(), mask.height()), (512, 512), "the mask of the image it named");

    // A URL is fetched as every reference is: public addresses only.
    // A picture written as a URL is the picture.
    let inline = {
        use base64::Engine as _;
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(litegen::providers::image::visual_mock::generate_visual_image_png("a knight"))
        )
    };
    let result = mcp.call("segment_image", ask(json!({ "image_url": inline }))).await;
    assert!(!is_error(&result), "{result}");
    let private = mcp.call("segment_image", ask(json!({ "image_url": "http://127.0.0.1:1/x.png" }))).await;
    assert!(is_error(&private) && text_of(&private).contains("image_url"), "{private}");
    let unknown = mcp.call("segment_image", ask(json!({ "image_generation_id": "litegen-img-nope" }))).await;
    assert!(is_error(&unknown) && text_of(&unknown).contains("litegen-img-nope"), "{unknown}");
    for wrong in [json!({}), json!({ "image_generation_id": id, "image_url": "https://example.com/x.png" })] {
        let refused = mcp.call("segment_image", ask(wrong)).await;
        assert!(is_error(&refused) && text_of(&refused).contains("exactly one of"), "{refused}");
    }
    let tools = mcp.tools().await;
    let schema = &tools.iter().find(|t| t["name"] == "segment_image").unwrap()["inputSchema"];
    assert!(!schema["required"].as_array().unwrap().iter().any(|r| r == "image"), "{schema}");
}

/// A file a call names (the asset to hand over, the image to
/// segment) is read into memory, so it takes its share of the room MCP has for
/// request bodies. With none left the call says so. What a call has made, and
/// may have paid for, is handed over whatever room there is.
#[tokio::test]
async fn a_file_an_agent_names_takes_its_share_of_the_servers_memory() {
    use futures::StreamExt;
    // Room for 16 MiB of messages.
    let (app, _db, dir) = mcp_support::app(|c| c.backpressure.max_in_flight = 1).await;
    let mcp = Mcp::new(&app, "/mcp");
    let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" })).await;
    assert_eq!((is_error(&made), blocks(&made, "image").len()), (false, 1), "{made}");
    let id = made["structuredContent"]["id"].as_str().unwrap();
    // Its file is larger than a call; what follows the picture in it is no
    // matter to whoever reads that.
    const A_CALL: usize = 32 * 1024;
    let kept = file_of(dir.path(), id).expect("the image is kept");
    std::fs::OpenOptions::new().write(true).open(kept).unwrap().set_len(4 * A_CALL as u64).unwrap();

    // All of it but what a call takes is another message's, which is still
    // arriving.
    let (arrived, has_arrived) = tokio::sync::oneshot::channel::<()>();
    let most = futures::stream::once(async { Ok::<_, std::io::Error>(vec![b' '; 16 * 1024 * 1024 - A_CALL]) });
    let rest = futures::stream::once(async move {
        let _ = arrived.send(());
        std::future::pending().await
    });
    let another = Request::post("/mcp").body(Body::from_stream(most.chain(rest))).unwrap();
    let another = tokio::spawn(app.clone().oneshot(another));
    has_arrived.await.unwrap();

    let asset = json!({ "id": id, "index": 0 });
    let cut = json!({ "model": "mock/segment-image", "image_generation_id": id, "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 9, "h": 9 }] });
    for (tool, args) in [("get_generation_asset", &asset), ("segment_image", &cut)] {
        let refused = mcp.call(tool, args.clone()).await;
        assert!(is_error(&refused) && text_of(&refused).contains("503"), "{tool}: {refused}");
    }
    let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a blue cube" })).await;
    assert_eq!((is_error(&made), blocks(&made, "image").len()), (false, 1), "{made}");

    another.abort();
    assert!(another.await.unwrap_err().is_cancelled());
    for (tool, args) in [("get_generation_asset", asset), ("segment_image", cut)] {
        let served = mcp.call(tool, args).await;
        assert!(!is_error(&served), "{tool}: {served}");
    }
}

/// A file that MCP hands over lies in memory until its reader has taken it, so
/// it keeps the room it has as long. An agent that asked for one again and
/// again, and read none of the answers, had them pile up without a bound.
#[tokio::test]
async fn a_file_an_agent_does_not_read_keeps_its_share_of_the_servers_memory() {
    // Room for 16 MiB of messages: twelve of it for files, and eight for one call.
    let (app, _db, dir) = mcp_support::app(|c| c.backpressure.memory_mb = Some(1)).await;
    let mcp = Mcp::new(&app, "/mcp");
    let id = a_picture(&mcp).await;
    const FILE: u64 = 5 * 1024 * 1024;
    std::fs::OpenOptions::new().write(true).open(file_of(dir.path(), &id).expect("the image is kept")).unwrap().set_len(FILE).unwrap();
    let asset = json!({ "name": "get_generation_asset", "arguments": { "id": id, "index": 0 } });

    let mut unread = Vec::new();
    for _ in 0..2 {
        let answer = mcp.answer("tools/call", asset.clone()).await;
        assert_eq!(answer.status(), StatusCode::OK);
        unread.push(answer);
    }
    let refused = mcp.ok("tools/call", asset.clone()).await;
    assert!(is_error(&refused) && text_of(&refused).contains("503"), "{}", text_of(&refused));
    assert!(!is_error(&mcp.call("list_models", json!({})).await), "what isn't a file has room");

    let length = unread[0].headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    assert!(length.is_some_and(|length| length > FILE), "a reader sees a cut one for what it is: {:?}", unread[0].headers());

    // Read or let go, it is free again.
    let read = axum::body::to_bytes(unread.remove(0).into_body(), usize::MAX).await.unwrap();
    assert!(read.len() as u64 > FILE);
    drop((read, unread));
    let patience = Instant::now() + Duration::from_secs(20);
    while is_error(&mcp.ok("tools/call", asset.clone()).await) {
        assert!(Instant::now() < patience, "its room never came back");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// An app's own bucket, whose server is a tenant's to write: it takes every
/// file, and answers a read of one with what it likes.
struct TheirBucket {
    /// The length it says a file has. Where it sends less, the rest never comes.
    says: Arc<AtomicU64>,
    /// How many files it has begun to send.
    begun: Arc<AtomicUsize>,
}

impl TheirBucket {
    /// The bucket of `app`'s one application from now on: every file read from
    /// it is `file`, of `content_type`.
    async fn of_the_app(app: &axum::Router, content_type: &'static str, file: &'static [u8]) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let bucket = Self { says: Arc::new(AtomicU64::new(file.len() as u64)), begun: Default::default() };
        let (says, begun) = (bucket.says.clone(), bucket.begun.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (says, begun) = (says.clone(), begun.clone());
                tokio::spawn(async move {
                    let (mut request, mut buffer) = (Vec::new(), vec![0u8; 64 * 1024]);
                    let mut wants = usize::MAX;
                    // The head, then as much of a body as it announces.
                    while request.len() < wants {
                        let Ok(read @ 1..) = socket.read(&mut buffer).await else { return };
                        request.extend_from_slice(&buffer[..read]);
                        if let (usize::MAX, Some(end)) = (wants, request.windows(4).position(|four| four == b"\r\n\r\n")) {
                            let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                            let length = head.lines().find_map(|line| line.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
                            wants = end + 4 + length.unwrap_or(0);
                        }
                    }
                    let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
                    let answer = async |head: String, body: &[u8], socket: &mut tokio::net::TcpStream| {
                        let head = format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
                        let _ = socket.write_all(&[head.as_bytes(), body].concat()).await;
                    };
                    let says = says.load(Ordering::SeqCst);
                    if request.starts_with("put ") {
                        answer("200 OK\r\nContent-Length: 0".into(), b"", &mut socket).await;
                    } else if request.contains("\r\nrange:") {
                        // Whether the file is there.
                        answer(format!("206 Partial Content\r\nContent-Range: bytes 0-0/{says}\r\nContent-Length: 1"), b"x", &mut socket).await;
                    } else {
                        answer(format!("200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {says}"), file, &mut socket).await;
                        begun.fetch_add(1, Ordering::SeqCst);
                        if says > file.len() as u64 {
                            std::future::pending::<()>().await;
                        }
                    }
                });
            }
        });
        let settings = json!({ "bucket_name": "theirs", "endpoint_url": at, "access_key_id": "AKIATEST", "secret_access_key": "secret" });
        let path = format!("/v1/apps/{}/storage", litegen::api::middleware::DEFAULT_APP_ID);
        let saved = Request::put(path).header("content-type", "application/json").body(Body::from(settings.to_string())).unwrap();
        let (status, _, body) = raw(app, saved).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        bucket
    }
}

/// What an app's own bucket is stored with.
fn a_secrets_key() -> Option<String> {
    use base64::Engine;
    Some(base64::engine::general_purpose::STANDARD.encode([7u8; 32]))
}

/// A picture made for the caller: its generation's id.
async fn a_picture(mcp: &Mcp<'_>) -> String {
    let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "preview": false })).await;
    assert!(!is_error(&made), "{made}");
    made["structuredContent"]["id"].as_str().unwrap().to_string()
}

/// What a bucket says of a file's length takes no room, and a file that doesn't
/// come keeps nobody waiting: a tenant runs the server behind their bucket, and
/// two such files would shut `/mcp` for everybody.
#[tokio::test]
async fn a_bucket_that_sends_nothing_keeps_nobody_out() {
    // Room for 16 MiB: twelve of it for files, and eight for one call.
    let (app, _db, _dir) = mcp_support::app(|c| {
        c.backpressure.max_in_flight = 1;
        c.secrets_key = a_secrets_key();
    })
    .await;
    let mcp = Mcp::new(&app, "/mcp");
    let ours = a_picture(&mcp).await;
    let bucket = TheirBucket::of_the_app(&app, "image/png", b"x").await;
    let theirs = a_picture(&mcp).await;

    // As much as one may be that is handed over: a longer one isn't begun.
    let mut reads = Vec::new();
    for mib in [8, 4] {
        bucket.says.store(mib * 1024 * 1024, Ordering::SeqCst);
        let (app, id, patience) = (app.clone(), theirs.clone(), Instant::now() + Duration::from_secs(20));
        reads.push(tokio::spawn(async move { Mcp::new(&app, "/mcp").call("get_generation_asset", json!({ "id": id, "index": 0 })).await }));
        while bucket.begun.load(Ordering::SeqCst) < reads.len() {
            assert!(Instant::now() < patience, "their file was never asked for");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // What it says has arrived too.
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    for (tool, args) in [("list_models", json!({})), ("get_generation_asset", json!({ "id": ours, "index": 0 }))] {
        let served = mcp.call(tool, args).await;
        assert!(!is_error(&served), "{tool}: {}", text_of(&served));
    }
    assert!(reads.iter().all(|read| !read.is_finished()), "neither file has come");
    reads.iter().for_each(tokio::task::JoinHandle::abort);
}

/// A file is handed over as one, whatever type its store gives it. Taken for
/// JSON, 64 MiB of `{"":0}` would be built into gigabytes, and a longer list
/// cut short.
#[tokio::test]
async fn a_file_that_is_called_json_is_handed_over_as_a_file() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|c| c.secrets_key = a_secrets_key()).await;
    let mcp = Mcp::new(&app, "/mcp");
    const FILE: &[u8] = br#"{"data":[1,2,3]}"#;
    let _bucket = TheirBucket::of_the_app(&app, "application/json", FILE).await;
    let id = a_picture(&mcp).await;
    let asset = mcp.call("get_generation_asset", json!({ "id": id, "index": 0 })).await;
    assert!(!is_error(&asset) && asset["structuredContent"].is_null(), "{asset}");
    assert_eq!(embedded(&asset).into_iter().map(|(_, _, bytes)| bytes).collect::<Vec<_>>(), [FILE], "{asset}");

    // And a mesh whose container is JSON.
    let triangle = base64::engine::general_purpose::STANDARD.encode("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    let by_url = mcp.call("convert_3d_model", json!({ "from": "obj", "to": "gltf", "source_url": format!("data:model/obj;base64,{}", triangle) })).await;
    assert!(!is_error(&by_url), "a file written as a URL is the file: {by_url}");
    let converted = mcp.call("convert_3d_model", json!({ "from": "obj", "to": "gltf", "data_base64": triangle })).await;
    assert!(!is_error(&converted) && converted["structuredContent"].is_null(), "{converted}");
    let files = embedded(&converted);
    assert_eq!(files.iter().map(|(_, mime, _)| mime.as_str()).collect::<Vec<_>>(), ["model/gltf+json"], "{converted}");
    let gltf: serde_json::Value = serde_json::from_slice(&files[0].2).unwrap();
    assert_eq!(gltf["asset"]["version"], "2.0", "{gltf}");
}

/// The file under `dir` that is named after generation `id`.
fn file_of(dir: &std::path::Path, id: &str) -> Option<std::path::PathBuf> {
    let mut entries = std::fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path());
    entries.find_map(|path| if path.is_dir() { file_of(&path, id) } else { path.to_string_lossy().contains(id).then_some(path) })
}

/// The next thing an agent does is edit what it made. By id that works on
/// every gateway; the file's URL is a private address on a local one, so that
/// refusal says to use the id, and the argument's own description does too.
#[tokio::test]
async fn an_agent_edits_the_image_it_just_made_by_its_id() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" })).await;
    let (id, url) = (made["structuredContent"]["id"].as_str().unwrap(), made["structuredContent"]["data"][0]["url"].as_str().unwrap());
    let edit = |kind: &str, value: &str| json!({ "model": "mock/base64-refs-image", "prompt": "make it blue", "reference_images": [{ "type": kind, "value": value, "role": "init" }] });

    let edited = mcp.call("generate_image", edit("generation", id)).await;
    assert!(!is_error(&edited), "{edited}");

    let by_url = mcp.call("generate_image", edit("url", url)).await;
    assert!(is_error(&by_url), "a loopback address is never fetched: {by_url}");
    assert!(text_of(&by_url).contains("\"type\": \"generation\""), "{by_url}");
    let elsewhere = mcp.call("generate_image", edit("url", "http://10.0.0.1/x.png")).await;
    assert!(is_error(&elsewhere) && !text_of(&elsewhere).contains("generation id"), "{elsewhere}");

    let tools = mcp.tools().await;
    let tool = tools.iter().find(|t| t["name"] == "generate_image").unwrap();
    let described = tool["inputSchema"]["properties"]["reference_images"]["items"]["properties"]["type"]["description"].as_str().unwrap_or_default();
    assert!(described.contains("generation id"), "{described:?}");
}

/// Masks are files, not text: their base64 never reaches the model's context.
/// What a result has to say beside its data, the parameters LiteGen dropped
/// and a replay, reaches the model whichever copy of the result it is shown.
#[tokio::test]
async fn a_result_says_what_it_has_to_in_its_data() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let ask = json!({ "model": "mock/base64-refs-image", "prompt": "x", "strict": false, "seed_typo": 3, "idempotency_key": "say-1", "preview": false });
    let first = mcp.call("generate_image", ask.clone()).await;
    assert!(!is_error(&first), "{first}");
    assert!(notes_of(&first).contains("seed_typo"), "{first}");
    let again = mcp.call("generate_image", ask).await;
    assert!(notes_of(&again).contains("replayed"), "{again}");
    let plain = mcp.call("generate_image", json!({ "model": "mock/base64-refs-image", "prompt": "y", "preview": false })).await;
    assert!(plain["structuredContent"].get("_notes").is_none(), "nothing to say: {plain}");
}

/// A picture on the user's machine never passes through the agent:
/// `create_upload` gives it the whole command that sends the file, and the
/// upload's id is then a reference, or the image to segment.
#[tokio::test]
async fn an_agent_uses_a_picture_from_its_users_machine() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let up = mcp.call("create_upload", json!({})).await;
    assert!(!is_error(&up), "{up}");
    let link = &up["structuredContent"];
    let (id, url) = (link["id"].as_str().unwrap(), link["upload_url"].as_str().unwrap());
    assert_eq!(link["command"], format!("curl --fail-with-body -T 'FILE' '{url}'"), "the whole command, but for the file");
    assert_eq!(link["reference"], json!({ "type": "upload", "value": id }), "what to pass after");
    let said = notes_of(&up);
    assert!(said.contains("command") && said.contains("reference_images") && said.contains("image_upload_id"), "{said}");
    let edit = json!({ "model": "mock/base64-refs-image", "prompt": "make it blue", "reference_images": [{ "type": "upload", "value": id, "role": "init" }] });

    let early = mcp.call("generate_image", edit.clone()).await;
    assert!(is_error(&early) && text_of(&early).contains("source_not_found"), "the file isn't there yet: {early}");

    // What the agent's shell then does.
    let mut png = Vec::new();
    image::RgbImage::from_pixel(96, 64, image::Rgb([200, 30, 30])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let sent = Request::put(&url[url.find("/v1/").unwrap()..]).body(Body::from(png)).unwrap();
    let (status, _, answer) = raw(&app, sent).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let edited = mcp.call("generate_image", edit).await;
    assert!(!is_error(&edited), "{edited}");
    let ask = json!({ "model": "mock/segment-image", "image_upload_id": id, "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 9, "h": 9 }] });
    let cut = mcp.call("segment_image", ask).await;
    assert!(!is_error(&cut), "{cut}");
    let mask = image::load_from_memory(&embedded(&cut)[0].2).unwrap();
    assert_eq!((mask.width(), mask.height()), (96, 64), "the mask of the picture sent");
}

#[tokio::test]
async fn segmentation_masks_come_back_as_files() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mut png = Vec::new();
    // Noise, so neither the photo nor the reply is trivially small.
    image::RgbImage::from_fn(640, 480, |x, y| image::Rgb([(x * 7 + y * 13) as u8, (x * 3) as u8, (y * 5) as u8]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let result = Mcp::new(&app, "/mcp")
        .call(
            "segment_image",
            json!({
                "model": "mock/segment-image",
                "image": base64::engine::general_purpose::STANDARD.encode(&png),
                "prompts": [{ "type": "box", "x": 10, "y": 20, "w": 300, "h": 200 }]
            }),
        )
        .await;
    assert!(!is_error(&result), "{result}");
    let files = embedded(&result);
    assert_eq!(files.len(), 1, "{result}");
    assert_eq!(files[0].1, "image/png");
    let mask = image::load_from_memory(&files[0].2).expect("a PNG mask");
    assert_eq!((mask.width(), mask.height()), (640, 480));
    let first = &result["structuredContent"]["masks"][0];
    assert_eq!(first["box"], json!({ "x": 10, "y": 20, "w": 300, "h": 200 }), "{first}");
    assert!(first["png_base64"].as_str().unwrap().starts_with('<'), "a pointer to the file, not the bytes: {first}");
}

#[tokio::test]
async fn preview_false_has_no_image() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let result = Mcp::new(&app, "/mcp").call("generate_image", json!({ "model": "mock/image-gen", "prompt": "a red cube", "preview": false })).await;
    assert!(!is_error(&result), "{result}");
    assert!(blocks(&result, "image").is_empty(), "{result}");
}

#[tokio::test]
async fn convert_round_trip() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let triangle = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let result = Mcp::new(&app, "/mcp")
        .call("convert_3d_model", json!({ "from": "obj", "to": "glb", "data_base64": base64::engine::general_purpose::STANDARD.encode(triangle) }))
        .await;
    assert!(!is_error(&result), "{result}");
    let resource = blocks(&result, "resource");
    assert_eq!(resource.len(), 1, "{result}");
    let blob = resource[0]["resource"]["blob"].as_str().unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(blob).unwrap();
    assert_eq!(&bytes[..4], b"glTF", "a binary glTF");
    assert_eq!(resource[0]["resource"]["mimeType"], "model/gltf-binary");
}

/// `package: "zip"`: the file and its sidecars come back as one embedded zip,
/// labelled as one.
#[tokio::test]
async fn convert_package_zip_embeds_the_zip() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let glb = litegen::mesh::glb::write_scene(&litegen::mesh::fixtures::textured()).unwrap();
    let result = Mcp::new(&app, "/mcp")
        .call(
            "convert_3d_model",
            json!({ "from": "glb", "to": "obj", "package": "zip", "data_base64": base64::engine::general_purpose::STANDARD.encode(&glb) }),
        )
        .await;
    assert!(!is_error(&result), "{result}");
    let resource = blocks(&result, "resource");
    assert_eq!(resource.len(), 1, "{result}");
    let uri = resource[0]["resource"]["uri"].as_str().unwrap();
    assert!(uri.starts_with("litegen://convert/") && uri.ends_with(".obj.zip"), "{uri}");
    assert_eq!(resource[0]["resource"]["mimeType"], "application/zip");
    let bytes = base64::engine::general_purpose::STANDARD.decode(resource[0]["resource"]["blob"].as_str().unwrap()).unwrap();
    let names: Vec<String> = litegen::mesh::zip::Archive::parse(&bytes).unwrap().entries.into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["model.obj", "model.mtl", "textures/quadrants.png"]);
}

/// What the target container can't hold is said beside the file.
#[tokio::test]
async fn a_conversion_says_what_it_lost() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let glb = litegen::mesh::glb::write_scene(&litegen::mesh::fixtures::textured()).unwrap();
    let source = base64::engine::general_purpose::STANDARD.encode(&glb);
    let result = Mcp::new(&app, "/mcp").call("convert_3d_model", json!({ "from": "glb", "to": "stl", "data_base64": source })).await;
    assert!(!is_error(&result), "{result}");
    assert!(text_of(&result).contains("textures"), "{}", text_of(&result));
    assert_eq!(blocks(&result, "resource").len(), 1, "{result}");
}

#[tokio::test]
async fn convert_refuses_two_sources_or_none() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let result = Mcp::new(&app, "/mcp").call("convert_3d_model", json!({ "from": "obj", "to": "glb" })).await;
    assert!(is_error(&result), "{result}");
    assert!(text_of(&result).contains("source_url") && text_of(&result).contains("data_base64"), "{result}");
}

#[tokio::test]
async fn three_d_status_links_assets() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let id = harness::submit(&app, "mock/mesh-3d", "a fox").await;
    harness::poll_until_terminal(&app, &id).await;
    let result = Mcp::new(&app, "/mcp").call("get_3d_model_status", json!({ "id": id })).await;
    assert!(!is_error(&result), "{result}");
    let assets = result["structuredContent"]["assets"].as_array().cloned().unwrap_or_default();
    assert!(!assets.is_empty(), "{result}");
    let links = blocks(&result, "resource_link");
    assert_eq!(links.len(), assets.len(), "{result}");
    for (link, asset) in links.iter().zip(&assets) {
        assert_eq!(link["uri"], asset["url"]);
    }
}

// ─── Task 8: wait_for_generation ──────────────────────────────────────────────

#[tokio::test]
async fn wait_completes_video() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let job = mcp.call("generate_video", json!({ "model": "mock/video-gen", "prompt": "waves" })).await;
    assert!(!is_error(&job), "{job}");
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();

    let done = mcp.call("wait_for_generation", json!({ "id": id })).await;
    assert!(!is_error(&done), "{done}");
    assert_eq!(done["structuredContent"]["status"], "completed", "{done}");
    assert!(!blocks(&done, "resource_link").is_empty(), "the video is linked: {done}");
}

#[tokio::test]
async fn wait_times_out_politely() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    // The mock 3D job needs three polls; one second allows one.
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    assert!(!is_error(&job), "{job}");
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();

    let started = std::time::Instant::now();
    let pending = mcp.call("wait_for_generation", json!({ "id": id, "timeout_seconds": 1 })).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(3), "the timeout is honored");
    assert!(!is_error(&pending), "{pending}");
    assert!(notes_of(&pending).contains("Call wait_for_generation again"), "{pending}");
}

#[tokio::test]
async fn wait_sends_progress() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();

    let rpc = mcp
        .rpc("tools/call", json!({ "name": "wait_for_generation", "arguments": { "id": id, "timeout_seconds": 3 }, "_meta": { "progressToken": "p1" } }))
        .await;
    assert_eq!(rpc.status, StatusCode::OK, "{}", rpc.body);
    let progress: Vec<&serde_json::Value> = rpc.notifications.iter().filter(|n| n["method"] == "notifications/progress").collect();
    assert!(!progress.is_empty(), "no progress notifications: {}", rpc.body);
    for n in &progress {
        assert_eq!(n["params"]["progressToken"], "p1");
    }
    let values: Vec<f64> = progress.iter().filter_map(|n| n["params"]["progress"].as_f64()).collect();
    assert!(values.windows(2).all(|w| w[1] > w[0]), "progress must increase: {values:?}");
}

#[tokio::test]
async fn wait_respects_tenant() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::Hosted).await;
    let owner = mcp_support::org_key(&app, "generate,read").await;
    let stranger = mcp_support::org_key(&app, "generate,read").await;

    let job = Mcp::new(&app, "/mcp").bearer(&owner).call("generate_video", json!({ "model": "mock/video-gen", "prompt": "waves" })).await;
    assert!(!is_error(&job), "{job}");
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();

    let peek = Mcp::new(&app, "/mcp").bearer(&stranger).call("wait_for_generation", json!({ "id": id, "timeout_seconds": 1 })).await;
    assert!(is_error(&peek), "another org's job must not be readable: {peek}");
    assert!(text_of(&peek).starts_with("HTTP 404"), "{peek}");
}

// ─── Task 9: protocol edges and observability ─────────────────────────────────

async fn raw(app: &axum::Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, headers, String::from_utf8_lossy(&bytes).to_string())
}

#[tokio::test]
async fn delete_is_405() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let req = Request::builder().method("DELETE").uri("/mcp").header("host", "localhost").body(Body::empty()).unwrap();
    assert_eq!(raw(&app, req).await.0, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn unsupported_protocol_version_is_400() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mut mcp = Mcp::new(&app, "/mcp");
    mcp.protocol = "1999-01-01";
    let rpc = mcp.rpc("tools/list", json!({})).await;
    assert_eq!(rpc.status, StatusCode::BAD_REQUEST, "{}", rpc.body);
}

#[tokio::test]
async fn json_only_accept_is_406() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": initialize_params() });
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    assert_eq!(raw(&app, req).await.0, StatusCode::NOT_ACCEPTABLE);
}

#[tokio::test]
async fn sse_has_no_buffering_header() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();
    let rpc = mcp
        .rpc("tools/call", json!({ "name": "wait_for_generation", "arguments": { "id": id, "timeout_seconds": 1 }, "_meta": { "progressToken": "p" } }))
        .await;
    let content_type = rpc.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(content_type.starts_with("text/event-stream"), "progress needs a stream: {content_type}");
    assert_eq!(rpc.headers.get("x-accel-buffering").and_then(|v| v.to_str().ok()), Some("no"));
    assert_eq!(rpc.headers.get("cache-control").and_then(|v| v.to_str().ok()), Some("no-cache"));
}

#[tokio::test]
async fn big_body_is_413() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let padding = "x".repeat(17 * 1024 * 1024);
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": { "pad": padding } });
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", CURRENT)
        .header("mcp-method", "tools/list")
        .body(Body::from(body.to_string()))
        .unwrap();
    assert_eq!(raw(&app, req).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

/// A message of more values than litegen reads in one request is
/// refused on both endpoints as it is on the HTTP routes, before anything is
/// built of it, and in JSON-RPC's own words. A long text of commas is one
/// value.
#[tokio::test]
async fn a_message_of_too_many_values_is_refused() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    for path in ["/mcp", "/admin/mcp"] {
        let mcp = Mcp::new(&app, path);
        let rpc = mcp.rpc("tools/list", json!({ "pad": vec![0; 60_000] })).await;
        assert_eq!(rpc.status, StatusCode::PAYLOAD_TOO_LARGE, "{path}: {}", rpc.body.chars().take(300).collect::<String>());
        let answer: serde_json::Value = serde_json::from_str(&rpc.body).unwrap();
        assert_eq!(answer["jsonrpc"], "2.0", "{path}: {answer}");
        assert_eq!((&answer["error"]["code"], &answer["error"]["data"]["code"]), (&json!(-32600), &json!("too_many_values")), "{path}: {answer}");
        assert!(answer["error"]["message"].as_str().is_some_and(|m| m.contains("50000")), "{path}: {answer}");
        let rpc = mcp.rpc("tools/list", json!({ "pad": "[,{,".repeat(30_000) })).await;
        assert_eq!(rpc.status, StatusCode::OK, "{path}");
    }
}

/// What a message is parsed into lives as long as its call, which may wait for
/// minutes, and takes far more memory than the text: 100 KB of zeros some
/// 30 MB. So it is counted in MCP's budget beside the text.
#[tokio::test]
async fn what_a_message_is_parsed_into_is_counted() {
    // Room for 16 MiB, of which one call may take half.
    let (app, _db, _dir) = mcp_support::app(|c| c.backpressure.max_in_flight = 1).await;
    let mcp = Mcp::new(&app, "/mcp");
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();
    let many = || vec![0; 49_000];
    let (list, waiting) = (|| mcp.rpc("tools/list", json!({ "pad": many() })), AtomicBool::new(true));
    let first = async {
        mcp.ok("tools/call", json!({ "name": "wait_for_generation", "arguments": { "id": id, "timeout_seconds": 1 }, "pad": many() })).await;
        waiting.store(false, Ordering::SeqCst);
    };
    let second = async {
        while waiting.load(Ordering::SeqCst) {
            let rpc = list().await;
            if rpc.status != StatusCode::OK {
                return Some(rpc);
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        None
    };
    let ((), refused) = tokio::join!(first, second);
    let refused = refused.expect("the first call holds half of the room while it waits, and with its text there isn't as much left");
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE, "{}", refused.body);
    assert_eq!(refused.headers.get("retry-after").and_then(|v| v.to_str().ok()), Some("1"));
    assert!(refused.body.contains("server_at_capacity"), "{}", refused.body);
    assert_eq!(list().await.status, StatusCode::OK, "and gives it back");
}

/// N6 (P9): MCP's own body read has the request body deadline too, so a
/// client that stalls its body is answered 408 rather than held forever.
#[tokio::test]
async fn a_stalled_mcp_body_is_answered_408_at_the_deadline() {
    use futures::StreamExt;
    let (app, _db, _dir) = mcp_support::app(|c| c.server.request_body_timeout_secs = Some(1)).await;
    let first = futures::stream::once(async { Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{\"jsonrpc\":\"2.0\",")) });
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", CURRENT)
        .header("mcp-method", "tools/list")
        .body(Body::from_stream(first.chain(futures::stream::pending())))
        .unwrap();
    let Ok((status, _, body)) = tokio::time::timeout(std::time::Duration::from_secs(10), raw(&app, req)).await else {
        panic!("the stalled MCP body was never answered");
    };
    assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{body}");
    assert!(body.contains("body_timeout"), "{body}");
}

/// N6 (P9), review M2: an MCP call's own body is charged to MCP's budget,
/// so the request a tool replays through the API is the only charge on the
/// generation routes' budget. Where that holds one whole body (25 MiB) a
/// 13 MiB call is answered as the same body sent directly is, rather than
/// 503 on every retry.
#[tokio::test]
async fn an_mcp_call_is_charged_once_against_the_generation_body_budget() {
    let (app, _db, _dir) = mcp_support::app(|c| c.backpressure.memory_mb = Some(1)).await;
    let args = json!({ "model": "mock/image-gen", "prompt": "x".repeat(13 * 1024 * 1024) });
    let head = |text: &str| text.chars().take(300).collect::<String>();
    // The same body sent directly fits the budget and is validated.
    let direct =
        Request::builder().method("POST").uri("/v1/images/cost").header("content-type", "application/json").body(Body::from(args.to_string())).unwrap();
    let (status, _, body) = raw(&app, direct).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{}", head(&body));
    assert!(body.contains("\"prompt_too_long\""), "{}", head(&body));
    let result = Mcp::new(&app, "/mcp").call("estimate_image_cost", args).await;
    let text = text_of(&result);
    assert!(!text.contains("server_at_capacity"), "an MCP call was charged twice against one body budget: {}", head(&text));
    assert!(is_error(&result) && text.starts_with("HTTP 400 prompt_too_long"), "the direct route's answer: {}", head(&text));
}

#[tokio::test]
async fn metrics_count_calls() {
    litegen::api::metrics::init_prometheus();
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    Mcp::new(&app, "/mcp").call("list_models", json!({ "media_type": "video" })).await;
    let req = Request::builder().method("GET").uri("/metrics").body(Body::empty()).unwrap();
    let (status, _, text) = raw(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("litegen_mcp_tool_calls_total"), "{text}");
    assert!(text.contains("litegen_mcp_requests_total"), "{text}");
}

/// P10: the `tool` label comes from the catalog, never from the caller, so a
/// made-up (or hidden) tool name counts as `unknown` and mints no new series.
#[tokio::test]
async fn a_made_up_tool_name_mints_no_metric_label() {
    litegen::api::metrics::init_prometheus();
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    mcp.call("list_models", json!({ "media_type": "video" })).await;
    let made_up = format!("made_up_tool_{}", uuid::Uuid::new_v4().simple());
    assert!(is_error(&mcp.call(&made_up, json!({})).await));
    let req = Request::builder().method("GET").uri("/metrics").body(Body::empty()).unwrap();
    let (status, _, text) = raw(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!text.contains(&made_up), "a client-chosen tool name became a metric label");
    assert!(text.contains(r#"litegen_mcp_tool_calls_total{tool="unknown",surface="ai",outcome="error"}"#), "{text}");
    assert!(text.contains(r#"tool="list_models""#), "a known tool keeps its name: {text}");
}

// ─── Follow-ups: the trailing slash, read-only waits, rate limits ─────────────

#[tokio::test]
async fn trailing_slash_is_the_same_endpoint() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    for path in ["/mcp/", "/admin/mcp/"] {
        let rpc = Mcp::new(&app, path).rpc("server/discover", json!({})).await;
        assert_eq!(rpc.status, StatusCode::UNAUTHORIZED, "{path} still needs credentials: {}", rpc.body);
    }

    let key = mcp_support::create_key(&app, "generate,read,admin").await;
    let ai = Mcp::new(&app, "/mcp/").bearer(&key).ok("server/discover", json!({})).await;
    assert!(ai["instructions"].as_str().unwrap().starts_with(AI_INSTRUCTIONS), "{ai}");
    let admin = Mcp::new(&app, "/admin/mcp/").bearer(&key).ok("server/discover", json!({})).await;
    assert!(admin["instructions"].as_str().unwrap().starts_with(ADMIN_INSTRUCTIONS), "{admin}");
    assert_eq!(
        Mcp::new(&app, "/admin/mcp/").bearer(&key).tool_names().await,
        Mcp::new(&app, "/admin/mcp").bearer(&key).tool_names().await,
        "the same tools either way"
    );
}

#[tokio::test]
async fn wait_works_for_a_read_only_key() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let maker = Mcp::new(&app, "/mcp").bearer(&mcp_support::create_key(&app, "generate").await);
    let reader = Mcp::new(&app, "/mcp").bearer(&mcp_support::create_key(&app, "read").await);
    let job = maker.call("generate_video", json!({ "model": "mock/video-gen", "prompt": "waves" })).await;
    assert!(!is_error(&job), "{job}");
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();

    // Nothing has polled the vendor yet, so the stored record is still running.
    let running = reader.call("wait_for_generation", json!({ "id": id, "timeout_seconds": 1 })).await;
    assert!(!is_error(&running), "a read-only key may wait: {running}");
    assert!(notes_of(&running).contains("Call wait_for_generation again"), "{running}");

    let done = maker.call("wait_for_generation", json!({ "id": id })).await;
    assert_eq!(done["structuredContent"]["status"], "completed", "{done}");
    let seen = reader.call("wait_for_generation", json!({ "id": id })).await;
    assert!(!is_error(&seen), "{seen}");
    assert_eq!(seen["structuredContent"]["status"], "completed", "{seen}");
    assert!(!blocks(&seen, "resource_link").is_empty(), "the video is linked: {seen}");
    let record = reader.call("get_generation", json!({ "id": id })).await;
    assert!(!blocks(&record, "resource_link").is_empty(), "get_generation links it too: {record}");
}

/// A key limited to `rpm` requests a minute, and a 3D job it started (the
/// mock needs three reads to finish).
async fn limited_key_with_job(app: &axum::Router, rpm: u32) -> (String, String) {
    let body = json!({ "name": "limited", "scopes": "generate,read", "rpm_limit": rpm });
    let (_, key) = mcp_support::create_key_from(app, body).await;
    let job = Mcp::new(app, "/mcp").bearer(&key).call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    assert!(!is_error(&job), "{job}");
    (key, job["structuredContent"]["id"].as_str().unwrap().to_string())
}

/// Questions about jobs have an allowance of their own, ten times the key's
/// requests a minute. One that is spent is sat out.
#[tokio::test]
async fn wait_rides_out_the_rate_limit() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (key, id) = limited_key_with_job(&app, 6).await;
    let mut limited = false;
    for _ in 0..200 {
        let req = Request::builder().uri(format!("/v1/generations/{id}")).header("authorization", format!("Bearer {key}")).body(Body::empty()).unwrap();
        if raw(&app, req).await.0 == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
    }
    assert!(limited, "the key never hit its limit");

    let result = Mcp::new(&app, "/mcp").bearer(&key).call("wait_for_generation", json!({ "id": id, "timeout_seconds": 5 })).await;
    assert!(!is_error(&result), "the wait sat out the 429 instead of failing: {result}");
}

/// A key with six requests a minute may ask sixty times how a job is doing, so
/// it sees one that is done as soon as anybody does. Waiting for one took it
/// twenty seconds a look.
#[tokio::test]
async fn a_key_with_few_requests_a_minute_waits_no_longer_than_others() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (key, id) = limited_key_with_job(&app, 6).await;
    let result = Mcp::new(&app, "/mcp").bearer(&key).call("wait_for_generation", json!({ "id": id, "timeout_seconds": 15 })).await;
    assert_eq!(result["structuredContent"]["status"], "completed", "the mock needs three reads: {result}");
}

/// Waiting takes half of those questions at most, and leaves the others to the
/// agent's other jobs.
#[tokio::test]
async fn wait_leaves_room_in_the_rate_limit() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    // One a minute, so ten questions: a read every twelve seconds is half of them.
    let (key, id) = limited_key_with_job(&app, 1).await;

    let started = std::time::Instant::now();
    let result = Mcp::new(&app, "/mcp").bearer(&key).call("wait_for_generation", json!({ "id": id, "timeout_seconds": 5 })).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "the next read is 12 s off, past the timeout, so it returns at once");
    assert!(!is_error(&result), "{result}");
    assert!(notes_of(&result).contains("Call wait_for_generation again"), "one read, still running: {result}");
}

/// A list says how many rows there are while there are later ones, and how to
/// get at them with what its tool takes. On the last page there is nothing to say.
#[tokio::test]
async fn an_agent_can_read_a_long_list_to_its_end() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    for _ in 0..5 {
        mcp_support::create_key(&app, "generate").await;
    }
    let mcp = Mcp::new(&app, "/admin/mcp").bearer(mcp_support::MASTER_KEY);
    let mut seen = std::collections::HashSet::new();
    for (page, holds, says) in [(1, 2, true), (2, 2, true), (3, 1, false), (4, 0, false)] {
        let result = mcp.call("list_api_keys", json!({ "per_page": 2, "page": page })).await;
        assert!(!is_error(&result), "{result}");
        let rows = result["structuredContent"]["data"].as_array().unwrap();
        assert_eq!(rows.len(), holds, "page {page}");
        seen.extend(rows.iter().map(|row| row["id"].as_str().unwrap().to_string()));
        let notes = notes_of(&result);
        assert_eq!(notes.contains("2 of 5"), says, "page {page}: {notes}");
        assert_eq!(notes.contains("per_page"), says, "page {page}: {notes}");
    }
    assert_eq!(seen.len(), 5);
    let whole = mcp.call("list_api_keys", json!({})).await;
    assert_eq!((whole["structuredContent"]["data"].as_array().map(Vec::len), notes_of(&whole)), (Some(5), String::new()));
}

/// A picture that a client writes as a `data:` URI, as those that speak OpenAI's
/// format do, is the picture, whichever type it says it is.
#[tokio::test]
async fn a_picture_in_a_data_uri_is_a_reference_through_mcp() {
    use base64::Engine as _;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let picture = base64::engine::general_purpose::STANDARD.encode(litegen::providers::image::visual_mock::generate_visual_image_png("a knight"));
    assert!(picture.len() > 8192, "longer than a URL may be: {}", picture.len());
    let ask = json!({ "model": "mock/url-refs-image", "prompt": "at dusk", "preview": false, "reference_images": [{ "type": "url", "value": format!("data:image/png;base64,{picture}") }] });
    let result = Mcp::new(&app, "/mcp").call("generate_image", ask).await;
    assert!(!is_error(&result), "{}", &result.to_string()[..result.to_string().len().min(600)]);
}

// ─── A tool that replaces what is stored ──────────────────────────────────────

/// Something whose route stores what it is sent and clears the rest: a value
/// for each field that it has.
struct Replaced {
    tool: &'static str,
    route: String,
    ids: serde_json::Value,
    /// Where the route's own answer has what is stored.
    stored: &'static str,
    whole: serde_json::Value,
}

fn replaced(tool: &'static str, route: &str, ids: serde_json::Value, stored: &'static str, whole: &serde_json::Value) -> Replaced {
    Replaced { tool, route: route.to_string(), ids, stored, whole: whole.clone() }
}

fn with(ids: &serde_json::Value, fields: &serde_json::Value) -> serde_json::Value {
    let mut all = ids.clone();
    all.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    all
}

async fn send_json(app: &axum::Router, method: &str, path: &str, body: &serde_json::Value) -> serde_json::Value {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let (status, _, text) = raw(app, req).await;
    assert!(status.is_success(), "{method} {path} {body}: {status} {text}");
    serde_json::from_str(&text).unwrap()
}

/// What the route answers of the settings it stores, without what changes by
/// itself.
async fn stored_at(app: &axum::Router, it: &Replaced) -> serde_json::Value {
    let (status, _, text) = raw(app, Request::get(&it.route).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{}: {text}", it.route);
    let answer: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut stored = answer.pointer(it.stored).unwrap().clone();
    for own in ["updated_at", "created_at", "budget_reset_at"] {
        stored.as_object_mut().unwrap().remove(own);
    }
    stored
}

/// Every tool that replaces, each with something of its own in `app`, which
/// asks for no credentials.
async fn everything_replaced(app: &axum::Router) -> Vec<Replaced> {
    use litegen::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
    let cookie = mcp_support::signup_cookie(app).await;
    let (_, _, me) = raw(app, Request::get("/v1/auth/me").header("cookie", &cookie).body(Body::empty()).unwrap()).await;
    let user = serde_json::from_str::<serde_json::Value>(&me).unwrap()["user"]["id"].as_str().unwrap().to_string();
    let key = send_json(app, "POST", "/v1/keys", &json!({ "name": "k", "scopes": "generate" })).await["id"].as_str().unwrap().to_string();
    let limits = json!({
        "max_budget_usd": 10, "soft_budget_usd": 8, "budget_duration": "1mo", "allowed_models": ["mock/image-gen"], "max_parallel_requests": 3, "rpm_limit": 60,
        "metadata": { "team": "a" }
    });
    let settings = json!({
        "cost_markup_percent": 5, "alert_webhook_url": "https://hooks.example.com/budget",
        "default_end_user_max_budget_usd": 3, "default_end_user_budget_duration": "30d", "default_org_max_budget_usd": 4, "default_org_budget_duration": "30d",
        "storage_access_mode": "signed", "storage_access_owner_scope": "app", "storage_access_signed_url_ttl_seconds": 600, "storage_access_keep_outputs": true,
        "storage_access_retention_days": 30, "storage_access_signed_links": "litegen",
        "cache_enabled": true, "cache_ttl_seconds": 60, "cache_max_items": 100, "cache_max_bytes": 2_000_000, "cache_charge_hits": false,
        "retry_max_retries": 4, "retry_backoff_ms": 100, "retry_max_backoff_ms": 1000, "vendor_timeout_seconds": 60,
        "circuit_breaker_threshold": 7, "circuit_breaker_open_for_seconds": 45, "encrypt_provider_credentials": true
    });
    let provider = json!({
        "api_key": "sk-test-123456", "api_base": "https://user:pw@openai.example.com/v1", "model_mapping": { "a": "b" }, "extra_headers": { "X-Team": "art" },
        "options": { "note": "x" }, "region": "eu-west-1", "credentials_extra": { "workspace_id": "w1" }, "enabled": false
    });
    let access =
        json!({ "mode": "signed", "owner_scope": "app", "signed_url_ttl_seconds": 600, "keep_outputs": true, "retention_days": 30, "signed_links": "litegen" });
    let storage = json!({
        "backend": "s3", "bucket_name": "theirs", "region": "eu-west-1", "endpoint_url": "https://s3.example.com", "custom_public_url": "https://cdn.example.com",
        "path_prefix": "litegen", "access_key_id": "AKIATEST", "secret_access_key": "secret", "credential_mode": "access_key", "fallback_to_litegen_store": false
    });
    let member = format!("/v1/orgs/{DEFAULT_ORG_ID}/members/{user}/limits");
    let app_route = |last: &str| format!("/v1/apps/{DEFAULT_APP_ID}/{last}");
    vec![
        replaced("set_key_limits", &format!("/v1/keys/{key}/limits"), json!({ "id": key }), "", &limits),
        replaced("set_app_limits", &app_route("limits"), json!({ "app_id": DEFAULT_APP_ID }), "", &limits),
        replaced("set_member_limits", &member, json!({ "id": DEFAULT_ORG_ID, "user_id": user }), "", &limits),
        replaced("set_org_limits", &format!("/v1/orgs/{DEFAULT_ORG_ID}/limits"), json!({ "id": DEFAULT_ORG_ID }), "", &limits),
        replaced("set_end_user_limits", "/v1/end-users/cust-1/limits", json!({ "end_user_id": "cust-1" }), "", &limits),
        replaced("set_org_cap", &format!("/v1/admin/orgs/{DEFAULT_ORG_ID}/limits"), json!({ "id": DEFAULT_ORG_ID }), "", &limits),
        replaced("set_gateway_settings", "/v1/admin/settings", json!({}), "/settings", &settings),
        replaced("set_gateway_provider", "/v1/admin/providers/openai", json!({ "name": "openai" }), "", &provider),
        replaced("set_app_access", &app_route("access"), json!({ "app_id": DEFAULT_APP_ID }), "/overrides", &access),
        replaced("set_app_storage", &app_route("storage"), json!({ "app_id": DEFAULT_APP_ID }), "", &storage),
    ]
}

/// The routes that replace clear every field a request leaves out, and an
/// agent told to "let it use one model only" sends that one: so it lifted the
/// key's budget, and nothing said so. Through MCP such a call changes nothing,
/// and names what it would have cleared: that, and nothing the route keeps.
#[tokio::test]
async fn a_tool_that_replaces_names_what_a_call_would_clear() {
    let (app, _db, _dir) = mcp_support::app(|c| c.secrets_key = a_secrets_key()).await;
    let mcp = Mcp::new(&app, "/admin/mcp");
    let tools = mcp.tools().await;
    // What a request may leave out for a reason of its own: the default is
    // what it has, or what isn't shown stays (`docs/management-api.md`).
    for it in everything_replaced(&app).await {
        let tool = tools.iter().find(|t| t["name"] == it.tool).unwrap_or_else(|| panic!("no tool {}", it.tool));
        assert!(tool["description"].as_str().unwrap().contains("Replaces all of"), "{}: {}", it.tool, tool["description"]);
        assert_eq!(tool["annotations"]["destructiveHint"], true, "{}", it.tool);
        let takes = tool["inputSchema"]["properties"].as_object().unwrap().keys();
        let not_tried: Vec<&String> = takes.filter(|f| it.whole.get(f.as_str()).is_none() && it.ids.get(f.as_str()).is_none()).collect();
        let on_purpose = ["org_id", "api_keys", "key_id", "key_secret", "extra_header_names", "role_arn"];
        assert!(not_tried.iter().all(|f| on_purpose.contains(&f.as_str())), "{}: a field this test has no value for: {not_tried:?}", it.tool);

        for left_out in it.whole.as_object().unwrap().keys().filter(|f| *f != "bucket_name") {
            send_json(&app, "PUT", &it.route, &it.whole).await;
            let before = stored_at(&app, &it).await;
            let mut rest = it.whole.clone();
            rest.as_object_mut().unwrap().remove(left_out);
            if left_out == "access_key_id" {
                rest.as_object_mut().unwrap().remove("secret_access_key");
            } else if left_out == "secret_access_key" {
                rest.as_object_mut().unwrap().remove("access_key_id");
            }
            let called = mcp.call(it.tool, with(&it.ids, &rest)).await;
            let after = stored_at(&app, &it).await;
            if !is_error(&called) {
                assert_eq!(before, after, "{} lost something without {left_out}, and said nothing", it.tool);
                continue;
            }
            let said = text_of(&called);
            assert_eq!(before, after, "{} without {left_out}: a refused call changes nothing", it.tool);
            let named = if left_out == "extra_headers" { "extra_header_names" } else { left_out.as_str() };
            assert!(said.contains(&format!("{named} (")) && said.contains("null"), "{} without {left_out}: {said}", it.tool);
            let others = rest.as_object().unwrap().keys().filter(|f| said.contains(&format!("{f} ("))).collect::<Vec<_>>();
            assert!(others.is_empty(), "{} without {left_out} names {others:?} too: {said}", it.tool);
            assert!(!said.contains(":pw@") && !said.contains("sk-test"), "a secret isn't shown: {said}");
            send_json(&app, "PUT", &it.route, &rest).await;
            assert_ne!(before, stored_at(&app, &it).await, "{} keeps {left_out} by itself: {said}", it.tool);
        }
    }
}

/// The scene that showed it, from the first limit to the last.
#[tokio::test]
async fn tightening_a_key_does_not_lift_its_budget() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (id, _) = mcp_support::create_key_with_id(&app, "generate").await;
    let admin = mcp_support::create_key(&app, "read,admin").await;
    let mcp = Mcp::new(&app, "/admin/mcp").bearer(&admin);
    let set = mcp.call("set_key_limits", json!({ "id": id, "max_budget_usd": 10, "budget_duration": "1mo", "soft_budget_usd": 8 })).await;
    assert!(!is_error(&set), "nothing was set before, so nothing is lost: {set}");

    let refused = mcp.call("set_key_limits", json!({ "id": id, "allowed_models": ["mock/image-gen"] })).await;
    let said = text_of(&refused);
    assert!(is_error(&refused), "{refused}");
    for part in ["replaces all of the key's limits", "max_budget_usd (10)", "soft_budget_usd (8)", "budget_duration (1mo)", "Nothing was changed"] {
        assert!(said.contains(part), "{part:?}: {said}");
    }
    // What it names can be sent back as it is.
    let kept = mcp
        .call(
            "set_key_limits",
            json!({ "id": id, "allowed_models": ["mock/image-gen"], "max_budget_usd": 10, "budget_duration": "1mo", "soft_budget_usd": null }),
        )
        .await;
    assert!(!is_error(&kept), "{kept}");
    let now = &mcp.call("get_key_limits", json!({ "id": id })).await["structuredContent"];
    assert_eq!((&now["max_budget_usd"], &now["budget_duration"], &now["soft_budget_usd"]), (&json!(10.0), &json!("1mo"), &json!(null)), "{now}");
    assert_eq!(now["allowed_models"], json!(["mock/image-gen"]), "{now}");

    // A misspelt field is the API's to refuse, which says what there is.
    let misspelt = mcp.call("set_key_limits", json!({ "id": id, "budget": 5 })).await;
    assert!(is_error(&misspelt) && text_of(&misspelt).contains("unknown_field") && text_of(&misspelt).contains("max_budget_usd"), "{misspelt}");
    // So is a key that isn't there.
    let gone = mcp.call("set_key_limits", json!({ "id": uuid::Uuid::new_v4().to_string(), "rpm_limit": 5 })).await;
    assert!(is_error(&gone) && text_of(&gone).starts_with("HTTP 404"), "{gone}");
}

// ─── Arguments ────────────────────────────────────────────────────────────────

/// `wait_for_generation {id, timeout: 3}` waited its 45 seconds and said
/// nothing of `timeout`.
#[tokio::test]
async fn an_argument_a_tool_does_not_have_is_named_with_those_it_has() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    let id = job["structuredContent"]["id"].as_str().unwrap();

    let started = Instant::now();
    for (tool, args, has) in [
        ("wait_for_generation", json!({ "id": id, "timeout": 3 }), ["'timeout'", "timeout_seconds"]),
        ("wait_for_generation", json!({ "generation_id": id }), ["'generation_id'", "'id'"]),
        ("list_models", json!({ "type": "image" }), ["'type'", "media_type"]),
        ("get_generation", json!({ "generation_id": id }), ["'generation_id'", "'id'"]),
        ("cancel_generation", json!({ "generation": id }), ["'generation'", "'id'"]),
    ] {
        let refused = mcp.call(tool, args.clone()).await;
        let said = text_of(&refused);
        assert!(is_error(&refused), "{tool} {args}: {refused}");
        assert!(has.iter().all(|part| said.contains(part)), "{tool} {args}: {said}");
    }
    assert!(started.elapsed() < Duration::from_secs(20), "nothing was waited for");
    assert!(!is_error(&mcp.call("wait_for_generation", json!({ "id": id, "timeout_seconds": null })).await), "null is an argument left out");
}

/// A key belongs to one organization, which none of the tools it is offered
/// names, and eight of them asked for its id.
#[tokio::test]
async fn a_key_sets_limits_of_its_organization_without_its_id() {
    use litegen::api::middleware::DEFAULT_ORG_ID;
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let admin = mcp_support::create_key(&app, "read,admin").await;
    let mcp = Mcp::new(&app, "/admin/mcp").bearer(&admin);
    let tools = mcp.tools().await;
    for name in [
        "get_org_limits",
        "set_org_limits",
        "reset_org_limits",
        "delete_org_limits",
        "get_member_limits",
        "set_member_limits",
        "reset_member_limits",
        "delete_member_limits",
    ] {
        let schema = &tools.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("{name}"))["inputSchema"];
        let required = schema["required"].as_array().cloned().unwrap_or_default();
        assert!(!required.contains(&json!("id")), "{name}: {required:?}");
        assert!(schema["properties"]["id"]["description"].as_str().unwrap().contains("Default: your organization"), "{name}: {}", schema["properties"]["id"]);
    }
    let set = mcp.call("set_org_limits", json!({ "max_budget_usd": 500, "budget_duration": "1mo" })).await;
    assert!(!is_error(&set), "{set}");
    assert_eq!(set["structuredContent"]["entity_id"], DEFAULT_ORG_ID, "{set}");
    assert_eq!(mcp.call("get_org_limits", json!({})).await["structuredContent"]["max_budget_usd"], 500.0);
    let member = mcp.call("get_member_limits", json!({ "user_id": "nobody" })).await;
    assert!(text_of(&member).starts_with("HTTP 404"), "the API was asked: {member}");

    // The hosted master key belongs to none, and says which it means. So does
    // whoever deletes one, or hands one over.
    let (hosted, _db, _dir) = mcp_support::secured_app(Mode::Hosted).await;
    let operator = Mcp::new(&hosted, "/admin/mcp").bearer(mcp_support::MASTER_KEY);
    let refused = operator.call("set_org_limits", json!({ "max_budget_usd": 1 })).await;
    assert!(is_error(&refused) && text_of(&refused).contains("missing required argument 'id'"), "{refused}");
    let all = operator.tools().await;
    for name in ["delete_org", "transfer_org_ownership", "set_org_cap"] {
        let schema = &all.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("{name}"))["inputSchema"];
        assert!(schema["required"].as_array().unwrap().contains(&json!("id")), "{name}: {schema}");
    }
}

/// Its `status` can be one thing only.
#[tokio::test]
async fn cancelling_a_generation_takes_its_id_alone() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let schema = mcp.tools().await.into_iter().find(|t| t["name"] == "cancel_generation").unwrap()["inputSchema"].clone();
    assert_eq!(schema["required"], json!(["id"]));
    assert_eq!(schema["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["id"]);
    for more in [json!({}), json!({ "status": "cancelled" })] {
        let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
        let id = json!({ "id": job["structuredContent"]["id"] });
        let cancelled = mcp.call("cancel_generation", with(&id, &more)).await;
        assert!(!is_error(&cancelled), "{more}: {cancelled}");
        assert_eq!(cancelled["structuredContent"]["status"], "cancelled", "{more}: {cancelled}");
    }
}

// ─── Pictures ─────────────────────────────────────────────────────────────────

/// A preview is a JPEG, which has no transparency: it shows a checkerboard
/// there, and the result says what that is.
#[tokio::test]
async fn the_preview_of_a_transparent_picture_says_what_its_checkerboard_is() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let ask = |background: &str| json!({ "model": "mock/format-image", "prompt": "a round logo", "background": background, "output_format": "png" });
    let logo = mcp.call("generate_image", ask("transparent")).await;
    assert!(!is_error(&logo), "{logo}");
    assert_eq!(blocks(&logo, "image").len(), 1, "{logo}");
    assert!(notes_of(&logo).contains("checkerboard") && notes_of(&logo).contains("transparent"), "{}", notes_of(&logo));
    let opaque = mcp.call("generate_image", ask("opaque")).await;
    assert!(opaque["structuredContent"].get("_notes").is_none(), "nothing to say: {opaque}");
}

/// A finished 3D job came with three links and no picture, though LiteGen has
/// one of it: seeing it took another call, with the right index.
#[tokio::test]
async fn a_finished_job_shows_its_picture() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    let id = job["structuredContent"]["id"].as_str().unwrap().to_string();
    let running = mcp.call("wait_for_generation", json!({ "id": id, "timeout_seconds": 1 })).await;
    assert_eq!((is_error(&running), blocks(&running, "image").len()), (false, 0), "{running}");
    let done = mcp.call("wait_for_generation", json!({ "id": id })).await;
    assert_eq!(done["structuredContent"]["status"], "completed", "{done}");
    assert_eq!(blocks(&done, "image").len(), 1, "the preview the vendor drew of it");
    let picture = a_picture(&mcp).await;
    for (tool, id) in [("get_3d_model_status", &id), ("get_generation", &id), ("get_generation", &picture), ("wait_for_generation", &picture)] {
        let shown = mcp.call(tool, json!({ "id": id })).await;
        assert_eq!((is_error(&shown), blocks(&shown, "image").len()), (false, 1), "{tool} {id}: {shown}");
        let not = mcp.call(tool, json!({ "id": id, "preview": false })).await;
        assert_eq!((is_error(&not), blocks(&not, "image").len()), (false, 0), "{tool} {id}: {not}");
    }
}

// ─── A mesh by what made it ───────────────────────────────────────────────────

/// "Now give me that as FBX": the file's own address is a private one on a
/// local gateway, and an agent can't carry the file, so it names what made it.
#[tokio::test]
async fn a_mesh_is_converted_by_the_id_of_what_made_it() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let mine = mcp_support::create_key(&app, "generate").await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&mine);
    let job = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox", "output_formats": ["glb", "stl"] })).await;
    let id = job["structuredContent"]["id"].as_str().unwrap_or_else(|| panic!("{job}")).to_string();
    let early = mcp.call("convert_3d_model", json!({ "source_generation_id": id, "to": "obj" })).await;
    assert!(is_error(&early) && text_of(&early).contains(&id), "it hasn't finished: {early}");
    let done = mcp.call("wait_for_generation", json!({ "id": id })).await;
    let assets = done["structuredContent"]["assets"].as_array().unwrap();
    let stl = assets.iter().position(|a| a["format"] == "stl").expect("an stl was asked for");
    let first_mesh = assets.iter().find(|a| a["kind"] == "mesh").unwrap();

    let file = |result: &serde_json::Value| {
        assert!(!is_error(result), "{result}");
        let files = embedded(result);
        assert_eq!(files.len(), 1, "{result}");
        files.into_iter().next().unwrap()
    };
    let (_, mime, bytes) = file(&mcp.call("convert_3d_model", json!({ "source_generation_id": id, "to": "fbx" })).await);
    assert!(!bytes.is_empty() && mime == "application/octet-stream", "{mime}");
    assert!(bytes.starts_with(b"Kaydara FBX Binary"), "its first mesh ({}), as FBX", first_mesh["format"]);
    let by_index = file(&mcp.call("convert_3d_model", json!({ "source_generation_id": id, "source_asset_index": stl, "to": "glb" })).await);
    assert!(by_index.2.starts_with(b"glTF"));
    // Its own address is read as its id is.
    let by_url = file(&mcp.call("convert_3d_model", json!({ "source_url": first_mesh["url"], "to": "stl" })).await);
    assert_eq!(by_url.1, "model/stl");
    let preview = assets.iter().position(|a| a["kind"] == "preview").expect("a preview");
    let no_mesh = mcp.call("convert_3d_model", json!({ "source_generation_id": id, "source_asset_index": preview, "to": "glb" })).await;
    assert!(is_error(&no_mesh) && text_of(&no_mesh).contains("preview"), "{no_mesh}");

    // An upload, by its id: what it is, its first bytes say.
    let up = mcp.call("create_upload", json!({})).await;
    assert!(notes_of(&up).contains("source_upload_id"), "{}", notes_of(&up));
    let link = &up["structuredContent"];
    let url = link["upload_url"].as_str().unwrap();
    let glb = litegen::mesh::glb::write_scene(&litegen::mesh::fixtures::textured()).unwrap();
    let (status, _, answer) = raw(&app, Request::put(&url[url.find("/v1/").unwrap()..]).body(Body::from(glb)).unwrap()).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    file(&mcp.call("convert_3d_model", json!({ "source_upload_id": link["id"], "to": "usdz" })).await);

    // Another caller's rights are their own, and one source is one.
    let theirs = Mcp::new(&app, "/mcp").bearer(&mcp_support::create_key(&app, "generate").await);
    let refused = theirs.call("convert_3d_model", json!({ "source_generation_id": id, "to": "obj" })).await;
    assert!(is_error(&refused) && text_of(&refused).contains("403"), "the file route's own check: {refused}");
    let two = mcp.call("convert_3d_model", json!({ "source_generation_id": id, "source_url": first_mesh["url"], "to": "obj" })).await;
    assert!(is_error(&two) && text_of(&two).contains("exactly one of"), "{two}");
    let schema = &mcp.tools().await.into_iter().find(|t| t["name"] == "convert_3d_model").unwrap()["inputSchema"];
    assert_eq!(schema["required"], json!(["to"]), "what it is made from is known");
}

// ─── Lists an agent can use ───────────────────────────────────────────────────

/// A page of fifty small jobs was 66,000 characters of stored records, leases
/// and digests among them, which a client puts into a file instead of showing
/// it. To find one, an agent needs a line of each.
#[tokio::test]
async fn list_generations_is_a_short_list_to_find_one_in() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let long = format!("a knight {}", "in a very dark wood ".repeat(40));
    let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": long, "preview": false })).await;
    let id = made["structuredContent"]["id"].as_str().unwrap();
    let failed = mcp.call("generate_3d_model", json!({ "model": "mock/fail-3d", "prompt": "a broken fox" })).await;
    let failed = mcp.call("wait_for_generation", json!({ "id": failed["structuredContent"]["id"] })).await;
    assert_eq!(failed["structuredContent"]["status"], "failed", "{failed}");

    let all = mcp.call("list_generations", json!({})).await;
    let rows = all["structuredContent"]["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{all}");
    let kept = ["id", "status", "media_type", "model", "created_at", "cost_usd", "prompt", "error", "result_url", "files_kept_until", "progress"];
    for row in rows {
        let extra: Vec<&String> = row.as_object().unwrap().keys().filter(|k| !kept.contains(&k.as_str())).collect();
        assert!(extra.is_empty(), "{extra:?} belongs to get_generation");
        assert!(row.as_object().unwrap().values().all(|v| !v.is_null()), "{row}");
    }
    let image = rows.iter().find(|r| r["id"] == id).unwrap();
    let prompt = image["prompt"].as_str().unwrap();
    assert!(prompt.starts_with("a knight in a very dark wood") && prompt.chars().count() <= 200 && prompt.ends_with('…'), "{prompt}");
    assert_eq!((&image["status"], &image["media_type"], &image["model"]), (&json!("completed"), &json!("image"), &json!("mock/visual-image-gen")));
    assert!(image["result_url"].is_string() && image["created_at"].is_string() && image["cost_usd"].is_number(), "{image}");
    assert!(image["files_kept_until"].is_string(), "how long the link works: {image}");
    let broken = rows.iter().find(|r| r["status"] == "failed").unwrap();
    assert!(broken["error"].as_str().is_some_and(|e| !e.is_empty()) && broken["prompt"] == "a broken fox", "{broken}");
    assert!(all["structuredContent"]["_compact"].as_str().unwrap().contains("get_generation"), "{all}");
    assert_eq!(all["structuredContent"]["total"], 2, "the page is as the API has it: {all}");

    // "What failed yesterday" is one call.
    let only = mcp.call("list_generations", json!({ "status": "failed" })).await;
    assert_eq!(only["structuredContent"]["data"].as_array().unwrap().len(), 1, "{only}");
}

/// An agent reads a model before it uses one. Each bound that a param doesn't have
/// was there as null, and each of the 680 movements of `meshy/animate` said that
/// it doesn't loop: a third of 42,000 characters.
#[tokio::test]
async fn a_model_is_told_without_what_says_nothing() {
    fn nothings(at: &str, value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Null => found.push(at.to_string()),
            serde_json::Value::Array(items) if items.is_empty() => found.push(at.to_string()),
            serde_json::Value::Object(fields) if fields.is_empty() => found.push(at.to_string()),
            serde_json::Value::Array(items) => items.iter().for_each(|item| nothings(at, item, found)),
            serde_json::Value::Object(fields) => fields.iter().for_each(|(name, inner)| nothings(&format!("{at}.{name}"), inner, found)),
            _ => {}
        }
    }
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    for id in ["mock/animate-3d", "openai/gpt-image-2.6-flare"] {
        let model = mcp.call("get_model", json!({ "id": id })).await;
        let mut found = Vec::new();
        for (name, field) in model["structuredContent"].as_object().unwrap() {
            // That a model takes no params at all, or no extra, is worth its word.
            if field.is_null() || field.as_object().is_some_and(|f| !f.is_empty()) || field.as_array().is_some_and(|f| !f.is_empty()) {
                nothings(name, field, &mut found);
            }
        }
        assert!(found.is_empty(), "{id}: {found:?}");
        assert!(model["structuredContent"]["ref_inputs"].get("provider_format").is_none(), "how LiteGen writes to the vendor: {model}");
    }
    let model = &mcp.call("get_model", json!({ "id": "mock/animate-3d" })).await["structuredContent"];
    let presets = model["params"]["animations"]["presets"].as_array().unwrap();
    let of = |id: &str| presets.iter().find(|p| p["id"] == id).unwrap_or_else(|| panic!("{presets:?}"));
    assert_eq!((&of("mock:walk")["loopable"], &of("mock:walk")["canonical"]), (&json!(true), &json!("walk")));
    assert!(of("mock:wave").get("loopable").is_none() && model["_compact"].as_str().unwrap().contains("loopable"), "{model}");
    assert_eq!((&model["params"]["fps"]["min"], &model["params"]["output_formats"]["enum_values"][0]), (&json!(1), &json!("glb")), "what there is stays");
}

/// `list_gateway_models` showed 42 of 683 models, with no way to the others.
#[tokio::test]
async fn an_admins_agent_sees_every_model_the_gateway_has() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/admin/mcp");
    let off = mcp.call("update_gateway_model", json!({ "id": "mock/slow-image", "disabled": true })).await;
    assert!(!is_error(&off), "{off}");
    let all = mcp.call("list_gateway_models", json!({})).await;
    let models = all["structuredContent"]["data"].as_array().unwrap();
    assert_eq!(models.len(), litegen::capabilities::CapabilityRegistry::shipped().rows().len(), "every one of them");
    assert!(all["structuredContent"].get("_truncated").is_none() && text_of(&all).len() <= 50_000, "{} characters", text_of(&all).len());
    let of = |id: &str| models.iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("{id}")).clone();
    assert_eq!(of("mock/image-gen"), json!({ "id": "mock/image-gen", "media_type": "image" }), "what most have goes unsaid");
    assert_eq!(of("mock/slow-image"), json!({ "id": "mock/slow-image", "media_type": "image", "disabled": true }));
    assert!(all["structuredContent"]["_compact"].as_str().unwrap().contains("get_gateway_model"), "{}", all["structuredContent"]["_compact"]);
    let switched_off = mcp.call("list_gateway_models", json!({ "disabled": true })).await;
    assert_eq!(model_ids(&switched_off), ["mock/slow-image"]);

    // The ids to allow a key are in the list the AI endpoint has, too.
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let manager = mcp_support::create_key(&app, "read,admin").await;
    let mcp = Mcp::new(&app, "/admin/mcp").bearer(&manager);
    let usable = model_ids(&mcp.call("list_models", json!({ "media_type": "image" })).await);
    assert!(usable.contains(&"mock/image-gen".to_string()) && usable.iter().all(|id| id.starts_with("mock/")), "{usable:?}");
}

// ─── A slow image ─────────────────────────────────────────────────────────────

/// Many clients give a tool call up after 60 seconds and have no setting for
/// it. The image was made and billed, and nobody had its id. So a job that isn't
/// done by then answers with that.
#[tokio::test]
async fn a_slow_image_hands_back_its_id_before_the_client_gives_up() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over(db, dir.path()).await;
    let mcp = Mcp::new(&app, "/mcp");
    let ask = |more: serde_json::Value| with(&json!({ "model": "mock/visual-image-gen", "prompt": "a lighthouse job_ms=4000" }), &more);
    let started = Instant::now();
    let slow = mcp.call("generate_image", ask(json!({ "timeout_seconds": 1 }))).await;
    assert!(!is_error(&slow) && started.elapsed() < Duration::from_millis(3900), "{slow}");
    let id = slow["structuredContent"]["id"].as_str().unwrap().to_string();
    assert_eq!(slow["structuredContent"]["status"], "processing", "{slow}");
    assert!(notes_of(&slow).contains("wait_for_generation") && notes_of(&slow).contains(&id), "{}", notes_of(&slow));

    tokio::time::sleep(Duration::from_millis(4100).saturating_sub(started.elapsed())).await;
    litegen::proxy::poller::poll_once_presenting(&state.db, &state.router.registry, state.secrets_key, state.mode, &state.router.model3d_store, None).await;
    let done = mcp.call("wait_for_generation", json!({ "id": id })).await;
    assert_eq!(done["structuredContent"]["status"], "completed", "{done}");
    assert_eq!((blocks(&done, "image").len(), blocks(&done, "resource_link").len()), (1, 1), "the image, as if it had been quick");

    // With time enough the answer has the image itself.
    let whole = mcp.call("generate_image", ask(json!({}))).await;
    assert!(whole["structuredContent"]["data"][0]["url"].is_string() && whole["structuredContent"].get("_notes").is_none(), "{whole}");
    let tools = mcp.tools().await;
    let schema = &tools.iter().find(|t| t["name"] == "generate_image").unwrap()["inputSchema"]["properties"]["timeout_seconds"];
    assert_eq!((&schema["default"], &schema["type"]), (&json!(45), &json!("integer")), "{schema}");
}

/// "How much may I spend?" An empty list doesn't tell "as much as you like"
/// from "I didn't find out".
#[tokio::test]
async fn an_agent_that_nothing_limits_is_told_so() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (id, key) = mcp_support::create_key_with_id(&app, "generate").await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&key);
    let free = mcp.call("get_my_limits", json!({})).await;
    assert!(notes_of(&free).contains("Nothing limits you"), "{free}");
    let admin = mcp_support::create_key(&app, "read,admin").await;
    Mcp::new(&app, "/admin/mcp").bearer(&admin).call("set_key_limits", json!({ "id": id, "max_budget_usd": 5 })).await;
    let held = mcp.call("get_my_limits", json!({})).await;
    assert!(held["structuredContent"].get("_notes").is_none() && held["structuredContent"]["data"][0]["max_budget_usd"] == 5.0, "{held}");
}

// ─── In their own letters ─────────────────────────────────────────────────────

/// "failed to parse header value" was the answer for a customer called Zoë.
#[tokio::test]
async fn an_agent_names_customers_and_tags_in_their_own_letters() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let ask = |more: serde_json::Value| with(&json!({ "model": "mock/visual-image-gen", "prompt": "a cube", "preview": false }), &more);
    for (end_user, tag) in [("Zoë", "frühling"), ("春", "夏")] {
        let made = mcp.call("generate_image", ask(json!({ "end_user": end_user, "tags": [tag] }))).await;
        assert!(!is_error(&made), "{made}");
        let spent = Mcp::new(&app, "/admin/mcp").call("list_spend_logs", json!({ "end_user": end_user })).await;
        let logged = spent["structuredContent"]["data"].as_array().unwrap();
        assert_eq!(logged.len(), 1, "{spent}");
        assert!(logged[0]["end_user"] == end_user && logged[0]["tags"].as_array().unwrap().contains(&json!(tag)), "{spent}");
    }
    let refused = mcp.call("generate_image", ask(json!({ "idempotency_key": "schlüssel" }))).await;
    let said = text_of(&refused);
    assert!(is_error(&refused) && said.contains("idempotency_key must be 1 to 255 visible ASCII characters"), "{said}");
    let long = mcp.call("generate_image", ask(json!({ "end_user": "x".repeat(300) }))).await;
    assert!(
        is_error(&long) && text_of(&long).contains("end_user") && !text_of(&long).contains("x-litegen"),
        "by the argument, not the header: {}",
        text_of(&long)
    );
}

// ─── What a job made can be fetched ───────────────────────────────────────────

/// A slow image is paid for, and comes as a job's id. With `?toolsets=images,catalog`, which LiteGen's own pages name, the tool
/// that has the image was unknown. So was the one that takes the picture to edit from the user's computer.
#[tokio::test]
async fn each_group_that_starts_jobs_has_the_tools_around_one() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let of = async |groups: &str| Mcp::new(&app, &format!("/mcp?toolsets={groups}")).tool_names().await;
    for group in ["images", "videos", "models3d", "generations"] {
        let names = of(group).await;
        for tool in ["create_upload", "wait_for_generation", "get_generation_asset"] {
            assert_eq!(names.iter().filter(|name| *name == tool).count(), 1, "{group} has {tool}: {names:?}");
        }
    }
    assert!(!of("catalog,account").await.iter().any(|name| name == "wait_for_generation"), "nothing starts a job there");
    assert_eq!(of("images,videos,generations").await.iter().filter(|name| *name == "wait_for_generation").count(), 1, "once, however many have it");
}

/// The answer to an `idempotency_key` is kept for a day: "still being made", long after the image was there. Asked again, the
/// call has the image, as LiteGen's pages promise, or says that the job failed.
#[tokio::test]
async fn a_slow_image_asked_for_again_is_there_once_it_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(litegen::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (app, state) = harness::app_and_state_over(db, dir.path()).await;
    let mcp = Mcp::new(&app, "/mcp?toolsets=images,catalog");
    let ask = |prompt: &str, key: &str| json!({ "model": "mock/visual-image-gen", "prompt": prompt, "timeout_seconds": 1, "idempotency_key": key });
    let (good, bad) = (ask("a lighthouse job_ms=2500", "once"), ask("a harbour job_ms=2500 job_fails", "twice"));
    let mut ids = Vec::new();
    for asked in [&good, &bad] {
        let slow = mcp.call("generate_image", asked.clone()).await;
        ids.push(slow["structuredContent"]["id"].as_str().unwrap_or_else(|| panic!("{slow}")).to_string());
        let again = mcp.call("generate_image", asked.clone()).await;
        assert!(notes_of(&again).contains("wait_for_generation") && notes_of(&again).contains(&ids[ids.len() - 1]), "it is being made: {again}");
    }
    tokio::time::sleep(Duration::from_millis(2600)).await;
    litegen::proxy::poller::poll_once_presenting(&state.db, &state.router.registry, state.secrets_key, state.mode, &state.router.model3d_store, None).await;

    let done = mcp.call("generate_image", good).await;
    assert!(!is_error(&done), "{done}");
    let (data, notes) = (&done["structuredContent"], notes_of(&done));
    assert_eq!((&data["id"], &data["status"]), (&json!(ids[0]), &json!("completed")), "{done}");
    assert!(data["data"][0]["url"].is_string() && data["usage"]["cost_usd"].is_number(), "as the call itself answers: {done}");
    assert_eq!((blocks(&done, "image").len(), blocks(&done, "resource_link").len()), (1, 1), "{done}");
    assert!(notes.contains("nothing new was billed") && !notes.contains("still being made"), "{notes}");

    let failed = mcp.call("generate_image", bad).await;
    let (data, notes) = (&failed["structuredContent"], notes_of(&failed));
    assert_eq!((&data["id"], &data["status"]), (&json!(ids[1]), &json!("failed")), "{failed}");
    assert!(data["error"].as_str().is_some_and(|why| why.contains("mock job failed")), "{failed}");
    assert!(notes.contains("idempotency_key") && !notes.contains("still being made"), "a new one tries again: {notes}");
}

// ─── One call, one request ────────────────────────────────────────────────────

/// "Each tool call counts as one request", whatever LiteGen reads to answer it. An image took two of a key's requests a minute;
/// where the second was the one refused, the whole file came beside its link, eight million characters of it.
#[tokio::test]
async fn a_tool_call_takes_one_of_a_keys_requests() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = async |scopes: &str, rpm: u32| {
        mcp_support::create_key_from(&app, json!({ "name": format!("{rpm} a minute"), "scopes": scopes, "rpm_limit": rpm })).await.1
    };
    let refused = |result: &serde_json::Value| is_error(result) && text_of(result).contains("rate_limit_exceeded");

    let painter = key("generate", 3).await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&painter);
    for n in 1..=3 {
        let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": format!("cube {n}") })).await;
        assert!(!is_error(&made), "image {n} of 3: {made}");
        assert!(made["structuredContent"]["data"][0]["url"].is_string() && embedded(&made).is_empty(), "image {n} is linked, and not in the answer too");
    }
    assert!(refused(&mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "cube 4" })).await), "the limit holds");

    // What a call names by its id is read for that call.
    let maker = key("generate", 4).await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&maker);
    let image = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "preview": false })).await;
    let masks = json!({ "model": "mock/segment-image", "image_generation_id": image["structuredContent"]["id"], "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 64, "h": 64 }] });
    let cut = mcp.call("segment_image", masks).await;
    assert!(!is_error(&cut), "the second of four: {cut}");
    let mesh = mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await;
    let mesh = mesh["structuredContent"]["id"].as_str().unwrap_or_else(|| panic!("the third: {mesh}")).to_string();
    assert_eq!(mcp.call("wait_for_generation", json!({ "id": mesh })).await["structuredContent"]["status"], "completed");
    let fbx = mcp.call("convert_3d_model", json!({ "source_generation_id": mesh, "to": "fbx" })).await;
    assert!(!is_error(&fbx), "the fourth: {fbx}");
    let over = mcp.call("convert_3d_model", json!({ "source_generation_id": mesh, "to": "fbx" })).await;
    assert!(is_error(&over) && text_of(&over).contains("429"), "nothing is read for a call that is over the limit: {over}");

    // A tool that replaces reads what is there first.
    let manager = key("read,admin", 2).await;
    let (id, _) = mcp_support::create_key_with_id(&app, "generate").await;
    let admin = Mcp::new(&app, "/admin/mcp").bearer(&manager);
    for budget in [1, 2] {
        let set = admin.call("set_key_limits", json!({ "id": id, "max_budget_usd": budget })).await;
        assert!(!is_error(&set), "{budget} of 2: {set}");
    }
    assert!(refused(&admin.call("set_key_limits", json!({ "id": id, "max_budget_usd": 3 })).await));

    // A key may ask ten times as often how a job is doing. That covers what is read beside it, and nothing that is made:
    // here the answer about a job is sent as if it were the picture to cut out of.
    let asker = key("generate", 1).await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&asker);
    let base = image["structuredContent"]["data"][0]["url"].as_str().and_then(|url| url.split("/v1/").next()).unwrap_or_else(|| panic!("{image}"));
    let odd = json!({ "model": "mock/segment-image", "image_url": format!("{base}/v1/generations/{mesh}"), "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 9, "h": 9 }] });
    let first = mcp.call("segment_image", odd.clone()).await;
    assert!(is_error(&first) && !refused(&first), "it is no picture: {first}");
    let second = mcp.call("segment_image", odd).await;
    assert!(refused(&second), "one a minute: {second}");
}

/// The pictures shown beside a job's state are read for the question that they answer.
#[tokio::test]
async fn the_pictures_of_an_answer_take_no_request_of_their_own() {
    let (app, _db, _dir) = mcp_support::secured_app_with(Mode::SingleTenant, |c| c.storage_access.mode = litegen::access::AccessMode::Private).await;
    let (_, key) = mcp_support::create_key_from(&app, json!({ "name": "2 a minute", "scopes": "generate", "rpm_limit": 2 })).await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&key);
    let image = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube" })).await;
    let id = image["structuredContent"]["id"].as_str().unwrap_or_else(|| panic!("{image}"));
    for tool in ["get_generation", "wait_for_generation", "get_generation"] {
        let shown = mcp.call(tool, json!({ "id": id })).await;
        assert_eq!((is_error(&shown), blocks(&shown, "image").len()), (false, 1), "{tool}: {shown}");
    }
    let second = mcp.call("list_models", json!({ "media_type": "video" })).await;
    assert!(!is_error(&second), "the second of two: {second}");
}

// ─── Where a failure is ───────────────────────────────────────────────────────

/// "Why did my last one fail?" was answered with "nothing failed", minutes after: what fails at once is no generation, and only
/// in the request log. Whoever looks for it among the generations is told so.
#[tokio::test]
async fn what_failed_at_once_is_looked_for_in_the_request_log() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let mine = mcp_support::create_key(&app, "generate").await;
    let mcp = Mcp::new(&app, "/mcp").bearer(&mine);
    let failed = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a cube job_ms=50 job_fails" })).await;
    assert!(is_error(&failed), "{failed}");
    let id = failed["structuredContent"]["error"]["generation_id"].as_str().unwrap_or_else(|| panic!("{failed}")).to_string();
    let names_the_log = |said: &str| said.contains("list_request_logs") && said.contains("/admin/mcp") && said.contains("read");
    for asked in [json!({ "status": "failed" }), json!({})] {
        let listed = mcp.call("list_generations", asked.clone()).await;
        assert!(listed["structuredContent"]["data"].as_array().unwrap().is_empty() && names_the_log(&notes_of(&listed)), "{asked}: {listed}");
    }
    for tool in ["get_generation", "wait_for_generation", "list_generation_assets"] {
        let gone = mcp.call(tool, json!({ "id": id })).await;
        assert!(is_error(&gone) && text_of(&gone).contains("get_request_log") && text_of(&gone).contains("/admin/mcp"), "{tool}: {gone}");
        let nobodys = mcp.call(tool, json!({ "id": "litegen-img-nobodys" })).await;
        assert_eq!(text_of(&gone), text_of(&nobodys), "{tool}: that there was such a request isn't said");
    }
    let reader = mcp_support::create_key(&app, "read").await;
    let log = Mcp::new(&app, "/admin/mcp").bearer(&reader);
    let line = log.call("get_request_log", json!({ "id": id })).await;
    assert!(line["structuredContent"]["error"].as_str().is_some_and(|why| why.contains("mock job failed")), "there it is: {line}");

    // What LiteGen refuses itself is in neither, and nobody is sent looking for it.
    let refused = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a cube", "size": "3x3" })).await;
    assert!(is_error(&refused) && refused["structuredContent"]["error"].get("generation_id").is_none(), "{refused}");
    assert_eq!(log.call("list_request_logs", json!({})).await["structuredContent"]["total"], 1);
    let said = notes_of(&mcp.call("list_generations", json!({ "status": "failed" })).await);
    assert!(said.contains("refused itself") && said.contains("in neither"), "{said}");

    a_picture(&mcp).await;
    let some = mcp.call("list_generations", json!({})).await;
    assert!(some["structuredContent"].get("_notes").is_none(), "nobody asked for a failure: {some}");
    let failures = mcp.call("list_generations", json!({ "status": "failed" })).await;
    assert!(names_the_log(&notes_of(&failures)), "{failures}");
}

// ─── What holds the caller ────────────────────────────────────────────────────

/// "Nothing limits you here" was the answer for a key with a quota, a rate and one model to use.
#[tokio::test]
async fn an_agent_reads_everything_that_limits_it() {
    use litegen::api::middleware::DEFAULT_APP_ID;
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let limits = async |key: &str| Mcp::new(&app, "/mcp").bearer(key).call("get_my_limits", json!({})).await;
    let (_, held) = mcp_support::create_key_from(&app, json!({ "name": "held", "scopes": "generate", "token_quota": 6, "rpm_limit": 30 })).await;
    let tools = Mcp::new(&app, "/mcp").bearer(&held).tools().await;
    let described = tools.iter().find(|tool| tool["name"] == "get_my_limits").and_then(|tool| tool["description"].as_str()).unwrap_or_default();
    assert!(described.contains("USD"), "`token_quota` counts no tokens: {described}");
    let told = limits(&held).await;
    assert!(told["structuredContent"].get("_notes").is_none(), "{told}");
    assert_eq!((&told["structuredContent"]["key"]["token_quota"], &told["structuredContent"]["key"]["rpm_limit"]), (&json!(6.0), &json!(30)), "{told}");

    let (_, free) = mcp_support::create_key_with_id(&app, "generate").await;
    assert!(notes_of(&limits(&free).await).contains("Nothing limits you"), "whoever has no limit is told so still");
    let set = Mcp::new(&app, "/admin/mcp")
        .bearer(mcp_support::MASTER_KEY)
        .call("set_app_allowed_models", json!({ "app_id": DEFAULT_APP_ID, "mode": "select", "models": ["mock/image-gen"] }))
        .await;
    assert!(!is_error(&set), "{set}");
    let told = limits(&free).await;
    assert_eq!(told["structuredContent"]["models_restricted_by"], json!(["app"]), "{told}");
    assert!(notes_of(&told).contains("list_models") && !notes_of(&told).contains("Nothing limits"), "{told}");
}

// ─── Files that are gone, or that ask who opens them ──────────────────────────

/// A deleted file was handed out as if it were there: its link opens nothing.
#[tokio::test]
async fn a_file_that_is_gone_is_no_link() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let picture = a_picture(&mcp).await;
    let mesh =
        mcp.call("generate_3d_model", json!({ "model": "mock/mesh-3d", "prompt": "a fox" })).await["structuredContent"]["id"].as_str().unwrap().to_string();
    let clip = mcp.call("generate_video", json!({ "model": "mock/visual-video-gen", "prompt": "waves" })).await["structuredContent"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (id, status_tool) in [(picture, None), (mesh, Some("get_3d_model_status")), (clip, Some("get_video_status"))] {
        assert_eq!(mcp.call("wait_for_generation", json!({ "id": id })).await["structuredContent"]["status"], "completed", "{id}");
        let tools = ["get_generation", "wait_for_generation", "list_generation_assets"].into_iter().chain(status_tool);
        let tools: Vec<&str> = tools.collect();
        for tool in &tools {
            assert!(!blocks(&mcp.call(tool, json!({ "id": id })).await, "resource_link").is_empty(), "{tool} {id}: it is there");
        }
        assert!(!is_error(&mcp.call("delete_generation", json!({ "id": id })).await));
        for tool in &tools {
            let gone = mcp.call(tool, json!({ "id": id })).await;
            assert!(blocks(&gone, "resource_link").is_empty() && blocks(&gone, "image").is_empty(), "{tool} {id}: {gone}");
            assert!(gone["structuredContent"]["files_deleted_at"].is_string() && notes_of(&gone).contains("deleted"), "{tool} {id}: {gone}");
        }
        let listed = mcp.call("list_generations", json!({})).await;
        let line = listed["structuredContent"]["data"].as_array().unwrap().iter().find(|line| line["id"] == id.as_str()).unwrap().clone();
        assert!(line.get("result_url").is_none() && line["files_deleted_at"].is_string() && line["files_deleted_reason"] == "deleted", "{line}");
    }
}

/// Where an app keeps its files private, a link answers whoever may read the file and nobody else. The agent is told, and how
/// it gets the file: somebody who signed in has no key at all.
#[tokio::test]
async fn a_link_that_asks_for_a_key_says_so() {
    use litegen::access::AccessMode;
    for (mode, asks) in [(AccessMode::Private, true), (AccessMode::Signed, false), (AccessMode::Public, false)] {
        let (app, _db, _dir) = mcp_support::app(|c| c.storage_access.mode = mode).await;
        let mcp = Mcp::new(&app, "/mcp");
        let made = mcp.call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a cube" })).await;
        let id = made["structuredContent"]["id"].as_str().unwrap().to_string();
        let mut answers = vec![("generate_image", made)];
        for (tool, args) in [
            ("get_generation", json!({ "id": id })),
            ("wait_for_generation", json!({ "id": id })),
            ("list_generation_assets", json!({ "id": id })),
            ("list_generations", json!({})),
        ] {
            answers.push((tool, mcp.call(tool, args).await));
        }
        for (tool, answer) in answers {
            let said = if answer["structuredContent"].get("_notes").is_some() { notes_of(&answer) } else { String::new() };
            assert_eq!(said.contains("key") && said.contains("get_generation_asset"), asks, "{mode:?}, {tool}: {answer}");
        }
        let file = mcp.call("get_generation_asset", json!({ "id": id, "index": 0, "preview": false })).await;
        assert_eq!(embedded(&file).len(), 1, "{mode:?}: as the note says: {file}");
    }
}

// ─── A file on the user's computer ────────────────────────────────────────────

/// "relative URL without a base" was the answer to "use ~/Desktop/photo.png", with no word of `create_upload`.
#[tokio::test]
async fn a_path_on_the_users_computer_is_answered_with_create_upload() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let mcp = Mcp::new(&app, "/mcp");
    let image = |kind: &str, value: &str| {
        (
            "generate_image",
            json!({ "model": "mock/base64-refs-image", "prompt": "at night", "reference_images": [{ "type": kind, "value": value, "role": "init" }] }),
        )
    };
    for (tool, args) in [
        image("url", "~/Desktop/photo.png"),
        image("url", "file:///Users/me/photo.png"),
        image("base64", "/Users/me/photo.png"),
        (
            "generate_video",
            json!({ "model": "mock/extend-video", "prompt": "on", "source_video": { "type": "url", "value": "/Users/me/clip.gif", "format": "gif" } }),
        ),
        ("generate_3d_model", json!({ "model": "mock/rig-3d", "source_model": { "type": "url", "value": r"C:\me\fox.glb", "format": "glb" } })),
        ("segment_image", json!({ "model": "mock/segment-image", "image_url": "~/photo.png", "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 8, "h": 8 }] })),
        ("convert_3d_model", json!({ "source_url": "/Users/me/fox.glb", "to": "obj" })),
        ("convert_3d_model", json!({ "data_base64": "/Users/me/fox.glb", "to": "obj" })),
    ] {
        let refused = mcp.call(tool, args.clone()).await;
        let said = text_of(&refused);
        assert!(is_error(&refused) && said.contains("create_upload") && !said.contains("/v1/uploads"), "{tool} {args}: {said}");
    }
    let (tool, args) = image("file", "/Users/me/photo.png");
    let said = text_of(&mcp.call(tool, args).await);
    assert!(said.contains("`upload`") && !said.contains("blob"), "of the kinds there are here: {said}");
}
