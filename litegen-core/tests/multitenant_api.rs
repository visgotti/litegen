//! Real-HTTP multi-tenant integration suite.
//!
//! Unlike the in-process `oneshot`/`axum-test` unit tests, every test here boots
//! the *real* server (`litegen::api::create_router` + `axum::serve`) on an
//! ephemeral `127.0.0.1:0` TCP port and drives it with a `reqwest` HTTP client
//! over the wire. Each test gets a fresh on-disk SQLite database (a tempfile, so
//! a single pooled connection sees a shared DB — `sqlite::memory:` would give
//! each pooled connection its own empty DB) and runs the server in HOSTED mode
//! with a master key + secrets key. No state is shared between tests.
//!
//! Cookies: `reqwest`'s `cookies` feature is NOT enabled in this crate's deps,
//! so this suite uses a tiny manual cookie jar (`Client`) that captures
//! `set-cookie` from responses and replays a `Cookie` header on later requests.

use std::sync::Arc;

use litegen::api::create_router;
use litegen::api::middleware::AppState;
use litegen::capabilities::CapabilityRegistry;
use litegen::config::{AppConfig, CacheGlobalConfig, DevFlags, Mode};
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::DatabaseStore;
use litegen::proxy::cache::GenerationCache;
use litegen::proxy::materializer::Materializer;
use litegen::proxy::registry::ProviderRegistry;
use litegen::proxy::router::ProxyRouter;

use serde_json::{json, Value};

const MASTER_KEY: &str = "test-master";
const MOCK_MODEL: &str = "mock/image-gen";
const PASSWORD: &str = "correct-horse-battery"; // >= 12 chars

// ─── Test app: real server on a real port + fresh DB ───────────────────────────

struct TestApp {
    base: String,
    // Keep the tempfile alive for the duration of the test; dropping it deletes
    // the backing SQLite file.
    _tmp: tempfile::NamedTempFile,
}

impl TestApp {
    fn db_path(&self) -> std::path::PathBuf {
        self._tmp.path().to_path_buf()
    }

    /// What the row of generation `id` notes for litegen itself, which no answer tells.
    async fn noted(&self, id: &str) -> Value {
        let url = format!("sqlite://{}?mode=rwc", self.db_path().display());
        let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
        let metadata: String = sqlx::query_scalar("SELECT metadata FROM generations WHERE id = ?").bind(id).fetch_one(&pool).await.expect("the row");
        pool.close().await;
        serde_json::from_str(&metadata).expect("JSON")
    }
}

async fn spawn_app() -> TestApp {
    spawn_app_with_providers(&[]).await
}

/// Like [`spawn_app`] but registers additional global provider instances beyond
/// the default `mock`. Each entry is `(name, config_json)` and is merged into
/// `AppConfig::providers` before `init_from_config`, so e.g. a real provider can
/// be pointed at a `wiremock` upstream. (Non-`mock` providers still need *some*
/// credential present, or `init_from_config` skips them — pass a placeholder
/// `api_key`; a per-app BYO credential overrides it per request.)
async fn spawn_app_with_providers(extra_providers: &[(&str, Value)]) -> TestApp {
    spawn_app_cfg(extra_providers, Some([7u8; 32])).await
}

/// Like [`spawn_app`] but with `secrets_key: None` — exercises the
/// `secrets_key_missing` error path in storage/credential handlers.
async fn spawn_app_no_secrets() -> TestApp {
    spawn_app_cfg(&[], None).await
}

/// Like [`spawn_app`], but an app's own bucket may be wiremock on 127.0.0.1
/// (the tests-only `storage_access.unchecked_app_storage_hosts`). A running
/// hosted litegen refuses a bucket inside the deployment.
async fn spawn_app_with_local_buckets() -> TestApp {
    spawn_app_cfg_with(&[], Some([7u8; 32]), |c| c.storage_access.unchecked_app_storage_hosts = true).await
}

async fn spawn_app_cfg(extra_providers: &[(&str, Value)], secrets_key: Option<[u8; 32]>) -> TestApp {
    spawn_app_cfg_with(extra_providers, secrets_key, |_| {}).await
}

/// [`spawn_app_cfg`] with `tweak` applied to the config before anything is built.
async fn spawn_app_cfg_with(extra_providers: &[(&str, Value)], secrets_key: Option<[u8; 32]>, tweak: impl FnOnce(&mut AppConfig)) -> TestApp {
    let tmp = tempfile::NamedTempFile::new().expect("tempfile");
    let url = format!("sqlite://{}?mode=rwc", tmp.path().display());
    let db: Arc<dyn DatabaseStore> = Arc::new(
        SqliteDatabase::connect(&url)
            .await
            .expect("connect + migrate sqlite"),
    );

    // Provider registry with the mock image+video providers registered (the mock
    // needs no credentials). `ProviderRegistry::new()` starts empty; the
    // `register_mock_*` helpers used by the in-crate unit tests are `#[cfg(test)]`
    // and so are NOT visible from an integration-test crate. Instead we register
    // the mock the public way: add a `mock` provider entry to the config and run
    // `init_from_config`, which has a credential-exempt `"mock"` arm.
    let mut app_config = AppConfig::default();
    tweak(&mut app_config);
    app_config.providers.insert(
        "mock".to_string(),
        serde_json::from_value(serde_json::json!({ "enabled": true }))
            .expect("mock provider config"),
    );
    for (name, cfg) in extra_providers {
        app_config.providers.insert(
            (*name).to_string(),
            serde_json::from_value(cfg.clone()).expect("extra provider config"),
        );
    }
    let provider_registry = Arc::new(ProviderRegistry::new());
    provider_registry.init_from_config(&app_config).await;

    let config = Arc::new(app_config);
    let cache = Arc::new(GenerationCache::new(&CacheGlobalConfig::default()));
    let router = Arc::new(ProxyRouter::new(provider_registry, cache, config));

    let materializer = Arc::new(Materializer::new());

    // Shipped capability registry lives at <repo>/models, i.e. CARGO_MANIFEST_DIR
    // (litegen-core) with the last component popped, then `models`. Mirrors the
    // `build_test_state()` recipe in src/api/handlers/mod.rs.
    let cap_registry =
        Arc::new(CapabilityRegistry::shipped());

    let state = Arc::new(AppState {
        router,
        db,
        master_key: Some(MASTER_KEY.to_string()),
        registry: cap_registry,
        materializer,
        rate_limiter: Arc::new(litegen::api::middleware::rate_limit::RateLimiter::new()),
        in_flight: Arc::new(litegen::api::middleware::backpressure::InFlightLimit::new(64)),
        oauth: litegen::auth::oauth::OAuthConfig::default(),
        mode: Mode::Hosted,
        allow_password: true,
        secrets_key,
        dev: DevFlags {
            expose_invite_tokens: true,
            expose_reset_tokens: true,
        },
    });

    // Cookies are sent over plaintext HTTP in tests; without this the `Secure`
    // attribute is harmless for our manual jar (we ignore attributes), but set
    // it anyway to mirror a realistic dev deployment.
    std::env::set_var("LITEGEN__COOKIE_INSECURE_DEV", "true");

    let app = create_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    TestApp {
        base: format!("http://{addr}"),
        _tmp: tmp,
    }
}

// ─── Minimal HTTP client with a manual cookie jar ──────────────────────────────

/// A thin wrapper over `reqwest::Client` that records `set-cookie` name=value
/// pairs and replays them as a `Cookie` header. `reqwest`'s built-in cookie
/// store is not compiled in (the `cookies` feature is off), so we do it by hand.
struct Client {
    http: reqwest::Client,
    base: String,
    cookies: std::collections::HashMap<String, String>,
}

struct Resp {
    status: u16,
    body: Value,
}

impl Client {
    fn new(base: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            base: base.to_string(),
            cookies: std::collections::HashMap::new(),
        }
    }

    fn cookie_header(&self) -> Option<String> {
        if self.cookies.is_empty() {
            return None;
        }
        Some(
            self.cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    fn capture_cookies(&mut self, resp: &reqwest::Response) {
        for hv in resp.headers().get_all("set-cookie").iter() {
            if let Ok(s) = hv.to_str() {
                // first segment is name=value; ignore attributes after ';'
                let first = s.split(';').next().unwrap_or("");
                if let Some((name, value)) = first.split_once('=') {
                    let name = name.trim().to_string();
                    let value = value.trim().to_string();
                    if value.is_empty() {
                        // Max-Age=0 clears the cookie.
                        self.cookies.remove(&name);
                    } else {
                        self.cookies.insert(name, value);
                    }
                }
            }
        }
    }

    async fn send(
        &mut self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
        extra_headers: &[(&str, &str)],
    ) -> Resp {
        let url = format!("{}{}", self.base, path);
        let mut req = self.http.request(method, &url);
        if let Some(c) = self.cookie_header() {
            req = req.header("cookie", c);
        }
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.expect("request send");
        self.capture_cookies(&resp);
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Resp { status, body }
    }

    async fn get(&mut self, path: &str) -> Resp {
        self.send(reqwest::Method::GET, path, None, &[]).await
    }
    async fn get_with(&mut self, path: &str, headers: &[(&str, &str)]) -> Resp {
        self.send(reqwest::Method::GET, path, None, headers).await
    }
    async fn post(&mut self, path: &str, body: Value) -> Resp {
        self.send(reqwest::Method::POST, path, Some(body), &[]).await
    }
    async fn post_with(&mut self, path: &str, body: Value, headers: &[(&str, &str)]) -> Resp {
        self.send(reqwest::Method::POST, path, Some(body), headers)
            .await
    }
    async fn delete(&mut self, path: &str, headers: &[(&str, &str)]) -> Resp {
        self.send(reqwest::Method::DELETE, path, None, headers).await
    }
    async fn put_with(&mut self, path: &str, body: Value, headers: &[(&str, &str)]) -> Resp {
        self.send(reqwest::Method::PUT, path, Some(body), headers).await
    }
    async fn patch_with(&mut self, path: &str, body: Value, headers: &[(&str, &str)]) -> Resp {
        self.send(reqwest::Method::PATCH, path, Some(body), headers).await
    }

    /// Fetch the CSRF token for the current session.
    async fn csrf(&mut self) -> String {
        let r = self.get("/v1/auth/csrf").await;
        assert_eq!(r.status, 200, "csrf fetch failed: {:?}", r.body);
        r.body["csrf_token"]
            .as_str()
            .expect("csrf_token string")
            .to_string()
    }
}

// ─── Helpers ───────────────────────────────────────────────────────────────────

fn unique_email(tag: &str) -> String {
    format!("{}-{}@example.com", tag, uuid::Uuid::new_v4())
}

/// Sign up (hosted mode), returning the active org id from `/v1/orgs`.
async fn signup(client: &mut Client, email: &str, org_name: &str) -> Resp {
    client
        .post(
            "/v1/auth/signup",
            json!({ "email": email, "password": PASSWORD, "org_name": org_name }),
        )
        .await
}

async fn first_org_id(client: &mut Client) -> String {
    let r = client.get("/v1/orgs").await;
    assert_eq!(r.status, 200, "list orgs failed: {:?}", r.body);
    r.body[0]["id"].as_str().expect("org id").to_string()
}

// ─── Test 1: signup creates an org + a default app ─────────────────────────────

#[tokio::test]
async fn signup_creates_org_and_app() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let email = unique_email("acme");

    let r = signup(&mut c, &email, "Acme").await;
    assert_eq!(r.status, 200, "signup failed: {:?}", r.body);
    // signup set the session cookie
    assert!(c.cookies.contains_key("litegen_session"), "session cookie not set");

    let orgs = c.get("/v1/orgs").await;
    assert_eq!(orgs.status, 200);
    let arr = orgs.body.as_array().expect("orgs array");
    assert_eq!(arr.len(), 1, "expected exactly one org: {:?}", orgs.body);
    assert_eq!(arr[0]["name"], "Acme");

    let org_id = arr[0]["id"].as_str().unwrap().to_string();
    let apps = c.get(&format!("/v1/orgs/{org_id}/apps")).await;
    assert_eq!(apps.status, 200, "list apps failed: {:?}", apps.body);
    let apps_arr = apps.body.as_array().expect("apps array");
    assert!(!apps_arr.is_empty(), "expected at least one app");
}

// ─── Test 2: two signups → isolated orgs ───────────────────────────────────────

#[tokio::test]
async fn two_signups_create_isolated_orgs() {
    let app = spawn_app().await;
    let mut a = Client::new(&app.base);
    let mut b = Client::new(&app.base);

    signup(&mut a, &unique_email("a"), "OrgA").await;
    signup(&mut b, &unique_email("b"), "OrgB").await;

    let a_orgs = a.get("/v1/orgs").await;
    let a_names: Vec<&str> = a_orgs
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["name"].as_str().unwrap())
        .collect();
    assert_eq!(a_names, vec!["OrgA"]);
    assert!(!a_names.contains(&"OrgB"), "A must not see B's org");

    let b_orgs = b.get("/v1/orgs").await;
    let b_names: Vec<&str> = b_orgs
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["name"].as_str().unwrap())
        .collect();
    assert_eq!(b_names, vec!["OrgB"]);
}

// ─── Test 3: CSRF required on mutating session requests ────────────────────────

#[tokio::test]
async fn session_csrf_required() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("csrf"), "CsrfOrg").await;

    // POST /v1/orgs is a mutating session route guarded by csrf_middleware.
    let no_token = c.post("/v1/orgs", json!({ "name": "Second" })).await;
    assert_eq!(
        no_token.status, 403,
        "expected 403 without CSRF token, got {} {:?}",
        no_token.status, no_token.body
    );

    let token = c.csrf().await;
    let with_token = c
        .post_with("/v1/orgs", json!({ "name": "Second" }), &[("x-csrf-token", &token)])
        .await;
    assert!(
        (200..300).contains(&with_token.status),
        "expected 2xx with CSRF token, got {} {:?}",
        with_token.status,
        with_token.body
    );
}

// ─── Test 4: key creation returns id + secret once; list never returns secret ──

#[tokio::test]
async fn create_key_returns_id_and_secret_once() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("keys"), "KeyOrg").await;
    let token = c.csrf().await;

    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "ci-key", "scopes": "generate,read" }),
            &[("x-csrf-token", &token)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);

    let public_id = created.body["public_id"].as_str().expect("public_id");
    let secret = created.body["key"].as_str().expect("key (secret)");
    assert!(
        public_id.starts_with("pk_live_"),
        "public_id should start pk_live_: {public_id}"
    );
    assert!(
        secret.starts_with("sk_live_"),
        "secret should start sk_live_: {secret}"
    );

    let list = c.get("/v1/keys").await;
    assert_eq!(list.status, 200, "list keys failed: {:?}", list.body);
    let data = list.body["data"].as_array().expect("data array");
    assert_eq!(data.len(), 1, "expected one key");
    let entry = &data[0];
    assert_eq!(entry["public_id"].as_str(), Some(public_id));
    assert!(entry.get("prefix").is_some(), "list entry should expose prefix");
    // The raw secret must NEVER appear in a list response.
    assert!(
        entry.get("key").is_none(),
        "list entry must not contain the raw secret: {entry:?}"
    );
    assert!(
        !list.body.to_string().contains(secret),
        "raw secret leaked in list response"
    );
}

// ─── Test 5: Bearer secret can generate ────────────────────────────────────────

#[tokio::test]
async fn bearer_secret_generates() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("gen"), "GenOrg").await;
    let token = c.csrf().await;

    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "gen-key", "scopes": "generate,read" }),
            &[("x-csrf-token", &token)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let secret = created.body["key"].as_str().unwrap().to_string();

    // A fresh client (no cookies) authenticated purely by Bearer secret.
    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(r.status, 200, "generation failed: {:?}", r.body);
}

// ─── Test 6: cross-tenant isolation (the crux) ─────────────────────────────────

#[tokio::test]
async fn cross_tenant_isolation() {
    let app = spawn_app().await;

    // Org A: signs up, creates a key, generates via the key.
    let mut a = Client::new(&app.base);
    signup(&mut a, &unique_email("orga"), "OrgA").await;
    let a_org_id = first_org_id(&mut a).await;
    let a_csrf = a.csrf().await;
    let a_key = a
        .post_with(
            "/v1/keys",
            json!({ "name": "a-key", "scopes": "generate,read" }),
            &[("x-csrf-token", &a_csrf)],
        )
        .await;
    assert_eq!(a_key.status, 201, "A create key failed: {:?}", a_key.body);
    let a_secret = a_key.body["key"].as_str().unwrap().to_string();
    let a_public_id = a_key.body["public_id"].as_str().unwrap().to_string();

    // A generates using its key (Bearer).
    let mut a_bearer = Client::new(&app.base);
    let a_bearer_hdr = format!("Bearer {a_secret}");
    let gen = a_bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "secret-a-prompt" }),
            &[("authorization", &a_bearer_hdr)],
        )
        .await;
    assert_eq!(gen.status, 200, "A generation failed: {:?}", gen.body);

    // Org B: separate tenant.
    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("orgb"), "OrgB").await;

    // B's key list must NOT include A's key.
    let b_keys = b.get("/v1/keys").await;
    assert_eq!(b_keys.status, 200, "B list keys failed: {:?}", b_keys.body);
    let b_key_data = b_keys.body["data"].as_array().unwrap();
    assert!(
        b_key_data
            .iter()
            .all(|k| k["public_id"].as_str() != Some(a_public_id.as_str())),
        "B must not see A's key: {:?}",
        b_keys.body
    );

    // B's generations list must be empty (cannot see A's generation). This is
    // deterministic regardless of A's async-persist timing.
    let b_gens = b.get("/v1/generations").await;
    assert_eq!(b_gens.status, 200, "B list generations failed: {:?}", b_gens.body);
    assert_eq!(
        b_gens.body["total"].as_u64(),
        Some(0),
        "B must not see any generations: {:?}",
        b_gens.body
    );

    // B sending A's org id via X-Litegen-Org-Id on a session request → 403
    // (B is not a member of A's org). The auth middleware validates membership.
    let cross = b
        .get_with("/v1/orgs", &[("x-litegen-org-id", a_org_id.as_str())])
        .await;
    assert_eq!(
        cross.status, 403,
        "B forging A's org id should be 403, got {} {:?}",
        cross.status, cross.body
    );
}

// ─── Test 7: invite flow + role enforcement ────────────────────────────────────

#[tokio::test]
async fn invite_and_role_enforcement() {
    let app = spawn_app().await;

    // Owner signs up.
    let mut owner = Client::new(&app.base);
    signup(&mut owner, &unique_email("owner"), "InviteOrg").await;
    let org_id = first_org_id(&mut owner).await;
    let owner_csrf = owner.csrf().await;

    // Owner invites a member; dev.expose_invite_tokens=true → token in `_dev_token`.
    let member_email = unique_email("member");
    let invite = owner
        .post_with(
            &format!("/v1/orgs/{org_id}/members"),
            json!({ "email": member_email, "role": "member" }),
            &[("x-csrf-token", &owner_csrf)],
        )
        .await;
    assert_eq!(invite.status, 200, "invite failed: {:?}", invite.body);
    let token = invite.body["_dev_token"]
        .as_str()
        .expect("dev invite token")
        .to_string();

    // Accept the invitation (creates the member account + a session).
    let mut member = Client::new(&app.base);
    let accept = member
        .post(
            &format!("/v1/auth/invitations/{token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await;
    assert_eq!(accept.status, 200, "accept invite failed: {:?}", accept.body);
    assert!(
        member.cookies.contains_key("litegen_session"),
        "member session cookie not set after accept"
    );

    // Member tries to invite another user → 403 (member lacks member:invite).
    let member_csrf = member.csrf().await;
    let member_invite = member
        .post_with(
            &format!("/v1/orgs/{org_id}/members"),
            json!({ "email": unique_email("nope"), "role": "member" }),
            &[("x-csrf-token", &member_csrf)],
        )
        .await;
    assert_eq!(
        member_invite.status, 403,
        "member inviting should be 403, got {} {:?}",
        member_invite.status, member_invite.body
    );

    // Owner can still invite.
    let owner_csrf2 = owner.csrf().await;
    let owner_invite = owner
        .post_with(
            &format!("/v1/orgs/{org_id}/members"),
            json!({ "email": unique_email("second"), "role": "member" }),
            &[("x-csrf-token", &owner_csrf2)],
        )
        .await;
    assert_eq!(
        owner_invite.status, 200,
        "owner inviting should succeed: {:?}",
        owner_invite.body
    );
}

// ─── Test 8: revoked key is rejected ───────────────────────────────────────────

#[tokio::test]
async fn revoked_key_rejected() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("revoke"), "RevokeOrg").await;
    let csrf = c.csrf().await;

    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "doomed", "scopes": "generate,read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let key_id = created.body["id"].as_str().expect("key id").to_string();
    let secret = created.body["key"].as_str().unwrap().to_string();

    // Sanity: the key works before revocation.
    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let before = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(before.status, 200, "pre-revoke generation failed: {:?}", before.body);

    // Revoke as the owner session (DELETE is CSRF-guarded).
    let csrf2 = c.csrf().await;
    let del = c
        .delete(&format!("/v1/keys/{key_id}"), &[("x-csrf-token", &csrf2)])
        .await;
    assert!(
        (200..300).contains(&del.status),
        "revoke failed: {} {:?}",
        del.status,
        del.body
    );

    // Bearer with the revoked secret → 401.
    let after = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(
        after.status, 401,
        "revoked key should be 401, got {} {:?}",
        after.status, after.body
    );
}

// ─── Test 9: hosted master key cannot read tenant data ─────────────────────────

#[tokio::test]
async fn hosted_master_key_cannot_read_tenant_data() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);

    // In hosted mode the master key is a platform admin bound to NO org/app, so
    // any tenant-scoped route returns 403 (no active organization). There is no
    // /v1/admin/* route in this build, so we just assert the 403 on /v1/keys.
    let master_hdr = format!("Bearer {MASTER_KEY}");
    let r = c
        .get_with("/v1/keys", &[("authorization", &master_hdr)])
        .await;
    assert_eq!(
        r.status, 403,
        "hosted master key should be 403 on tenant data, got {} {:?}",
        r.status, r.body
    );
}

// ─── Test 10: quota exhausted → 402 on the next request ────────────────────────
//
// The non-zero-cost `mock/expensive-image` model (base_cost_usd = $5.00 on the
// credential-free `mock` provider) lets us exercise the real quota path:
//   * `generate_image` RESERVES the estimated cost against the key BEFORE
//     dispatch (an atomic conditional charge), then settles to
//     the actual cost on success. A request whose cost would exceed the
//     remaining quota is rejected 402 up front — a single oversized request can
//     no longer slip through and overspend.
//   * A subsequent request with no quota left is rejected before anything it
//     names is read (`enforce::admit`).
// With token_quota = $5.00, exactly one $5 generation fits (0 + 5 ≤ 5); the
// second identical request cannot reserve ($5 + $5 > $5) and is rejected 402.

const MOCK_EXPENSIVE_MODEL: &str = "mock/expensive-image";

#[tokio::test]
async fn quota_exhausted_402() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("quota"), "QuotaOrg").await;
    let csrf = c.csrf().await;

    // A key with a $5.00 USD budget — room for exactly one $5 generation.
    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "quota-key", "token_quota": 5.0, "scopes": "generate,read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let secret = created.body["key"].as_str().unwrap().to_string();

    // Fresh cookieless client authenticated purely by Bearer secret.
    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let body = json!({ "model": MOCK_EXPENSIVE_MODEL, "prompt": "x" });

    // 1st request: reserves $5 (fits exactly), succeeds (200), settles to $5.
    let first = bearer
        .post_with("/v1/images/generations", body.clone(), &[("authorization", &bearer_hdr)])
        .await;
    assert_eq!(
        first.status, 200,
        "first generation should succeed (reserves $5 against a $5 quota): {} {:?}",
        first.status, first.body
    );

    // 2nd identical request: no quota left, rejected 402 before dispatch.
    let second = bearer
        .post_with("/v1/images/generations", body, &[("authorization", &bearer_hdr)])
        .await;
    assert_eq!(
        second.status, 402,
        "second generation should be 402 (quota exhausted), got {} {:?}",
        second.status, second.body
    );
}

// ─── A reservation holds the request's own price (3D doc §3G, L14) ─────────────
//
// `mock/priced-video` costs $0.10 a second at 720p (its default 5 s clip is
// $0.50) and $0.20 at 1080p. With $1.00 left, an 8 s 1080p clip ($1.60) is
// refused 402 before it runs — a flat base price would have let it through —
// while the default clip fits.

#[tokio::test]
async fn a_reservation_holds_the_requests_own_price() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("price"), "PriceOrg").await;
    let csrf = c.csrf().await;
    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "price-key", "token_quota": 1.0, "scopes": "generate,read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let secret = created.body["key"].as_str().unwrap().to_string();
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");

    let long = bearer
        .post_with(
            "/v1/videos/generations",
            json!({ "model": "mock/priced-video", "prompt": "x", "duration_seconds": 8.0, "resolution": "1080p" }),
            &[("authorization", &auth)],
        )
        .await;
    assert_eq!(long.status, 402, "$1.60 against $1.00 left: {} {:?}", long.status, long.body);
    let short = bearer
        .post_with("/v1/videos/generations", json!({ "model": "mock/priced-video", "prompt": "x" }), &[("authorization", &auth)])
        .await;
    assert_eq!(short.status, 200, "the default $0.50 clip fits: {} {:?}", short.status, short.body);
}

/// A row that cannot be read is never a pass to the router's in-flight job:
/// another tenant must not read a video because the database failed.
#[tokio::test]
async fn a_video_is_not_readable_across_tenants_when_its_row_cannot_be_read() {
    let app = spawn_app().await;
    let mut a = Client::new(&app.base);
    let (_, secret_a) = signup_app_and_key(&mut a, "vid-owner").await;
    let mut b = Client::new(&app.base);
    let (_, secret_b) = signup_app_and_key(&mut b, "vid-other").await;
    let mut owner = Client::new(&app.base);
    let started = owner
        .post_with("/v1/videos/generations", json!({ "model": "mock/video-gen", "prompt": "x" }), &[("authorization", &format!("Bearer {secret_a}"))])
        .await;
    assert_eq!(started.status, 200, "{:?}", started.body);
    let id = started.body["id"].as_str().unwrap().to_string();

    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
    sqlx::query("ALTER TABLE generations RENAME TO generations_away").execute(&pool).await.expect("hide the rows");
    pool.close().await;

    let mut other = Client::new(&app.base);
    let read = other.get_with(&format!("/v1/videos/{id}"), &[("authorization", &format!("Bearer {secret_b}"))]).await;
    assert_eq!(read.status, 500, "an unreadable row is an error, never another tenant's job: {:?}", read.body);
}

/// With a markup the charge is the marked-up price, so the reservation and
/// the limits hold that price too: a key can never be charged past its quota.
#[tokio::test]
async fn a_reservation_holds_the_marked_up_price_it_will_charge() {
    let app = spawn_app_cfg_with(&[], Some([7u8; 32]), |c| c.cost_markup_percent = 10.0).await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("markup"), "MarkupOrg").await;
    let csrf = c.csrf().await;
    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "markup-key", "token_quota": 0.52, "scopes": "generate,read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let auth = format!("Bearer {}", created.body["key"].as_str().unwrap());
    let mut bearer = Client::new(&app.base);
    let clip = bearer
        .post_with("/v1/videos/generations", json!({ "model": "mock/priced-video", "prompt": "x" }), &[("authorization", &auth)])
        .await;
    assert_eq!(clip.status, 402, "$0.50 + 10% = $0.55 against $0.52 left: {} {:?}", clip.status, clip.body);
}

// ─── Test 11: a read-only key cannot generate (scope enforcement) ──────────────
//
// `/v1/images/generations` sits behind a `check_scope(Scope::Generate)` layer; a
// key minted with only the `read` scope is rejected 403. A read route
// (`GET /v1/generations`, behind `check_scope(Scope::Read)`) is a positive
// control: the same key CAN reach it.

#[tokio::test]
async fn read_only_key_cannot_generate_403() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("readonly"), "ReadOnlyOrg").await;
    let csrf = c.csrf().await;

    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": "read-key", "scopes": "read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let secret = created.body["key"].as_str().unwrap().to_string();

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");

    // Negative: generate is blocked by the Generate-scope layer → 403.
    let gen = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(
        gen.status, 403,
        "read-only key must not generate, got {} {:?}",
        gen.status, gen.body
    );

    // Positive control: a read route is reachable with the read scope.
    let gens = bearer
        .get_with("/v1/generations", &[("authorization", &bearer_hdr)])
        .await;
    assert_eq!(
        gens.status, 200,
        "read-only key should reach a read route, got {} {:?}",
        gens.status, gens.body
    );
}

// ─── Test 12: forging another org's app id via header → 403 ────────────────────
//
// On every session request `auth_middleware` resolves the active app: if an
// `X-Litegen-App-Id` header is present it must belong to the active org,
// otherwise the request is rejected 403 (mod.rs:243-250). Client A (org A)
// sending B's app id — with no org header, so A's active org is its own — must
// be rejected because B's app does not belong to A's org.

#[tokio::test]
async fn app_id_forge_rejected() {
    let app = spawn_app().await;

    // Client A (org A).
    let mut a = Client::new(&app.base);
    signup(&mut a, &unique_email("forge-a"), "ForgeOrgA").await;

    // Client B (org B) — capture B's default app id.
    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("forge-b"), "ForgeOrgB").await;
    let b_org = first_org_id(&mut b).await;
    let b_apps = b.get(&format!("/v1/orgs/{b_org}/apps")).await;
    assert_eq!(b_apps.status, 200, "B list apps failed: {:?}", b_apps.body);
    let b_app_id = b_apps.body.as_array().expect("apps array")[0]["id"]
        .as_str()
        .expect("b app id")
        .to_string();

    // A sends B's app id on a session request (no org header → A's own org is
    // active). B's app does not belong to A's org → 403.
    let forged = a
        .get_with("/v1/orgs", &[("x-litegen-app-id", b_app_id.as_str())])
        .await;
    assert_eq!(
        forged.status, 403,
        "A forging B's app id should be 403, got {} {:?}",
        forged.status, forged.body
    );

    // Sanity: without the forged header A's own session works fine.
    let ok = a.get("/v1/orgs").await;
    assert_eq!(ok.status, 200, "A's own session should work: {:?}", ok.body);
}

// ─── Test 13: cross-tenant key detail is 404, never 403 or the key ─────────────
//
// `GET /v1/keys/{id}` returns 404 (not 403, not the key) when the key belongs to
// another org — the "indistinguishable from non-existent" path (mod.rs:1104).

#[tokio::test]
async fn cross_tenant_key_detail_404() {
    let app = spawn_app().await;

    // Client A creates a key; capture its uuid `id`.
    let mut a = Client::new(&app.base);
    signup(&mut a, &unique_email("ctd-a"), "CtdOrgA").await;
    let a_csrf = a.csrf().await;
    let a_key = a
        .post_with(
            "/v1/keys",
            json!({ "name": "a-detail-key", "scopes": "generate,read" }),
            &[("x-csrf-token", &a_csrf)],
        )
        .await;
    assert_eq!(a_key.status, 201, "A create key failed: {:?}", a_key.body);
    let a_key_id = a_key.body["id"].as_str().expect("key uuid id").to_string();

    // Client B (separate org) tries to read A's key by id → 404.
    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("ctd-b"), "CtdOrgB").await;
    let detail = b.get(&format!("/v1/keys/{a_key_id}")).await;
    assert_eq!(
        detail.status, 404,
        "B reading A's key should be 404 (indistinguishable), got {} {:?}",
        detail.status, detail.body
    );

    // A can still read its own key (positive control).
    let own = a.get(&format!("/v1/keys/{a_key_id}")).await;
    assert_eq!(own.status, 200, "A reading its own key should be 200: {:?}", own.body);
}

// ─── Test 13b: cross-tenant webhook-deliveries is 404 ──────────────────────────
//
// `GET /v1/keys/{id}/webhook-deliveries` must be tenant-scoped: org B reading
// org A's key's deliveries → 404 (indistinguishable from non-existent). Org A
// reading its own key's deliveries → 200 (empty list).

#[tokio::test]
async fn cross_tenant_webhook_deliveries_404() {
    let app = spawn_app().await;

    // Org A creates a key; capture its uuid `id`.
    let mut a = Client::new(&app.base);
    signup(&mut a, &unique_email("cwd-a"), "CwdOrgA").await;
    let a_csrf = a.csrf().await;
    let a_key = a
        .post_with(
            "/v1/keys",
            json!({ "name": "a-wh-key", "scopes": "generate,read" }),
            &[("x-csrf-token", &a_csrf)],
        )
        .await;
    assert_eq!(a_key.status, 201, "A create key failed: {:?}", a_key.body);
    let a_key_id = a_key.body["id"].as_str().expect("key uuid id").to_string();

    // Org B (separate org/session) tries to read A's key's deliveries → 404.
    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("cwd-b"), "CwdOrgB").await;
    let one = b.get(&format!("/v1/keys/{a_key_id}/webhook-deliveries/wh-1")).await;
    assert_eq!((one.status, one.body["error"]["code"].as_str()), (404, Some("key_not_found")), "nor one of them");
    let cross = b.get(&format!("/v1/keys/{a_key_id}/webhook-deliveries")).await;
    assert_eq!(
        cross.status, 404,
        "B reading A's webhook deliveries should be 404 (indistinguishable), got {} {:?}",
        cross.status, cross.body
    );

    // A can read its own key's deliveries (positive control; empty is fine).
    let own = a.get(&format!("/v1/keys/{a_key_id}/webhook-deliveries")).await;
    assert_eq!(
        own.status, 200,
        "A reading its own webhook deliveries should be 200: {:?}",
        own.body
    );
}

// ─── Test 13c: cross-tenant test-webhook is 404 ────────────────────────────────
//
// `POST /v1/keys/{id}/test-webhook` must be tenant-scoped: org B triggering a
// test webhook for org A's key → 404 (never 200/400, so B cannot fire A's
// webhook or probe key existence). For the owner the route is reachable: with no
// webhook configured it returns 400 `no_webhook_configured` — asserted NOT 404.

#[tokio::test]
async fn cross_tenant_test_webhook_404() {
    let app = spawn_app().await;

    // Org A creates a key (no webhook_url); capture its uuid `id`.
    let mut a = Client::new(&app.base);
    signup(&mut a, &unique_email("ctw-a"), "CtwOrgA").await;
    let a_csrf = a.csrf().await;
    let a_key = a
        .post_with(
            "/v1/keys",
            json!({ "name": "a-tw-key", "scopes": "generate,read" }),
            &[("x-csrf-token", &a_csrf)],
        )
        .await;
    assert_eq!(a_key.status, 201, "A create key failed: {:?}", a_key.body);
    let a_key_id = a_key.body["id"].as_str().expect("key uuid id").to_string();

    // Org B (separate org/session) tries to fire a test webhook for A's key → 404.
    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("ctw-b"), "CtwOrgB").await;
    let b_csrf = b.csrf().await;
    let cross = b
        .post_with(
            &format!("/v1/keys/{a_key_id}/test-webhook"),
            json!({}),
            &[("x-csrf-token", &b_csrf)],
        )
        .await;
    assert_eq!(
        cross.status, 404,
        "B firing A's test webhook should be 404 (indistinguishable), got {} {:?}",
        cross.status, cross.body
    );

    // The owner (A) reaches the route: no webhook configured → not a 404.
    let own = a
        .post_with(
            &format!("/v1/keys/{a_key_id}/test-webhook"),
            json!({}),
            &[("x-csrf-token", &a_csrf)],
        )
        .await;
    assert_ne!(
        own.status, 404,
        "A firing its own key's test webhook must NOT be 404 (owner reaches route), got {} {:?}",
        own.status, own.body
    );
}

// ─── Test 14: logout invalidates the session ───────────────────────────────────
//
// After signup the session cookie authenticates `GET /v1/auth/me` (200). POST
// `/v1/auth/logout` is CSRF-guarded; it deletes the session server-side and
// clears the cookie (Max-Age=0, which our jar drops). A subsequent
// `GET /v1/auth/me` with the now-cleared jar reaches the hosted-mode auth
// fallback → 401.

#[tokio::test]
async fn logout_invalidates_session() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    signup(&mut c, &unique_email("logout"), "LogoutOrg").await;
    assert!(
        c.cookies.contains_key("litegen_session"),
        "session cookie not set after signup"
    );

    // Authenticated before logout.
    let me_before = c.get("/v1/auth/me").await;
    assert_eq!(me_before.status, 200, "me before logout: {:?}", me_before.body);

    // Logout (CSRF-guarded mutating route).
    let csrf = c.csrf().await;
    let out = c
        .post_with("/v1/auth/logout", json!({}), &[("x-csrf-token", &csrf)])
        .await;
    assert!(
        (200..300).contains(&out.status),
        "logout should succeed (2xx), got {} {:?}",
        out.status,
        out.body
    );
    // The Max-Age=0 clear should have dropped the session cookie from the jar.
    assert!(
        !c.cookies.contains_key("litegen_session"),
        "session cookie should be cleared after logout"
    );

    // The (now-cleared) jar can no longer authenticate.
    let me_after = c.get("/v1/auth/me").await;
    assert_eq!(
        me_after.status, 401,
        "me after logout should be 401, got {} {:?}",
        me_after.status, me_after.body
    );
}

// ─── BYO provider credentials (Phase 2) ────────────────────────────────────────

/// A person `owner` invited into `org_id` with `role`, signed in.
async fn joined_as(app: &TestApp, owner: &mut Client, org_id: &str, role: &str) -> Client {
    let csrf = owner.csrf().await;
    let invite = owner
        .post_with(&format!("/v1/orgs/{org_id}/members"), json!({ "email": unique_email(role), "role": role }), &[("x-csrf-token", &csrf)])
        .await;
    assert_eq!(invite.status, 200, "invite failed: {:?}", invite.body);
    let token = invite.body["_dev_token"].as_str().expect("dev invite token").to_string();
    let mut joined = Client::new(&app.base);
    let accept = joined.post(&format!("/v1/auth/invitations/{token}/accept"), json!({ "password": PASSWORD })).await;
    assert_eq!(accept.status, 200, "accept invite failed: {:?}", accept.body);
    joined
}

/// Sign up + create a `generate,read` Bearer key bound to the org's default app.
/// Returns `(default_app_id, bearer_secret)`. The session `Client` `c` keeps its
/// cookies so it can still mutate the org (e.g. store a provider credential).
async fn signup_app_and_key(c: &mut Client, tag: &str) -> (String, String) {
    signup(c, &unique_email(tag), &format!("{tag}-org")).await;
    let org_id = first_org_id(c).await;
    let apps = c.get(&format!("/v1/orgs/{org_id}/apps")).await;
    assert_eq!(apps.status, 200, "list apps failed: {:?}", apps.body);
    let app_id = apps.body.as_array().expect("apps array")[0]["id"]
        .as_str()
        .expect("default app id")
        .to_string();

    let csrf = c.csrf().await;
    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": format!("{tag}-key"), "scopes": "generate,read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    let secret = created.body["key"].as_str().expect("key secret").to_string();
    (app_id, secret)
}

// ─── Test: BYO — real provider, no app cred, no global instance → 400 ──────────
//
// The harness registers only the `mock` provider globally, so a *real* provider
// (`openai`) has no global instance, and a fresh app has stored no BYO credential.
// Generating against a real-provider model must therefore surface the documented
// `provider_not_configured` 400 (NOT a 5xx, and NOT an upstream attempt).
#[tokio::test]
async fn byo_missing_credential_returns_400() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "byo-missing").await;

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            // `openai/gpt-image-2` is a real, non-mock provider model shipped in models/.
            json!({ "model": "openai/gpt-image-2", "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;

    assert_eq!(
        r.status, 400,
        "expected 400 provider_not_configured, got {} {:?}",
        r.status, r.body
    );
    assert_eq!(
        r.body["error"]["type"].as_str(),
        Some("provider_not_configured"),
        "unexpected error body: {:?}",
        r.body
    );
}

// ─── A truthful `is_available` (3D doc §3G, L14) ───────────────────────────────
//
// The harness registers only `mock` globally. A model is available to a caller
// when its provider can serve them — the caller's org stored its own
// credential, or litegen has a platform default — the same test a generation
// makes before answering `provider_not_configured`.
#[tokio::test]
async fn a_model_is_available_only_where_its_provider_can_serve_the_caller() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "availability").await;
    let org_id = first_org_id(&mut c).await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let available = |list: &serde_json::Value, id: &str| -> Option<bool> {
        list["data"].as_array()?.iter().find(|m| m["id"] == id)?["is_available"].as_bool()
    };

    let before = bearer.get_with("/v1/models", &[("authorization", &auth)]).await;
    assert_eq!(before.status, 200, "{:?}", before.body);
    assert_eq!(available(&before.body, "mock/image-gen"), Some(true), "a platform default serves mock");
    assert_eq!(available(&before.body, "openai/gpt-image-2"), Some(false), "nothing serves openai yet");

    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({ "provider": "openai", "credentials": { "api_key": "APPKEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store provider credential failed: {:?}", stored.body);
    let after = bearer.get_with("/v1/models", &[("authorization", &auth)]).await;
    assert_eq!(available(&after.body, "openai/gpt-image-2"), Some(true), "the org's own key serves openai");
    assert_eq!(available(&after.body, "fal/flux-dev"), Some(false), "but not fal");
}

// ─── A provider the operator turned off ──────────────────────────────
//
// `enabled: false` "takes the provider out of service until re-enabled": for an
// org with its own key too. Every generation and quote is refused as an
// unconfigured provider's is, saying that it was turned off, and no model of it
// is available. The mock stands in for a vendor here; an org may store a key
// for it as for any other.
#[tokio::test]
async fn a_provider_the_operator_turned_off_serves_no_org_on_its_own_key() {
    let app = spawn_app_with_providers(&[("mock", json!({ "enabled": false }))]).await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "turned-off").await;
    let org_id = first_org_id(&mut c).await;
    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({ "provider": "mock", "credentials": { "api_key": "ORGKEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store provider credential failed: {:?}", stored.body);

    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let models = bearer.get_with("/v1/models?provider=mock", &[("authorization", &auth)]).await;
    let listed = models.body["data"].as_array().expect("models");
    assert!(!listed.is_empty() && listed.iter().all(|m| m["is_available"] == false), "{listed:?}");

    let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    for (route, body) in [
        ("/v1/images/generations", json!({ "model": MOCK_MODEL, "prompt": "x" })),
        ("/v1/images/cost", json!({ "model": MOCK_MODEL, "prompt": "x" })),
        ("/v1/images/segmentations", json!({ "model": "mock/segment-image", "image": pixel, "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 1, "h": 1 }] })),
        ("/v1/videos/generations", json!({ "model": "mock/video-gen", "prompt": "x" })),
        ("/v1/videos/cost", json!({ "model": "mock/video-gen", "prompt": "x" })),
        ("/v1/models3d/generations", json!({ "model": "mock/mesh-3d", "prompt": "x" })),
        ("/v1/models3d/cost", json!({ "model": "mock/mesh-3d", "prompt": "x" })),
    ] {
        let r = bearer.post_with(route, body, &[("authorization", &auth)]).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (400, Some("provider_not_configured")), "{route}: {:?}", r.body);
        let message = r.body["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("'mock'") && message.contains("turned it off"), "{route}: {message}");
    }
}

// ─── A model that needs a setting beside its provider's key ───────────────────
//
// Luma Ray 2 on Bedrock writes its clip to a bucket of the account that pays
// (`s3_output_uri`), and Alibaba serves HappyWan on the key's own workspace
// alone (`workspace_id`). With a key that has no such thing beside it the model
// can't run: the listing says it isn't available, and the quote and the
// generation refuse it before anything is reserved, naming the setting and
// where it goes. The provider's other models run on the key alone.

/// Luma Ray 2 on Bedrock, which needs a bucket.
const RAY_ON_BEDROCK: &str = "bedrock/luma.ray-v2:0";

/// Keep `credentials` as the org's own for `provider`.
async fn store_credentials(c: &mut Client, org_id: &str, provider: &str, credentials: Value) {
    let csrf = c.csrf().await;
    let stored = c
        .post_with(&format!("/v1/orgs/{org_id}/provider-credentials"), json!({ "provider": provider, "credentials": credentials }), &[("x-csrf-token", &csrf)])
        .await;
    assert_eq!(stored.status, 200, "store the org's {provider} key: {:?}", stored.body);
}

/// The video model `model` isn't offered, quoted or run, and the refusal says
/// that it is for want of `setting`, and beside `whose` key.
async fn lacks_a_setting(bearer: &mut Client, auth: &str, model: &str, setting: &str, whose: &str) {
    let h = [("authorization", auth)];
    let list = bearer.get_with("/v1/models", &h).await;
    assert_eq!(listed_available(&list.body, model), Some(false), "{model} without {setting} beside {whose} key");
    let usable = bearer.get_with("/v1/models?available=true", &h).await;
    assert_eq!(listed_available(&usable.body, model), None, "{model} is none to offer");
    for route in ["/v1/videos/cost", "/v1/videos/generations"] {
        let r = bearer.post_with(route, json!({ "model": model, "prompt": "a lighthouse at dusk" }), &h).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (400, Some("provider_not_configured")), "{route} {model}: {:?}", r.body);
        let message = r.body["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(setting) && message.contains(whose), "{route} {model}: {message}");
    }
}

/// `model` is offered, and quoted as a generation would be served.
async fn is_served(bearer: &mut Client, auth: &str, model: &str) {
    let h = [("authorization", auth)];
    let list = bearer.get_with("/v1/models?available=true", &h).await;
    assert_eq!(listed_available(&list.body, model), Some(true), "{model}");
    let quote = bearer.post_with("/v1/videos/cost", json!({ "model": model, "prompt": "a lighthouse at dusk" }), &h).await;
    assert_eq!(quote.status, 200, "{model}: {:?}", quote.body);
}

#[tokio::test]
async fn a_model_that_needs_a_setting_is_served_only_on_a_key_that_has_it() {
    // The gateway holds a key for both vendors, and nothing beside either.
    let app = spawn_app_with_providers(&[
        ("bedrock", json!({ "key_id": "AKIAGATEWAY", "key_secret": "s", "region": "us-west-2" })),
        ("alibaba", json!({ "api_key": "sk-gateway" })),
    ])
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "needs-setting").await;
    let org_id = first_org_id(&mut c).await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let pair = json!([{ "key_id": "AKIATHEIRS", "key_secret": "s" }]);
    for (provider, model, other, setting, key, with_it) in [
        (
            "bedrock", RAY_ON_BEDROCK, "bedrock/stability.sd3-5-large-v1:0", "s3_output_uri",
            json!({ "credential_sets": pair }), json!({ "credential_sets": pair, "s3_output_uri": "s3://their-bucket/clips" }),
        ),
        (
            "alibaba", "alibaba/happywan", "alibaba/wan3.0-video", "workspace_id",
            json!({ "api_key": "sk-theirs" }), json!({ "api_key": "sk-theirs", "workspace_id": "llm-theirs" }),
        ),
    ] {
        let row = bearer.get_with(&format!("/v1/models/{model}"), &[("authorization", &auth)]).await;
        assert_eq!(row.body["needs_setting"], setting, "the model says what it needs: {:?}", row.body);
        lacks_a_setting(&mut bearer, &auth, model, setting, "the gateway's own").await;
        store_credentials(&mut c, &org_id, provider, key).await;
        lacks_a_setting(&mut bearer, &auth, model, setting, "your organization's own").await;
        store_credentials(&mut c, &org_id, provider, with_it).await;
        is_served(&mut bearer, &auth, model).await;
        let list = bearer.get_with("/v1/models", &[("authorization", &auth)]).await;
        assert_eq!(listed_available(&list.body, other), Some(true), "the key alone runs {other}");
    }
}

/// What stands beside the gateway's key is for the gateway's key. An
/// organization's own runs on another account, which can't write to the
/// operator's bucket and has no way into the operator's workspace.
#[tokio::test]
async fn the_operators_settings_serve_the_gateways_key_alone() {
    // The bucket among the options, where litegen.example.yaml puts it.
    let app = spawn_app_with_providers(&[
        ("bedrock", json!({ "key_id": "AKIAGATEWAY", "key_secret": "s", "region": "us-west-2", "options": { "s3_output_uri": "s3://operator/clips" } })),
        ("alibaba", json!({ "api_key": "sk-gateway", "credentials_extra": { "workspace_id": "llm-ours" } })),
    ])
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "operators-setting").await;
    let org_id = first_org_id(&mut c).await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    for (provider, model, setting, key) in [
        ("bedrock", RAY_ON_BEDROCK, "s3_output_uri", json!({ "credential_sets": [{ "key_id": "AKIATHEIRS", "key_secret": "s" }] })),
        ("alibaba", "alibaba/happywan", "workspace_id", json!({ "api_keys": [{ "key": "sk-theirs" }], "workspace_id": "  " })),
    ] {
        is_served(&mut bearer, &auth, model).await;
        store_credentials(&mut c, &org_id, provider, key).await;
        lacks_a_setting(&mut bearer, &auth, model, setting, "your organization's own").await;
    }
}

/// Behind the operator's own `api_base` (a proxy, say) no workspace names the
/// host, whoever's key it is.
#[tokio::test]
async fn behind_the_operators_own_address_no_workspace_is_asked_for() {
    let app = spawn_app_with_providers(&[("alibaba", json!({ "api_key": "sk-gateway", "api_base": "https://proxy.example/api/v1" }))]).await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "own-address").await;
    let org_id = first_org_id(&mut c).await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    is_served(&mut bearer, &auth, "alibaba/happywan").await;
    store_credentials(&mut c, &org_id, "alibaba", json!({ "api_key": "sk-theirs" })).await;
    is_served(&mut bearer, &auth, "alibaba/happywan").await;
}

/// On a model route each deployment needs what the row it runs needs, and
/// nothing of the row that was asked for. One that lacks it is passed over
/// before its vendor is asked, by the quote too, which is for the one that
/// would run.
#[tokio::test]
async fn a_route_counts_a_deployment_only_with_the_setting_its_own_row_needs() {
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let bedrock = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(500)).mount(&bedrock).await;
    let over = |model: &str, deployments: &[(&str, &str)]| litegen::config::ModelRouteConfig {
        model: model.into(),
        deployments: deployments
            .iter()
            .map(|(provider, row)| litegen::config::DeploymentConfig { provider: (*provider).into(), model: Some((*row).into()), weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 })
            .collect(),
        strategy: None,
        cache: None,
    };
    let key = json!({ "key_id": "AKIAGATEWAY", "key_secret": "s", "region": "us-west-2", "api_base": bedrock.uri() });
    let app = spawn_app_cfg_with(&[("bedrock", key)], Some([7u8; 32]), |c| {
        c.model_routes = vec![
            over("luma/ray-2", &[("bedrock", RAY_ON_BEDROCK)]),
            over("luma/ray-flash-2", &[("bedrock", RAY_ON_BEDROCK), ("mock", "mock/video-gen")]),
            over("alibaba/happywan", &[("mock", "mock/video-gen")]),
        ];
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "routed-setting").await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let h = [("authorization", auth.as_str())];

    lacks_a_setting(&mut bearer, &auth, "luma/ray-2", "s3_output_uri", "the gateway's own").await;
    for model in ["luma/ray-flash-2", "alibaba/happywan"] {
        is_served(&mut bearer, &auth, model).await;
        let quote = bearer.post_with("/v1/videos/cost", json!({ "model": model, "prompt": "a lighthouse" }), &h).await;
        assert_eq!(quote.body["breakdown"]["model"], "mock/video-gen", "{model}: the price of the deployment that would run: {:?}", quote.body);
        let made = bearer.post_with("/v1/videos/generations", json!({ "model": model, "prompt": "a lighthouse" }), &h).await;
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{model}: {:?}", made.body);
    }
    // Bedrock hands no link out, which keeping nothing needs. It would take no
    // job here, so the route isn't refused on its account.
    let keep_nothing = [("authorization", auth.as_str()), ("x-litegen-keep-outputs", "false")];
    let made = bearer.post_with("/v1/videos/generations", json!({ "model": "luma/ray-flash-2", "prompt": "a lighthouse" }), &keep_nothing).await;
    assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{:?}", made.body);
    assert!(bedrock.received_requests().await.unwrap_or_default().is_empty(), "Bedrock was asked for a clip that has nowhere to go");
}

// ─── Test: BYO — mock still works with no credential ───────────────────────────
//
// The mock provider needs no credential and is registered globally, so the no-cred
// path must still return 200 (we didn't break the existing single_tenant/mock flow).
#[tokio::test]
async fn mock_generation_still_works_without_cred() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "byo-mock").await;

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;

    assert_eq!(
        r.status, 200,
        "mock generation should still succeed with no credential, got {} {:?}",
        r.status, r.body
    );
}

// ─── Test: BYO — stored app credential reaches the upstream ────────────────────
//
// Stand up a `wiremock` upstream that returns a minimal valid DALL-E b64 response,
// and point `openai` at it in the operator's config: once with a placeholder key of
// the gateway's own, once with no key at all (a vendor each org brings its
// own key for, reached through the operator's proxy). Store an app
// provider-credential with `api_key=APPKEY` via the owner session, then generate
// with the Bearer key requesting `response_format=b64_json` (the b64 path needs no
// follow-up image fetch). Assert the upstream received `Authorization: Bearer APPKEY`
// — i.e. the per-app BYO credential, not the platform placeholder, reached upstream.
#[tokio::test]
async fn byo_credential_reaches_upstream() {
    for gateway_key in [Some("PLATFORM_PLACEHOLDER"), None] {
        an_orgs_key_reaches_the_operators_host(gateway_key).await;
    }
}

async fn an_orgs_key_reaches_the_operators_host(gateway_key: Option<&str>) {
    use base64::Engine as _;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    let fake_b64 = base64::engine::general_purpose::STANDARD.encode(b"fake-png-bytes");
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "created": 1234567890,
            "data": [{ "b64_json": fake_b64 }]
        })))
        .expect(1)
        .mount(&upstream)
        .await;

    // The operator's settings for openai: its api_base is the wiremock upstream.
    let openai_cfg = json!({
        "enabled": true,
        "api_key": gateway_key,
        "api_base": format!("{}/v1/images/generations", upstream.uri()),
    });
    let app = spawn_app_with_providers(&[("openai", openai_cfg)]).await;

    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "byo-upstream").await;
    let org_id = first_org_id(&mut c).await;

    // Store the org's BYO credential (api_key=APPKEY) via the owner session.
    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({ "provider": "openai", "credentials": { "api_key": "APPKEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store provider credential failed: {:?}", stored.body);

    // Generate with the Bearer key; b64_json avoids an upstream image fetch.
    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": "openai/gpt-image-2", "prompt": "x", "response_format": "b64_json" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(r.status, 200, "BYO generation should succeed, got {} {:?}", r.status, r.body);

    // The upstream must have seen the org BYO key, not the platform placeholder.
    let received = upstream.received_requests().await.expect("recorded requests");
    assert_eq!(received.len(), 1, "expected exactly one upstream call");
    let auth = received[0]
        .headers
        .get("authorization")
        .expect("authorization header present")
        .to_str()
        .expect("authorization header utf-8");
    assert_eq!(
        auth, "Bearer APPKEY",
        "upstream should receive the org BYO key, got {auth:?}"
    );
}

// ─── BYO-ROUTE (code review 2026-11-11, security) ───────────────────────────
// A model route may send a model to another vendor's deployment. Each
// deployment gets the org's credential for its own provider only. Here the
// org stored a fal key and the route sends `fal/flux-schnell` to OpenAI: the
// OpenAI stub must never see the org's fal key. With no OpenAI key of the
// org's, the deployment runs on the platform's, as a direct OpenAI request would.
#[tokio::test]
async fn a_routes_other_vendor_never_receives_the_orgs_key() {
    use base64::Engine as _;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let openai = MockServer::start().await;
    let fake_b64 = base64::engine::general_purpose::STANDARD.encode(b"fake-png-bytes");
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "created": 1234567890, "data": [{ "b64_json": fake_b64 }] })))
        .mount(&openai)
        .await;
    let openai_cfg = json!({
        "enabled": true,
        "api_key": "PLATFORM_OPENAI_KEY",
        "api_base": format!("{}/v1/images/generations", openai.uri()),
    });
    let app = spawn_app_cfg_with(&[("openai", openai_cfg)], Some([7u8; 32]), |c| {
        c.model_routes = vec![litegen::config::ModelRouteConfig {
            model: "fal/flux-schnell".into(),
            deployments: vec![litegen::config::DeploymentConfig { provider: "openai".into(), model: None, weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 }],
            strategy: None,
            cache: None,
        }];
    })
    .await;

    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "byo-route").await;
    let org_id = first_org_id(&mut c).await;
    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({ "provider": "fal", "credentials": { "api_key": "ORG_FAL_KEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store the org's fal key: {:?}", stored.body);

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": "fal/flux-schnell", "prompt": "x", "response_format": "b64_json" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(r.status, 200, "the route's OpenAI deployment answered: {} {:?}", r.status, r.body);

    let sent: Vec<String> = openai
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|q| q.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string())
        .collect();
    assert!(!sent.iter().any(|a| a.contains("ORG_FAL_KEY")), "the org's fal key reached another vendor (OpenAI): {sent:?}");
    assert_eq!(sent, ["Bearer PLATFORM_OPENAI_KEY"], "with no OpenAI key of the org's, the platform's, as a direct request");
}

// Registry review #8: the video twin, over HTTP. The org stored a Luma key and
// the route sends `luma/ray-2` to xAI: the xAI stub must never see
// the org's Luma key. With no xAI key of the org's, the deployment runs on
// the platform's, as a direct xAI request would.
#[tokio::test]
async fn a_video_routes_other_vendor_never_receives_the_orgs_key() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let xai = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/videos/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "request_id": "video_1" })))
        .mount(&xai)
        .await;
    let xai_cfg = json!({ "enabled": true, "api_key": "PLATFORM_XAI_KEY", "api_base": format!("{}/v1", xai.uri()) });
    let app = spawn_app_cfg_with(&[("xai", xai_cfg)], Some([7u8; 32]), |c| {
        c.model_routes = vec![litegen::config::ModelRouteConfig {
            model: "luma/ray-2".into(),
            deployments: vec![litegen::config::DeploymentConfig { provider: "xai".into(), model: None, weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 }],
            strategy: None,
            cache: None,
        }];
    })
    .await;

    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "byo-route-video").await;
    let org_id = first_org_id(&mut c).await;
    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({ "provider": "luma", "credentials": { "api_key": "ORG_LUMA_KEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store the org's Luma key: {:?}", stored.body);

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with("/v1/videos/generations", json!({ "model": "luma/ray-2", "prompt": "a lighthouse" }), &[("authorization", &bearer_hdr)])
        .await;
    assert_eq!(r.status, 200, "the route's xAI deployment took the video: {} {:?}", r.status, r.body);

    let sent: Vec<String> = xai
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|q| q.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string())
        .collect();
    assert!(!sent.iter().any(|a| a.contains("ORG_LUMA_KEY")), "the org's Luma key reached another vendor (xAI): {sent:?}");
    assert_eq!(sent, ["Bearer PLATFORM_XAI_KEY"], "with no xAI key of the org's, the platform's, as a direct request");
}

// A routed video job records the vendor account of the credential its
// deployment actually ran on (review 2026-11-12, registry follow-up b). A
// chained operation (extend, remix) hands the vendor the source's job id only
// when the source was made on the account the operation runs on, so a row
// naming the wrong account would send a job id to an account that never made
// it. Here the org stored a Luma key, and the route sends `luma/ray-2` to the
// mock deployment, which runs on the gateway's own account.
#[tokio::test]
async fn a_routed_video_job_records_the_account_its_deployment_ran_on() {
    let app = spawn_app_cfg_with(&[], Some([7u8; 32]), |c| {
        c.model_routes = vec![litegen::config::ModelRouteConfig {
            model: "luma/ray-2".into(),
            deployments: vec![litegen::config::DeploymentConfig { provider: "mock".into(), model: None, weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 }],
            strategy: None,
            cache: None,
        }];
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "routed-account").await;
    let org_id = first_org_id(&mut c).await;
    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({ "provider": "luma", "credentials": { "api_key": "ORG_LUMA_KEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store the org's luma key: {:?}", stored.body);

    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let r = bearer.post_with("/v1/videos/generations", json!({ "model": "luma/ray-2", "prompt": "a wave" }), &[("authorization", &auth)]).await;
    assert_eq!(r.status, 200, "the route's mock deployment took it: {:?}", r.body);
    let id = r.body["id"].as_str().expect("job id").to_string();
    let row = bearer.get_with(&format!("/v1/generations/{id}"), &[("authorization", &auth)]).await;
    assert_eq!(row.status, 200, "{:?}", row.body);
    assert_eq!(row.body["provider"], "mock", "the deployment that took it: {:?}", row.body);
    let noted = app.noted(&id).await;
    assert_eq!(noted["vendor_account"], "platform", "the mock deployment ran on the gateway's own account, not on the org's Luma key: {noted}");
}

// The image twin, for a late image (late-route, 2026-11-14): the poller asks
// the vendor about a late job with the key of the account the row names, so it
// must be the account of the credential the deployment ran on. The route sends
// `replicate/flux-schnell` to the mock deployment, which litegen waits 0 s
// for, so the job the mock takes is late at once.
#[tokio::test]
async fn a_late_routed_image_records_the_account_its_deployment_ran_on() {
    let app = spawn_app_cfg_with(&[], Some([7u8; 32]), |c| {
        c.model_routes = vec![litegen::config::ModelRouteConfig {
            model: "replicate/flux-schnell".into(),
            deployments: vec![litegen::config::DeploymentConfig { provider: "mock".into(), model: None, weight: 1, max_retries: 0, timeout_seconds: 0, rpm_limit: 0 }],
            strategy: None,
            cache: None,
        }];
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "late-routed-account").await;
    let org_id = first_org_id(&mut c).await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let h = [("authorization", auth.as_str())];
    for (provider, expected) in [
        // The org's key is for the model's own vendor only: the mock deployment
        // runs on the gateway's account.
        ("replicate", "platform".to_string()),
        // With the org's key for the deployment's own vendor, on the org's.
        ("mock", format!("org:{org_id}")),
    ] {
        let csrf = c.csrf().await;
        let stored = c
            .post_with(
                &format!("/v1/orgs/{org_id}/provider-credentials"),
                json!({ "provider": provider, "credentials": { "api_key": "ORG_KEY" } }),
                &[("x-csrf-token", &csrf)],
            )
            .await;
        assert_eq!(stored.status, 200, "store the org's {provider} key: {:?}", stored.body);
        let late = bearer
            .post_with("/v1/images/generations", json!({ "model": "replicate/flux-schnell", "prompt": "a lighthouse job_ms=100" }), &h)
            .await;
        assert_eq!(late.status, 504, "{:?}", late.body);
        let id = late.body["error"]["generation_id"].as_str().expect("the 504 names the generation").to_string();
        let row = bearer.get_with(&format!("/v1/generations/{id}"), &h).await;
        assert_eq!(row.status, 200, "{:?}", row.body);
        assert_eq!(row.body["provider"], "mock", "the deployment that took it: {:?}", row.body);
        let noted = app.noted(&id).await;
        assert_eq!(noted["vendor_account"], expected.as_str(), "after storing the org's {provider} key: {noted}");
    }
}

// ─── FU-ROUTE (follow-ups 2026-11-13): a model route decides who serves ──────
// A model route sends its models to its deployments only, so whether a
// generation reaches a vendor is the deployments' to decide: served when one
// of them can be (the org's key for its provider, or the gateway's), refused
// with `provider_not_configured` before anything is reserved only when none
// can. The handlers asked the model's own vendor first, and refused a routed
// model nobody served that vendor for even when its route could serve it.

/// A route sending `model` to the one deployment `provider`.
fn one_deployment(model: &str, provider: &str) -> litegen::config::ModelRouteConfig {
    litegen::config::ModelRouteConfig {
        model: model.into(),
        deployments: vec![litegen::config::DeploymentConfig { provider: provider.into(), model: None, weight: 1, max_retries: 0, timeout_seconds: 30, rpm_limit: 0 }],
        strategy: None,
        cache: None,
    }
}

/// `id`'s `is_available` in a `GET /v1/models` answer.
fn listed_available(list: &Value, id: &str) -> Option<bool> {
    list["data"].as_array()?.iter().find(|m| m["id"] == id)?["is_available"].as_bool()
}

#[tokio::test]
async fn a_route_serves_its_model_when_a_deployment_can_though_nothing_serves_its_own_vendor() {
    // Nothing serves fal or luma here (no org key, no gateway key); the
    // gateway's mock serves both routes.
    let app = spawn_app_cfg_with(&[], Some([7u8; 32]), |c| {
        c.model_routes = vec![one_deployment("fal/flux-schnell", "mock"), one_deployment("luma/ray-2", "mock")];
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "routed-served").await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let h = [("authorization", auth.as_str())];

    let image = bearer.post_with("/v1/images/generations", json!({ "model": "fal/flux-schnell", "prompt": "x", "response_format": "b64_json" }), &h).await;
    assert_eq!((image.status, image.body["provider"].as_str()), (200, Some("mock")), "the route's deployment makes the image: {:?}", image.body);
    let quote = bearer.post_with("/v1/images/cost", json!({ "model": "fal/flux-schnell", "prompt": "x" }), &h).await;
    assert_eq!(quote.status, 200, "and quotes it, as the generation is served: {:?}", quote.body);
    let video = bearer.post_with("/v1/videos/generations", json!({ "model": "luma/ray-2", "prompt": "a lighthouse" }), &h).await;
    assert_eq!((video.status, video.body["provider"].as_str()), (200, Some("mock")), "the route's deployment takes the video: {:?}", video.body);
    let quote = bearer.post_with("/v1/videos/cost", json!({ "model": "luma/ray-2", "prompt": "a lighthouse" }), &h).await;
    assert_eq!(quote.status, 200, "and quotes it: {:?}", quote.body);

    // The listing agrees with what a generation does (L14).
    let list = bearer.get_with("/v1/models", &h).await;
    assert_eq!(list.status, 200, "{:?}", list.body);
    assert_eq!(listed_available(&list.body, "fal/flux-schnell"), Some(true), "its route serves it");
    assert_eq!(listed_available(&list.body, "luma/ray-2"), Some(true), "its route serves it");
    assert_eq!(listed_available(&list.body, "fal/flux-dev"), Some(false), "an unrouted fal model: nothing serves fal");
    let direct = bearer.post_with("/v1/images/generations", json!({ "model": "fal/flux-dev", "prompt": "x" }), &h).await;
    assert_eq!((direct.status, direct.body["error"]["code"].as_str()), (400, Some("provider_not_configured")), "{:?}", direct.body);
}

#[tokio::test]
async fn a_route_none_of_whose_deployments_can_be_served_refuses_its_models() {
    // The gateway's mock serves the mock models' own vendor, but the route
    // sends them to Recraft, which nothing serves here. Segmentation and 3D
    // are never routed, so the route doesn't touch those.
    let app = spawn_app_cfg_with(&[], Some([7u8; 32]), |c| {
        c.model_routes = vec![one_deployment("mock/*", "recraft")];
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "routed-unserved").await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let h = [("authorization", auth.as_str())];

    let list = bearer.get_with("/v1/models", &h).await;
    assert_eq!(list.status, 200, "{:?}", list.body);
    assert_eq!(listed_available(&list.body, "mock/image-gen"), Some(false), "no deployment of its route can be served");
    assert_eq!(listed_available(&list.body, "mock/video-gen"), Some(false), "no deployment of its route can be served");
    assert_eq!(listed_available(&list.body, "mock/segment-image"), Some(true), "segmentation is never routed: its own vendor serves it");
    assert_eq!(listed_available(&list.body, "mock/mesh-3d"), Some(true), "3D is never routed: its own vendor serves it");

    for (path, model) in [("/v1/images/generations", "mock/image-gen"), ("/v1/images/cost", "mock/image-gen"), ("/v1/videos/generations", "mock/video-gen"), ("/v1/videos/cost", "mock/video-gen")] {
        let r = bearer.post_with(path, json!({ "model": model, "prompt": "x" }), &h).await;
        assert_eq!(
            (r.status, r.body["error"]["code"].as_str()),
            (400, Some("provider_not_configured")),
            "{path} {model}: refused, as its route's deployment can't be served: {:?}",
            r.body
        );
        assert!(r.body["error"]["message"].as_str().unwrap_or_default().contains("'recraft'"), "names the route's provider: {:?}", r.body);
    }
}

/// A route's deployment is served on the org's own key for its provider when
/// the org stored one, as dispatch sends it (BYO-ROUTE), and only where that
/// provider makes the model's medium: an image-only provider's key builds no
/// video adapter, so it serves no video route. No vendor is called here: a
/// quote asks the adapter for no more than the catalog's price.
#[tokio::test]
async fn a_routes_deployment_is_served_on_the_orgs_own_key_for_its_provider() {
    let app = spawn_app_cfg_with(&[], Some([7u8; 32]), |c| {
        c.model_routes = vec![one_deployment("fal/flux-schnell", "openai"), one_deployment("luma/ray-2", "recraft")];
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "routed-byo").await;
    let org_id = first_org_id(&mut c).await;
    for provider in ["openai", "recraft"] {
        let csrf = c.csrf().await;
        let stored = c
            .post_with(
                &format!("/v1/orgs/{org_id}/provider-credentials"),
                json!({ "provider": provider, "credentials": { "api_key": "ORG_KEY" } }),
                &[("x-csrf-token", &csrf)],
            )
            .await;
        assert_eq!(stored.status, 200, "store the org's {provider} key: {:?}", stored.body);
    }
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let h = [("authorization", auth.as_str())];

    let quote = bearer.post_with("/v1/images/cost", json!({ "model": "fal/flux-schnell", "prompt": "x" }), &h).await;
    assert_eq!(quote.status, 200, "nothing serves fal, but the org's OpenAI key serves the route's deployment: {:?}", quote.body);
    let refused = bearer.post_with("/v1/videos/cost", json!({ "model": "luma/ray-2", "prompt": "a lighthouse" }), &h).await;
    assert_eq!(
        (refused.status, refused.body["error"]["code"].as_str()),
        (400, Some("provider_not_configured")),
        "Recraft makes no video, so the org's key for it serves no video route: {:?}",
        refused.body
    );
    assert!(refused.body["error"]["message"].as_str().unwrap_or_default().contains("'recraft'"), "names the route's provider: {:?}", refused.body);

    let list = bearer.get_with("/v1/models", &h).await;
    assert_eq!(listed_available(&list.body, "fal/flux-schnell"), Some(true), "the org's OpenAI key serves its route");
    assert_eq!(listed_available(&list.body, "luma/ray-2"), Some(false), "the org's Recraft key makes no video");
}

#[tokio::test]
async fn keeping_nothing_on_a_route_asks_the_deployments_that_would_take_the_job() {
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    // Bedrock leaves a video in a bucket that only its key reads: no link to hand out.
    let bedrock = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "invocationArn": "arn:aws:bedrock:us-west-2:123456789012:async-invoke/a" })))
        .mount(&bedrock)
        .await;
    let key = json!({ "key_id": "AKIAGATEWAY", "key_secret": "s", "api_base": bedrock.uri(), "options": { "s3_output_uri": "s3://operator/clips" } });
    let app = spawn_app_cfg_with(&[("bedrock", key)], Some([7u8; 32]), |c| {
        c.model_routes = ["mock/video-gen", "luma/ray-2"]
            .map(|model| {
                let mut route = one_deployment(model, "bedrock");
                route.deployments[0].model = Some(RAY_ON_BEDROCK.into());
                route
            })
            .into();
    })
    .await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "routed-keep").await;
    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let keep_nothing = [("authorization", auth.as_str()), ("x-litegen-keep-outputs", "false")];

    // mock's own vendor hands out links, but the route sends the job to Bedrock;
    // luma's own vendor isn't served at all.
    for model in ["mock/video-gen", "luma/ray-2"] {
        let r = bearer.post_with("/v1/videos/generations", json!({ "model": model, "prompt": "a lighthouse" }), &keep_nothing).await;
        assert_eq!(
            (r.status, r.body["error"]["code"].as_str()),
            (400, Some("keep_outputs_unsupported")),
            "{model}: keeping nothing is refused up front, as its route's deployment hands out no link: {:?}",
            r.body
        );
        assert!(bedrock.received_requests().await.unwrap_or_default().is_empty(), "{model}: the request reached the vendor");
    }
    // Keeping, the route's deployment takes it.
    let kept = bearer.post_with("/v1/videos/generations", json!({ "model": "luma/ray-2", "prompt": "a lighthouse" }), &[("authorization", auth.as_str())]).await;
    assert_eq!((kept.status, kept.body["provider"].as_str()), (200, Some("bedrock")), "{:?}", kept.body);
}

// ─── Test: provider catalog drives the dashboard credential form ───────────────
#[tokio::test]
async fn provider_catalog_lists_bearer_and_signing_field_shapes() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "catalog").await;

    let mut api = Client::new(&app.base);
    let bearer = format!("Bearer {secret}");
    let r = api.get_with("/v1/providers", &[("authorization", &bearer)]).await;
    assert_eq!(r.status, 200, "GET /v1/providers failed: {} {:?}", r.status, r.body);
    let arr = r.body.as_array().expect("catalog array");
    assert!(!arr.is_empty(), "catalog should not be empty");

    let entry = |name: &str| arr.iter().find(|e| e["name"] == json!(name)).cloned();

    // Bearer provider: single masked `key` field, submitted under `api_keys`.
    let openai = entry("openai").expect("openai present in catalog");
    assert_eq!(openai["pool_field"], json!("api_keys"));
    assert_eq!(openai["auth_scheme"], json!("api_key"));
    assert_eq!(openai["fields"][0]["key"], json!("key"));
    assert_eq!(openai["fields"][0]["secret"], json!(true));

    // Signing providers: key_id and key_secret, submitted under
    // `credential_sets`, and a region where the vendor has several (Bedrock's
    // models all run in one).
    for (name, scheme, keys) in [("bedrock", "aws_sigv4", json!(["key_id", "key_secret"])), ("hunyuan", "tencent_tc3", json!(["key_id", "key_secret", "region"]))] {
        let signing = entry(name).unwrap_or_else(|| panic!("{name} present in catalog"));
        assert_eq!((&signing["pool_field"], &signing["auth_scheme"]), (&json!("credential_sets"), &json!(scheme)), "{name}");
        let asked: Vec<&str> = signing["fields"].as_array().unwrap().iter().map(|f| f["key"].as_str().unwrap()).collect();
        assert_eq!(json!(asked), keys, "{name}");
    }
}

// ─── Test: BYO weighted multi-key rotates across requests to the upstream ──────
//
// The decisive end-to-end check for weighted multi-key BYO: store TWO keys, fire
// TWO generations, and confirm the upstream saw a DIFFERENT key on each — proving
// the rotation cursor persists across the per-request provider instances the
// registry rebuilds (a per-instance cursor would send the first key both times).
#[tokio::test]
async fn byo_weighted_keys_rotate_across_requests() {
    use base64::Engine as _;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let upstream = MockServer::start().await;
    let fake_b64 = base64::engine::general_purpose::STANDARD.encode(b"fake-png-bytes");
    Mock::given(method("POST"))
        .and(path("/v1/images/generations"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "created": 1234567890,
            "data": [{ "b64_json": fake_b64 }]
        })))
        .expect(2)
        .mount(&upstream)
        .await;

    let openai_cfg = json!({
        "enabled": true,
        "api_key": "PLATFORM_PLACEHOLDER",
        "api_base": format!("{}/v1/images/generations", upstream.uri()),
    });
    let app = spawn_app_with_providers(&[("openai", openai_cfg)]).await;

    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "byo-rotate").await;
    let org_id = first_org_id(&mut c).await;

    // Store a weighted two-key BYO pool (equal weights).
    let csrf = c.csrf().await;
    let stored = c
        .post_with(
            &format!("/v1/orgs/{org_id}/provider-credentials"),
            json!({
                "provider": "openai",
                "credentials": { "api_keys": [
                    { "key": "ROTATEKEY1", "weight": 1 },
                    { "key": "ROTATEKEY2", "weight": 1 }
                ] }
            }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store multi-key credential failed: {:?}", stored.body);
    // The display hint reflects the pool size.
    assert_eq!(
        stored.body["display_hint"], json!("…KEY1 (+1 more)"),
        "hint should summarise the pool, got {:?}", stored.body["display_hint"]
    );

    // Two generations with the Bearer key (b64_json avoids an upstream fetch).
    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    for _ in 0..2 {
        let r = bearer
            .post_with(
                "/v1/images/generations",
                json!({ "model": "openai/gpt-image-2", "prompt": "x", "response_format": "b64_json" }),
                &[("authorization", &bearer_hdr)],
            )
            .await;
        assert_eq!(r.status, 200, "BYO generation failed: {} {:?}", r.status, r.body);
    }

    let received = upstream.received_requests().await.expect("recorded requests");
    assert_eq!(received.len(), 2, "expected exactly two upstream calls");
    let auths: Vec<String> = received
        .iter()
        .map(|req| {
            req.headers
                .get("authorization")
                .expect("authorization present")
                .to_str()
                .expect("utf-8")
                .to_string()
        })
        .collect();
    assert_ne!(auths[0], auths[1], "the two requests must use different pooled keys: {auths:?}");
    let set: std::collections::BTreeSet<&str> = auths.iter().map(String::as_str).collect();
    assert!(set.contains("Bearer ROTATEKEY1"), "ROTATEKEY1 used: {auths:?}");
    assert!(set.contains("Bearer ROTATEKEY2"), "ROTATEKEY2 used: {auths:?}");
}

// ─── BYO app storage: API surface ────────────────────────────────────────────

#[tokio::test]
async fn app_storage_crud_roundtrip_and_no_secret_leak() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut c, "stg-crud").await;
    let csrf = c.csrf().await;

    let g0 = c.get(&format!("/v1/apps/{app_id}/storage")).await;
    assert_eq!(g0.status, 200, "{:?}", g0.body);
    assert_eq!(g0.body["configured"], serde_json::json!(false));

    let put = c
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({
                "bucket_name": "acme-bucket",
                "region": "us-west-2",
                "endpoint_url": "https://minio.example.com",
                "path_prefix": "litegen/images",
                "access_key_id": "AKIAEXAMPLE9999",
                "secret_access_key": "top-secret-value"
            }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(put.status, 200, "put storage failed: {:?}", put.body);
    // PUT echoes the stored config (not just status) — guards against a {}-body regression.
    assert_eq!(put.body["configured"], serde_json::json!(true));
    assert_eq!(put.body["bucket_name"], "acme-bucket");

    let g1 = c.get(&format!("/v1/apps/{app_id}/storage")).await;
    assert_eq!(g1.body["configured"], serde_json::json!(true));
    assert_eq!(g1.body["bucket_name"], "acme-bucket");
    assert_eq!(g1.body["region"], "us-west-2");
    assert_eq!(g1.body["access_key_id_hint"], "…9999");
    let raw = serde_json::to_string(&g1.body).unwrap();
    assert!(!raw.contains("top-secret-value"), "secret leaked in GET: {raw}");
    assert!(!raw.contains("AKIAEXAMPLE9999"), "access key id leaked in GET: {raw}");

    let del = c.delete(&format!("/v1/apps/{app_id}/storage"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(del.status, 204, "{:?}", del.body);
    let g2 = c.get(&format!("/v1/apps/{app_id}/storage")).await;
    assert_eq!(g2.body["configured"], serde_json::json!(false));
    // Deleting an already-absent config is a 404.
    let del2 = c.delete(&format!("/v1/apps/{app_id}/storage"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(del2.status, 404, "second delete should 404: {:?}", del2.body);
}

#[tokio::test]
async fn app_storage_upsert_retains_secret_when_keys_omitted() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut c, "stg-retain").await;
    let csrf = c.csrf().await;

    let p1 = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({ "bucket_name": "b1", "access_key_id": "AKIA1111", "secret_access_key": "sek" }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(p1.status, 200, "{:?}", p1.body);

    let p2 = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({ "bucket_name": "b2" }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(p2.status, 200, "retain-secret put failed: {:?}", p2.body);
    let g = c.get(&format!("/v1/apps/{app_id}/storage")).await;
    assert_eq!(g.body["bucket_name"], "b2");
    assert_eq!(g.body["access_key_id_hint"], "…1111");

    let p3 = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({ "bucket_name": "b3", "access_key_id": "AKIA2222" }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(p3.status, 400, "incomplete creds should 400: {:?}", p3.body);

    let _ = c.delete(&format!("/v1/apps/{app_id}/storage"), &[("x-csrf-token", &csrf)]).await;
    let p4 = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({ "bucket_name": "b4" }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(p4.status, 400, "create without keys should 400: {:?}", p4.body);
}

#[tokio::test]
async fn app_storage_cross_tenant_isolation() {
    let app = spawn_app().await;

    let mut a = Client::new(&app.base);
    let (app_a, _) = signup_app_and_key(&mut a, "stg-orga").await;
    let csrf_a = a.csrf().await;
    let put = a.put_with(
        &format!("/v1/apps/{app_a}/storage"),
        json!({ "bucket_name": "a-bucket", "access_key_id": "AKIAAAAA", "secret_access_key": "sek" }),
        &[("x-csrf-token", &csrf_a)],
    ).await;
    assert_eq!(put.status, 200, "{:?}", put.body);

    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("stg-orgb"), "OrgB").await;
    let csrf_b = b.csrf().await;

    let g = b.get(&format!("/v1/apps/{app_a}/storage")).await;
    assert!(g.status == 403 || g.status == 404, "cross-tenant GET leaked: {} {:?}", g.status, g.body);
    let p = b.put_with(
        &format!("/v1/apps/{app_a}/storage"),
        json!({ "bucket_name": "hijack", "access_key_id": "x", "secret_access_key": "y" }),
        &[("x-csrf-token", &csrf_b)],
    ).await;
    assert!(p.status == 403 || p.status == 404, "cross-tenant PUT allowed: {} {:?}", p.status, p.body);
    let d = b.delete(&format!("/v1/apps/{app_a}/storage"), &[("x-csrf-token", &csrf_b)]).await;
    assert!(d.status == 403 || d.status == 404, "cross-tenant DELETE allowed: {} {:?}", d.status, d.body);
}

// ─── BYO app storage: generation behavior ────────────────────────────────────

#[tokio::test]
async fn app_storage_uploads_generation_to_per_app_bucket() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let s3 = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&s3)
        .await;

    let app = spawn_app_with_local_buckets().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-upload").await;
    let csrf = c.csrf().await;

    let put = c
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({
                "bucket_name": "test-bucket",
                "region": "us-east-1",
                "endpoint_url": s3.uri(),
                "custom_public_url": "https://cdn.example.test",
                "path_prefix": "litegen/images",
                "access_key_id": "AKIATEST",
                "secret_access_key": "secret"
            }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(put.status, 200, "put storage failed: {:?}", put.body);

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "a cat" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(r.status, 200, "generation failed: {:?}", r.body);

    let url = r.body["data"][0]["url"].as_str().unwrap_or("");
    assert!(
        url.starts_with("https://cdn.example.test/litegen/images/"),
        "expected per-app bucket URL, got {url:?} (body {:?})",
        r.body
    );

    let received = s3.received_requests().await.expect("recorded requests");
    assert_eq!(received.len(), 1, "expected one S3 PUT, got {}", received.len());
    let p = received[0].url.path();
    assert!(
        p.starts_with("/test-bucket/litegen/images/"),
        "unexpected S3 key path: {p}"
    );
    // A hosted tenant's bucket is reached by a presigned request through the
    // guarded client (security fix 1, round 2), never by rust-s3's own.
    assert!(
        received[0].url.query().is_some_and(|q| q.contains("X-Amz-Signature=")),
        "presigned: {}",
        received[0].url
    );
    assert!(received[0].headers.get("authorization").is_none(), "no Authorization header");
}

#[tokio::test]
async fn unconfigured_app_falls_back_to_global_store() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut c, "stg-nofb").await;

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(r.status, 200, "{:?}", r.body);
    assert!(r.body["data"][0]["b64_json"].is_string(), "inline, with no object storage: {:?}", r.body);
    // The default asks for a URL: the file litegen keeps itself has one.
    let url = r.body["data"][0]["url"].as_str().unwrap_or_default();
    assert!(url.contains("/v1/") && !url.contains("amazonaws"), "litegen's own store: {:?}", r.body);
}

#[tokio::test]
async fn corrupt_storage_config_falls_back_without_failing() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let s3 = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&s3)
        .await;

    let app = spawn_app_with_local_buckets().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-corrupt").await;
    let csrf = c.csrf().await;

    let put = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({
            "bucket_name": "test-bucket",
            "endpoint_url": s3.uri(),
            "access_key_id": "AKIATEST",
            "secret_access_key": "secret"
        }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(put.status, 200, "{:?}", put.body);

    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
    sqlx::query("UPDATE app_storage_credentials SET secret_ciphertext = 'not-base64-$$$' WHERE app_id = ?")
        .bind(&app_id)
        .execute(&pool)
        .await
        .expect("corrupt row");
    pool.close().await;

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with(
            "/v1/images/generations",
            json!({ "model": MOCK_MODEL, "prompt": "x" }),
            &[("authorization", &bearer_hdr)],
        )
        .await;
    assert_eq!(r.status, 200, "corrupt config must fail-open, got {:?}", r.body);
    assert!(r.body["data"][0]["b64_json"].is_string(), "expected b64 fallback: {:?}", r.body);
    let received = s3.received_requests().await.expect("recorded requests");
    assert_eq!(received.len(), 0, "corrupt config must NOT hit per-app S3");
}

#[tokio::test]
async fn delete_storage_reverts_to_global_store() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let s3 = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&s3)
        .await;

    let app = spawn_app_with_local_buckets().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-revert").await;
    let csrf = c.csrf().await;

    c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({
            "bucket_name": "test-bucket",
            "endpoint_url": s3.uri(),
            "custom_public_url": "https://cdn.example.test",
            "access_key_id": "AKIATEST",
            "secret_access_key": "secret"
        }),
        &[("x-csrf-token", &csrf)],
    ).await;

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r1 = bearer.post_with(
        "/v1/images/generations",
        json!({ "model": MOCK_MODEL, "prompt": "x" }),
        &[("authorization", &bearer_hdr)],
    ).await;
    assert_eq!(r1.status, 200, "{:?}", r1.body);
    assert!(r1.body["data"][0]["url"].as_str().unwrap_or("").starts_with("https://cdn.example.test/"));

    let del = c.delete(&format!("/v1/apps/{app_id}/storage"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(del.status, 204, "{:?}", del.body);
    let r2 = bearer.post_with(
        "/v1/images/generations",
        json!({ "model": MOCK_MODEL, "prompt": "y" }),
        &[("authorization", &bearer_hdr)],
    ).await;
    assert_eq!(r2.status, 200, "{:?}", r2.body);
    assert!(r2.body["data"][0]["b64_json"].is_string(), "expected b64 after delete: {:?}", r2.body);

    let received = s3.received_requests().await.expect("recorded requests");
    assert_eq!(received.len(), 1, "exactly one S3 PUT total (before delete)");
}

// ─── BYO app storage: a tenant's bucket can't reach inside the deployment ────
//
// Security fix 1 (2026-11-05): litegen sends an app's bucket signed GET, PUT
// and DELETE requests from inside the deployment, and the file route returns
// what comes back. In hosted mode the tenant names the bucket, so a bucket
// whose requests would go to a private, loopback or link-local address is
// refused when saved and unusable whenever it is used.

#[tokio::test]
async fn a_hosted_app_bucket_inside_the_deployment_is_refused_when_saved() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut c, "stg-ssrf-save").await;
    let csrf = c.csrf().await;
    let uri = format!("/v1/apps/{app_id}/storage");
    let keys = json!({ "access_key_id": "AKIATEST", "secret_access_key": "secret" });
    let with = |extra: Value| {
        let mut body = keys.clone();
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };

    for (body, code) in [
        (json!({ "bucket_name": "b", "endpoint_url": "http://127.0.0.1:9000" }), "invalid_storage_endpoint"),
        (json!({ "bucket_name": "b", "endpoint_url": "http://169.254.169.254" }), "invalid_storage_endpoint"),
        (json!({ "bucket_name": "b", "endpoint_url": "http://[::1]:9000" }), "invalid_storage_endpoint"),
        (json!({ "bucket_name": "b", "endpoint_url": "http://10.0.0.5:9000" }), "invalid_storage_endpoint"),
        (json!({ "bucket_name": "b", "endpoint_url": "file:///etc/passwd" }), "invalid_storage_endpoint"),
        // No endpoint: rust-s3 would use an unknown region as the host.
        (json!({ "bucket_name": "b", "region": "169.254.169.254" }), "invalid_region"),
        // In a virtual-hosted URL the bucket is part of the host.
        (json!({ "bucket_name": "x@169.254.169.254#" }), "invalid_bucket"),
    ] {
        let put = c.put_with(&uri, with(body.clone()), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(put.status, 400, "{body} must be refused: {:?}", put.body);
        assert_eq!(put.body["error"]["code"], code, "{body}: {:?}", put.body);
        let got = c.get(&uri).await;
        assert_eq!(got.body["configured"], json!(false), "{body} must not be saved: {:?}", got.body);
    }

    // A host that doesn't resolve yet is saved; every use checks it again.
    let put = c.put_with(&uri, with(json!({ "bucket_name": "b", "endpoint_url": "https://litegen-bucket-test.invalid" })), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(put.status, 200, "a lookup failure is not a verdict: {:?}", put.body);
    // A bucket on a public address is still saved.
    let put = c.put_with(&uri, with(json!({ "bucket_name": "b", "endpoint_url": "https://93.184.216.34" })), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(put.status, 200, "a public endpoint is allowed: {:?}", put.body);
}

#[tokio::test]
async fn a_hosted_app_bucket_moved_inside_the_deployment_gets_no_request() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let s3 = MockServer::start().await;
    Mock::given(method("PUT")).respond_with(ResponseTemplate::new(200)).mount(&s3).await;

    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-ssrf-use").await;
    let csrf = c.csrf().await;
    let put = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({
            "bucket_name": "test-bucket",
            "endpoint_url": "https://93.184.216.34",
            "access_key_id": "AKIATEST",
            "secret_access_key": "secret"
        }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(put.status, 200, "{:?}", put.body);

    // A row saved before the check existed (or a host whose answer changed)
    // points inside the deployment.
    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
    sqlx::query("UPDATE app_storage_credentials SET endpoint_url = ? WHERE app_id = ?")
        .bind(s3.uri())
        .bind(&app_id)
        .execute(&pool)
        .await
        .expect("move the bucket");
    pool.close().await;

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let r = bearer
        .post_with("/v1/images/generations", json!({ "model": MOCK_MODEL, "prompt": "x" }), &[("authorization", &bearer_hdr)])
        .await;
    let received = s3.received_requests().await.expect("recorded requests");
    assert_eq!(received.len(), 0, "a bucket inside the deployment must get no request");
    assert_eq!(r.status, 200, "the generation still succeeds: {:?}", r.body);
    assert!(r.body["data"][0]["b64_json"].is_string(), "litegen's store stands in: {:?}", r.body);
}

/// A delete must not call files gone while they're still in the app's
/// bucket. When the bucket can't be used right now (its settings can't be
/// read, or its address check fails), the delete answers 502 and marks
/// nothing, so it can be retried. Review of security fix 1: the per-use
/// address check made this path common, since one resolver blip is enough.
#[tokio::test]
async fn deleting_files_in_a_bucket_that_cant_be_used_marks_nothing() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let s3 = MockServer::start().await;
    Mock::given(method("PUT")).respond_with(ResponseTemplate::new(200)).mount(&s3).await;
    Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(204)).mount(&s3).await;

    let app = spawn_app_with_local_buckets().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-del").await;
    let csrf = c.csrf().await;
    let put = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({
            "bucket_name": "test-bucket",
            "endpoint_url": s3.uri(),
            "custom_public_url": "https://cdn.example.test",
            "access_key_id": "AKIATEST",
            "secret_access_key": "secret"
        }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(put.status, 200, "{:?}", put.body);

    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    let made = bearer
        .post_with("/v1/images/generations", json!({ "model": MOCK_MODEL, "prompt": "x" }), &[("authorization", &bearer_hdr)])
        .await;
    assert_eq!(made.status, 200, "{:?}", made.body);
    assert!(made.body["data"][0]["url"].as_str().unwrap_or("").starts_with("https://cdn.example.test/"), "kept in the app's bucket: {:?}", made.body);
    let id = made.body["id"].as_str().unwrap().to_string();

    // The bucket can't be used now.
    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
    sqlx::query("UPDATE app_storage_credentials SET secret_ciphertext = 'not-base64-$$$' WHERE app_id = ?")
        .bind(&app_id)
        .execute(&pool)
        .await
        .expect("break the bucket");
    pool.close().await;

    // Reading it answers 502 (try again), not a redirect to the bucket's
    // own URL. (A client that follows no redirect, to see which.)
    let raw = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let file = raw
        .get(format!("{}/v1/generations/{id}/assets/0", app.base))
        .header("authorization", &bearer_hdr)
        .send()
        .await
        .expect("the file route answers");
    assert_eq!(file.status().as_u16(), 502, "{:?}", file.headers().get("location"));

    let del = bearer.delete(&format!("/v1/generations/{id}"), &[("authorization", &bearer_hdr)]).await;
    assert_eq!(del.status, 502, "the files are still in the bucket: {:?}", del.body);
    assert_eq!(del.body["error"]["code"], "files_delete_failed", "{:?}", del.body);
    let row = bearer.get_with(&format!("/v1/generations/{id}"), &[("authorization", &bearer_hdr)]).await;
    assert!(row.body["files_deleted_at"].is_null(), "nothing is marked deleted: {:?}", row.body);
}

/// A bucket that can't be used holds up only the files that may be in it:
/// a generation kept in litegen's own store is still deleted.
#[tokio::test]
async fn a_bucket_that_cant_be_used_does_not_hold_up_files_in_litegens_store() {
    let app = spawn_app_with_local_buckets().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-del-own").await;
    let csrf = c.csrf().await;
    let mut bearer = Client::new(&app.base);
    let bearer_hdr = format!("Bearer {secret}");
    // Made before the app had a bucket: kept in litegen's store.
    let made = bearer
        .post_with("/v1/images/generations", json!({ "model": MOCK_MODEL, "prompt": "x" }), &[("authorization", &bearer_hdr)])
        .await;
    assert_eq!(made.status, 200, "{:?}", made.body);
    let id = made.body["id"].as_str().unwrap().to_string();

    let put = c.put_with(
        &format!("/v1/apps/{app_id}/storage"),
        json!({ "bucket_name": "test-bucket", "endpoint_url": "http://127.0.0.1:9", "access_key_id": "AKIATEST", "secret_access_key": "secret" }),
        &[("x-csrf-token", &csrf)],
    ).await;
    assert_eq!(put.status, 200, "{:?}", put.body);
    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
    sqlx::query("UPDATE app_storage_credentials SET secret_ciphertext = 'not-base64-$$$' WHERE app_id = ?")
        .bind(&app_id)
        .execute(&pool)
        .await
        .expect("break the bucket");
    pool.close().await;

    let del = bearer.delete(&format!("/v1/generations/{id}"), &[("authorization", &bearer_hdr)]).await;
    assert_eq!(del.status, 200, "{:?}", del.body);
    assert!(del.body["files_deleted_at"].is_string(), "{:?}", del.body);
}

// ─── BYO app storage: secrets_key required for PUT ───────────────────────────
//
// When the server is started without a `secrets_key`, the PUT handler must
// return 400 `secrets_key_missing` immediately (it cannot encrypt credentials
// without the key). The error lives at `body["error"]["code"]` per the `err()`
// helper in orgs.rs.

#[tokio::test]
async fn app_storage_put_requires_secrets_key() {
    let app = spawn_app_no_secrets().await;
    let mut c = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut c, "stg-nokey").await;
    let csrf = c.csrf().await;

    let put = c
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({ "bucket_name": "b", "access_key_id": "AKIA", "secret_access_key": "s" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(put.status, 400, "expected 400 without secrets key: {:?}", put.body);
    // Error code is nested at body["error"]["code"] per the orgs.rs `err()` helper.
    let code = put.body["error"]["code"].as_str().unwrap_or("");
    assert_eq!(code, "secrets_key_missing", "unexpected error body: {:?}", put.body);
}

// ─── Roles match the README (review 2026-11-11 SEC-STORAGECRED, NEW 1–3) ─────
//
// A Member manages their own keys, creates generations and views their own
// logs; a Viewer reads only. Storage and access settings, an app's limits,
// model access and settings, and the org's vendor credentials are an Owner's
// or Admin's.

#[tokio::test]
async fn app_storage_member_cannot_change_storage_or_access() {
    let app = spawn_app().await;
    let mut owner = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut owner, "stg-member-org").await;
    let org_id = first_org_id(&mut owner).await;
    let owner_csrf = owner.csrf().await;
    let put = owner
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({ "bucket_name": "member-bucket", "access_key_id": "AKIAMEMBER", "secret_access_key": "member-secret" }),
            &[("x-csrf-token", &owner_csrf)],
        )
        .await;
    assert_eq!(put.status, 200, "owner put storage failed: {:?}", put.body);

    let mut member = joined_as(&app, &mut owner, &org_id, "member").await;
    let csrf = member.csrf().await;
    let h = [("x-csrf-token", csrf.as_str())];
    let get = member.get(&format!("/v1/apps/{app_id}/storage")).await;
    assert_eq!(get.status, 200, "a member reads the storage settings: {:?}", get.body);
    let writes = [
        ("PUT storage", member.put_with(&format!("/v1/apps/{app_id}/storage"), json!({ "bucket_name": "theirs", "access_key_id": "AKIA", "secret_access_key": "s" }), &h).await),
        ("PUT access", member.put_with(&format!("/v1/apps/{app_id}/access"), json!({ "mode": "public", "owner_scope": "org", "retention_days": 1 }), &h).await),
        ("POST revoke-links", member.post_with(&format!("/v1/apps/{app_id}/access/revoke-links"), json!({}), &h).await),
    ];
    for (what, r) in writes {
        assert_eq!(r.status, 403, "a member may not {what}: {:?}", r.body);
    }
}

#[tokio::test]
async fn a_member_cannot_change_the_apps_or_the_orgs_vendor_credentials() {
    let app = spawn_app().await;
    let mut owner = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut owner, "member-writes-org").await;
    let org_id = first_org_id(&mut owner).await;
    let owner_csrf = owner.csrf().await;
    let set = owner.put_with(&format!("/v1/apps/{app_id}/limits"), json!({ "max_budget_usd": 5.0 }), &[("x-csrf-token", &owner_csrf)]).await;
    assert_eq!(set.status, 200, "the owner sets the app's budget: {:?}", set.body);
    let mut member = joined_as(&app, &mut owner, &org_id, "member").await;
    let csrf = member.csrf().await;
    let h = [("x-csrf-token", csrf.as_str())];
    let writes = [
        ("PUT limits", member.put_with(&format!("/v1/apps/{app_id}/limits"), json!({ "max_budget_usd": 1000000.0 }), &h).await),
        ("DELETE limits", member.delete(&format!("/v1/apps/{app_id}/limits"), &h).await),
        ("reset limits", member.post_with(&format!("/v1/apps/{app_id}/limits/reset"), json!({}), &h).await),
        ("create an app", member.post_with(&format!("/v1/orgs/{org_id}/apps"), json!({ "name": "member-app" }), &h).await),
        ("edit the app", member.patch_with(&format!("/v1/apps/{app_id}"), json!({ "name": "renamed" }), &h).await),
        ("set model access", member.put_with(&format!("/v1/apps/{app_id}/allowed-models"), json!({ "mode": "all" }), &h).await),
        (
            "store a vendor credential",
            member
                .post_with(&format!("/v1/orgs/{org_id}/provider-credentials"), json!({ "provider": "openai", "credentials": { "api_key": "MEMBERKEY" } }), &h)
                .await,
        ),
    ];
    for (what, r) in writes {
        assert_eq!(r.status, 403, "a member may not {what}: {:?}", r.body);
    }
    // What a Member keeps: reads, their own keys, generations.
    let limits = member.get(&format!("/v1/apps/{app_id}/limits")).await;
    assert_eq!((limits.status, limits.body["max_budget_usd"].as_f64()), (200, Some(5.0)), "a member reads the owner's budget, unchanged: {:?}", limits.body);
    let key = member.post_with("/v1/keys", json!({ "name": "mine", "scopes": "generate,read" }), &h).await;
    assert_eq!(key.status, 201, "a member makes their own key: {:?}", key.body);
    let made = member.post_with("/v1/images/generations", json!({ "model": "mock/image-gen", "prompt": "a lighthouse" }), &h).await;
    assert_eq!(made.status, 200, "a member generates: {:?}", made.body);
}

#[tokio::test]
async fn a_viewer_cannot_generate_or_quote() {
    let app = spawn_app().await;
    let mut owner = Client::new(&app.base);
    let (_app_id, _secret) = signup_app_and_key(&mut owner, "viewer-gen-org").await;
    let org_id = first_org_id(&mut owner).await;
    let mut viewer = joined_as(&app, &mut owner, &org_id, "viewer").await;
    let csrf = viewer.csrf().await;
    let h = [("x-csrf-token", csrf.as_str())];
    let body = json!({ "model": "mock/image-gen", "prompt": "a lighthouse" });
    for path in ["/v1/images/generations", "/v1/images/cost"] {
        let r = viewer.post_with(path, body.clone(), &h).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (403, Some("forbidden_permission")), "a viewer may not POST {path}: {:?}", r.body);
    }
    // A Viewer still reads.
    assert_eq!(viewer.get("/v1/generations").await.status, 200, "a viewer lists generations");
}

// ─── A deleted org's or app's running jobs (review 2026-11-11 SEC-INMEM) ─────
//
// A job's row goes with its org or app, while a replica's router may still
// track the job. With no row there is no tenant to check, so such a job
// answers no one, and deleting the org or app stops it at its vendor.

/// A `model` job submitted to `path` with the key `bearer`; its id.
async fn submitted(app: &TestApp, bearer: &str, path: &str, model: &str) -> String {
    let mut c = Client::new(&app.base);
    let r = c.post_with(path, json!({ "model": model, "prompt": "a wave" }), &[("authorization", &format!("Bearer {bearer}"))]).await;
    assert_eq!(r.status, 200, "submit {model}: {:?}", r.body);
    r.body["id"].as_str().expect("job id").to_string()
}

#[tokio::test]
async fn a_deleted_orgs_running_jobs_answer_no_one() {
    let app = spawn_app().await;
    let mut a = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut a, "inmem-a").await;
    let org_a = first_org_id(&mut a).await;
    let video = submitted(&app, &secret, "/v1/videos/generations", "mock/held-video").await;
    let mesh = submitted(&app, &secret, "/v1/models3d/generations", "mock/mesh-3d").await;
    let mut b = Client::new(&app.base);
    signup(&mut b, &unique_email("inmem-b"), "inmem-b-org").await;
    let csrf = a.csrf().await;
    let gone = a.delete(&format!("/v1/orgs/{org_a}"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(gone.status, 204, "{:?}", gone.body);
    for path in [format!("/v1/videos/{video}"), format!("/v1/models3d/{mesh}")] {
        let r = b.get(&path).await;
        assert_eq!(r.status, 404, "another org reads a deleted org's job at {path}: {:?}", r.body);
    }
}

#[tokio::test]
async fn a_deleted_apps_running_job_answers_no_one() {
    let app = spawn_app().await;
    let mut a = Client::new(&app.base);
    let (_first_app, first_key) = signup_app_and_key(&mut a, "inmem-app").await;
    let org = first_org_id(&mut a).await;
    let csrf = a.csrf().await;
    let created = a.post_with(&format!("/v1/orgs/{org}/apps"), json!({ "name": "second" }), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(created.status, 200, "create the second app: {:?}", created.body);
    let second = created.body["id"].as_str().expect("app id").to_string();
    let key = a
        .post_with("/v1/keys", json!({ "name": "second-key", "scopes": "generate,read" }), &[("x-csrf-token", &csrf), ("x-litegen-app-id", &second)])
        .await;
    assert_eq!(key.status, 201, "a key in the second app: {:?}", key.body);
    let job = submitted(&app, key.body["key"].as_str().expect("secret"), "/v1/videos/generations", "mock/held-video").await;
    let gone = a.delete(&format!("/v1/apps/{second}"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(gone.status, 204, "{:?}", gone.body);
    let mut first = Client::new(&app.base);
    let r = first.get_with(&format!("/v1/videos/{job}"), &[("authorization", &format!("Bearer {first_key}"))]).await;
    assert_eq!(r.status, 404, "the org's other app reads a deleted app's job: {:?}", r.body);
}

#[tokio::test]
async fn a_deleted_orgs_running_job_is_stopped_at_its_vendor_on_the_orgs_own_key() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let runway = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/text_to_video"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "task-1" })))
        .mount(&runway)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/tasks/task-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "task-1", "status": "RUNNING" })))
        .mount(&runway)
        .await;
    Mock::given(method("DELETE")).and(path("/v1/tasks/task-1")).respond_with(ResponseTemplate::new(204)).mount(&runway).await;
    let cfg = json!({ "enabled": true, "api_key": "PLATFORM_RUNWAY_KEY", "api_base": format!("{}/v1", runway.uri()) });
    let app = spawn_app_with_providers(&[("runway", cfg)]).await;
    let mut a = Client::new(&app.base);
    let (_app_id, secret) = signup_app_and_key(&mut a, "inmem-vendor").await;
    let org = first_org_id(&mut a).await;
    let csrf = a.csrf().await;
    let stored = a
        .post_with(
            &format!("/v1/orgs/{org}/provider-credentials"),
            json!({ "provider": "runway", "credentials": { "api_key": "ORG_RUNWAY_KEY" } }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(stored.status, 200, "store the org's runway key: {:?}", stored.body);
    submitted(&app, &secret, "/v1/videos/generations", "runway/veo3.1").await;
    let gone = a.delete(&format!("/v1/orgs/{org}"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(gone.status, 204, "{:?}", gone.body);
    // Asked in the background, on the key the job was submitted with: the
    // org's, which goes with the org.
    let deleted = || async {
        runway
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.method.as_str() == "DELETE" && r.url.path() == "/v1/tasks/task-1")
            .map(|r| r.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    // 30 s at most, done as soon as it arrives.
    let mut asked = deleted().await;
    for _ in 0..300 {
        if !asked.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        asked = deleted().await;
    }
    assert!(!asked.is_empty(), "the vendor was never asked to stop a deleted org's job");
    assert_eq!(asked, ["Bearer ORG_RUNWAY_KEY"], "asked on another key than the one that submitted it");
}

// ─── BYO app storage: Viewer role is read-only ───────────────────────────────
//
// A Viewer has `StorageCredRead` (GET 200) but not `StorageCredWrite` (PUT 403)
// or `StorageCredDelete` (DELETE 403). This test invites a Viewer using the same
// invite→accept→login flow as `invite_and_role_enforcement`.

#[tokio::test]
async fn app_storage_viewer_read_only() {
    let app = spawn_app().await;

    // Owner creates an app with storage configured.
    let mut owner = Client::new(&app.base);
    let (app_id, _secret) = signup_app_and_key(&mut owner, "stg-viewer-org").await;
    let org_id = first_org_id(&mut owner).await;
    let owner_csrf = owner.csrf().await;

    // PUT storage so the app is configured (gives the viewer something to read).
    let put = owner
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({
                "bucket_name": "viewer-bucket",
                "access_key_id": "AKIAVIEWER",
                "secret_access_key": "viewer-secret"
            }),
            &[("x-csrf-token", &owner_csrf)],
        )
        .await;
    assert_eq!(put.status, 200, "owner put storage failed: {:?}", put.body);

    // Owner invites a Viewer; dev.expose_invite_tokens=true → token in `_dev_token`.
    let viewer_email = unique_email("viewer");
    let invite = owner
        .post_with(
            &format!("/v1/orgs/{org_id}/members"),
            json!({ "email": viewer_email, "role": "viewer" }),
            &[("x-csrf-token", &owner_csrf)],
        )
        .await;
    assert_eq!(invite.status, 200, "invite viewer failed: {:?}", invite.body);
    let token = invite.body["_dev_token"]
        .as_str()
        .expect("dev invite token")
        .to_string();

    // Accept the invitation (creates the viewer account + a session).
    let mut viewer = Client::new(&app.base);
    let accept = viewer
        .post(
            &format!("/v1/auth/invitations/{token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await;
    assert_eq!(accept.status, 200, "accept invite failed: {:?}", accept.body);
    assert!(
        viewer.cookies.contains_key("litegen_session"),
        "viewer session cookie not set after accept"
    );

    let viewer_csrf = viewer.csrf().await;

    // GET /v1/apps/{app_id}/storage → 200 (Viewer has StorageCredRead).
    let get = viewer.get(&format!("/v1/apps/{app_id}/storage")).await;
    assert_eq!(
        get.status, 200,
        "viewer should be able to GET storage (StorageCredRead), got {} {:?}",
        get.status, get.body
    );

    // PUT /v1/apps/{app_id}/storage → 403 (Viewer lacks StorageCredWrite).
    let put_viewer = viewer
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({ "bucket_name": "hijack", "access_key_id": "AKIA", "secret_access_key": "s" }),
            &[("x-csrf-token", &viewer_csrf)],
        )
        .await;
    assert_eq!(
        put_viewer.status, 403,
        "viewer must not PUT storage (lacks StorageCredWrite), got {} {:?}",
        put_viewer.status, put_viewer.body
    );

    // DELETE /v1/apps/{app_id}/storage → 403 (Viewer lacks StorageCredDelete).
    let del_viewer = viewer
        .delete(
            &format!("/v1/apps/{app_id}/storage"),
            &[("x-csrf-token", &viewer_csrf)],
        )
        .await;
    assert_eq!(
        del_viewer.status, 403,
        "viewer must not DELETE storage (lacks StorageCredDelete), got {} {:?}",
        del_viewer.status, del_viewer.body
    );
}

// ─── 3D: observers of completion keep tenancy ─────────────────────────────────
//
// A 3D generation has two observers of completion — the client's
// `GET /v1/models3d/{id}` and the background poller — and which one wins must
// not decide whose bucket a mesh lands in, nor who may read it.

async fn submit_3d(c: &mut Client, auth: &str) -> String {
    let r = c
        .post_with(
            "/v1/models3d/generations",
            json!({ "model": "mock/mesh-3d", "prompt": "a low-poly fox" }),
            &[("authorization", auth)],
        )
        .await;
    assert_eq!(r.status, 200, "3d submit failed: {:?}", r.body);
    r.body["id"].as_str().expect("generation id").to_string()
}

#[tokio::test]
async fn a_3d_generation_completed_by_the_clients_poll_lands_in_the_apps_bucket() {
    // The GET path re-hosted into the OPERATOR's store before it resolved the
    // app's BYO bucket; the client polls faster than the poller ticks, so it is
    // the observer that usually wins.
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let s3 = MockServer::start().await;
    Mock::given(method("PUT")).respond_with(ResponseTemplate::new(200)).mount(&s3).await;

    let app = spawn_app_with_local_buckets().await;
    let mut c = Client::new(&app.base);
    let (app_id, secret) = signup_app_and_key(&mut c, "stg-3d").await;
    let csrf = c.csrf().await;
    let put = c
        .put_with(
            &format!("/v1/apps/{app_id}/storage"),
            json!({
                "bucket_name": "mesh-bucket",
                "region": "us-east-1",
                "endpoint_url": s3.uri(),
                "custom_public_url": "https://cdn.example.test",
                "access_key_id": "AKIATEST",
                "secret_access_key": "secret"
            }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(put.status, 200, "put storage failed: {:?}", put.body);

    let mut bearer = Client::new(&app.base);
    let auth = format!("Bearer {secret}");
    let id = submit_3d(&mut bearer, &auth).await;

    let mut last = Value::Null;
    for _ in 0..10 {
        let p = bearer.get_with(&format!("/v1/models3d/{id}"), &[("authorization", &auth)]).await;
        assert_eq!(p.status, 200, "{:?}", p.body);
        last = p.body;
        if last["status"] != "pending" && last["status"] != "processing" {
            break;
        }
    }
    assert_eq!(last["status"], "completed", "{last}");
    let mesh = last["assets"].as_array().expect("assets").iter().find(|a| a["kind"] == "mesh").expect("a mesh");
    let url = mesh["url"].as_str().unwrap();
    let key = url.strip_prefix("https://cdn.example.test/").expect(url);
    assert!(key.starts_with(&format!("litegen/3d/{id}/model-")) && key.ends_with(".glb"), "{url}");

    let puts: Vec<String> = s3
        .received_requests()
        .await
        .expect("recorded requests")
        .iter()
        .map(|r| r.url.path().to_string())
        .collect();
    assert!(puts.contains(&format!("/mesh-bucket/{key}")), "mesh not in the app's bucket: {puts:?}");
    assert!(puts.iter().all(|p| p.starts_with("/mesh-bucket/litegen/3d/")), "every asset goes to the app's bucket: {puts:?}");
    // Re-hosted through the guarded client, presigned (security fix 1, round 2).
    for r in s3.received_requests().await.expect("recorded requests") {
        assert!(r.url.query().is_some_and(|q| q.contains("X-Amz-Signature=")), "presigned: {}", r.url);
    }
}

#[tokio::test]
async fn a_db_error_on_a_3d_poll_never_answers_with_another_orgs_job() {
    // The row read used to be `if let Ok(Some(gen))`: a DB error skipped the
    // tenant check, and the router — which still tracked the job — answered.
    // A caller in org B holding org A's generation id got A's mesh URLs.
    let app = spawn_app().await;
    let mut a = Client::new(&app.base);
    let (_app_a, secret_a) = signup_app_and_key(&mut a, "f11-a").await;
    let mut b = Client::new(&app.base);
    let (_app_b, secret_b) = signup_app_and_key(&mut b, "f11-b").await;

    let id = submit_3d(&mut a, &format!("Bearer {secret_a}")).await;

    // Fault injection: the generations table disappears under the running app,
    // so every read of it errors while the router still tracks A's job.
    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    let pool = sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite");
    sqlx::query("ALTER TABLE generations RENAME TO generations_unavailable")
        .execute(&pool)
        .await
        .expect("break the table");
    pool.close().await;

    let p = b.get_with(&format!("/v1/models3d/{id}"), &[("authorization", &format!("Bearer {secret_b}"))]).await;
    assert_eq!(p.status, 500, "a DB error must be an error, not an unchecked answer: {:?}", p.body);
    let raw = p.body.to_string();
    assert!(!raw.contains("assets") && !raw.contains(&id), "nothing of A's job may leak to B: {raw}");
}

// ─── L17: stored request metadata, and spend per key of it ──────────────────────
//
// A job's `metadata` (a string map of at most 1 KB) is kept on its row and its
// request log, echoed on every answer, and filters `/v1/logs` and `/v1/stats`
// by `metadata.<key>=<value>`, so spend splits by project and asset.

#[tokio::test]
async fn a_jobs_metadata_is_kept_echoed_and_splits_logs_and_spend() {
    let app = spawn_app().await;
    let mut c = Client::new(&app.base);
    let (_, secret) = signup_app_and_key(&mut c, "meta").await;
    let auth = format!("Bearer {secret}");
    let mut b = Client::new(&app.base);
    let submit = |metadata: Value| json!({ "model": "mock/priced-video", "prompt": "x", "metadata": metadata });
    let castle = b.post_with("/v1/videos/generations", submit(json!({ "project": "castle", "asset": "knight" })), &[("authorization", &auth)]).await;
    assert_eq!(castle.status, 200, "{:?}", castle.body);
    assert_eq!(castle.body["metadata"], json!({ "project": "castle", "asset": "knight" }), "echoed at submit");
    let forest = b.post_with("/v1/videos/generations", submit(json!({ "project": "forest" })), &[("authorization", &auth)]).await;
    assert_eq!(forest.status, 200, "{:?}", forest.body);
    let id = castle.body["id"].as_str().unwrap();
    let read = b.get_with(&format!("/v1/videos/{id}"), &[("authorization", &auth)]).await;
    assert_eq!(read.body["metadata"], json!({ "project": "castle", "asset": "knight" }), "echoed on a read: {:?}", read.body);

    let logs = b.get_with("/v1/logs?metadata.project=castle", &[("authorization", &auth)]).await;
    assert_eq!(logs.status, 200, "{:?}", logs.body);
    let ids: Vec<&str> = logs.body["data"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [id], "{:?}", logs.body);
    let both = b.get_with("/v1/logs?metadata.project=castle&metadata.asset=knight", &[("authorization", &auth)]).await;
    assert_eq!(both.body["total"], 1, "keys combine: {:?}", both.body);
    let stats = b.get_with("/v1/stats?metadata.project=castle", &[("authorization", &auth)]).await;
    assert_eq!(stats.status, 200, "{:?}", stats.body);
    assert_eq!(stats.body["total_requests"], 1, "{:?}", stats.body);
    assert!((stats.body["total_cost_usd"].as_f64().unwrap() - 0.5).abs() < 1e-9, "the castle's spend alone: {:?}", stats.body);

    for (bad, code) in [
        (json!({ "project": 5 }), "param_out_of_range"),
        (json!(["a"]), "param_out_of_range"),
        (json!({ "bad key": "x" }), "param_out_of_range"),
        (json!({ "big": "x".repeat(1100) }), "param_too_long"),
    ] {
        let r = b.post_with("/v1/videos/generations", submit(bad.clone()), &[("authorization", &auth)]).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str(), r.body["error"]["param"].as_str()), (400, Some(code), Some("metadata")), "{bad}: {:?}", r.body);
    }
    let bad = b.get_with("/v1/logs?metadata.bad%20key=x", &[("authorization", &auth)]).await;
    assert_eq!(bad.status, 400, "a filter key metadata cannot hold: {:?}", bad.body);
}

// ─── L18: cancelling at the vendor, and refunding quota ──────────────────────
//
// A job that is cancelled or fails gives back what it was billed at submit:
// the key's quota, the row's cost (so `usage` reads 0) and its log's (so
// `/v1/stats` counts what was kept). A cancel reports whether the vendor took
// it: the mock video vendor does; the mock 3D vendor has no cancel.

/// A fresh org's key with a $5 budget: its id, and its bearer header.
async fn budgeted_key(c: &mut Client, tag: &str) -> (String, String) {
    signup(c, &unique_email(tag), &format!("{tag}-org")).await;
    let csrf = c.csrf().await;
    let created = c
        .post_with(
            "/v1/keys",
            json!({ "name": format!("{tag}-key"), "token_quota": 5.0, "scopes": "generate,read" }),
            &[("x-csrf-token", &csrf)],
        )
        .await;
    assert_eq!(created.status, 201, "create key failed: {:?}", created.body);
    (created.body["id"].as_str().unwrap().to_string(), format!("Bearer {}", created.body["key"].as_str().unwrap()))
}

async fn tokens_used(owner: &mut Client, key_id: &str) -> f64 {
    let key = owner.get(&format!("/v1/keys/{key_id}")).await;
    assert_eq!(key.status, 200, "{:?}", key.body);
    key.body["tokens_used"].as_f64().expect("tokens_used")
}

async fn cancel_job(b: &mut Client, id: &str, auth: &str) -> Resp {
    b.send(reqwest::Method::PATCH, &format!("/v1/generations/{id}"), Some(json!({ "status": "cancelled" })), &[("authorization", auth)]).await
}

#[tokio::test]
async fn a_cancelled_job_is_stopped_at_the_vendor_and_refunded() {
    let app = spawn_app().await;
    let mut owner = Client::new(&app.base);
    let (key_id, auth) = budgeted_key(&mut owner, "refund-cancel").await;
    let mut b = Client::new(&app.base);
    let sub = b.post_with("/v1/videos/generations", json!({ "model": "mock/priced-video", "prompt": "x" }), &[("authorization", &auth)]).await;
    assert_eq!(sub.status, 200, "{:?}", sub.body);
    assert!((tokens_used(&mut owner, &key_id).await - 0.5).abs() < 1e-9, "billed at submit");

    let id = sub.body["id"].as_str().unwrap();
    let cancelled = cancel_job(&mut b, id, &auth).await;
    assert_eq!(cancelled.status, 200, "{:?}", cancelled.body);
    assert_eq!(
        (cancelled.body["status"].as_str(), cancelled.body["vendor_cancelled"].as_bool(), cancelled.body["cost_usd"].as_f64()),
        (Some("cancelled"), Some(true), Some(0.0)),
        "{:?}", cancelled.body
    );
    assert_eq!(tokens_used(&mut owner, &key_id).await, 0.0, "the quota is back");
    let read = b.get_with(&format!("/v1/videos/{id}"), &[("authorization", &auth)]).await;
    assert_eq!((read.body["status"].as_str(), read.body["usage"]["cost_usd"].as_f64()), (Some("cancelled"), Some(0.0)), "{:?}", read.body);
    let stats = b.get_with("/v1/stats", &[("authorization", &auth)]).await;
    assert_eq!(stats.body["total_cost_usd"].as_f64(), Some(0.0), "spend counts what was kept: {:?}", stats.body);
}

#[tokio::test]
async fn a_failed_job_is_refunded_and_a_vendor_without_a_cancel_says_so() {
    let app = spawn_app().await;
    let mut owner = Client::new(&app.base);
    let (key_id, auth) = budgeted_key(&mut owner, "refund-fail").await;
    let mut b = Client::new(&app.base);

    let sub = b.post_with("/v1/models3d/generations", json!({ "model": "mock/priced-fail-3d", "prompt": "x" }), &[("authorization", &auth)]).await;
    assert_eq!(sub.status, 200, "{:?}", sub.body);
    assert!((tokens_used(&mut owner, &key_id).await - 0.25).abs() < 1e-9, "billed at submit");
    let id = sub.body["id"].as_str().unwrap().to_string();
    let mut last = Value::Null;
    for _ in 0..50 {
        last = b.get_with(&format!("/v1/models3d/{id}"), &[("authorization", &auth)]).await.body;
        if last["status"] == "failed" {
            break;
        }
    }
    assert_eq!((last["status"].as_str(), last["usage"]["cost_usd"].as_f64()), (Some("failed"), Some(0.0)), "{last}");
    assert_eq!(tokens_used(&mut owner, &key_id).await, 0.0, "a failure gives the quota back");
    let again = b.get_with(&format!("/v1/models3d/{id}"), &[("authorization", &auth)]).await;
    assert_eq!(again.body["usage"]["cost_usd"].as_f64(), Some(0.0), "and reads so from the row: {:?}", again.body);

    let sub = b.post_with("/v1/models3d/generations", json!({ "model": "mock/priced-3d", "prompt": "x" }), &[("authorization", &auth)]).await;
    assert_eq!(sub.status, 200, "{:?}", sub.body);
    let cancelled = cancel_job(&mut b, sub.body["id"].as_str().unwrap(), &auth).await;
    assert_eq!(
        (cancelled.body["status"].as_str(), cancelled.body["vendor_cancelled"].as_bool(), cancelled.body["cost_usd"].as_f64()),
        (Some("cancelled"), Some(false), Some(0.0)),
        "the mock 3D vendor has no cancel; the job is refunded all the same: {:?}", cancelled.body
    );
    assert_eq!(tokens_used(&mut owner, &key_id).await, 0.0);
}

// ─── FU-NOORG: a hosted account in no org (2026-11-13) ─────────────────────────
//
// A hosted account comes to belong to no organization in each of the ways below
// and stays signed in. It then acts in no org (`active_org: null`), and nothing
// it does may land in or act on the deployment's default org, which is the
// operator's: in hosted mode no org is not the default org.

/// The ways a hosted account comes to belong to no organization. A signup
/// whose org fails to be made is no longer one: since 2026-11-15 it leaves no
/// account (`a_hosted_signup_that_fails_leaves_nothing_behind`).
const INTO_NO_ORG: [&str; 4] = [
    "deleted its only org",
    "was removed from its only org",
    "left its only org (an admin removing themself)",
    "handed its org over, then was removed",
];

/// A second connection to the server's database file.
async fn db_file(app: &TestApp) -> sqlx::sqlite::SqlitePool {
    let url = format!("sqlite://{}?mode=rwc", app.db_path().display());
    sqlx::sqlite::SqlitePool::connect(&url).await.expect("open sqlite")
}

async fn user_id_of(c: &mut Client) -> String {
    let me = c.get("/v1/auth/me").await;
    assert_eq!(me.status, 200, "{:?}", me.body);
    me.body["user"]["id"].as_str().expect("user id").to_string()
}

/// A new account invited by `inviter` into `org` with `role`, signed in, and its email.
async fn join(app: &TestApp, inviter: &mut Client, org: &str, role: &str) -> (Client, String) {
    let email = unique_email(role);
    let csrf = inviter.csrf().await;
    let invite = inviter.post_with(&format!("/v1/orgs/{org}/members"), json!({ "email": email, "role": role }), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(invite.status, 200, "invite: {:?}", invite.body);
    let token = invite.body["_dev_token"].as_str().expect("dev invite token").to_string();
    let mut joined = Client::new(&app.base);
    let accept = joined.post(&format!("/v1/auth/invitations/{token}/accept"), json!({ "password": PASSWORD })).await;
    assert_eq!(accept.status, 200, "accept: {:?}", accept.body);
    (joined, email)
}

async fn remove_member(by: &mut Client, org: &str, user_id: &str) {
    let csrf = by.csrf().await;
    let r = by.delete(&format!("/v1/orgs/{org}/members/{user_id}"), &[("x-csrf-token", &csrf)]).await;
    assert_eq!(r.status, 204, "remove {user_id} from {org}: {:?}", r.body);
}

/// A signed-in account that came to belong to no org the way `how` says, and its email.
async fn in_no_org(app: &TestApp, how: &str) -> (Client, String) {
    let mut owner = Client::new(&app.base);
    let owner_email = unique_email("owner");
    let (c, email) = match how {
        "deleted its only org" => {
            assert_eq!(signup(&mut owner, &owner_email, "Deleted Org").await.status, 200);
            let org = first_org_id(&mut owner).await;
            let csrf = owner.csrf().await;
            let deleted = owner.delete(&format!("/v1/orgs/{org}"), &[("x-csrf-token", &csrf)]).await;
            assert_eq!(deleted.status, 204, "{:?}", deleted.body);
            (owner, owner_email)
        }
        "was removed from its only org" => {
            assert_eq!(signup(&mut owner, &owner_email, "Removing Org").await.status, 200);
            let org = first_org_id(&mut owner).await;
            let (mut admin, email) = join(app, &mut owner, &org, "admin").await;
            let id = user_id_of(&mut admin).await;
            remove_member(&mut owner, &org, &id).await;
            (admin, email)
        }
        "left its only org (an admin removing themself)" => {
            assert_eq!(signup(&mut owner, &owner_email, "Left Org").await.status, 200);
            let org = first_org_id(&mut owner).await;
            let (mut admin, email) = join(app, &mut owner, &org, "admin").await;
            let id = user_id_of(&mut admin).await;
            remove_member(&mut admin, &org, &id).await;
            (admin, email)
        }
        "handed its org over, then was removed" => {
            assert_eq!(signup(&mut owner, &owner_email, "Handed Org").await.status, 200);
            let org = first_org_id(&mut owner).await;
            let (mut admin, _) = join(app, &mut owner, &org, "admin").await;
            let (admin_id, owner_id) = (user_id_of(&mut admin).await, user_id_of(&mut owner).await);
            let csrf = owner.csrf().await;
            let handed = owner.post_with(&format!("/v1/orgs/{org}/transfer-owner"), json!({ "new_owner_user_id": admin_id }), &[("x-csrf-token", &csrf)]).await;
            assert_eq!(handed.status, 204, "{:?}", handed.body);
            remove_member(&mut admin, &org, &owner_id).await;
            (owner, owner_email)
        }
        other => panic!("no such way into no org: {other}"),
    };
    let mut c = c;
    let me = c.get("/v1/auth/me").await;
    assert_eq!((me.status, me.body["orgs"].clone(), me.body["active_org"].clone()), (200, json!([]), Value::Null), "{how}: the account should act in no org: {:?}", me.body);
    (c, email)
}

/// At most `n` characters of `v`, for a failure message.
fn cut(v: &Value, n: usize) -> String {
    v.to_string().chars().take(n).collect()
}

/// FU-NOORG: an account in no org has no org to invite anyone into. `POST
/// /v1/users` scoped its invitation to the active org "or the default org", so
/// each of these accounts (account role owner, or admin for the invited ones)
/// invited anyone, as Admin, into the deployment's default org, and the
/// invitee joined it: its members, keys, generations and settings.
#[tokio::test]
async fn a_hosted_account_in_no_org_invites_no_one_into_the_default_org() {
    let app = spawn_app().await;
    let default_org = litegen::api::middleware::DEFAULT_ORG_ID;
    let mut answered = Vec::new();
    for how in INTO_NO_ORG {
        let (mut c, _) = in_no_org(&app, how).await;
        let csrf = c.csrf().await;
        let invite = c.post_with("/v1/users", json!({ "email": unique_email("invitee"), "role": "admin" }), &[("x-csrf-token", &csrf)]).await;
        if (invite.status, invite.body["error"]["code"].as_str()) != (403, Some("no_active_org")) {
            // What the invitee could do with it.
            let accepted = match invite.body["_dev_token"].as_str() {
                Some(token) => Client::new(&app.base).post(&format!("/v1/auth/invitations/{token}/accept"), json!({ "password": PASSWORD })).await.status,
                None => 0,
            };
            answered.push(format!("{how}: {} {}; its invitee's accept: {accepted}", invite.status, cut(&invite.body, 160)));
        }
    }
    let pool = db_file(&app).await;
    let (invitations,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM invitations WHERE org_id = ?").bind(default_org).fetch_one(&pool).await.expect("count");
    pool.close().await;
    let members = Client::new(&app.base).get_with(&format!("/v1/orgs/{default_org}/members"), &[("authorization", &format!("Bearer {MASTER_KEY}"))]).await;
    assert_eq!(members.status, 200, "{:?}", members.body);
    assert!(
        answered.is_empty() && invitations == 0 && members.body == json!([]),
        "{} of {} ways into no org still invite into the default org:\n{}\ninvitations into it: {invitations}; its members now: {}",
        answered.len(),
        INTO_NO_ORG.len(),
        answered.join("\n"),
        members.body
    );
}

/// FU-NOORG guard: what an account in no org needs keeps working, whichever
/// way it got there: it reads and changes itself, sees and ends its sessions,
/// lists its (no) orgs and connected apps, and signs out. Catches a fix that
/// leaves it nothing at all, as a single-tenant member who was removed has.
#[tokio::test]
async fn a_hosted_account_in_no_org_keeps_its_own_account() {
    let app = spawn_app().await;
    for how in INTO_NO_ORG {
        let (mut c, email) = in_no_org(&app, how).await;
        let account = c.get("/v1/account").await;
        assert_eq!((account.status, account.body["email"].as_str()), (200, Some(email.as_str())), "{how}: {:?}", account.body);
        let orgs = c.get("/v1/orgs").await;
        assert_eq!((orgs.status, orgs.body.clone()), (200, json!([])), "{how}");
        let grants = c.get("/v1/oauth/grants").await;
        assert_eq!((grants.status, grants.body.clone()), (200, json!([])), "{how}");

        // A second sign-in, seen and ended from the first.
        let mut other = Client::new(&app.base);
        let login = other.post("/v1/auth/login", json!({ "email": email, "password": PASSWORD })).await;
        assert_eq!(login.status, 200, "{how}: {:?}", login.body);
        let sessions = c.get("/v1/account/sessions").await;
        assert_eq!(sessions.status, 200, "{how}: {:?}", sessions.body);
        let mine = litegen::auth::secrets::sha256_hex(&c.cookies["litegen_session"]);
        let theirs = sessions.body.as_array().expect("sessions").iter().filter_map(|s| s["id"].as_str()).find(|id| *id != mine);
        let theirs = theirs.unwrap_or_else(|| panic!("{how}: the other sign-in is listed: {:?}", sessions.body)).to_string();
        let csrf = c.csrf().await;
        let ended = c.delete(&format!("/v1/account/sessions/{theirs}"), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(ended.status, 204, "{how}: {:?}", ended.body);
        assert_eq!(other.get("/v1/auth/me").await.status, 401, "{how}: the other sign-in ended");

        let csrf = c.csrf().await;
        let changed = c.patch_with("/v1/account", json!({ "current_password": PASSWORD, "new_password": format!("{PASSWORD}-new") }), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(changed.status, 200, "{how}: a new password: {:?}", changed.body);

        let csrf = c.csrf().await;
        let out = c.post_with("/v1/auth/logout", json!({}), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(out.status, 204, "{how}: {:?}", out.body);
        assert_eq!(c.get("/v1/auth/me").await.status, 401, "{how}: signed out");
    }
}

/// FU-NOORG guard: an account in no org starts over. It makes an org and acts
/// there as its Owner (an invitation it sends goes into that org), or it
/// accepts an invitation into someone else's.
#[tokio::test]
async fn a_hosted_account_in_no_org_can_make_an_org_or_accept_an_invitation() {
    let app = spawn_app().await;
    let mut inviter = Client::new(&app.base);
    assert_eq!(signup(&mut inviter, &unique_email("inviter"), "Inviting Org").await.status, 200);
    let inviting = first_org_id(&mut inviter).await;
    for how in INTO_NO_ORG {
        let (mut c, _) = in_no_org(&app, how).await;
        let csrf = c.csrf().await;
        let made = c.post_with("/v1/orgs", json!({ "name": "Starting Over" }), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(made.status, 200, "{how}: {:?}", made.body);
        let org = made.body["id"].as_str().expect("org id").to_string();
        let me = c.get("/v1/auth/me").await;
        assert_eq!((me.body["active_org"].as_str(), me.body["orgs"][0]["role"].as_str()), (Some(org.as_str()), Some("owner")), "{how}: {:?}", me.body);
        let csrf = c.csrf().await;
        let invite = c.post_with("/v1/users", json!({ "email": unique_email("new-member"), "role": "member" }), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(invite.status, 200, "{how}: {:?}", invite.body);
        let pool = db_file(&app).await;
        let (into,): (String,) =
            sqlx::query_as("SELECT org_id FROM invitations WHERE id = ?").bind(invite.body["id"].as_str().unwrap()).fetch_one(&pool).await.expect("the invitation");
        pool.close().await;
        assert_eq!(into, org, "{how}: the invitation goes into its new org");

        let (mut c, email) = in_no_org(&app, how).await;
        let csrf = inviter.csrf().await;
        let invited = inviter.post_with(&format!("/v1/orgs/{inviting}/members"), json!({ "email": email, "role": "member" }), &[("x-csrf-token", &csrf)]).await;
        assert_eq!(invited.status, 200, "{how}: {:?}", invited.body);
        let token = invited.body["_dev_token"].as_str().expect("dev invite token").to_string();
        let accepted = Client::new(&app.base).post(&format!("/v1/auth/invitations/{token}/accept"), json!({ "password": PASSWORD })).await;
        assert_eq!(accepted.status, 200, "{how}: {:?}", accepted.body);
        let orgs = c.get("/v1/orgs").await;
        assert_eq!((orgs.body[0]["id"].as_str(), orgs.body[0]["role"].as_str()), (Some(inviting.as_str()), Some("member")), "{how}: {:?}", orgs.body);
    }
}

/// FU-NOORG: the hosted master key belongs to no org, so on the generation
/// routes it starts, quotes and converts nothing, as `/mcp` already has it
/// (docs/mcp/permissions.md: every AI tool but the catalog acts inside an
/// org). Its generations used to land in the default org's default app (a
/// row's org and app default to them), which it could not even read back and
/// whose members could.
#[tokio::test]
async fn the_hosted_master_key_starts_no_generation_outside_an_org() {
    use base64::Engine;
    let app = spawn_app().await;
    let master = format!("Bearer {MASTER_KEY}");
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([90, 120, 200, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("png");
    let photo = base64::engine::general_purpose::STANDARD.encode(&png);
    let mut c = Client::new(&app.base);
    let mut answered = Vec::new();
    for (path, body) in [
        ("/v1/images/generations", json!({ "model": MOCK_MODEL, "prompt": "a lighthouse" })),
        ("/v1/images/segmentations", json!({ "model": "mock/segment-image", "image": photo, "prompts": [{ "type": "box", "x": 2, "y": 2, "w": 8, "h": 8 }] })),
        ("/v1/videos/generations", json!({ "model": "mock/video-gen", "prompt": "a wave" })),
        ("/v1/models3d/generations", json!({ "model": "mock/mesh-3d", "prompt": "a chair" })),
        ("/v1/images/cost", json!({ "model": MOCK_MODEL, "prompt": "a lighthouse" })),
        ("/v1/videos/cost", json!({ "model": "mock/video-gen", "prompt": "a wave" })),
        ("/v1/models3d/cost", json!({ "model": "mock/mesh-3d", "prompt": "a chair" })),
    ] {
        let r = c.post_with(path, body, &[("authorization", &master)]).await;
        if (r.status, r.body["error"]["code"].as_str()) != (403, Some("no_active_org")) {
            answered.push(format!("{path}: {} {}", r.status, cut(&r.body, 160)));
        }
    }
    let converted = reqwest::Client::new()
        .post(format!("{}/v1/utils/models3d/convert?from=glb&to=obj", app.base))
        .header("authorization", master.as_str())
        .header("content-type", "application/octet-stream")
        .body(litegen::providers::model3d::glb::generate_cube_glb("a cube"))
        .send()
        .await
        .expect("convert");
    let status = converted.status().as_u16();
    let body: Value = serde_json::from_str(&converted.text().await.unwrap_or_default()).unwrap_or(Value::Null);
    if (status, body["error"]["code"].as_str()) != (403, Some("no_active_org")) {
        answered.push(format!("/v1/utils/models3d/convert: {status} {}", cut(&body, 160)));
    }

    let pool = db_file(&app).await;
    let mut landed = Vec::new();
    for table in ["generations", "request_logs"] {
        let rows: Vec<(Option<String>, Option<String>)> =
            sqlx::query_as(&format!("SELECT org_id, app_id FROM {table}")).fetch_all(&pool).await.expect("rows");
        if !rows.is_empty() {
            landed.push(format!("{table}: {rows:?}"));
        }
    }
    pool.close().await;
    assert!(
        answered.is_empty() && landed.is_empty(),
        "the hosted master key acted outside an org:\n{}\nrows that landed (org, app): {}",
        answered.join("\n"),
        landed.join("; ")
    );
}
