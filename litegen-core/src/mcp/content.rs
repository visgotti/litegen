//! Turning an API reply into an MCP tool result. Successes carry the JSON as
//! `structuredContent` and as text (for clients that read only text); errors
//! carry the API's own status, code and message as a tool error, so the model
//! can read it and correct the call. Generated images also come back as small
//! previews, and files as `resource_link`s or embedded blobs.

use base64::Engine;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Resource, ResourceContents};
use serde_json::{json, Value};

use super::auth::Caller;
use super::dispatch::{self, HttpReply};
use super::registry::{SpecKind, ToolSpec};
use super::schema::{BILLED, GENERATE_IMAGE};
use super::{words, McpShared};
use crate::util::blocking::image_work;
use crate::util::content::{decode_base64, decode_image, picture_memory};

/// The most text one result may carry: under claude.ai's ~150,000-character
/// cap and near Claude Code's 25,000-token one.
pub const MAX_TEXT_CHARS: usize = 100_000;
/// Previews per call, their longest side, and their JPEG quality. Claude Code
/// counts images against its output cap, so they stay small.
const MAX_PREVIEWS: usize = 2;
const PREVIEW_EDGE: u32 = 512;
const PREVIEW_QUALITY: u8 = 80;
/// JPEG quality of an image too large to embed as it is.
const LARGE_IMAGE_QUALITY: u8 = 92;
/// Largest image fetched for a preview.
const MAX_PREVIEW_SOURCE_BYTES: usize = 16 * 1024 * 1024;
/// How long that image's host has to send it.
const PREVIEW_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
/// Largest file embedded in a result; above it, a link (or an error).
pub const MAX_EMBEDDED_BYTES: usize = 8 * 1024 * 1024;
/// Largest image asset returned as a preview by get_generation_asset.
const MAX_PREVIEWED_ASSET_BYTES: usize = 4 * 1024 * 1024;
/// A `b64_json` longer than this is replaced in text and structured copies.
const MAX_INLINE_BASE64: usize = 1_024;

/// Shape a tool's reply: JSON with links and previews, a file, or an error.
pub async fn to_result(shared: &McpShared, caller: &Caller, spec: &ToolSpec, args: &JsonObject, reply: &HttpReply) -> CallToolResult {
    let name = spec.def.name;
    // `/health` answers 503 when a provider is unhealthy, for a load balancer
    // to read. The tool was asked for that report, so it is the result.
    let report = name == "get_provider_health" && reply.status == axum::http::StatusCode::SERVICE_UNAVAILABLE && is_health_report(reply);
    if !reply.status.is_success() && !report {
        return error_result(spec, reply, serde_json::from_slice(&reply.body).ok());
    }
    let says_json = content_type(reply).is_none_or(|ct| ct.contains("json"));
    let json = (says_json && !reply.file).then(|| serde_json::from_slice::<Value>(&reply.body).ok()).flatten();
    let Some(mut parsed) = json else {
        let mut result = file_result(shared, caller, spec, args, reply).await;
        for said in notes(reply) {
            note(&mut result, said);
        }
        return result;
    };
    let sources = if wants_previews(args) { pictures_in(name, &parsed) } else { Vec::new() };
    let files = inline_files(shared, caller, name, &mut parsed).await;
    match name {
        "get_model" => tell_what_there_is(&mut parsed),
        "list_models" => summarize_models(&mut parsed),
        "list_generations" => summarize_generations(&mut parsed),
        "list_gateway_models" => summarize_gateway_models(&mut parsed),
        "create_upload" => say_how_to_send(&mut parsed),
        _ => {}
    }
    let nothing_usable =
        name == "list_models" && args.get("all").and_then(Value::as_bool) != Some(true) && parsed["data"].as_array().is_some_and(Vec::is_empty);
    let mut result = shaped_json(spec, reply, Some(parsed));
    if nothing_usable {
        note(&mut result, NOTHING_USABLE);
    }
    if name == "get_my_limits" {
        say_what_limits(&mut result);
    }
    if name == "list_generations" && (asks_for_failures(args) || result.structured_content.as_ref().is_some_and(|list| list["total"] == 0)) {
        note(&mut result, FAILED_AT_ONCE);
    }
    if name == "create_upload" {
        note(&mut result, AFTER_AN_UPLOAD_LINK);
    }
    if name == GENERATE_IMAGE && reply.status == axum::http::StatusCode::ACCEPTED {
        let id = result.structured_content.as_ref().and_then(|job| job["id"].as_str()).unwrap_or_default().to_string();
        note(
            &mut result,
            format!("The image is still being made. Call wait_for_generation with id \"{id}\" for it: don't send this request again, or you pay for two."),
        );
    }
    // A job's state, in place of an answer given before it ended (`dispatch::as_it_stands`).
    if name == GENERATE_IMAGE && result.structured_content.as_ref().is_some_and(|job| ["failed", "cancelled"].iter().any(|end| job["status"] == *end)) {
        note(&mut result, "No image came of this, and it costs nothing. To try again, send the request with a new idempotency_key: this one answers with the same for 24 hours.");
    }
    link_files(shared, name, &mut result);
    result.content.extend(files);
    attach(&mut result, previews(shared, caller, sources).await);
    result
}

/// Say so where nothing limits the caller, since an empty answer doesn't tell
/// that from "I didn't find out"; and where the models are limited by a list that
/// isn't in the answer.
fn say_what_limits(result: &mut CallToolResult) {
    let Some(limits) = &result.structured_content else { return };
    let restricted = limits["models_restricted_by"].as_array().is_some_and(|by| !by.is_empty());
    if restricted {
        note(result, "Not every model is allowed here: list_models lists those you may use.");
    } else if limits["total"] == 0 && limits["key"]["token_quota"].is_null() && limits["key"]["rpm_limit"].is_null() {
        note(result, "Nothing limits you here: no budget, no quota, no list of models and no rate.");
    }
}

fn asks_for_failures(args: &JsonObject) -> bool {
    args.get("status").and_then(Value::as_str).is_some_and(|status| status.trim().eq_ignore_ascii_case("failed"))
}

/// A generation is what a vendor took or made. What fails before that is a line
/// of the request log, and somebody who asks why their last one failed has to
/// be told where that is, and that a refusal of LiteGen's own is nowhere.
const FAILED_AT_ONCE: &str = "A request that failed at once isn't among these: list_request_logs has it, with the reason, on /admin/mcp for a key with the read scope. One that LiteGen refused itself, for a parameter or a limit, is in neither: only its answer said why.";

/// Add to a new upload link the command that sends the file, whole but for
/// its path, and the reference to pass after.
fn say_how_to_send(link: &mut Value) {
    let (Some(id), Some(url)) = (link["id"].as_str(), link["upload_url"].as_str()) else { return };
    let (command, reference) = (format!("curl --fail-with-body -T 'FILE' '{url}'"), json!({ "type": "upload", "value": id }));
    link["command"] = json!(command);
    link["reference"] = reference;
}

const AFTER_AN_UPLOAD_LINK: &str = "Within 15 minutes, run command in a shell on the machine that has the file, with its path for FILE. Then pass reference in reference_images, with a role, or as source_video or source_model, with its format; segment_image takes the id as image_upload_id, and convert_3d_model as source_upload_id. If you have no shell, give the user the command, or ask for a public URL.";

/// Say something beside a result's data. It goes into the data, as `_notes`,
/// and so into both copies of the result. A text block of its own would be
/// lost: Claude Code shows the model the structured copy and leaves out the
/// text (2.1.357, 2026-12-23); others show the text alone.
pub fn note(result: &mut CallToolResult, text: impl Into<String>) {
    let text = text.into();
    let Some(Value::Object(data)) = &mut result.structured_content else {
        result.content.push(ContentBlock::text(text));
        return;
    };
    if let Value::Array(notes) = data.entry("_notes").or_insert_with(|| json!([])) {
        notes.push(json!(text));
    }
    // The first block is the data as text.
    if let Some(copy) = result.content.first_mut() {
        *copy = ContentBlock::text(Value::Object(data.clone()).to_string());
    }
}

fn is_health_report(reply: &HttpReply) -> bool {
    serde_json::from_slice::<Value>(&reply.body).is_ok_and(|body| body["providers"].is_array())
}

/// What follows an empty `list_models`: why it can be empty, and who can fix it.
const NOTHING_USABLE: &str = "No model matches that you can use right now: your key's or organization's limits allow none, there is no vendor key you may use for those they allow, or that key lacks what the model needs beside it (its needs_setting). all: true lists every model, and is_available says which you can use. An organization can store vendor keys of its own (Providers in the dashboard); a gateway admin sets up a provider on /admin/mcp.";

/// A 2xx JSON reply as a result: base64 image data replaced by a pointer,
/// then fitted under the size cap, as `structuredContent` and as text.
pub fn json_result(spec: &ToolSpec, reply: &HttpReply) -> CallToolResult {
    shaped_json(spec, reply, serde_json::from_slice(&reply.body).ok())
}

/// [`json_result`] for a body already parsed (`None`: not JSON).
fn shaped_json(spec: &ToolSpec, reply: &HttpReply, body: Option<Value>) -> CallToolResult {
    let mut value = match body {
        Some(Value::Object(map)) => Value::Object(map),
        Some(Value::Array(items)) => json!({ "items": items }),
        Some(other) => json!({ "value": other }),
        None => json!({ "value": String::from_utf8_lossy(&reply.body) }),
    };
    redact_base64(&mut value);
    let pages = matches!(&spec.kind, SpecKind::Http(plan) if plan.query.iter().any(|name| name == "per_page"));
    let value = fit(spec.def.name, pages, value, MAX_TEXT_CHARS);
    let mut result = CallToolResult::success(vec![ContentBlock::text(value.to_string())]);
    result.structured_content = Some(value);
    for said in notes(reply) {
        note(&mut result, said);
    }
    result
}

/// A non-2xx reply as a tool error: "HTTP 402 budget_exceeded: …", and what to do
/// next. A client may give its model the data in place of the text, so the
/// message in it says the same.
pub fn error_result(spec: &ToolSpec, reply: &HttpReply, parsed: Option<Value>) -> CallToolResult {
    let mut error =
        parsed.as_ref().and_then(|v| v.get("error")).cloned().unwrap_or_else(|| json!({ "message": String::from_utf8_lossy(&reply.body).trim().to_string() }));
    let code = error
        .get("code")
        .or_else(|| error.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| reply.status.canonical_reason().unwrap_or("error"))
        .to_string();
    // Written for whoever calls the API: an agent has tools and no routes.
    let mut said = words::here(error.get("message").and_then(Value::as_str).unwrap_or(""), spec.def.surfaces);
    let names_a_model = said.contains("list_models") || said.contains("Did you mean");
    let mut add = |sentence: String| {
        if !said.is_empty() {
            said.push_str(if said.ends_with(['.', '?', '!']) { " " } else { ". " });
        }
        said.push_str(&sentence);
    };
    // A 504 `vendor_timeout` whose job can still be delivered names the
    // generation it goes to, still `processing`.
    let processing = error.get("status").and_then(Value::as_str) == Some("processing");
    let retryable = error.get("retryable").and_then(Value::as_bool);
    if let Some(id) = error.get("generation_id").and_then(Value::as_str).filter(|id| processing && !id.is_empty()) {
        add(format!("The job is still running as generation {id}: call wait_for_generation with id \"{id}\" for its result."));
    } else if retryable == Some(false) && reply.status.is_server_error() && BILLED.contains(&spec.def.name) {
        // Its vendor may have made it (`ErrorDetail::retryable`), and trying
        // again is what suggests itself.
        add("Its vendor may have made it all the same, or be making it, and bill it: don't send it again without asking the user.".to_string());
    }
    // Not where the message has named the model already: the list is long.
    if PICK_ANOTHER_MODEL.contains(&code.as_str()) && !names_a_model {
        add("list_models shows the models you can use.".to_string());
    }
    if retryable == Some(true) {
        let after = reply.headers.get("retry-after").and_then(|v| v.to_str().ok()).map(|secs| format!(" in {secs} s")).unwrap_or_default();
        add(format!("You can send it again{after}."));
    }
    let mut result = CallToolResult::error(vec![ContentBlock::text(format!("HTTP {} {code}: {said}", reply.status.as_u16()))]);
    if let Value::Object(error) = &mut error {
        if let Some(Value::String(param)) = error.get_mut("param") {
            *param = words::here(param, spec.def.surfaces);
        }
        error.insert("message".into(), json!(said));
    }
    result.structured_content = Some(json!({ "status": reply.status.as_u16(), "error": error }));
    result
}

/// The refusals an agent can answer by choosing another model.
const PICK_ANOTHER_MODEL: [&str; 4] = ["provider_not_configured", "model_not_allowed", "model_not_found", "model_task_mismatch"];

/// What the API said in headers rather than the body.
pub(crate) fn notes(reply: &HttpReply) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(dropped) = reply.headers.get("x-litegen-dropped-params").and_then(|v| v.to_str().ok()) {
        let list = dropped.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        if !list.is_empty() {
            notes.push(format!("Note: LiteGen ignored these parameters for this model (strict: false): {list}"));
        }
    }
    if reply.headers.get("idempotent-replayed").and_then(|v| v.to_str().ok()) == Some("true") {
        notes.push("Note: replayed from an earlier call with the same idempotency_key; nothing new was billed.".to_string());
    }
    if reply.headers.get("x-litegen-cache").and_then(|v| v.to_str().ok()) == Some("hit") {
        notes.push("Note: answered from LiteGen's cache: the output of an earlier identical request, not a new generation.".to_string());
    }
    if let Some(lost) = reply.headers.get("x-litegen-conversion-losses").and_then(|v| v.to_str().ok()) {
        notes.push(format!("Note: the format converted to can't hold everything the input has. Left out: {}.", lost.replace(',', ", ").replace('_', " ")));
    }
    if let Some(warned) = reply.headers.get("x-litegen-conversion-warnings").and_then(|v| v.to_str().ok()) {
        notes.push(format!("Note: reading the input dropped or approximated this: {warned}"));
    }
    if let Some(cut) = reply.headers.get("x-litegen-truncated").and_then(|v| v.to_str().ok()) {
        notes.push(format!("Note: this answer holds {cut} rows that match. There are later ones: the next page has them. page says which, and per_page how many rows a page of a list has."));
    }
    notes
}

fn content_type(reply: &HttpReply) -> Option<String> {
    reply.headers.get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(|s| s.to_ascii_lowercase())
}

// ─── Size ─────────────────────────────────────────────────────────────────────

/// What `list_models` keeps of each model's own fields.
const MODEL_SUMMARY_FIELDS: [&str; 11] =
    ["id", "name", "description", "provider", "media_type", "task", "status", "replaced_by", "is_available", "needs_setting", "tags"];

/// Cut each model of a `list_models` answer to what an agent chooses by, its
/// task and price among it. A whole entry is about 2,000 characters, most of
/// them capabilities `get_model` serves. What nearly every model says is said
/// once, in `_compact`.
pub fn summarize_models(list: &mut Value) {
    let Some(models) = list.get_mut("data").and_then(Value::as_array_mut) else { return };
    // The gateway's, so the same on each of them.
    let markup = models.iter().find_map(|model| model["pricing"]["markup_percent"].as_f64());
    for model in models.iter_mut() {
        let (task, mut pricing) = (model["capabilities"]["task"].take(), model["pricing"].take());
        let from_text = match model["media_type"].as_str() {
            Some("video") => "supports_text_to_video",
            Some("model3d") => "supports_text_to_3d",
            _ => "supports_text_to_image",
        };
        let needs_image = task == "generate" && model["capabilities"][from_text] == false;
        let Value::Object(fields) = model else { continue };
        fields.insert("task".into(), task);
        fields.retain(|k, v| {
            let usual = matches!((k.as_str(), &*v), ("task", Value::String(t)) if t == "generate")
                || matches!((k.as_str(), &*v), ("status", Value::String(s)) if s == "active")
                || (k == "is_available" && *v == true);
            MODEL_SUMMARY_FIELDS.contains(&k.as_str()) && !usual && !v.is_null() && v != ""
        });
        if needs_image {
            fields.insert("needs_image".into(), json!(true));
        }
        for part in ["base_cost_usd", "usd_per_second", "default_seconds"] {
            if let Some(price) = pricing.get_mut(part).map(Value::take).filter(|v| !v.is_null()) {
                fields.insert(part.into(), price);
            }
        }
    }
    let on_top = markup.map(|percent| format!(" That is the vendor's price: the gateway adds {percent}% to each.")).unwrap_or_default();
    list["_compact"] = json!(format!(
        "Each model is a summary, with the price in USD of its default request (base_cost_usd): for a clip that is default_seconds long, at usd_per_second.{on_top} It generates (task) from a prompt alone, without a picture (needs_image), is active (status) and its provider is set up (is_available) unless it says otherwise. get_model has a model's parameters, capabilities and price rules."
    ));
}

/// Whether a field of an answer holds nothing.
pub fn is_nothing(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// Leave out of a `get_model` answer what tells an agent nothing: a bound, a
/// default or a list of values that a param doesn't have, how LiteGen writes the
/// references to the vendor, and of a movement that it doesn't loop.
fn tell_what_there_is(model: &mut Value) {
    fn clear(value: &mut Value) {
        match value {
            Value::Object(fields) => fields.retain(|name, inner| {
                clear(inner);
                !is_nothing(inner) && name != "provider_format" && !(name == "loopable" && *inner == false)
            }),
            Value::Array(items) => items.iter_mut().for_each(clear),
            _ => {}
        }
    }
    let Value::Object(fields) = model else { return };
    // That it takes no params at all, or nothing in `extra`, is worth its word.
    fields.retain(|_, field| {
        clear(field);
        !field.is_null()
    });
    if fields.get("params").is_some_and(|params| params.pointer("/animations/presets").is_some()) {
        fields.insert("_compact".into(), json!("A preset is made to loop only where it says so (loopable)."));
    }
}

/// How much of a prompt or an error a line of `list_generations` has.
const LISTED_TEXT: usize = 200;

/// Cut each row of a `list_generations` answer to what one is found by. A whole
/// one is a stored record, with its lease, its digests and the parameters that
/// were not sent: a page of fifty was over what a client shows of a result.
fn summarize_generations(list: &mut Value) {
    const KEPT: [&str; 10] =
        ["id", "status", "media_type", "model", "created_at", "cost_usd", "result_url", "files_kept_until", "files_deleted_at", "files_deleted_reason"];
    let beginning = |text: &str| match text.char_indices().nth(LISTED_TEXT - 1) {
        Some((cut, _)) if text.chars().count() > LISTED_TEXT => format!("{}…", &text[..cut]),
        _ => text.to_string(),
    };
    let Some(rows) = list.get_mut("data").and_then(Value::as_array_mut) else { return };
    for row in rows {
        let prompt = row.pointer("/metadata/request/prompt").and_then(Value::as_str).filter(|prompt| !prompt.is_empty()).map(beginning);
        let error = row["error_message"].as_str().map(beginning);
        let progress = matches!(row["status"].as_str(), Some("pending" | "processing")).then(|| row["progress"].take());
        let Value::Object(fields) = row else { continue };
        fields.retain(|name, value| KEPT.contains(&name.as_str()) && !value.is_null());
        // The address of a file that is gone opens nothing.
        if fields.contains_key("files_deleted_at") {
            fields.remove("result_url");
        }
        for (name, value) in [("prompt", prompt.map(Value::from)), ("error", error.map(Value::from)), ("progress", progress)] {
            fields.extend(value.map(|value| (name.to_string(), value)));
        }
    }
    list["_compact"] = json!("Each generation is a line to find it by, with the beginning of its prompt and of its error, and no link once its files were deleted (files_deleted_at). get_generation has all of one.");
}

/// Cut each row of a `list_gateway_models` answer to its id, its medium and what
/// sets it apart: whole ones are some 2,000 characters each, and the gateway has
/// hundreds.
fn summarize_gateway_models(list: &mut Value) {
    let Some(rows) = list.get_mut("data").and_then(Value::as_array_mut) else { return };
    for row in rows {
        let schema = row["schema"].take();
        let mut line = serde_json::Map::from_iter([("id".to_string(), row["id"].take()), ("media_type".to_string(), schema["media_type"].clone())]);
        for (name, value, usual) in [
            ("source", &row["source"], json!("catalog")),
            ("disabled", &row["disabled"], json!(false)),
            ("task", &schema["task"], json!("generate")),
            ("status", &schema["status"], json!("active")),
        ] {
            if !value.is_null() && *value != usual {
                line.insert(name.to_string(), value.clone());
            }
        }
        *row = Value::Object(line);
    }
    list["_compact"] = json!("Each model comes from the catalog (source), is switched on (disabled), generates (task) and is active (status) unless it says otherwise. get_gateway_model has all of one.");
}

fn chars(value: &Value) -> usize {
    value.to_string().len()
}

/// What a list too long to fit gives up, in turn, before any row of it does, and
/// what it then says: a model that isn't listed is one the agent doesn't know
/// exists.
fn given_up(tool: &str) -> Option<(&'static [&'static str], &'static str)> {
    match tool {
        "list_models" => Some((&["description", "tags", "name", "provider"], " To see more of each, ask for one media_type or one provider.")),
        // A signed link is longer than all the rest of its line.
        "list_generations" => Some((&["result_url"], " The links are left out here.")),
        _ => None,
    }
}

/// What such a list aims to stay under: Claude Code saves a result over 50,000
/// characters to a file instead of showing it.
const LIST_CHARS: usize = 45_000;

/// `list`, giving up as few of the fields `dropped` as get it under `max_chars`,
/// or all of them where that isn't enough.
fn shorter(mut list: Value, (dropped, saying): (&[&str], &str), max_chars: usize) -> Value {
    if chars(&list) <= max_chars {
        return list;
    }
    if let Some(Value::String(note)) = list.get_mut("_compact") {
        note.push_str(saying);
    }
    for dropped in dropped {
        for model in list.get_mut("data").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Value::Object(fields) = model {
                fields.remove(*dropped);
            }
        }
        if chars(&list) <= max_chars {
            break;
        }
    }
    list
}

/// Keep a result under `max_chars` of JSON. A list that can first says less
/// about each row ([`given_up`]), as little less as gets it under [`LIST_CHARS`],
/// or as little as it can: what is over that, an agent pays for and may not be
/// shown. Then the result's main list is halved until it fits, and `_truncated`
/// says how many entries are shown and how to get at the others: a page at a time
/// where the tool `pages` its answers.
pub fn fit(tool: &str, pages: bool, mut value: Value, max_chars: usize) -> Value {
    if let Some(less) = given_up(tool) {
        value = shorter(value, less, LIST_CHARS.min(max_chars));
    }
    if chars(&value) <= max_chars {
        return value;
    }

    let Some(key) = main_list(&value) else { return value };
    let total = value[key.as_str()].as_array().map(Vec::len).unwrap_or(0);
    let mut shown = total;
    while chars(&value) > max_chars && shown > 0 {
        shown /= 2;
        if let Some(list) = value.get_mut(key.as_str()).and_then(Value::as_array_mut) {
            list.truncate(shown);
        }
        value["_truncated"] = json!({
            "shown": shown,
            "total": total,
            "hint": if pages {
                format!("This is the beginning of the answer. With per_page {shown} a page fits: page then goes through all of them.")
            } else {
                "This is the beginning of the answer, which is longer than MCP can hand over. Ask for less of it, or use the HTTP API.".to_string()
            },
        });
    }
    value
}

/// `data` or `items` when present, else the largest top-level array.
fn main_list(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    for key in ["data", "items"] {
        if object.get(key).is_some_and(Value::is_array) {
            return Some(key.to_string());
        }
    }
    object.iter().filter(|(_, v)| v.is_array()).max_by_key(|(_, v)| chars(v)).map(|(k, _)| k.clone())
}

/// Replace long `b64_json` strings: the bytes reach the model as a preview,
/// and stay fetchable with get_generation_asset.
fn redact_base64(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                match v {
                    Value::String(s) if key == "b64_json" && s.len() > MAX_INLINE_BASE64 => {
                        let bytes = s.len() / 4 * 3;
                        *v = json!(format!("<{bytes} bytes of base64 omitted; fetch it with get_generation_asset(id, index)>"));
                    }
                    other => redact_base64(other),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_base64),
        _ => {}
    }
}

// ─── Inline files ─────────────────────────────────────────────────────────────

/// Hand over the files a reply holds as base64. That base64 never reaches the
/// agent, so it must never be the only copy: an image LiteGen kept has its
/// stored file's URL beside it, or gets it where the call asked for the base64
/// alone, and one it kept nowhere (`keep_outputs: false`), like every
/// segmentation mask, is embedded whole.
async fn inline_files(shared: &McpShared, caller: &Caller, tool: &str, value: &mut Value) -> Vec<ContentBlock> {
    let (list, field) = match tool {
        "generate_image" => ("data", "b64_json"),
        "segment_image" => ("masks", "png_base64"),
        _ => return Vec::new(),
    };
    let id = value["id"].as_str().unwrap_or_default().to_string();
    let Some(items) = value.get_mut(list).and_then(Value::as_array_mut) else { return Vec::new() };
    let unlinked = |item: &Value| item[field].is_string() && !item["url"].is_string();
    let stored = if tool == "generate_image" && items.iter().any(unlinked) { stored_urls(shared, caller, &id).await } else { Default::default() };
    let mut files = Vec::new();
    for (i, item) in items.iter_mut().enumerate() {
        let Some(fields) = item.as_object_mut() else { continue };
        let Some(Value::String(data)) = fields.remove(field) else { continue };
        if fields.get("url").is_some_and(Value::is_string) {
            continue;
        }
        if let Some(url) = stored.get(&(i as u64)) {
            fields.insert("url".into(), json!(url));
            continue;
        }
        let mime = fields.get("content_type").and_then(Value::as_str).unwrap_or("image/png").to_string();
        let (said, file) = embed_image(format!("litegen://{tool}/{id}/{i}"), mime, data).await;
        fields.insert(field.into(), json!(said));
        files.extend(file);
    }
    files
}

/// The URLs of a generation's stored files, by index, as the caller's own
/// request for them answers. Empty when nothing of it was kept.
async fn stored_urls(shared: &McpShared, caller: &Caller, id: &str) -> std::collections::HashMap<u64, String> {
    let reply = dispatch::get(shared, caller, &format!("/v1/generations/{}/assets", urlencoding::encode(id))).await;
    let listed: Value = if reply.status.is_success() { serde_json::from_slice(&reply.body).unwrap_or(Value::Null) } else { Value::Null };
    listed["data"].as_array().into_iter().flatten().filter_map(|a| Some((a["index"].as_u64()?, a["url"].as_str()?.to_string()))).collect()
}

/// A base64 image as an embedded file named `stem` plus its extension, and
/// what the JSON says in its place. One over the embed limit goes as a
/// full-size JPEG, since nothing else of it exists.
async fn embed_image(stem: String, mime: String, data: String) -> (String, Option<ContentBlock>) {
    let shaped = match decode_base64(&data) {
        Ok(bytes) if bytes.len() <= MAX_EMBEDDED_BYTES => {
            let format = crate::proxy::storage::image_format(&mime);
            Some((bytes, mime, format!("{stem}.{format}"), ""))
        }
        Ok(bytes) => image_work(picture_memory([&bytes[..]]), move || {
            let (image, transparent) = over_a_checkerboard(decode_image(&bytes).ok()?);
            encode_jpeg(&image, LARGE_IMAGE_QUALITY).filter(|j| j.len() <= MAX_EMBEDDED_BYTES).map(|jpeg| (jpeg, transparent))
        })
        .await
        .ok()
        .flatten()
        .map(|(jpeg, transparent)| {
            let how = match transparent {
                false => ", as a full-size JPEG because the original is over MCP's 8 MiB limit",
                true => ", as a full-size JPEG because the original is over MCP's 8 MiB limit: a checkerboard stands for what is transparent in it",
            };
            (jpeg, "image/jpeg".to_string(), format!("{stem}.jpg"), how)
        }),
        Err(_) => None,
    };
    match shaped {
        Some((bytes, mime, uri, how)) => {
            let said = format!("<{} bytes, embedded in this result as {uri}{how}>", bytes.len());
            let blob = ResourceContents::blob(base64::engine::general_purpose::STANDARD.encode(bytes), uri).with_mime_type(mime);
            (said, Some(ContentBlock::resource(blob)))
        }
        _ => ("<left out: unreadable, or over MCP's 8 MiB limit, and no copy was kept. The HTTP API returns an image this large>".to_string(), None),
    }
}

// ─── Links ────────────────────────────────────────────────────────────────────

/// Put links to the files that a result names into it, and say what a link
/// doesn't: that the files are gone, or that one asks who opens it.
pub fn link_files(shared: &McpShared, tool: &str, result: &mut CallToolResult) {
    let Some(value) = &result.structured_content else { return };
    if value["files_deleted_at"].is_string() {
        note(result, "The files of this generation were deleted (files_deleted_at): no link to one opens any more.");
        return;
    }
    let files = links(tool, value);
    let listed = value["data"].as_array().into_iter().flatten().filter_map(|row| row["result_url"].as_str());
    let mut urls = files.iter().filter_map(|file| Some(file.as_resource_link()?.uri.as_str())).chain(listed);
    let asks = urls.any(|url| dispatch::own_path(shared, url).is_some_and(asks_who_opens));
    result.content.extend(files);
    if asks {
        note(result, "A link here opens only for a request with a LiteGen key that may open the file (Authorization: Bearer …), so it is no use to anybody else. If you may, get_generation_asset with preview: false hands you the file itself, up to 8 MiB.");
    }
}

/// Whether `path` is LiteGen's file route: what an answer has for a file whose
/// app keeps it private.
fn asks_who_opens(path: &str) -> bool {
    path.strip_prefix("/v1/generations/").and_then(|rest| rest.split_once("/assets/")).is_some_and(|(_, index)| index.bytes().all(|b| b.is_ascii_digit()))
}

/// `resource_link`s to the files a result names. One whose files are gone has
/// none.
pub fn links(tool: &str, value: &Value) -> Vec<ContentBlock> {
    let mut out = Vec::new();
    if value["files_deleted_at"].is_string() {
        return out;
    }
    let link = |url: &str, name: String, mime: &str| ContentBlock::resource_link(Resource::new(url, name).with_mime_type(mime));
    match tool {
        "generate_image" => {
            for (i, item) in value["data"].as_array().into_iter().flatten().enumerate() {
                if let Some(url) = item["url"].as_str() {
                    out.push(link(url, format!("image-{}", i + 1), &mime_for(extension(url), "image")));
                }
            }
        }
        "get_video_status" | "get_3d_model_status" | "wait_for_generation" | "get_generation" => {
            // A status route names `video_url` and `assets`; a stored
            // generation record, `metadata.assets` and `result_url`.
            if let Some(url) = value["video_url"].as_str() {
                out.push(link(url, "video".into(), &mime_for(extension(url), "video")));
            }
            let assets = value["assets"].as_array().or_else(|| value["metadata"]["assets"].as_array());
            for asset in assets.into_iter().flatten() {
                out.extend(asset_link(asset));
            }
            if out.is_empty() {
                if let Some(url) = value["result_url"].as_str() {
                    let kind = value["media_type"].as_str().unwrap_or("file");
                    out.push(link(url, kind.to_string(), &mime_for(extension(url), kind)));
                }
            }
        }
        "list_generation_assets" => {
            for asset in value["data"].as_array().into_iter().flatten() {
                out.extend(asset_link(asset));
            }
        }
        _ => {}
    }
    out
}

fn asset_link(asset: &Value) -> Option<ContentBlock> {
    let url = asset["url"].as_str()?;
    let format = asset["format"].as_str().unwrap_or_else(|| extension(url));
    let kind = asset["kind"].as_str().unwrap_or("file");
    let mut resource = Resource::new(url, format!("{kind}.{format}")).with_mime_type(mime_for(format, kind));
    if let Some(size) = asset["size_bytes"].as_u64() {
        resource = resource.with_size(size);
    }
    Some(ContentBlock::resource_link(resource))
}

fn extension(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit_once('.').map(|(_, ext)| ext).filter(|e| !e.contains('/')).unwrap_or("")
}

/// The media type of a file format (`glb`, `png`, `mp4`, …).
pub fn mime_for(format: &str, kind: &str) -> String {
    let mime = match format.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "obj" => "model/obj",
        "stl" => "model/stl",
        "usdz" => "model/vnd.usdz+zip",
        "3mf" => "model/3mf",
        "dae" => "model/vnd.collada+xml",
        _ => match kind {
            "image" => "image/png",
            "video" => "video/mp4",
            _ => "application/octet-stream",
        },
    };
    mime.to_string()
}

// ─── Previews ─────────────────────────────────────────────────────────────────

/// Where a preview's image comes from.
#[derive(Debug, Clone)]
pub enum ImageSource {
    Url(String),
    Base64(String),
    Bytes(bytes::Bytes),
}

fn wants_previews(args: &JsonObject) -> bool {
    args.get("preview").and_then(Value::as_bool) != Some(false)
}

/// The pictures to show beside a result: the images just made, or those of a
/// job that is done.
fn pictures_in(tool: &str, value: &Value) -> Vec<ImageSource> {
    if value["files_deleted_at"].is_string() {
        return Vec::new();
    }
    let url = |item: &Value| item["url"].as_str().map(|url| ImageSource::Url(url.to_string()));
    match tool {
        "generate_image" => {
            let images = value["data"].as_array().into_iter().flatten();
            images.filter_map(|item| item["b64_json"].as_str().map(|b| ImageSource::Base64(b.to_string())).or_else(|| url(item))).take(MAX_PREVIEWS).collect()
        }
        // The images themselves, and of a mesh the picture its vendor drew. A
        // status route has `assets`; a stored record, `metadata.assets`.
        "get_generation" | "get_3d_model_status" | "wait_for_generation" if value["status"] == "completed" => {
            let assets = value["assets"].as_array().or_else(|| value["metadata"]["assets"].as_array());
            let pictures = assets.into_iter().flatten().filter(|asset| ["image", "preview"].iter().any(|kind| asset["kind"] == *kind));
            pictures.filter_map(url).take(MAX_PREVIEWS).collect()
        }
        _ => Vec::new(),
    }
}

/// Add the pictures of a finished job to its `result`, unless the call said not to.
pub async fn add_pictures(shared: &McpShared, caller: &Caller, spec: &ToolSpec, args: &JsonObject, result: &mut CallToolResult) {
    let Some(value) = result.structured_content.as_ref().filter(|_| wants_previews(args)) else { return };
    let sources = pictures_in(spec.def.name, value);
    attach(result, previews(shared, caller, sources).await);
}

/// A small JPEG of a picture.
pub struct Preview {
    pub block: ContentBlock,
    /// Whether it shows a checkerboard where the picture is transparent.
    pub transparent: bool,
}

const CHECKERBOARD: &str = "The checkerboard in a preview isn't in the picture: it stands for what is transparent there.";

/// Put `shown` into a result, and say what they show that the pictures don't have.
fn attach(result: &mut CallToolResult, shown: Vec<Preview>) {
    if shown.iter().any(|preview| preview.transparent) {
        note(result, CHECKERBOARD);
    }
    result.content.extend(shown.into_iter().map(|preview| preview.block));
}

/// Small JPEG previews. A source that cannot be fetched or decoded is skipped:
/// a preview never fails a call.
pub async fn previews(shared: &McpShared, caller: &Caller, sources: Vec<ImageSource>) -> Vec<Preview> {
    let mut out = Vec::new();
    for source in sources.into_iter().take(MAX_PREVIEWS) {
        // Making it waits for a turn, behind every conversion and edit there is.
        let shown = async {
            let bytes = match source {
                ImageSource::Base64(data) => bytes::Bytes::from(decode_base64(&data).ok()?),
                ImageSource::Bytes(bytes) => bytes,
                ImageSource::Url(url) => fetch_image(shared, caller, &url).await?,
            };
            image_work(picture_memory([&bytes[..]]), move || preview_jpeg(&bytes)).await.ok()?
        };
        if let Ok(Some((jpeg, transparent))) = tokio::time::timeout(PREVIEW_DEADLINE, shown).await {
            let block = ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(jpeg), "image/jpeg");
            out.push(Preview { block, transparent });
        }
    }
    out
}

/// A URL on LiteGen itself is fetched through the API router as the caller;
/// any other as a public one.
async fn fetch_image(shared: &McpShared, caller: &Caller, url: &str) -> Option<bytes::Bytes> {
    if let Some(path) = dispatch::own_path(shared, url) {
        let reply = dispatch::get_file(shared, caller, path, MAX_PREVIEW_SOURCE_BYTES).await;
        return (reply.status.is_success() && !reply.too_long).then_some(reply.body);
    }
    crate::util::ssrf::fetch(url, MAX_PREVIEW_SOURCE_BYTES as u64, PREVIEW_DEADLINE, &caller.rooms.files).await.ok().map(|(bytes, _)| bytes.into())
}

/// A small JPEG of a picture, and whether part of that is transparent.
fn preview_jpeg(bytes: &[u8]) -> Option<(Vec<u8>, bool)> {
    let (image, transparent) = over_a_checkerboard(decode_image(bytes).ok()?);
    let image =
        if image.width().max(image.height()) > PREVIEW_EDGE { image.resize(PREVIEW_EDGE, PREVIEW_EDGE, image::imageops::FilterType::Triangle) } else { image };
    Some((encode_jpeg(&image, PREVIEW_QUALITY)?, transparent))
}

/// The two greys of the checkerboard: pale enough for black to show on them, and
/// not so pale that white doesn't.
const CHECKERS: [u8; 2] = [222, 186];

/// `image` laid over a checkerboard, and whether that shows anywhere. A JPEG has
/// no transparency, and shows the colour that lies under the transparent pixels
/// instead: black, as a rule, so a black logo came out as a black square. The
/// squares go by the picture's size, so that they are as large in every preview.
fn over_a_checkerboard(image: image::DynamicImage) -> (image::DynamicImage, bool) {
    if !image.has_alpha() {
        return (image, false);
    }
    let side = (image.width().max(image.height()) / 32).max(4);
    let (mut picture, mut shows) = (image.into_rgba8(), false);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let alpha = u32::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        // A vendor's 254 for 255 shows nothing.
        shows |= alpha < 250;
        let under = u32::from(CHECKERS[((x / side + y / side) % 2) as usize]) * (255 - alpha);
        for colour in &mut pixel.0[..3] {
            *colour = ((u32::from(*colour) * alpha + under + 127) / 255) as u8;
        }
        pixel[3] = 255;
    }
    (picture.into(), shows)
}

fn encode_jpeg(image: &image::DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    image.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(out)
}

// ─── Files ────────────────────────────────────────────────────────────────────

/// A reply that is a file rather than JSON.
async fn file_result(shared: &McpShared, caller: &Caller, spec: &ToolSpec, args: &JsonObject, reply: &HttpReply) -> CallToolResult {
    let size = reply.body.len();
    let mime = content_type(reply).map(|ct| ct.split(';').next().unwrap_or("").trim().to_string()).unwrap_or_default();
    let arg = |name: &str| args.get(name).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default();

    match spec.def.name {
        "convert_3d_model" => {
            let format = arg("to");
            if reply.too_long {
                let base = shared.state.router.config.server.public_base_url();
                return CallToolResult::error(vec![ContentBlock::text(format!(
                    "The converted file is over MCP's 8 MiB limit; call POST {base}/v1/utils/models3d/convert directly."
                ))]);
            }
            // `package: "zip"`: the file and its sidecars, as one zip.
            if mime == "application/zip" {
                let uri = format!("litegen://convert/{}.{format}.zip", uuid::Uuid::new_v4());
                return embedded(&uri, &mime, &reply.body, format!("Converted to {format}, zipped with its sidecars: {size} bytes."));
            }
            let uri = format!("litegen://convert/{}.{format}", uuid::Uuid::new_v4());
            embedded(&uri, &mime_for(&format, "mesh"), &reply.body, format!("Converted to {format}: {size} bytes."))
        }
        "get_generation_asset" => {
            let (id, index) = (arg("id"), arg("index"));
            if mime.starts_with("image/") && !reply.too_long && size <= MAX_PREVIEWED_ASSET_BYTES && wants_previews(args) {
                let preview = previews(shared, caller, vec![ImageSource::Bytes(reply.body.clone())]).await;
                if !preview.is_empty() {
                    let mut result =
                        CallToolResult::success(vec![ContentBlock::text(format!("Asset {index} of {id}: {mime}, {size} bytes (shown as a preview)."))]);
                    attach(&mut result, preview);
                    return result;
                }
            }
            if !reply.too_long {
                let uri = format!("litegen://generations/{id}/assets/{index}");
                return embedded(&uri, &mime, &reply.body, format!("Asset {index} of {id}: {mime}, {size} bytes."));
            }
            // Too big to embed: point at the asset's own URL.
            let list = dispatch::get(shared, caller, &format!("/v1/generations/{}/assets", urlencoding::encode(&id))).await;
            let listed: Value = serde_json::from_slice(&list.body).unwrap_or(Value::Null);
            let wanted: Option<u64> = index.parse().ok();
            let asset = listed["data"].as_array().into_iter().flatten().find(|a| wanted.is_some() && a["index"].as_u64() == wanted);
            let mut content =
                vec![ContentBlock::text(format!("Asset {index} of {id} is over MCP's 8 MiB limit, too large to embed; download it from its URL."))];
            content.extend(asset.and_then(asset_link));
            CallToolResult::success(content)
        }
        _ => {
            if !reply.too_long {
                let uri = format!("litegen://{}/{}", spec.def.name, uuid::Uuid::new_v4());
                embedded(&uri, if mime.is_empty() { "application/octet-stream" } else { &mime }, &reply.body, format!("{mime}, {size} bytes."))
            } else {
                CallToolResult::error(vec![ContentBlock::text(format!("The reply is {mime} over MCP's 8 MiB limit; call the HTTP API directly."))])
            }
        }
    }
}

fn embedded(uri: &str, mime: &str, bytes: &[u8], summary: String) -> CallToolResult {
    let blob = ResourceContents::blob(base64::engine::general_purpose::STANDARD.encode(bytes), uri).with_mime_type(mime);
    CallToolResult::success(vec![ContentBlock::text(summary), ContentBlock::resource(blob)])
}
