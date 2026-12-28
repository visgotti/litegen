//! Tool input schemas, derived from the in-process OpenAPI document (the one
//! `/openapi.json` serves), so a tool's arguments are its operation's path,
//! query and header parameters plus its JSON body, flattened into one object.
//!
//! Clients are strict about what they accept: Claude Code drops a tool whose
//! schema is not valid JSON Schema 2020-12 or has a root `allOf`/`oneOf`, and
//! several clients cannot follow `$ref`. So every reference is inlined,
//! `allOf` is merged, and OpenAPI's nullable unions collapse to the plain type
//! (an optional argument is simply left out).

use serde_json::{json, Map, Value};

use super::catalog::ToolDef;
use super::registry::WAIT_DEFAULT_SECS;
use crate::mesh::MeshFormat;

/// How a tool's arguments become an HTTP request.
#[derive(Debug, Clone, Default)]
pub struct ArgPlan {
    /// Path parameters, in the order the path names them.
    pub path: Vec<String>,
    pub query: Vec<String>,
    pub body: BodyPlan,
    /// (argument, header) pairs sent as request headers.
    pub headers: Vec<(String, &'static str)>,
    /// MCP's own arguments, never sent to the API (`preview`).
    pub local: Vec<String>,
    /// The operation takes raw bytes: arguments of [`FILE_SOURCES`].
    pub binary_in: bool,
    /// The operation answers with bytes rather than JSON.
    pub binary_out: bool,
    /// The path parameter that names an organization, and is the caller's own
    /// when a call leaves it out.
    pub own_org: Option<String>,
}

impl ArgPlan {
    /// Whether the tool has an argument of this name, listed or not.
    pub fn takes(&self, name: &str) -> bool {
        let in_the_body = match &self.body {
            BodyPlan::None => false,
            BodyPlan::Flattened(fields) => fields.iter().any(|field| field == name),
            BodyPlan::Nested => name == "body",
        };
        in_the_body
            || [&self.path, &self.query, &self.local].into_iter().flatten().any(|arg| arg == name)
            || self.headers.iter().any(|(arg, _)| arg == name)
            || (self.binary_in && FILE_SOURCES.contains(&name))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum BodyPlan {
    #[default]
    None,
    /// The JSON body's properties are top-level arguments.
    Flattened(Vec<String>),
    /// The JSON body is the `body` argument.
    Nested,
}

/// The billed tools: they also take the end-user and spend-tag headers.
pub const BILLED: [&str; 4] = ["generate_image", "segment_image", "generate_video", "generate_3d_model"];
/// The tool that waits for what it makes, for as long as it is told.
pub const GENERATE_IMAGE: &str = "generate_image";
/// The longest it is told to: a script may have ten minutes.
pub const IMAGE_WAIT_MAX_SECS: u64 = 600;
/// What a tool that generates takes beside what is asked for. None of it changes
/// a price: a quote, which takes what its generation does, takes it and sends
/// nothing of it.
pub const BESIDE_THE_REQUEST: [&str; 6] = ["idempotency_key", "keep_outputs", "end_user", "tags", "timeout_seconds", "preview"];
/// The tool whose image an agent may name instead of sending.
pub const SEGMENT: &str = "segment_image";
/// The tools that can return image previews.
const PREVIEWS: [&str; 4] = ["generate_image", "get_generation", "get_3d_model_status", "get_generation_asset"];
/// The tool that gives a generation the one status a caller can give it.
pub const CANCEL: &str = "cancel_generation";
/// What the argument that leaves previews out says.
pub const PREVIEW_TEXT: &str = "`false` leaves out the small pictures that come with the result (JPEG, 512 px at most, two at most).";
/// The ways to name the file that a tool sends: exactly one of them.
pub const FILE_SOURCES: [&str; 4] = ["source_generation_id", "source_upload_id", "source_url", "data_base64"];
/// The tools that end an organization, or hand it over: which one is said.
const NAMES_ITS_ORG: [&str; 2] = ["delete_org", "transfer_org_ownership"];

/// Whether an argument has nothing for an agent to choose by, so that it isn't
/// listed (one that is sent is taken still): a request makes one thing, whatever
/// its `n`; an answer through MCP has a form of its own, with small pictures in
/// it; the formats of a mesh go by a newer name; a job can be given one status
/// only, which the call is filled in with; a model's status follows from its
/// dates; and where the gateway's routes come from is for LiteGen to say.
fn is_idle(def: &ToolDef, name: &str) -> bool {
    match name {
        "n" | "response_format" => ["images", "videos", "models3d"].contains(&def.toolset),
        "thumbnail" => true,
        "output_format" => def.toolset == "models3d",
        "status" => [CANCEL, "create_gateway_model"].contains(&def.name),
        "source" => def.name == "set_gateway_routes",
        _ => false,
    }
}

/// The path parameter that names the organization a tool is about, where that is
/// the caller's own unless they say another. The operator's tools
/// (`/v1/admin/orgs/…`) are about somebody else's.
fn own_org(def: &ToolDef) -> Option<&'static str> {
    let (name, _) = def.path.strip_prefix("/v1/orgs/{")?.split_once('}')?;
    (!NAMES_ITS_ORG.contains(&def.name)).then_some(name)
}

pub fn build(doc: &Value, def: &ToolDef) -> Result<(Map<String, Value>, ArgPlan), String> {
    let method = def.method.as_str().to_ascii_lowercase();
    let op = doc
        .pointer(&format!("/paths/{}/{method}", def.path.replace('~', "~0").replace('/', "~1")))
        .ok_or_else(|| format!("{} {} is not in the OpenAPI document", def.method.as_str(), def.path))?;
    let schemas = doc.pointer("/components/schemas").cloned().unwrap_or(json!({}));

    let mut props = Map::new();
    let mut required: Vec<String> = Vec::new();
    let mut plan = ArgPlan::default();

    for param in op.get("parameters").and_then(Value::as_array).into_iter().flatten() {
        let name = param.get("name").and_then(Value::as_str).ok_or("parameter without a name")?;
        let location = param.get("in").and_then(Value::as_str).unwrap_or("");
        let mut schema = normalize(param.get("schema").unwrap_or(&json!({})), &schemas, &mut Vec::new());
        if let Some(description) = param.get("description").and_then(Value::as_str) {
            schema.insert("description".into(), json!(description));
        }
        let arg = match location {
            "path" => {
                if def.catch_all == Some(name) {
                    schema.insert("description".into(), json!("The model's id, such as `openai/gpt-image-2.6-flare`: it may contain '/', sent as it is."));
                }
                plan.path.push(name.to_string());
                if own_org(def) == Some(name) {
                    let what = schema.get("description").and_then(Value::as_str).unwrap_or("Organization id").trim_end_matches('.').to_string();
                    schema.insert("description".into(), json!(format!("{what}. Default: your organization.")));
                    plan.own_org = Some(name.to_string());
                } else {
                    required.push(name.to_string());
                }
                name.to_string()
            }
            "query" => {
                plan.query.push(name.to_string());
                if param.get("required").and_then(Value::as_bool).unwrap_or(false) {
                    required.push(name.to_string());
                }
                name.to_string()
            }
            "header" => {
                let (arg, header, fallback) = match name.to_ascii_lowercase().as_str() {
                    "idempotency-key" => {
                        ("idempotency_key", "idempotency-key", "Send the same key again on a retry, so the call is never billed twice.")
                    }
                    "x-litegen-keep-outputs" => {
                        ("keep_outputs", "x-litegen-keep-outputs", "`false` keeps no copy of this request's output anywhere.")
                    }
                    // How long to wait for an image, which a call says in
                    // seconds (`timeout_seconds`, below).
                    "prefer" => continue,
                    // Every billed tool takes these two, under names of their
                    // own (below).
                    "x-litegen-end-user" | "x-litegen-tags" => continue,
                    _ => return Err(format!("{}: unsupported header parameter {name}", def.name)),
                };
                if !schema.contains_key("description") {
                    schema.insert("description".into(), json!(fallback));
                }
                // A header is a text; an argument that is on or off is not.
                if arg == "keep_outputs" {
                    schema.insert("type".into(), json!("boolean"));
                }
                plan.headers.push((arg.to_string(), header));
                arg.to_string()
            }
            other => return Err(format!("{}: unsupported parameter location {other}", def.name)),
        };
        props.insert(arg, Value::Object(schema));
    }

    if let Some(content) = op.pointer("/requestBody/content").and_then(Value::as_object) {
        let body_required = op.pointer("/requestBody/required").and_then(Value::as_bool).unwrap_or(false);
        if let Some(json_body) = content.get("application/json") {
            let body = normalize(json_body.get("schema").unwrap_or(&json!({})), &schemas, &mut Vec::new());
            let fields = body.get("properties").and_then(Value::as_object).cloned();
            let collides = fields.as_ref().is_some_and(|f| f.keys().any(|k| props.contains_key(k)));
            match fields {
                Some(fields) if !collides => {
                    plan.body = BodyPlan::Flattened(fields.keys().cloned().collect());
                    for name in body.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        required.push(name.to_string());
                    }
                    props.extend(fields);
                }
                _ => {
                    plan.body = BodyPlan::Nested;
                    if body_required {
                        required.push("body".into());
                    }
                    props.insert("body".into(), Value::Object(body));
                }
            }
        } else if content.contains_key("application/octet-stream") {
            plan.binary_in = true;
            for (name, what) in [
                ("source_generation_id", "The mesh a LiteGen generation made, by its id."),
                ("source_upload_id", "The mesh, by the id of an upload its file was sent to (create_upload)."),
                ("source_url", "The mesh, by its URL: a public one, or that of a file on LiteGen."),
                ("data_base64", "The mesh itself, in base64. No agent should carry one."),
            ] {
                props.insert(name.into(), json!({ "type": "string", "description": format!("{what} Give exactly one of {}.", FILE_SOURCES.join(", ")) }));
            }
            props.insert(
                "source_asset_index".into(),
                json!({ "type": "integer", "minimum": 0, "description": "Which of the generation's files, by its index in list_generation_assets. Default: its first mesh." }),
            );
            plan.local.push("source_asset_index".into());
            // What a file is, whoever holds it often knows.
            required.retain(|name| name != "from");
            if let Some(Value::Object(from)) = props.get_mut("from") {
                from.insert("description".into(), json!("The format the mesh is in. Needed only where neither what made it nor the file says so: an obj, stl, gltf or dae that comes by upload or as base64."));
            }
        }
    }

    plan.binary_out = op
        .get("responses")
        .and_then(Value::as_object)
        .and_then(|r| r.iter().find(|(code, _)| code.starts_with('2')))
        .and_then(|(_, resp)| resp.get("content").and_then(Value::as_object))
        .is_some_and(|content| !content.is_empty() && !content.keys().any(|ct| ct.contains("json")));

    if BILLED.contains(&def.name) {
        props.insert(
            "end_user".into(),
            json!({ "type": "string", "description": "Your own customer's id: what this costs counts as theirs, toward their budget and in reports." }),
        );
        props.insert(
            "tags".into(),
            json!({ "type": "array", "items": { "type": "string" }, "description": "Labels to group spend reports by. Every call through MCP has the tag mcp too." }),
        );
        plan.headers.push(("end_user".into(), "x-litegen-end-user"));
        plan.headers.push(("tags".into(), "x-litegen-tags"));
    }
    if def.name == GENERATE_IMAGE {
        props.insert(
            "timeout_seconds".into(),
            json!({ "type": "integer", "minimum": 1, "maximum": IMAGE_WAIT_MAX_SECS, "default": WAIT_DEFAULT_SECS, "description": "How long to wait for the image. If its vendor is still working then, the answer is a job's id for wait_for_generation. A vendor that answers with the image itself is waited for." }),
        );
        plan.local.push("timeout_seconds".into());
    }
    if def.name.starts_with("estimate_") {
        plan.local.extend(BESIDE_THE_REQUEST.map(String::from));
    }
    if PREVIEWS.contains(&def.name) {
        props.insert(
            "preview".into(),
            json!({ "type": "boolean", "default": true, "description": PREVIEW_TEXT }),
        );
        plan.local.push("preview".into());
    }

    if def.name == SEGMENT {
        // The API takes the image's bytes, which an agent can only send through
        // its own context: it names the image, and MCP reads it.
        for (name, what) in [
            ("image_generation_id", "The image to segment, by the id of the LiteGen generation that made it."),
            ("image_upload_id", "The image to segment, by the id of an upload its file was sent to (create_upload)."),
            ("image_url", "The image to segment, by its public http(s) URL."),
        ] {
            props.insert(name.into(), json!({ "type": "string", "description": format!("{what} Give exactly one of image_generation_id, image_upload_id, image_url and image.") }));
            plan.local.push(name.into());
        }
        required.retain(|r| r != "image");
    }
    // The document has one list for what a mesh and a clip can be in.
    for (source, meshes) in [("source_model", true), ("source_video", false)] {
        if let Some(Value::Array(formats)) = props.get_mut(source).and_then(|source| source.pointer_mut("/properties/format/enum")) {
            formats.retain(|format| format.as_str().is_some_and(|format| MeshFormat::parse(format).is_some() == meshes));
        }
    }
    props.retain(|name, _| !is_idle(def, name));
    required.retain(|name| !is_idle(def, name));

    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), Value::Object(props));
    let mut seen = std::collections::HashSet::new();
    required.retain(|r| seen.insert(r.clone()));
    if !required.is_empty() {
        schema.insert("required".into(), json!(required));
    }
    Ok((schema, plan))
}

/// Keywords that are OpenAPI vocabulary rather than JSON Schema, or that no
/// client needs, dropped from every schema.
const DROPPED: [&str; 7] = ["$schema", "contentMediaType", "contentEncoding", "discriminator", "xml", "externalDocs", "nullable"];

/// An inlined, client-friendly copy of `schema`. `seen` holds the names of the
/// components being expanded, so a recursive type ends as a plain object.
fn normalize(schema: &Value, components: &Value, seen: &mut Vec<String>) -> Map<String, Value> {
    let Some(obj) = schema.as_object() else { return Map::new() };
    let mut out = Map::new();

    if let Some(reference) = obj.get("$ref").and_then(Value::as_str) {
        let name = reference.rsplit('/').next().unwrap_or(reference).to_string();
        let target = components.get(&name).cloned().unwrap_or(json!({}));
        if seen.contains(&name) {
            out.insert("type".into(), json!("object"));
        } else {
            seen.push(name);
            out = normalize(&target, components, seen);
            seen.pop();
        }
    }

    if let Some(members) = obj.get("allOf").and_then(Value::as_array) {
        for member in members {
            merge(&mut out, normalize(member, components, seen));
        }
    }

    for keyword in ["oneOf", "anyOf"] {
        if let Some(members) = obj.get(keyword).and_then(Value::as_array) {
            // Drop the null member before normalizing: normalized, `{"type":"null"}`
            // loses its type and becomes `{}`, which matches every value.
            let kept: Vec<Map<String, Value>> = members
                .iter()
                .filter(|m| !is_null_schema(m))
                .map(|m| normalize(m, components, seen))
                .collect();
            match kept.as_slice() {
                [] => {}
                [only] => merge(&mut out, only.clone()),
                _ => {
                    out.insert(keyword.into(), Value::Array(kept.into_iter().map(Value::Object).collect()));
                }
            }
        }
    }

    for (key, value) in obj {
        match key.as_str() {
            "$ref" | "allOf" | "oneOf" | "anyOf" => {}
            k if DROPPED.contains(&k) || k.starts_with("x-") => {}
            // Bytes, and how many bits a number has: the type and the bounds say
            // what an agent needs.
            "format" if ["binary", "int32", "int64", "float", "double"].iter().any(|format| value == format) => {}
            // A map's keys are texts.
            "propertyNames" if *value == json!({ "type": "string" }) => {}
            "type" => {
                if let Some(t) = collapse_type(value) {
                    out.insert("type".into(), t);
                }
            }
            "properties" => {
                // What the server alone computes, a request doesn't send.
                let sent = value.as_object().into_iter().flatten().filter(|(_, v)| v["readOnly"] != true);
                let props: Map<String, Value> = sent.map(|(k, v)| (k.clone(), Value::Object(normalize(v, components, seen)))).collect();
                merge(&mut out, Map::from_iter([("properties".to_string(), Value::Object(props))]));
            }
            "required" => merge(&mut out, Map::from_iter([("required".to_string(), value.clone())])),
            // A `blob` reference is a part of a multipart request, and a tool
            // call is always JSON.
            "enum" if value.as_array().is_some_and(|names| names.contains(&json!("blob")) && names.contains(&json!("upload"))) => {
                let names: Vec<Value> = value.as_array().into_iter().flatten().filter(|n| **n != "blob").cloned().collect();
                out.insert(key.clone(), Value::Array(names));
            }
            "items" | "additionalProperties" | "not" if value.is_object() => {
                out.insert(key.clone(), Value::Object(normalize(value, components, seen)));
            }
            "prefixItems" => {
                let items: Vec<Value> = value.as_array().into_iter().flatten().map(|v| Value::Object(normalize(v, components, seen))).collect();
                out.insert(key.clone(), Value::Array(items));
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    out
}

/// `{"type": "null"}`: the null member of OpenAPI's nullable union.
fn is_null_schema(schema: &Value) -> bool {
    schema.get("type").is_some_and(|t| collapse_type(t).is_none())
}

/// `["string","null"]` → `"string"`; a lone type stays; several stay a list.
fn collapse_type(value: &Value) -> Option<Value> {
    match value {
        Value::Array(types) => {
            let kept: Vec<Value> = types.iter().filter(|t| *t != "null").cloned().collect();
            match kept.len() {
                0 => None,
                1 => kept.into_iter().next(),
                _ => Some(Value::Array(kept)),
            }
        }
        Value::String(t) if t == "null" => None,
        other => Some(other.clone()),
    }
}

/// Merge `from` into `into`: properties and required lists union; for any
/// other keyword the first value wins.
fn merge(into: &mut Map<String, Value>, from: Map<String, Value>) {
    for (key, value) in from {
        match (key.as_str(), into.get_mut(&key)) {
            ("properties", Some(Value::Object(existing))) => {
                if let Value::Object(more) = value {
                    existing.extend(more);
                }
            }
            ("required", Some(Value::Array(existing))) => {
                for item in value.as_array().into_iter().flatten() {
                    if !existing.contains(item) {
                        existing.push(item.clone());
                    }
                }
            }
            (_, Some(_)) => {}
            (_, None) => {
                into.insert(key, value);
            }
        }
    }
}
