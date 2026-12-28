//! A deliberate change detector (the spec's section 7.3). The core copies
//! items of litegen's HTTP converter (its documented parameters, UNITLESS,
//! convert_bytes, parse_query) and its media-type table (store/mod.rs, model3d_content_type),
//! which live outside `mesh/` where no exhaustive match can see them change.
//! When any of them changes, this fails, so the copy is re-checked rather
//! than left to drift.

use std::path::Path;

/// FNV-1a 64 of what the watched items say ([`said`]), as last checked. The core does
/// as they do:
///
/// - The documented parameters' names, `parse_query`, `word`: options.rs has these options and no other
///   but `fps`, and lacks `ktx2_textures` alone (it takes no `keep`, so it
///   writes as the default, `png`, does). Each is refused where it has no say,
///   with the core's texts, and its words are read in any case and spacing, as
///   the core's `parse` reads them.
/// - `convert_bytes`: one choice a format for its colours and light units, given
///   to both the read and the write, and the write's own choices, as the core's
///   `convert` gives them (write.rs, the `_equal_the_hosted_pipeline` tests);
///   what transcoding leaves out is named alike. It reads with the server's
///   `mesh.draco` limits, whose defaults are the core's, and within a share of
///   the server's memory, of which the core has none: the bytes are the same.
///   A zip of a model and its files goes through mesh's `read_package`, whose
///   parts input.rs shares.
/// - `mesh_error_response`: error.rs has its codes, a want of memory being
///   `mesh_unsupported` in both.
/// - `model3d_content_type`: usdc is `application/octet-stream`.
const PINNED: u64 = 0x8c2b_f16b_899f_508a;

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// What `code` says, however it is laid out: a formatter changes white space, and puts commas, semicolons and braces in or takes them out.
fn said(code: &str) -> String {
    code.chars().filter(|c| !c.is_whitespace() && !",;{}".contains(*c)).collect()
}

#[test]
fn a_new_layout_alone_is_no_change() {
    let one = "fn f(a: u8) -> bool {\n    match a { 1 => true, _ => return refused(\"a, b\") }\n}\n";
    let other =
        "fn f(\n    a: u8,\n) -> bool {\n    match a {\n        1 => true,\n        _ => {\n            return refused(\"a, b\");\n        }\n    }\n}\n";
    assert_eq!(fnv1a64(said(one).as_bytes()), fnv1a64(said(other).as_bytes()));
    for (was, is) in [("true", "false"), ("1 =>", "2 =>"), ("a, b", "a or b")] {
        assert_ne!(said(one), said(&one.replace(was, is)), "{was}");
    }
}

/// The text of the item starting at `start`: its line through the first
/// closing brace at column 0 (a whole `fn`), or through the `;` that ends it
/// (a `const`, which rustfmt spreads over several lines once it is long, as
/// it did `PARAMS`: its first line alone would miss a renamed parameter).
fn item(source: &str, start: &str) -> String {
    let at = source.find(start).unwrap_or_else(|| panic!("convert.rs has no `{start}`"));
    let rest = &source[at..];
    if start.starts_with("const ") {
        let end = rest.find(";\n").unwrap_or_else(|| panic!("`{start}` has no `;` ending a line"));
        return rest[..=end].to_string();
    }
    if start.trim_start().starts_with("params(") {
        let end = rest.find("\n    ),").unwrap_or_else(|| panic!("`{start}` has no end"));
        return rest[..end].to_string();
    }
    let end = rest.find("\n}\n").unwrap_or_else(|| panic!("`{start}` has no closing brace at column 0"));
    rest[..end + 2].to_string()
}

#[test]
fn hosted_converter_logic_is_unchanged() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../litegen-core/src/api/handlers/convert.rs");
    let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let storage_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../litegen-core/src/store/mod.rs");
    let storage = std::fs::read_to_string(&storage_path).unwrap_or_else(|e| panic!("{}: {e}", storage_path.display()));
    // The route takes what its document names (`api/openapi.rs`, `QueryNames`), whose texts may change.
    let documented = item(&source, "    params(\n");
    let names: Vec<&str> = documented.lines().filter_map(|line| line.trim().strip_prefix("(\"")?.split('"').next()).collect();
    assert!(names.contains(&"from") && names.contains(&"fbx_encoding"), "the documented parameters aren't read: {names:?}");
    let mut watched = ["const UNITLESS", "fn convert_bytes(", "fn parse_query(", "fn word<"].map(|s| item(&source, s)).to_vec();
    watched.insert(0, names.join(" "));
    watched.push(item(&storage, "pub fn model3d_content_type<"));
    // The error mapping the core copies (error.rs `From<MeshError>`, model.rs
    // `mismatch_names_from`) and the format parsing parse_query calls.
    watched.extend(["fn mesh_error_response(", "fn parse_format("].map(|s| item(&source, s)));
    let watched = watched.join("\n---\n");
    let hash = fnv1a64(said(&watched).as_bytes());
    assert_eq!(
        hash, PINNED,
        "litegen's converter handler changed (its parameters / UNITLESS / convert_bytes / parse_query / word / \
         parse_format / mesh_error_response, or store/mod.rs's model3d_content_type): re-check \
         core/src/model.rs (write, media types, mismatch_names_from), core/src/error.rs (the error \
         codes) and core/src/model.rs + input.rs + options.rs (the option rules) against it, then set PINNED to {hash:#x}"
    );
}
