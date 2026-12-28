//! Holds each operation's documentation to its code: a status the code can answer is one the API document gives, so a
//! generated client has a type for it.
//!
//! No test run meets every refusal, so this reads the source instead: the statuses a handler names (`StatusCode::…`), and
//! those that the functions of `src/api` it calls name, however deep. It doesn't see what the layers around the handlers
//! answer (sign-in, limits), which `openapi.rs` adds to the document itself, nor a status worked out from a number.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use utoipa::OpenApi as _;

use crate::engine_boundary_tests::code_of;

/// `(handler, status, why)`: what the reading finds and the handler never sends.
const NEVER_SENT: [(&str, u16, &str); 4] = [
    ("create_model", 200, "save_model answers it to replace_model"),
    ("replace_model", 201, "save_model answers it to create_model"),
    ("login", 400, "password_error answers it where a password is being set"),
    ("block_key", 409, "switch_key refuses only to switch a revoked key on"),
];

struct Function {
    file: String,
    name: String,
    /// The method and the path it serves, for a handler.
    operation: Option<(String, String)>,
    statuses: BTreeSet<u16>,
    calls: BTreeSet<String>,
}

/// The words of `code`, each with the place it starts at.
fn words(code: &[char]) -> Vec<(usize, String)> {
    let mut words: Vec<(usize, String)> = Vec::new();
    let mut inside = false;
    for (at, c) in code.iter().enumerate() {
        let part = c.is_alphanumeric() || *c == '_';
        match words.last_mut() {
            Some((_, word)) if part && inside => word.push(*c),
            _ if part => words.push((at, c.to_string())),
            _ => {}
        }
        inside = part;
    }
    words
}

/// The place of the bracket that closes the one at `open`.
fn closes(code: &[char], open: usize) -> usize {
    let mut depth = 0;
    for (at, c) in code.iter().enumerate().skip(open) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return at;
        }
    }
    code.len()
}

/// The method and the path given in the `utoipa::path(…)` whose bracket is at `open`. `text` is `code` with what its
/// strings hold.
fn operation_of(code: &[char], text: &[char], open: usize) -> (String, String) {
    let mut own = String::new();
    let (mut at, end) = (open + 1, closes(code, open));
    while at < end {
        if matches!(code[at], '(' | '[' | '{') {
            at = closes(code, at);
        } else {
            own.push(text[at]);
        }
        at += 1;
    }
    let part = |found: &dyn Fn(&str) -> bool| own.split(',').map(str::trim).find(|p| found(p)).unwrap_or_default().to_string();
    let path = part(&|p| p.starts_with("path"));
    (part(&|p| ["get", "post", "put", "patch", "delete"].contains(&p)), path.split('"').nth(1).unwrap_or_default().to_string())
}

/// The functions `source` defines, without the tests at its end.
fn functions_of(file: &str, source: &str, by_name: &HashMap<String, u16>) -> Vec<Function> {
    let source = source.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default();
    // The two agree character for character, but for what strings hold.
    let [code, text] = [false, true].map(|strings| code_of(source, strings).chars().collect::<Vec<char>>());
    let words = words(&code);
    let follows = |at: usize, before: &str| code[..at].ends_with(&before.chars().collect::<Vec<_>>());
    let mut operation = None;
    let mut found = Vec::new();
    for (n, pair) in words.windows(2).enumerate() {
        let [(_, word), (at, name)] = pair else { continue };
        let after = at + name.chars().count();
        if word == "utoipa" && name == "path" && code.get(after) == Some(&'(') {
            operation = Some(operation_of(&code, &text, after));
        }
        if word != "fn" {
            continue;
        }
        // To the body, past the generics, the parameters and what it returns.
        let mut open = after;
        while open < code.len() && !matches!(code[open], '{' | ';') {
            open = if matches!(code[open], '(' | '[') { closes(&code, open) } else { open } + 1;
        }
        if code.get(open) != Some(&'{') {
            continue;
        }
        let body = open..closes(&code, open);
        let inside = |k: &usize| body.contains(&words[*k].0);
        let bound: BTreeSet<&str> = (n + 2..words.len())
            .take_while(|k| words[*k].0 < body.end)
            .filter(inside)
            .filter(|k| ["let", "mut"].contains(&words[k - 1].1.as_str()))
            .map(|k| words[k].1.as_str())
            .collect();
        let mut function = Function { file: file.into(), name: name.clone(), operation: operation.take(), statuses: BTreeSet::new(), calls: BTreeSet::new() };
        for k in (n + 2..words.len()).take_while(|k| words[*k].0 < body.end).filter(inside) {
            let (at, word) = &words[k];
            if follows(*at, "StatusCode::") {
                function.statuses.extend(by_name.get(word));
            } else if code.get(at + word.chars().count()) == Some(&'(') && !follows(*at, ".") && words[k - 1].1 != "fn" && !bound.contains(word.as_str()) {
                function.calls.insert(word.clone());
            }
        }
        found.push(function);
    }
    found
}

/// Every status `from` can answer, each with the functions it comes through.
fn answers(all: &[Function], by_name: &HashMap<&str, Vec<usize>>, from: usize) -> BTreeMap<u16, Vec<String>> {
    let mut found = BTreeMap::new();
    let mut seen = BTreeSet::from([from]);
    let mut waiting = VecDeque::from([(from, vec![all[from].name.clone()])]);
    while let Some((at, through)) = waiting.pop_front() {
        for status in &all[at].statuses {
            found.entry(*status).or_insert_with(|| through.clone());
        }
        for name in &all[at].calls {
            // The one in the same file, else the only one there is. Only the
            // router calls a handler, so its name in a call is another's.
            let named = by_name.get(name.as_str()).map_or(&[][..], Vec::as_slice);
            let called = named.iter().find(|&&i| all[i].file == all[at].file).or(match named {
                [only] => Some(only),
                _ => None,
            });
            if let Some(&called) = called.filter(|&&called| seen.insert(called)) {
                waiting.push_back((called, through.iter().chain([name]).cloned().collect()));
            }
        }
    }
    found
}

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

/// The functions of `src/api`, its tests left out.
fn functions_of_the_api() -> Vec<Function> {
    let api = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/api");
    let statuses: HashMap<String, u16> =
        (100..600).filter_map(|n| Some((StatusCode::from_u16(n).ok()?.canonical_reason()?.to_uppercase().replace([' ', '-'], "_"), n))).collect();
    let mut paths = Vec::new();
    sources(&api, &mut paths);
    paths.sort();
    let named = paths.iter().map(|p| (p.strip_prefix(&api).unwrap().to_string_lossy().replace('\\', "/"), p));
    named.filter(|(name, _)| !name.contains("tests")).flat_map(|(name, p)| functions_of(&name, &std::fs::read_to_string(p).unwrap(), &statuses)).collect()
}

#[test]
fn a_status_a_handler_answers_is_in_its_documentation() {
    let all = functions_of_the_api();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, function) in all.iter().enumerate().filter(|(_, f)| f.operation.is_none()) {
        by_name.entry(&function.name).or_default().push(i);
    }
    let document = serde_json::to_value(super::openapi::ApiDoc::openapi()).unwrap();
    let mut undocumented = Vec::new();
    let mut read = 0;
    for (i, handler) in all.iter().enumerate() {
        let Some((method, path)) = &handler.operation else { continue };
        let Some(documented) = document["paths"][path][method]["responses"].as_object() else {
            undocumented.push(format!("src/api/{}: {} serves {method} {path}, which the document doesn't have", handler.file, handler.name));
            continue;
        };
        read += 1;
        for (status, through) in answers(&all, &by_name, i) {
            // A fault of litegen's own is everywhere the same.
            let known = status == 500 || documented.contains_key(&status.to_string());
            if !known && !NEVER_SENT.iter().any(|(name, never, _)| *name == handler.name && *never == status) {
                undocumented.push(format!("src/api/{}: {method} {path} can answer {status} ({})", handler.file, through.join(" > ")));
            }
        }
    }
    assert!(read > 100, "only {read} handlers read: the source isn't written the way this reads it");
    assert!(undocumented.is_empty(), "answers their documentation leaves out:\n{}", undocumented.join("\n"));
}

#[test]
fn the_reader_follows_a_refusal_through_the_functions_that_make_it() {
    let source = r#"
        /// GET /v1/things — StatusCode::GONE, in a comment.
        #[utoipa::path(get, path = "/v1/things/{id}", responses((status = 200, description = "A thing, post, StatusCode::CREATED")))]
        pub async fn get_thing(id: [u8; 2]) -> Result<(), Response> {
            let refused = || error(StatusCode::CONFLICT, "text { with a bracket");
            state.db.missing(id);
            may_read(&id).then(refused)
        }
        fn may_read(id: &str) -> Response { missing() }
        fn missing() -> Response { (StatusCode::NOT_FOUND, "not (here").into_response() }
        fn refused() -> Response { (StatusCode::FOUND, "elsewhere").into_response() }
    "#;
    let statuses =
        HashMap::from([("CONFLICT", 409), ("NOT_FOUND", 404), ("FOUND", 302), ("CREATED", 201), ("GONE", 410)].map(|(name, n)| (name.to_string(), n)));
    let all = functions_of("things.rs", source, &statuses);
    assert_eq!(all[0].operation, Some(("get".to_string(), "/v1/things/{id}".to_string())));
    let by_name = all.iter().enumerate().map(|(i, f)| (f.name.as_str(), vec![i])).collect();
    let found = answers(&all, &by_name, 0);
    // Its own closure `refused`, not the function of that name.
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), [404, 409]);
    assert_eq!(found[&404], ["get_thing", "may_read", "missing"]);
}
