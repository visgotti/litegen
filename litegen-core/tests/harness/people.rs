//! A gateway and the people who use it: its operator with the master key, those who sign up and those they invite, over SQLite and
//! over a Postgres database of its own where `LITEGEN_PG_TEST_URL` is set.

// Every test binary includes this module and uses part of it.
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use futures::FutureExt;
use litegen::api::middleware::AppState;
use litegen::config::{AppConfig, Mode};
use litegen::db::DatabaseStore;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness::{self, ReplicaOptions};

pub const MASTER: &str = "the-operators-master-key";
pub const PASSWORD: &str = "a-long-test-password-1";

pub struct Gateway {
    pub app: Router,
    pub state: Arc<AppState>,
    pub db: Arc<dyn DatabaseStore>,
}

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Value,
    /// As it came: an export is no JSON.
    pub text: String,
}

impl Reply {
    pub fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    pub fn message(&self) -> &str {
        self.body["error"]["message"].as_str().unwrap_or("")
    }

    /// Its status, with the code of a refusal.
    pub fn said(&self) -> (u16, &str) {
        (self.status, self.code())
    }

    /// Its body, when all went well.
    #[track_caller]
    pub fn ok(self) -> Value {
        assert!((200..300).contains(&self.status), "{}: {}", self.status, self.body);
        self.body
    }

    /// The sign-in its cookies are.
    #[track_caller]
    pub fn sign_in(&self) -> SignIn {
        let cookie = |name: &str| {
            let set = self.headers.get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()?.split(';').next()?.split_once('='));
            set.filter(|(k, v)| *k == name && !v.is_empty()).map(|(_, v)| v.to_string()).next().unwrap_or_else(|| panic!("no {name}: {}", self.body))
        };
        SignIn { session: cookie("litegen_session"), csrf: cookie("litegen_csrf") }
    }
}

/// A browser somebody is signed in with.
#[derive(Clone)]
pub struct SignIn {
    pub session: String,
    pub csrf: String,
}

/// Somebody with an account, in the organization they act in.
#[derive(Clone)]
pub struct Person {
    pub id: String,
    pub email: String,
    pub org: String,
    pub app: String,
    pub sign_in: SignIn,
}

/// Runs `check` on a gateway in `mode`, over each database.
pub async fn on_each_database(mode: Mode, tweak: impl Fn(&mut AppConfig), check: impl AsyncFn(&Gateway)) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let gateway = Gateway::over(&url, dir.path(), mode, &tweak).await;
    check(&gateway).await;
    harness::stop_replica(&gateway.state);

    let Some(server) = std::env::var("LITEGEN_PG_TEST_URL").ok().filter(|url| !url.trim().is_empty()) else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let name = format!("litegen_people_{}", uuid::Uuid::new_v4().simple());
    let (at, database) = server.split_once("://").and_then(|(scheme, rest)| Some((scheme, rest.split_once('/')?.0))).expect("a URL with a database");
    let admin = sqlx::PgPool::connect(&server).await.expect("connect to LITEGEN_PG_TEST_URL");
    sqlx::query(&format!("CREATE DATABASE {name}")).execute(&admin).await.expect("create the test's database");
    let gateway = Gateway::over(&format!("{at}://{database}/{name}"), dir.path(), mode, &tweak).await;
    // The database goes, whatever the check finds.
    let found = std::panic::AssertUnwindSafe(check(&gateway)).catch_unwind().await;
    harness::stop_replica(&gateway.state);
    drop(gateway);
    let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)")).execute(&admin).await;
    if let Err(failed) = found {
        eprintln!("(over Postgres)");
        std::panic::resume_unwind(failed);
    }
}

impl Gateway {
    async fn over(url: &str, assets: &Path, mode: Mode, tweak: &impl Fn(&mut AppConfig)) -> Gateway {
        use base64::Engine as _;
        let db: Arc<dyn DatabaseStore> = Arc::from(litegen::db::connect(url, Default::default()).await.expect("connect and migrate"));
        let (app, state) = harness::replica(db.clone(), None, assets, ReplicaOptions::default(), |c| {
            c.master_key = Some(MASTER.into());
            c.mode = mode;
            c.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode([7u8; 32]));
            c.dev.expose_invite_tokens = true;
            tweak(c);
        })
        .await;
        Gateway { app, state, db }
    }

    pub async fn send(&self, method: &str, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Reply {
        let mut req = Request::builder().method(method).uri(path);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let req = match body {
            Some(body) => req.header("content-type", "application/json").body(Body::from(body.to_string())),
            None => req.body(Body::empty()),
        };
        let resp = self.app.clone().oneshot(req.unwrap()).await.unwrap();
        let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
        let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Reply { status, headers, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
    }

    /// The operator, with the master key.
    pub async fn operator(&self, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.bearer(MASTER, method, path, body).await
    }

    /// Whoever holds `key`.
    pub async fn bearer(&self, key: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.send(method, path, body, &[("authorization", &format!("Bearer {key}"))]).await
    }

    /// `who`, signed in to the dashboard, acting in their organization.
    pub async fn person(&self, who: &Person, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.browser(&who.sign_in, Some(&who.org), method, path, body).await
    }

    /// `who`, signed in, acting in application `app` of their organization.
    pub async fn in_app(&self, who: &Person, app: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
        let cookies = format!("litegen_session={}; litegen_csrf={}", who.sign_in.session, who.sign_in.csrf);
        let headers =
            [("cookie", cookies.as_str()), ("x-csrf-token", who.sign_in.csrf.as_str()), ("x-litegen-org-id", who.org.as_str()), ("x-litegen-app-id", app)];
        self.send(method, path, body, &headers).await
    }

    /// Whoever is signed in with `sign_in`, acting in `org`, or where litegen puts them.
    pub async fn browser(&self, sign_in: &SignIn, org: Option<&str>, method: &str, path: &str, body: Option<Value>) -> Reply {
        let cookies = format!("litegen_session={}; litegen_csrf={}", sign_in.session, sign_in.csrf);
        let mut headers = vec![("cookie", cookies.as_str()), ("x-csrf-token", sign_in.csrf.as_str())];
        headers.extend(org.map(|org| ("x-litegen-org-id", org)));
        self.send(method, path, body, &headers).await
    }

    /// Somebody signs up with `email`: in hosted mode the Owner of an organization of their own, else of the deployment.
    pub async fn sign_up(&self, email: &str) -> Person {
        let answer = self.send("POST", "/v1/auth/signup", Some(json!({ "email": email, "password": PASSWORD })), &[]).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        let org = answer.body["org"]["id"].as_str().expect("their organization").to_string();
        self.settled(answer, &org).await
    }

    /// Somebody new accepts an invitation of `inviter` to their organization.
    pub async fn invited(&self, inviter: &Person, email: &str, role: &str) -> Person {
        let invited = self.person(inviter, "POST", &format!("/v1/orgs/{}/members", inviter.org), Some(json!({ "email": email, "role": role }))).await.ok();
        let token = invited["_dev_token"].as_str().expect("the invitation's token").to_string();
        let answer = self.send("POST", &format!("/v1/auth/invitations/{token}/accept"), Some(json!({ "password": PASSWORD })), &[]).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        self.settled(answer, &inviter.org).await
    }

    async fn settled(&self, signed_in: Reply, org: &str) -> Person {
        let sign_in = signed_in.sign_in();
        let user = &signed_in.body["user"];
        let apps = self.browser(&sign_in, Some(org), "GET", &format!("/v1/orgs/{org}/apps"), None).await.ok();
        Person {
            id: user["id"].as_str().expect("their account").to_string(),
            email: user["email"].as_str().expect("their address").to_string(),
            org: org.to_string(),
            app: apps[0]["id"].as_str().expect("an app").to_string(),
            sign_in,
        }
    }

    /// Sign in with an address and a password.
    pub async fn log_in(&self, email: &str, password: &str) -> Reply {
        self.send("POST", "/v1/auth/login", Some(json!({ "email": email, "password": password })), &[]).await
    }

    /// A new API key of `who`'s organization, with every scope: its id and its secret.
    pub async fn key_of(&self, who: &Person) -> (String, String) {
        let key = self.person(who, "POST", "/v1/keys", Some(json!({ "name": "k", "scopes": "generate,read,admin" }))).await.ok();
        (key["id"].as_str().unwrap().to_string(), key["key"].as_str().unwrap().to_string())
    }

    /// The entries of `action` in the audit log of `who`'s organization, the newest first, once there are `n`.
    pub async fn audited(&self, who: &Person, action: &str, n: usize) -> Vec<Value> {
        let mut entries = Vec::new();
        for _ in 0..100 {
            let page = self.person(who, "GET", &format!("/v1/audit?action={action}&per_page=100"), None).await.ok();
            entries = page["data"].as_array().unwrap().clone();
            if entries.len() >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(entries.len(), n, "{action}: {entries:?}");
        entries
    }
}

/// What an audit entry holds in `field`, as JSON.
pub fn recorded(entry: &Value, field: &str) -> Value {
    entry[field].as_str().map_or(Value::Null, |text| serde_json::from_str(text).unwrap())
}
