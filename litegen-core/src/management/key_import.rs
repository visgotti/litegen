//! Provider keys read from a file on the server's disk, for
//! `POST /v1/admin/providers/import-keys` (docs/provider-config.md, "Importing
//! keys from a file"): which files may be read, and what in one is a
//! provider's key. Nothing here quotes a value: a refusal, a count and a name
//! are all that leaves the file, besides the keys on their way to be encrypted.

use std::collections::{BTreeMap, BTreeSet, HashMap};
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
    resolved(wanted)
        .filter(|file| listed.iter().filter_map(|l| resolved(l)).any(|l| file.starts_with(l)))
        .ok_or_else(|| forbidden("key_file_not_allowed", format!("'{wanted}' is not a file provider_key_files allows. It allows: {}", listed.join(", "))))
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
    /// Lines that hold something and can't be read as a variable.
    pub unreadable_lines: u32,
    pub warnings: Vec<String>,
}

/// How many of the lines that can't be read are named: enough to see what is
/// wrong with a file.
const MAX_FAULTS_NAMED: usize = 5;

/// Read `path`: variables as a `.env` file has them, or, from a file in one
/// of the formats litegen's own config file may have (`.yaml`, `.toml`,
/// `.json`…), its top-level values, or its `providers` section.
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
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    match crate::config::settings_in(extension, &text) {
        Some(settings) => file.variables = tree_variables(&settings.map_err(|format| unreadable(&format!("is not valid {format}")))?),
        // What it holds goes to a vendor, so a `$NAME` in it stands for
        // another of its lines, never for a variable litegen runs with.
        None => {
            let (variables, faults) = crate::config::dot_env_settings(&text, |_| None);
            // Others are counted, and not named (`other_variables`).
            let ours = |name: &str| known_target(name).1.is_some() || names_a_provider(name);
            let unread = faults.iter().filter(|fault| fault.name.is_some_and(ours)).map(|fault| format!("not read: {fault}"));
            file.warnings.extend(unread.take(MAX_FAULTS_NAMED));
            file.unreadable_lines = faults.len() as u32;
            file.variables = variables;
        }
    }
    Ok(file)
}

/// The variables of a config file: its top-level values by name. One with a
/// `providers` section is litegen's own, so only that section counts, each
/// field as `providers.<name>.<field>`: the rest is litegen's own settings.
fn tree_variables(tree: &config::Map<String, config::Value>) -> Vec<(String, String)> {
    use config::ValueKind;
    let text = |v: &config::Value| match &v.kind {
        ValueKind::Nil | ValueKind::Boolean(_) | ValueKind::Table(_) | ValueKind::Array(_) => None,
        _ => v.clone().into_string().ok(),
    };
    let table = |v: &config::Value| match &v.kind {
        ValueKind::Table(entries) => Some(entries.clone()),
        _ => None,
    };
    // INI writes a section's whole path as its name: `[providers.openai]`.
    let spelled_out = tree.iter().filter_map(|(name, v)| Some((name.strip_prefix("providers.")?.to_string(), table(v)?)));
    let mut sections: Vec<(String, _)> = spelled_out.collect();
    let providers = tree.get("providers").and_then(table);
    sections.extend(providers.iter().flatten().filter_map(|(name, v)| Some((name.clone(), table(v)?))));
    let mut out = Vec::new();
    if sections.is_empty() && providers.is_none() {
        out.extend(tree.iter().filter_map(|(name, v)| Some((name.clone(), text(v)?))));
    }
    for (section, fields) in &sections {
        let extra = fields.get("credentials_extra").and_then(table).unwrap_or_default();
        out.extend(fields.iter().filter_map(|(field, v)| Some((format!("providers.{section}.{field}"), text(v)?))));
        out.extend(extra.iter().filter_map(|(name, v)| Some((format!("providers.{section}.{EXTRA}{name}"), text(v)?))));
    }
    // A table has no order of its own.
    out.sort();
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
    /// Those of which the first of two different values was taken, in words for
    /// whoever imports them.
    pub warnings: Vec<String>,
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
        // A mapped value is sent to its vendor as a key.
        if is_litegens_own(variable) {
            return Err(bad("variable_not_importable", format!("'{variable}' is a setting of litegen's own, not a provider's key")));
        }
        targets.insert(variable, mapped_target(target)?);
    }

    // Each field takes the variable that ranks highest; of two that rank the
    // same (one name set twice), the first, as at startup.
    let mut chosen: BTreeMap<(String, String), (usize, &str, &str)> = BTreeMap::new();
    let mut set_twice = BTreeSet::new();
    let mut out = Matched { providers: BTreeMap::new(), unmatched: Vec::new(), other_variables: 0, warnings: Vec::new() };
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
        if value.trim().is_empty() {
            continue;
        }
        match chosen.get(&target) {
            Some((best, taken, first)) if rank <= *best => {
                if *taken == name && *first != value {
                    set_twice.insert(name.as_str());
                }
            }
            _ => {
                chosen.insert(target, (rank, name, value));
            }
        }
    }
    let used = |name: &&str| chosen.values().any(|(_, taken, _)| taken == name);
    out.warnings.extend(set_twice.into_iter().filter(used).map(|name| format!("{name} stands there more than once: the first one counts")));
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

/// Whether `name` is a setting of litegen's own, its master key, its secrets
/// key and its database's password among them: as a variable names one
/// (`LITEGEN__MASTER_KEY`, `LITEGEN_DATABASE_URL`), or as its config file does
/// (`master_key`), whatever file it stands in. A provider's settings are not.
fn is_litegens_own(name: &str) -> bool {
    let name = name.to_lowercase();
    let first = |path: &str, separator| path.split(separator).next().unwrap_or_default().to_string();
    match name.strip_prefix("litegen__") {
        Some(path) => first(path, "__") != "providers",
        None => {
            let setting = first(&name, ".");
            name.starts_with("litegen_") || (setting != "providers" && crate::config::setting_names().contains(&setting.as_str()))
        }
    }
}

/// Whether `provider` signs its requests with a key pair, not an API key.
fn takes_a_pair(provider: &str) -> bool {
    crate::proxy::registry::provider_catalog().iter().any(|p| p.name == provider && p.pool_field == "credential_sets")
}

/// Why `secrets` can't call `provider`, or None when they can.
fn missing(provider: &str, secrets: &ProviderSecrets, reference: Option<&str>) -> Option<String> {
    let complete =
        if takes_a_pair(provider) { secrets.key_id.is_some() && secrets.key_secret.is_some() } else { secrets.api_key.is_some() || secrets.api_keys.is_some() };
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
        return Err(bad(
            "unknown_provider_field",
            format!("{provider} takes a key pair: map one variable to {provider}.key_id and one to {provider}.key_secret"),
        ));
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

    /// A provider's section reads the same from every format litegen's config
    /// file may have, what stands beside its key included.
    #[test]
    fn a_providers_section_is_read_from_every_format() {
        let wanted = vars(&[("providers.alibaba.api_key", "k-1"), ("providers.alibaba.credentials_extra.workspace_id", "llm-1")]);
        for (extension, text) in [
            ("yaml", "master_key: own\nproviders:\n  alibaba:\n    enabled: true\n    api_key: k-1\n    credentials_extra: { workspace_id: llm-1 }\n"),
            ("json", r#"{ "master_key": "own", "providers": { "alibaba": { "api_key": "k-1", "credentials_extra": { "workspace_id": "llm-1" } } } }"#),
            ("toml", "master_key = \"own\"\n[providers.alibaba]\napi_key = \"k-1\"\n[providers.alibaba.credentials_extra]\nworkspace_id = \"llm-1\"\n"),
            ("ini", "master_key = own\n[providers.alibaba]\napi_key = k-1\n[providers.alibaba.credentials_extra]\nworkspace_id = llm-1\n"),
            ("JSON5", "{ master_key: 'own', providers: { alibaba: { api_key: 'k-1', credentials_extra: { workspace_id: 'llm-1' } } } }"),
            ("ron", r#"{ "master_key": "own", "providers": { "alibaba": { "api_key": "k-1", "credentials_extra": { "workspace_id": "llm-1" } } } }"#),
        ] {
            let settings = crate::config::settings_in(extension, text).expect(extension).unwrap_or_else(|format| panic!("not {format}"));
            assert_eq!(tree_variables(&settings), wanted, "{extension}");
        }
        assert!(crate::config::settings_in("env", "A=1").is_none() && crate::config::settings_in("", "A=1").is_none());
        assert_eq!(crate::config::settings_in("yaml", "a: [").unwrap().unwrap_err(), "YAML");
    }

    #[test]
    fn litegens_own_settings_go_by_every_name_they_have() {
        for own in [
            "LITEGEN__MASTER_KEY",
            "litegen__auth__allow_password",
            "LITEGEN_DATABASE_URL",
            "master_key",
            "Master_Key",
            "SECRETS_KEY",
            "database_url",
            "server.host",
        ] {
            assert!(is_litegens_own(own), "{own}");
        }
        for other in ["LITEGEN__PROVIDERS__FAL__API_KEY", "providers.fal.api_key", "MY_FAL_TOKEN", "master_key_2", "IMAGES"] {
            assert!(!is_litegens_own(other), "{other}");
        }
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

    /// Of two lines for one variable litegen starts from the first, so a file
    /// that is imported gives the same key. It gave the last.
    #[test]
    fn of_one_name_set_twice_the_first_counts_as_at_startup() {
        assert_eq!(api_key(&matched(&[("OPENAI_API_KEY", "sk-first"), ("OPENAI_API_KEY", "sk-second")]), "openai").as_deref(), Some("sk-first"));
        assert_eq!(
            api_key(&matched(&[("OPENAI_API_KEY", " "), ("OPENAI_API_KEY", "sk-second")]), "openai").as_deref(),
            Some("sk-second"),
            "a blank one is none"
        );
    }
}
