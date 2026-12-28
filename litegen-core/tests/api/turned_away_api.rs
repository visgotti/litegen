//! What litegen turns away before it looks at who asks, or at what: at a server without a master key, which takes whoever reaches
//! it for somebody on its own computer, a request of another site's page and one to a name that isn't litegen's; anywhere, an
//! address with a character in it that no database of litegen's can store.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request};
use axum::Router;
use litegen::config::{AppConfig, Mode};
use litegen::db::sqlite::SqliteDatabase;
use people::on_each_database;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::{harness, people};

const PICTURE: &str = "/v1/images/generations";
const ELSEWHERE: &str = "https://evil.example";

/// A server that asks nobody for a key, or for this one.
async fn server(master_key: Option<&str>, tweak: impl FnOnce(&mut AppConfig)) -> (Router, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    (harness::app_over_with(db, dir.path(), tweak, master_key, Mode::SingleTenant).await, dir)
}

/// What a request with these headers is answered: its status, and the code of a refusal.
async fn asked(app: &Router, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, Value) {
    let mut req = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let resp = app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status().as_u16();
    let bytes = axum::body::to_bytes(resp.into_body(), 32 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body["error"]["code"].as_str().unwrap_or_default().to_string(), body)
}

fn a_picture() -> String {
    json!({ "model": "mock/image-gen", "prompt": "made for another site" }).to_string()
}

/// A page that a developer has open somewhere on the web had pictures made with their vendor key: a browser sends a request it
/// may not read the answer of all the same.
#[tokio::test]
async fn a_server_without_a_key_does_nothing_for_a_page_of_another_site() {
    let (app, _dir) = server(None, |c| c.cors.allowed_origins = vec!["https://app.example".into()]).await;
    let (plain, here) = ((header::CONTENT_TYPE.as_str(), "text/plain;charset=UTF-8"), ("host", "localhost:4000"));
    let form = (header::CONTENT_TYPE.as_str(), "multipart/form-data; boundary=x");
    let in_a_form = format!("--x\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{}\r\n--x--\r\n", a_picture());
    for (what, path, headers, body) in [
        ("a fetch", PICTURE, vec![plain, here, ("origin", ELSEWHERE), ("sec-fetch-site", "cross-site")], a_picture()),
        ("a form", PICTURE, vec![form, here, ("origin", ELSEWHERE)], in_a_form),
        ("a form of a page that hides where it is", PICTURE, vec![plain, here, ("origin", "null")], a_picture()),
        ("a browser that only says that it is another site's", PICTURE, vec![plain, here, ("sec-fetch-site", "cross-site")], a_picture()),
        ("a form without anything", "/v1/admin/revoke-links", vec![here, ("origin", ELSEWHERE)], String::new()),
        ("a site with the server's name in its own", PICTURE, vec![plain, here, ("origin", "http://localhost.evil.example")], a_picture()),
    ] {
        let (status, code, body) = asked(&app, "POST", path, &headers, &body).await;
        assert_eq!((status, code.as_str()), (403, "forbidden_origin"), "{what}: {body}");
    }

    let lan = ("host", "192.168.1.20:4000");
    for (what, headers) in [
        ("curl", vec![here]),
        ("curl, with a key that nobody asked for", vec![here, ("authorization", "Bearer sk-anything")]),
        ("the dashboard", vec![here, ("origin", "http://localhost:4000"), ("sec-fetch-site", "same-origin")]),
        ("a program of the developer's own, on another port", vec![here, ("origin", "http://127.0.0.1:5173"), ("sec-fetch-site", "same-site")]),
        ("the dashboard, over the network", vec![lan, ("origin", "http://192.168.1.20:4000")]),
        ("a page its operator lets call", vec![here, ("origin", "https://app.example"), ("sec-fetch-site", "cross-site")]),
    ] {
        let (status, _, body) = asked(&app, "POST", PICTURE, &headers, &a_picture()).await;
        assert_eq!(status, 200, "{what}: {body}");
    }
    // Somebody who follows a link, from a page anywhere, looks at what is theirs.
    let (status, _, body) = asked(&app, "GET", "/v1/models", &[here, ("sec-fetch-site", "cross-site"), ("sec-fetch-mode", "navigate")], "").await;
    assert_eq!(status, 200, "{body}");

    // Where a key is asked for, a page has none.
    let (app, _dir) = server(Some("a-master-key"), |_| {}).await;
    let theirs = [plain, here, ("origin", ELSEWHERE), ("authorization", "Bearer a-master-key")];
    assert_eq!(asked(&app, "POST", PICTURE, &theirs, &a_picture()).await.0, 200, "a browser asks first whether it may send a key");
}

/// A page may have its own name point at the developer's computer from one moment to the next. It then reads what it is
/// answered too, and could make itself the Owner.
#[tokio::test]
async fn a_server_without_a_key_answers_only_to_names_of_its_own() {
    let named = |c: &mut AppConfig| {
        c.server.public_base_url = Some("https://litegen.corp.example/api".into());
        c.mcp.allowed_hosts = vec!["other.corp.example".into()];
    };
    let (app, _dir) = server(None, named).await;
    let signup = json!({ "email": "them@evil.example", "password": "a-long-test-password-1" }).to_string();
    let json = (header::CONTENT_TYPE.as_str(), "application/json");
    for name in [
        "evil.example:4000",
        "evil.example",
        "localhost.evil.example",
        "127.0.0.1.evil.example:4000",
        "evil.localhost.example",
        "litegen.corp.example.evil.example",
    ] {
        for (method, path, body) in [("GET", "/v1/keys", ""), ("POST", "/v1/auth/signup", signup.as_str()), ("GET", "/v1/auth/config", "")] {
            let (status, code, body) = asked(&app, method, path, &[json, ("host", name)], body).await;
            assert_eq!((status, code.as_str()), (403, "forbidden_host"), "{name}: {method} {path}: {body}");
            assert!(body["error"]["message"].as_str().unwrap().contains("LITEGEN__SERVER__PUBLIC_BASE_URL"), "it says what to do: {body}");
        }
    }
    for name in [
        "localhost:4000",
        "LocalHost",
        "localhost.",
        "app.localhost:4000",
        "127.0.0.1:4000",
        "127.1.2.3",
        "[::1]:4000",
        "192.168.1.20:4000",
        "litegen:4000",
        "host.docker.internal:4000",
        "my-mac.local:4000",
        "litegen.corp.example",
        "other.corp.example:8443",
    ] {
        let (status, _, body) = asked(&app, "GET", "/v1/keys", &[("host", name)], "").await;
        assert_eq!(status, 200, "{name}: {body}");
    }
    let (app, _dir) = server(Some("a-master-key"), |_| {}).await;
    let (status, _, body) = asked(&app, "GET", "/v1/keys", &[("host", "litegen.example"), ("authorization", "Bearer a-master-key")], "").await;
    assert_eq!(status, 200, "whoever has the key may call it what they like: {body}");
}

/// `%00` in nearly any id or filter was a 500 on Postgres, for somebody without an account too, and each of those wakes whoever
/// watches the server.
#[tokio::test]
async fn an_address_holds_nothing_that_cannot_be_stored() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let owner = g.sign_up("owner@example.com").await;
            for path in [
                "/v1/auth/invitations/%00",
                "/v1/models3d/assets/litegen/images/x%00%0A2026-12-27T00%3A00%3A00.000000Z%20ERROR%20litegen%3A%20FORGED/y.png",
                "/v1/generations/a%00b",
                "/v1/keys/%00/limits",
                "/v1/end-users/%00",
                "/v1/logs/%%00/artifact",
                "/v1/orgs/%00",
                "/v1/models/openai/%00",
                "/nothing/here%00",
            ] {
                let r = g.person(&owner, "GET", path, None).await;
                assert_eq!(r.said(), (400, "nul_character"), "{path}: {}", r.text);
            }
            for (path, param) in [
                ("/v1/logs?model=%00", "model"),
                ("/v1/logs?status=failed&end_user=a%00b", "end_user"),
                ("/v1/logs?metadata%5Bproject%00%5D=x", "metadata[project]"),
                ("/v1/logs?metadata[project]=%25%00", "metadata[project]"),
                ("/v1/audit?actor=%00", "actor"),
                ("/v1/spend/report?group_by=model&tag=%00", "tag"),
                ("/v1/generations/x/assets/0/signed?expires=1&issued=1&signature=%00", "signature"),
                ("/oauth/authorize?client_id=%00", "client_id"),
            ] {
                let r = g.person(&owner, "GET", path, None).await;
                assert_eq!((r.said(), r.body["error"]["param"].as_str()), ((400, "nul_character"), Some(param)), "{path}: {}", r.text);
            }
            // Anything else may be in one, and is looked for.
            for path in [
                "/v1/logs?end_user=Zo%C3%AB+Miller",
                "/v1/logs?end_user=%E6%98%A5",
                "/v1/logs?tag=100%2500&model=",
                "/v1/logs?metadata[a]=%F0%9F%A6%8A%20%2F%3F%0Aand%09on",
                "/v1/logs?metadata[a]=%1b%7f%C2%85",
            ] {
                let r = g.person(&owner, "GET", path, None).await;
                assert_eq!(r.status, 200, "{path}: {}", r.text);
            }
            for path in ["/v1/generations/a%0Ab", "/v1/end-users/a%1B%5B31mb", "/v1/keys/%C2%85/limits", "/v1/logs/%7F"] {
                let r = g.person(&owner, "GET", path, None).await;
                assert_eq!(r.status, 404, "{path}: {}", r.text);
            }
            // A tool's call goes the same way.
            let (_, key) = g.key_of(&owner).await;
            let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "get_generation", "arguments": { "id": "a\u{0}b" } } });
            let bearer = format!("Bearer {key}");
            let headers = [("authorization", bearer.as_str()), ("accept", "application/json, text/event-stream"), ("host", "localhost")];
            let r = g.send("POST", "/mcp", Some(call), &headers).await;
            assert!(r.status == 200 && r.text.contains("U+0000"), "{}", r.text);
        },
    )
    .await;
}

/// The endpoints that apps sign in at ask nobody for a credential, and failed at it in the same way.
#[tokio::test]
async fn an_apps_sign_in_holds_nothing_that_cannot_be_stored() {
    on_each_database(
        Mode::Hosted,
        |_| {},
        async |g| {
            let form = (header::CONTENT_TYPE.as_str(), "application/x-www-form-urlencoded");
            for client in ["%00", "a%00b", "https%3A%2F%2Fa.example%2F%00"] {
                let body = format!(
                    "grant_type=authorization_code&code=x&redirect_uri=https%3A%2F%2Fa.example%2Fcb&code_verifier={}&client_id={client}",
                    "v".repeat(43)
                );
                let (status, _, answer) = asked(&g.app, "POST", "/oauth/token", &[form], &body).await;
                assert_eq!((status, answer["error"].as_str()), (400, Some("invalid_request")), "{client}: {answer}");
                assert!(answer["error_description"].as_str().unwrap().contains("client_id"), "{answer}");
            }
            for (field, value) in [("client_name", "a\u{0}b"), ("software_id", "\u{0}"), ("client_uri", "https://a.example/\u{0}")] {
                let mut app = json!({ "client_name": "an app", "redirect_uris": ["https://a.example/cb"] });
                app[field] = value.into();
                let (status, _, answer) =
                    asked(&g.app, "POST", "/oauth/register", &[(header::CONTENT_TYPE.as_str(), "application/json")], &app.to_string()).await;
                assert_eq!((status, answer["error"].as_str()), (400, Some("invalid_client_metadata")), "{field}: {answer}");
                assert!(answer["error_description"].as_str().unwrap().contains(field), "{answer}");
            }
        },
    )
    .await;
}
