//! The tools LiteGen offers, built once at startup: every catalog row turned
//! into an MCP `Tool` (schema from the OpenAPI document, its words made an agent's,
//! title and annotations), plus `wait_for_generation`.

use std::sync::Arc;

use rmcp::model::{Tool, ToolAnnotations};
use serde_json::{json, Map, Value};

use super::auth::Caller;
use super::catalog::{Gate, Http, Surfaces, ToolDef, TOOLS};
use super::{gate, replace, words};
use super::schema::{self, ArgPlan, PREVIEW_TEXT};
use super::Surface;
use crate::api::middleware::{AppState, Scope};

/// How a tool runs.
#[derive(Debug, Clone)]
pub enum SpecKind {
    /// Replayed as this HTTP request through the API router.
    Http(ArgPlan),
    /// `wait_for_generation`: polls a job's status route.
    Wait,
}

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub def: &'static ToolDef,
    pub kind: SpecKind,
    pub tool: Tool,
}

pub struct Registry {
    specs: Vec<ToolSpec>,
}

/// `wait_for_generation`: not an API operation, so not in the catalog.
pub static WAIT_FOR_GENERATION: ToolDef = ToolDef {
    name: "wait_for_generation",
    method: Http::Get,
    path: "",
    surfaces: Surfaces::Ai,
    toolset: "generations",
    gate: Gate::AnyScope(&[Scope::Generate, Scope::Read]),
    title: "Wait for generation",
    description: Some(
        "Wait for a video, 3D or other generation to finish, up to timeout_seconds (default 45, max 230). Returns the final result, or the current progress if it is still running; then call it again.",
    ),
    catch_all: None,
};

/// Default and ceiling for `wait_for_generation`'s `timeout_seconds`: under
/// Claude Code's 60 s request limit and claude.ai's 240 s call limit.
pub const WAIT_DEFAULT_SECS: u64 = 45;
pub const WAIT_MAX_SECS: u64 = 230;

/// Those that change nothing though their route takes a POST.
const READ_ONLY_EXTRA: [&str; 6] =
    ["estimate_image_cost", "estimate_video_cost", "estimate_3d_model_cost", "wait_for_generation", "check_gateway_provider", "check_org_provider_credential"];
/// Those that end or replace something, whatever their route's method: an
/// organization's own vendor key goes in by a POST, over the one that is there.
const DESTRUCTIVE_PREFIXES: [&str; 11] = ["set_", "revoke_", "delete_", "block_", "suspend_", "remove_", "reset_", "rotate_", "transfer_", "clear_", "cancel_"];
/// Those that reach a vendor.
const OPEN_WORLD: [&str; 7] = [
    "generate_image", "segment_image", "generate_video", "generate_3d_model", "wait_for_generation", "check_gateway_provider", "check_org_provider_credential",
];

impl Registry {
    /// Every tool, or the name of the first one whose schema cannot be built.
    pub fn build(doc: &Value) -> Result<Registry, String> {
        let mut specs = Vec::with_capacity(TOOLS.len() + 1);
        for def in TOOLS {
            let (mut input, plan) = schema::build(doc, def).map_err(|e| format!("MCP tool {}: {e}", def.name))?;
            words::arguments(def, &mut input);
            let text = def.description.map(str::to_string).or_else(|| openapi_description(doc, def)).unwrap_or_default();
            let mut description = words::description(def, &text);
            if description.is_empty() {
                description = def.title.to_string();
            }
            if let Some(what) = replace::what(def.name) {
                let rule = format!("Replaces all of {what}. A call that leaves out one that is set changes nothing and names it: send it to keep it, or null to clear it.");
                description = format!("{}\n\n{rule}", words::truncate(&description, words::MAX_DESCRIPTION - rule.chars().count() - 2));
            }
            specs.push(ToolSpec { def, kind: SpecKind::Http(plan), tool: tool(def, description, input) });
        }
        let wait = &WAIT_FOR_GENERATION;
        specs.push(ToolSpec {
            def: wait,
            kind: SpecKind::Wait,
            tool: tool(wait, wait.description.unwrap_or_default().to_string(), wait_schema()),
        });
        Ok(Registry { specs })
    }

    pub fn get(&self, name: &str) -> Option<&ToolSpec> {
        self.specs.iter().find(|s| s.def.name == name)
    }

    /// The tools `caller` can call, in catalog order.
    pub fn visible(&self, caller: &Caller, state: &AppState) -> Vec<&ToolSpec> {
        self.specs.iter().filter(|s| gate::visible(s.def, caller, state)).collect()
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }
}

fn tool(def: &ToolDef, description: String, input: Map<String, Value>) -> Tool {
    let read_only = def.method == Http::Get || READ_ONLY_EXTRA.contains(&def.name);
    // What a PUT replaces is gone, as what a DELETE removes is.
    let replaces = matches!(def.method, Http::Delete | Http::Put);
    let destructive = !read_only && (replaces || DESTRUCTIVE_PREFIXES.iter().any(|p| def.name.starts_with(p)));
    let idempotent = matches!(def.method, Http::Get | Http::Put | Http::Delete);
    let annotations = ToolAnnotations::with_title(def.title)
        .read_only(read_only)
        .destructive(destructive)
        .idempotent(idempotent)
        .open_world(OPEN_WORLD.contains(&def.name));
    Tool::new(def.name, description, Arc::new(input)).with_title(def.title).with_annotations(annotations)
}

fn wait_schema() -> Map<String, Value> {
    let schema = json!({
        "type": "object",
        "properties": {
            "id": {
                "type": "string",
                "description": "The job id generate_video, generate_3d_model or another generation returned."
            },
            "timeout_seconds": {
                "type": "integer",
                "minimum": 1,
                "maximum": WAIT_MAX_SECS,
                "default": WAIT_DEFAULT_SECS,
                "description": "How long to wait before returning the job's current state."
            },
            "preview": { "type": "boolean", "default": true, "description": PREVIEW_TEXT }
        },
        "required": ["id"]
    });
    schema.as_object().cloned().unwrap_or_default()
}

/// The operation's OpenAPI summary and description.
fn openapi_description(doc: &Value, def: &ToolDef) -> Option<String> {
    let pointer = format!("/paths/{}/{}", def.path.replace('~', "~0").replace('/', "~1"), def.method.as_str().to_ascii_lowercase());
    let op = doc.pointer(&pointer)?;
    let summary = op.get("summary").and_then(Value::as_str).unwrap_or("").trim();
    let description = op.get("description").and_then(Value::as_str).unwrap_or("").trim();
    if description.is_empty() || summary.is_empty() || description.starts_with(summary) {
        return Some(if description.is_empty() { summary } else { description }.to_string());
    }
    Some(format!("{summary}\n\n{description}"))
}

// ─── The tool reference (docs/mcp/tools.md) ───────────────────────────────────

/// The Markdown tool reference: per endpoint and toolset a table of tools,
/// then each tool's description and arguments. `examples/mcp_tools_doc.rs`
/// prints it, and a test keeps the committed file current.
pub fn render_reference(registry: &Registry) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "# LiteGen MCP tool reference\n");
    let _ = writeln!(
        out,
        "Generated from LiteGen's tool registry by `cargo run --example mcp_tools_doc` (run in `litegen-core/`). A test fails when this file is out of date, so don't edit it by hand. Connecting: [README](README.md). What each requirement means: [permissions](permissions.md).\n"
    );
    for surface in [Surface::Ai, Surface::Admin] {
        let tools: Vec<&ToolSpec> = registry.specs.iter().filter(|s| s.def.surfaces.includes(surface)).collect();
        let what = match surface {
            Surface::Ai => "the AI API",
            Surface::Admin => "the management API",
        };
        let _ = writeln!(out, "## `{}`: {what} ({} tools)\n", surface.path(), tools.len());
        for toolset in surface.toolsets() {
            let in_set: Vec<&&ToolSpec> = tools.iter().filter(|s| s.def.is_in(toolset)).collect();
            if in_set.is_empty() {
                continue;
            }
            let _ = writeln!(out, "### Toolset `{toolset}`\n");
            let _ = writeln!(out, "| Tool | What it does | API operation | Needs | Read-only | Destructive |");
            let _ = writeln!(out, "|---|---|---|---|---|---|");
            for spec in in_set {
                let hints = spec.tool.annotations.as_ref();
                let yes = |b: Option<bool>| if b == Some(true) { "yes" } else { "no" };
                let _ = writeln!(
                    out,
                    "| [`{name}`](#{name}) | {title} | {op} | {needs} | {ro} | {de} |",
                    name = spec.def.name,
                    title = cell(spec.def.title),
                    op = operation(spec.def),
                    needs = cell(&gate_words(spec.def)),
                    ro = yes(hints.and_then(|a| a.read_only_hint)),
                    de = yes(hints.and_then(|a| a.destructive_hint)),
                );
            }
            out.push('\n');
        }
    }

    let _ = writeln!(out, "## Tools\n");
    for spec in &registry.specs {
        let def = spec.def;
        let _ = writeln!(out, "### `{}`\n", def.name);
        if let Some(description) = spec.tool.description.as_deref() {
            let _ = writeln!(out, "{}\n", description.trim());
        }
        let endpoints = match def.surfaces {
            Surfaces::Ai => "`/mcp`",
            Surfaces::Admin => "`/admin/mcp`",
            Surfaces::Both => "`/mcp` and `/admin/mcp`",
        };
        let _ = writeln!(out, "{} · on {endpoints} · needs {}\n", operation(def), gate_words(def));
        if let Some(generates) = words::quotes(def.name) {
            let _ = writeln!(out, "Its arguments are those of [`{generates}`](#{generates}).\n");
            continue;
        }
        let properties = spec.tool.input_schema.get("properties").and_then(Value::as_object);
        let required: Vec<&str> = spec
            .tool
            .input_schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        match properties.filter(|p| !p.is_empty()) {
            None => {
                let _ = writeln!(out, "No arguments.\n");
            }
            Some(properties) => {
                let _ = writeln!(out, "| Argument | Type | Required | Description |");
                let _ = writeln!(out, "|---|---|---|---|");
                let mut names: Vec<&String> = properties.keys().collect();
                names.sort_by_key(|n| (!required.contains(&n.as_str()), n.as_str()));
                for name in names {
                    let schema = &properties[name.as_str()];
                    let _ = writeln!(
                        out,
                        "| `{name}` | {} | {} | {} |",
                        cell(&type_words(schema)),
                        if required.contains(&name.as_str()) { "yes" } else { "no" },
                        cell(&beginning(schema.get("description").and_then(Value::as_str).unwrap_or(""))),
                    );
                }
                out.push('\n');
            }
        }
    }
    out
}

fn operation(def: &ToolDef) -> String {
    if def.path.is_empty() {
        "polls the job's status route".to_string()
    } else {
        format!("`{} {}`", def.method.as_str(), def.path)
    }
}

/// A tool's requirement in words (see docs/mcp/permissions.md).
fn gate_words(def: &ToolDef) -> String {
    let scope = |s: &Scope| match s {
        Scope::Generate => "`generate`",
        Scope::Read => "`read`",
        Scope::Admin => "`admin`",
    };
    let opened_by = |s: &Scope| if *s == Scope::Read { "`read` or `admin`" } else { scope(s) };
    match def.gate {
        // As `gate::passes` has it (`check_generation_principal`): a Viewer
        // holds no `generation:create`, whatever their credential's scopes.
        Gate::Scope(Scope::Generate) => "the `generate` scope (a signed-in person also needs `generation:create`)".to_string(),
        Gate::Scope(s) => format!("the {} scope", opened_by(&s)),
        Gate::OrgScope(s) => format!("the {} scope in an org (hosted: not the master key, which acts in none)", opened_by(&s)),
        Gate::ClearCache => "the platform admin (single-tenant: owners, admins and `admin` keys)".to_string(),
        Gate::AnyScope(scopes) => format!("the {} scope", scopes.iter().map(scope).collect::<Vec<_>>().join(" or ")),
        Gate::OrgRead(p) => format!("org read access (`read` or `admin` scope, or a member role with `{}`)", p.as_str()),
        Gate::OrgWrite(p) => format!("org write access (`admin` scope, or a member role with `{}`)", p.as_str()),
        Gate::Member(p) => format!("a signed-in member with `{}`, or the platform admin", p.as_str()),
        Gate::Perm(p) => format!("a signed-in user with `{}` (single-tenant: also the platform admin)", p.as_str()),
        Gate::Global(p) => format!("the platform admin (single-tenant: a user with `{}`)", p.as_str()),
        Gate::GatewayAdmin => "the platform admin (single-tenant: owners, admins and `admin` keys)".to_string(),
        Gate::Deployment(s) => format!("the platform admin (single-tenant: the {} scope in the deployment's org)", scope(&s)),
        Gate::User => "a signed-in user".to_string(),
        Gate::Key => "an API key, or the master key".to_string(),
        Gate::Any => "any credential".to_string(),
    }
}

fn type_words(schema: &Value) -> String {
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        let shown: Vec<String> = values.iter().take(8).map(|v| format!("`{}`", v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect();
        let more = if values.len() > 8 { ", …" } else { "" };
        return format!("one of {}{more}", shown.join(", "));
    }
    match schema.get("type") {
        Some(Value::String(t)) if t == "array" => match schema.pointer("/items/type").and_then(Value::as_str) {
            Some(item) => format!("array of {item}"),
            None => "array".to_string(),
        },
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(types)) => types.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "),
        _ if schema.get("oneOf").is_some() || schema.get("anyOf").is_some() => "one of several shapes".to_string(),
        _ => "any".to_string(),
    }
}

/// As much of an argument's text as a table has room for: all of it, mostly.
fn beginning(text: &str) -> String {
    words::truncate(text.trim().lines().next().unwrap_or(""), 400)
}

/// Text safe inside a Markdown table cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}
