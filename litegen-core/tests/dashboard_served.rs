//! One litegen is the whole of it: the API and, at the same address, the
//! dashboard it was given.

#[path = "harness/program.rs"]
mod program;

use std::io::{Read, Write};
use std::path::Path;

use program::*;
use reqwest::header::HeaderMap;
use reqwest::StatusCode;

const INDEX: &str = "<!doctype html>\n<html lang=\"en\"><head><title>LiteGen Dashboard</title></head><body><div id=\"root\"></div></body></html>";
/// What a browser sends with an address somebody typed or followed.
const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const SECRET: &str = "nobody's business";

/// A repository somebody ran `npm run build` in: litegen finds the dashboard where the build puts it.
fn built() -> tempfile::TempDir {
    let script = format!("export const words = {:?};", "the same words again and again ".repeat(200));
    site(&[
        ("dashboard/dist/index.html", INDEX),
        ("dashboard/dist/favicon.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        ("dashboard/dist/assets/index-abc123.js", &script),
        ("dashboard/dist/assets/index-abc123.css", "body { margin: 0 }"),
        ("dashboard/secret.txt", SECRET),
        ("secret.txt", SECRET),
    ])
}

async fn get(server: &Server, path: &str, headers: &[(&str, &str)]) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = reqwest::Client::new().get(format!("{}{path}", server.base));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let answer = request.send().await.unwrap();
    (answer.status(), answer.headers().clone(), answer.bytes().await.unwrap().to_vec())
}

fn code_of(body: &[u8]) -> String {
    let body: serde_json::Value = serde_json::from_slice(body).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(body)));
    body["error"]["code"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_built_dashboard_is_served_beside_the_api() {
    let dir = built();
    let server = start(dir.path(), |port| served(dir.path(), port)).await.up("a built dashboard");

    // Every page is drawn by the one document, whatever its address. It is told that the API is where it came from.
    for page in ["/", "/index.html", "/keys", "/invite/abc?next=%2Fkeys", "/oauth/consent?request=1"] {
        let (status, headers, body) = get(&server, page, &[("accept", BROWSER)]).await;
        let body = String::from_utf8(body).unwrap();
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers["content-type"], "text/html; charset=utf-8", "{page}");
        assert!(body.contains("<title>LiteGen Dashboard</title>") && body.contains("<meta name=\"litegen-api\" content=\"/\">"), "{page}: {body}");
        // Kept, but asked about each time: a new version's pages name new files.
        assert_eq!(headers["cache-control"], "no-cache", "{page}");
        // Nobody frames it, and only its own scripts run in it.
        let policy = headers["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("frame-ancestors 'none'") && policy.contains("script-src 'self'"), "{policy}");
        assert_eq!((&headers["x-frame-options"], &headers["x-content-type-options"]), (&"DENY".parse().unwrap(), &"nosniff".parse().unwrap()));
    }

    // Its files: named by what is in them, so a browser that has one never asks again.
    let (status, headers, body) = get(&server, "/assets/index-abc123.js", &[]).await;
    assert_eq!((status, &headers["content-type"]), (StatusCode::OK, &"text/javascript; charset=utf-8".parse().unwrap()));
    assert_eq!(headers["cache-control"], "public, max-age=31536000, immutable");
    assert!(body.starts_with(b"export const words"));
    assert_eq!(get(&server, "/assets/index-abc123.css", &[]).await.1["content-type"], "text/css; charset=utf-8");
    assert_eq!(get(&server, "/favicon.svg", &[]).await.1["content-type"], "image/svg+xml");

    // The API's routes come first.
    assert_eq!(get(&server, "/health/live", &[("accept", BROWSER)]).await.2, br#"{"status":"ok"}"#);
    assert_eq!(get(&server, "/v1/models", &[("accept", BROWSER)]).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_file_is_sent_compressed_and_only_when_it_has_changed() {
    let dir = built();
    let server = start(dir.path(), |port| served(dir.path(), port)).await.up("a built dashboard");
    let plain = get(&server, "/assets/index-abc123.js", &[]).await;
    assert!(!plain.1.contains_key("content-encoding"));

    let (status, headers, packed) = get(&server, "/assets/index-abc123.js", &[("accept-encoding", "br, gzip;q=0.8")]).await;
    assert_eq!((status, &headers["content-encoding"], &headers["vary"]), (StatusCode::OK, &"gzip".parse().unwrap(), &"accept-encoding".parse().unwrap()));
    assert!(packed.len() * 10 < plain.2.len(), "{} of {}", packed.len(), plain.2.len());
    // A gzip file: ten bytes of head, the deflated text, and eight of checks.
    assert_eq!(miniz_oxide::inflate::decompress_to_vec(&packed[10..packed.len() - 8]).unwrap(), plain.2);

    for page in ["/", "/assets/index-abc123.js"] {
        let tag = get(&server, page, &[("accept", BROWSER)]).await.1["etag"].to_str().unwrap().to_string();
        let (status, _, body) = get(&server, page, &[("accept", BROWSER), ("if-none-match", &tag)]).await;
        assert_eq!((status, body.len()), (StatusCode::NOT_MODIFIED, 0), "{page}");
        assert_eq!(get(&server, page, &[("accept", BROWSER), ("if-none-match", "\"another\"")]).await.0, StatusCode::OK, "{page}");
    }
}

/// A program that mistypes an address must not be told 200 with a page of HTML.
#[tokio::test]
async fn an_address_nobody_has_gets_the_apis_answer() {
    let dir = built();
    let server = start(dir.path(), |port| served(dir.path(), port)).await.up("a built dashboard");
    for (path, accept) in [
        ("/v1/image/generations", BROWSER), // the API's, whoever asks
        ("/.well-known/nothing", BROWSER),
        ("/assets/index-of-an-old-version.js", BROWSER), // a file, not a page
        ("/keys", "*/*"),                                // a program, not a browser
        ("/v1/nope", "application/json"),
    ] {
        let (status, headers, body) = get(&server, path, &[("accept", accept)]).await;
        assert_eq!((status, code_of(&body).as_str()), (StatusCode::NOT_FOUND, "unknown_route"), "{path}");
        assert_eq!(headers["content-type"], "application/json", "{path}");
    }
    let posted = reqwest::Client::new().post(format!("{}/keys", server.base)).header("accept", BROWSER).send().await.unwrap();
    assert_eq!(posted.status(), StatusCode::NOT_FOUND);
}

/// The raw request, since every HTTP client tidies such a path before it sends it.
fn raw(server: &Server, path: &str) -> String {
    let mut stream = std::net::TcpStream::connect(server.base.trim_start_matches("http://")).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nhost: litegen\r\naccept: text/html\r\nconnection: close\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
async fn nothing_beside_the_dashboard_is_served() {
    let dir = built();
    let server = start(dir.path(), |port| served(dir.path(), port)).await.up("a built dashboard");
    for path in [
        "/../secret.txt",
        "/../../secret.txt",
        "/assets/../../secret.txt",
        "/%2e%2e/secret.txt",
        "/..%2fsecret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "//secret.txt",
        "/./../secret.txt",
        "/..\\secret.txt",
        "/secret.txt",
    ] {
        let answer = raw(&server, path);
        assert!(answer.starts_with("HTTP/1.1 ") && !answer.contains(SECRET), "{path}: {answer}");
    }
}

fn naming<'a>(dir: &'a Path, folder: &'a str) -> impl Fn(u16) -> std::process::Command + 'a {
    move |port| {
        let mut command = served(dir, port);
        command.env("LITEGEN_DASHBOARD_DIR", folder);
        command
    }
}

#[tokio::test]
async fn the_folder_can_be_named_or_none_be_served() {
    let dir = built();
    std::fs::rename(dir.path().join("dashboard/dist"), dir.path().join("elsewhere")).unwrap();
    let server = start(dir.path(), naming(dir.path(), "elsewhere")).await.up("a folder by name");
    assert_eq!(get(&server, "/", &[("accept", BROWSER)]).await.0, StatusCode::OK);
    drop(server);

    // Blank: another server has it (deploy/Caddyfile). And with none built, the API is all there is.
    for (folder, what) in [(Some(""), "a blank name"), (None, "none built")] {
        let server = start(dir.path(), |port| folder.map_or_else(|| served(dir.path(), port), |f| naming(dir.path(), f)(port))).await.up(what);
        let (status, _, body) = get(&server, "/", &[("accept", BROWSER)]).await;
        assert_eq!((status, code_of(&body).as_str()), (StatusCode::NOT_FOUND, "unknown_route"), "{what}");
    }

    let (status, said) = start(dir.path(), naming(dir.path(), "dashboard")).await.exited("a folder that holds no dashboard");
    assert!(!status.success() && said.contains("LITEGEN_DASHBOARD_DIR") && said.contains("index.html"), "{said}");
}
