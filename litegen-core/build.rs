//! What the crate takes from outside its own sources.
//!
//! - `migrations/`: `sqlx::migrate!` embeds it at compile time, but on stable
//!   Rust cargo can't tell that the macro read those files. Without a word here
//!   a new or edited migration isn't embedded until some `.rs` file changes, and
//!   the server and tests run with the old set.
//! - The commit it is built from, which `litegen --version` names.
//! - `models/`, in a build to release: with its catalog inside, the binary is
//!   all of litegen. Any other build reads the folder, or a changed model would
//!   compile the crate again.
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rustc-check-cfg=cfg(catalog_built_in)");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rerun-if-changed=../models");
        let out = std::env::var("OUT_DIR").expect("cargo says where to");
        std::fs::write(Path::new(&out).join("catalog.rs"), catalog(Path::new("../models"))).expect("the catalog's list is written");
        println!("cargo:rustc-cfg=catalog_built_in");
    }
    println!("cargo:rustc-env=LITEGEN_BUILT_FROM={}", commit());
}

/// The commit `LITEGEN_COMMIT` names, since an image is built from a folder with no repository in it, else the
/// repository's own, else "unknown".
fn commit() -> String {
    println!("cargo:rerun-if-env-changed=LITEGEN_COMMIT");
    let named = std::env::var("LITEGEN_COMMIT").ok().map(|named| named.trim().to_string()).filter(|named| !named.is_empty());
    match named {
        // As short as git says it. Of a tree with changes, deploy.js has a mark of those behind the commit.
        Some(whole) if whole.len() >= 40 && whole.bytes().take(40).all(|c| c.is_ascii_hexdigit()) => format!("{}{}", &whole[..7], &whole[40..]),
        Some(named) => named,
        None => {
            // It gets a line at every commit and checkout. A path that isn't there would have the crate built anew each time.
            if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]).filter(|log| std::path::Path::new(log).exists()) {
                println!("cargo:rerun-if-changed={log}");
            }
            git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".to_string())
        }
    }
}

/// The files of the catalog in `dir`, as a list of names and texts.
fn catalog(dir: &Path) -> String {
    let dir = dir.canonicalize().unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("models/ is read").map(|entry| entry.expect("an entry of models/").path()).collect();
    files.retain(|file| file.extension().is_some_and(|kind| kind == "yaml"));
    files.sort();
    let list: String = files.iter().map(|file| format!("({:?}, include_str!({file:?})), ", file.file_name().expect("a file has a name"))).collect();
    format!("&[{list}]")
}

fn git(args: &[&str]) -> Option<String> {
    let said = Command::new("git").args(args).output().ok().filter(|out| out.status.success())?;
    Some(String::from_utf8(said.stdout).ok()?.trim().to_string()).filter(|said| !said.is_empty())
}
