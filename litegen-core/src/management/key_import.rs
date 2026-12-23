//! Provider keys read from a file on the server's disk, for
//! `POST /v1/admin/providers/import-keys` (docs/provider-config.md, "Importing
//! keys from a file"): which files may be read, and what in one is a
//! provider's key. Nothing here quotes a value: a refusal, a count and a name
//! are all that leaves the file, besides the keys on their way to be encrypted.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use axum::http::StatusCode;

use super::runtime;
use super::types::ProviderSecrets;
use crate::config::VENDOR_VARIABLES;

/// Why an import can't go ahead: the answer's status, code and message.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

fn bad(code: &'static str, message: String) -> Refusal {
    Refusal { status: StatusCode::BAD_REQUEST, code, message }
}

/// Names other tools read a vendor's key from, taken in a key file beside the
/// variables litegen itself starts from ([`VENDOR_VARIABLES`], which win):
/// the vendors' own SDKs' names, then LiteLLM's.
const OTHER_NAMES: &[(&str, &str)] = &[
    // @see https://github.com/googleapis/python-genai, runwayml/sdk-python and lumalabs/lumaai-python (READMEs, 2026-12-23)
    ("GEMINI_API_KEY", "providers.google.api_key"),
    ("RUNWAYML_API_SECRET", "providers.runway.api_key"),
    ("LUMAAI_API_KEY", "providers.luma.api_key"),
    // @see https://docs.litellm.ai/docs/providers (2026-12-23)
    ("RUNWAYML_API_KEY", "providers.runway.api_key"),
    ("REPLICATE_API_KEY", "providers.replicate.api_key"),
    ("FAL_AI_API_KEY", "providers.fal.api_key"),
    ("RECRAFT_API_KEY", "providers.recraft.api_key"),
];

/// The fields a file can set: a provider's keys, and where they work.
const FIELDS: [&str; 6] = ["api_key", "api_keys", "key_id", "key_secret", "region", "api_base"];

/// Before the name of what a vendor needs beside those: Alibaba's
/// `credentials_extra.workspace_id`.
const EXTRA: &str = "credentials_extra.";

fn is_field(field: &str) -> bool {
    FIELDS.contains(&field) || field.strip_prefix(EXTRA).is_some_and(|name| !name.is_empty())
}

/// Largest key file read.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

// ─── Which file ───────────────────────────────────────────────────────────────

/// The file to read: `wanted` when the operator listed it
/// (`provider_key_files`) or a directory it is in, and with none named the
/// only one listed. Symlinks and `..` are resolved on both sides first. A
/// file that isn't there is refused as one that isn't listed, so an answer
/// never says which files exist.
pub fn allowed_file(listed: &[String], wanted: Option<&str>) -> Result<PathBuf, Refusal> {
    let forbidden = |code, message: String| Refusal { status: StatusCode::FORBIDDEN, code, message };
    if listed.is_empty() {
        return Err(forbidden(
            "key_import_disabled",
            "no file may be imported: list the files or directories that may in provider_key_files \
             (LITEGEN__PROVIDER_KEY_FILES) and restart litegen"
                .into(),
        ));
    }
    let wanted = match (wanted.map(str::trim).filter(|w| !w.is_empty()), listed) {
        (Some(file), _) => file,
        (None, [only]) => only,
        (None, many) => return Err(bad("key_file_required", format!("name the file to import, from: {}", many.join(", ")))),
    };
    let resolved = |path: &str| std::fs::canonicalize(from_home(path)).ok();
    resolved(wanted).filter(|file| listed.iter().filter_map(|l| resolved(l)).any(|l| file.starts_with(l))).ok_or_else(|| {
        forbidden("key_file_not_allowed", format!("'{wanted}' is not a file provider_key_files allows. It allows: {}", listed.join(", ")))
    })
}

/// `path`, with a leading `~/` as the home directory of litegen's user.
fn from_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    }
}

// ─── What it holds ────────────────────────────────────────────────────────────

/// A key file's variables, and what is worth saying about it. No `Debug`: it
/// would print the values.
pub struct KeyFile {
    pub variables: Vec<(String, String)>,
    /// Lines that are neither a variable, a comment nor blank.
    pub unreadable_lines: u32,
    pub warnings: Vec<String>,
}

/// Read `path`: variables as a `.env` file has them, or, from a `.yaml`,
/// `.yml` or `.json` file, its top-level values and its `providers` section
/// (litegen's own config file).
pub fn read(path: &Path) -> Result<KeyFile, Refusal> {
    let unreadable = |why: &str| bad("key_file_unreadable", format!("'{}' {why}", path.display()));
    let meta = std::fs::metadata(path).map_err(|_| unreadable("can't be read"))?;
    if meta.is_dir() {
        return Err(unreadable("is a directory: name a file in it"));
    }
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(unreadable("is not a file of at most 1 MiB"));
    }
    let bytes = std::fs::read(path).map_err(|_| unreadable("can't be read by litegen's user"))?;
    let text = String::from_utf8(bytes).map_err(|_| unreadable("is not a text file"))?;

    let mut file = KeyFile { variables: Vec::new(), unreadable_lines: 0, warnings: others_can_read(path, &meta) };
    // A parser's own error quotes the text it stopped at, so it isn't passed on.
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "json" => file.variables = tree_variables(&serde_json::from_str(&text).map_err(|_| unreadable("is not valid JSON"))?),
        "yaml" | "yml" => file.variables = tree_variables(&serde_yaml::from_str(&text).map_err(|_| unreadable("is not valid YAML"))?),
        _ => {
            for line in dotenvy::from_read_iter(text.as_bytes()) {
                match line {
                    Ok(variable) => file.variables.push(variable),
                    Err(_) => file.unreadable_lines += 1,
                }
            }
        }
    }
    Ok(file)
}

/// The variables of a YAML or JSON document: its top-level values by name. One
/// with a `providers` section is a litegen.yaml, so only that section counts,
/// each field as `providers.<name>.<field>`: the rest is litegen's own.
fn tree_variables(tree: &serde_json::Value) -> Vec<(String, String)> {
    use serde_json::Value;
    let text = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let mut out = Vec::new();
    let Some(providers) = tree["providers"].as_object() else {
        for (name, value) in tree.as_object().into_iter().flatten() {
            out.extend(text(value).map(|text| (name.clone(), text)));
        }
        return out;
    };
    for (provider, fields) in providers {
        let of = |under: &str, fields: &Value| -> Vec<(String, String)> {
            let named = |(field, value): (&String, &Value)| Some((format!("providers.{provider}.{under}{field}"), text(value)?));
            fields.as_object().into_iter().flatten().filter_map(named).collect()
        };
        out.extend(of("", fields));
        out.extend(of(EXTRA, &fields["credentials_extra"]));
    }
    out
}

#[cfg(unix)]
fn others_can_read(path: &Path, meta: &std::fs::Metadata) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 == 0 {
        return Vec::new();
    }
    vec![format!("other users of the server can read '{0}' (mode {mode:o}): chmod 600 '{0}', or delete it once its keys are imported", path.display())]
}

#[cfg(not(unix))]
fn others_can_read(_path: &Path, _meta: &std::fs::Metadata) -> Vec<String> {
    Vec::new()
}

// ─── Whose keys ───────────────────────────────────────────────────────────────

/// What a file holds for one provider. No `Debug`: it would print the keys.
#[derive(Default)]
pub struct Found {
    pub secrets: ProviderSecrets,
    pub api_base: Option<String>,
    pub region: Option<String>,
    /// What else the vendor needs beside the key (`credentials_extra`).
    pub extra: Option<HashMap<String, String>>,
    /// The variables it came from, sorted.
    pub variables: Vec<String>,
    /// Why it isn't enough to call the provider with.
    pub missing: Option<String>,
}

/// A file's variables, sorted by provider.
pub struct Matched {
    pub providers: BTreeMap<String, Found>,
    /// Variables that name a provider without being one litegen knows: the
    /// caller may map them.
    pub unmatched: Vec<String>,
    /// How many others there are.
    pub other_variables: u32,
}

/// Match `variables` to the providers they configure. `mapped` says whose a
/// variable is (`"fal"`, or `"bedrock.key_id"` for a field of its own), over
/// what its name says. A `LITEGEN__PROVIDERS__…` name wins over the vendor's
/// own, as at startup.
pub fn match_providers(variables: &[(String, String)], mapped: &HashMap<String, String>) -> Result<Matched, Refusal> {
    let mut targets: HashMap<&str, (String, String)> = HashMap::new();
    for (variable, target) in mapped {
        if !variables.iter().any(|(name, _)| name == variable) {
            return Err(bad("variable_not_found", format!("the file has no variable '{variable}'")));
        }
        // A mapped value is sent to its vendor as a key: never litegen's own
        // master key, secrets key or database password.
        let name = variable.to_lowercase();
        if name.starts_with("litegen_") && !name.starts_with("litegen__providers__") {
            return Err(bad("variable_not_importable", format!("'{variable}' is a setting of litegen's own, not a provider's key")));
        }
        targets.insert(variable, mapped_target(target)?);
    }

    // Each field takes the variable that ranks highest; of two that rank the
    // same (one name set twice), the later.
    let mut chosen: BTreeMap<(String, String), (usize, &str, &str)> = BTreeMap::new();
    let mut out = Matched { providers: BTreeMap::new(), unmatched: Vec::new(), other_variables: 0 };
    for (name, value) in variables {
        let (rank, target) = match targets.get(name.as_str()) {
            Some(target) => (usize::MAX, Some(target.clone())),
            None => known_target(name),
        };
        let Some(target) = target else {
            if names_a_provider(name) {
                out.unmatched.push(name.clone());
            } else {
                out.other_variables += 1;
            }
            continue;
        };
        if !value.trim().is_empty() && chosen.get(&target).is_none_or(|(best, ..)| rank >= *best) {
            chosen.insert(target, (rank, name, value));
        }
    }
    out.unmatched.sort();
    out.unmatched.dedup();

    let mut references: HashMap<String, &str> = HashMap::new();
    for ((provider, field), (_, variable, value)) in chosen {
        if value.starts_with("os.environ/") {
            references.insert(provider.clone(), variable);
            out.providers.entry(provider).or_default().variables.push(variable.to_string());
            continue;
        }
        let found = out.providers.entry(provider).or_default();
        found.variables.push(variable.to_string());
        let value = value.trim().to_string();
        if let Some(name) = field.strip_prefix(EXTRA) {
            found.extra.get_or_insert_default().insert(name.to_string(), value);
            continue;
        }
        match field.as_str() {
            "api_key" => found.secrets.api_key = Some(value),
            "api_keys" => found.secrets.api_keys = Some(value),
            "key_id" => found.secrets.key_id = Some(value),
            "key_secret" => found.secrets.key_secret = Some(value),
            "region" => found.region = Some(value),
            _ => found.api_base = Some(value),
        }
    }
    // A base URL, a region or a workspace with no key sets nothing up.
    out.providers.retain(|provider, found| !found.secrets.is_empty() || references.contains_key(provider));
    for (provider, found) in &mut out.providers {
        found.variables.sort();
        found.missing = missing(provider, &found.secrets, references.get(provider).copied());
    }
    Ok(out)
}

/// Whether `provider` signs its requests with a key pair, not an API key.
fn takes_a_pair(provider: &str) -> bool {
    crate::proxy::registry::provider_catalog().iter().any(|p| p.name == provider && p.pool_field == "credential_sets")
}

/// Why `secrets` can't call `provider`, or None when they can.
fn missing(provider: &str, secrets: &ProviderSecrets, reference: Option<&str>) -> Option<String> {
    let complete = if takes_a_pair(provider) {
        secrets.key_id.is_some() && secrets.key_secret.is_some()
    } else {
        secrets.api_key.is_some() || secrets.api_keys.is_some()
    };
    if complete {
        return None;
    }
    Some(match (reference, takes_a_pair(provider)) {
        (Some(name), _) => format!("{name} names an environment variable (os.environ/…), not a key"),
        (None, true) if secrets.key_id.is_some() => "the file has its key_id but no key_secret".into(),
        (None, true) => "the file has no key_id for its key_secret".into(),
        (None, false) => format!("{provider} takes an API key, and the file has only a key pair for it"),
    })
}

/// `"<provider>"` or `"<provider>.<field>"` as a provider and a field.
fn mapped_target(target: &str) -> Result<(String, String), Refusal> {
    let (provider, field) = target.split_once('.').unwrap_or((target, "api_key"));
    if !runtime::known_provider(provider) {
        return Err(bad("unknown_provider", format!("litegen has no provider '{provider}'. It has: {}", runtime::all_provider_names().join(", "))));
    }
    if target == provider && takes_a_pair(provider) {
        return Err(bad("unknown_provider_field", format!("{provider} takes a key pair: map one variable to {provider}.key_id and one to {provider}.key_secret")));
    }
    if !is_field(field) {
        return Err(bad("unknown_provider_field", format!("'{field}' is not a field a key file sets. It sets: {}", FIELDS.join(", "))));
    }
    Ok((provider.to_string(), field.to_string()))
}

/// The provider and field a variable's name says it is, with its rank among
/// the names of that field: another tool's name, then the vendor's own as the
/// table orders them, then litegen's.
fn known_target(name: &str) -> (usize, Option<(String, String)>) {
    let path_of = |path: &str| {
        let (provider, field) = path.strip_prefix("providers.")?.split_once('.')?;
        (runtime::known_provider(provider) && is_field(field)).then(|| (provider.to_string(), field.to_string()))
    };
    let ranked = OTHER_NAMES.iter().chain(VENDOR_VARIABLES).enumerate();
    if let Some((rank, (_, path))) = ranked.into_iter().find(|(_, (variable, _))| *variable == name) {
        return (rank, path_of(path));
    }
    let lower = name.to_lowercase();
    let path = lower.strip_prefix("litegen__").map(|rest| rest.replace("__", ".")).unwrap_or(lower);
    (usize::MAX - 1, path_of(&path))
}

/// Whether a word of `name` starts with a provider's name.
fn names_a_provider(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| runtime::all_provider_names().iter().any(|p| word.starts_with(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn matched(pairs: &[(&str, &str)]) -> Matched {
        match_providers(&vars(pairs), &HashMap::new()).unwrap_or_else(|r| panic!("{r:?}"))
    }

    fn api_key(m: &Matched, provider: &str) -> Option<String> {
        m.providers.get(provider).and_then(|f| f.secrets.api_key.clone())
    }

    /// Every variable litegen starts from is taken from a file too.
    #[test]
    fn every_vendor_variable_is_known() {
        for (name, path) in VENDOR_VARIABLES.iter().chain(OTHER_NAMES) {
            let (_, target) = known_target(name);
            let (provider, field) = target.unwrap_or_else(|| panic!("{name} is not known"));
            assert_eq!(format!("providers.{provider}.{field}"), *path);
        }
    }

    #[test]
    fn litegens_name_beats_the_vendors_which_beats_another_tools() {
        let all = [("GEMINI_API_KEY", "other"), ("LITEGEN__PROVIDERS__GOOGLE__API_KEY", "litegen"), ("GOOGLE_API_KEY", "vendor")];
        assert_eq!(api_key(&matched(&all), "google").as_deref(), Some("litegen"));
        assert_eq!(matched(&all).providers["google"].variables, ["LITEGEN__PROVIDERS__GOOGLE__API_KEY"], "only the one used is named");
        assert_eq!(api_key(&matched(&[all[2], all[0]]), "google").as_deref(), Some("vendor"));
        // Of two names of the vendor's, the later in the table, as at startup.
        assert_eq!(api_key(&matched(&[("ARK_API_KEY", "ark"), ("BYTEDANCE_API_KEY", "byte")]), "bytedance").as_deref(), Some("ark"));
    }

    #[test]
    fn a_base_region_or_workspace_alone_sets_nothing_up() {
        let m = matched(&[("OPENAI_API_BASE", "https://x.example"), ("BEDROCK_REGION", "us-east-1"), ("DASHSCOPE_WORKSPACE", "llm-1")]);
        assert!(m.providers.is_empty());
        let m = matched(&[("OPENAI_API_BASE", "https://x.example"), ("OPENAI_API_KEY", "k")]);
        assert_eq!(m.providers["openai"].api_base.as_deref(), Some("https://x.example"));
    }

    /// Kling's old key pair authenticates nothing since 2026-11-03.
    #[test]
    fn a_pair_for_an_api_key_provider_is_not_enough() {
        let m = matched(&[("KLING_ACCESS_KEY", "a"), ("KLING_SECRET_KEY", "b")]);
        assert!(m.providers["kling"].missing.as_deref().unwrap().contains("takes an API key"));
    }

    #[test]
    fn a_name_is_offered_for_mapping_by_whole_words() {
        for name in ["MY_FAL_TOKEN", "openai-key-2", "RUNWAYML_KEY"] {
            assert!(names_a_provider(name), "{name}");
        }
        for name in ["INDIVIDUAL_KEY", "DEFAULT_REGION", "DATABASE_URL"] {
            assert!(!names_a_provider(name), "{name}");
        }
    }
}
