//! Files that travel together.
//!
//! Several containers are not one file. A `.gltf` names a `.bin` and its
//! images; an OBJ names an `.mtl`, which names textures; a Collada document
//! names its images. Reading one of those means resolving names the file chose,
//! and writing one means producing a primary file plus the sidecars its
//! references expect to find beside it.
//!
//! This module never touches a filesystem or a network. A reader asks a
//! [`Sidecars`] implementation for a path and gets bytes or nothing; what backs
//! that — a directory in a test, a vendor's bundle in the proxy — is the
//! caller's business. That is also the security boundary: the names come from
//! untrusted files, so [`normalize_relative`] refuses anything that is not a
//! plain relative path inside the package before a resolver ever sees it.
//!
//! Files that came together from somebody's disk, in a zip or in a folder
//! dropped on a page, are looked through here too: which of them is the model
//! ([`model_among`]), and which one a path in it means ([`FileNames`]).

use std::cell::Cell;
use std::collections::HashMap;

use super::names::quoted;
use super::{MeshError, MeshFormat};

/// Supplies the bytes of a file a primary file refers to.
pub trait Sidecars {
    /// `path` is already normalised: relative, `/`-separated, no `..`, no
    /// scheme. Return `None` when the file is not part of the package.
    fn get(&self, path: &str) -> Option<Vec<u8>>;

    /// Where in the package the model itself is, which is what the paths in it
    /// are relative to. Empty when it is at the top.
    fn model(&self) -> &str {
        ""
    }
}

/// A resolver with nothing in it: reading a multi-file container through this
/// succeeds only when everything it needs is embedded.
pub struct NoSidecars;

impl Sidecars for NoSidecars {
    fn get(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
}

/// [`NoSidecars`] that notes whether the model named a file at all.
#[derive(Default)]
pub(super) struct Alone {
    pub asked: Cell<bool>,
}

impl Sidecars for Alone {
    fn get(&self, _path: &str) -> Option<Vec<u8>> {
        self.asked.set(true);
        None
    }
}

/// A resolver over an in-memory set of `(path, bytes)` pairs, as a written
/// [`Package`] provides them.
pub struct MemorySidecars<'a> {
    pub files: &'a [PackageFile],
}

impl Sidecars for MemorySidecars<'_> {
    fn get(&self, path: &str) -> Option<Vec<u8>> {
        self.files.iter().find(|f| f.path == path).map(|f| f.bytes.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackageFile {
    /// Relative path; the primary file's references resolve against it.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// A written model: the primary file first, then every sidecar it references.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Package {
    pub files: Vec<PackageFile>,
}

impl Package {
    pub fn single(path: impl Into<String>, bytes: Vec<u8>) -> Package {
        Package { files: vec![PackageFile { path: path.into(), bytes }] }
    }

    pub fn primary(&self) -> &PackageFile {
        &self.files[0]
    }

    pub fn sidecars(&self) -> &[PackageFile] {
        &self.files[1..]
    }

    pub fn resolver(&self) -> MemorySidecars<'_> {
        MemorySidecars { files: &self.files }
    }
}

/// Whether a reference is a `data:` URI (RFC 2397; the scheme is
/// case-insensitive, RFC 3986 §3.1). Compared as bytes: slicing the string's
/// first five bytes panics when byte 5 falls inside a character, as it does
/// in "モデル.bin" or "Textür.png".
pub fn is_data_uri(reference: &str) -> bool {
    reference.as_bytes().get(..5).is_some_and(|p| p.eq_ignore_ascii_case(b"data:"))
}

/// Percent-decode a URI path component (RFC 3986). Invalid escapes are kept
/// verbatim rather than guessed at.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Turn a reference found inside a file into a safe package-relative path, or
/// `None` when it points outside the package.
///
/// Refused: anything with a URI scheme (`http:`, `file:`, `C:`), absolute paths,
/// and any `..` that would climb above the package root. Backslashes are read
/// as separators because Windows exporters write them in OBJ and Collada files,
/// and `./` segments are dropped.
pub fn normalize_relative(reference: &str) -> Option<String> {
    let r = reference.trim();
    if r.is_empty() || r.len() > 4096 || is_absolute(r) {
        return None;
    }
    let unified = percent_decode(r).replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in unified.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            s => {
                if s.chars().any(|c| c.is_control()) {
                    return None;
                }
                parts.push(s);
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Whether a reference says where it is by itself: a URL, a Windows drive, a
/// path from a root.
fn is_absolute(reference: &str) -> bool {
    // A scheme is letters followed by ':' before any '/'. That also catches a
    // Windows drive letter, which is just as much "not in the package".
    let scheme = reference.split_once(':').is_some_and(|(before, _)| !before.contains(['/', '\\']));
    scheme || percent_decode(reference).starts_with(['/', '\\'])
}

/// Resolve `reference` relative to the directory of `base` (a package path).
pub fn resolve_relative(base: &str, reference: &str) -> Option<String> {
    match base.rfind('/') {
        Some(_) if is_absolute(reference.trim()) => None,
        Some(slash) => normalize_relative(&format!("{}/{}", &base[..slash], reference)),
        None => normalize_relative(reference),
    }
}

/// What is left of a reference that leads out of the package, a path of the
/// machine the file at `base` was made on (`C:\work\wood.png`,
/// `/home/me/wood.png`): the file of that name beside it.
pub fn beside(base: &str, reference: &str) -> Option<String> {
    let whole = percent_decode(reference);
    resolve_relative(base, whole.rsplit(['/', '\\']).next()?)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Files a Mac's Finder adds to the zips it makes, which are part of no model.
pub fn is_finders(name: &str) -> bool {
    let file = file_name(name);
    name.starts_with("__MACOSX/") || name.contains("/__MACOSX/") || file.starts_with("._") || file == ".DS_Store"
}

/// Whether a file's name ends as `format`'s do.
pub(super) fn is_named(name: &str, format: MeshFormat) -> bool {
    extension(name).eq_ignore_ascii_case(format.as_str())
}

fn extension(name: &str) -> &str {
    file_name(name).rsplit_once('.').map_or("", |(_, e)| e)
}

/// Which of the files `names` is the model, a `from`, that the others belong
/// to: the one that is named as such, and of several the one nearest to the
/// top (a USD's root layer has the layers it composes in folders below it).
/// Where several are as near, nothing says which it is. A file that came alone
/// is the model, whatever its name.
pub fn model_among<'n>(names: impl IntoIterator<Item = &'n str>, from: MeshFormat) -> Result<usize, MeshError> {
    let files: Vec<(usize, &str)> = names.into_iter().enumerate().filter(|(_, name)| !is_finders(name)).collect();
    if let [(only, _)] = files[..] {
        return Ok(only);
    }
    // USD's reader takes either encoding, and `.usd` is the name of both.
    let endings: &[&str] = match from {
        MeshFormat::Usda => &["usda", "usd", "usdc"],
        MeshFormat::Usdc => &["usdc", "usd", "usda"],
        _ => &[from.as_str()],
    };
    let ending = |end: &&str| files.iter().filter(|(_, name)| extension(name).eq_ignore_ascii_case(end)).copied().collect::<Vec<_>>();
    let named = endings.iter().map(ending).find(|found| !found.is_empty()).unwrap_or_default();
    let nearest = nearest_to_the_top(named);
    match nearest[..] {
        [(one, _)] => Ok(one),
        [] => Err(MeshError::NotThisFormat {
            expected: from,
            detail: format!("there is no .{from} file among the {} of the package ({})", files.len(), listed(&files)),
        }),
        _ => Err(MeshError::Unsupported(format!(
            "the package has {} {from} files side by side ({}), and nothing says which is the model: leave one of them in it",
            nearest.len(),
            listed(&nearest)
        ))),
    }
}

/// Those of `files` in the fewest folders.
pub fn nearest_to_the_top(files: Vec<(usize, &str)>) -> Vec<(usize, &str)> {
    let folders = |name: &str| name.matches('/').count();
    let fewest = files.iter().map(|(_, name)| folders(name)).min();
    files.into_iter().filter(|(_, name)| Some(folders(name)) == fewest).collect()
}

/// The names of the first few of `files`, as a message has them.
fn listed(files: &[(usize, &str)]) -> String {
    const SHOWN: usize = 6;
    let mut all: Vec<String> = files.iter().take(SHOWN).map(|(_, name)| quoted(name)).collect();
    if files.len() > SHOWN {
        all.push(format!("and {} more", files.len() - SHOWN));
    }
    all.join(", ")
}

/// The files that came with a model, found by the paths it has for them.
///
/// Files are seldom packed where their model was made: there is a folder more
/// around it, the letters of a name are of the other case, or the name is all
/// that is right. So a path is looked for as it is written, then from the top
/// of the package, then in either place whatever the case, and at last by the
/// file's name alone, where just one has it.
pub struct FileNames {
    /// The folder the model is in, with its `/`; empty at the top.
    home: String,
    paths: HashMap<String, usize>,
    /// The same in lower case, and by the name alone: `None` where several
    /// files share one.
    in_any_case: HashMap<String, Option<usize>>,
    by_name: HashMap<String, Option<usize>>,
    key: fn(&str) -> String,
}

impl FileNames {
    /// `model` is the model's own place among `names`, which nothing in it
    /// means. `key` makes two spellings of one name the same (Unicode has
    /// several of an accent).
    pub fn new<'n>(names: impl IntoIterator<Item = &'n str>, model: usize, key: fn(&str) -> String) -> FileNames {
        let mut all = FileNames { home: String::new(), paths: HashMap::new(), in_any_case: HashMap::new(), by_name: HashMap::new(), key };
        for (i, name) in names.into_iter().enumerate() {
            let path = key(name);
            if i == model {
                all.home = path[..path.len() - file_name(&path).len()].to_string();
                continue;
            }
            if is_finders(&path) {
                continue;
            }
            let lower = path.to_lowercase();
            all.by_name.entry(file_name(&lower).to_string()).and_modify(|one| *one = None).or_insert(Some(i));
            all.in_any_case.entry(lower).and_modify(|one| *one = None).or_insert(Some(i));
            all.paths.entry(path).or_insert(i);
        }
        all
    }

    /// The file that the model means by `path`, which is relative to the top of
    /// the package ([`Sidecars::model`]).
    pub fn find(&self, path: &str) -> Option<usize> {
        let path = (self.key)(path);
        let from_the_top = path.strip_prefix(self.home.as_str()).unwrap_or(&path);
        if let Some(i) = self.paths.get(&path).or_else(|| self.paths.get(from_the_top)) {
            return Some(*i);
        }
        let (lower, lower_from_the_top) = (path.to_lowercase(), from_the_top.to_lowercase());
        let one = |found: Option<&Option<usize>>| found.copied().flatten();
        one(self.in_any_case.get(&lower)).or_else(|| one(self.in_any_case.get(&lower_from_the_top))).or_else(|| one(self.by_name.get(file_name(&lower))))
    }
}

/// A file name that every filesystem and every URL accepts, for sidecars a
/// writer names itself. Keeps letters, digits, `-` and `_`. A name that Windows
/// keeps for a device, whatever its case and extension ("Naming Files, Paths,
/// and Namespaces"), ends in a `_`.
pub fn safe_file_stem(name: &str, fallback: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(64).collect();
    let s = s.trim_matches('_');
    let device = match s.to_ascii_uppercase().as_bytes() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" => true,
        [b'C', b'O', b'M', n] | [b'L', b'P', b'T', n] => (b'1'..=b'9').contains(n),
        _ => false,
    };
    match s {
        "" => fallback.to_string(),
        s if device => format!("{s}_"),
        s => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_are_normalised() {
        assert_eq!(normalize_relative("tex/a.png").as_deref(), Some("tex/a.png"));
        assert_eq!(normalize_relative("./tex/../a.png").as_deref(), Some("a.png"));
        assert_eq!(normalize_relative("tex\\a.png").as_deref(), Some("tex/a.png"));
        assert_eq!(normalize_relative("my%20image.png").as_deref(), Some("my image.png"));
    }

    #[test]
    fn anything_outside_the_package_is_refused() {
        for bad in [
            "../secret",
            "a/../../b",
            "/etc/passwd",
            "\\\\server\\share\\x.png",
            "http://example.com/x.png",
            "file:///etc/passwd",
            "C:\\models\\x.png",
            "data:image/png;base64,AAAA",
            "",
            "%2e%2e/secret",
        ] {
            assert_eq!(normalize_relative(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn resolution_is_relative_to_the_referring_file() {
        assert_eq!(resolve_relative("models/a.gltf", "a.bin").as_deref(), Some("models/a.bin"));
        assert_eq!(resolve_relative("a.gltf", "tex/b.png").as_deref(), Some("tex/b.png"));
        assert_eq!(resolve_relative("m/a.mtl", "../b.png").as_deref(), Some("b.png"));
        assert_eq!(resolve_relative("a.mtl", "../b.png"), None);
    }

    #[test]
    fn safe_stems_keep_only_portable_characters() {
        assert_eq!(safe_file_stem("Base Color (1)", "tex"), "Base_Color__1");
        assert_eq!(safe_file_stem("../../etc", "tex"), "etc");
        assert_eq!(safe_file_stem("", "tex"), "tex");
    }

    /// A path from a root, a drive or a URL is relative to no folder.
    #[test]
    fn an_absolute_reference_is_outside_wherever_it_is_written() {
        for reference in ["/etc/passwd", "\\\\server\\x.png", "http://example.com/x.png", "C:\\models\\x.png", " C:/x.png", "%2Fetc/passwd"] {
            for base in ["a.mtl", "mats/a.mtl"] {
                assert_eq!(resolve_relative(base, reference), None, "{base} {reference:?}");
            }
        }
        assert_eq!(resolve_relative("mats/a.mtl", "x/a:b.png").as_deref(), Some("mats/x/a:b.png"), "a colon in a name");
    }

    /// Which of `names` is found for each path the model has, by its name.
    fn found<'n>(names: &[&'n str], paths: &[&str]) -> Vec<Option<&'n str>> {
        let model = model_among(names.iter().copied(), MeshFormat::Obj).unwrap();
        let files = FileNames::new(names.iter().copied(), model, str::to_string);
        paths.iter().map(|path| files.find(&resolve_relative(names[model], path).or_else(|| beside(names[model], path))?).map(|i| names[i])).collect()
    }

    #[test]
    fn a_file_is_found_by_the_path_the_model_has_for_it() {
        let names = [
            "pack/in/chair.obj",
            "pack/in/chair.mtl",
            "pack/in/wood.png",
            "pack/wood.png",
            "maps/Cloth.png",
            "maps/old/wood.png",
            "maps/Sand.PNG",
            "maps/sand.png",
        ];
        assert_eq!(
            found(&names, &["chair.mtl", "wood.png", "../wood.png", "../../maps/Cloth.png"]),
            [Some("pack/in/chair.mtl"), Some("pack/in/wood.png"), Some("pack/wood.png"), Some("maps/Cloth.png")],
            "as it is written"
        );
        assert_eq!(
            found(&names, &["maps/old/wood.png", "MAPS/cloth.PNG", "../../maps/cloth.png"]),
            [Some("maps/old/wood.png"), Some("maps/Cloth.png"), Some("maps/Cloth.png")],
            "from the top, and in the other case"
        );
        assert_eq!(
            found(&names, &["C:\\work\\cloth.png", "/home/me/cloth.png", "textures/cloth.png", "file:///C:/work/cloth.png"]),
            [Some("maps/Cloth.png"); 4],
            "by its name"
        );
        assert_eq!(found(&names, &["C:\\work\\wood.png"]), [Some("pack/in/wood.png")], "of one name, that beside the model");
        assert_eq!(found(&names, &["textures/wood.png", "SAND.png", "chair.obj", "nothing.png"]), [None; 4], "several of a name, the model itself, or none");
    }

    /// Two names are one where the caller's key says so.
    #[test]
    fn a_name_is_the_same_as_its_key_says() {
        let composed = |name: &str| name.replace("u\u{308}", "ü");
        let files = FileNames::new(["a.obj", "Gru\u{308}n.png"], 0, composed);
        assert_eq!((files.find("Grün.png"), files.find("Gru\u{308}n.png"), files.find("GRÜN.PNG")), (Some(1), Some(1), Some(1)));
    }

    #[test]
    fn the_model_is_the_file_named_so_nearest_to_the_top() {
        let is = |names: &[&str], from| model_among(names.iter().copied(), from).map(|i| names[i].to_string());
        for (names, from, model) in [
            (&["a.png", "x/a.OBJ", "x/a.mtl"][..], MeshFormat::Obj, "x/a.OBJ"),
            (&["parts/leg.usda", "chair.usda", "parts/seat.usda"], MeshFormat::Usda, "chair.usda"),
            (&["chair.usd", "geo.usdc"], MeshFormat::Usda, "chair.usd"),
            (&["chair.usd", "geo.usdc"], MeshFormat::Usdc, "geo.usdc"),
            (&["chair.usdc", "wood.png"], MeshFormat::Usda, "chair.usdc"),
            (&["__MACOSX/._a.obj", "__MACOSX/b/._b.obj", "b/.DS_Store", "b/b.obj"], MeshFormat::Obj, "b/b.obj"),
            (&["whatever it is"], MeshFormat::Fbx, "whatever it is"),
        ] {
            assert_eq!(is(names, from).as_deref(), Ok(model), "{names:?}");
        }
        let several = is(&["b.obj", "a.obj", "x/c.obj"], MeshFormat::Obj).unwrap_err().to_string();
        assert!(several.contains("2 obj files") && several.contains("\"b.obj\", \"a.obj\"") && !several.contains("c.obj"), "{several}");
        let many: Vec<String> = (0..9).map(|i| format!("{i}.png")).collect();
        let none = model_among(many.iter().map(String::as_str), MeshFormat::Gltf).unwrap_err();
        assert!(matches!(&none, MeshError::NotThisFormat { expected: MeshFormat::Gltf, detail } if detail.contains("\"5.png\", and 3 more")), "{none}");
    }

    /// Windows keeps some names for its devices, with an extension or
    /// without ("Naming Files, Paths, and Namespaces"), so a package with an
    /// `aux.png` lost its texture when it was unzipped there.
    #[test]
    fn a_name_windows_reserves_is_no_file_name() {
        for (name, stem) in [("aux", "aux_"), ("CON", "CON_"), ("Nul", "Nul_"), ("prn", "prn_"), ("com1", "com1_"), ("LPT9", "LPT9_"), ("_aux_", "aux_")] {
            assert_eq!(safe_file_stem(name, "x"), stem);
        }
        for name in ["auxiliary", "com", "com10", "com0", "lpt", "console", "nul1"] {
            assert_eq!(safe_file_stem(name, "x"), name);
        }
        assert_eq!(safe_file_stem("", "texture_0"), "texture_0");
    }
}
