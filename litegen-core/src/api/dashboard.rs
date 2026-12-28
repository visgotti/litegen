//! The dashboard, served by litegen itself: one server, at one address, is the
//! whole of it.
//!
//! The API's routes come first. What none of them takes is a file of the
//! dashboard, or one of its pages, which `index.html` draws whatever their
//! address: a browser that asks for one gets that. A program that mistypes an
//! address of the API's gets the API's 404, never a page of HTML with a 200.
//!
//! The files are read once, at the start, and only what was there then is
//! served: no request names a path on the disk.
//!
//! A web server in front of litegen may serve the dashboard instead
//! (`deploy/Caddyfile`), with the same headers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request};
use axum::response::Response;
use axum::Router;

use super::packed::Kept;
use super::unrouted::no_such_route;

/// Where `npm run build` in `dashboard/` puts it, seen from the repository's root.
const BUILT: &str = "dashboard/dist";

/// More than a dashboard has, and less than a folder named by mistake.
const MOST_FILES: usize = 2_000;
const MOST_BYTES: u64 = 64 << 20;

/// What its pages may load and run: scripts of its own and none written into a page, pictures, clips and 3D files from
/// wherever a vendor or a bucket has them. Nobody frames it, since its buttons act for whoever is signed in.
pub const POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src * data: blob:; media-src * data: blob:; \
                          connect-src * data: blob:; worker-src 'self' blob:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// The folder to serve: the one `LITEGEN_DASHBOARD_DIR` names, else [`BUILT`] if somebody built it. A blank name
/// serves none.
pub fn folder() -> Result<Option<PathBuf>, String> {
    let named = std::env::var("LITEGEN_DASHBOARD_DIR").ok();
    let has_one = |dir: &Path| dir.join("index.html").is_file();
    match named.as_deref().map(str::trim) {
        Some("") => Ok(None),
        Some(dir) if has_one(Path::new(dir)) => Ok(Some(dir.into())),
        Some(dir) => Err(format!(
            "LITEGEN_DASHBOARD_DIR names {dir}, which holds no index.html. Name the folder the dashboard was built to (npm run build in dashboard/ makes \
             {BUILT}), or leave it blank to serve none"
        )),
        None => Ok(has_one(Path::new(BUILT)).then(|| BUILT.into())),
    }
}

/// A built dashboard, in memory.
pub struct Dashboard {
    /// By their path under the folder: `assets/index-abc123.js`.
    files: HashMap<String, Kept>,
}

const INDEX: &str = "index.html";

impl Dashboard {
    /// Read the one built in `dir`.
    pub fn read(dir: &Path) -> Result<Self, String> {
        let mut found = Vec::new();
        let mut left = MOST_BYTES;
        files_in(dir, "", &mut found, &mut left).map_err(|e| format!("the dashboard in {} can't be read: {e}", dir.display()))?;
        let mut files: HashMap<String, Kept> = found.into_iter().map(|(name, bytes)| (name.clone(), Kept::new(bytes, kind_of(&name)))).collect();
        let index = files.get(INDEX).map(|f| String::from_utf8_lossy(f.bytes()).into_owned()).ok_or_else(|| format!("{} holds no {INDEX}", dir.display()))?;
        // Whatever address it was built for, its API is the server it comes from.
        let told = index.replacen("<head>", "<head><meta name=\"litegen-api\" content=\"/\">", 1);
        files.insert(INDEX.into(), Kept::new(told, HTML));
        Ok(Self { files })
    }

    /// `api`, with the dashboard at every address it has no route for.
    pub fn beside(self, api: Router) -> Router {
        let dashboard = Arc::new(self);
        api.fallback(move |request: Request<Body>| async move { dashboard.answer(&request) })
    }

    fn answer(&self, request: &Request<Body>) -> Response {
        let (path, headers) = (request.uri().path(), request.headers());
        if !matches!(*request.method(), Method::GET | Method::HEAD) || path.starts_with("/v1/") || path.starts_with("/.well-known/") {
            return no_such_route(request.method(), request.uri());
        }
        let name = path.trim_start_matches('/');
        if let Some(file) = self.files.get(name).filter(|_| name != INDEX) {
            // The build names these by what is in them.
            let kept = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
            return sent(file, headers, kept);
        }
        let for_a_person = headers.get_all(header::ACCEPT).iter().any(|v| v.to_str().is_ok_and(|v| v.contains("text/html")));
        let a_page = !name.starts_with("assets/") && for_a_person;
        match self.files.get(INDEX) {
            Some(index) if a_page || name.is_empty() || name == INDEX => sent(index, headers, "no-cache"),
            _ => no_such_route(request.method(), request.uri()),
        }
    }
}

/// `file`, with what a browser is to keep to.
fn sent(file: &Kept, asked: &HeaderMap, kept: &'static str) -> Response {
    let mut answer = file.answer(asked, kept);
    let headers = answer.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if file.kind == HTML {
        headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(POLICY));
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    answer
}

const HTML: &str = "text/html; charset=utf-8";

fn kind_of(name: &str) -> &'static str {
    match name.rsplit_once('.').map_or("", |(_, extension)| extension) {
        "html" => HTML,
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Every file under `dir`, by its path from there, within what `left` allows.
fn files_in(dir: &Path, under: &str, found: &mut Vec<(String, Vec<u8>)>, left: &mut u64) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = format!("{under}{}", entry.file_name().to_string_lossy());
        let about = std::fs::metadata(entry.path())?;
        if about.is_dir() {
            files_in(&entry.path(), &format!("{name}/"), found, left)?;
            continue;
        }
        *left = left
            .checked_sub(about.len())
            .filter(|_| found.len() < MOST_FILES)
            .ok_or_else(|| std::io::Error::other(format!("it holds more than {MOST_FILES} files or {} MiB, so it is no built dashboard", MOST_BYTES >> 20)))?;
        found.push((name, std::fs::read(entry.path())?));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_named_by_mistake_is_not_read_whole() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(INDEX), "<head></head>").unwrap();
        for i in 0..=MOST_FILES {
            std::fs::write(dir.path().join(format!("{i}.txt")), "").unwrap();
        }
        let refused = Dashboard::read(dir.path()).err().unwrap();
        assert!(refused.contains("no built dashboard"), "{refused}");
    }
}
