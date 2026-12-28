//! What the gateway's operator lets an organization use (`docs/management-api.md`): limits beside the ones its Owner sets,
//! which the Owner can read and nobody but the operator can change, and the default for whoever has none. Everybody who signs
//! up to a hosted gateway owns an organization, and one without a vendor key of its own runs on the operator's account: these
//! limits are what holds it there.
//!
//! Each test runs over SQLite, and over a Postgres database of its own where `LITEGEN_PG_TEST_URL` is set. The mock stands in
//! for the vendors; an organization may store a key of its own for it as for any other.

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use futures::FutureExt;
use harness::ReplicaOptions;
use litegen::api::middleware::{AppState, DEFAULT_ORG_ID};
use litegen::config::{AppConfig, Mode};
use litegen::db::DatabaseStore;
use mcp_support::Mcp;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::{harness, mcp_support};

const MASTER: &str = "caps-master-key";
const PASSWORD: &str = "a-long-test-password-1";

/// $5.00 an image.
const DEAR: &str = "mock/expensive-image";
/// $0.10 an image.
const CHEAP: &str = "mock/priced-image";
const FREE: &str = "mock/image-gen";
/// $0.50 a clip, taken when it is submitted.
const CLIP: &str = "mock/priced-video";

// ─── The gateway, and who uses it ───────────────────────────────────────────

struct Gateway {
    app: Router,
    state: Arc<AppState>,
    db: Arc<dyn DatabaseStore>,
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    fn message(&self) -> &str {
        self.body["error"]["message"].as_str().unwrap_or("")
    }

    /// Its status, with the code of a refusal.
    fn said(&self) -> (u16, &str) {
        (self.status, self.code())
    }
}

/// Somebody who signed up, and so the Owner of an organization, with a key of it that holds every scope.
struct Org {
    id: String,
    app: String,
    user: String,
    session: String,
    csrf: String,
    key: String,
}

/// Runs `check` on a hosted gateway, over each database.
async fn on_each_database(check: impl AsyncFn(&Gateway)) {
    on_each_database_as(Mode::Hosted, |_| {}, check).await;
}

async fn on_each_database_as(mode: Mode, tweak: impl Fn(&mut AppConfig), check: impl AsyncFn(&Gateway)) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let gateway = Gateway::over(&url, dir.path(), mode, &tweak).await;
    check(&gateway).await;
    harness::stop_replica(&gateway.state);

    let Some(server) = std::env::var("LITEGEN_PG_TEST_URL").ok().filter(|url| !url.trim().is_empty()) else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let name = format!("litegen_caps_{}", uuid::Uuid::new_v4().simple());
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
            tweak(c);
        })
        .await;
        Gateway { app, state, db }
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Reply {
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
        Reply { status, headers, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) }
    }

    /// The operator, with the master key.
    async fn operator(&self, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.send(method, path, body, &[("authorization", &format!("Bearer {MASTER}"))]).await
    }

    async fn settings(&self, settings: Value) {
        let saved = self.operator("PUT", "/v1/admin/settings", Some(settings)).await;
        assert_eq!(saved.status, 200, "{}", saved.body);
    }

    /// Sets what the operator lets `org` use.
    async fn hold(&self, org: &Org, limits: Value) -> Value {
        let set = self.operator("PUT", &org.cap(), Some(limits)).await;
        assert_eq!(set.status, 200, "{}", set.body);
        set.body
    }

    /// What the operator's limits of `org` count, by the operator's own route.
    async fn spent(&self, org: &Org) -> f64 {
        let cap = self.operator("GET", &org.cap(), None).await;
        assert_eq!(cap.status, 200, "{}", cap.body);
        cap.body["spend_usd"].as_f64().unwrap()
    }

    async fn sign_up(&self, name: &str) -> Org {
        let account = json!({ "email": format!("{name}-{}@example.com", uuid::Uuid::new_v4().simple()), "password": PASSWORD, "org_name": name });
        let signed_up = self.send("POST", "/v1/auth/signup", Some(account), &[]).await;
        assert_eq!(signed_up.status, 200, "{}", signed_up.body);
        let cookie = |name: &str| {
            let set = signed_up.headers.get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()?.split(';').next()?.split_once('='));
            set.filter(|(k, _)| *k == name).map(|(_, v)| v.to_string()).next().expect("a sign-in cookie")
        };
        let mut org = Org {
            id: String::new(),
            app: String::new(),
            user: String::new(),
            session: cookie("litegen_session"),
            csrf: cookie("litegen_csrf"),
            key: String::new(),
        };
        let me = self.owner(&org, "GET", "/v1/auth/me", None).await;
        org.user = me.body["user"]["id"].as_str().expect("their account").to_string();
        org.id = self.owner(&org, "GET", "/v1/orgs", None).await.body[0]["id"].as_str().expect("their organization").to_string();
        org.app = self.owner(&org, "GET", &format!("/v1/orgs/{}/apps", org.id), None).await.body[0]["id"].as_str().expect("its app").to_string();
        let key = self.owner(&org, "POST", "/v1/keys", Some(json!({ "name": "k", "scopes": "generate,read,admin" }))).await;
        org.key = key.body["key"].as_str().unwrap_or_else(|| panic!("{}", key.body)).to_string();
        org
    }

    /// The Owner, signed in to the dashboard.
    async fn owner(&self, org: &Org, method: &str, path: &str, body: Option<Value>) -> Reply {
        let session = format!("litegen_session={}; litegen_csrf={}", org.session, org.csrf);
        let mut headers = vec![("cookie", session.as_str()), ("x-csrf-token", org.csrf.as_str())];
        if !org.id.is_empty() {
            headers.push(("x-litegen-org-id", org.id.as_str()));
        }
        self.send(method, path, body, &headers).await
    }

    /// The organization's own API key.
    async fn key(&self, org: &Org, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.send(method, path, body, &[("authorization", &format!("Bearer {}", org.key))]).await
    }

    async fn image(&self, org: &Org, model: &str) -> Reply {
        self.key(org, "POST", "/v1/images/generations", Some(json!({ "model": model, "prompt": "a lighthouse" }))).await
    }

    /// Gives `org` a key of its own for `provider`.
    async fn own_key(&self, org: &Org, provider: &str) {
        let credential = json!({ "provider": provider, "credentials": { "api_key": "the-organizations-own" } });
        let stored = self.owner(org, "POST", &format!("/v1/orgs/{}/provider-credentials", org.id), Some(credential)).await;
        assert_eq!(stored.status, 200, "{}", stored.body);
    }

    /// The operator's limits as `org`'s people see them, from one of the two routes that show them.
    async fn seen_by(&self, org: &Org, path: &str) -> Option<Value> {
        let listed = self.key(org, "GET", path, None).await;
        assert_eq!(listed.status, 200, "{path}: {}", listed.body);
        let rows = listed.body["data"].as_array().unwrap_or_else(|| panic!("{}", listed.body));
        assert_eq!(listed.body["total"].as_u64(), Some(rows.len() as u64), "{path}: {}", listed.body);
        rows.iter().find(|l| l["entity_type"] == "org_cap").cloned()
    }
}

impl Org {
    fn cap(&self) -> String {
        format!("/v1/admin/orgs/{}/limits", self.id)
    }

    fn limits(&self) -> String {
        format!("/v1/orgs/{}/limits", self.id)
    }
}

/// Each kind of thing a request may make: where it is made, where it is quoted, and a model of it that costs something.
const MEDIA: [(&str, &str, &str); 3] = [
    ("/v1/images/generations", "/v1/images/cost", CHEAP),
    ("/v1/videos/generations", "/v1/videos/cost", CLIP),
    ("/v1/models3d/generations", "/v1/models3d/cost", "mock/priced-3d"),
];

fn asks(model: &str) -> Value {
    json!({ "model": model, "prompt": "a lighthouse" })
}

const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// $0.005 a segmentation.
fn segments() -> Value {
    json!({ "model": "mock/segment-image", "image": PIXEL, "prompts": [{ "type": "box", "x": 0, "y": 0, "w": 1, "h": 1 }] })
}

/// Fails when a refusal its Owner reads names what only the code calls so.
fn speaks_of_the_gateway(refused: &Reply) {
    let said = refused.message();
    assert!(said.contains("gateway") && !said.contains("org_cap"), "whose limit is it? {said}");
}

// ─── Who sets it ────────────────────────────────────────────────────────────

/// The Owner of an organization can raise or delete its limits. The operator's are apart: whatever the Owner does, signed in or
/// with an `admin` key, they stand.
#[tokio::test]
async fn an_owner_cannot_lift_what_the_operator_set() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let set = g.hold(&org, json!({ "max_budget_usd": 7.0 })).await;
        assert_eq!(
            (set["entity_type"].as_str(), set["entity_id"].as_str(), set["org_id"].as_str()),
            (Some("org_cap"), Some(org.id.as_str()), Some(org.id.as_str())),
            "{set}"
        );
        assert_eq!((set["max_budget_usd"].as_f64(), set["spend_usd"].as_f64()), (Some(7.0), Some(0.0)), "{set}");
        let first = g.image(&org, DEAR).await;
        assert_eq!(first.status, 200, "{}", first.body);
        let refused = g.image(&org, DEAR).await;
        assert_eq!(refused.said(), (402, "budget_exceeded"), "$5 of $7 are spent: {}", refused.body);
        speaks_of_the_gateway(&refused);

        let more = json!({ "max_budget_usd": 1000.0 });
        let end_user = "/v1/end-users/somebody/limits".to_string();
        let member = format!("/v1/orgs/{}/members/{}/limits", org.id, org.user);
        for own in [org.limits(), format!("/v1/apps/{}/limits", org.app), member, end_user] {
            assert_eq!(g.owner(&org, "PUT", &own, Some(more.clone())).await.status, 200, "{own}");
            assert_eq!(g.key(&org, "POST", &format!("{own}/reset"), None).await.status, 200, "{own}");
            assert_eq!(g.owner(&org, "DELETE", &own, None).await.status, 200, "{own}");
        }
        for (method, path, body) in [
            ("GET", org.cap(), None),
            ("PUT", org.cap(), Some(more.clone())),
            ("DELETE", org.cap(), None),
            ("POST", format!("{}/reset", org.cap()), None),
            ("GET", "/v1/admin/orgs/limits".to_string(), None),
            ("PUT", "/v1/admin/settings".to_string(), Some(json!({ "default_org_max_budget_usd": 1000.0 }))),
        ] {
            for tried in [g.owner(&org, method, &path, body.clone()).await, g.key(&org, method, &path, body.clone()).await] {
                assert_eq!(tried.status, 403, "{method} {path}: {}", tried.body);
            }
        }
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));
        assert_eq!(g.spent(&org).await, 5.0, "what was refused is not counted");

        // The operator can.
        let reset = g.operator("POST", &format!("{}/reset", org.cap()), None).await;
        assert_eq!((reset.status, reset.body["spend_usd"].as_f64()), (200, Some(0.0)), "{}", reset.body);
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        assert_eq!(g.operator("DELETE", &org.cap(), None).await.body, json!({ "deleted": true }));
        assert_eq!(g.image(&org, DEAR).await.status, 200, "nothing holds it any more");
    })
    .await;
}

/// Its people see it with their other limits, so that nobody has to ask why a request was refused.
#[tokio::test]
async fn an_organizations_people_see_what_the_operator_set() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        for path in ["/v1/limits", "/v1/limits/me", "/v1/limits?entity_type=org_cap"] {
            assert_eq!(g.seen_by(&org, path).await, None, "{path}: nothing is set");
        }
        g.hold(&org, json!({ "max_budget_usd": 7.0, "budget_duration": "30d", "rpm_limit": 600 })).await;
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        for path in ["/v1/limits", "/v1/limits/me", "/v1/limits?entity_type=org_cap"] {
            let seen = g.seen_by(&org, path).await.unwrap_or_else(|| panic!("{path} leaves it out"));
            assert_eq!(
                (seen["max_budget_usd"].as_f64(), seen["spend_usd"].as_f64(), seen["rpm_limit"].as_u64()),
                (Some(7.0), Some(5.0), Some(600)),
                "{path}: {seen}"
            );
        }
        // What the operator noted beside them is the operator's.
        let noted = g.hold(&org, json!({ "max_budget_usd": 7.0, "metadata": { "note": "two invoices late" } })).await;
        assert_eq!(noted["metadata"]["note"], "two invoices late", "{noted}");
        for path in ["/v1/limits", "/v1/limits/me", "/v1/audit?per_page=100"] {
            let seen = g.owner(&org, "GET", path, None).await;
            assert_eq!(seen.status, 200, "{path}: {}", seen.body);
            assert!(!seen.body.to_string().contains("invoices"), "{path}: {}", seen.body);
        }
        let other = g.sign_up("other").await;
        assert_eq!(g.seen_by(&other, "/v1/limits").await, None, "another's stays another's");
        // The organization's own limits are what they were: none.
        assert_eq!(g.owner(&org, "GET", &org.limits(), None).await.said(), (404, "limits_not_found"));
    })
    .await;
}

#[tokio::test]
async fn the_operators_routes_know_an_organization_that_isnt_there() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let nowhere = "/v1/admin/orgs/nowhere/limits";
        for (method, path, body) in [
            ("GET", nowhere.to_string(), None),
            ("PUT", nowhere.to_string(), Some(json!({}))),
            ("DELETE", nowhere.to_string(), None),
            ("POST", format!("{nowhere}/reset"), None),
        ] {
            let answer = g.operator(method, &path, body).await;
            assert_eq!(answer.said(), (404, "org_not_found"), "{method}: {}", answer.body);
        }
        for (method, path) in [("GET", org.cap()), ("DELETE", org.cap()), ("POST", format!("{}/reset", org.cap()))] {
            let answer = g.operator(method, &path, None).await;
            assert_eq!(answer.said(), (404, "limits_not_found"), "{method}: {}", answer.body);
            speaks_of_the_gateway(&answer);
        }
        let bad = g.operator("PUT", &org.cap(), Some(json!({ "max_budget_usd": -1 }))).await;
        assert_eq!(bad.said(), (400, "invalid_limits"), "{}", bad.body);
        let unknown = g.operator("PUT", &org.cap(), Some(json!({ "allowed_models": ["mock/no-such-model"] }))).await;
        assert_eq!(unknown.said(), (400, "unknown_model"), "{}", unknown.body);
        assert_eq!(
            g.operator("PUT", &org.cap(), Some(json!({ "max_budget": 5 }))).await.said(),
            (400, "unknown_field"),
            "a misspelt field would take the budget off"
        );
    })
    .await;
}

/// What the operator reads can be changed and sent back whole, as other limits can. A field there is none of is refused: a budget by
/// another name would be no budget.
#[tokio::test]
async fn what_the_operator_reads_can_be_sent_back() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        g.settings(json!({ "default_org_max_budget_usd": 5.0, "default_org_budget_duration": "30d" })).await;
        let mut read = g.operator("GET", &org.cap(), None).await.body;
        assert_eq!((read["max_budget_usd"].as_f64(), read["follows_default"].as_bool()), (Some(5.0), Some(true)), "{read}");
        read["rpm_limit"] = json!(60);
        let set = g.operator("PUT", &org.cap(), Some(read)).await;
        let of = |l: &Value| {
            (l["max_budget_usd"].as_f64(), l["budget_duration"].as_str().map(str::to_string), l["rpm_limit"].as_u64(), l["follows_default"].as_bool())
        };
        assert_eq!((set.status, of(&set.body)), (200, (Some(5.0), Some("30d".to_string()), Some(60), Some(false))), "{}", set.body);

        let misspelt = g.operator("PUT", &org.cap(), Some(json!({ "max_budget": 1.0 }))).await;
        assert_eq!(misspelt.said(), (400, "unknown_field"), "{}", misspelt.body);
        assert_eq!(g.operator("GET", &org.cap(), None).await.body["max_budget_usd"], 5.0, "and nothing changed");
    })
    .await;
}

/// The operator's list: every organization, and what holds it.
#[tokio::test]
async fn the_operator_reads_what_holds_every_organization() {
    on_each_database(async |g| {
        let (held, free) = (g.sign_up("held").await, g.sign_up("free").await);
        g.hold(&held, json!({ "max_budget_usd": 7.0 })).await;
        g.image(&held, DEAR).await;
        let all = async |query: &str| {
            let list = g.operator("GET", &format!("/v1/admin/orgs/limits{query}"), None).await;
            assert_eq!(list.status, 200, "{}", list.body);
            list.body
        };
        let list = all("").await;
        let of = |org: &Org| list["data"].as_array().unwrap().iter().find(|o| o["org_id"] == org.id.as_str()).cloned().unwrap_or_else(|| panic!("{list}"));
        assert_eq!(
            (of(&held)["name"].as_str(), of(&held)["limits"]["max_budget_usd"].as_f64(), of(&held)["limits"]["spend_usd"].as_f64()),
            (Some("held"), Some(7.0), Some(5.0)),
            "{list}"
        );
        assert_eq!((of(&free)["name"].as_str(), &of(&free)["limits"]), (Some("free"), &Value::Null), "{list}");

        let total = list["total"].as_u64().unwrap();
        // Every database has an organization "Default" for a single-tenant deployment to run on. Here nobody belongs to it, and
        // limits set for it would look like a default for all.
        assert_eq!(total, 2, "{list}");
        assert_eq!((total, list["total_pages"].as_u64()), (list["data"].as_array().unwrap().len() as u64, Some(1)), "{list}");
        let mut paged = Vec::new();
        for page in 1..=total {
            let one = all(&format!("?page={page}&per_page=1")).await;
            assert_eq!(
                (one["total"].as_u64(), one["page"].as_u64(), one["per_page"].as_u64(), one["total_pages"].as_u64()),
                (Some(total), Some(page), Some(1), Some(total)),
                "{one}"
            );
            paged.push(one["data"][0]["org_id"].clone());
        }
        let ids: Vec<Value> = list["data"].as_array().unwrap().iter().map(|o| o["org_id"].clone()).collect();
        assert_eq!(paged, ids, "the pages are the list");
        let newest = ids.iter().position(|id| *id == free.id.as_str()) < ids.iter().position(|id| *id == held.id.as_str());
        assert!(newest, "newest first: {list}");
    })
    .await;
}

/// One of many is found by what is in its name or by how its id begins, in any case, and the pages are of what was found.
#[tokio::test]
async fn the_operator_finds_an_organization_by_its_name_or_the_start_of_its_id() {
    on_each_database(async |g| {
        let mut orgs = Vec::new();
        for (slug, name) in [("blue", "Blue Door Games"), ("green", "Green Door"), ("hundred", "100% Blue")] {
            let org = g.sign_up(slug).await;
            let named = g.owner(&org, "PATCH", &format!("/v1/orgs/{}", org.id), Some(json!({ "name": name }))).await;
            assert_eq!(named.status, 200, "{}", named.body);
            orgs.push(org);
        }
        let find = async |query: &str| {
            let list = g.operator("GET", &format!("/v1/admin/orgs/limits?{query}"), None).await;
            assert_eq!(list.status, 200, "{query}: {}", list.body);
            let mut names: Vec<String> = list.body["data"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap().to_string()).collect();
            names.sort();
            (names, list.body["total"].as_u64().unwrap(), list.body["total_pages"].as_u64().unwrap())
        };
        let found = |names: &[&str]| (names.iter().map(|name| name.to_string()).collect::<Vec<_>>(), names.len() as u64, names.len().min(1) as u64);
        let (begins, goes_on) = orgs[1].id.split_at(9);
        for (query, names) in [
            ("q=blue", &["100% Blue", "Blue Door Games"][..]),
            ("q=DOOR+G", &["Blue Door Games"]),
            // What a pattern would take for "anything" is a character like any other.
            ("q=0%25", &["100% Blue"]),
            ("q=_", &[]),
            (&format!("q={begins}"), &["Green Door"]),
            (&format!("q={}", orgs[1].id.to_uppercase()), &["Green Door"]),
            (&format!("q={goes_on}"), &[]),
            ("q=nobody", &[]),
            // Nobody belongs to the one that every database has, so it isn't there to be found either.
            ("q=default", &[]),
            ("q=", &["100% Blue", "Blue Door Games", "Green Door"]),
        ] {
            assert_eq!(find(query).await, found(names), "{query}");
        }
        let (first, second) = (find("q=door&per_page=1").await, find("q=door&per_page=1&page=2").await);
        assert_eq!((first.1, first.2, second.1, second.2), (2, 2, 2, 2));
        assert_eq!((first.0, second.0), (vec!["Green Door".to_string()], vec!["Blue Door Games".to_string()]), "newest first");
    })
    .await;
}

/// The organization's log says who changed it, from what to what, as it does of its other limits.
#[tokio::test]
async fn a_change_is_in_the_organizations_audit_log() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        g.hold(&org, json!({ "max_budget_usd": 7.0 })).await;
        g.image(&org, DEAR).await;
        g.hold(&org, json!({ "max_budget_usd": 9.0 })).await;
        g.operator("POST", &format!("{}/reset", org.cap()), None).await;
        g.operator("DELETE", &org.cap(), None).await;
        let entries = async || {
            let log = g.owner(&org, "GET", "/v1/audit?per_page=100", None).await;
            assert_eq!(log.status, 200, "{}", log.body);
            let mut of_cap: Vec<Value> = log.body["data"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["target_type"] == "org_cap_limits" && e["target_id"] == org.id.as_str())
                .cloned()
                .collect();
            of_cap.reverse();
            of_cap
        };
        let mut found = entries().await;
        for _ in 0..200 {
            if found.len() >= 4 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            found = entries().await;
        }
        let json_of = |e: &Value, side: &str| e[side].as_str().map(|text| serde_json::from_str::<Value>(text).unwrap()).unwrap_or(Value::Null);
        let mut said: Vec<(String, Option<f64>, Option<f64>)> = found
            .iter()
            .map(|e| {
                assert_eq!(e["actor_label"], "master-key", "{e}");
                let (before, after) = (json_of(e, "before_json"), json_of(e, "after_json"));
                let field = if e["action"] == "limits.reset_spend" { "spend_usd" } else { "max_budget_usd" };
                (e["action"].as_str().unwrap().to_string(), before[field].as_f64(), after[field].as_f64())
            })
            .collect();
        said.sort_by_key(|(action, before, _)| (action.clone(), before.is_some()));
        let want = [
            ("limits.delete", Some(9.0), None),
            ("limits.reset_spend", Some(5.0), Some(0.0)),
            ("limits.update", None, Some(7.0)),
            ("limits.update", Some(7.0), Some(9.0)),
        ];
        assert_eq!(said, want.map(|(action, before, after)| (action.to_string(), before, after)), "{found:?}");
    })
    .await;
}

// ─── What counts ────────────────────────────────────────────────────────────

/// Its budget is what the organization may cost the operator. What runs on the organization's own vendor key costs the operator
/// nothing, so it isn't counted, and an organization that has used its budget up still generates there.
#[tokio::test]
async fn only_what_runs_on_the_gateways_keys_counts() {
    on_each_database(async |g| {
        let (poor, rich) = (g.sign_up("on-the-gateways-keys").await, g.sign_up("on-its-own").await);
        g.own_key(&rich, "mock").await;
        for org in [&poor, &rich] {
            g.hold(org, json!({ "max_budget_usd": 100.0 })).await;
            assert_eq!(g.owner(org, "PUT", &org.limits(), Some(json!({ "max_budget_usd": 1000.0 }))).await.status, 200);
            for (generates, _, model) in MEDIA {
                let made = g.key(org, "POST", generates, Some(asks(model))).await;
                assert_eq!(made.status, 200, "{generates}: {}", made.body);
            }
            let made = g.key(org, "POST", "/v1/images/segmentations", Some(segments())).await;
            assert_eq!(made.status, 200, "{}", made.body);
        }
        let own = async |org: &Org| g.owner(org, "GET", &org.limits(), None).await.body["spend_usd"].as_f64().unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(g.spent(&poor).await, 0.705) && close(own(&poor).await, 0.705), "{} {}", g.spent(&poor).await, own(&poor).await);
        assert_eq!(g.spent(&rich).await, 0.0, "the operator paid for none of it");
        assert!(close(own(&rich).await, 0.705), "its own budget counts what it spends, wherever: {}", own(&rich).await);

        // Used up.
        for org in [&poor, &rich] {
            g.hold(org, json!({ "max_budget_usd": 0.005 })).await;
        }
        for (generates, _, model) in MEDIA {
            assert_eq!(g.key(&poor, "POST", generates, Some(asks(model))).await.said(), (402, "budget_exceeded"), "{generates}");
            let made = g.key(&rich, "POST", generates, Some(asks(model))).await;
            assert_eq!(made.status, 200, "{generates}: {}", made.body);
        }
        assert_eq!(g.key(&poor, "POST", "/v1/images/segmentations", Some(segments())).await.said(), (402, "budget_exceeded"));
        assert_eq!(g.key(&rich, "POST", "/v1/images/segmentations", Some(segments())).await.status, 200);
        let free = g.image(&poor, FREE).await;
        assert_eq!(free.said(), (402, "budget_exceeded"), "litegen has no price for it, and its vendor bills the gateway all the same: {}", free.body);
        assert_eq!(g.image(&rich, FREE).await.status, 200);
    })
    .await;
}

/// An answer from the cache was paid for once.
#[tokio::test]
async fn an_answer_from_the_cache_counts_nothing_against_it() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        g.settings(json!({ "cache_enabled": true })).await;
        g.hold(&org, json!({ "max_budget_usd": 100.0 })).await;
        assert_eq!(g.owner(&org, "PUT", &org.limits(), Some(json!({ "max_budget_usd": 100.0 }))).await.status, 200);
        for outcome in ["miss", "hit"] {
            let made = g.image(&org, DEAR).await;
            assert_eq!((made.status, made.headers["x-litegen-cache"].to_str().unwrap()), (200, outcome), "{}", made.body);
        }
        assert_eq!(
            g.owner(&org, "GET", &org.limits(), None).await.body["spend_usd"].as_f64(),
            Some(10.0),
            "a hit is charged, to whoever the organization charges"
        );
        assert_eq!(g.spent(&org).await, 5.0, "but the operator paid once");
    })
    .await;
}

/// OpenAI on the gateway's key, first, and the mock, which `org` has a key of its own for.
fn mixed_route() -> Value {
    json!({ "routes": [{ "model": "openai/gpt-image-2", "strategy": "fallback",
        "deployments": [{ "provider": "openai", "max_retries": 0 }, { "provider": "mock", "model": CHEAP, "max_retries": 0 }] }] })
}

/// A model route may lead to a deployment on the gateway's key and to one on the organization's own. While nobody knows which will
/// answer, the operator's budget holds the dearest on the gateway's keys, and the organization's own the dearest of all. What is
/// counted is what the gateway's key made.
#[tokio::test]
async fn a_route_over_both_kinds_of_key_counts_what_the_gateways_made() {
    use base64::Engine as _;
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let openai = MockServer::start().await;
    let api_base = format!("{}/v1/images/generations", openai.uri());
    let config = json!({ "enabled": true, "api_key": "the-gateways", "api_base": api_base });
    let with_openai = |c: &mut AppConfig| {
        c.providers.insert("openai".into(), serde_json::from_value(config.clone()).unwrap());
    };
    let png = base64::engine::general_purpose::STANDARD.encode(base64::engine::general_purpose::STANDARD.decode(PIXEL).unwrap());
    on_each_database_as(Mode::Hosted, with_openai, async |g| {
        openai.reset().await;
        let org = g.sign_up("acme").await;
        g.own_key(&org, "mock").await;
        let routed = g.operator("PUT", "/v1/admin/routes", Some(mixed_route())).await;
        assert_eq!(routed.status, 200, "{}", routed.body);
        g.budgets(&org, 100.0).await;
        let quote = g.key(&org, "POST", "/v1/images/cost", Some(json!({ "model": "openai/gpt-image-2", "prompt": "a lighthouse" }))).await;
        let at_openai = quote.body["total_cost_usd"].as_f64().unwrap();
        let ask = async || {
            g.key(
                &org,
                "POST",
                "/v1/images/generations",
                Some(json!({ "model": "openai/gpt-image-2", "prompt": "a lighthouse", "response_format": "b64_json" })),
            )
            .await
        };

        // The gateway's OpenAI fails, and the organization's own key makes it. Held meanwhile, given back after.
        let slow = ResponseTemplate::new(500).set_delay(std::time::Duration::from_millis(1500));
        Mock::given(method("POST")).respond_with(slow).up_to_n_times(1).mount(&openai).await;
        let (made, held) = tokio::join!(ask(), async {
            // One is held after the other.
            let mut held = g.both_spent(&org).await;
            for _ in 0..50 {
                if held.0 > 0.0 && held.1 > 0.0 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                held = g.both_spent(&org).await;
            }
            held
        });
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{}", made.body);
        assert_eq!(held, (0.10, at_openai), "held while it runs");
        assert_eq!(g.both_spent(&org).await, (0.10, 0.0), "the organization's own key made it");

        // The gateway's makes the next.
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "created": 1, "data": [{ "b64_json": png }] })))
            .mount(&openai)
            .await;
        let made = ask().await;
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("openai")), "{}", made.body);
        let (spent, cost) = (g.spent(&org).await, made.body["usage"]["cost_usd"].as_f64().unwrap());
        assert!(cost > 0.0 && (spent - cost).abs() < 1e-9, "{spent} of {cost}");

        // Used up, it goes to the deployment on the organization's own key alone.
        g.hold(&org, json!({ "max_budget_usd": 0.01 })).await;
        let calls = openai.received_requests().await.unwrap().len();
        let made = ask().await;
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{}", made.body);
        assert_eq!(openai.received_requests().await.unwrap().len(), calls, "the gateway's key wasn't asked");
        g.hold(&org, json!({ "max_budget_usd": 0.0 })).await;
        let made = ask().await;
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{}", made.body);
        assert_eq!(openai.received_requests().await.unwrap().len(), calls, "nor with nothing to use on it");
        // With none of its own, it is refused.
        let gone = g.owner(&org, "DELETE", &format!("/v1/orgs/{}/provider-credentials/mock", org.id), None).await;
        assert_eq!(gone.status, 204);
        assert_eq!(ask().await.said(), (402, "budget_exceeded"));
    })
    .await;
}

/// What is held is the dearest price of the deployments that can serve the caller. One nobody here has a key for is sent nothing,
/// so it is no reason to refuse who can pay what the quote says.
#[tokio::test]
async fn only_a_deployment_that_can_serve_the_caller_is_held_for() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        // $0.15 an image at fal, which has no key, and $0.10 at the mock.
        let route = json!({ "routes": [{ "model": "openai/gpt-image-2", "strategy": "fallback",
            "deployments": [{ "provider": "fal", "model": "fal/nano-banana-pro" }, { "provider": "mock", "model": CHEAP }] }] });
        let routed = g.operator("PUT", "/v1/admin/routes", Some(route)).await;
        assert_eq!(routed.status, 200, "{}", routed.body);
        g.hold(&org, json!({ "max_budget_usd": 0.12 })).await;
        let quote = g.key(&org, "POST", "/v1/images/cost", Some(asks("openai/gpt-image-2"))).await;
        assert_eq!(quote.body["total_cost_usd"].as_f64(), Some(0.10), "{}", quote.body);
        let made = g.image(&org, "openai/gpt-image-2").await;
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{}", made.body);
        assert_eq!(g.spent(&org).await, 0.10);
    })
    .await;
}

/// What an organization can't use says nothing about what it is quoted, held and charged. With the gateway's keys closed to it, or
/// too little left for the deployment on them, a route goes to the one on its own key alone, at that one's price.
#[tokio::test]
async fn a_closed_key_is_no_part_of_a_routes_price() {
    let fal = wiremock::MockServer::start().await;
    on_each_database_as(Mode::Hosted, with_vendors(&[("fal", "")], fal.uri()), async |g| {
        fal.reset().await;
        // $0.15 an image at fal, on the gateway's key, and $0.10 at the mock.
        let route = json!({ "routes": [{ "model": "openai/gpt-image-2", "strategy": "fallback",
            "deployments": [{ "provider": "fal", "model": "fal/nano-banana-pro", "max_retries": 0 }, { "provider": "mock", "model": CHEAP }] }] });
        let routed = g.operator("PUT", "/v1/admin/routes", Some(route)).await;
        assert_eq!(routed.status, 200, "{}", routed.body);
        for left in [0.0, 0.14] {
            let org = g.sign_up("acme").await;
            g.own_key(&org, "mock").await;
            g.budgets(&org, 0.12).await;
            g.hold(&org, json!({ "max_budget_usd": left })).await;
            let quote = g.key(&org, "POST", "/v1/images/cost", Some(asks("openai/gpt-image-2"))).await;
            assert_eq!(
                (quote.body["total_cost_usd"].as_f64(), quote.body["breakdown"]["model"].as_str()),
                (Some(0.10), Some(CHEAP)),
                "${left}: {}",
                quote.body
            );
            let made = g.image(&org, "openai/gpt-image-2").await;
            assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "${left}: {}", made.body);
            assert_eq!(g.both_spent(&org).await, (0.10, 0.0), "${left}");
        }
        assert!(fal.received_requests().await.unwrap().is_empty(), "the gateway's key wasn't asked");
    })
    .await;
}

/// A route deals its requests out among those that can serve them. One on a key that is closed to the organization has no share:
/// the requests of its turns would all go to whichever stands behind it.
#[tokio::test]
async fn a_deployment_on_a_closed_key_takes_no_turns() {
    let fal = wiremock::MockServer::start().await;
    on_each_database_as(Mode::Hosted, with_vendors(&[("fal", "")], fal.uri()), async |g| {
        let route = json!({ "routes": [{ "model": "openai/gpt-image-2", "strategy": "weighted_round_robin", "deployments": [
            { "provider": "fal", "model": "fal/nano-banana-pro", "weight": 4 }, { "provider": "mock", "model": DEAR }, { "provider": "mock", "model": CHEAP }] }] });
        let routed = g.operator("PUT", "/v1/admin/routes", Some(route)).await;
        assert_eq!(routed.status, 200, "{}", routed.body);
        for left in [0.0, 0.14] {
            let org = g.sign_up("acme").await;
            g.own_key(&org, "mock").await;
            g.hold(&org, json!({ "max_budget_usd": left })).await;
            let mut dear = 0;
            for _ in 0..12 {
                let made = g.image(&org, "openai/gpt-image-2").await;
                assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{}", made.body);
                dear += usize::from(made.body["usage"]["cost_usd"].as_f64() == Some(5.0));
            }
            assert_eq!(dear, 6, "${left}: of 12 requests, at one weight");
            let quote = g.key(&org, "POST", "/v1/images/cost", Some(asks("openai/gpt-image-2"))).await;
            assert_eq!(quote.body["total_cost_usd"].as_f64(), Some(5.0), "${left}: the first of the heaviest it may go to: {}", quote.body);
        }
        assert!(fal.received_requests().await.unwrap().is_empty());
    })
    .await;
}

/// The operator's budget holds what the gateway's keys may cost, not what the organization's own do. One that covers the gateway's
/// deployment lets a request go there when the organization's own has failed it.
#[tokio::test]
async fn the_operators_budget_holds_the_price_on_the_gateways_keys() {
    let fal = wiremock::MockServer::start().await;
    on_each_database_as(Mode::Hosted, with_vendors(&[("fal", "")], fal.uri()), async |g| {
        answers(&fal, &[("POST", "", 500, json!({ "detail": "down" }))]).await;
        let org = g.sign_up("acme").await;
        g.own_key(&org, "fal").await;
        // $0.15 an image at fal, on its own key, and $0.10 at the mock.
        let route = json!({ "routes": [{ "model": "openai/gpt-image-2", "strategy": "fallback",
            "deployments": [{ "provider": "fal", "model": "fal/nano-banana-pro", "max_retries": 0 }, { "provider": "mock", "model": CHEAP }] }] });
        let routed = g.operator("PUT", "/v1/admin/routes", Some(route)).await;
        assert_eq!(routed.status, 200, "{}", routed.body);
        g.hold(&org, json!({ "max_budget_usd": 0.12 })).await;
        let made = g.image(&org, "openai/gpt-image-2").await;
        assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{}", made.body);
        assert_eq!(g.spent(&org).await, 0.10);
        // $0.02 is left, which doesn't cover the next: that one stays on the organization's own.
        let refused = g.image(&org, "openai/gpt-image-2").await;
        assert_eq!((refused.said(), g.spent(&org).await), ((502, "vendor_error"), 0.10), "{}", refused.body);
    })
    .await;
}

/// The rate, the requests at once and the models hold for every request, whoever's key it runs on.
#[tokio::test]
async fn its_other_limits_hold_whatever_key_a_request_runs_on() {
    use litegen::management::{enforce::acquire_slot, types::EntityType};
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        g.own_key(&org, "mock").await;

        g.hold(&org, json!({ "allowed_models": [FREE] })).await;
        let refused = g.image(&org, DEAR).await;
        assert_eq!(refused.said(), (403, "model_not_allowed"), "{}", refused.body);
        speaks_of_the_gateway(&refused);
        let listed = g.key(&org, "GET", "/v1/models", None).await;
        let ids: Vec<&str> = listed.body["data"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, [FREE], "the list holds what they may use");

        g.hold(&org, json!({ "max_parallel_requests": 1 })).await;
        let running = acquire_slot(&g.state.rate_limiter, EntityType::parse("org_cap").expect("the operator's kind"), &org.id, 1).await.expect("nothing runs");
        let refused = g.image(&org, FREE).await;
        assert_eq!(refused.said(), (429, "parallel_limit_exceeded"), "{}", refused.body);
        speaks_of_the_gateway(&refused);
        // A quote that fetches the clip it is priced by is in flight as well, and nobody pays for it.
        let quote = async |body: Value| g.key(&org, "POST", "/v1/videos/cost", Some(body)).await;
        let of_a_clip = json!({ "model": "mock/priced-edit-video", "prompt": "x", "source_video": { "type": "generation", "value": "no-such-clip" } });
        let refused = quote(of_a_clip.clone()).await;
        assert_eq!(refused.said(), (429, "parallel_limit_exceeded"), "{}", refused.body);
        assert_eq!(quote(json!({ "model": "mock/video-gen", "prompt": "x" })).await.status, 200, "one that fetches nothing waits for nobody");
        drop(running);
        assert_eq!(quote(of_a_clip).await.said(), (404, "source_not_found"));
        assert_eq!(g.image(&org, FREE).await.status, 200);

        g.hold(&org, json!({ "rpm_limit": 1 })).await;
        assert_eq!(g.image(&org, FREE).await.status, 200);
        let refused = g.image(&org, FREE).await;
        assert_eq!(refused.said(), (429, "rate_limit_exceeded"), "{}", refused.body);
        assert!(refused.headers.contains_key("retry-after"));
        speaks_of_the_gateway(&refused);
    })
    .await;
}

/// A budget that is used up is refused before the clip or the mesh a request names is read, as every other is, and says when it
/// starts again.
#[tokio::test]
async fn a_used_up_budget_is_refused_before_anything_is_read() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let clip = json!({ "model": "mock/priced-edit-video", "prompt": "x", "source_video": { "type": "generation", "value": "no-such-clip" } });
        assert_eq!(g.key(&org, "POST", "/v1/videos/generations", Some(clip.clone())).await.status, 404, "nothing holds it: it is told about its clip");
        g.hold(&org, json!({ "max_budget_usd": 5.0, "budget_duration": "30d" })).await;
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        let refused = g.key(&org, "POST", "/v1/videos/generations", Some(clip)).await;
        assert_eq!(refused.said(), (402, "budget_exceeded"), "{}", refused.body);
        speaks_of_the_gateway(&refused);
        let ends = g.operator("GET", &org.cap(), None).await.body["budget_reset_at"].as_str().unwrap().parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        assert!(refused.message().contains("used up") && refused.message().contains(&ends.format("%Y-%m-%d %H:%M UTC").to_string()), "{}", refused.message());
    })
    .await;
}

/// A job that comes to nothing gives back what it was charged, the operator's budget included, whoever sees it end.
#[tokio::test]
async fn a_refund_gives_the_operators_budget_back() {
    on_each_database(async |g| {
        let (org, rich) = (g.sign_up("acme").await, g.sign_up("on-its-own").await);
        g.own_key(&rich, "mock").await;
        for org in [&org, &rich] {
            g.hold(org, json!({ "max_budget_usd": 100.0 })).await;
        }
        let cancelled = g.key(&org, "POST", "/v1/videos/generations", Some(asks(CLIP))).await;
        assert_eq!((cancelled.status, g.spent(&org).await), (200, 0.50), "{}", cancelled.body);
        let id = cancelled.body["id"].as_str().unwrap();
        // Beside the list a server of the version before reads whole or not at all, not in it: it would give nothing back.
        let billing = g.db.get_generation(id).await.unwrap().unwrap().metadata.unwrap()["billing"].clone();
        assert_eq!(billing["org_cap"], org.id.as_str(), "{billing}");
        assert!(!billing["limits"].to_string().contains("org_cap"), "{billing}");
        let answer = g.key(&org, "PATCH", &format!("/v1/generations/{id}"), Some(json!({ "status": "cancelled" }))).await;
        assert_eq!((answer.status, g.spent(&org).await), (200, 0.0), "{}", answer.body);

        // One that its vendor fails.
        let failed = g.key(&org, "POST", "/v1/models3d/generations", Some(asks("mock/priced-fail-3d"))).await;
        assert_eq!((failed.status, g.spent(&org).await), (200, 0.25), "{}", failed.body);
        let path = format!("/v1/models3d/{}", failed.body["id"].as_str().unwrap());
        let mut status = Value::Null;
        for _ in 0..20 {
            status = g.key(&org, "GET", &path, None).await.body["status"].clone();
            if status == "failed" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!((status.as_str(), g.spent(&org).await), (Some("failed"), 0.0));

        // One on the organization's own key was never the operator's to pay for, so it gives nothing back that wasn't taken.
        assert_eq!(g.operator("DELETE", &format!("/v1/orgs/{}/provider-credentials/mock", rich.id), None).await.status, 204);
        assert_eq!(g.image(&rich, DEAR).await.status, 200);
        g.own_key(&rich, "mock").await;
        let own = g.key(&rich, "POST", "/v1/videos/generations", Some(asks(CLIP))).await;
        let id = own.body["id"].as_str().unwrap().to_string();
        assert_eq!(g.db.get_generation(&id).await.unwrap().unwrap().metadata.unwrap()["billing"]["org_cap"], Value::Null);
        assert_eq!(g.key(&rich, "PATCH", &format!("/v1/generations/{id}"), Some(json!({ "status": "cancelled" }))).await.status, 200);
        assert_eq!(g.spent(&rich).await, 5.0);
    })
    .await;
}

// ─── The default ────────────────────────────────────────────────────────────

/// The operator's config, with `vendors` at `uri` on keys of the gateway's.
fn with_vendors(vendors: &'static [(&str, &str)], uri: String) -> impl Fn(&mut AppConfig) {
    move |c| {
        for (name, path) in vendors {
            let config = json!({ "enabled": true, "api_key": "the-gateways", "api_base": format!("{uri}{path}") });
            c.providers.insert(name.to_string(), serde_json::from_value(config).unwrap());
        }
        c.server.vendor_timeout_secs = Some(1);
    }
}

/// $0.20 a clip, from a vendor that has no way to stop one.
const LUMA_CLIP: &str = "luma/ray-flash-2";

impl Gateway {
    /// What the limits its Owner set for `org` count, and what the operator's do.
    async fn both_spent(&self, org: &Org) -> (f64, f64) {
        let own = self.owner(org, "GET", &org.limits(), None).await;
        (own.body["spend_usd"].as_f64().unwrap_or_else(|| panic!("{}", own.body)), self.spent(org).await)
    }

    /// `org` with a budget of its Owner's and one of the operator's, `usd` each.
    async fn budgets(&self, org: &Org, usd: f64) {
        assert_eq!(self.owner(org, "PUT", &org.limits(), Some(json!({ "max_budget_usd": usd }))).await.status, 200);
        self.hold(org, json!({ "max_budget_usd": usd })).await;
    }

    async fn cancel(&self, org: &Org, id: &str) -> Value {
        let cancelled = self.key(org, "PATCH", &format!("/v1/generations/{id}"), Some(json!({ "status": "cancelled" }))).await;
        assert_eq!(cancelled.status, 200, "{}", cancelled.body);
        cancelled.body
    }
}

/// What a vendor answers: to a method and a part of a path, with a status and a body. A text is a web page.
type Says = (&'static str, &'static str, u16, Value);
/// How a job may end: in words, what its vendor says by then, and whether its price counts.
type Endings = Vec<(&'static str, Vec<Says>, bool)>;

/// `vendor` answers as it `says`, from now on.
async fn answers(vendor: &wiremock::MockServer, says: &[Says]) {
    use wiremock::{
        matchers::{method, path_regex},
        Mock, ResponseTemplate,
    };
    vendor.reset().await;
    for (verb, at, status, body) in says {
        let answer = ResponseTemplate::new(*status);
        let answer = match body {
            Value::String(page) => answer.set_body_string(page.as_str()),
            body => answer.set_body_json(body),
        };
        Mock::given(method(*verb)).and(path_regex(*at)).respond_with(answer).mount(vendor).await;
    }
}

impl Gateway {
    /// One round of the poller, which sees a job end that its client doesn't ask about.
    async fn tick(&self) {
        let (state, db) = (&self.state, &self.state.db);
        litegen::proxy::poller::poll_once_presenting(db, &state.router.registry, state.secrets_key, state.mode, &state.router.model3d_store, None).await;
    }

    /// How job `id` ended, as its row has it.
    async fn ended(&self, id: &str) -> (String, String) {
        let row = self.db.get_generation(id).await.unwrap().unwrap();
        (row.status.to_string(), row.error_message.unwrap_or_default())
    }
}

/// Most vendors go on with a job whoever cancels it, and bill the gateway. The organization gets its own money back all the same,
/// but the operator's budget still counts the job: whoever submitted and cancelled all day would never reach it. It gets the
/// price back on the vendor's word that the job never ran, whatever litegen's row, which is a round of the poller behind, says of it.
#[tokio::test]
async fn a_cancelled_job_counts_where_its_vendor_may_bill_for_it() {
    let vendor = wiremock::MockServer::start().await;
    on_each_database_as(Mode::Hosted, with_vendors(&[("luma", ""), ("fal", "")], vendor.uri()), async |g| {
        // Luma has no way to stop one.
        answers(&vendor, &[("POST", "", 201, json!({ "id": "job-1", "state": "queued" }))]).await;
        let org = g.sign_up("acme").await;
        g.budgets(&org, 0.30).await;
        let made = g.key(&org, "POST", "/v1/videos/generations", Some(asks(LUMA_CLIP))).await;
        assert_eq!((made.status, g.both_spent(&org).await), (200, (0.20, 0.20)), "{}", made.body);
        let cancelled = g.cancel(&org, made.body["id"].as_str().unwrap()).await;
        assert_eq!((cancelled["vendor_cancelled"].as_bool(), g.both_spent(&org).await), (Some(false), (0.0, 0.20)), "{cancelled}");
        assert_eq!(g.key(&org, "POST", "/v1/videos/generations", Some(asks(LUMA_CLIP))).await.said(), (402, "budget_exceeded"));

        // fal says which it was: 200 for a request it takes out of its queue, 202 for one that runs, and may still finish.
        for (status, says, row, taken, counts) in [
            (202, "CANCELLATION_REQUESTED", "pending", true, true),
            (200, "OK", "pending", true, false),
            (200, "OK", "processing", true, false),
            (400, "ALREADY_COMPLETED", "pending", false, true),
            (404, "NOT_FOUND", "pending", false, true),
            (500, "", "pending", false, true),
        ] {
            answers(&vendor, &[("POST", "", 200, json!({ "request_id": "r1" })), ("PUT", "/cancel$", status, json!({ "status": says }))]).await;
            let org = g.sign_up("acme").await;
            g.budgets(&org, 5.0).await;
            let made = g.key(&org, "POST", "/v1/videos/generations", Some(asks("fal/ltx-2.3"))).await;
            assert_eq!((made.status, g.both_spent(&org).await), (200, (0.48, 0.48)), "{}", made.body);
            let id = made.body["id"].as_str().unwrap();
            if row == "processing" {
                g.db.update_generation_if_active(id, "processing", 10, None, None, None, None).await.unwrap();
            }
            let cancelled = g.cancel(&org, id).await;
            let counted = if counts { 0.48 } else { 0.0 };
            assert_eq!(
                (cancelled["vendor_cancelled"].as_bool(), g.both_spent(&org).await),
                (Some(taken), (0.0, counted)),
                "{status} {says} on a {row} row: {cancelled}"
            );
        }
    })
    .await;
}

/// A cancel may find that the job is over, which litegen's row, a round of the poller behind, doesn't know yet, or go to a vendor that
/// can't stop one. What such a job cost is its vendor's to say, as at any other end: one that had failed, and isn't billed, gives the
/// operator's budget back.
#[tokio::test]
async fn a_cancel_that_finds_the_job_over_takes_its_vendors_word() {
    let vendor = wiremock::MockServer::start().await;
    let made = format!("{}/made.mp4", vendor.uri());
    let too_late = || ("PUT", "/cancel$", 400, json!({ "status": "ALREADY_COMPLETED" }));
    let at_fal = |error: &str| json!({ "status": "COMPLETED", "error": "no", "error_type": error });
    let runway = |status: &str, code: &str| json!({ "id": "j1", "status": status, "failureCode": code, "output": [made] });
    let replicate = |status: &str| json!({ "id": "j1", "status": status, "started_at": "2026-12-26T00:00:00Z", "output": [made] });
    let alibaba = |status: &str| json!({ "output": { "task_id": "j1", "task_status": status, "message": "no", "video_url": made } });
    let no_longer = || ("POST", "/cancel$", 400, json!({ "code": "UnsupportedOperation", "message": "no" }));
    let jobs: [(&str, &str, Value, Endings); 6] = [
        (
            "videos",
            "fal/ltx-2.3",
            json!({ "request_id": "r1" }),
            vec![
                ("it had failed", vec![too_late(), ("GET", "/status$", 200, at_fal("runner_server_error"))], false),
                ("its run was refused, which fal may bill", vec![too_late(), ("GET", "/status$", 200, at_fal("content_policy_violation"))], true),
                (
                    "it was done",
                    vec![too_late(), ("GET", "/status$", 200, json!({ "status": "COMPLETED" })), ("GET", "", 200, json!({ "video": { "url": made } }))],
                    true,
                ),
                ("nobody says", vec![too_late(), ("GET", "", 503, json!("<html>busy</html>"))], true),
            ],
        ),
        (
            "models3d",
            "fal/hyper3d-rodin",
            json!({ "request_id": "r1" }),
            vec![
                ("it had failed", vec![too_late(), ("GET", "/status$", 200, at_fal("runner_server_error"))], false),
                (
                    "it was done",
                    vec![too_late(), ("GET", "/status$", 200, json!({ "status": "COMPLETED" })), ("GET", "", 200, json!({ "model_mesh": { "url": made } }))],
                    true,
                ),
            ],
        ),
        (
            "videos",
            "runway/gen4.5",
            json!({ "id": "j1" }),
            vec![
                ("it had failed", vec![("GET", "", 200, runway("FAILED", "INTERNAL"))], false),
                ("its input was withheld, which Runway bills", vec![("GET", "", 200, runway("FAILED", "SAFETY.INPUT.TEXT"))], true),
                ("it was done", vec![("GET", "", 200, runway("SUCCEEDED", ""))], true),
            ],
        ),
        (
            "videos",
            "replicate/video",
            json!({ "id": "j1", "status": "starting" }),
            vec![
                ("it had failed", vec![("POST", "/cancel$", 200, replicate("failed")), ("GET", "", 200, replicate("failed"))], false),
                ("it was done", vec![("POST", "/cancel$", 200, replicate("succeeded")), ("GET", "", 200, replicate("succeeded"))], true),
            ],
        ),
        (
            "videos",
            "alibaba/wan3.0-video",
            json!({ "output": { "task_id": "j1", "task_status": "PENDING" } }),
            vec![
                ("it had failed", vec![no_longer(), ("GET", "", 200, alibaba("FAILED"))], false),
                ("it was done", vec![no_longer(), ("GET", "", 200, alibaba("SUCCEEDED"))], true),
                ("it runs", vec![no_longer(), ("GET", "", 200, alibaba("RUNNING"))], true),
            ],
        ),
        // Which has no way to stop one.
        (
            "videos",
            LUMA_CLIP,
            json!({ "id": "j1", "state": "queued" }),
            vec![
                ("it had failed", vec![("GET", "", 200, json!({ "id": "j1", "state": "failed", "failure_reason": "no" }))], false),
                ("it runs", vec![("GET", "", 200, json!({ "id": "j1", "state": "dreaming" }))], true),
            ],
        ),
    ];
    const VENDORS: &[(&str, &str)] = &[("fal", ""), ("runway", ""), ("replicate", ""), ("alibaba", ""), ("luma", "")];
    on_each_database_as(Mode::Hosted, with_vendors(VENDORS, vendor.uri()), async |g| {
        for (kind, model, taken, endings) in &jobs {
            for (what, says, counts) in endings {
                answers(&vendor, &[&says[..], &[("POST", "", 200, taken.clone())]].concat()).await;
                let org = g.sign_up("acme").await;
                g.budgets(&org, 100.0).await;
                let submitted = g.key(&org, "POST", &format!("/v1/{kind}/generations"), Some(asks(model))).await;
                let (price, held) = g.both_spent(&org).await;
                assert!(submitted.status == 200 && price > 0.0 && price == held, "{model}: {} {price} {held}", submitted.body);
                let cancelled = g.cancel(&org, submitted.body["id"].as_str().unwrap()).await;
                let counted = if *counts { price } else { 0.0 };
                assert_eq!((cancelled["vendor_cancelled"].as_bool(), g.both_spent(&org).await), (Some(false), (0.0, counted)), "{model}: {what}: {cancelled}");
            }
        }
    })
    .await;
}

/// What a vendor made and nobody gets is billed to the gateway, whoever sees the job end: its file is gone, its vendor has lost it,
/// it names none, or litegen can't tell what became of it. The organization isn't charged for what it didn't get. What the vendor
/// says it failed to make is nobody's to pay for.
#[tokio::test]
async fn a_result_nobody_gets_counts_where_its_vendor_made_it() {
    let vendor = wiremock::MockServer::start().await;
    let gone = format!("{}/gone", vendor.uri());
    let clip = |state: &str| json!({ "state": state, "assets": { "video": gone }, "failure_reason": "no" });
    let file = |status: &str| json!({ "status": status, "file_id": "f1", "base_resp": { "status_code": 0, "status_msg": "no" } });
    let mesh = |status: &str| json!({ "id": "j1", "status": status, "model_urls": { "glb": gone }, "task_error": { "message": "no" } });
    // fal: "Server errors (HTTP 500+) are never charged", and "Client-side errors like invalid inputs (HTTP 422) may still be charged if a
    // runner spent GPU time processing the request before the error was detected".
    let at_fal = |model| {
        let refused = |kind: &str| {
            let refusal = json!({ "detail": [{ "loc": ["body", "prompt"], "msg": "no", "type": kind }] });
            vec![("GET", "/status$", 200, json!({ "status": "COMPLETED" })), ("GET", "", 422, refusal)]
        };
        let broke = json!({ "status": "COMPLETED", "error": "no", "error_type": "runner_server_error" });
        let endings = vec![
            ("what it made was withheld, which fal may bill", refused("content_policy_violation"), true),
            ("a field was refused before it ran", refused("missing"), false),
            ("its runner broke", vec![("GET", "", 200, broke)], false),
        ];
        (model, json!({ "request_id": "r1" }), endings)
    };
    let ((clips, clip_taken, clip_ends), (meshes, mesh_taken, mesh_ends)) = (at_fal("fal/ltx-2.3"), at_fal("fal/hyper3d-rodin"));
    let jobs: [(&str, &str, Value, Endings); 5] = [
        ("videos", clips, clip_taken, clip_ends),
        ("models3d", meshes, mesh_taken, mesh_ends),
        (
            "videos",
            LUMA_CLIP,
            json!({ "id": "j1", "state": "queued" }),
            vec![
                ("its clip is gone", vec![("GET", "", 200, clip("completed"))], true),
                ("nobody knows its state", vec![("GET", "", 200, clip("melted"))], true),
                ("it failed", vec![("GET", "", 200, clip("failed"))], false),
            ],
        ),
        (
            "videos",
            "minimax/T2V-01",
            json!({ "task_id": "j1", "base_resp": { "status_code": 0 } }),
            vec![
                ("its vendor has lost the clip", vec![("GET", "/files/", 404, json!({ "error": "no such file" })), ("GET", "", 200, file("Success"))], true),
                ("it names no clip", vec![("GET", "", 200, json!({ "status": "Success", "base_resp": { "status_code": 0 } }))], true),
                ("it failed", vec![("GET", "", 200, file("Fail"))], false),
            ],
        ),
        (
            "models3d",
            "meshy/meshy-6-lite",
            json!({ "id": "j1" }),
            vec![
                ("its mesh is gone", vec![("GET", "", 200, mesh("SUCCEEDED"))], true),
                ("it names no mesh", vec![("GET", "", 200, json!({ "id": "j1", "status": "SUCCEEDED" }))], true),
                ("it failed", vec![("GET", "", 200, mesh("FAILED"))], false),
            ],
        ),
    ];
    on_each_database_as(Mode::Hosted, with_vendors(&[("luma", ""), ("minimax", ""), ("meshy", ""), ("fal", "")], vendor.uri()), async |g| {
        for (kind, model, taken, endings) in &jobs {
            for (what, polled, counts) in endings {
                for client_asks in [true, false] {
                    answers(&vendor, &[&[("POST", "", 200, taken.clone())], &polled[..]].concat()).await;
                    let org = g.sign_up("acme").await;
                    g.budgets(&org, 100.0).await;
                    let made = g.key(&org, "POST", &format!("/v1/{kind}/generations"), Some(asks(model))).await;
                    let (price, held) = g.both_spent(&org).await;
                    assert!(made.status == 200 && price > 0.0 && price == held, "{model}: {} {price} {held}", made.body);
                    let id = made.body["id"].as_str().unwrap();
                    if client_asks {
                        g.key(&org, "GET", &format!("/v1/{kind}/{id}"), None).await;
                    } else {
                        g.tick().await;
                    }
                    let (status, error) = g.ended(id).await;
                    let counted = if *counts { price } else { 0.0 };
                    assert_eq!(
                        (status.as_str(), g.both_spent(&org).await),
                        ("failed", (0.0, counted)),
                        "{model}: {what}, seen by its client: {client_asks} ({error})"
                    );
                }
            }
        }
    })
    .await;
}

/// The same of an image, whether its caller waits for it or has it delivered later.
#[tokio::test]
async fn an_image_nobody_gets_counts_where_its_vendor_made_it() {
    let vendor = wiremock::MockServer::start().await;
    let (gone, asked) = (format!("{}/gone.png", vendor.uri()), format!("{}/v1/get_result?id=j1", vendor.uri()));
    let call = |status: u16, body: Value| vec![("POST", "", status, body)];
    let job = |status: u16, body: Value| vec![("POST", "", 200, json!({ "id": "j1", "polling_url": asked })), ("GET", "", status, body)];
    const FAL: &str = "fal/flux-schnell";
    const BFL: &str = "bfl/flux-dev";
    let endings: [(&str, &str, Vec<Says>, bool); 12] = [
        ("a dead link", FAL, call(200, json!({ "images": [{ "url": gone }] })), true),
        ("bytes that aren't base64", FAL, call(200, json!({ "images": [{ "url": "data:image/png;base64,%%" }] })), true),
        ("a web page", FAL, call(200, json!("<html>back soon</html>")), true),
        ("a refusal of the run, which fal may bill", FAL, call(422, json!({ "detail": [{ "msg": "no", "type": "content_policy_violation" }] })), true),
        ("a field that was refused before it ran", FAL, call(422, json!({ "detail": [{ "msg": "no", "type": "missing" }] })), false),
        ("a gateway that gave up waiting", FAL, call(504, json!("<html>Gateway Timeout</html>")), true),
        ("a list of none", FAL, call(200, json!({ "images": [] })), false),
        ("a job with a dead link", BFL, job(200, json!({ "status": "Ready", "result": { "sample": gone } })), true),
        ("a job in a state nobody knows", BFL, job(200, json!({ "status": "Melted" })), true),
        ("a job its vendor no longer knows", BFL, job(404, json!({ "detail": "Not found" })), true),
        ("a job that failed", BFL, job(200, json!({ "status": "Error" })), false),
        // "You are not charged for requests that return a moderated status."
        ("a job whose image was withheld, and isn't billed", BFL, job(200, json!({ "status": "Content Moderated" })), false),
    ];
    let config = with_vendors(&[("fal", ""), ("bfl", "")], vendor.uri());
    let patient = move |c: &mut AppConfig| {
        config(c);
        c.server.vendor_timeout_secs = None;
    };
    on_each_database_as(Mode::Hosted, patient, async |g| {
        for (what, model, says, counts) in &endings {
            for waits in [true, false] {
                if !waits && *model != BFL {
                    continue;
                }
                answers(&vendor, says).await;
                let org = g.sign_up("acme").await;
                g.budgets(&org, 100.0).await;
                let price = g.key(&org, "POST", "/v1/images/cost", Some(asks(model))).await.body["total_cost_usd"].as_f64().unwrap();
                let counted = if *counts { price } else { 0.0 };
                if waits {
                    let refused = g.image(&org, model).await;
                    assert!(refused.status == 502 || refused.status == 400, "{what}: {}", refused.body);
                    assert_eq!(g.both_spent(&org).await, (0.0, counted), "{what}: {}", refused.body);
                    continue;
                }
                let bearer = format!("Bearer {}", org.key);
                let taken = g.send("POST", "/v1/images/generations", Some(asks(model)), &[("authorization", &bearer), ("prefer", "respond-async")]).await;
                assert_eq!((taken.status, g.both_spent(&org).await), (202, (price, price)), "{what}: {}", taken.body);
                g.tick().await;
                let (status, error) = g.ended(taken.body["id"].as_str().unwrap()).await;
                assert_eq!((status.as_str(), g.both_spent(&org).await), ("failed", (0.0, counted)), "{what}, delivered later ({error})");
            }
        }
        // A mask its vendor made, and nothing litegen can read. $0.005.
        answers(&vendor, &call(200, json!({ "masks": [{ "url": "data:image/png;base64,bm90IGFuIGltYWdl" }] }))).await;
        let org = g.sign_up("acme").await;
        g.budgets(&org, 100.0).await;
        let refused = g
            .key(
                &org,
                "POST",
                "/v1/images/segmentations",
                Some(json!({ "model": "fal/sam-3", "image": PIXEL, "prompts": [{ "type": "text", "text": "a fox" }] })),
            )
            .await;
        assert_eq!((refused.said(), g.both_spent(&org).await), ((502, "vendor_error"), (0.0, 0.005)), "{}", refused.body);
    })
    .await;
}

/// A route goes on to its next vendor when a job's own says that it came to nothing and isn't billed, and the request costs what the next
/// one made. One that its vendor may bill ends the request.
#[tokio::test]
async fn a_route_goes_on_after_a_job_that_came_to_nothing() {
    let vendor = wiremock::MockServer::start().await;
    let asked = format!("{}/v1/get_result?id=j1", vendor.uri());
    let config = with_vendors(&[("bfl", "")], vendor.uri());
    let patient = move |c: &mut AppConfig| {
        config(c);
        c.server.vendor_timeout_secs = None;
    };
    on_each_database_as(Mode::Hosted, patient, async |g| {
        let route = json!({ "routes": [{ "model": "bfl/flux-dev", "strategy": "fallback",
            "deployments": [{ "provider": "bfl", "max_retries": 0 }, { "provider": "mock", "model": CHEAP, "max_retries": 0 }] }] });
        let routed = g.operator("PUT", "/v1/admin/routes", Some(route)).await;
        assert_eq!(routed.status, 200, "{}", routed.body);
        for (ending, goes_on) in [("Error", true), ("Content Moderated", true), ("Task not found", false), ("Melted", false)] {
            answers(&vendor, &[("POST", "", 200, json!({ "id": "j1", "polling_url": asked })), ("GET", "", 200, json!({ "status": ending }))]).await;
            let org = g.sign_up("acme").await;
            g.budgets(&org, 100.0).await;
            let quoted = g.key(&org, "POST", "/v1/images/cost", Some(asks("bfl/flux-dev"))).await.body["total_cost_usd"].as_f64().unwrap();
            let made = g.image(&org, "bfl/flux-dev").await;
            if goes_on {
                assert_eq!((made.status, made.body["provider"].as_str()), (200, Some("mock")), "{ending}: {}", made.body);
                assert_eq!(g.both_spent(&org).await, (0.10, 0.10), "{ending}: what the next one made");
            } else {
                assert_eq!(made.said(), (502, "vendor_error"), "{ending}: {}", made.body);
                let (own, operators) = g.both_spent(&org).await;
                assert!(own == 0.0 && (operators - quoted).abs() < 1e-9, "{ending}: {own}, and {operators} of {quoted}");
            }
        }
    })
    .await;
}

/// A vendor that didn't answer in time may have made what it was asked for, and bills it. Nobody else is charged for that.
#[tokio::test]
async fn a_call_its_vendor_never_answered_counts() {
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};
    let slow = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(20))).mount(&slow).await;
    const VENDORS: &[(&str, &str)] = &[("openai", "/v1/images/generations"), ("luma", ""), ("meshy", ""), ("fal", "")];
    on_each_database_as(Mode::Hosted, with_vendors(VENDORS, slow.uri()), async |g| {
        for (generates, quotes, asked) in [
            ("/v1/images/generations", "/v1/images/cost", asks("openai/gpt-image-2")),
            ("/v1/videos/generations", "/v1/videos/cost", asks(LUMA_CLIP)),
            ("/v1/models3d/generations", "/v1/models3d/cost", asks("meshy/meshy-6-lite")),
            ("/v1/images/segmentations", "", json!({ "model": "fal/sam-3", "image": PIXEL, "prompts": [{ "type": "text", "text": "a fox" }] })),
        ] {
            let org = g.sign_up("acme").await;
            g.budgets(&org, 100.0).await;
            let price = match quotes {
                "" => 0.005,
                _ => g.key(&org, "POST", quotes, Some(asked.clone())).await.body["total_cost_usd"].as_f64().unwrap(),
            };
            let unanswered = g.key(&org, "POST", generates, Some(asked)).await;
            assert_eq!(unanswered.said(), (504, "vendor_timeout"), "{generates}: {}", unanswered.body);
            assert_eq!(g.both_spent(&org).await, (0.0, price), "{generates}");
        }
    })
    .await;
}

/// What follows the default follows it at once, wherever it is enforced or shown, and keeps what it has spent. It was copied at
/// first sight, and the copy stood still.
#[tokio::test]
async fn the_default_holds_every_organization_without_limits_of_its_own() {
    on_each_database(async |g| {
        let (org, idle) = (g.sign_up("acme").await, g.sign_up("idle").await);
        let shown = async |org: &Org| {
            let mut seen = Vec::new();
            for path in ["/v1/limits", "/v1/limits/me", "/v1/limits?entity_type=org_cap"] {
                seen.push(g.seen_by(org, path).await);
            }
            let list = g.operator("GET", "/v1/admin/orgs/limits", None).await.body;
            seen.push(list["data"].as_array().unwrap().iter().find(|o| o["org_id"] == org.id.as_str()).map(|o| o["limits"].clone()).filter(|l| !l.is_null()));
            let one = g.operator("GET", &org.cap(), None).await;
            assert!(one.status == 200 || one.said() == (404, "limits_not_found"), "{}", one.body);
            seen.push((one.status == 200).then_some(one.body));
            let of = |l: &Value| {
                (l["max_budget_usd"].as_f64(), l["budget_duration"].as_str().map(str::to_string), l["spend_usd"].as_f64(), l["follows_default"].as_bool())
            };
            let seen: Vec<_> = seen.iter().map(|l| l.as_ref().map(of)).collect();
            assert!(seen.windows(2).all(|w| w[0] == w[1]), "every route says the same: {seen:?}");
            seen[0].clone()
        };
        let follows = |max: f64, duration: Option<&str>, spent: f64| Some((Some(max), duration.map(str::to_string), Some(spent), Some(true)));
        assert_eq!(shown(&org).await, None);

        g.settings(json!({ "default_org_max_budget_usd": 7.0, "default_org_budget_duration": "30d" })).await;
        assert_eq!((shown(&org).await, shown(&idle).await), (follows(7.0, Some("30d"), 0.0), follows(7.0, Some("30d"), 0.0)));
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));

        g.settings(json!({ "default_org_max_budget_usd": 12.0, "default_org_budget_duration": "30d" })).await;
        assert_eq!((shown(&org).await, shown(&idle).await), (follows(12.0, Some("30d"), 5.0), follows(12.0, Some("30d"), 0.0)));
        assert_eq!(g.image(&org, DEAR).await.status, 200, "raised, it holds at once");
        g.settings(json!({ "default_org_max_budget_usd": 3.0, "default_org_budget_duration": "1d" })).await;
        assert_eq!(shown(&org).await, follows(3.0, Some("1d"), 10.0), "another window, and what is spent stays spent");
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"), "lowered, as well");
        let ends = g.operator("GET", &org.cap(), None).await.body["budget_reset_at"].as_str().unwrap().parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        let left = ends - chrono::Utc::now();
        assert!(left > chrono::Duration::hours(23) && left <= chrono::Duration::days(1), "a day from the change: {left}");

        // Taken away, it holds nobody; back again, it finds what was counted.
        g.settings(json!({ "default_org_max_budget_usd": null, "default_org_budget_duration": null })).await;
        assert_eq!((shown(&org).await, shown(&idle).await), (None, None));
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        g.settings(json!({ "default_org_max_budget_usd": 20.0 })).await;
        assert_eq!(shown(&org).await, follows(20.0, None, 10.0));
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        assert_eq!(g.spent(&org).await, 15.0);
    })
    .await;
}

/// Whoever signs up has one default. Each organization they made beside their first had another, three calls each, and a loop
/// of them spent without end.
#[tokio::test]
async fn an_organization_made_beside_the_first_has_no_default_of_its_own() {
    on_each_database_as(
        Mode::Hosted,
        |_| {},
        async |g| {
            let org = g.sign_up("acme").await;
            let another = async |name: &str| {
                let made = g.owner(&org, "POST", "/v1/orgs", Some(json!({ "name": name }))).await;
                assert_eq!(made.status, 200, "{}", made.body);
                format!("/v1/admin/orgs/{}/limits", made.body["id"].as_str().unwrap())
            };
            let before = another("before there was a default").await;
            assert_eq!(g.operator("GET", &before, None).await.said(), (404, "limits_not_found"));
            g.settings(json!({ "default_org_max_budget_usd": 5.0 })).await;
            let second = another("a second").await;
            let held = async |path: &str| {
                let limits = g.operator("GET", path, None).await.body;
                (limits["max_budget_usd"].as_f64(), limits["follows_default"].as_bool())
            };
            assert_eq!(held(&org.cap()).await, (Some(5.0), Some(true)));
            assert_eq!(held(&second).await, (Some(0.0), Some(false)), "it runs on vendor keys of its own");
            // The operator may give it the default all the same.
            assert_eq!(g.operator("DELETE", &second, None).await.status, 200);
            assert_eq!(held(&second).await, (Some(5.0), Some(true)));
        },
    )
    .await;
}

/// Several servers may run one gateway. A default that the operator saves at one holds at another from the next question there:
/// what is shown of an organization, what a change of its limits may leave out, and what one that is made begins with. Limits
/// set there took the default off without a word.
#[tokio::test]
async fn a_default_that_another_instance_saved_holds_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let a = Gateway::over(&url, &dir.path().join("a"), Mode::Hosted, &|_: &mut AppConfig| {}).await;
    let b = Gateway::over(&url, &dir.path().join("b"), Mode::Hosted, &|_: &mut AppConfig| {}).await;
    let org = a.sign_up("acme").await;
    let save = async |usd: Value| a.settings(json!({ "default_org_max_budget_usd": usd })).await;
    let budget = |limits: &Value| (limits["max_budget_usd"].as_f64(), limits["follows_default"].as_bool());

    // Nobody asks B anything between a save at A and what is asked of it here.
    save(json!(5.0)).await;
    assert_eq!(budget(&b.operator("GET", &org.cap(), None).await.body), (Some(5.0), Some(true)), "one organization's");
    save(json!(6.0)).await;
    let page = b.operator("GET", "/v1/admin/orgs/limits", None).await.body;
    let listed = page["data"].as_array().unwrap().iter().find(|o| o["org_id"] == org.id.as_str()).unwrap_or_else(|| panic!("{page}"));
    assert_eq!(budget(&listed["limits"]), (Some(6.0), Some(true)), "everybody's");
    save(Value::Null).await;
    assert_eq!(b.operator("POST", &format!("{}/reset", org.cap()), None).await.said(), (404, "limits_not_found"), "nothing holds it now");
    save(json!(7.0)).await;
    let slowed = b.operator("PUT", &org.cap(), Some(json!({ "rpm_limit": 10 }))).await;
    assert_eq!(slowed.said(), (400, "invalid_limits"), "it says nothing of the budget that it takes off: {}", slowed.body);
    save(Value::Null).await;
    assert_eq!(b.operator("GET", &org.cap(), None).await.said(), (404, "limits_not_found"));
    save(json!(8.0)).await;
    let made = b.owner(&org, "POST", "/v1/orgs", Some(json!({ "name": "a second" }))).await;
    assert_eq!(made.status, 200, "{}", made.body);
    let second = a.operator("GET", &format!("/v1/admin/orgs/{}/limits", made.body["id"].as_str().unwrap()), None).await.body;
    assert_eq!(budget(&second), (Some(0.0), Some(false)), "it has no default of its own");
    // The default for end users is weighed in the same way, by whoever sets an end user's limits.
    assert_eq!(a.key(&org, "POST", "/v1/end-users", Some(json!({ "id": "cust_1" }))).await.status, 201);
    a.settings(json!({ "default_end_user_max_budget_usd": 5.0 })).await;
    let slowed = b.key(&org, "PUT", "/v1/end-users/cust_1/limits", Some(json!({ "rpm_limit": 10 }))).await;
    assert_eq!(slowed.said(), (400, "invalid_limits"), "{}", slowed.body);
    a.settings(json!({ "default_end_user_max_budget_usd": null })).await;
    b.operator("GET", &org.cap(), None).await;
    a.settings(json!({ "default_end_user_max_budget_usd": 5.0 })).await;
    let made = b.key(&org, "POST", "/v1/end-users", Some(json!({ "id": "cust_2", "limits": { "rpm_limit": 10 } }))).await;
    assert_eq!(made.said(), (400, "invalid_limits"), "{}", made.body);
    a.settings(json!({ "default_end_user_max_budget_usd": null })).await;
    assert_eq!(b.key(&org, "PUT", "/v1/end-users/cust_1/limits", Some(json!({ "rpm_limit": 10 }))).await.status, 200);
    for gateway in [&a, &b] {
        harness::stop_replica(&gateway.state);
    }
}

/// Whoever hangs up while an organization is made gets none that follows the default, nor one that nobody hears of: the server
/// drops a request whose caller is gone, between any two of its steps.
#[tokio::test]
async fn whoever_hangs_up_while_an_organization_is_made_gets_no_second_default() {
    on_each_database_as(
        Mode::Hosted,
        |_| {},
        async |g| {
            let org = g.sign_up("acme").await;
            g.settings(json!({ "default_org_max_budget_usd": 5.0 })).await;
            let session = format!("litegen_session={}; litegen_csrf={}", org.session, org.csrf);
            // They go after one look at the request, after two, and so on, until one is answered.
            for looks in 1.. {
                let request = Request::builder().method("POST").uri("/v1/orgs").header("cookie", &session).header("x-csrf-token", &org.csrf);
                let body = Body::from(json!({ "name": format!("after {looks}") }).to_string());
                let mut asked = Box::pin(g.app.clone().oneshot(request.header("content-type", "application/json").body(body).unwrap()));
                let mut answered = false;
                for _ in 0..looks {
                    answered = futures::poll!(&mut asked).is_ready();
                    if answered {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
                }
                if answered {
                    assert!(looks > 2, "it was made in one go, so this shows nothing");
                    break;
                }
            }
            // Whatever goes on without its caller has had its time.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let made = g.operator("GET", "/v1/admin/orgs/limits", None).await.body["data"].as_array().unwrap().clone();
            let others: Vec<&Value> = made.iter().filter(|o| o["name"].as_str().is_some_and(|name| name.starts_with("after "))).collect();
            assert!(!others.is_empty(), "{made:?}");
            for one in others {
                assert_eq!((one["limits"]["max_budget_usd"].as_f64(), one["limits"]["follows_default"].as_bool()), (Some(0.0), Some(false)), "{one}");
                let log = g.operator("GET", &format!("/v1/audit?action=org.create&org_id={}", one["org_id"].as_str().unwrap()), None).await.body;
                assert_eq!(log["total"], 1, "{one}: {log}");
            }
        },
    )
    .await;
}

/// Limits of its own end the following, and taking them away begins it again.
#[tokio::test]
async fn an_organization_with_limits_of_its_own_does_not_follow() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        g.settings(json!({ "default_org_max_budget_usd": 7.0 })).await;
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        let nothing_to_take = g.operator("DELETE", &org.cap(), None).await;
        assert_eq!(nothing_to_take.said(), (404, "limits_not_found"), "{}", nothing_to_take.body);

        let own = g.hold(&org, json!({ "max_budget_usd": 50.0 })).await;
        assert_eq!((own["spend_usd"].as_f64(), own["follows_default"].as_bool()), (Some(5.0), Some(false)), "what it spent stays: {own}");
        g.settings(json!({ "default_org_max_budget_usd": 1.0 })).await;
        assert_eq!(g.image(&org, DEAR).await.status, 200, "its own holds, not the default");
        let kept = g.operator("GET", &org.cap(), None).await.body;
        assert_eq!((kept["max_budget_usd"].as_f64(), kept["spend_usd"].as_f64()), (Some(50.0), Some(10.0)), "{kept}");

        assert_eq!(g.operator("DELETE", &org.cap(), None).await.status, 200);
        let follows = g.operator("GET", &org.cap(), None).await.body;
        assert_eq!((follows["max_budget_usd"].as_f64(), follows["follows_default"].as_bool()), (Some(1.0), Some(true)), "{follows}");
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));
        // No budget at all is a choice too, and one to make: whoever only means to slow it down hasn't made it.
        for silent in [json!({}), json!({ "rpm_limit": 60 })] {
            let refused = g.operator("PUT", &org.cap(), Some(silent)).await;
            assert_eq!((refused.said(), refused.body["error"]["param"].as_str()), ((400, "invalid_limits"), Some("max_budget_usd")), "{}", refused.body);
            assert!(refused.message().contains("($1)") && refused.message().contains("null"), "what stands, and what to send: {}", refused.message());
        }
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));
        g.hold(&org, json!({ "max_budget_usd": null, "rpm_limit": 600 })).await;
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        // Where there is no default, nothing's place is taken.
        g.settings(json!({ "default_org_max_budget_usd": null })).await;
        assert_eq!(g.hold(&org, json!({ "rpm_limit": 600 })).await["max_budget_usd"], Value::Null);
    })
    .await;
}

/// A default of nothing: an organization generates on vendor keys of its own, or not at all, whatever litegen thinks that the
/// model costs, and is told so. A list of the models it can use has none but its own keys'.
#[tokio::test]
async fn a_default_of_nothing_leaves_an_organization_its_own_keys() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let usable = async || {
            let listed = g.key(&org, "GET", "/v1/models?available=true", None).await.body["data"].as_array().unwrap().len();
            let all = g.key(&org, "GET", "/v1/models", None).await.body;
            assert_eq!(all["data"].as_array().unwrap().iter().filter(|m| m["is_available"] == true).count(), listed);
            listed
        };
        assert!(usable().await > 0);
        g.settings(json!({ "default_org_max_budget_usd": 0.0 })).await;
        assert_eq!(usable().await, 0, "none it could generate with");
        let free = g.image(&org, FREE).await;
        assert_eq!(free.said(), (402, "budget_exceeded"), "one priced at nothing runs on the gateway's account all the same: {}", free.body);
        for (generates, _, model) in MEDIA {
            let refused = g.key(&org, "POST", generates, Some(asks(model))).await;
            assert_eq!(refused.said(), (402, "budget_exceeded"), "{generates}: {}", refused.body);
            speaks_of_the_gateway(&refused);
            assert!(refused.message().contains("own key") && !refused.message().contains("used up"), "what they can do: {}", refused.message());
        }
        g.own_key(&org, "mock").await;
        assert!(usable().await > 0);
        assert_eq!(g.image(&org, FREE).await.status, 200);
        for (generates, _, model) in MEDIA {
            let made = g.key(&org, "POST", generates, Some(asks(model))).await;
            assert_eq!(made.status, 200, "{generates}: {}", made.body);
        }
        assert_eq!(g.spent(&org).await, 0.0);
    })
    .await;
}

/// A single-tenant deployment runs on one organization itself, and the default is not for that one. Others there follow it.
#[tokio::test]
async fn the_default_is_not_for_the_organization_a_deployment_runs_on() {
    on_each_database_as(
        Mode::SingleTenant,
        |_| {},
        async |g| {
            g.settings(json!({ "default_org_max_budget_usd": 1.0 })).await;
            let made = g.operator("POST", "/v1/images/generations", Some(asks(DEAR))).await;
            assert_eq!(made.status, 200, "{}", made.body);
            let own = format!("/v1/admin/orgs/{DEFAULT_ORG_ID}/limits");
            assert_eq!(g.operator("GET", &own, None).await.said(), (404, "limits_not_found"));
            let listed = g.operator("GET", "/v1/limits", None).await.body;
            assert_eq!(listed["data"], json!([]), "{listed}");

            // The Owner of the deployment is its operator, and makes a second organization.
            let owner = g.sign_up("the-deployments").await;
            assert_eq!(owner.id, DEFAULT_ORG_ID);
            let second = g.owner(&owner, "POST", "/v1/orgs", Some(json!({ "name": "second" }))).await;
            let cap = g.owner(&owner, "GET", &format!("/v1/admin/orgs/{}/limits", second.body["id"].as_str().unwrap()), None).await;
            assert_eq!((cap.status, cap.body["max_budget_usd"].as_f64()), (200, Some(1.0)), "{}", cap.body);
            // Limits of its own hold there too, if that is what the operator wants.
            assert_eq!(g.operator("PUT", &own, Some(json!({ "max_budget_usd": 1.0 }))).await.status, 200);
            assert_eq!(g.operator("POST", "/v1/images/generations", Some(asks(DEAR))).await.said(), (402, "budget_exceeded"));
        },
    )
    .await;
}

/// The default for end users is followed the same way. It was copied when an end user was first seen, and then stood still.
#[tokio::test]
async fn end_users_follow_their_default_the_same_way() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let bearer = format!("Bearer {}", org.key);
        let image_for = async |who: &str| {
            let headers = [("authorization", bearer.as_str()), ("x-litegen-end-user", who)];
            g.send("POST", "/v1/images/generations", Some(asks(DEAR)), &headers).await
        };
        let shown = async |who: &str| {
            let one = g.key(&org, "GET", &format!("/v1/end-users/{who}/limits"), None).await;
            assert!(one.status == 200 || one.said() == (404, "limits_not_found"), "{}", one.body);
            let user = g.key(&org, "GET", &format!("/v1/end-users/{who}"), None).await.body["limits"].clone();
            let list = g.key(&org, "GET", "/v1/end-users", None).await.body;
            let listed = list["data"].as_array().unwrap().iter().find(|u| u["id"] == who).unwrap()["limits"].clone();
            let one = if one.status == 200 { one.body } else { Value::Null };
            let of = |l: &Value| (l["max_budget_usd"].as_f64(), l["spend_usd"].as_f64(), l["follows_default"].as_bool());
            assert_eq!((of(&one), of(&user)), (of(&listed), of(&listed)), "{who}: every route says the same");
            of(&one)
        };
        g.settings(json!({ "default_end_user_max_budget_usd": 7.0 })).await;
        assert_eq!(image_for("ann").await.status, 200);
        assert_eq!(image_for("ann").await.said(), (402, "budget_exceeded"));
        assert_eq!(g.key(&org, "POST", "/v1/end-users", Some(json!({ "id": "not-yet-seen" }))).await.status, 201);
        assert_eq!(g.key(&org, "PUT", "/v1/end-users/her-own/limits", Some(json!({ "max_budget_usd": 2.0 }))).await.status, 200);
        assert_eq!(shown("ann").await, (Some(7.0), Some(5.0), Some(true)));

        g.settings(json!({ "default_end_user_max_budget_usd": 12.0 })).await;
        assert_eq!((shown("ann").await, shown("not-yet-seen").await), ((Some(12.0), Some(5.0), Some(true)), (Some(12.0), Some(0.0), Some(true))));
        assert_eq!(shown("her-own").await, (Some(2.0), Some(0.0), Some(false)), "limits of one's own stay");
        assert_eq!(image_for("ann").await.status, 200, "raised, it holds at once");
        assert_eq!(image_for("ann").await.said(), (402, "budget_exceeded"));

        g.settings(json!({ "default_end_user_max_budget_usd": null })).await;
        assert_eq!(shown("ann").await, (None, None, None));
        assert_eq!(image_for("ann").await.status, 200);
        let rows = g.key(&org, "GET", "/v1/limits?entity_type=end_user", None).await.body;
        assert_eq!((rows["total"].as_u64(), rows["data"][0]["max_budget_usd"].as_f64()), (Some(1), Some(2.0)), "nothing holds the others: {rows}");
        // Nobody by that name: there is nothing to show, default or not.
        g.settings(json!({ "default_end_user_max_budget_usd": 12.0 })).await;
        assert_eq!(g.key(&org, "GET", "/v1/end-users/nobody/limits", None).await.said(), (404, "limits_not_found"));
        assert_eq!(g.key(&org, "POST", "/v1/end-users/nobody/limits/reset", None).await.said(), (404, "limits_not_found"));
    })
    .await;
}

/// Limits set for an end user take the default's place too, so they say what of the budget: whoever only means to slow one customer down
/// would lift what bounds it. A refusal leaves nobody behind that it was for.
#[tokio::test]
async fn an_end_users_limits_say_what_of_the_default_budget() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let set = async |who: &str, limits: Value| g.key(&org, "PUT", &format!("/v1/end-users/{who}/limits"), Some(limits)).await;
        let create = async |who: &str, limits: Value| g.key(&org, "POST", "/v1/end-users", Some(json!({ "id": who, "limits": limits }))).await;
        // Where there is no default, nothing's place is taken.
        assert_eq!((set("before", json!({ "rpm_limit": 60 })).await.status, create("also", json!({})).await.status), (200, 201));

        g.settings(json!({ "default_end_user_max_budget_usd": 1.0, "default_end_user_budget_duration": "30d" })).await;
        for silent in [json!({}), json!({ "rpm_limit": 60 })] {
            for (refused, field) in [(set("ann", silent.clone()).await, "max_budget_usd"), (create("bob", silent.clone()).await, "limits.max_budget_usd")] {
                assert_eq!((refused.said(), refused.body["error"]["param"].as_str()), ((400, "invalid_limits"), Some(field)), "{}", refused.body);
                let said = refused.message();
                assert!(said.contains("($1 every 30d)") && said.contains("this end user") && said.contains("null"), "what stands, and what to send: {said}");
            }
        }
        // An assistant is told the same, and `null` arrives as such.
        let assistant = Mcp::new(&g.app, "/admin/mcp").bearer(&org.key);
        let silent = [
            assistant.call("set_end_user_limits", json!({ "end_user_id": "ann", "rpm_limit": 60 })).await,
            assistant.call("create_end_user", json!({ "id": "bob", "limits": { "rpm_limit": 60 } })).await,
        ];
        for refused in silent {
            assert!(refused["isError"] == true && refused.to_string().contains("max_budget_usd") && refused.to_string().contains("null"), "{refused}");
        }
        assert_eq!(g.key(&org, "GET", "/v1/end-users", None).await.body["total"].as_u64(), Some(2), "nobody was registered on the way");

        // Said, either stands.
        let slowed = set("ann", json!({ "rpm_limit": 60, "max_budget_usd": 1.0 })).await;
        assert_eq!((slowed.status, slowed.body["max_budget_usd"].as_f64()), (200, Some(1.0)), "{}", slowed.body);
        let free = create("bob", json!({ "rpm_limit": 60, "max_budget_usd": null })).await;
        assert_eq!(
            (free.status, &free.body["limits"]["max_budget_usd"], free.body["limits"]["follows_default"].as_bool()),
            (201, &Value::Null, Some(false)),
            "{}",
            free.body
        );
        let said = assistant.call("set_end_user_limits", json!({ "end_user_id": "ann", "rpm_limit": 600, "max_budget_usd": null })).await;
        assert!(said["isError"] != true, "{said}");
        // Without limits of its own, one follows the default.
        let made = g.key(&org, "POST", "/v1/end-users", Some(json!({ "id": "cat" }))).await;
        assert_eq!((made.status, made.body["limits"]["max_budget_usd"].as_f64()), (201, Some(1.0)), "{}", made.body);
    })
    .await;
}

/// Whoever saves another setting, a script written before there were such budgets say, takes nobody's away: what a save leaves out
/// stays, and `null` takes it away. There is nothing in the configuration file for it to go back to.
#[tokio::test]
async fn a_save_that_names_no_default_budget_leaves_it() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let bearer = format!("Bearer {}", org.key);
        let for_ann = async |model: &str| {
            let headers = [("authorization", bearer.as_str()), ("x-litegen-end-user", "ann")];
            g.send("POST", "/v1/images/generations", Some(asks(model)), &headers).await
        };
        let stored = async || {
            let saved = g.operator("GET", "/v1/admin/settings", None).await.body["settings"].clone();
            ["default_org_max_budget_usd", "default_org_budget_duration", "default_end_user_max_budget_usd", "default_end_user_budget_duration"].map(|field| saved[field].clone())
        };
        let all = json!({ "default_org_max_budget_usd": 0, "default_org_budget_duration": "30d", "default_end_user_max_budget_usd": 1, "default_end_user_budget_duration": "1d" });
        g.settings(all).await;
        assert_eq!(g.image(&org, CHEAP).await.said(), (402, "budget_exceeded"));

        g.settings(json!({ "cost_markup_percent": 5 })).await;
        assert_eq!(stored().await, [json!(0.0), json!("30d"), json!(1.0), json!("1d")]);
        assert_eq!(g.image(&org, CHEAP).await.said(), (402, "budget_exceeded"), "the operator said 0, and has not said otherwise");

        g.settings(json!({ "default_org_budget_duration": null, "default_org_max_budget_usd": 100 })).await;
        assert_eq!(stored().await, [json!(100.0), Value::Null, json!(1.0), json!("1d")]);
        assert_eq!(for_ann(DEAR).await.said(), (402, "budget_exceeded"), "nor of the end users'");
        assert_eq!(g.image(&org, DEAR).await.status, 200);

        g.settings(json!({ "default_end_user_max_budget_usd": null, "default_org_max_budget_usd": null })).await;
        assert_eq!(stored().await, [Value::Null, Value::Null, Value::Null, json!("1d")]);
        assert_eq!(for_ann(DEAR).await.status, 200);
    })
    .await;
}

/// The configuration file can hold the default, so a gateway anybody may sign up to is never without one, not even before
/// anybody has saved a setting. A default saved on the way takes its place, window and all, until it is taken off again.
#[tokio::test]
async fn the_configuration_file_can_hold_the_default() {
    let from_the_file = |c: &mut AppConfig| {
        c.default_org_max_budget_usd = Some(0.0);
        c.default_org_budget_duration = Some("1mo".into());
        c.default_end_user_max_budget_usd = Some(1.0);
    };
    on_each_database_as(Mode::Hosted, from_the_file, async |g| {
        let org = g.sign_up("acme").await;
        assert_eq!(g.image(&org, FREE).await.said(), (402, "budget_exceeded"));
        let view = async || g.operator("GET", "/v1/admin/settings", None).await.body;
        let (budget, stored) = (|usd: f64, window: Value| json!({ "max_budget_usd": usd, "budget_duration": window }), view().await);
        assert_eq!(
            (&stored["effective_default_org_budget"], &stored["effective_default_end_user_budget"]),
            (&budget(0.0, json!("1mo")), &budget(1.0, Value::Null))
        );
        assert_eq!(stored["settings"]["default_org_max_budget_usd"], Value::Null, "{stored}");
        let held = g.operator("GET", &org.cap(), None).await.body;
        assert_eq!(
            (held["max_budget_usd"].as_f64(), held["budget_duration"].as_str(), held["follows_default"].as_bool()),
            (Some(0.0), Some("1mo"), Some(true)),
            "{held}"
        );

        g.settings(json!({ "default_org_max_budget_usd": 5.0 })).await;
        assert_eq!(view().await["effective_default_org_budget"], budget(5.0, Value::Null));
        assert_eq!(g.image(&org, DEAR).await.status, 200);
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));
        g.settings(json!({ "default_org_max_budget_usd": null })).await;
        assert_eq!(view().await["effective_default_org_budget"], budget(0.0, json!("1mo")));
    })
    .await;
}

/// The settings take what a budget takes.
#[tokio::test]
async fn the_default_is_a_budget() {
    on_each_database(async |g| {
        for (bad, names) in [
            (json!({ "default_org_max_budget_usd": -1 }), "default_org_max_budget_usd"),
            (json!({ "default_org_max_budget_usd": 1, "default_org_budget_duration": "fortnight" }), "budget_duration"),
        ] {
            let refused = g.operator("PUT", "/v1/admin/settings", Some(bad)).await;
            assert_eq!(refused.said(), (400, "invalid_settings"), "{}", refused.body);
            assert!(refused.message().contains(names), "{}", refused.message());
        }
        g.settings(json!({ "default_org_max_budget_usd": 0, "default_org_budget_duration": "1mo" })).await;
        let saved = g.operator("GET", "/v1/admin/settings", None).await.body;
        assert_eq!(
            (saved["settings"]["default_org_max_budget_usd"].as_f64(), saved["settings"]["default_org_budget_duration"].as_str()),
            (Some(0.0), Some("1mo")),
            "{saved}"
        );
    })
    .await;
}

/// A window is one of an amount. Saved where no amount is, it would do nothing, whatever the configuration file holds, and whoever saved
/// it would think that it does.
#[tokio::test]
async fn a_default_window_goes_with_an_amount() {
    let from_the_file = |c: &mut AppConfig| {
        c.default_org_max_budget_usd = Some(5.0);
        c.default_org_budget_duration = Some("1mo".into());
    };
    on_each_database_as(Mode::Hosted, from_the_file, async |g| {
        for (amount, window) in
            [("default_org_max_budget_usd", "default_org_budget_duration"), ("default_end_user_max_budget_usd", "default_end_user_budget_duration")]
        {
            let stored = async || g.operator("GET", "/v1/admin/settings", None).await.body["settings"][window].clone();
            let refuses = async |settings: Value| {
                let refused = g.operator("PUT", "/v1/admin/settings", Some(settings)).await;
                assert_eq!((refused.said(), refused.body["error"]["param"].as_str()), ((400, "invalid_settings"), Some(amount)), "{}", refused.body);
                assert!(refused.message().contains(amount) && refused.message().contains(window), "{}", refused.message());
            };
            refuses(json!({ window: "1d" })).await;
            refuses(json!({ window: "1d", amount: null })).await;
            assert_eq!(stored().await, Value::Null);
            g.settings(json!({ window: "1d", amount: 3.0 })).await;
            g.settings(json!({ window: "7d" })).await;
            assert_eq!(stored().await, json!("7d"), "the amount is stored");
            // Whoever takes the amount off sends the window back as they read it.
            g.settings(json!({ window: "7d", amount: null })).await;
            g.settings(json!({ window: "7d", "cost_markup_percent": 5 })).await;
            refuses(json!({ window: "1d" })).await;
            assert_eq!(stored().await, json!("7d"));
            g.settings(json!({ window: null })).await;
            assert_eq!(stored().await, Value::Null);
        }
    })
    .await;
}

// ─── The quote ──────────────────────────────────────────────────────────────

/// A quote refuses a model its caller may not use, as the generation does. It gave a price for it.
#[tokio::test]
async fn a_quote_refuses_a_model_its_caller_may_not_use() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let key = g.key(&org, "GET", "/v1/keys", None).await.body["data"][0]["id"].as_str().unwrap().to_string();
        let only = json!({ "allowed_models": [FREE] });
        let all = json!({ "mode": "all", "models": [] });
        let some = json!({ "mode": "select", "models": [FREE] });
        let pool = format!("/v1/orgs/{}/allowed-models", org.id);
        let access = format!("/v1/apps/{}/allowed-models", org.app);
        let (own, of_key) = (org.limits(), format!("/v1/keys/{key}/limits"));
        let member = format!("/v1/orgs/{}/members/{}/limits", org.id, org.user);
        for (who, path, narrow, widen) in [
            ("the organization's pool", &pool, &some, &all),
            ("the app's access", &access, &some, &all),
            ("the organization's limits", &own, &only, &json!({})),
            ("the key's limits", &of_key, &only, &json!({})),
            ("the member's limits", &member, &only, &json!({})),
            ("the operator's limits", &org.cap(), &only, &json!({})),
        ] {
            let set = async |body: &Value| {
                let by_operator = path.starts_with("/v1/admin");
                let set = if by_operator { g.operator("PUT", path, Some(body.clone())).await } else { g.owner(&org, "PUT", path, Some(body.clone())).await };
                assert_eq!(set.status, 200, "{who}: {}", set.body);
            };
            set(narrow).await;
            for (generates, quotes, model) in MEDIA {
                let quote = g.key(&org, "POST", quotes, Some(asks(model))).await;
                assert_eq!(quote.said(), (403, "model_not_allowed"), "{who}, {quotes}: {}", quote.body);
                assert_eq!(quote.body, g.key(&org, "POST", generates, Some(asks(model))).await.body, "{who}: in the same words");
            }
            assert_eq!(g.key(&org, "POST", "/v1/images/cost", Some(asks(FREE))).await.status, 200, "{who}: one it may use");
            // Before the clip its price follows is looked for.
            let clip = json!({ "model": "mock/priced-edit-video", "prompt": "x", "source_video": { "type": "generation", "value": "no-such-clip" } });
            assert_eq!(g.key(&org, "POST", "/v1/videos/cost", Some(clip)).await.said(), (403, "model_not_allowed"), "{who}");
            set(widen).await;
            for (_, quotes, model) in MEDIA {
                assert_eq!(g.key(&org, "POST", quotes, Some(asks(model))).await.status, 200, "{who}, {quotes}");
            }
        }
    })
    .await;
}

/// What something costs is a fair question of somebody who can't pay for it. And a quote is for nobody in particular: it names no
/// end user, so none is refused, or seen.
#[tokio::test]
async fn a_quote_asks_for_no_budget_and_no_end_user() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        g.hold(&org, json!({ "max_budget_usd": 0.0, "rpm_limit": 1 })).await;
        assert_eq!(g.owner(&org, "PUT", &org.limits(), Some(json!({ "max_budget_usd": 0.0 }))).await.status, 200);
        assert_eq!(g.owner(&org, "POST", "/v1/end-users/mallory/block", None).await.status, 200);
        let bearer = format!("Bearer {}", org.key);
        for who in ["mallory", "somebody-new"] {
            for (_, quotes, model) in MEDIA {
                let quote = g.send("POST", quotes, Some(asks(model)), &[("authorization", &bearer), ("x-litegen-end-user", who)]).await;
                assert_eq!(quote.status, 200, "{quotes}: {}", quote.body);
            }
        }
        let known = g.key(&org, "GET", "/v1/end-users", None).await.body;
        assert_eq!(known["total"].as_u64(), Some(1), "{known}");
        // Nor does it write anything: the row of an organization that follows the default is made when it generates.
        assert_eq!(g.spent(&org).await, 0.0);
    })
    .await;
}

// ─── MCP ────────────────────────────────────────────────────────────────────

/// The operator has the routes as tools, and nobody else is shown them.
#[tokio::test]
async fn the_operators_tools_are_the_operators_alone() {
    on_each_database(async |g| {
        let org = g.sign_up("acme").await;
        let tools = ["list_org_caps", "get_org_cap", "set_org_cap", "reset_org_cap", "delete_org_cap"];
        let operator = Mcp::new(&g.app, "/admin/mcp").bearer(MASTER);
        let theirs = Mcp::new(&g.app, "/admin/mcp").bearer(&org.key);
        let (seen, hidden) = (operator.tool_names().await, theirs.tool_names().await);
        for tool in tools {
            assert!(seen.contains(&tool.to_string()), "{tool}: {seen:?}");
            assert!(!hidden.contains(&tool.to_string()), "{tool} is shown to an organization's key");
        }
        let set = operator.call("set_org_cap", json!({ "id": org.id, "max_budget_usd": 0.0 })).await;
        assert!(!set["isError"].as_bool().unwrap_or(false), "{set}");
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));
        let tried = theirs.rpc("tools/call", json!({ "name": "set_org_cap", "arguments": { "id": org.id, "max_budget_usd": 1000.0 } })).await;
        assert!(tried.error.is_some() || tried.result.is_some_and(|r| r["isError"] == true), "{}", tried.body);
        assert_eq!(g.image(&org, DEAR).await.said(), (402, "budget_exceeded"));
        let mine = theirs.call("get_my_limits", json!({})).await;
        assert!(mine.to_string().contains("org_cap"), "they see what holds them: {mine}");
        // In the default's place: an assistant that says nothing of the budget is told what to say, and `null` arrives as such.
        g.settings(json!({ "default_org_max_budget_usd": 1.0 })).await;
        let silent = operator.call("set_org_cap", json!({ "id": org.id, "rpm_limit": 60 })).await;
        assert!(silent["isError"] == true && silent.to_string().contains("max_budget_usd") && silent.to_string().contains("null"), "{silent}");
        let said = operator.call("set_org_cap", json!({ "id": org.id, "rpm_limit": 600, "max_budget_usd": null })).await;
        assert!(said["isError"] != true, "{said}");
        assert_eq!(g.image(&org, DEAR).await.status, 200);
    })
    .await;
}
