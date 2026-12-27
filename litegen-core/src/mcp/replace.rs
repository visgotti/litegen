//! A route that replaces all that it stores clears whatever a request leaves
//! out. An agent sends what it was asked to change: "let this key use one model
//! only" took the key's budget off, and nothing said so. So before a tool of
//! such a route runs, what is stored is read, as the caller, and a call that
//! would clear something without a word of it is refused, with a list of what.
//! The HTTP API stays as its documents have it (`docs/management-api.md`).

use axum::http::{StatusCode, Uri};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject};
use serde_json::{json, Map, Value};

use super::auth::Caller;
use super::registry::ToolSpec;
use super::schema::{ArgPlan, BodyPlan};
use super::{content, dispatch, McpShared};
use crate::management::runtime;
use crate::management::types::{ProviderSecrets, ProviderSettings};

/// Each such tool, and what it replaces all of.
const REPLACES: [(&str, &str); 10] = [
    ("set_key_limits", "the key's limits"),
    ("set_app_limits", "the app's limits"),
    ("set_member_limits", "the member's limits"),
    ("set_org_limits", "the organization's limits"),
    ("set_end_user_limits", "the end user's limits"),
    ("set_org_cap", "the gateway's limits for the organization"),
    ("set_gateway_settings", "the gateway's settings"),
    ("set_gateway_provider", "the provider's saved settings"),
    ("set_app_access", "the app's own file access settings"),
    ("set_app_storage", "the app's storage settings"),
];

/// What `set_gateway_settings` keeps when a call leaves it out, unlike the rest
/// (`runtime::keep_what_is_left_out`).
const KEPT_SETTINGS: [&str; 5] = [
    "encrypt_provider_credentials",
    "default_org_max_budget_usd",
    "default_org_budget_duration",
    "default_end_user_max_budget_usd",
    "default_end_user_budget_duration",
];

/// The longest value a refusal shows whole.
const SHOWN: usize = 300;

/// What `tool` replaces all of, if it does.
pub fn what(tool: &str) -> Option<&'static str> {
    REPLACES.iter().find(|(name, _)| *name == tool).map(|(_, what)| *what)
}

/// The refusal of a call that would clear something it doesn't name, if it
/// would. `uri` is where the call is about to go, and what is stored is read
/// there too.
pub async fn refusal(shared: &McpShared, caller: &Caller, spec: &ToolSpec, plan: &ArgPlan, args: &JsonObject, uri: &Uri) -> Option<CallToolResult> {
    let (tool, BodyPlan::Flattened(fields)) = (spec.def.name, &plan.body) else { return None };
    let what = what(tool)?;
    // The route refuses a field it doesn't have, and says which it has.
    if args.keys().any(|name| !plan.takes(name)) {
        return None;
    }
    let read = dispatch::get(shared, caller, &uri.to_string()).await;
    // Nothing is stored; or there is no such thing, which the route says best.
    if read.status == StatusCode::NOT_FOUND {
        return None;
    }
    let answer = serde_json::from_slice(&read.body).ok();
    if !read.status.is_success() {
        return Some(content::error_result(spec, &read, answer));
    }
    let cleared = cleared(shared, tool, fields, args, answer.unwrap_or_default()).await;
    if cleared.is_empty() {
        return None;
    }
    let list: Vec<String> = cleared.iter().map(|(name, value)| format!("{name} ({})", shown(value))).collect();
    let them = if cleared.len() == 1 { "Send it to keep it, or null to clear it." } else { "Send them to keep them, or null to clear them." };
    let mut said = format!("{tool} replaces all of {what}. Left out, and so cleared: {}. Nothing was changed. {them}", list.join(", "));
    if tool == "set_gateway_provider" {
        said.push_str(" update_gateway_provider changes what it is sent and keeps the rest.");
    }
    let mut answer = crate::api::errors::error_body(axum::http::StatusCode::CONFLICT, "would_clear", &said);
    answer["error"]["left_out"] = json!(cleared);
    answer["status"] = json!(409);
    let mut refused = CallToolResult::error(vec![ContentBlock::text(said)]);
    refused.structured_content = Some(answer);
    Some(refused)
}

/// What is stored, by the `answer` of the route's own GET, and would be cleared
/// by a call that sends `args`: by argument, with the value to send to keep it.
async fn cleared(shared: &McpShared, tool: &str, fields: &[String], args: &JsonObject, mut answer: Value) -> Map<String, Value> {
    let stored = match tool {
        "set_gateway_settings" => answer["settings"].take(),
        "set_app_access" => answer["overrides"].take(),
        _ => answer,
    };
    let Value::Object(mut stored) = stored else { return Map::new() };
    let mut headers = None;
    match tool {
        "set_gateway_settings" => stored.retain(|name, _| !KEPT_SETTINGS.contains(&name.as_str())),
        "set_app_storage" => stored.retain(|name, value| !is_the_default(name, value)),
        "set_gateway_provider" => {
            let saved = saved_settings(shared, args.get("name").and_then(Value::as_str).unwrap_or_default()).await;
            stored.retain(|name, _| saved.contains(&name.as_str()));
            headers = stored.remove("extra_header_names").and_then(|names| headers_left_out(names, args));
        }
        _ => {}
    }
    stored.retain(|name, value| fields.contains(name) && !args.contains_key(name) && !content::is_nothing(value));
    stored.extend(headers.map(|names| ("extra_header_names".to_string(), names)));
    stored
}

/// Whether an app's storage has `value` for `field` without a word of it, so
/// that a call which leaves it out changes nothing.
fn is_the_default(field: &str, value: &Value) -> bool {
    match field {
        "backend" => value == "s3",
        "region" => value == "us-east-1",
        "credential_mode" => value == "access_key",
        "fallback_to_litegen_store" => *value == true,
        _ => false,
    }
}

/// The headers of a provider that a call neither gives a value nor names among
/// those that keep theirs.
fn headers_left_out(names: Value, args: &JsonObject) -> Option<Value> {
    let (sent, kept) = (args.get("extra_headers"), args.get("extra_header_names"));
    if [sent, kept].iter().any(|arg| arg.is_some_and(Value::is_null)) {
        return None;
    }
    let Value::Array(mut names) = names else { return None };
    names.retain(|name| {
        let is = |given: &str| name.as_str().is_some_and(|name| name.eq_ignore_ascii_case(given));
        !sent.and_then(Value::as_object).is_some_and(|sent| sent.keys().any(|header| is(header)))
            && !kept.and_then(Value::as_array).is_some_and(|kept| kept.iter().filter_map(Value::as_str).any(is))
    });
    (!names.is_empty()).then_some(Value::Array(names))
}

/// The settings of provider `name` that hold because they were saved, where its
/// view shows them no differently from the configuration file's: those that
/// would be others without them.
async fn saved_settings(shared: &McpShared, name: &str) -> Vec<&'static str> {
    let state = &shared.state;
    let Some(store) = state.db.management() else { return Vec::new() };
    let Ok(Some(row)) = store.get_provider_config(name).await else { return Vec::new() };
    // Of one that can't be opened, the route says so and saves nothing.
    let Ok((_, saved)) = runtime::open_config(state, &row) else { return Vec::new() };
    let file = runtime::env_config(state, name);
    let in_force = |settings: &ProviderSettings| runtime::effective_config(file.as_ref(), &ProviderSecrets::default(), settings);
    let (with, without) = (in_force(&saved), in_force(&ProviderSettings::default()));
    let differ = [
        ("api_base", with.api_base != without.api_base),
        ("model_mapping", with.model_mapping != without.model_mapping),
        ("extra_header_names", with.extra_headers != without.extra_headers),
        ("options", with.options != without.options),
        ("region", with.region != without.region),
        ("credentials_extra", with.credentials_extra != without.credentials_extra),
        ("enabled", with.enabled != without.enabled),
    ];
    differ.into_iter().filter(|(_, differs)| *differs).map(|(name, _)| name).collect()
}

/// `value` in a refusal: a text bare, 10.0 as 10, the rest as JSON, and no more
/// of it than [`SHOWN`]. All of it is in the refusal's data.
fn shown(value: &Value) -> String {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(whole) if whole.fract() == 0.0 && whole.abs() < 1e15 => format!("{whole:.0}"),
            _ => n.to_string(),
        },
        other => other.to_string(),
    };
    if text.chars().count() <= SHOWN {
        return text;
    }
    format!("{}…", text.chars().take(SHOWN).collect::<String>())
}
