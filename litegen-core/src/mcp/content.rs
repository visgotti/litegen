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
use super::registry::ToolSpec;
use super::McpShared;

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
/// Largest file embedded in a result; above it, a link (or an error).
const MAX_EMBEDDED_BYTES: usize = 8 * 1024 * 1024;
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
        let mut result = error_result(reply, serde_json::from_slice(&reply.body).ok());
        if reply.status == axum::http::StatusCode::BAD_REQUEST && names_an_own_file(shared, args) {
            result.content.push(ContentBlock::text(OWN_FILE_BY_ID));
        }
        return result;
    }
    let is_json = content_type(reply).is_none_or(|ct| ct.contains("json")) && serde_json::from_slice::<Value>(&reply.body).is_ok();
    if !is_json {
        return file_result(shared, caller, spec, args, reply).await;
    }
    let mut parsed: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let sources = if wants_previews(spec, args) { image_sources(name, &parsed) } else { Vec::new() };
    let files = inline_files(shared, caller, name, &mut parsed).await;
    match name {
        "list_models" => summarize_models(&mut parsed),
        "create_upload" => say_how_to_send(&mut parsed),
        _ => {}
    }
    let nothing_usable = name == "list_models"
        && args.get("all").and_then(Value::as_bool) != Some(true)
        && parsed["data"].as_array().is_some_and(Vec::is_empty);
    let mut result = shaped_json(spec, reply, Some(parsed));
    if nothing_usable {
        note(&mut result, NOTHING_USABLE);
    }
    if name == "create_upload" {
        note(&mut result, AFTER_AN_UPLOAD_LINK);
    }
    if let Some(value) = &result.structured_content {
        result.content.extend(links(name, value));
    }
    result.content.extend(files);
    result.content.extend(previews(shared, caller, sources).await);
    result
}

/// Whether a reference image is one of LiteGen's own files by URL. LiteGen
/// fetches only public addresses, so on a local gateway that is refused.
fn names_an_own_file(shared: &McpShared, args: &JsonObject) -> bool {
    let base = shared.state.router.config.server.public_base_url();
    let refs = args.get("reference_images").and_then(Value::as_array);
    refs.into_iter().flatten().any(|r| r["type"] == "url" && r["value"].as_str().is_some_and(|url| url.starts_with(&base)))
}

const OWN_FILE_BY_ID: &str = "A reference image is a file LiteGen made: give its generation id instead of its URL, as {\"type\": \"generation\", \"value\": \"litegen-img-…\"}.";

/// Add to a new upload link the command that sends the file, whole but for
/// its path, and the reference to pass after.
fn say_how_to_send(link: &mut Value) {
    let (Some(id), Some(url)) = (link["id"].as_str(), link["upload_url"].as_str()) else { return };
    let (command, reference) = (format!("curl --fail-with-body -T 'FILE' '{url}'"), json!({ "type": "upload", "value": id }));
    link["command"] = json!(command);
    link["reference"] = reference;
}

const AFTER_AN_UPLOAD_LINK: &str = "Within 15 minutes, run command in a shell on the machine that has the file, with its path for FILE. Then pass reference in reference_images, with a role, or as source_video or source_model, with its format; segment_image takes the id as image_upload_id. If you have no shell, give the user the command, or ask for a public URL.";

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
const NOTHING_USABLE: &str = "No model matches that you can use right now: your key's or organization's limits allow none, or the provider of each one they allow isn't set up. all: true lists every model, and is_available says which have a provider. A gateway admin sets up a provider on /admin/mcp.";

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
    let value = fit(spec.def.name, value, MAX_TEXT_CHARS);
    let mut result = CallToolResult::success(vec![ContentBlock::text(value.to_string())]);
    result.structured_content = Some(value);
    for said in notes(reply) {
        note(&mut result, said);
    }
    result
}

/// A non-2xx reply as a tool error: "HTTP 402 budget_exceeded: …".
pub fn error_result(reply: &HttpReply, parsed: Option<Value>) -> CallToolResult {
    let error = parsed
        .as_ref()
        .and_then(|v| v.get("error"))
        .cloned()
        .unwrap_or_else(|| json!({ "message": String::from_utf8_lossy(&reply.body).trim().to_string() }));
    let code = error
        .get("code")
        .or_else(|| error.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| reply.status.canonical_reason().unwrap_or("error"));
    let message = error.get("message").and_then(Value::as_str).unwrap_or("");
    let mut text = format!("HTTP {} {}: {}", reply.status.as_u16(), code, message);
    // A 504 `vendor_timeout` whose job can still be delivered names the
    // generation it goes to, still `processing`.
    let processing = error.get("status").and_then(Value::as_str) == Some("processing");
    if let Some(id) = error.get("generation_id").and_then(Value::as_str).filter(|id| processing && !id.is_empty()) {
        text.push_str(&format!(" The job is still running as generation {id}: call wait_for_generation with id \"{id}\" for its result."));
    }
    if PICK_ANOTHER_MODEL.contains(&code) {
        let end = if text.ends_with('.') { "" } else { "." };
        text.push_str(&format!("{end} list_models shows the models you can use."));
    }
    let mut result = CallToolResult::error(vec![ContentBlock::text(text)]);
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
    notes
}

fn content_type(reply: &HttpReply) -> Option<String> {
    reply.headers.get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(|s| s.to_ascii_lowercase())
}

// ─── Size ─────────────────────────────────────────────────────────────────────

/// What `list_models` keeps of each model's own fields.
const MODEL_SUMMARY_FIELDS: [&str; 10] = ["id", "name", "description", "provider", "media_type", "task", "status", "replaced_by", "is_available", "tags"];

/// Cut each model of a `list_models` answer to what an agent chooses by, its
/// task and price among it. A whole entry is about 2,000 characters, most of
/// them capabilities `get_model` serves. What nearly every model says is said
/// once, in `_compact`.
pub fn summarize_models(list: &mut Value) {
    let Some(models) = list.get_mut("data").and_then(Value::as_array_mut) else { return };
    for model in models.iter_mut() {
        let (task, price) = (model["capabilities"]["task"].take(), model["pricing"]["base_cost_usd"].take());
        let Value::Object(fields) = model else { continue };
        fields.insert("task".into(), task);
        fields.retain(|k, v| {
            let usual = matches!((k.as_str(), &*v), ("task", Value::String(t)) if t == "generate")
                || matches!((k.as_str(), &*v), ("status", Value::String(s)) if s == "active")
                || (k == "is_available" && *v == true);
            MODEL_SUMMARY_FIELDS.contains(&k.as_str()) && !usual && !v.is_null() && v != ""
        });
        fields.insert("base_cost_usd".into(), price);
    }
    list["_compact"] = json!(
        "Each model is a summary, with the price in USD of its default request. It generates (task), is active (status) and its provider is set up (is_available) unless it says otherwise. get_model has a model's parameters, capabilities and price rules."
    );
}

fn chars(value: &Value) -> usize {
    value.to_string().len()
}

/// What a model list too long to fit gives up, in turn, before any model does:
/// a model that isn't listed is one the agent doesn't know exists.
const MODEL_FIELDS_DROPPED: [&str; 4] = ["description", "tags", "name", "provider"];

/// What a model list aims to stay under. Every generation starts with one, and
/// Claude Code saves a result over 50,000 characters to a file instead of
/// showing it.
const MODEL_LIST_CHARS: usize = 45_000;

/// `list`, giving up as few of [`MODEL_FIELDS_DROPPED`] as get it under
/// `max_chars`, or all of them where that isn't enough.
fn shorter_models(mut list: Value, max_chars: usize) -> Value {
    if chars(&list) <= max_chars {
        return list;
    }
    if let Some(Value::String(note)) = list.get_mut("_compact") {
        note.push_str(" To see more of each, ask for one media_type or one provider.");
    }
    for dropped in MODEL_FIELDS_DROPPED {
        for model in list.get_mut("data").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Value::Object(fields) = model {
                fields.remove(dropped);
            }
        }
        if chars(&list) <= max_chars {
            break;
        }
    }
    list
}

/// Keep a result under `max_chars` of JSON. `list_models` first says less
/// about each model, to fit [`MODEL_LIST_CHARS`] if it can; then the result's
/// main list is halved until it fits, and `_truncated` says how many entries
/// are shown and how to ask for fewer.
pub fn fit(tool: &str, mut value: Value, max_chars: usize) -> Value {
    if tool == "list_models" {
        let short = shorter_models(value.clone(), MODEL_LIST_CHARS.min(max_chars));
        if chars(&short) <= MODEL_LIST_CHARS.min(max_chars) {
            return short;
        }
        value = shorter_models(value, max_chars);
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
            "hint": "Fewer results: use the tool's page/per_page or filter arguments.",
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
/// agent, so it must never be the only copy: an image LiteGen kept gets its
/// stored file's URL in its place, and one it kept nowhere
/// (`keep_outputs: false`), like every segmentation mask, is embedded whole.
async fn inline_files(shared: &McpShared, caller: &Caller, tool: &str, value: &mut Value) -> Vec<ContentBlock> {
    let (list, field) = match tool {
        "generate_image" => ("data", "b64_json"),
        "segment_image" => ("masks", "png_base64"),
        _ => return Vec::new(),
    };
    let id = value["id"].as_str().unwrap_or_default().to_string();
    let Some(items) = value.get_mut(list).and_then(Value::as_array_mut) else { return Vec::new() };
    if !items.iter().any(|item| item[field].is_string()) {
        return Vec::new();
    }
    let stored = if tool == "generate_image" { stored_urls(shared, caller, &id).await } else { Default::default() };
    let mut files = Vec::new();
    for (i, item) in items.iter_mut().enumerate() {
        let Some(fields) = item.as_object_mut() else { continue };
        let Some(Value::String(data)) = fields.remove(field) else { continue };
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
    let shaped = tokio::task::spawn_blocking(move || {
        let data = data.split_once(";base64,").map(|(_, d)| d).unwrap_or(&data);
        let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
        if bytes.len() <= MAX_EMBEDDED_BYTES {
            let format = crate::proxy::storage::image_format(&mime);
            return Some((bytes, mime, format!("{stem}.{format}"), ""));
        }
        let image = image::load_from_memory(&bytes).ok()?;
        let jpeg = encode_jpeg(&image, LARGE_IMAGE_QUALITY).filter(|j| j.len() <= MAX_EMBEDDED_BYTES)?;
        Some((jpeg, "image/jpeg".to_string(), format!("{stem}.jpg"), ", as a full-size JPEG because the original is over MCP's 8 MiB limit"))
    })
    .await;
    match shaped {
        Ok(Some((bytes, mime, uri, how))) => {
            let said = format!("<{} bytes, embedded in this result as {uri}{how}>", bytes.len());
            let blob = ResourceContents::blob(base64::engine::general_purpose::STANDARD.encode(bytes), uri).with_mime_type(mime);
            (said, Some(ContentBlock::resource(blob)))
        }
        _ => ("<left out: unreadable, or over MCP's 8 MiB limit, and no copy was kept. The HTTP API returns an image this large>".to_string(), None),
    }
}

// ─── Links ────────────────────────────────────────────────────────────────────

/// `resource_link`s to the files a result names.
pub fn links(tool: &str, value: &Value) -> Vec<ContentBlock> {
    let mut out = Vec::new();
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
}

fn wants_previews(spec: &ToolSpec, args: &JsonObject) -> bool {
    spec.def.name == "generate_image" && args.get("preview").and_then(Value::as_bool) != Some(false)
}

fn image_sources(tool: &str, value: &Value) -> Vec<ImageSource> {
    if tool != "generate_image" {
        return Vec::new();
    }
    value["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            item["b64_json"]
                .as_str()
                .map(|b| ImageSource::Base64(b.to_string()))
                .or_else(|| item["url"].as_str().map(|u| ImageSource::Url(u.to_string())))
        })
        .take(MAX_PREVIEWS)
        .collect()
}

/// Small JPEG previews. A source that cannot be fetched or decoded is skipped:
/// a preview never fails a call.
pub async fn previews(shared: &McpShared, caller: &Caller, sources: Vec<ImageSource>) -> Vec<ContentBlock> {
    let mut out = Vec::new();
    for source in sources.into_iter().take(MAX_PREVIEWS) {
        let bytes = match source {
            ImageSource::Base64(data) => {
                let data = data.split_once(";base64,").map(|(_, d)| d).unwrap_or(&data).to_string();
                base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()
            }
            ImageSource::Url(url) => fetch_image(shared, caller, &url).await,
        };
        let Some(bytes) = bytes else { continue };
        if let Ok(Some(jpeg)) = tokio::task::spawn_blocking(move || preview_jpeg(&bytes)).await {
            out.push(ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(jpeg), "image/jpeg"));
        }
    }
    out
}

/// A URL on LiteGen itself is fetched through the API router as the caller;
/// any other public http(s) URL with the shared client.
async fn fetch_image(shared: &McpShared, caller: &Caller, url: &str) -> Option<Vec<u8>> {
    let base = shared.state.router.config.server.public_base_url();
    if let Some(path) = url.strip_prefix(&base).filter(|p| p.starts_with('/')) {
        let reply = dispatch::get(shared, caller, path).await;
        return (reply.status.is_success() && reply.body.len() <= MAX_PREVIEW_SOURCE_BYTES).then(|| reply.body.to_vec());
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    crate::util::ssrf::validate_public_url(url).await.ok()?;
    let resp = shared.http.get(url).send().await.ok()?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n as usize > MAX_PREVIEW_SOURCE_BYTES) {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    (bytes.len() <= MAX_PREVIEW_SOURCE_BYTES).then(|| bytes.to_vec())
}

fn preview_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?;
    let image = if image.width().max(image.height()) > PREVIEW_EDGE {
        image.resize(PREVIEW_EDGE, PREVIEW_EDGE, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    encode_jpeg(&image, PREVIEW_QUALITY)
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
            if size > MAX_EMBEDDED_BYTES {
                let base = shared.state.router.config.server.public_base_url();
                return CallToolResult::error(vec![ContentBlock::text(format!(
                    "The converted file is {} MiB, over MCP's 8 MiB limit; call POST {base}/v1/utils/models3d/convert directly.",
                    size.div_ceil(1024 * 1024)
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
            if mime.starts_with("image/") && size <= MAX_PREVIEWED_ASSET_BYTES && args.get("preview").and_then(Value::as_bool) != Some(false) {
                let preview = previews(shared, caller, vec![ImageSource::Base64(base64::engine::general_purpose::STANDARD.encode(&reply.body))]).await;
                if !preview.is_empty() {
                    let mut content = vec![ContentBlock::text(format!("Asset {index} of {id}: {mime}, {size} bytes (shown as a preview)."))];
                    content.extend(preview);
                    return CallToolResult::success(content);
                }
            }
            if size <= MAX_EMBEDDED_BYTES {
                let uri = format!("litegen://generations/{id}/assets/{index}");
                return embedded(&uri, &mime, &reply.body, format!("Asset {index} of {id}: {mime}, {size} bytes."));
            }
            // Too big to embed: point at the asset's own URL.
            let list = dispatch::get(shared, caller, &format!("/v1/generations/{}/assets", urlencoding::encode(&id))).await;
            let listed: Value = serde_json::from_slice(&list.body).unwrap_or(Value::Null);
            let wanted: Option<u64> = index.parse().ok();
            let asset = listed["data"].as_array().into_iter().flatten().find(|a| wanted.is_some() && a["index"].as_u64() == wanted);
            let mut content = vec![ContentBlock::text(format!("Asset {index} of {id} is {} MiB, too large to embed; download it from its URL.", size.div_ceil(1024 * 1024)))];
            content.extend(asset.and_then(asset_link));
            CallToolResult::success(content)
        }
        _ => {
            if size <= MAX_EMBEDDED_BYTES {
                let uri = format!("litegen://{}/{}", spec.def.name, uuid::Uuid::new_v4());
                embedded(&uri, if mime.is_empty() { "application/octet-stream" } else { &mime }, &reply.body, format!("{mime}, {size} bytes."))
            } else {
                CallToolResult::error(vec![ContentBlock::text(format!("The reply is {size} bytes of {mime}, over MCP's 8 MiB limit; call the HTTP API directly."))])
            }
        }
    }
}

fn embedded(uri: &str, mime: &str, bytes: &[u8], summary: String) -> CallToolResult {
    let blob = ResourceContents::blob(base64::engine::general_purpose::STANDARD.encode(bytes), uri).with_mime_type(mime);
    CallToolResult::success(vec![ContentBlock::text(summary), ContentBlock::resource(blob)])
}
