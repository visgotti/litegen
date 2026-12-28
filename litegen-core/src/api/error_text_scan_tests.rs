//! SEC-DBERR's guard: no 500 an API or MCP handler sends carries an error's
//! own text, and no failure record a tenant reads (the request log) keeps
//! it. A database error names tables, columns and constraints, can echo
//! the caller's input, and a panic's text names code; the server log has
//! them, the caller gets a fixed message. A source scan in the style of
//! `engine_boundary_tests.rs`: it catches the shapes people write by hand,
//! and names the file and line.

use std::path::{Path, PathBuf};

use crate::engine_boundary_tests::code_of;

/// An error's own text.
const TEXT: &str = "&e.to_string()";

/// Shapes that put it in a 500 body, and shapes that keep it in a record a
/// tenant reads (a failed request's log row and error artifact, `/v1/logs`):
/// handlers review #7. A router error's text can be a panic's;
/// `ProxyError::logged_message` is what such a record keeps. `error:
/// &e.to_string()` is how the four failed generation rows were written before.
const SHAPES: [&str; 4] = ["error_response(&e.to_string(),500", "error_page(&e.to_string()", "error:&e.to_string()", "error:Some(&e.to_string()"];

/// The lines of `source`, counted from 1, that send an error's own text or
/// keep it: in one of the [`SHAPES`], or in one call with a 500. A call may
/// lie over many lines, so its white space doesn't count.
fn own_texts(source: &str) -> Vec<usize> {
    // The code without white space, and the line each byte of it stands in.
    let (mut code, mut line_of) = (String::new(), Vec::new());
    for (i, line) in code_of(source, false).lines().enumerate() {
        let words: String = line.split_whitespace().collect();
        line_of.extend(std::iter::repeat_n(i + 1, words.len()));
        code.push_str(&words);
    }
    let shaped = SHAPES.iter().flat_map(|shape| code.match_indices(shape));
    let sent = code.match_indices("INTERNAL_SERVER_ERROR").filter(|(at, _)| call_around(&code, *at).contains(TEXT));
    let mut lines: Vec<usize> = shaped.chain(sent).map(|(at, _)| line_of[at]).collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// The outermost call, or tuple, of the statement in which `at` stands: from its bracket to the one that closes that.
fn call_around(code: &str, at: usize) -> &str {
    let (bytes, mut open, mut depth) = (code.as_bytes(), None, 0);
    for i in (0..at).rev() {
        match bytes[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' if depth > 0 => depth -= 1,
            b'(' | b'[' => open = Some(i),
            b'{' => break,
            b';' if depth == 0 => break,
            _ => {}
        }
    }
    let Some(open) = open else { return "" };
    let mut depth = 0;
    for i in open..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &code[open..i];
        }
    }
    &code[open..]
}

#[test]
fn an_errors_text_is_found_in_any_layout() {
    for (source, line) in [
        ("fn f() { error(StatusCode::INTERNAL_SERVER_ERROR, \"internal_error\", &e.to_string()) }", 1),
        ("fn f() {\n    error(\n        StatusCode::INTERNAL_SERVER_ERROR,\n        \"internal_error\",\n        &e.to_string(),\n    )\n}", 3),
        ("fn f() {\n    (\n        StatusCode::INTERNAL_SERVER_ERROR,\n        Json(said(&e.to_string())),\n    )\n        .into_response()\n}", 3),
        ("error_response(\n    &e.to_string(),\n    500,\n)", 1),
        ("error_page(\n    &e.to_string(),\n)", 1),
        ("Failed {\n    id,\n    error: &e.to_string(),\n}", 3),
        ("Failed {\n    id,\n    error: Some(\n        &e.to_string(),\n    ),\n}", 3),
    ] {
        assert_eq!(own_texts(source), [line], "{source}");
    }
    // The log has it, the caller a fixed text. And what a comment or a text says is nobody's code.
    let fine = "fn f() {\n    warn(&e.to_string());\n    error(StatusCode::INTERNAL_SERVER_ERROR, \"internal_error\", \"error: &e.to_string()\")\n    // error: &e.to_string()\n}";
    assert_eq!(own_texts(fine), [0usize; 0]);
}

/// Sites another area of the 2026-11-11 review fixes. Each must still be
/// there: once it's fixed, take it off this list.
const PENDING: &[(&str, &str)] = &[];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every handler takes its input through `api::extract`, which refuses
/// what it can't read in the API's error shape; axum's own extractors do it in
/// plain text. One wrapped in a `Result` is a handler that answers for itself
/// (OAuth's endpoints have a shape of their own).
#[test]
fn no_handler_takes_its_input_through_axums_own_extractors() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src.join("api"), &mut files);
    rust_files(&src.join("mcp"), &mut files);
    let bare = ["Json", "Path", "Query"].map(|kind| ["", "axum::", "axum::extract::"].map(|from| format!(": {from}{kind}<")));
    let mut found = Vec::new();
    for file in files {
        let rel = file.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
        if rel.ends_with("tests.rs") || rel.contains("/tests/") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default();
        let taken = code.lines().enumerate().filter(|(_, line)| bare.iter().flatten().any(|taken| line.contains(taken.as_str())));
        found.extend(taken.map(|(i, line)| format!("src/{rel}:{}: {}", i + 1, line.trim())));
    }
    assert!(found.is_empty(), "take these through ApiJson, ApiPath or ApiQuery (api/extract.rs):\n{}", found.join("\n"));
}

#[test]
fn no_handler_sends_an_errors_text_with_a_500() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src.join("api"), &mut files);
    rust_files(&src.join("mcp"), &mut files);
    files.sort();
    let mut found = Vec::new();
    let mut pending_seen = vec![false; PENDING.len()];
    for file in files {
        let rel = file.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
        if rel == "api/error_text_scan_tests.rs" {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for at in own_texts(&text) {
            let line = lines[at - 1].trim();
            match PENDING.iter().position(|(f, l)| *f == rel && line == *l) {
                Some(p) => pending_seen[p] = true,
                None => found.push(format!("src/{rel}:{at}: {line}")),
            }
        }
    }
    assert!(
        found.is_empty(),
        "500s that send an error's own text, or failure records that keep it (log it, answer or keep a fixed message):\n{}",
        found.join("\n")
    );
    for (seen, (file, line)) in pending_seen.iter().zip(PENDING) {
        assert!(seen, "src/{file} no longer has `{line}`: take it off PENDING");
    }
}

/// Errors are built in `errors.rs`, so they all have the same shape and their
/// codes are arguments, which the test of `docs/errors.md` reads. The
/// validator's and a hook's have fields of their own, and one builder each.
#[test]
fn no_error_body_is_written_out_by_hand() {
    const BUILDERS: [&str; 3] = ["api/errors.rs", "api/middleware/validator.rs", "hooks/layer.rs"];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    for part in ["api", "mcp", "management", "hooks"] {
        rust_files(&src.join(part), &mut files);
    }
    files.sort();
    let mut found = Vec::new();
    for file in files {
        let rel = file.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
        if rel.contains("tests") || BUILDERS.contains(&rel.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let shipped = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default();
        for (i, line) in shipped.lines().enumerate() {
            let code: String = line.chars().filter(|c| !c.is_whitespace()).collect();
            if code.contains("\"error\":{") && !code.starts_with("//") {
                found.push(format!("src/{rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "error bodies written out by hand (crate::api::errors builds them):\n{}", found.join("\n"));
}
