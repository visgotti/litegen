//! Who gets in, and what each person and key may do, asked of the real routes: signing in and what stops guesses at a
//! password, API keys and who may switch them on, leaving and deleting organizations, sessions, and what the API says
//! when something fails.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request};
use axum::Router;
use litegen::config::{AppConfig, Mode};
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::types::Role;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "test-master-key";
const PASSWORD: &str = "a-long-test-password-1";
const DEFAULT_ORG: &str = "00000000-0000-0000-0000-000000000001";
const DEFAULT_APP: &str = "00000000-0000-0000-0000-000000000002";

/// Two addresses requests come from (RFC 5737's documentation ranges).
const HOME: [u8; 4] = [203, 0, 113, 5];
const ELSEWHERE: [u8; 4] = [198, 51, 100, 7];

// ─── The server, and people using it ────────────────────────────────────────

/// The full app over a database file, and a connection of the test's own to that file.
struct Server {
    app: Router,
    db: Arc<SqliteDatabase>,
    raw: sqlx::SqlitePool,
    _dir: tempfile::TempDir,
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    text: String,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    /// The value of the cookie `name` this answer sets.
    fn cookie(&self, name: &str) -> Option<String> {
        self.headers
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok()?.split(';').next()?.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
    }
}

async fn server(mode: Mode) -> Server {
    server_with(mode, Some(MASTER), |_| {}).await
}

/// A deployment that can keep credentials: it has a key to encrypt them with.
async fn server_with_a_secrets_key(mode: Mode) -> Server {
    use base64::Engine as _;
    server_with(mode, Some(MASTER), |c| c.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode([7u8; 32]))).await
}

async fn server_with(mode: Mode, master_key: Option<&str>, tweak: impl FnOnce(&mut AppConfig)) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
    let app = harness::app_over_with(db.clone(), dir.path(), tweak, master_key, mode).await;
    let raw = sqlx::SqlitePool::connect(&url).await.unwrap();
    Server { app, db, raw, _dir: dir }
}

impl Server {
    /// One request from `from`, with a JSON body when there is one.
    async fn send(&self, from: [u8; 4], method: &str, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Reply {
        let mut req = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut req = match body {
            Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        req.extensions_mut().insert(ConnectInfo(std::net::SocketAddr::from((from, 40000))));
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
        let bytes = axum::body::to_bytes(resp.into_body(), 10 * 1024 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&bytes).to_string();
        Reply { status, headers, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
    }

    async fn login(&self, from: [u8; 4], email: &str, password: &str) -> Reply {
        self.send(from, "POST", "/v1/auth/login", Some(json!({ "email": email, "password": password })), &[]).await
    }

    async fn bearer(&self, key: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.send(HOME, method, path, body, &[("authorization", &format!("Bearer {key}"))]).await
    }

    /// Sign up: a hosted person with an org of their own, or a single-tenant deployment's first Owner.
    async fn signup(&self, email: &str) -> Person {
        let r = self.send(HOME, "POST", "/v1/auth/signup", Some(json!({ "email": email, "password": PASSWORD })), &[]).await;
        assert_eq!(r.status, 200, "signup {email}: {}", r.text);
        Person::of(self, &r).await
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.raw).await.unwrap()
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sql).execute(&self.raw).await.unwrap();
    }
}

/// Someone signed in with a browser session, acting in `org`.
struct Person {
    cookies: String,
    csrf: String,
    id: String,
    email: String,
    org: String,
}

impl Person {
    async fn of(server: &Server, signed_in: &Reply) -> Person {
        let session = signed_in.cookie("litegen_session").expect("a session cookie");
        let csrf = signed_in.cookie("litegen_csrf").expect("a CSRF cookie");
        let cookies = format!("litegen_session={session}; litegen_csrf={csrf}");
        let me = server.send(HOME, "GET", "/v1/auth/me", None, &[("cookie", &cookies)]).await;
        assert_eq!(me.status, 200, "{}", me.text);
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        Person { cookies, csrf, id: text(&me.body["user"]["id"]), email: text(&me.body["user"]["email"]), org: text(&me.body["active_org"]) }
    }

    async fn call(&self, server: &Server, method: &str, path: &str, body: Option<Value>) -> Reply {
        let mut headers = vec![("cookie", self.cookies.as_str()), ("x-csrf-token", self.csrf.as_str())];
        if !self.org.is_empty() {
            headers.push(("x-litegen-org-id", self.org.as_str()));
        }
        server.send(HOME, method, path, body, &headers).await
    }

    /// Invite `email` into this person's org as `role`: the invitation's token.
    async fn invite(&self, server: &Server, email: &str, role: &str) -> String {
        let r = self.call(server, "POST", &format!("/v1/orgs/{}/members", self.org), Some(json!({ "email": email, "role": role }))).await;
        assert_eq!(r.status, 200, "invite {email}: {}", r.text);
        r.body["token"].as_str().expect("the invitation's token").to_string()
    }

    /// A new account, joined to this person's org as `role`.
    async fn bring_in(&self, server: &Server, email: &str, role: &str) -> Person {
        let token = self.invite(server, email, role).await;
        let r = accept(server, &token, PASSWORD).await;
        assert_eq!(r.status, 200, "accept {email}: {}", r.text);
        let mut person = Person::of(server, &r).await;
        person.org = self.org.clone();
        person
    }

    /// Make a key: its id and secret.
    async fn key(&self, server: &Server, scopes: &str) -> (String, String) {
        let r = self.call(server, "POST", "/v1/keys", Some(json!({ "name": "k", "scopes": scopes }))).await;
        assert_eq!(r.status, 201, "{}", r.text);
        (r.body["id"].as_str().unwrap().to_string(), r.body["key"].as_str().unwrap().to_string())
    }
}

async fn accept(server: &Server, token: &str, password: &str) -> Reply {
    server.send(HOME, "POST", &format!("/v1/auth/invitations/{token}/accept"), Some(json!({ "password": password })), &[]).await
}

/// Whether an account signs in with its password from an address no other request came from.
async fn signs_in(server: &Server, email: &str) -> bool {
    server.login([192, 0, 2, 77], email, PASSWORD).await.status == 200
}

// ─── Signing in, and what stops guesses ─────────────────────────────────────

/// Each password check takes 64 MiB, and anyone may ask for one without an account, so an address gets only
/// so many of the sign-in requests a minute, whichever of the five routes it sends them to.
#[tokio::test]
async fn sign_in_requests_are_limited_per_address() {
    let s = server(Mode::Hosted).await;
    let routes =
        ["/v1/auth/login", "/v1/auth/signup", "/v1/auth/password-reset/request", "/v1/auth/password-reset/confirm", "/v1/auth/invitations/none/accept"];
    let mut refused = Vec::new();
    for i in 0..60 {
        // Bodies no handler gets as far as hashing.
        let r = s.send(HOME, "POST", routes[i % routes.len()], Some(json!({})), &[]).await;
        if r.status == 429 {
            refused.push(r);
        }
    }
    assert!(refused.len() >= 20, "60 requests from one address within seconds: {} refused", refused.len());
    assert_eq!(refused[0].code(), "rate_limited", "{}", refused[0].text);
    let wait: u64 = refused[0].headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    for route in routes {
        assert_ne!(s.send(ELSEWHERE, "POST", route, Some(json!({})), &[]).await.status, 429, "{route}: another address has its own allowance");
    }
}

/// Whatever is typed as the email isn't stored when no account can have it.
#[tokio::test]
async fn a_login_stores_no_email_an_account_cannot_have() {
    let s = server(Mode::Hosted).await;
    let long = |name: usize| format!("{}@example.com", "a".repeat(name));
    for (email, refusal) in
        [(long(244), (401, "invalid_credentials")), (long(10_000), (400, "param_too_long")), ("a\0b@example.com".to_string(), (400, "nul_character"))]
    {
        let r = s.login(HOME, &email, PASSWORD).await;
        assert_eq!((r.status, r.code()), refusal, "{}", r.text);
    }
    assert_eq!(s.login(HOME, &"a".repeat(1_000_000), PASSWORD).await.status, 413, "nor is a body this size read");
    assert_eq!(s.count("SELECT COUNT(*) FROM login_attempts").await, 0, "nothing stored");
}

/// Attempts too old to count are deleted as new ones come.
#[tokio::test]
async fn attempts_too_old_to_count_are_deleted() {
    let s = server(Mode::Hosted).await;
    s.sql("INSERT INTO login_attempts (email, attempted_at, success) VALUES ('old@example.com', '2026-01-01T00:00:00+00:00', 0)").await;
    assert_eq!(s.login(HOME, "someone@example.com", PASSWORD).await.status, 401);
    assert_eq!(s.count("SELECT COUNT(*) FROM login_attempts WHERE email = 'old@example.com'").await, 0);
    assert_eq!(s.count("SELECT COUNT(*) FROM login_attempts").await, 1, "the attempt just made");
}

/// Accepting an invitation as an existing account checks its password, so wrong ones count as login's do.
#[tokio::test]
async fn guesses_through_an_invitation_are_counted() {
    let s = server(Mode::Hosted).await;
    s.signup("victim@example.com").await;
    let other = s.signup("other@example.com").await;
    let token = other.invite(&s, "victim@example.com", "member").await;
    for i in 0..5 {
        let r = accept(&s, &token, &format!("a-wrong-password-{i}")).await;
        assert_eq!((r.status, r.code()), (401, "invalid_credentials"), "guess {i}: {}", r.text);
    }
    let r = accept(&s, &token, PASSWORD).await;
    assert_eq!((r.status, r.code()), (429, "locked_out"), "the sixth, though it is right: {}", r.text);
    assert!(r.headers.contains_key("retry-after"));
    assert!(signs_in(&s, "victim@example.com").await, "the account's owner, from their own address, isn't kept out");
}

/// An attempt counts from before its password is checked, so guesses sent side by side get no more checks
/// than guesses sent one by one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guesses_side_by_side_get_five_checks() {
    let s = Arc::new(server(Mode::Hosted).await);
    s.signup("victim@example.com").await;
    let guesses: Vec<_> = (0..20)
        .map(|i| {
            let s = s.clone();
            tokio::spawn(async move { s.login(ELSEWHERE, "victim@example.com", &format!("a-wrong-password-{i}")).await.status })
        })
        .collect();
    let mut statuses = Vec::new();
    for g in guesses {
        statuses.push(g.await.unwrap());
    }
    let checked = statuses.iter().filter(|s| **s == 401).count();
    assert!(checked <= 5, "{checked} passwords checked: {statuses:?}");
    assert_eq!(checked + statuses.iter().filter(|s| **s == 429).count(), 20, "{statuses:?}");
}

/// A wrong current password is refused as a wrong field, not as a session that ended (the
/// dashboard signs a person out on a 401), and wrong ones count.
#[tokio::test]
async fn guesses_at_ones_own_password_are_counted() {
    let s = server(Mode::Hosted).await;
    let p = s.signup("p@example.com").await;
    let change = |current: &str| json!({ "current_password": current, "new_password": "another-long-password-2" });
    for i in 0..5 {
        let r = p.call(&s, "PATCH", "/v1/account", Some(change(&format!("a-wrong-password-{i}")))).await;
        assert_eq!((r.status, r.code()), (400, "wrong_password"), "{}", r.text);
    }
    let r = p.call(&s, "PATCH", "/v1/account", Some(change(PASSWORD))).await;
    assert_eq!((r.status, r.code()), (429, "locked_out"), "{}", r.text);
}

/// With password sign-in off, an invitation is no way to sign in to an existing account by its password.
#[tokio::test]
async fn with_passwords_off_an_invitation_signs_no_one_in_by_password() {
    let s = server_with(Mode::SingleTenant, Some(MASTER), |c| c.auth.allow_password = false).await;
    let invite = async |email: &str| {
        let r = s.bearer(MASTER, "POST", "/v1/users", Some(json!({ "email": email, "role": "member" }))).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body["token"].as_str().unwrap().to_string()
    };
    // The runbook makes a stand-in Owner this way with passwords off: a new account still can.
    let token = invite("new@example.com").await;
    let r = accept(&s, &token, PASSWORD).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let token = invite("new@example.com").await;
    let r = accept(&s, &token, PASSWORD).await;
    assert_eq!((r.status, r.code()), (403, "password_auth_disabled"), "{}", r.text);
}

/// Failures from one address don't keep an account's owner out from another.
#[tokio::test]
async fn someone_elses_failures_keep_no_one_out() {
    let s = server(Mode::Hosted).await;
    s.signup("owner@example.com").await;
    for i in 0..7 {
        s.login(ELSEWHERE, "owner@example.com", &format!("a-wrong-password-{i}")).await;
    }
    assert_eq!(s.login(ELSEWHERE, "owner@example.com", PASSWORD).await.status, 429, "that address is locked out");
    let r = s.login(HOME, "owner@example.com", PASSWORD).await;
    assert_eq!(r.status, 200, "{}", r.text);
}

/// Only the failures since the last success count.
#[tokio::test]
async fn signing_in_starts_the_count_again() {
    let s = server(Mode::Hosted).await;
    s.signup("p@example.com").await;
    for round in 0..3 {
        for i in 0..4 {
            assert_eq!(s.login(HOME, "p@example.com", &format!("a-typo-{i}")).await.status, 401);
        }
        let r = s.login(HOME, "p@example.com", PASSWORD).await;
        assert_eq!(r.status, 200, "round {round}: {}", r.text);
    }
}

// ─── API keys ───────────────────────────────────────────────────────────────

/// Revoking is for good. Unblocking, switching on and rotating a revoked key all say so.
#[tokio::test]
async fn a_revoked_key_stays_revoked() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (id, secret) = owner.key(&s, "generate").await;
    assert_eq!(s.bearer(&secret, "GET", "/v1/models", None).await.status, 200);
    let view = owner.call(&s, "GET", &format!("/v1/keys/{id}"), None).await.body;
    assert_eq!((&view["status"], &view["revoked_at"]), (&json!("active"), &Value::Null), "{view}");

    assert_eq!(owner.call(&s, "DELETE", &format!("/v1/keys/{id}"), None).await.status, 200);
    for (method, path, body) in [
        ("POST", format!("/v1/keys/{id}/unblock"), None),
        ("PATCH", format!("/v1/keys/{id}"), Some(json!({ "is_active": true }))),
        ("POST", format!("/v1/keys/{id}/rotate"), None),
    ] {
        let r = owner.call(&s, method, &path, body).await;
        assert_eq!((r.status, r.code()), (409, "key_revoked"), "{method} {path}: {}", r.text);
    }
    assert_eq!(s.bearer(&secret, "GET", "/v1/models", None).await.status, 401, "the leaked secret stays dead");
    let view = owner.call(&s, "GET", &format!("/v1/keys/{id}"), None).await.body;
    assert_eq!((&view["status"], &view["is_active"]), (&json!("revoked"), &json!(false)), "{view}");
    assert!(view["revoked_at"].is_string(), "{view}");
    let list = owner.call(&s, "GET", "/v1/keys", None).await.body;
    assert_eq!((&list["data"][0]["status"], &list["data"][0]["revoked_at"]), (&json!("revoked"), &view["revoked_at"]), "{list}");
}

/// A block holds against the key's owner when somebody else made it.
#[tokio::test]
async fn a_keys_owner_cannot_lift_a_block_somebody_else_made() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let member = owner.bring_in(&s, "member@example.com", "member").await;
    let (id, secret) = member.key(&s, "generate").await;
    let works = async || s.bearer(&secret, "GET", "/v1/models", None).await.status == 200;
    let (block, unblock, key) = (format!("/v1/keys/{id}/block"), format!("/v1/keys/{id}/unblock"), format!("/v1/keys/{id}"));

    // Their own block is theirs to lift.
    assert_eq!(member.call(&s, "POST", &block, None).await.status, 200);
    assert!(!works().await);
    assert_eq!(member.call(&s, "POST", &unblock, None).await.status, 200);
    assert!(works().await);

    assert_eq!(owner.call(&s, "POST", &block, None).await.status, 200);
    let view = member.call(&s, "GET", &key, None).await.body;
    assert_eq!(view["status"], "blocked", "{view}");
    for (method, path, body) in [("POST", &unblock, None), ("PATCH", &key, Some(json!({ "is_active": true })))] {
        let r = member.call(&s, method, path, body).await;
        assert_eq!((r.status, r.code()), (403, "blocked_by_another"), "{method} {path}: {}", r.text);
    }
    // Blocking it themselves too doesn't make the block theirs.
    assert_eq!(member.call(&s, "POST", &block, None).await.status, 200);
    assert_eq!(member.call(&s, "POST", &unblock, None).await.status, 403);
    assert!(!works().await);
    assert_eq!(owner.call(&s, "POST", &unblock, None).await.status, 200);
    assert!(works().await);

    // The master key's block, which the runbook uses while an account is recovered, holds against its owner too.
    assert_eq!(s.bearer(MASTER, "POST", &block, None).await.status, 200);
    assert_eq!(member.call(&s, "POST", &unblock, None).await.status, 403);
}

/// What a caller lacks has the same code on every route: a permission of their role's, or a scope of the key's.
#[tokio::test]
async fn blocking_a_key_and_its_limits_say_what_the_caller_lacks_as_every_route_does() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let member = owner.bring_in(&s, "member@example.com", "member").await;
    let (id, _) = owner.key(&s, "generate").await;
    let (_, reader) = owner.key(&s, "generate,read").await;
    for (method, path, body) in
        [("POST", "block", None), ("POST", "unblock", None), ("PUT", "limits", Some(json!({}))), ("DELETE", "limits", None), ("POST", "limits/reset", None)]
    {
        let path = format!("/v1/keys/{id}/{path}");
        for (lacks, r) in
            [("forbidden_permission", member.call(&s, method, &path, body.clone()).await), ("forbidden_scope", s.bearer(&reader, method, &path, body).await)]
        {
            assert_eq!((r.status, r.code()), (403, lacks), "{method} {path}: {}", r.text);
        }
    }
}

/// Nobody lifts somebody else's block on their own key, unless nobody there outranks them: the Owner may, an Admin may not.
/// On the other's key each lifts any. The dashboard's crawl found the Owner told to "ask an Owner".
#[tokio::test]
async fn the_owner_lifts_any_block_and_an_admin_none_on_their_own_key() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let admin = owner.bring_in(&s, "admin@example.com", "admin").await;
    let pairs = [
        ("the Owner, their own key", &owner, &owner, &admin, true),
        ("the Owner, an Admin's key", &owner, &admin, &admin, true),
        ("an Admin, their own key", &admin, &admin, &owner, false),
        ("an Admin, the Owner's key", &admin, &owner, &owner, true),
    ];
    for (pair, asks, keys_owner, blocks, lifts) in pairs {
        let (id, secret) = keys_owner.key(&s, "generate").await;
        let (block, unblock, key) = (format!("/v1/keys/{id}/block"), format!("/v1/keys/{id}/unblock"), format!("/v1/keys/{id}"));
        for (method, path, body) in [("POST", &unblock, None), ("PATCH", &key, Some(json!({ "is_active": true })))] {
            for by_the_master_key in [false, true] {
                let blocked = if by_the_master_key { s.bearer(MASTER, "POST", &block, None).await } else { blocks.call(&s, "POST", &block, None).await };
                assert_eq!(blocked.status, 200, "{pair}: {}", blocked.text);
                let r = asks.call(&s, method, path, body.clone()).await;
                let works = s.bearer(&secret, "GET", "/v1/models", None).await.status == 200;
                assert_eq!(
                    (r.status, works),
                    if lifts { (200, true) } else { (403, false) },
                    "{pair}, {method}, the master key's block: {by_the_master_key}: {}",
                    r.text
                );
                if !lifts {
                    assert_eq!(r.code(), "blocked_by_another");
                    assert!(r.text.contains("ask the Owner or an Admin of its organization"), "{}", r.text);
                    assert_eq!(s.bearer(MASTER, "POST", &unblock, None).await.status, 200);
                }
            }
        }
    }
}

/// A Management key makes the keys it is for, as `docs/mcp/permissions.md` shows.
#[tokio::test]
async fn a_management_key_makes_the_keys_it_manages() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (_, management) = owner.key(&s, "read,admin").await;
    for body in [json!({ "name": "ai", "scopes": "generate" }), json!({ "name": "defaults" })] {
        let r = s.bearer(&management, "POST", "/v1/keys", Some(body.clone())).await;
        assert_eq!(r.status, 201, "{body}: {}", r.text);
    }
    // A key that may not manage keys still makes none.
    let (_, ai) = owner.key(&s, "generate,read").await;
    assert_eq!(s.bearer(&ai, "POST", "/v1/keys", Some(json!({ "name": "x" }))).await.status, 403);
}

/// A hosted deployment's tenants use their keys whether or not it has a master key.
#[tokio::test]
async fn hosted_keys_work_without_a_master_key() {
    let s = server_with(Mode::Hosted, None, |_| {}).await;
    let owner = s.signup("owner@example.com").await;
    let (_, secret) = owner.key(&s, "generate").await;
    let r = s.bearer(&secret, "GET", "/v1/models", None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(s.bearer("sk_live_no_such_key", "GET", "/v1/models", None).await.status, 401);
    assert_eq!(s.send(HOME, "GET", "/v1/models", None, &[]).await.status, 401);
}

// ─── Organizations, and who belongs to them ─────────────────────────────────

/// The org and the app a single-tenant deployment runs on can't be deleted.
#[tokio::test]
async fn the_deployments_own_org_and_app_cannot_be_deleted() {
    let s = server(Mode::SingleTenant).await;
    let owner = s.signup("owner@example.com").await;
    for (path, code) in [(format!("/v1/orgs/{DEFAULT_ORG}"), "cannot_delete_default_org"), (format!("/v1/apps/{DEFAULT_APP}"), "cannot_delete_default_app")] {
        for (who, r) in [("the Owner", owner.call(&s, "DELETE", &path, None).await), ("the master key", s.bearer(MASTER, "DELETE", &path, None).await)] {
            assert_eq!((r.status, r.code()), (409, code), "{who} deleting {path}: {}", r.text);
        }
    }
    let made = s.bearer(MASTER, "POST", "/v1/videos/generations", Some(json!({ "model": "mock/video-gen", "prompt": "a wave" }))).await;
    assert_eq!(made.status, 200, "{}", made.text);
    // An app made since is anyone's to delete, as before.
    let app = owner.call(&s, "POST", &format!("/v1/orgs/{DEFAULT_ORG}/apps"), Some(json!({ "name": "web" }))).await.body["id"].as_str().unwrap().to_string();
    assert_eq!(owner.call(&s, "DELETE", &format!("/v1/apps/{app}"), None).await.status, 204);
}

/// Anyone but the Owner may leave.
#[tokio::test]
async fn members_and_viewers_may_leave() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let mut people = Vec::new();
    for role in ["admin", "member", "viewer"] {
        people.push((role, owner.bring_in(&s, &format!("{role}@example.com"), role).await));
    }
    let path = |who: &Person| format!("/v1/orgs/{}/members/{}", owner.org, who.id);
    let (_, member) = &people[1];
    let r = member.call(&s, "DELETE", &path(&people[2].1), None).await;
    assert_eq!((r.status, r.code()), (403, "forbidden_permission"), "a member removes no one else: {}", r.text);
    for (role, person) in &people {
        let r = person.call(&s, "DELETE", &path(person), None).await;
        assert_eq!(r.status, 204, "a {role} leaving: {}", r.text);
        assert_eq!(s.db.get_membership(&owner.org, &person.id).await.unwrap(), None);
    }
    let r = owner.call(&s, "DELETE", &path(&owner), None).await;
    assert_eq!((r.status, r.code()), (400, "cannot_remove_owner"), "{}", r.text);
}

/// Accounts design §4.9, item 7: a deactivated account joins nothing.
#[tokio::test]
async fn a_deactivated_account_accepts_no_invitation() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let gone = s.signup("gone@example.com").await;
    let token = owner.invite(&s, "gone@example.com", "member").await;
    s.db.update_user(&gone.id, None, Some(false), None).await.unwrap();
    let r = accept(&s, &token, PASSWORD).await;
    assert_eq!((r.status, r.code()), (400, "account_inactive"), "{}", r.text);
    assert_eq!(s.db.get_membership(&owner.org, &gone.id).await.unwrap(), None, "no membership");
    assert_eq!(s.db.list_unused_invitations(&owner.org, chrono::Utc::now(), 1, 100).await.unwrap().0.len(), 1, "the invitation still stands");
}

/// A person who is signed in joins with the account they have: no password again, and no second session.
#[tokio::test]
async fn a_signed_in_person_accepts_an_invitation_as_they_are() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (pat, eve) = (s.signup("pat@example.com").await, s.signup("eve@example.com").await);
    let token = owner.invite(&s, "pat@example.com", "member").await;
    let accept = format!("/v1/account/invitations/{token}/accept");

    let r = eve.call(&s, "POST", &accept, None).await;
    assert_eq!((r.status, r.code()), (403, "email_mismatch"), "somebody else's: {}", r.text);
    let (_, key) = pat.key(&s, "generate").await;
    let r = s.bearer(&key, "POST", &accept, None).await;
    assert_eq!((r.status, r.code()), (403, "session_required"), "a key: {}", r.text);
    let r = s.send(HOME, "POST", &accept, None, &[("cookie", &pat.cookies)]).await;
    assert_eq!((r.status, r.code()), (403, "csrf_error"), "from another site: {}", r.text);

    let sessions = s.count("SELECT COUNT(*) FROM sessions").await;
    let r = pat.call(&s, "POST", &accept, None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!((&r.body["id"], &r.body["role"]), (&json!(owner.org), &json!("member")), "{}", r.text);
    assert_eq!((s.count("SELECT COUNT(*) FROM sessions").await, r.cookie("litegen_session")), (sessions, None), "the session she has");
    let orgs = pat.call(&s, "GET", "/v1/orgs", None).await.body;
    assert!(orgs.as_array().unwrap().contains(&r.body), "listed as it was answered: {orgs}");

    let r = pat.call(&s, "POST", &accept, None).await;
    assert_eq!((r.status, r.code()), (400, "invitation_already_used"), "{}", r.text);
    let r = pat.call(&s, "POST", "/v1/account/invitations/no-such-token/accept", None).await;
    assert_eq!((r.status, r.code()), (404, "invitation_not_found"), "{}", r.text);
    let late = owner.invite(&s, "eve@example.com", "member").await;
    s.sql("UPDATE invitations SET expires_at = '2026-01-01T00:00:00+00:00' WHERE used_at IS NULL").await;
    let r = eve.call(&s, "POST", &format!("/v1/account/invitations/{late}/accept"), None).await;
    assert_eq!((r.status, r.code()), (400, "invitation_expired"), "{}", r.text);
}

/// An invitation and a reset link stop working when they run out, and change nothing then. Without the check, a
/// link left in an old chat would still set a password.
#[tokio::test]
async fn an_expired_invitation_or_reset_link_changes_nothing() {
    let s = server(Mode::SingleTenant).await;
    let owner = s.signup("owner@example.com").await;
    let member = owner.bring_in(&s, "member@example.com", "member").await;
    let invitation = owner.invite(&s, "late@example.com", "member").await;
    let r = owner.call(&s, "POST", &format!("/v1/users/{}/password-reset", member.id), None).await;
    let link = r.body["token"].as_str().unwrap_or_else(|| panic!("a link: {}", r.text)).to_string();
    s.sql("UPDATE invitations SET expires_at = '2026-01-01T00:00:00+00:00' WHERE used_at IS NULL").await;
    s.sql("UPDATE password_resets SET expires_at = '2026-01-01T00:00:00+00:00'").await;
    let everyone = async || {
        let mut counts = Vec::new();
        for table in ["users", "organization_members", "sessions"] {
            counts.push(s.count(&format!("SELECT COUNT(*) FROM {table}")).await);
        }
        counts
    };
    let before = everyone().await;
    let r = accept(&s, &invitation, PASSWORD).await;
    assert_eq!((r.status, r.code(), r.cookie("litegen_session")), (400, "invitation_expired", None), "{}", r.text);
    let r = s.send(HOME, "POST", "/v1/auth/password-reset/confirm", Some(json!({ "token": link, "new_password": "another-long-password-2" })), &[]).await;
    assert_eq!((r.status, r.code()), (400, "token_expired"), "{}", r.text);
    assert_eq!(everyone().await, before, "no account, no membership, and nobody signed in or out");
    assert!(signs_in(&s, "member@example.com").await, "with the password they had");
}

/// Accounts design §4.9 (item 12): ownership goes only to someone who can sign in, in every org.
#[tokio::test]
async fn ownership_goes_only_to_an_active_member() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let member = owner.bring_in(&s, "member@example.com", "member").await;
    s.db.update_user(&member.id, None, Some(false), None).await.unwrap();
    let r = owner.call(&s, "POST", &format!("/v1/orgs/{}/transfer-owner", owner.org), Some(json!({ "new_owner_user_id": member.id }))).await;
    assert_eq!((r.status, r.code()), (400, "user_inactive"), "{}", r.text);
    assert_eq!(s.db.get_membership(&owner.org, &owner.id).await.unwrap(), Some(Role::Owner));
}

/// An org's model pool says whether it limits anything, so "none" can be said too.
#[tokio::test]
async fn an_orgs_pool_says_whether_it_limits_anything() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let pool = format!("/v1/orgs/{}/allowed-models", owner.org);
    let app = owner.call(&s, "GET", &format!("/v1/orgs/{}/apps", owner.org), None).await.body[0]["id"].as_str().unwrap().to_string();
    let app_access = format!("/v1/apps/{app}/allowed-models");
    let listed = async || owner.call(&s, "GET", "/v1/models", None).await.body["data"].as_array().unwrap().len();
    let generate = async || owner.call(&s, "POST", "/v1/images/generations", Some(json!({ "model": "mock/image-gen", "prompt": "a fox" }))).await;

    assert_eq!(owner.call(&s, "GET", &pool, None).await.body, json!({ "mode": "all", "models": [] }), "a new org allows every model");
    let every = listed().await;
    assert!(every > 100, "{every}");
    // An app may pick from every model while the org limits none.
    let r = owner.call(&s, "PUT", &app_access, Some(json!({ "mode": "select", "models": ["mock/image-gen"] }))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(owner.call(&s, "PUT", &app_access, Some(json!({ "mode": "all" }))).await.status, 200);

    let r = owner.call(&s, "PUT", &pool, Some(json!({ "mode": "select", "models": [] }))).await;
    assert_eq!((r.status, &r.body), (200, &json!({ "mode": "select", "models": [] })));
    assert_eq!(listed().await, 0, "no model");
    assert_eq!(generate().await.code(), "model_not_allowed");
    let r = owner.call(&s, "PUT", &app_access, Some(json!({ "mode": "select", "models": ["mock/image-gen"] }))).await;
    assert_eq!((r.status, r.code()), (400, "model_not_in_org_pool"), "{}", r.text);

    // Without `mode`, as before: a list is what it allows, and an empty one allows everything.
    let r = owner.call(&s, "PUT", &pool, Some(json!({ "models": ["mock/image-gen"] }))).await;
    assert_eq!(r.body, json!({ "mode": "select", "models": ["mock/image-gen"] }), "{}", r.text);
    assert_eq!((listed().await, generate().await.status), (1, 200));
    let r = owner.call(&s, "PUT", &pool, Some(json!({ "models": [] }))).await;
    assert_eq!(r.body, json!({ "mode": "all", "models": [] }), "{}", r.text);
    assert_eq!(listed().await, every);
    let r = owner.call(&s, "PUT", &pool, Some(json!({ "mode": "some", "models": [] }))).await;
    assert_eq!((r.status, r.code()), (400, "invalid_mode"), "{}", r.text);
}

/// An org's own vendor key is kept under the name its generations look up and in a shape the vendor's adapter
/// reads, or refused. Kept otherwise, it would never be used: the org's work would go on running on the gateway's key,
/// with nothing to say so.
#[tokio::test]
async fn an_orgs_vendor_key_is_kept_only_where_a_generation_finds_it() {
    let s = server_with_a_secrets_key(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let path = format!("/v1/orgs/{}/provider-credentials", owner.org);
    let save =
        async |provider: &str, credentials: Value| owner.call(&s, "POST", &path, Some(json!({ "provider": provider, "credentials": credentials }))).await;
    for (provider, credentials, status, code) in [
        ("OpenAI", json!({ "api_key": "sk-1" }), 404, "provider_not_found"),
        ("open-ai", json!({ "api_key": "sk-1" }), 404, "provider_not_found"),
        ("", json!({ "api_key": "sk-1" }), 400, "invalid_provider"),
        ("openai", json!({ "key": "sk-1" }), 400, "credentials_incomplete"),
        ("openai", json!({ "api_key": "" }), 400, "credentials_incomplete"),
        ("openai", json!({ "api_keys": [{ "key": "" }] }), 400, "credentials_incomplete"),
        ("openai", json!("sk-1"), 400, "credentials_incomplete"),
        // Bedrock's calls are signed: a bearer key is no use to it, nor half a pair.
        ("bedrock", json!({ "api_key": "sk-1" }), 400, "credentials_incomplete"),
        ("bedrock", json!({ "credential_sets": [{ "key_id": "AKIA" }] }), 400, "credentials_incomplete"),
        // What stands beside the key can't work: every generation on it would be refused.
        ("alibaba", json!({ "api_key": "sk-1", "region": "cn-bejing" }), 400, "credentials_incomplete"),
        ("alibaba", json!({ "api_key": "sk-1", "region": "eu-central-1" }), 400, "credentials_incomplete"),
        ("alibaba", json!({ "api_key": "sk-1", "workspace_id": "llm.example.com/" }), 400, "credentials_incomplete"),
        ("bedrock", json!({ "key_id": "AKIA", "key_secret": "s", "s3_output_uri": "my-bucket" }), 400, "credentials_incomplete"),
    ] {
        let r = save(provider, credentials.clone()).await;
        assert_eq!((r.status, r.code()), (status, code), "{provider} {credentials}: {}", r.text);
    }
    let named = save("OpenAI", json!({ "api_key": "sk-1" })).await;
    assert!(named.text.contains("bedrock") && named.text.contains("openai"), "the refusal lists the providers there are: {}", named.text);
    let abroad = save("alibaba", json!({ "api_key": "sk-1", "region": "cn-bejing" })).await;
    assert!(abroad.text.contains("cn-beijing") && abroad.text.contains("cn-bejing"), "the refusal lists the regions there are: {}", abroad.text);
    let shaped = save("bedrock", json!({})).await;
    assert!(shaped.text.contains("credential_sets") && shaped.text.contains("key_secret"), "and what this one takes: {}", shaped.text);
    for (provider, credentials) in [
        ("openai", json!({ "api_key": "sk-1" })),
        ("fal", json!({ "api_keys": [{ "key": "k-1", "weight": 2 }, { "key": "k-2" }] })),
        ("bedrock", json!({ "key_id": "AKIA", "key_secret": "s", "region": "us-east-1" })),
        ("hunyuan", json!({ "credential_sets": [{ "key_id": "AKID", "key_secret": "s" }] })),
        ("alibaba", json!({ "api_key": "sk-1", "region": "eu-central-1", "workspace_id": "llm-1" })),
        ("bedrock", json!({ "key_id": "AKIA", "key_secret": "s", "s3_output_uri": "s3://my-bucket/clips" })),
    ] {
        let r = save(provider, credentials).await;
        assert_eq!(r.status, 200, "{provider}: {}", r.text);
    }
    let kept = owner.call(&s, "GET", &path, None).await.body;
    let mut names: Vec<&str> = kept.as_array().unwrap().iter().filter_map(|c| c["provider"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["alibaba", "bedrock", "fal", "hunyuan", "openai"]);
}

/// What stands beside a vendor's keys (a region, a workspace, the bucket its
/// videos go to) is named by `GET /v1/providers`, so that a form can ask for
/// it, and shown with the stored key, so that storing new keys needn't lose
/// it. No key is.
#[tokio::test]
async fn what_stands_beside_an_orgs_vendor_keys_is_asked_for_and_shown() {
    let s = server_with_a_secrets_key(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let path = format!("/v1/orgs/{}/provider-credentials", owner.org);
    let providers = owner.call(&s, "GET", "/v1/providers", None).await.body;
    let asked = |provider: &str| -> Vec<(String, bool)> {
        let entry = providers.as_array().unwrap().iter().find(|p| p["name"] == provider).unwrap();
        let settings = entry["settings"].as_array().unwrap_or_else(|| panic!("{entry}"));
        settings.iter().map(|f| (f["key"].as_str().unwrap().to_string(), f["secret"].as_bool().unwrap() || !f["optional"].as_bool().unwrap())).collect()
    };
    let named = |keys: &[&str]| keys.iter().map(|k| (k.to_string(), false)).collect::<Vec<_>>();
    assert_eq!(asked("alibaba"), named(&["region", "workspace_id"]), "none is secret or required");
    assert_eq!(asked("bedrock"), named(&["s3_output_uri"]));
    assert_eq!(asked("openai"), []);

    for (provider, credentials, beside) in [
        (
            "alibaba",
            json!({ "api_keys": [{ "key": "sk-one-1111" }], "region": "cn-beijing", "workspace_id": "llm-1" }),
            json!({ "region": "cn-beijing", "workspace_id": "llm-1" }),
        ),
        (
            "bedrock",
            json!({ "credential_sets": [{ "key_id": "AKIA2222", "key_secret": "sk-two" }], "s3_output_uri": "s3://their-bucket/videos" }),
            json!({ "s3_output_uri": "s3://their-bucket/videos" }),
        ),
        // Nobody asks for these, so what they are is anybody's guess.
        ("openai", json!({ "api_key": "sk-three-3333", "note": "sk-kept-by-mistake" }), json!({})),
    ] {
        let stored = owner.call(&s, "POST", &path, Some(json!({ "provider": provider, "credentials": credentials }))).await;
        assert_eq!((stored.status, &stored.body["settings"]), (200, &beside), "{provider}: {}", stored.text);
        let listed = owner.call(&s, "GET", &path, None).await;
        let entry = listed.body.as_array().unwrap().iter().find(|c| c["provider"] == provider).unwrap().clone();
        assert_eq!(entry["settings"], beside, "{provider}: {entry}");
        assert!(!listed.text.contains("sk-") && !listed.text.contains("AKIA"), "{}", listed.text);
    }
    // Without them the next keys go without.
    let r = owner.call(&s, "POST", &path, Some(json!({ "provider": "alibaba", "credentials": { "api_key": "sk-four-4444" } }))).await;
    assert_eq!((r.status, &r.body["settings"]), (200, &json!({})), "{}", r.text);
}

/// A setting that can't work is refused, not kept: a quota below nothing, a model litegen doesn't have, a store
/// it doesn't write to. A model named twice is named once.
#[tokio::test]
async fn settings_that_cannot_work_are_refused() {
    let s = server_with_a_secrets_key(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let put = async |path: &str, body: Value| owner.call(&s, "PUT", path, Some(body)).await;

    let r = owner.call(&s, "POST", "/v1/keys", Some(json!({ "name": "k", "token_quota": -5 }))).await;
    assert_eq!((r.status, r.code()), (400, "invalid_limits"), "{}", r.text);
    let r = owner.call(&s, "POST", "/v1/keys", Some(json!({ "name": "k", "token_quota": 0 }))).await;
    assert_eq!(r.status, 201, "0 lets nothing be spent, as a budget of 0 does: {}", r.text);
    let key = format!("/v1/keys/{}", r.body["id"].as_str().unwrap());
    let r = owner.call(&s, "PATCH", &key, Some(json!({ "token_quota": -0.01 }))).await;
    assert_eq!((r.status, r.code()), (400, "invalid_limits"), "{}", r.text);
    assert_eq!(owner.call(&s, "GET", &key, None).await.body["token_quota"], json!(0.0));

    let pool = format!("/v1/orgs/{}/allowed-models", owner.org);
    let r = put(&pool, json!({ "models": ["mock/image-gen", "mock/image-gem"] })).await;
    assert_eq!((r.status, r.code()), (400, "unknown_model"), "{}", r.text);
    assert!(r.text.contains("mock/image-gem"), "{}", r.text);
    assert_eq!(owner.call(&s, "GET", &pool, None).await.body, json!({ "mode": "all", "models": [] }), "nothing changed");
    // One the catalog had when it was chosen may stay, so the list can still be edited.
    s.sql(&format!("INSERT INTO org_allowed_models (org_id, model_id) VALUES ('{}', 'gone/model')", owner.org)).await;
    let r = put(&pool, json!({ "models": ["gone/model", "mock/image-gen", "mock/image-gen"] })).await;
    assert_eq!((r.status, &r.body["models"]), (200, &json!(["gone/model", "mock/image-gen"])), "{}", r.text);

    let app = owner.call(&s, "GET", &format!("/v1/orgs/{}/apps", owner.org), None).await.body[0]["id"].as_str().unwrap().to_string();
    let allowed = format!("/v1/apps/{app}/allowed-models");
    let r = put(&allowed, json!({ "mode": "select", "models": ["mock/image-gen", "mock/image-gen"] })).await;
    assert_eq!((r.status, &r.body["models"]), (200, &json!(["mock/image-gen"])), "{}", r.text);
    let r = put(&allowed, json!({ "mode": "select", "models": ["mock/image-gem"] })).await;
    assert_eq!((r.status, r.code()), (400, "unknown_model"), "{}", r.text);

    let storage = format!("/v1/apps/{app}/storage");
    let bucket = |backend: &str| json!({ "backend": backend, "bucket_name": "b", "access_key_id": "AKIAEXAMPLE1234", "secret_access_key": "x" });
    let r = put(&storage, bucket("gcs")).await;
    assert_eq!((r.status, r.code()), (400, "invalid_backend"), "{}", r.text);
    for nowhere in ["cdn.example.com", "javascript:alert(1)"] {
        let mut body = bucket("s3");
        body["custom_public_url"] = json!(nowhere);
        let r = put(&storage, body).await;
        assert_eq!((r.status, r.code()), (400, "invalid_public_url"), "{nowhere}: {}", r.text);
    }
    let mut body = bucket("s3");
    body["custom_public_url"] = json!("https://cdn.example.com/files");
    let r = put(&storage, body).await;
    assert_eq!((r.status, &r.body["custom_public_url"]), (200, &json!("https://cdn.example.com/files")), "{}", r.text);
}

/// The master key acts on any org, so it is told when there is none by that id: not an empty list, a 500 or an
/// invitation to nowhere.
#[tokio::test]
async fn an_org_that_is_not_there_is_not_found() {
    let s = server_with_a_secrets_key(Mode::Hosted).await;
    for (method, path, body) in [
        ("GET", "", None),
        ("PATCH", "", Some(json!({ "name": "n" }))),
        ("DELETE", "", None),
        ("GET", "/members", None),
        ("POST", "/members", Some(json!({ "email": "a@example.com", "role": "member" }))),
        ("GET", "/invitations", None),
        ("GET", "/apps", None),
        ("POST", "/apps", Some(json!({ "name": "web" }))),
        ("GET", "/provider-credentials", None),
        ("POST", "/provider-credentials", Some(json!({ "provider": "openai", "credentials": { "api_key": "sk-1" } }))),
        ("GET", "/allowed-models", None),
        ("PUT", "/allowed-models", Some(json!({ "models": ["mock/image-gen"] }))),
        ("POST", "/transfer-owner", Some(json!({ "new_owner_user_id": "nobody" }))),
    ] {
        let r = s.bearer(MASTER, method, &format!("/v1/orgs/00000000-0000-0000-0000-0000000000ff{path}"), body).await;
        assert_eq!((r.status, r.code()), (404, "org_not_found"), "{method} {path}: {}", r.text);
    }
    assert_eq!(s.count("SELECT COUNT(*) FROM invitations").await, 0);
}

/// A key that ends in the middle of a character gets a hint, not a panic.
#[tokio::test]
async fn a_pasted_key_with_odd_characters_is_stored() {
    let s = server_with_a_secrets_key(Mode::SingleTenant).await;
    let owner = s.signup("owner@example.com").await;
    let r = owner
        .call(
            &s,
            "POST",
            &format!("/v1/orgs/{DEFAULT_ORG}/provider-credentials"),
            Some(json!({ "provider": "openai", "credentials": { "api_key": "sk-••••••••" } })),
        )
        .await;
    assert_eq!((r.status, &r.body["display_hint"]), (200, &json!("…••••")), "{}", r.text);
    let r = owner
        .call(
            &s,
            "PUT",
            &format!("/v1/apps/{DEFAULT_APP}/storage"),
            Some(json!({ "bucket_name": "b", "access_key_id": "AKIA••••••••", "secret_access_key": "x" })),
        )
        .await;
    assert_eq!((r.status, &r.body["access_key_id_hint"]), (200, &json!("…••••")), "{}", r.text);
}

/// Every administrative change is in the audit log.
#[tokio::test]
async fn every_administrative_change_is_audited() {
    let s = server_with_a_secrets_key(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let org = owner.org.clone();
    let app = owner.call(&s, "POST", &format!("/v1/orgs/{org}/apps"), Some(json!({ "name": "web" }))).await.body["id"].as_str().unwrap().to_string();
    let changes = [
        ("PATCH", format!("/v1/orgs/{org}"), Some(json!({ "name": "Renamed" }))),
        ("PATCH", format!("/v1/apps/{app}"), Some(json!({ "name": "Renamed" }))),
        ("PUT", format!("/v1/orgs/{org}/allowed-models"), Some(json!({ "models": ["mock/image-gen"] }))),
        ("PUT", format!("/v1/apps/{app}/allowed-models"), Some(json!({ "mode": "select", "models": ["mock/image-gen"] }))),
        (
            "PUT",
            format!("/v1/apps/{app}/storage"),
            Some(json!({ "bucket_name": "stolen", "region": "eu-west-1", "access_key_id": "AKIAEXAMPLE1234", "secret_access_key": "the-secret" })),
        ),
        ("DELETE", format!("/v1/apps/{app}/storage"), None),
    ];
    for (method, path, body) in changes {
        let r = owner.call(&s, method, &path, body).await;
        assert!((200..300).contains(&r.status), "{method} {path}: {}", r.text);
    }
    let want = [
        "org.app.create",
        "org.update",
        "org.app.update",
        "org.allowed_models.update",
        "app.allowed_models.update",
        "app.storage.update",
        "app.storage.delete",
    ];
    let mut log = Value::Null;
    for _ in 0..100 {
        log = owner.call(&s, "GET", "/v1/audit?per_page=100", None).await.body;
        let actions: Vec<&str> = log["data"].as_array().unwrap().iter().filter_map(|e| e["action"].as_str()).collect();
        if want.iter().all(|w| actions.contains(w)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let entries = log["data"].as_array().unwrap();
    for action in want {
        let entry = entries.iter().find(|e| e["action"] == action).unwrap_or_else(|| panic!("no {action} in {log}"));
        assert_eq!(entry["actor_label"], "owner@example.com", "{entry}");
    }
    let storage = entries.iter().find(|e| e["action"] == "app.storage.update").unwrap().to_string();
    assert!(storage.contains("stolen") && !storage.contains("the-secret"), "the bucket, never the secret: {storage}");
}

/// Two people, or two clicks, giving an organization or an application the same name at the same moment each get one.
#[tokio::test]
async fn names_alike_at_the_same_moment_are_no_error() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let apps = format!("/v1/orgs/{}/apps", owner.org);
    for path in ["/v1/orgs", apps.as_str()] {
        let made = futures::future::join_all((0..6).map(|_| owner.call(&s, "POST", path, Some(json!({ "name": "Acme" }))))).await;
        let mut slugs = Vec::new();
        for r in &made {
            assert_eq!(r.status, 200, "{path}: {}", r.text);
            slugs.push(r.body["slug"].as_str().unwrap());
        }
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), made.len(), "{path}: {slugs:?}");
    }
}

// ─── Sessions ───────────────────────────────────────────────────────────────

/// The session list tells sessions apart, says which one is asking, and leaves out the ones that ended.
#[tokio::test]
async fn the_session_list_tells_sessions_apart() {
    let s = server(Mode::Hosted).await;
    let first = s.signup("p@example.com").await;
    let sign_in = json!({ "email": "p@example.com", "password": PASSWORD });
    let r = s.send(ELSEWHERE, "POST", "/v1/auth/login", Some(sign_in.clone()), &[("user-agent", "Firefox/200 (a test)")]).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let r = s.send(HOME, "POST", "/v1/auth/login", Some(sign_in), &[("user-agent", "Chrome/200 (a test)")]).await;
    assert_eq!(r.status, 200, "{}", r.text);
    // Chrome's has run out since.
    s.sql("UPDATE sessions SET expires_at = '2026-01-01T00:00:00+00:00' WHERE id = (SELECT id FROM sessions ORDER BY created_at DESC LIMIT 1)").await;

    let list = first.call(&s, "GET", "/v1/account/sessions", None).await.body;
    let rows: Vec<_> = list.as_array().unwrap().iter().map(|r| (r["ip"].as_str(), r["user_agent"].as_str(), r["current"].as_bool())).collect();
    assert_eq!(rows, [(Some("198.51.100.7"), Some("Firefox/200 (a test)"), Some(false)), (Some("203.0.113.5"), None, Some(true))], "{list}");
}

/// Whoever runs the gateway can end a stolen key for good, whichever organization it belongs to. The master key could only
/// block one, and in hosted mode the account it was stolen from is its organization's Owner, who lifts any block.
#[tokio::test]
async fn the_master_key_revokes_a_key_of_any_organization() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (id, key) = owner.key(&s, "generate,read").await;
    assert_eq!(s.bearer(&key, "GET", "/v1/generations", None).await.status, 200);
    let r = s.bearer(MASTER, "DELETE", &format!("/v1/keys/{id}"), None).await;
    assert_eq!((r.status, r.body["revoked"].as_bool()), (200, Some(true)), "{}", r.text);
    assert_eq!(s.bearer(&key, "GET", "/v1/generations", None).await.status, 401);
    let r = owner.call(&s, "POST", &format!("/v1/keys/{id}/unblock"), None).await;
    assert_eq!((r.status, r.code()), (409, "key_revoked"), "and nobody switches it on again: {}", r.text);
    // Its organization reads who did it. The log is written beside the answer.
    for tries in 1.. {
        let log = owner.call(&s, "GET", "/v1/audit?action=key.revoke", None).await;
        if log.body["data"][0]["target_id"] == *id {
            break;
        }
        assert!(tries < 250, "{}", log.text);
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// A session in use is kept, in the browser too: once a day its seven days start again, and its cookies are sent
/// with them. Renewed only in its last day, one used on Friday was over on Monday.
#[tokio::test]
async fn a_session_in_use_renews_its_cookies() {
    let s = server(Mode::Hosted).await;
    let p = s.signup("p@example.com").await;
    let r = p.call(&s, "GET", "/v1/auth/me", None).await;
    assert!(!r.headers.contains_key("set-cookie"), "days left: nothing to renew");
    let soon = (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
    s.sql(&format!("UPDATE sessions SET expires_at = '{soon}'")).await;
    let r = p.call(&s, "GET", "/v1/auth/me", None).await;
    let renewed = format!("litegen_session={}; litegen_csrf={}", r.cookie("litegen_session").unwrap_or_default(), r.cookie("litegen_csrf").unwrap_or_default());
    assert_eq!(renewed, p.cookies, "the same session, for another seven days");
    let friday = (chrono::Utc::now() + chrono::Duration::hours(63)).to_rfc3339();
    s.sql(&format!("UPDATE sessions SET expires_at = '{friday}'")).await;
    let r = p.call(&s, "GET", "/v1/auth/me", None).await;
    assert!(r.cookie("litegen_session").is_some(), "signed in on Monday, used on Friday: it lasts over the weekend");
    let r = p.call(&s, "GET", "/v1/auth/me", None).await;
    assert!(!r.headers.contains_key("set-cookie"), "renewed a moment ago");
    // Signing out just then clears the cookies, and doesn't renew them.
    s.sql(&format!("UPDATE sessions SET expires_at = '{soon}'")).await;
    let r = p.call(&s, "POST", "/v1/auth/logout", None).await;
    let set: Vec<_> = r.headers.get_all("set-cookie").iter().map(|v| v.to_str().unwrap()).collect();
    assert!(set.len() == 2 && set.iter().all(|c| c.contains("Max-Age=0")), "{set:?}");
}

/// A change takes the CSRF token of the session that sends it, not merely a token. If only its presence were
/// checked, any page that can add a header could act for whoever is signed in.
#[tokio::test]
async fn a_change_takes_the_sessions_own_csrf_token() {
    let s = server(Mode::Hosted).await;
    let (pat, eve) = (s.signup("pat@example.com").await, s.signup("eve@example.com").await);
    let rename = async |token: Option<&str>| {
        let mut headers = vec![("cookie", pat.cookies.as_str())];
        headers.extend(token.map(|t| ("x-csrf-token", t)));
        s.send(HOME, "PATCH", &format!("/v1/orgs/{}", pat.org), Some(json!({ "name": "Renamed" })), &headers).await
    };
    for wrong in [None, Some(""), Some("made-up"), Some(eve.csrf.as_str())] {
        let r = rename(wrong).await;
        assert_eq!((r.status, r.code()), (403, "csrf_error"), "{wrong:?}: {}", r.text);
    }
    assert_eq!(rename(Some(&pat.csrf)).await.status, 200);
}

/// A sign-in's cookie is out of reach of scripts, goes over HTTPS only, and stays behind when another site's
/// page posts here. Scripts read the CSRF token's, which is what it is for.
#[tokio::test]
async fn a_sign_ins_cookies_are_kept_from_scripts_and_plain_http() {
    let s = server(Mode::Hosted).await;
    s.signup("p@example.com").await;
    let r = s.login(HOME, "p@example.com", PASSWORD).await;
    let set: Vec<&str> = r.headers.get_all("set-cookie").iter().map(|v| v.to_str().unwrap()).collect();
    let attributes = |name: &str| {
        let cookie = set.iter().find(|c| c.starts_with(&format!("{name}="))).unwrap_or_else(|| panic!("{name} in {set:?}"));
        let mut attributes: Vec<&str> = cookie.split("; ").skip(1).collect();
        attributes.sort_unstable();
        attributes
    };
    assert_eq!(attributes("litegen_session"), ["HttpOnly", "Max-Age=604800", "Path=/", "SameSite=Lax", "Secure"]);
    assert_eq!(attributes("litegen_csrf"), ["Max-Age=604800", "Path=/", "SameSite=Lax", "Secure"]);
}

/// A browser throws a `Secure` cookie away that came over plain HTTP, and the sign-in with it. On its own computer no
/// network lies between, so there the cookie does without; the page says where it is by its `Origin`.
#[tokio::test]
async fn a_sign_in_lasts_where_a_browser_would_throw_its_cookies_away() {
    let sign_in = |s: Server, headers: Vec<(&'static str, &'static str)>| async move {
        let r = s.send(HOME, "POST", "/v1/auth/login", Some(json!({ "email": "p@example.com", "password": PASSWORD })), &headers).await;
        assert_eq!(r.status, 200, "{}", r.text);
        let secure: Vec<bool> = r.headers.get_all("set-cookie").iter().map(|v| v.to_str().unwrap().ends_with("; Secure")).collect();
        assert!(secure.len() == 2 && secure[0] == secure[1], "{:?}", r.headers);
        (s, secure[0])
    };
    let mut s = server(Mode::Hosted).await;
    s.signup("p@example.com").await;
    for (headers, secure) in [
        (vec![("origin", "http://localhost:4000")], false),
        (vec![("origin", "http://127.0.0.1:5173")], false),
        (vec![("origin", "http://[::1]:4000")], false),
        // A `GET` has no Origin, but says the page it came from.
        (vec![("referer", "http://localhost:4000/login?next=%2Fkeys")], false),
        (vec![("origin", "https://app.example.com")], true),
        (vec![("origin", "https://localhost:4000")], true),
        (vec![], true),
        // Over a network, and nobody has said that this one is to be trusted.
        (vec![("origin", "http://10.1.2.3:4000")], true),
        (vec![("origin", "http://localhost.example.com")], true),
        (vec![("origin", "null")], true),
        // Whatever sent it there, the page is the Origin's.
        (vec![("origin", "https://app.example.com"), ("referer", "http://localhost:4000/")], true),
    ] {
        let said = format!("{headers:?}");
        let (back, got) = sign_in(s, headers).await;
        assert_eq!(got, secure, "{said}");
        s = back;
    }

    // An operator who names a plain address has said so themselves. One of this computer says nothing about where it is
    // opened from: it is what the shipped compose file sets.
    for (address, secure) in
        [("http://10.1.2.3:4000", false), ("http://litegen.lan", false), ("https://app.example.com/api", true), ("http://127.0.0.1:4000", true)]
    {
        let s = server_with(Mode::Hosted, Some(MASTER), |c| c.server.public_base_url = Some(address.into())).await;
        s.signup("p@example.com").await;
        assert_eq!(sign_in(s, vec![]).await.1, secure, "{address}");
    }
}

/// A database that can't answer is a 500 to retry, never a verdict on the caller.
#[tokio::test]
async fn a_database_error_is_not_told_as_something_else() {
    let s = server(Mode::SingleTenant).await;
    let owner = s.signup("owner@example.com").await;
    let headers = [("cookie", owner.cookies.as_str()), ("x-litegen-org-id", DEFAULT_ORG)];
    for (table, method, path, body) in [
        ("sessions", "GET", "/v1/auth/me", None),
        ("organizations", "GET", "/v1/auth/me", None),
        ("login_attempts", "POST", "/v1/auth/login", Some(json!({ "email": "owner@example.com", "password": PASSWORD }))),
        ("users", "POST", "/v1/auth/login", Some(json!({ "email": "owner@example.com", "password": PASSWORD }))),
        ("password_resets", "POST", "/v1/auth/password-reset/confirm", Some(json!({ "token": "t", "new_password": PASSWORD }))),
    ] {
        s.sql(&format!("ALTER TABLE {table} RENAME TO {table}_away")).await;
        let r = s.send(HOME, method, path, body, &headers).await;
        s.sql(&format!("ALTER TABLE {table}_away RENAME TO {table}")).await;
        assert_eq!((r.status, r.code()), (500, "internal_error"), "{path} without {table}: {}", r.text);
        assert!(!r.text.contains(table), "the database's own words stay in the log: {}", r.text);
    }
}

/// A route for people tells a key that it wants a person (403), and keeps 401 for credentials that are no good:
/// told 401, a client reports a key that works as invalid.
#[tokio::test]
async fn a_key_on_a_persons_route_is_not_called_invalid() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (_, key) = owner.key(&s, "generate,read,admin").await;
    let org = format!("/v1/orgs/{}", owner.org);
    let (members, apps) = (format!("{org}/members"), format!("{org}/apps"));
    for (method, path, body, master_may) in [
        ("GET", "/v1/auth/me", None, false),
        ("GET", "/v1/auth/csrf", None, false),
        ("GET", "/v1/orgs", None, false),
        ("POST", "/v1/orgs", Some(json!({ "name": "n" })), false),
        ("GET", "/v1/account", None, false),
        ("PATCH", "/v1/account", Some(json!({ "current_password": PASSWORD, "new_password": PASSWORD })), false),
        ("GET", "/v1/account/sessions", None, false),
        ("DELETE", "/v1/account/sessions/x", None, false),
        ("GET", "/v1/oauth/requests/x", None, false),
        ("POST", "/v1/oauth/requests/x/deny", None, false),
        ("GET", org.as_str(), None, true),
        ("GET", members.as_str(), None, true),
        ("GET", apps.as_str(), None, true),
    ] {
        let r = s.bearer(&key, method, path, body.clone()).await;
        assert_eq!((r.status, r.code()), (403, "session_required"), "{method} {path} with a key: {}", r.text);
        let r = s.bearer(MASTER, method, path, body.clone()).await;
        assert_eq!((r.status, r.code()), if master_may { (200, "") } else { (403, "session_required") }, "{method} {path} with the master key: {}", r.text);
        let r = s.bearer("sk_live_no_such_key", method, path, body).await;
        assert_eq!((r.status, r.code()), (401, "authentication_error"), "{method} {path} with no good key: {}", r.text);
    }
    let r = s.bearer(&key, "GET", "/v1/oauth/grants", None).await;
    assert_eq!((r.status, r.code()), (403, "session_required"), "a person's apps, with a key: {}", r.text);
}

/// A 404 names what isn't there, and so does every other refusal: told `not_found_error` for each, a client can't tell
/// a generation it has wrong from one whose file is gone.
#[tokio::test]
async fn a_refusal_names_what_it_is_about() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (id, key) = owner.key(&s, "generate,read,admin").await;
    let hooked = owner.call(&s, "PATCH", &format!("/v1/keys/{id}"), Some(json!({ "webhook_url": "https://8.8.8.8/hook" }))).await;
    assert_eq!(hooked.status, 200, "a key with nowhere to send is refused before its deliveries are looked at: {}", hooked.text);
    let made = s.bearer(&key, "POST", "/v1/images/generations", Some(json!({ "model": "mock/image-gen", "prompt": "a fox" }))).await;
    assert_eq!(made.status, 200, "{}", made.text);
    let listed = s.bearer(&key, "GET", "/v1/generations", None).await;
    let finished = format!("/v1/generations/{}", listed.body["data"][0]["id"].as_str().unwrap_or_else(|| panic!("{}", listed.text)));
    let (no_file, redeliver) = (format!("{finished}/assets/9"), format!("/v1/keys/{id}/webhook-deliveries/whd-nope/redeliver"));
    let cancel = json!({ "status": "cancelled" });
    for (method, path, body, want) in [
        ("GET", "/v1/generations/nope", None, (404, "generation_not_found")),
        ("PATCH", "/v1/generations/nope", Some(cancel.clone()), (404, "generation_not_found")),
        ("PATCH", finished.as_str(), Some(cancel), (409, "generation_finished")),
        ("GET", "/v1/generations/nope/assets/0", None, (404, "generation_not_found")),
        ("GET", no_file.as_str(), None, (404, "asset_not_found")),
        ("GET", "/v1/videos/nope", None, (404, "generation_not_found")),
        ("GET", "/v1/models3d/nope", None, (404, "generation_not_found")),
        ("GET", "/v1/logs/nope", None, (404, "log_not_found")),
        ("GET", "/v1/logs/nope/artifact", None, (404, "artifact_not_found")),
        ("GET", "/v1/logs?metadata.a%20b=x", None, (400, "invalid_metadata_key")),
        ("POST", redeliver.as_str(), None, (404, "delivery_not_found")),
    ] {
        let r = s.bearer(&key, method, path, body).await;
        assert_eq!((r.status, r.code()), want, "{method} {path}: {}", r.text);
    }
}

/// What isn't there has one code, whichever route is asked, and one field has one name to anybody who uses the
/// other route's.
#[tokio::test]
async fn neighbouring_routes_use_the_same_words() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let key = "/v1/keys/00000000-0000-0000-0000-00000000000a";
    for (method, path) in [
        ("GET", key.to_string()),
        ("DELETE", key.to_string()),
        ("GET", format!("{key}/limits")),
        ("GET", format!("{key}/webhook-deliveries")),
        ("GET", format!("{key}/webhook-deliveries/wh-1")),
        ("POST", format!("{key}/test-webhook")),
    ] {
        let r = owner.call(&s, method, &path, None).await;
        assert_eq!((r.status, r.code()), (404, "key_not_found"), "{method} {path}: {}", r.text);
    }
    let r = owner.call(&s, "GET", "/v1/models/no/such-model", None).await;
    assert_eq!((r.status, r.code()), (404, "model_not_found"), "{}", r.text);
    for path in ["/v1/keys", "/v1/stats", "/v1/generations"] {
        let r = s.bearer(MASTER, "GET", path, None).await;
        assert_eq!((r.status, r.code()), (403, "no_active_org"), "{path}: {}", r.text);
    }

    let heir = owner.bring_in(&s, "heir@example.com", "admin").await;
    let r = owner.call(&s, "POST", &format!("/v1/orgs/{}/transfer-owner", owner.org), Some(json!({ "new_owner_id": heir.id }))).await;
    assert_eq!(r.status, 204, "{}", r.text);
    let s = server(Mode::SingleTenant).await;
    let owner = s.signup("owner@example.com").await;
    let heir = owner.bring_in(&s, "heir@example.com", "admin").await;
    let r = owner.call(&s, "POST", "/v1/users/transfer-owner", Some(json!({ "new_owner_user_id": heir.id }))).await;
    assert_eq!(r.status, 204, "{}", r.text);
}

// ─── What the API says about itself ─────────────────────────────────────────

/// The OpenAPI document says how to authenticate, and which operations need it, as the router has it.
#[tokio::test]
async fn the_openapi_document_says_which_operations_need_credentials() {
    let s = server(Mode::Hosted).await;
    let doc = s.send(HOME, "GET", "/openapi.json", None, &[]).await.body;
    let schemes = doc["components"]["securitySchemes"].as_object().expect("security schemes");
    assert_eq!(schemes["api_key"]["scheme"], "bearer", "{schemes:?}");
    assert_eq!((&schemes["session"]["in"], &schemes["session"]["name"]), (&json!("cookie"), &json!("litegen_session")));
    let everywhere = &doc["security"];
    let mut wrong = Vec::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let security = op.get("security").unwrap_or(everywhere);
            // `[]` or an empty requirement: no credentials.
            let public = security.as_array().is_some_and(|s| s.iter().all(|r| r.as_object().is_some_and(|r| r.is_empty())));
            let uri = path
                .replace("{*", "{")
                .split('/')
                .map(|p| if p.starts_with('{') { "00000000-0000-0000-0000-00000000000a" } else { p })
                .collect::<Vec<_>>()
                .join("/");
            // Each from an address of its own, so no limit answers first.
            let from = [10, 1, (wrong.len() % 250) as u8, (uri.len() % 250) as u8];
            let body = matches!(method.as_str(), "post" | "put" | "patch").then(|| json!({}));
            let r = s.send(from, &method.to_uppercase(), &uri, body, &[]).await;
            let asked = r.status == 401 && r.code() == "authentication_error";
            if asked == public {
                wrong.push(format!(
                    "{method} {path}: documented as {}, answered {} {}",
                    if public { "public" } else { "needing credentials" },
                    r.status,
                    r.code()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Asked for by the dashboard: which kind of deployment this is, and whom a person may act on, from the rule the
/// server applies.
#[tokio::test]
async fn the_api_says_the_mode_and_whom_a_person_outranks() {
    for (mode, name) in [(Mode::Hosted, "hosted"), (Mode::SingleTenant, "single_tenant")] {
        let s = server(mode).await;
        assert_eq!(s.send(HOME, "GET", "/v1/auth/config", None, &[]).await.body["mode"], name);
    }
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let outranks = async |p: &Person| {
        let me = p.call(&s, "GET", "/v1/auth/me", None).await.body;
        me["orgs"].as_array().unwrap().iter().find(|o| o["id"] == owner.org.as_str()).unwrap()["outranks"].clone()
    };
    assert_eq!(outranks(&owner).await, json!(["admin", "member", "viewer"]));
    let admin = owner.bring_in(&s, "admin@example.com", "admin").await;
    assert_eq!(outranks(&admin).await, json!(["member", "viewer"]));
    let member = owner.bring_in(&s, "member@example.com", "member").await;
    assert_eq!(outranks(&member).await, json!([]));
    assert_eq!(member.email, "member@example.com");
}

/// The smallest body that `schema` takes: what it requires.
fn smallest(doc: &Value, schema: &Value) -> Value {
    if let Some(name) = schema["$ref"].as_str() {
        return smallest(doc, &doc["components"]["schemas"][name.trim_start_matches("#/components/schemas/")]);
    }
    if let Some(parts) = schema["allOf"].as_array() {
        let mut whole = json!({});
        for part in parts {
            whole.as_object_mut().unwrap().extend(smallest(doc, part).as_object().cloned().unwrap_or_default());
        }
        return whole;
    }
    if let Some(one) = schema["enum"].get(0) {
        return one.clone();
    }
    match schema["type"].as_str() {
        Some("string") => json!("x"),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(true),
        Some("array") => json!([]),
        _ => {
            let required = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
            Value::Object(required.map(|field| (field.to_string(), smallest(doc, &schema["properties"][field]))).collect())
        }
    }
}

/// On a hosted gateway its settings, and the accounts of all organizations, are the operator's. The refusals named a
/// "gateway admin" and a permission `platform_admin`, which nobody can be or be given.
#[tokio::test]
async fn what_is_the_operators_alone_says_that_it_takes_the_master_key() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let (_, key) = owner.key(&s, "generate,read,admin").await;
    for (method, path, body) in [
        ("GET", "/v1/admin/settings", None),
        ("GET", "/v1/admin/providers", None),
        ("GET", "/v1/users", None),
        ("DELETE", "/v1/users/nobody", None),
        ("DELETE", "/v1/cache", None),
        ("PUT", "/v1/admin/routes", Some(json!({ "routes": [] }))),
    ] {
        for (who, r) in [("an Owner", owner.call(&s, method, path, body.clone()).await), ("a key", s.bearer(&key, method, path, body.clone()).await)] {
            let says = r.body["error"]["message"].as_str().unwrap_or_default();
            assert!(r.status == 403 && says.contains("master key"), "{who}, {method} {path}: {}", r.text);
        }
    }
}

/// Without its only application an organization can have no keys. Its Owner read "No active organization", of one they were
/// looking at.
#[tokio::test]
async fn an_organization_without_an_application_says_that_it_lacks_one() {
    let s = server(Mode::Hosted).await;
    let owner = s.signup("owner@example.com").await;
    let app = owner.call(&s, "GET", "/v1/auth/me", None).await.body["active_app"].as_str().expect("an app").to_string();
    let r = owner.call(&s, "DELETE", &format!("/v1/apps/{app}"), None).await;
    assert_eq!(r.status, 204, "{}", r.text);
    for (method, body) in [("POST", Some(json!({ "name": "for the shop" }))), ("GET", None)] {
        let r = owner.call(&s, method, "/v1/keys", body).await;
        assert_eq!((r.status, r.code()), (403, "no_active_app"), "{method}: {}", r.text);
        assert!(r.text.contains(&format!("POST /v1/orgs/{}/apps", owner.org)), "{method}: {}", r.text);
        // The operator's key acts in no organization at all.
        assert_eq!(s.bearer(MASTER, method, "/v1/keys", Some(json!({ "name": "x" }))).await.code(), "no_active_org");
    }
    let r = owner.call(&s, "POST", &format!("/v1/orgs/{}/apps", owner.org), Some(json!({ "name": "Shop" }))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let r = owner.call(&s, "POST", "/v1/keys", Some(json!({ "name": "for the shop" }))).await;
    assert!(r.status < 300, "as soon as it has one: {}", r.text);
}

/// What is refused around the handlers is in the document too, so that a generated client has a type for it: a key without
/// the scope that an operation takes, a person whose role doesn't allow it, and a key that has asked too often.
#[tokio::test]
async fn the_openapi_document_has_the_refusals_of_a_scope_a_role_and_a_limit() {
    use std::collections::{BTreeMap, BTreeSet};
    let mut doc = Value::Null;
    let mut refusals: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        let s = server(mode).await;
        let owner = s.signup("owner@example.com").await;
        let people = [owner.bring_in(&s, "member@example.com", "member").await, owner.bring_in(&s, "viewer@example.com", "viewer").await];
        let mut keys = vec![MASTER.to_string()];
        for scopes in ["generate", "read", "admin"] {
            keys.push(owner.key(&s, scopes).await.1);
        }
        // Whose application or key it is comes before what the caller may do with it.
        let (spare, _) = owner.key(&s, "read").await;
        let app_of = async |person: &Person| person.call(&s, "GET", "/v1/auth/me", None).await.body["active_app"].as_str().expect("an app").to_string();
        let app = app_of(&owner).await;
        let anothers_app = if mode == Mode::Hosted { app_of(&s.signup("stranger@example.com").await).await } else { app.clone() };
        let (id, asked_enough) = owner.key(&s, "generate,read,admin").await;
        let r = owner.call(&s, "PATCH", &format!("/v1/keys/{id}"), Some(json!({ "rpm_limit": 1 }))).await;
        assert_eq!(r.status, 200, "{}", r.text);
        // One request, and ten questions about its jobs.
        s.bearer(&asked_enough, "GET", "/v1/auth/key", None).await;
        for _ in 0..11 {
            s.bearer(&asked_enough, "GET", "/v1/generations/none", None).await;
        }
        doc = s.send(HOME, "GET", "/openapi.json", None, &[]).await.body;
        for (path, item) in doc["paths"].as_object().unwrap() {
            for (method, op) in item.as_object().unwrap() {
                // For whoever has a key or is signed in, as most are. A sign-out would be the end of asking.
                if op.get("security").is_some_and(|own| *own != doc["security"]) || path == "/v1/auth/logout" {
                    continue;
                }
                let of_no_other = |path: String| {
                    let parts = path.split('/').map(|part| if part.starts_with('{') { "00000000-0000-0000-0000-00000000000a" } else { part });
                    parts.collect::<Vec<_>>().join("/")
                };
                let its_own = path.replace("/v1/apps/{app_id}", &format!("/v1/apps/{app}")).replace("/v1/keys/{id}", &format!("/v1/keys/{spare}"));
                let uri = of_no_other(its_own.replace("/v1/orgs/{id}", &format!("/v1/orgs/{}", owner.org)));
                // The same of another organization, where the address or the query names one.
                let elsewhere = match () {
                    () if path.starts_with("/v1/orgs/{id}") => Some(of_no_other(path.clone())),
                    () if path.starts_with("/v1/apps/{app_id}") => Some(of_no_other(path.replace("/v1/apps/{app_id}", &format!("/v1/apps/{anothers_app}")))),
                    () if op["parameters"].as_array().is_some_and(|fields| fields.iter().any(|field| field["in"] == "query" && field["name"] == "org_id")) => {
                        Some(format!("{uri}?org_id=somebody-elses"))
                    }
                    () => None,
                };
                let body =
                    Some(&op["requestBody"]["content"]["application/json"]["schema"]).filter(|schema| !schema.is_null()).map(|schema| smallest(&doc, schema));
                let answers = refusals.entry((path.clone(), method.clone())).or_default();
                let verb = method.to_uppercase();
                for key in &keys {
                    let r = s.bearer(key, &verb, &uri, body.clone()).await;
                    answers.extend((r.status == 403).then(|| r.code().to_string()));
                }
                for person in &people {
                    let r = person.call(&s, &verb, &uri, body.clone()).await;
                    answers.extend((r.status == 403).then(|| r.code().to_string()));
                }
                if let Some(elsewhere) = elsewhere {
                    for r in [s.bearer(&keys[3], &verb, &elsewhere, body.clone()).await, people[1].call(&s, &verb, &elsewhere, body.clone()).await] {
                        answers.extend((r.status == 403).then(|| r.code().to_string()));
                    }
                }
                let r = s.bearer(&asked_enough, &verb, &uri, body).await;
                assert_eq!((r.status, r.code()), (429, "rate_limit_exceeded"), "{method} {path}, by a key at its limit: {}", r.text);
            }
        }
        for person in &people {
            assert_eq!(person.call(&s, "GET", "/v1/auth/me", None).await.status, 200, "{} asked all of it", person.email);
        }
    }
    let mut wrong = Vec::new();
    for ((path, method), answers) in &refusals {
        let said = |status: &str| doc["paths"][path][method]["responses"][status]["description"].as_str().unwrap_or_default().to_string();
        for code in answers.iter().filter(|code| !said("403").contains(&format!("`{code}`"))) {
            wrong.push(format!("{method} {path}: answers 403 `{code}`, and its 403 is documented as {:?}", said("403")));
        }
        if said("403").contains("`forbidden_scope`") && !answers.contains("forbidden_scope") {
            wrong.push(format!("{method} {path}: is documented to refuse a scope, and refuses {answers:?}"));
        }
        if !said("429").contains("`rate_limit_exceeded`") {
            wrong.push(format!("{method} {path}: has a limit, and its 429 is documented as {:?}", said("429")));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    assert!(refusals.len() >= 90, "{}", refusals.len());
}

/// An operation that no API key may call, whatever its scopes, says so in the document and in its refusal: whether it is
/// for a signed-in person alone, or takes the master key as well. The site said "Takes an API key" of forty that refuse one.
#[tokio::test]
async fn the_openapi_document_says_which_operations_take_no_api_key() {
    for mode in [Mode::Hosted, Mode::SingleTenant] {
        let s = server(mode).await;
        let owner = s.signup("owner@example.com").await;
        let (_, key) = owner.key(&s, "generate,read,admin").await;
        let (spare, _) = owner.key(&s, "read").await;
        let app = owner.call(&s, "GET", "/v1/auth/me", None).await.body["active_app"].as_str().expect("an app").to_string();
        // Somebody of that organization who may only look, and somebody of another one.
        let mut others = vec![owner.bring_in(&s, "viewer@example.com", "viewer").await];
        if mode == Mode::Hosted {
            others.push(s.signup("stranger@example.com").await);
        }
        let doc = s.send(HOME, "GET", "/openapi.json", None, &[]).await.body;
        assert_eq!(doc["components"]["securitySchemes"]["master_key"]["scheme"], "bearer", "{}", doc["components"]["securitySchemes"]);
        let (mut wrong, mut people, mut with_the_master_key) = (Vec::new(), 0, 0);
        for (path, item) in doc["paths"].as_object().unwrap() {
            for (method, op) in item.as_object().unwrap() {
                let security = op.get("security").unwrap_or(&doc["security"]);
                if security.as_array().is_some_and(Vec::is_empty) {
                    continue;
                }
                // The key asks about its own organization's things, so that nothing is refused but the key itself. The
                // master key, which would delete them, about what isn't there.
                let at = |its_own: bool| {
                    let mut before = "";
                    let parts = path.split('/').map(|part| {
                        let what = std::mem::replace(&mut before, part);
                        match what {
                            _ if !part.starts_with('{') => part,
                            "orgs" if its_own && !path.starts_with("/v1/admin/") => &owner.org,
                            "apps" if its_own => &app,
                            "users" | "members" if its_own => &owner.id,
                            "keys" if its_own => &spare,
                            _ => "00000000-0000-0000-0000-00000000000a",
                        }
                    });
                    parts.collect::<Vec<_>>().join("/")
                };
                let body =
                    Some(&op["requestBody"]["content"]["application/json"]["schema"]).filter(|schema| !schema.is_null()).map(|schema| smallest(&doc, schema));
                let refused = |r: &Reply| r.status == 403 && r.code() == "session_required";
                let by_key = s.bearer(&key, &method.to_uppercase(), &at(true), body.clone()).await;
                let by_master = s.bearer(MASTER, &method.to_uppercase(), &at(false), body.clone()).await;
                let takes = match (refused(&by_key), refused(&by_master)) {
                    (true, true) => json!([{ "session": [] }]),
                    (true, false) => json!([{ "master_key": [] }, { "session": [] }]),
                    (false, _) => doc["security"].clone(),
                };
                people += usize::from(refused(&by_master));
                with_the_master_key += usize::from(refused(&by_key) && !refused(&by_master));
                if *security != takes {
                    wrong.push(format!("{method} {path}: documented as {security}, and it takes {takes} (a key: {} {})", by_key.status, by_key.text));
                }
                if refused(&by_key) {
                    let says = by_key.body["error"]["message"].as_str().unwrap_or_default();
                    if says.contains("master key") == refused(&by_master) {
                        wrong.push(format!("{method} {path}: its refusal says {says:?}"));
                    }
                    let said = op["responses"]["403"]["description"].as_str().unwrap_or_default();
                    if !said.contains("session_required") {
                        wrong.push(format!("{method} {path}: its 403 is documented as {said:?}"));
                    }
                    let mut answers = vec![("the master key", by_master)];
                    for person in &others {
                        answers.push((person.email.as_str(), person.call(&s, &method.to_uppercase(), &at(true), body.clone()).await));
                    }
                    for (who, r) in answers.iter().filter(|(_, r)| r.status == 403 && !said.contains(&format!("`{}`", r.code()))) {
                        wrong.push(format!("{method} {path}: refuses {who} with `{}`, and its 403 is documented as {said:?}", r.code()));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} in {mode:?}:\n{}", wrong.len(), wrong.join("\n"));
        assert!(people >= 14 && with_the_master_key >= 37, "{people} for people alone, {with_the_master_key} for the master key too");
    }
}
