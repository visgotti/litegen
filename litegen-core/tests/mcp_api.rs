//! LiteGen's MCP endpoints over the real route table: `/mcp` (the AI API) and
//! `/admin/mcp` (the management API), on both protocol revisions clients use.

mod harness;
mod mcp_support;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use litegen::config::Mode;
use mcp_support::{Mcp, CURRENT, LEGACY};
use serde_json::json;
use tower::ServiceExt;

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
    let req = Request::builder()
        .method("GET")
        .uri("/mcp")
        .header("host", "localhost")
        .header("accept", "text/event-stream")
        .body(Body::empty())
        .unwrap();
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
    let origin_ok = Mcp::new(&app, "/mcp")
        .host("app.example.com")
        .header("origin", "https://app.example.com")
        .rpc("server/discover", json!({}))
        .await;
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

// ─── Task 5: tools/list per credential ────────────────────────────────────────

/// Every AI-endpoint tool a non-user key can see: the 19 AI tools, the
/// endpoint-shared `get_my_limits`, and `wait_for_generation`.
const AI_TOOLS_FOR_KEYS: usize = 24;

#[tokio::test]
async fn ai_key_is_exactly_ai() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate").await;

    let ai = Mcp::new(&app, "/mcp").bearer(&key).tool_names().await;
    assert_eq!(ai.len(), AI_TOOLS_FOR_KEYS, "{ai:?}");
    for tool in ["generate_image", "list_models", "wait_for_generation", "get_my_limits"] {
        assert!(ai.contains(&tool.to_string()), "{tool} missing: {ai:?}");
    }
    assert!(!ai.contains(&"get_current_user".to_string()), "a key is not a signed-in user");

    let admin = Mcp::new(&app, "/admin/mcp").bearer(&key).tool_names().await;
    assert_eq!(admin, vec!["get_my_limits".to_string()]);
}

#[tokio::test]
async fn default_key_lists_ai_and_admin_reads() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let key = mcp_support::create_key(&app, "generate,read").await;

    assert_eq!(Mcp::new(&app, "/mcp").bearer(&key).tool_names().await.len(), AI_TOOLS_FOR_KEYS);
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
    assert_eq!(names, vec!["estimate_image_cost", "generate_image", "segment_image"]);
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
    assert_eq!(current_names.len(), AI_TOOLS_FOR_KEYS);
}

// ─── Task 6: tools/call through the API router ────────────────────────────────

fn text_of(result: &serde_json::Value) -> String {
    result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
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
    let result = Mcp::new(&app, "/mcp")
        .bearer(&key)
        .call("generate_image", json!({ "model": "mock/image-gen", "prompt": "a red cube", "preview": false }))
        .await;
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
    let rpc = Mcp::new(&app, "/mcp")
        .rpc("tools/call", json!({ "name": "generate_image", "arguments": { "model": "mock/image-gen", "prompt": 5 } }))
        .await;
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

    let set = Mcp::new(&app, "/admin/mcp")
        .bearer(&admin_key)
        .call("set_key_limits", json!({ "id": key_id, "max_budget_usd": 0.0000001 }))
        .await;
    assert!(!is_error(&set), "{set}");

    let result = Mcp::new(&app, "/mcp")
        .bearer(&key)
        .call("generate_image", json!({ "model": "mock/expensive-image", "prompt": "x", "preview": false }))
        .await;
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
    let registry = litegen::capabilities::CapabilityRegistry::from_dir(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../models"))).unwrap();
    assert_eq!(all["data"].as_array().unwrap().len(), registry.served().len());
    assert!(all["_truncated"].is_null() && chars <= 100_000, "{chars} characters");
}

fn model_ids(result: &serde_json::Value) -> Vec<String> {
    let data = result["structuredContent"]["data"].as_array().unwrap_or_else(|| panic!("a model list: {result}"));
    data.iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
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

/// The list is what an agent chooses from, so each model is a line of facts
/// with its price; `get_model` has the rest. Whole entries cost an agent about
/// 2,000 characters a model.
#[tokio::test]
async fn list_models_is_a_short_list_to_choose_from() {
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let result = Mcp::new(&app, "/mcp").call("list_models", json!({})).await;
    let models = result["structuredContent"]["data"].as_array().unwrap();
    assert!(models.len() > 20, "{}", models.len());
    let kept = ["id", "name", "description", "provider", "media_type", "task", "status", "replaced_by", "is_available", "base_cost_usd", "tags"];
    // What nearly every model says is said once, for all of them.
    assert!(result["structuredContent"]["_compact"].as_str().unwrap().contains("unless it says otherwise"), "{result}");
    assert!(models.iter().any(|m| m["task"] == "segment") && models.iter().all(|m| m["task"] != "generate" && m["status"] != "active" && m["is_available"] != true));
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
    // mock/visual-image-gen renders a real PNG (mock/image-gen's 1x1 placeholder
    // is not decodable, so it gets no preview); 1024x1024 exercises the downscale.
    let result = Mcp::new(&app, "/mcp")
        .call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "size": "1024x1024" }))
        .await;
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
        let result = mcp
            .call("generate_image", json!({ "model": "mock/visual-image-gen", "prompt": "a red cube", "keep_outputs": false, "preview": preview }))
            .await;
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
    let result = Mcp::new(&app, "/mcp")
        .call("generate_image", json!({ "model": "mock/image-gen", "prompt": "a red cube", "preview": false }))
        .await;
    assert!(!is_error(&result), "{result}");
    assert!(blocks(&result, "image").is_empty(), "{result}");
}

#[tokio::test]
async fn convert_round_trip() {
    use base64::Engine;
    let (app, _db, _dir) = mcp_support::app(|_| {}).await;
    let triangle = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let result = Mcp::new(&app, "/mcp")
        .call(
            "convert_3d_model",
            json!({ "from": "obj", "to": "glb", "data_base64": base64::engine::general_purpose::STANDARD.encode(triangle) }),
        )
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
        .rpc(
            "tools/call",
            json!({ "name": "wait_for_generation", "arguments": { "id": id, "timeout_seconds": 3 }, "_meta": { "progressToken": "p1" } }),
        )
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
        .rpc(
            "tools/call",
            json!({ "name": "wait_for_generation", "arguments": { "id": id, "timeout_seconds": 1 }, "_meta": { "progressToken": "p" } }),
        )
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
/// generation routes' budget. At `max_in_flight: 1` (a 25 MiB budget) a
/// 13 MiB call is answered as the same body sent directly is, rather than
/// 503 on every retry.
#[tokio::test]
async fn an_mcp_call_is_charged_once_against_the_generation_body_budget() {
    let (app, _db, _dir) = mcp_support::app(|c| c.backpressure.max_in_flight = 1).await;
    let args = json!({ "model": "mock/image-gen", "prompt": "x".repeat(13 * 1024 * 1024) });
    let head = |text: &str| text.chars().take(300).collect::<String>();
    // The same body sent directly fits the budget and is validated.
    let direct = Request::builder()
        .method("POST")
        .uri("/v1/images/cost")
        .header("content-type", "application/json")
        .body(Body::from(args.to_string()))
        .unwrap();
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

#[tokio::test]
async fn wait_rides_out_the_rate_limit() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    let (key, id) = limited_key_with_job(&app, 60).await;

    // Spend the rest of the key's minute.
    let mut limited = false;
    for _ in 0..200 {
        let req = Request::builder().uri("/v1/limits/me").header("authorization", format!("Bearer {key}")).body(Body::empty()).unwrap();
        if raw(&app, req).await.0 == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
    }
    assert!(limited, "the key never hit its limit");

    let result = Mcp::new(&app, "/mcp").bearer(&key).call("wait_for_generation", json!({ "id": id, "timeout_seconds": 5 })).await;
    assert!(!is_error(&result), "the wait sat out the 429 instead of failing: {result}");
}

#[tokio::test]
async fn wait_leaves_room_in_the_rate_limit() {
    let (app, _db, _dir) = mcp_support::secured_app(Mode::SingleTenant).await;
    // Six a minute: reading every 20 s spends half of them.
    let (key, id) = limited_key_with_job(&app, 6).await;

    let started = std::time::Instant::now();
    let result = Mcp::new(&app, "/mcp").bearer(&key).call("wait_for_generation", json!({ "id": id, "timeout_seconds": 5 })).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "the next read is 20 s off, past the timeout, so it returns at once");
    assert!(!is_error(&result), "{result}");
    assert!(notes_of(&result).contains("Call wait_for_generation again"), "one read, still running: {result}");
}
