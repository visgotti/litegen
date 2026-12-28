//! A tool call becomes an ordinary HTTP request to the API router, with the
//! caller's own credentials, so it passes through exactly the middleware and
//! handler checks the HTTP API runs: authentication, scopes, tenancy, budgets,
//! rate limits, idempotency and audit.

use std::collections::HashSet;

use axum::body::{Body, Bytes, HttpBody as _};
use axum::http::request::Builder;
use axum::http::{header, HeaderMap, HeaderValue, Request, StatusCode};
use base64::Engine;
use rmcp::model::JsonObject;
use serde_json::{Map, Value};
use tower::ServiceExt;

use super::auth::{Caller, CallerKind};
use super::registry::{ToolSpec, WAIT_DEFAULT_SECS};
use super::schema::{ArgPlan, BodyPlan, CANCEL, FILE_SOURCES, GENERATE_IMAGE, IMAGE_WAIT_MAX_SECS};
use super::McpShared;
use crate::api::handlers::{in_its_time, read_pieces, uploads, FileAnswer};
use crate::api::middleware::validator::{is_an_address, names_a_file};
use crate::api::middleware::{idempotency, McpPrincipal};
use crate::mesh::MeshFormat;
use crate::proxy::materializer::MAX_REF_IMAGE_BYTES;
use crate::proxy::model3d_source::{max_mesh_bytes, SourceError};
use crate::util::room::Room;

/// A reply from the API router.
#[derive(Debug, Clone)]
pub struct HttpReply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
    /// Whether it is a file, whatever type it says it has.
    pub file: bool,
    /// Whether that is longer than its reader can use: then nothing of it is here.
    pub too_long: bool,
}

/// Where a reply is held until it has been read, in MCP's budget: a file in the
/// room for files, and what LiteGen says itself in the message's own. The
/// default sets no bound.
#[derive(Debug, Clone, Default)]
pub struct Rooms {
    pub files: Room,
    pub own: Room,
}

/// The most a tool call reads of what LiteGen says itself.
const MAX_REPLY_BYTES: usize = 64 * 1024 * 1024;

/// The most memory that JSON of LiteGen's own may take once it is read into
/// values. The list of all models takes some 10 MB.
const MAX_READ_BYTES: u64 = 32 * 1024 * 1024;

/// The spend tag every call through MCP carries.
pub const MCP_TAG: &str = "mcp";

/// `args` with what a tool sends when the agent leaves an argument out.
/// `list_models` asks for the models whose provider is set up: the agent
/// picks one to generate with, and the HTTP API lists the others too. An
/// argument given, or `all: true`, is sent as given. The organization a tool is
/// about is the caller's: a key belongs to one, and no tool it is offered says
/// which. The hosted master key belongs to none, and says it.
pub fn with_defaults(spec: &ToolSpec, plan: &ArgPlan, caller: &Caller, mut args: JsonObject) -> JsonObject {
    let given = |args: &JsonObject, name: &str| args.get(name).is_some_and(|v| !v.is_null());
    if spec.def.name == "list_models" && !given(&args, "available") && args.get("all").and_then(Value::as_bool) != Some(true) {
        args.insert("available".into(), Value::Bool(true));
    }
    if spec.def.name == CANCEL && !given(&args, "status") {
        args.insert("status".into(), "cancelled".into());
    }
    if let (Some(name), Some(org)) = (&plan.own_org, &caller.ctx.org_id) {
        if !given(&args, name) {
            args.insert(name.clone(), org.clone().into());
        }
    }
    args
}

/// `args` with the image `segment_image` names by generation id, upload id or URL read
/// and put in as the base64 the API takes: the generation's file as the caller
/// may read it, a URL with the materializer's SSRF-guarded, size-capped client.
/// It is held, first as the file and then as that text, in the call's room.
pub async fn with_named_image(shared: &McpShared, caller: &Caller, spec: &ToolSpec, mut args: JsonObject) -> Result<JsonObject, String> {
    if spec.def.name != super::schema::SEGMENT {
        return Ok(args);
    }
    let mut take = |name: &str| args.remove(name).filter(|v| !v.is_null());
    let (id, upload, url, image) = (take("image_generation_id"), take("image_upload_id"), take("image_url"), take("image"));
    let bytes: Bytes = match (id, upload, url, image) {
        (None, None, None, Some(image)) => {
            if image.as_str().is_some_and(names_a_file) {
                return Err(by_upload("image", "is where a file is, and not the file in base64", "image_upload_id"));
            }
            args.insert("image".into(), image);
            return Ok(args);
        }
        // The caller's own, as its generation would read it: no route serves one.
        (None, Some(Value::String(id)), None, None) => {
            let read = uploads::read(&shared.state, Some(&caller.ctx), &id, MAX_REF_IMAGE_BYTES as u64, &caller.rooms.files).await;
            read.map_err(|e| e.message())?
        }
        (Some(Value::String(id)), None, None, None) => {
            let path = format!("/v1/generations/{}/assets/0", urlencoding::encode(&id));
            own_file(shared, caller, &path, MAX_REF_IMAGE_BYTES as u64, &format!("the image of generation '{id}'")).await?
        }
        // The picture itself, written as a URL: the API reads it so.
        (None, None, Some(Value::String(url)), None) if url.starts_with("data:") => {
            args.insert("image".into(), Value::String(url));
            return Ok(args);
        }
        (None, None, Some(Value::String(url)), None) => file_at(shared, caller, &url, MAX_REF_IMAGE_BYTES as u64, "image_url").await?,
        _ => return Err("give exactly one of image_generation_id, image_upload_id, image_url and image".to_string()),
    };
    let text = caller.rooms.files.base64("", bytes).map_err(|e| e.to_string())?;
    args.insert("image".into(), Value::String(text));
    Ok(args)
}

/// The request for a JSON (or bodiless) operation.
pub fn build_request(spec: &ToolSpec, plan: &ArgPlan, caller: &Caller, args: &JsonObject) -> Result<Request<Body>, String> {
    if plan.binary_in {
        return Err(format!("{} sends a file: give one of {}", spec.def.name, FILE_SOURCES.join(", ")));
    }
    let (mut builder, known) = head(spec, plan, caller, args)?;
    let body = match &plan.body {
        BodyPlan::Flattened(_) => {
            // Unknown arguments travel too: the API's validator decides what an
            // unexpected field means, exactly as for a direct HTTP call.
            let fields: Map<String, Value> = args.iter().filter(|(k, _)| !known.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(Value::Object(fields).to_string())
        }
        BodyPlan::Nested => {
            reject_unknown(spec, plan, args)?;
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(args.get("body").cloned().unwrap_or(Value::Object(Map::new())).to_string())
        }
        BodyPlan::None => {
            reject_unknown(spec, plan, args)?;
            Body::empty()
        }
    };
    builder.body(body).map_err(|e| e.to_string())
}

/// The request for an operation that takes raw bytes (`convert_3d_model`).
pub fn build_upload(spec: &ToolSpec, plan: &ArgPlan, caller: &Caller, args: &JsonObject, bytes: Bytes) -> Result<Request<Body>, String> {
    let (builder, _) = head(spec, plan, caller, args)?;
    reject_unknown(spec, plan, args)?;
    builder.header(header::CONTENT_TYPE, "application/octet-stream").body(Body::from(bytes)).map_err(|e| e.to_string())
}

/// The mesh that `convert_3d_model` sends: a generation's file as the caller may
/// read it, their upload, a URL ([`file_at`]) or the bytes in base64. Where the
/// call doesn't say what it is in, `args` are given what is known of that.
pub async fn named_mesh(shared: &McpShared, caller: &Caller, args: &mut JsonObject) -> Result<Bytes, String> {
    let [generation, upload, url, data] = FILE_SOURCES.map(|name| args.get(name).and_then(Value::as_str));
    let (bytes, format) = match (generation, upload, url, data) {
        (Some(id), None, None, None) => mesh_of(shared, caller, id, args.get("source_asset_index").filter(|v| !v.is_null())).await?,
        (None, Some(id), None, None) => {
            let read = uploads::read(&shared.state, Some(&caller.ctx), id, max_mesh_bytes(), &caller.rooms.files).await;
            (read.map_err(|e| e.message())?, None)
        }
        (None, None, Some(url), None) if url.starts_with("data:") => {
            (decoded(crate::util::content::strip_data_prefix(url).trim(), &caller.rooms.files)?.into(), None)
        }
        (None, None, Some(url), None) => {
            let path = url.split(['?', '#']).next().unwrap_or(url);
            let format = path.rsplit_once('.').and_then(|(_, extension)| MeshFormat::parse(extension));
            (file_at(shared, caller, url, max_mesh_bytes(), "source_url").await?, format)
        }
        (None, None, None, Some(data)) if names_a_file(data) => {
            return Err(by_upload("data_base64", "is where a file is, and not the file in base64", "source_upload_id"))
        }
        (None, None, None, Some(data)) => (decoded(data.trim(), &caller.rooms.files)?.into(), None),
        _ => return Err(format!("give exactly one of {}", FILE_SOURCES.join(", "))),
    };
    if args.get("from").is_none_or(Value::is_null) {
        let Some(format) = format.or_else(|| uploads::mesh_format(&bytes)) else {
            return Err("say what format the mesh is in, as from: neither its name nor its first bytes do".to_string());
        };
        args.insert("from".into(), format.as_str().into());
    }
    Ok(bytes)
}

/// The mesh that generation `id` made, its first or its file at `index`, read
/// through the file route, and the format it is in.
async fn mesh_of(shared: &McpShared, caller: &Caller, id: &str, index: Option<&Value>) -> Result<(Bytes, Option<MeshFormat>), String> {
    let path = format!("/v1/generations/{}/assets", urlencoding::encode(id));
    let listed = get(shared, caller, &path).await;
    if !listed.status.is_success() {
        return Err(unread(&format!("the files of generation '{id}'"), &listed));
    }
    let listed: Value = serde_json::from_slice(&listed.body).unwrap_or_default();
    let files = listed["data"].as_array().map(Vec::as_slice).unwrap_or_default();
    let file = match index {
        Some(index) => files.iter().find(|file| scalar(&file["index"]) == scalar(index)),
        None => files.iter().find(|file| file["kind"] == "mesh"),
    };
    let Some(file) = file else {
        let which = index.map(|i| format!("no file {i}")).unwrap_or_else(|| "no mesh".to_string());
        return Err(format!(
            "generation '{id}' has {which}. If it is still running, wait_for_generation says when it is done; list_generation_assets lists its files"
        ));
    };
    let (kind, format) = (file["kind"].as_str().unwrap_or("file"), file["format"].as_str().unwrap_or_default());
    // A package is a zip of one, and the files of any other kind are pictures.
    let Some(mesh) = MeshFormat::parse(format).filter(|_| kind != "package") else {
        return Err(format!("file {} of generation '{id}' is its {kind} ({format}), not a mesh", file["index"]));
    };
    let bytes = own_file(shared, caller, &format!("{path}/{}", file["index"]), max_mesh_bytes(), &format!("the {format} of generation '{id}'")).await?;
    Ok((bytes, Some(mesh)))
}

/// The file at `url`, which argument `arg` gave: one of LiteGen's own through
/// the API, as the caller, since its address may be a private one (a local
/// gateway's is); any other with the materializer's SSRF-guarded, size-capped
/// client.
async fn file_at(shared: &McpShared, caller: &Caller, url: &str, most: u64, arg: &str) -> Result<Bytes, String> {
    if let Some(path) = own_path(shared, url) {
        return own_file(shared, caller, path, most, &format!("the file {arg} names")).await;
    }
    if !is_an_address(url) {
        let upload = if arg == "image_url" { "image_upload_id" } else { "source_upload_id" };
        return Err(by_upload(arg, "is no address that can be fetched: a URL begins with https:// or http://", upload));
    }
    let read = shared.state.materializer.fetch(url, &caller.rooms.files).await;
    read.map(|(bytes, _)| bytes.into()).map_err(|e| format!("could not fetch {arg}: {e}"))
}

/// The refusal of argument `arg`, whose value `is` a file's path as a rule: how a
/// file on the user's computer gets here, and the argument that takes it then.
fn by_upload(arg: &str, is: &str, takes_it: &str) -> String {
    format!("{arg} {is}. A file on the user's computer goes through create_upload: give the upload's id as {takes_it}")
}

/// The path on LiteGen's own API that `url` is, if it is one of its own.
pub fn own_path<'a>(shared: &McpShared, url: &'a str) -> Option<&'a str> {
    url.strip_prefix(&shared.state.router.config.server.public_base_url()).filter(|path| path.starts_with('/'))
}

/// The file at a path of LiteGen's own, as the caller may read it, called `what`
/// in a refusal.
async fn own_file(shared: &McpShared, caller: &Caller, path: &str, most: u64, what: &str) -> Result<Bytes, String> {
    let reply = get_file(shared, caller, path, usize::try_from(most).unwrap_or(usize::MAX)).await;
    if !reply.status.is_success() {
        return Err(unread(what, &reply));
    }
    if reply.too_long {
        return Err(format!("{what} is over {} MiB, too large for this", most >> 20));
    }
    Ok(reply.body)
}

/// Why `what` couldn't be read, in the API's words.
fn unread(what: &str, reply: &HttpReply) -> String {
    let said: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    format!("could not read {what}: HTTP {} {}", reply.status.as_u16(), said["error"]["message"].as_str().unwrap_or_default())
}

/// The file that `data` is in base64, held in `room` beside that text.
fn decoded(data: &str, room: &Room) -> Result<Vec<u8>, String> {
    let padding = data.bytes().rev().take(2).filter(|b| *b == b'=').count();
    room.copy((data.len() / 4 * 3).saturating_sub(padding) as u64).map_err(|e| e.to_string())?;
    base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| format!("data_base64 is not valid base64: {e}"))
}

/// Method, URI and headers, plus the argument names they used.
fn head<'a>(spec: &ToolSpec, plan: &'a ArgPlan, caller: &Caller, args: &JsonObject) -> Result<(Builder, HashSet<&'a str>), String> {
    let def = spec.def;

    let mut path = def.path.to_string();
    for name in &plan.path {
        let value = args.get(name).filter(|v| !v.is_null()).ok_or_else(|| missing(spec, |arg| plan.takes(arg), args, name))?;
        let raw = scalar(value).ok_or_else(|| format!("argument '{name}' must be a string or a number"))?;
        let encoded = if def.catch_all == Some(name.as_str()) {
            // Model ids such as `fal/flux-pro` go to a catch-all route: keep the `/`.
            raw.split('/').map(|segment| urlencoding::encode(segment).into_owned()).collect::<Vec<_>>().join("/")
        } else {
            urlencoding::encode(&raw).into_owned()
        };
        path = path.replace(&format!("{{{name}}}"), &encoded);
    }

    let mut query = Vec::new();
    for name in &plan.query {
        let Some(value) = args.get(name).filter(|v| !v.is_null()) else { continue };
        // An object goes as the document's deepObject: `metadata[project]=castle`.
        if let Value::Object(pairs) = value {
            for (key, value) in pairs {
                let text = scalar(value).ok_or_else(|| format!("argument '{name}.{key}' must be a string, number or boolean"))?;
                query.push(format!("{}={}", urlencoding::encode(&format!("{name}[{key}]")), urlencoding::encode(&text)));
            }
            continue;
        }
        let text = match value {
            Value::Array(items) => items.iter().filter_map(scalar).collect::<Vec<_>>().join(","),
            other => scalar(other).ok_or_else(|| format!("argument '{name}' must be a string, number or boolean"))?,
        };
        query.push(format!("{}={}", urlencoding::encode(name), urlencoding::encode(&text)));
    }
    let uri = if query.is_empty() { path } else { format!("{path}?{}", query.join("&")) };

    let mut builder = authorized(Request::builder().method(def.method.method()).uri(uri), caller);
    if def.name == GENERATE_IMAGE {
        // Many clients give a call up at 60 seconds and have no setting for it.
        // The image is then made and billed, and nobody has its id: so it is
        // asked for before that, where the vendor works in jobs
        // (`docs/async-images.md`).
        let seconds = args.get("timeout_seconds").and_then(Value::as_u64).unwrap_or(WAIT_DEFAULT_SECS).clamp(1, IMAGE_WAIT_MAX_SECS);
        builder = builder.header("prefer", format!("wait={seconds}"));
    }

    let mut tags = vec![MCP_TAG.to_string()];
    for (arg, header_name) in &plan.headers {
        let Some(value) = args.get(arg).filter(|v| !v.is_null()) else { continue };
        if *header_name == "x-litegen-tags" {
            let list: Vec<String> = match value {
                Value::Array(items) => items.iter().filter_map(scalar).collect(),
                other => scalar(other).into_iter().collect(),
            };
            tags.extend(list.into_iter().filter(|t| !t.is_empty() && t != MCP_TAG));
            continue;
        }
        let text = scalar(value).ok_or_else(|| format!("argument '{arg}' must be a string"))?;
        builder = builder.header(*header_name, as_header(arg, &text)?);
    }
    builder = builder.header("x-litegen-tags", as_header("tags", &tags.join(","))?);

    // Everything a tool argument can mean besides a body field.
    let mut known: HashSet<&str> = plan.path.iter().chain(&plan.query).chain(&plan.local).map(String::as_str).collect();
    known.extend(plan.headers.iter().map(|(arg, _)| arg.as_str()));
    Ok((builder, known))
}

/// `text` as the header that argument `arg` goes in, whatever letters it is in.
fn as_header(arg: &str, text: &str) -> Result<HeaderValue, String> {
    crate::util::header_value(text).map_err(|_| format!("argument '{arg}' can't hold a control character, such as a line break"))
}

/// A request builder carrying the caller's credentials: their API key, or
/// for an OAuth caller the principal MCP already resolved (an OAuth token is
/// never accepted by the HTTP API itself). All that one tool call asks is one
/// request to their rate limit.
pub fn authorized(builder: Builder, caller: &Caller) -> Builder {
    let builder = builder.extension(caller.call.clone());
    match (caller.kind, &caller.authorization) {
        (CallerKind::OAuth, _) => builder.extension(McpPrincipal(caller.ctx.clone())),
        (_, Some(authorization)) => builder.header(header::AUTHORIZATION, authorization.clone()),
        (_, None) => builder,
    }
}

fn reject_unknown(spec: &ToolSpec, plan: &ArgPlan, args: &JsonObject) -> Result<(), String> {
    match args.keys().find(|name| !plan.takes(name)) {
        Some(unknown) => Err(format!("unknown argument '{unknown}'. {}", what_it_takes(spec))),
        None => Ok(()),
    }
}

/// What a call without argument `name` is told. One it sent that the tool, by
/// `takes`, doesn't have is likely that one by another name, so it is named too.
pub fn missing(spec: &ToolSpec, takes: impl Fn(&str) -> bool, args: &JsonObject, name: &str) -> String {
    let other = args.keys().find(|arg| !takes(arg)).map(|arg| format!("{} has no argument '{arg}'. ", spec.def.name)).unwrap_or_default();
    format!("missing required argument '{name}'. {other}{}", what_it_takes(spec))
}

/// The arguments of a tool, in a sentence.
pub fn what_it_takes(spec: &ToolSpec) -> String {
    let names: Vec<&str> = spec.tool.input_schema.get("properties").and_then(Value::as_object).into_iter().flatten().map(|(name, _)| name.as_str()).collect();
    if names.is_empty() {
        return format!("{} takes none.", spec.def.name);
    }
    format!("{} takes: {}.", spec.def.name, names.join(", "))
}

/// A JSON scalar as text, or `None` for objects, arrays and null.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// GET what the API says at a path, as the caller: a job's state, the list of
/// its files.
pub async fn get(shared: &McpShared, caller: &Caller, path_and_query: &str) -> HttpReply {
    get_in(&Rooms::default(), shared, caller, path_and_query, 0).await
}

/// `reply`, or what became since of the image it said is still being made. An
/// `idempotency_key` gets the answer its first call got for a day, and that was
/// a job's id where the image took long: whoever sends the call again because it
/// was cut off would hear that for as long, the image paid for and there.
pub async fn as_it_stands(shared: &McpShared, caller: &Caller, spec: &ToolSpec, reply: HttpReply) -> HttpReply {
    let replayed = reply.headers.get(idempotency::REPLAYED).is_some_and(|said| said == "true");
    if spec.def.name != GENERATE_IMAGE || reply.status != StatusCode::ACCEPTED || !replayed {
        return reply;
    }
    let job: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    let Some(id) = job["id"].as_str() else { return reply };
    let now = get(shared, caller, &format!("/v1/images/{}", urlencoding::encode(id))).await;
    let state: Value = serde_json::from_slice(&now.body).unwrap_or_default();
    let ended = ["completed", "failed", "cancelled"].iter().any(|end| state["status"] == *end);
    // What the first answer's headers say of the request holds still.
    if ended {
        HttpReply { headers: reply.headers, ..now }
    } else {
        reply
    }
}

/// GET one of LiteGen's files, as the caller, into the room the call has, if it
/// is no longer than `most` bytes.
pub async fn get_file(shared: &McpShared, caller: &Caller, path_and_query: &str, most: usize) -> HttpReply {
    get_in(&caller.rooms, shared, caller, path_and_query, most as u64).await
}

async fn get_in(rooms: &Rooms, shared: &McpShared, caller: &Caller, path_and_query: &str, most: u64) -> HttpReply {
    let req = authorized(Request::builder().method("GET").uri(path_and_query), caller).body(Body::empty());
    match req {
        Ok(req) => send(&shared.api, req, rooms, most).await,
        Err(_) => HttpReply { status: StatusCode::BAD_REQUEST, headers: HeaderMap::new(), body: Bytes::new(), file: false, too_long: false },
    }
}

/// Run a request through the API router and read its reply into `rooms`. A file
/// is somebody else's word, and is read as the files a request names are: a
/// piece at a time, whatever length it says it has, and within a time. One made
/// of a file the call sent takes over the room of that, which is gone by then.
/// One of more than the `most` bytes its reader can use isn't read
/// ([`HttpReply::too_long`]).
pub async fn send(api: &axum::Router, req: Request<Body>, rooms: &Rooms, most: u64) -> HttpReply {
    let (sent, what) = (req.body().size_hint().exact().unwrap_or(0), format!("the file at {}", req.uri().path()));
    let response = match api.clone().oneshot(req).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let (parts, body) = response.into_parts();
    let file = parts.extensions.get::<FileAnswer>().is_some();
    let read = if file {
        let says = parts.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
        in_its_time(most, &what, read_pieces(says, body.into_data_stream(), most, rooms.files.in_place_of(sent), &what)).await
    } else {
        let says_json = parts.headers.get(header::CONTENT_TYPE).is_none_or(|v| v.as_bytes().windows(4).any(|part| part == b"json"));
        own_words(body, says_json, &rooms.own).await
    };
    match read {
        Ok(body) => HttpReply { status: parts.status, headers: parts.headers, body, file, too_long: false },
        Err(SourceError::TooLarge { .. }) if file => HttpReply { status: parts.status, headers: parts.headers, body: Bytes::new(), file, too_long: true },
        Err(SourceError::TooLarge { .. }) => refused(
            StatusCode::BAD_GATEWAY,
            "reply_too_large",
            "The reply was larger than MCP can read. Ask for fewer rows (per_page), or call the HTTP API directly.",
        ),
        Err(e) => refused(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE), e.code(), &e.message()),
    }
}

/// LiteGen's own refusal, without asking the API.
fn refused(status: StatusCode, code: &str, message: &str) -> HttpReply {
    let body = crate::api::errors::error_body(status, code, message);
    HttpReply { status, headers: HeaderMap::new(), body: Bytes::from(body.to_string()), file: false, too_long: false }
}

/// The reply to a call that litegen has no room for just now.
pub fn at_capacity() -> HttpReply {
    refused(StatusCode::SERVICE_UNAVAILABLE, "server_at_capacity", "server at capacity, retry shortly")
}

/// What LiteGen says itself: in memory already, but for an export, which comes
/// as it is read and takes its `room` as a file does. What its JSON is read
/// into takes more than the text, and has room too.
async fn own_words(body: Body, says_json: bool, room: &Room) -> Result<Bytes, SourceError> {
    use futures::StreamExt as _;
    let too_large = SourceError::TooLarge { bytes: MAX_REPLY_BYTES as u64 + 1, max: MAX_REPLY_BYTES as u64 };
    let own = if body.size_hint().exact().is_some() {
        let own = axum::body::to_bytes(body, MAX_REPLY_BYTES).await.map_err(|_| too_large)?;
        room.grow(0, own.len() as u64)?;
        own
    } else {
        let (mut read, mut pieces) = (Vec::new(), body.into_data_stream());
        while let Some(piece) = pieces.next().await {
            let piece = piece.map_err(|e| SourceError::Unavailable(format!("the reply broke off: {e}")))?;
            let len = read.len() + piece.len();
            if len > MAX_REPLY_BYTES {
                return Err(too_large);
            }
            room.grow(read.len() as u64, len as u64)?;
            read.extend_from_slice(&piece);
        }
        read.into()
    };
    if !says_json {
        return Ok(own);
    }
    let values = crate::util::blocking::cpu_heavy(own.len(), || memory_of_the_values(&own));
    if values > MAX_READ_BYTES {
        return Err(SourceError::TooLarge { bytes: values, max: MAX_READ_BYTES });
    }
    room.copy(values)?;
    Ok(own)
}

/// About how much memory the values in `json` take beside their text: an object
/// has room for eleven fields from its first on, and anything else in one or in
/// a list has its share of the next one's. What people store may be nothing but
/// empty objects, at ninety times the memory of the text.
fn memory_of_the_values(json: &[u8]) -> u64 {
    let (mut memory, mut rest) = (0, json.iter());
    while let Some(byte) = rest.next() {
        match byte {
            b'{' => memory += 640,
            b'[' | b',' => memory += 128,
            // Through the string, past what its backslashes escape.
            b'"' => {
                while rest.find(|b| matches!(b, b'"' | b'\\')).is_some_and(|b| *b == b'\\') {
                    rest.next();
                }
            }
            _ => {}
        }
    }
    memory
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::room::NoRoom;
    use axum::response::IntoResponse as _;
    use axum::routing::{get, post};
    use futures::StreamExt as _;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// The most a call may hand over.
    const MOST: u64 = 8 * 1024 * 1024;

    /// What each room was asked for: from so many bytes to so many.
    type Asked = Arc<Mutex<Vec<(&'static str, u64, u64)>>>;

    /// Rooms that each hold `most` bytes, and what is asked of them.
    fn rooms(most: u64) -> (Rooms, Asked) {
        let asked = Asked::default();
        let room = |of: &'static str| {
            let asked = asked.clone();
            Room::new(move |from, to| {
                asked.lock().unwrap().push((of, from, to));
                if to <= most {
                    Ok(())
                } else {
                    Err(NoRoom::Now)
                }
            })
        };
        let rooms = Rooms { files: room("files"), own: room("own") };
        (rooms, asked)
    }

    /// What a store does once it has sent the last piece of a file.
    #[derive(Clone, Copy)]
    enum Then {
        Ends,
        Stalls,
        Breaks,
    }

    /// A file as a route passes it on, with the length its store `says`.
    fn file(says: Option<u64>, pieces: &[&'static str], then: Then) -> axum::response::Response {
        let sent: Vec<std::io::Result<Bytes>> = pieces.iter().map(|piece| Ok(Bytes::from_static(piece.as_bytes()))).collect();
        let rest = match then {
            Then::Ends => futures::stream::empty().boxed(),
            Then::Stalls => futures::stream::pending().boxed(),
            Then::Breaks => futures::stream::once(async { Err(std::io::Error::other("the connection was reset")) }).boxed(),
        };
        let mut answer = (axum::Extension(FileAnswer), Body::from_stream(futures::stream::iter(sent).chain(rest))).into_response();
        if let Some(says) = says {
            answer.headers_mut().insert(header::CONTENT_LENGTH, says.into());
        }
        answer
    }

    fn ask(method: &str, path: &str, sent: &'static str) -> Request<Body> {
        Request::builder().method(method).uri(path).body(Body::from(sent)).unwrap()
    }

    fn error_of(reply: &HttpReply) -> (u16, String) {
        let body: Value = serde_json::from_slice(&reply.body).unwrap();
        (reply.status.as_u16(), body["error"]["code"].as_str().unwrap_or_default().to_string())
    }

    /// A file takes room as it arrives, a piece at a time. What its store says
    /// of its length takes none: a tenant runs the server behind its bucket.
    /// One made of a file the call sent takes over the room of that. And what
    /// LiteGen says itself is the message's own, and waits for nobody's files.
    #[tokio::test]
    async fn a_file_takes_its_room_as_it_arrives_and_litegens_own_answer_none_of_it() {
        let api = axum::Router::new()
            .route("/file", get(|| async { file(Some(10), &["0123", "456789"], Then::Ends) }))
            .route("/unsaid", get(|| async { file(None, &["0123", "456789"], Then::Ends) }))
            .route("/boast", get(|| async { file(Some(MOST), &["0123"], Then::Ends) }))
            .route("/convert", post(|| async { file(Some(30), &["01234567890123456789", "0123456789"], Then::Ends) }))
            .route("/smaller", post(|| async { file(Some(5), &["01234"], Then::Ends) }))
            .route("/json", get(|| async { axum::Json(serde_json::json!({ "a": 1 })) }));
        let mesh = "a mesh of 21 bytes...";
        for (method, path, sent, wants) in [
            ("GET", "/file", "", vec![("files", 0, 4), ("files", 4, 10)]),
            ("GET", "/unsaid", "", vec![("files", 0, 4), ("files", 4, 10)]),
            ("GET", "/boast", "", vec![("files", 0, 4)]),
            ("POST", "/convert", mesh, vec![("files", 21, 30)]),
            ("POST", "/smaller", mesh, vec![]),
            ("GET", "/json", "", vec![("own", 0, 7), ("own", 0, 640)]),
        ] {
            let (rooms, asked) = rooms(u64::MAX);
            let reply = send(&api, ask(method, path, sent), &rooms, MOST).await;
            assert_eq!(*asked.lock().unwrap(), wants, "{path}");
            assert_eq!((reply.status, reply.body.is_empty(), reply.file), (StatusCode::OK, false, path != "/json"), "{path}");
        }
        let refused = send(&api, ask("GET", "/file", ""), &rooms(9).0, MOST).await;
        assert_eq!(error_of(&refused), (503, "server_at_capacity".into()));
    }

    /// An export comes as it is read, and takes room as it does. JSON takes
    /// room for its values too, which is most of it where they are small; and
    /// what would take more than there is for any reply isn't read.
    #[tokio::test]
    async fn litegens_own_answer_has_room_for_what_it_is_read_into() {
        let nested = |objects: usize| {
            let json = format!(r#"{{"data":[{}]}}"#, vec![r#"{"":0}"#; objects].join(","));
            ([(header::CONTENT_TYPE, "application/json")], json)
        };
        let api = axum::Router::new()
            .route(
                "/export",
                get(|| async {
                    ([(header::CONTENT_TYPE, "text/csv")], Body::from_stream(futures::stream::iter(["id,a\n", "1,{[\n"].map(Ok::<_, std::io::Error>))))
                }),
            )
            .route("/some", get(move || async move { nested(1000) }))
            .route("/too-many", get(move || async move { nested(60_000) }));
        let (wide, asked) = rooms(u64::MAX);
        let export = send(&api, ask("GET", "/export", ""), &wide, MOST).await;
        assert_eq!((export.status, &export.body[..]), (StatusCode::OK, &b"id,a\n1,{[\n"[..]));
        assert_eq!(*asked.lock().unwrap(), [("own", 0, 5), ("own", 5, 10)]);
        let (small, asked) = rooms(500_000);
        assert_eq!(error_of(&send(&api, ask("GET", "/some", ""), &small, MOST).await), (503, "server_at_capacity".into()));
        assert!(asked.lock().unwrap()[1].2 > 640_000, "7 KB of text: {:?}", asked.lock().unwrap());
        assert_eq!(send(&api, ask("GET", "/some", ""), &wide, MOST).await.status, StatusCode::OK);
        assert_eq!(error_of(&send(&api, ask("GET", "/too-many", ""), &wide, MOST).await), (502, "reply_too_large".into()));
        assert_eq!(memory_of_the_values(br#"{"a\\":"{,[\",","b":[1,2]}"#), 640 + 3 * 128, "what strings hold is no value");
    }

    /// A file that stops coming holds its call no longer than one that size may
    /// take. That, and one that breaks off, are nothing against its size: the
    /// call may be made again.
    #[tokio::test(start_paused = true)]
    async fn a_file_that_does_not_come_is_given_up() {
        for then in [Then::Stalls, Then::Breaks] {
            let api = axum::Router::new().route("/file", get(move || async move { file(Some(MOST), &["0123"], then) }));
            let (rooms, _) = rooms(u64::MAX);
            let read = tokio::time::timeout(Duration::from_secs(3600), send(&api, ask("GET", "/file", ""), &rooms, MOST));
            let reply = read.await.expect("it is given up");
            assert_eq!(error_of(&reply), (503, "source_unavailable".into()));
        }
    }

    /// A file that can't be handed over is answered with its link, so nothing
    /// of it is read: neither of one that says so, nor the rest of one that
    /// turns out to be.
    #[tokio::test]
    async fn a_file_past_what_can_be_handed_over_is_not_read() {
        const PIECE: &str = "0123456789";
        for (says, asks) in [(Some(MOST + 1), 0), (None, 1)] {
            let api = axum::Router::new().route("/file", get(move || async move { file(says, &[PIECE, PIECE], Then::Stalls) }));
            let (rooms, asked) = rooms(u64::MAX);
            let most = if says.is_some() { MOST } else { PIECE.len() as u64 };
            let reply = tokio::time::timeout(Duration::from_secs(10), send(&api, ask("GET", "/file", ""), &rooms, most)).await.expect("it isn't waited for");
            assert_eq!((reply.status, reply.file, reply.too_long, reply.body.len()), (StatusCode::OK, true, true, 0), "{says:?}");
            assert_eq!(asked.lock().unwrap().len(), asks, "{says:?}");
        }
    }

    /// The file a call sends as text is held beside that text.
    #[test]
    fn a_file_sent_as_text_takes_room_as_the_file_it_is() {
        let (rooms, asked) = rooms(20);
        assert_eq!(decoded("BwcHBwcHBwcHBwcH", &rooms.files).as_deref(), Ok(&[7; 12][..]));
        assert_eq!(*asked.lock().unwrap(), [("files", 0, 12)]);
        assert!(decoded(&"BwcH".repeat(7), &rooms.files).is_err_and(|why| why.contains("try again")));
    }
}
