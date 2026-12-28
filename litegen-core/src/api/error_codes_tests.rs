//! Holds `docs/errors.md` to the source: a code litegen sends is on the page, with the status it is sent with, and a code on the
//! page is sent.
//!
//! No test run meets every refusal, so this reads the source instead. A code reaches an answer in one of four ways:
//! - as an argument, where the function's parameter is named `code` (`errors::error`, `ValidationError::new`, a method of
//!   the same file, …);
//! - in a field, `code: "…"`;
//! - in JSON, `"code": "…"`;
//! - from a function named `code`, which says what an error's code is.
//!
//! A code sent in another way is not seen here, so send a new one in one of these.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use regex::Regex;

/// What the page says. Codes stand in the first column of its tables, and OAuth's own in the text after them.
const PAGE: &str = include_str!("../../../docs/errors.md");
const OAUTH_OWN: &str = "An app that signs in gets OAuth's own codes";

/// Folders and files of `src/` that send nobody an answer: the 3D library, and the stand-ins for a vendor.
const SILENT: [&str; 5] = ["mesh/", "providers/image/", "providers/video/", "providers/auth/", "bin/"];

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// The text of `source` that ships: without comments, and without the tests at its end.
fn shipped(source: &str) -> String {
    let tests = Regex::new(r"(?m)^#\[cfg\(test\)\]\n(?:#\[[^\n]*\]\n)*(?:pub(?:\([a-z]+\))? )?mod \w+ \{").unwrap();
    let source = tests.find(source).map_or(source, |m| &source[..m.start()]);
    Regex::new(r"(?m)^\s*//.*$").unwrap().replace_all(source, "").into_owned()
}

/// What stands between the bracket at `open` and the one that closes it, split at its own commas.
fn arguments(text: &str, open: usize) -> Vec<&str> {
    let (bytes, mut depth, mut from, mut at, mut out) = (text.as_bytes(), 0usize, open + 1, open, Vec::new());
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let hashes = text[..at].len() - text[..at].trim_end_matches('#').len();
                if text[..at - hashes].ends_with('r') {
                    let end = format!("\"{}", "#".repeat(hashes));
                    at += 1 + text[at + 1..].find(&end).map_or(0, |i| i + hashes);
                } else {
                    at += 1;
                    while at < bytes.len() && bytes[at] != b'"' {
                        at += if bytes[at] == b'\\' { 2 } else { 1 };
                    }
                }
            }
            // A character, not a lifetime.
            b'\'' if bytes.get(at + 2) == Some(&b'\'') => at += 2,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    out.push(&text[from..at]);
                    return out;
                }
            }
            b',' if depth == 1 => {
                out.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    out
}

/// The files that can send an answer, by name, and what of them ships.
fn senders() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut paths = Vec::new();
    sources(&src, &mut paths);
    let files: Vec<(String, String)> = paths
        .iter()
        .map(|p| (p.strip_prefix(&src).unwrap().to_str().unwrap().replace('\\', "/"), p))
        .filter(|(name, _)| !SILENT.iter().any(|s| name.starts_with(s)) && !name.contains("tests"))
        .map(|(name, p)| (name, shipped(&std::fs::read_to_string(p).unwrap())))
        .collect();
    assert!(files.len() > 100, "the source is not where this looks for it");
    files
}

/// Each code the source sends, and one file that does.
fn codes_sent() -> BTreeMap<String, String> {
    let files = senders();
    let word = Regex::new(r#""([a-z][a-z0-9]*(?:_[a-z0-9]+)*)""#).unwrap();
    let function = Regex::new(r"(?m)^( *)(pub(?:\([^)]*\))? )?(?:const )?(?:async )?fn (\w+)(?:<[^(]*>)?\(").unwrap();
    let closure = Regex::new(r"let (\w+)\s*=\s*(?:move )?\|([^|]*)\|").unwrap();
    let implements = Regex::new(r"(?m)^impl(?:<[^>]*>)? (?:[\w:]+(?:<[^>]*>)? for )?(\w+)").unwrap();
    // Where a function takes its code: `(file it can be called in, if only that one; what it is called as) -> place`.
    let mut takes: HashMap<(Option<&str>, String), usize> = HashMap::new();
    let place =
        |parameters: &[&str]| parameters.iter().filter(|p| !p.trim().ends_with("self")).position(|p| p.trim().starts_with("code:") || p.trim() == "code");
    for (file, text) in &files {
        for f in function.captures_iter(text) {
            let Some(at) = place(&arguments(text, f.get(0).unwrap().end() - 1)) else { continue };
            let name = f[3].to_string();
            if f[1].is_empty() {
                takes.insert((f.get(2).is_none().then_some(file.as_str()), name), at);
            } else if let Some(of) = implements.captures_iter(&text[..f.get(0).unwrap().start()]).last() {
                takes.insert((None, format!("{}::{name}", &of[1])), at);
                takes.insert((Some(file), format!("Self::{name}")), at);
            }
        }
        for c in closure.captures_iter(text) {
            if let Some(at) = place(&c[2].split(',').collect::<Vec<_>>()) {
                takes.insert((Some(file), c[1].to_string()), at);
            }
        }
    }

    // `use errors::{error as err}`: the same function by another name.
    let renamed = Regex::new(r"\b(\w+) as (\w+)\b").unwrap();
    for (_, text) in &files {
        for r in renamed.captures_iter(text) {
            if let Some(at) = takes.get(&(None, r[1].to_string())).copied() {
                takes.insert((None, r[2].to_string()), at);
            }
        }
    }

    let call = Regex::new(r"((?:\w+::)*\w+)\(").unwrap();
    let written = Regex::new(r#"(?:"code"|\bcode):\s*"([a-z][a-z0-9_]*)""#).unwrap();
    let names_it = Regex::new(r"\bfn code\([^)]*\)[^{]*(\{)").unwrap();
    let mut sent = BTreeMap::new();
    let mut note = |code: &str, file: &str| {
        sent.entry(code.to_string()).or_insert_with(|| file.to_string());
    };
    for (file, text) in &files {
        for c in call.captures_iter(text) {
            let (whole, before) = (c.get(1).unwrap(), &text[..c.get(1).unwrap().start()]);
            if before.ends_with("fn ") {
                continue;
            }
            let path: Vec<&str> = whole.as_str().split("::").collect();
            let name = path[path.len() - 1];
            // `Type::new(…)` as itself; `errors::error(…)`, a function of a module, by its last word.
            let of_type = path.len() > 1 && path[path.len() - 2].starts_with(char::is_uppercase);
            // `back.error(…)`: a method, looked up among those of its own file.
            let called = match () {
                () if before.ends_with('.') => format!("Self::{name}"),
                () if of_type => path[path.len() - 2..].join("::"),
                () => name.to_string(),
            };
            let Some(at) = takes.get(&(Some(file.as_str()), called.clone())).or_else(|| takes.get(&(None, called))) else { continue };
            if let Some(argument) = arguments(text, c.get(0).unwrap().end() - 1).get(*at) {
                word.captures_iter(argument).for_each(|w| note(&w[1], file));
            }
        }
        written.captures_iter(text).for_each(|w| note(&w[1], file));
        for f in names_it.captures_iter(text) {
            for part in arguments(text, f.get(1).unwrap().start()) {
                word.captures_iter(part).for_each(|w| note(&w[1], file));
            }
        }
    }
    sent
}

/// Each code the page lists.
fn codes_listed() -> BTreeSet<String> {
    let code = Regex::new(r"`([a-z][a-z0-9_]*)`").unwrap();
    let (tables, oauth) = PAGE.split_once(OAUTH_OWN).expect("the page ends with OAuth's own codes");
    let first_cells = tables.lines().filter(|l| l.starts_with("| `")).map(|l| l.split(" | ").next().unwrap());
    first_cells.chain([oauth]).flat_map(|text| code.captures_iter(text).map(|c| c[1].to_string()).collect::<Vec<_>>()).collect()
}

#[test]
fn every_code_sent_is_on_the_page_and_every_code_on_the_page_is_sent() {
    let (sent, listed) = (codes_sent(), codes_listed());
    let missing: Vec<String> = sent.iter().filter(|(code, _)| !listed.contains(*code)).map(|(code, file)| format!("{code} ({file})")).collect();
    assert!(missing.is_empty(), "docs/errors.md does not say what these codes mean: {missing:#?}");
    let gone: Vec<&String> = listed.iter().filter(|code| !sent.contains_key(*code)).collect();
    assert!(gone.is_empty(), "docs/errors.md lists codes that nothing sends: {gone:#?}");
}

/// The statuses the page gives each code: the ones in its row, or, where a row has one for each of its codes, its own.
fn statuses_listed() -> BTreeMap<String, BTreeSet<u16>> {
    let (code, number) = (Regex::new(r"`([a-z][a-z0-9_]*)`").unwrap(), Regex::new(r"\b[45]\d\d\b").unwrap());
    let numbers = |text: &str| number.find_iter(text).map(|n| n.as_str().parse().unwrap()).collect::<Vec<u16>>();
    let mut out: BTreeMap<String, BTreeSet<u16>> = BTreeMap::new();
    for row in PAGE.lines().filter(|l| l.starts_with("| `")) {
        let (first, rest) = row.split_once(" | ").unwrap();
        let (cell, meaning) = rest.split_once(" | ").unwrap_or(("", rest));
        let (codes, statuses) = (code.captures_iter(first).map(|c| c[1].to_string()).collect::<Vec<_>>(), numbers(cell));
        for (at, code) in codes.iter().enumerate() {
            let own = if statuses.len() == codes.len() { &statuses[at..=at] } else { &statuses[..] };
            out.entry(code.clone()).or_default().extend(own.iter().copied().chain(numbers(meaning)));
        }
    }
    out
}

/// Where a status stands beside the code, as in `error(StatusCode::NOT_FOUND, "key_not_found", …)`, and where a type says them in
/// two functions.
#[test]
fn every_code_is_sent_with_a_status_the_page_gives_it() {
    use crate::api::middleware::body::{BodyError, UnreadableBody};
    use crate::providers::Made;
    use crate::proxy::router::{LeftAlone, ProxyError, VendorError};
    use crate::proxy::{image_edit::EditError, model3d_source::SourceError};
    let numbers: HashMap<String, u16> =
        (400..600).filter_map(|n| Some((axum::http::StatusCode::from_u16(n).ok()?.canonical_reason()?.to_uppercase().replace([' ', '-'], "_"), n))).collect();
    let beside = Regex::new(r#"StatusCode::([A-Z_]+),\s*(?:Json\()?(?:[\w:]+::)?(?:err_body\()?\s*"([a-z][a-z0-9_]*)""#).unwrap();
    let mut sent: Vec<(String, u16, String)> = Vec::new();
    for (file, text) in senders() {
        sent.extend(beside.captures_iter(&text).map(|c| (c[2].to_string(), numbers[&c[1]], file.clone())));
    }
    assert!(sent.len() > 200, "a status beside a code is written another way now: {}", sent.len());

    let said = String::new;
    let vendor = |status| VendorError { status: Some(status), code: None, message: said() };
    let skipped = |why| ProxyError::CoolingDown { model: said(), retry_after_secs: 1, skipped: said(), why };
    let rejected = |status| ProxyError::VendorRejected {
        model: said(),
        provider: said(),
        vendor: vendor(status),
        vendor_job_id: None,
        made: Made::Nothing,
        account: None,
    };
    let failed = |status| ProxyError::VendorFailed {
        model: said(),
        provider: said(),
        vendor: vendor(status),
        vendor_job_id: None,
        retryable: true,
        made: Made::Nothing,
        account: None,
        retry_after_secs: None,
    };
    let provider = |retryable| ProxyError::ProviderError { provider: said(), error: said(), retryable, made: Made::Nothing };
    let proxy = [
        ProxyError::ModelNotFound { model: said() },
        ProxyError::not_configured(""),
        ProxyError::AllDeploymentsFailed { model: said(), last_error: None },
        skipped(LeftAlone::Failing),
        skipped(LeftAlone::AtTheirLimits),
        skipped(LeftAlone::Uncounted),
        skipped(LeftAlone::NoRoom),
        skipped(LeftAlone::Unreadable),
        skipped(LeftAlone::HookFailed),
        ProxyError::Refused { model: said(), provider: said(), message: said() },
        provider(true),
        provider(false),
        rejected(400),
        rejected(401),
        failed(500),
        failed(429),
        ProxyError::VendorTimeout { model: said(), provider: said(), vendor_job_id: None },
        ProxyError::NotFound(said()),
        ProxyError::Internal(said()),
    ];
    sent.extend(proxy.iter().map(|e| (e.code().to_string(), e.status_code(), "ProxyError".to_string())));
    let sources = [
        SourceError::NotFound(said()),
        SourceError::NotReady(said()),
        SourceError::FormatUnsupported(said()),
        SourceError::TooLarge { bytes: 2, max: 1 },
        SourceError::TooMuchNamed { most: 1 },
        SourceError::TooManyFaces { faces: 2, max: 1 },
        SourceError::NotRigged,
        SourceError::NotTextured,
        SourceError::Fetch(said()),
        SourceError::Unavailable(said()),
        SourceError::Busy,
    ];
    sent.extend(sources.iter().map(|e| (e.code().to_string(), e.status(), "SourceError".to_string())));
    let edits = [
        EditError::ImageUnreadable(said()),
        EditError::ImageTooLarge(said()),
        EditError::MaskSizeMismatch { init: (1, 1), mask: (2, 2) },
        EditError::MaskAmbiguous,
        EditError::RegionOutOfBounds { region: crate::types::Region { x: 0, y: 0, w: 1, h: 1 }, init: (1, 1) },
        EditError::RegionTooSmall(said()),
    ];
    sent.extend(edits.iter().map(|e| (e.code().to_string(), e.status(), "EditError".to_string())));
    let bodies = [BodyError::TooLarge { limit: 1 }, BodyError::TimedOut(std::time::Duration::from_secs(1)), BodyError::Busy, BodyError::Unreadable(said())];
    sent.extend(bodies.iter().map(|e| (e.code().to_string(), e.status().as_u16(), "BodyError".to_string())));
    let unreadable =
        [UnreadableBody::NotJson(said()), UnreadableBody::NotMultipart(said()), UnreadableBody::TooManyValues, UnreadableBody::Nul { field: said() }];
    sent.extend(unreadable.iter().map(|e| (e.code().to_string(), e.status().as_u16(), "UnreadableBody".to_string())));

    let (listed, oauth) = (statuses_listed(), PAGE.split_once(OAUTH_OWN).unwrap().1);
    let wrong: BTreeSet<String> = sent
        .iter()
        .filter(|(code, status, _)| !listed.get(code).is_some_and(|page| page.contains(status)) && !oauth.contains(&format!("`{code}`")))
        .map(|(code, status, from)| format!("{code}: {status} ({from}), and the page says {:?}", listed.get(code)))
        .collect();
    assert!(wrong.is_empty(), "docs/errors.md gives these codes another status: {wrong:#?}");
}

#[test]
fn the_reader_finds_a_code_however_it_is_sent() {
    let sent = codes_sent();
    // An argument, a field of a refusal, JSON written out, and a function named `code`.
    for code in ["model_not_found", "source_not_chainable", "vendor_timeout", "body_too_large"] {
        assert!(sent.contains_key(code), "{code} is sent, and was not found");
    }
}
