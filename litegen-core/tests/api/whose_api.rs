//! Whose request it was, what failed and who spent what: the request log, the generations, the spend reports, the limits
//! and the keys say it by name and are narrowed by it, and each caller is told no more than they may read.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::Router;
use litegen::config::Mode;
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::testing::TestStore as _;
use litegen::db::LoggedRequest;
use litegen::management::types::Attribution;
use litegen::types::{Application, Organization, Role, Session, User};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "whose-master-key";

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    text: String,
}

impl Reply {
    /// The status, and the code of the error.
    fn refusal(&self) -> (u16, &str) {
        (self.status, self.body["error"]["code"].as_str().unwrap_or_default())
    }

    fn message(&self) -> &str {
        self.body["error"]["message"].as_str().unwrap_or_default()
    }

    fn rows(&self) -> &Vec<Value> {
        self.body["data"].as_array().unwrap_or_else(|| panic!("no list: {} {}", self.status, self.text))
    }

    fn row(&self, id: &str) -> &Value {
        self.rows().iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("no {id}: {}", self.text))
    }
}

/// How a request signs in.
#[derive(Clone)]
enum By {
    Key(String),
    Session(String),
}

struct Org {
    id: String,
    app: String,
}

struct Person {
    id: String,
    by: By,
}

struct Key {
    id: String,
    public_id: String,
    prefix: String,
    by: By,
}

/// A request that was logged.
#[derive(Clone, Copy)]
struct Logged<'a> {
    model: &'a str,
    status: &'a str,
    media_type: &'a str,
    error: Option<&'a str>,
    key: Option<&'a Key>,
    /// Who signed in, or owns the key.
    person: Option<&'a Person>,
    end_user: Option<&'a str>,
    tags: &'a [&'a str],
    at: &'a str,
}

const LOGGED: Logged = Logged {
    model: "mock/image-gen",
    status: "completed",
    media_type: "image",
    error: None,
    key: None,
    person: None,
    end_user: None,
    tags: &[],
    at: "2026-10-01 10:00:00",
};

struct Server {
    app: Router,
    db: Arc<SqliteDatabase>,
    /// Plain SQL on the same file.
    side: sqlx::SqlitePool,
    _dir: tempfile::TempDir,
}

async fn server(mode: Mode) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
    let side = sqlx::SqlitePool::connect(&url).await.unwrap();
    let app = harness::app_over_with(db.clone(), dir.path(), |_| {}, Some(MASTER), mode).await;
    Server { app, db, side, _dir: dir }
}

fn master() -> By {
    By::Key(MASTER.into())
}

/// The organization and the application a single-tenant deployment runs on.
fn deployment() -> Org {
    Org { id: litegen::api::middleware::DEFAULT_ORG_ID.into(), app: litegen::api::middleware::DEFAULT_APP_ID.into() }
}

impl Server {
    async fn send(&self, by: &By, method: &str, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> Reply {
        let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json");
        req = match by {
            By::Key(key) => req.header("authorization", format!("Bearer {key}")),
            By::Session(token) => req.header("cookie", format!("litegen_session={token}")).header("x-csrf-token", format!("csrf-{token}")),
        };
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let resp = self.app.clone().oneshot(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
        let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
        let bytes = axum::body::to_bytes(resp.into_body(), 32 << 20).await.unwrap();
        let text = String::from_utf8_lossy(&bytes).to_string();
        Reply { status, headers, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
    }

    async fn get(&self, by: &By, path: &str) -> Reply {
        self.send(by, "GET", path, &[], None).await
    }

    /// The list at `path`.
    async fn list(&self, by: &By, path: &str) -> Reply {
        let list = self.get(by, path).await;
        assert_eq!(list.status, 200, "{path}: {}", list.text);
        list
    }

    /// The ids of the rows that the list at `path` has, in their order by name.
    async fn ids(&self, by: &By, path: &str) -> Vec<String> {
        let mut ids: Vec<String> = self.list(by, path).await.rows().iter().map(|row| row["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        ids
    }

    async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(&self.side).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// Whatever is logged was asked for yesterday. The statistics go back a year at most, from the day of the test.
    async fn all_of_it_yesterday(&self) {
        self.sql("UPDATE request_logs SET created_at = datetime('now', '-1 day')").await;
    }

    /// An organization called `name`, with an application of the same name.
    async fn org(&self, name: &str) -> Org {
        let now = chrono::Utc::now();
        let (id, app) = (format!("org-{name}"), format!("app-{name}"));
        self.db
            .create_organization(&Organization {
                id: id.clone(),
                name: name.into(),
                slug: id.clone(),
                plan: "free".into(),
                status: "active".into(),
                created_at: now,
                updated_at: now,
            })
            .await
            .unwrap();
        self.db
            .create_application(&Application {
                id: app.clone(),
                org_id: id.clone(),
                name: format!("{name} app"),
                slug: app.clone(),
                status: "active".into(),
                created_at: now,
                updated_at: now,
            })
            .await
            .unwrap();
        Org { id, app }
    }

    /// `name`@example.com, signed in, a member of `org`.
    async fn person(&self, org: &Org, name: &str, role: Role) -> Person {
        let now = chrono::Utc::now();
        let (id, token) = (format!("user-{name}"), format!("session-{name}"));
        let user = User {
            id: id.clone(),
            email: format!("{name}@example.com"),
            password_hash: None,
            role,
            oauth_github_id: None,
            oauth_google_id: None,
            created_at: now,
            updated_at: now,
            last_login_at: None,
            is_active: true,
            sign_in_epoch: 0,
        };
        self.db.create_user(&user).await.unwrap();
        self.db.add_org_member(&org.id, &id, role).await.unwrap();
        self.db
            .create_session(&Session {
                id: token.clone(),
                user_id: id.clone(),
                created_at: now,
                expires_at: now + chrono::Duration::days(7),
                ip: None,
                user_agent: None,
                csrf_token: format!("csrf-{token}"),
            })
            .await
            .unwrap();
        Person { id, by: By::Session(token) }
    }

    async fn key(&self, org: &Org, name: &str, scopes: &str, owner: Option<&Person>) -> Key {
        let pair = litegen::auth::secrets::generate_key_pair();
        let key = self
            .db
            .create_api_key_scoped(&org.id, &org.app, &pair.public_id, name, &pair.secret_hash, &pair.prefix, None, None, scopes, None, None)
            .await
            .unwrap();
        if let Some(owner) = owner {
            self.db.set_api_key_owner(&key.id, &owner.id).await.unwrap();
        }
        Key { id: key.id.to_string(), public_id: pair.public_id, prefix: pair.prefix, by: By::Key(pair.secret) }
    }

    async fn logged(&self, org: &Org, id: &str, what: Logged<'_>) {
        let provider = what.model.split('/').next().unwrap();
        let metadata = json!({ "project": "castle" });
        let whose = Attribution {
            key_id: what.key.map(|k| k.id.clone()),
            user_id: what.person.map(|p| p.id.clone()),
            end_user: what.end_user.map(str::to_string),
            tags: what.tags.iter().map(|t| t.to_string()).collect(),
        };
        let request = LoggedRequest {
            id,
            model: what.model,
            provider,
            status: what.status,
            media_type: what.media_type,
            cost_usd: 0.5,
            latency_ms: 10,
            error: what.error,
            metadata: Some(&metadata),
            org_id: Some(&org.id),
            app_id: Some(&org.app),
            attributed: Some(&whose),
            cache_hit: false,
        };
        self.db.log(&request).await.unwrap();
        self.sql(&format!("UPDATE request_logs SET created_at = '{}' WHERE id = '{id}'", what.at)).await;
    }

    /// A generation of the same id beside its log row, with a prompt, a picture and what the vendor calls it.
    async fn generated(&self, org: &Org, id: &str, what: Logged<'_>) {
        self.logged(org, id, what).await;
        let metadata = json!({ "request": { "prompt": "a secret garden" }, "end_user": what.end_user, "assets": [{ "index": 0, "kind": "image", "format": "png", "url": "https://files.example/secret.png" }] });
        let (key, person) = (what.key.map(|k| k.id.clone()), what.person.map(|p| p.id.clone()));
        sqlx::query(
            "INSERT INTO generations (id, key_id, user_id, model, provider, media_type, status, progress, result_url, error_message, cost_usd, metadata, org_id, app_id, created_at) \
             VALUES (?, ?, ?, ?, 'mock', ?, ?, 100, 'https://files.example/secret.png', ?, 0.5, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(key)
        .bind(person)
        .bind(what.model)
        .bind(what.media_type)
        .bind(what.status)
        .bind(what.error)
        .bind(metadata.to_string())
        .bind(&org.id)
        .bind(&org.app)
        .bind(what.at)
        .execute(&self.side)
        .await
        .unwrap();
    }
}

/// The log said what was asked for and never by whom: neither the key, the person, the customer it was for nor its tags.
#[tokio::test]
async fn a_logged_request_says_whose_it_was() {
    let s = server(Mode::SingleTenant).await;
    let ann = s.person(&deployment(), "ann", Role::Admin).await;
    let key = s.key(&deployment(), "iOS app", "generate,read", Some(&ann)).await;
    let picture = || Some(json!({ "model": "mock/image-gen", "prompt": "a fox" }));
    let for_alice = [("x-litegen-end-user", "alice"), ("x-litegen-tags", "web,spring sale")];
    for (by, headers) in [(&key.by, &for_alice[..]), (&ann.by, &[]), (&master(), &[])] {
        let made = s.send(by, "POST", "/v1/images/generations", headers, picture()).await;
        assert_eq!(made.status, 200, "{}", made.text);
    }
    let log = s.list(&master(), "/v1/logs").await;
    let said = |row: &Value| {
        ["key_id", "key_name", "user_id", "user_email", "end_user", "tags"].map(|f| row.get(f).unwrap_or_else(|| panic!("no {f}: {row}")).clone())
    };
    let mut whose: Vec<[Value; 6]> = log.rows().iter().map(said).collect();
    whose.sort_by_key(|w| std::cmp::Reverse(w.iter().filter(|v| !v.is_null()).count()));
    let (id, email, none) = (json!(ann.id), json!("ann@example.com"), Value::Null);
    assert_eq!(whose[0], [json!(key.id), json!("iOS app"), id.clone(), email.clone(), json!("alice"), json!(["spring sale", "web"])]);
    assert_eq!(whose[1], [none.clone(), none.clone(), id, email, none.clone(), json!([])], "made signed in");
    assert_eq!(whose[2], [none.clone(), none.clone(), none.clone(), none.clone(), none, json!([])], "the master key's");

    let row = log.rows().iter().find(|row| row["end_user"] == "alice").unwrap();
    let one = s.get(&master(), &format!("/v1/logs/{}", row["id"].as_str().unwrap())).await;
    assert_eq!((one.status, said(&one.body)), (200, said(row)), "one by itself: {}", one.text);

    let csv = s.get(&master(), "/v1/logs?format=csv&end_user=alice").await;
    let lines: Vec<&str> = csv.text.lines().collect();
    assert!(
        lines[0].ends_with(",created_at,error,left_out,key_id,key_name,user_id,user_email,end_user,tags,cache_hit"),
        "the new columns come last: {}",
        lines[0]
    );
    assert_eq!(lines.len(), 2, "{}", csv.text);
    assert!(lines[1].ends_with(&format!(",{},iOS app,{},ann@example.com,alice,\"spring sale,web\",false", key.id, ann.id)), "{}", lines[1]);
}

/// "Mine failed at nine" could be answered by reading the whole log.
#[tokio::test]
async fn the_log_is_narrowed_to_whose_request_it_was() {
    let s = server(Mode::SingleTenant).await;
    let org = deployment();
    let ann = s.person(&org, "ann", Role::Member).await;
    let bo = s.person(&org, "bo", Role::Admin).await;
    let (ios, batch) = (s.key(&org, "iOS app", "generate", Some(&ann)).await, s.key(&org, "Batch", "generate", None).await);
    s.logged(&org, "r1", Logged { key: Some(&ios), person: Some(&ann), end_user: Some("alice"), tags: &["web", "spring"], status: "failed", ..LOGGED }).await;
    s.logged(&org, "r2", Logged { key: Some(&batch), end_user: Some("alice"), tags: &["spring"], media_type: "video", model: "mock/video-gen", ..LOGGED })
        .await;
    s.logged(&org, "r3", Logged { person: Some(&bo), at: "2026-10-01 11:30:00", ..LOGGED }).await;
    s.logged(&org, "r4", Logged { key: Some(&ios), person: Some(&ann), end_user: Some("bob"), ..LOGGED }).await;
    for (filter, want) in [
        (format!("key_id={}", ios.id), vec!["r1", "r4"]),
        (format!("user_id={}", bo.id), vec!["r3"]),
        ("end_user=alice".into(), vec!["r1", "r2"]),
        ("tag=spring".into(), vec!["r1", "r2"]),
        ("tag=web&end_user=alice".into(), vec!["r1"]),
        ("media_type=video".into(), vec!["r2"]),
        ("id=r3".into(), vec!["r3"]),
        ("status=failed&end_user=alice".into(), vec!["r1"]),
        ("from=2026-10-01T11:00:00Z&to=2026-10-01T12:00:00Z".into(), vec!["r3"]),
        // A field somebody left empty narrows nothing.
        ("key_id=&user_id=&end_user=&tag=&media_type=&id=&status=&model=&provider=".into(), vec!["r1", "r2", "r3", "r4"]),
        (format!("key_id={}&end_user=nobody", ios.id), vec![]),
    ] {
        assert_eq!(s.ids(&bo.by, &format!("/v1/logs?{filter}")).await, want, "{filter}");
        let csv = s.get(&bo.by, &format!("/v1/logs?format=csv&{filter}")).await;
        assert_eq!((csv.status, csv.text.lines().count()), (200, 1 + want.len()), "the export is the same list: {filter}: {}", csv.text);
    }
    // Whoever may read only their own finds no more by asking for somebody else's.
    for (filter, want) in [("tag=spring".to_string(), vec!["r1"]), (format!("key_id={}", batch.id), vec![]), (format!("user_id={}", bo.id), vec![])] {
        assert_eq!(s.ids(&ann.by, &format!("/v1/logs?{filter}")).await, want, "{filter}, as a Member");
    }
}

/// A filter's value that nothing can have found nothing, and "nothing failed" was the answer to a misspelt question.
#[tokio::test]
async fn a_filter_that_can_match_nothing_is_refused() {
    let s = server(Mode::SingleTenant).await;
    let org = deployment();
    s.generated(&org, "g1", Logged { status: "failed", error: Some("no"), ..LOGGED }).await;
    s.logged(&org, "old", Logged { model: "gonevendor/model-1", ..LOGGED }).await;
    for list in ["/v1/logs", "/v1/spend/logs", "/v1/generations"] {
        for status in ["failed", "FAILED", "Failed", "%20failed%20"] {
            assert_eq!(s.ids(&master(), &format!("{list}?status={status}")).await, ["g1"], "{list}, {status}");
        }
        for status in ["error", "failure", "done"] {
            let r = s.get(&master(), &format!("{list}?status={status}")).await;
            assert_eq!(r.refusal(), (400, "invalid_status"), "{list}?status={status}: {}", r.text);
            assert!(["pending", "completed", "failed", "cancelled"].iter().all(|known| r.message().contains(known)), "{}", r.text);
        }
    }
    for list in ["/v1/logs", "/v1/generations"] {
        let r = s.get(&master(), &format!("{list}?media_type=picture")).await;
        assert_eq!(r.refusal(), (400, "invalid_media_type"), "{list}: {}", r.text);
    }
    // What people hold of a key and of a person isn't what a row has of them.
    for list in ["/v1/logs", "/v1/spend/logs", "/v1/spend/report", "/v1/generations"] {
        let r = s.get(&master(), &format!("{list}?key_id=pk_live_dbf1d606437f6d506d877c4c")).await;
        assert_eq!(r.refusal(), (400, "invalid_key_id"), "{list}: {}", r.text);
        assert!(r.message().contains("/v1/keys?q="), "it says where to find it: {}", r.text);
    }
    for list in ["/v1/logs", "/v1/spend/logs", "/v1/spend/report", "/v1/generations"] {
        let r = s.get(&master(), &format!("{list}?user_id=ann@example.com")).await;
        assert_eq!(r.refusal(), (400, "invalid_user_id"), "{list}: {}", r.text);
    }
    for list in ["/v1/logs", "/v1/spend/logs", "/v1/generations"] {
        let r = s.get(&master(), &format!("{list}?model=flux-2-pro")).await;
        assert_eq!(r.refusal(), (400, "unknown_model"), "{list}: {}", r.text);
    }
    assert_eq!(s.ids(&master(), "/v1/logs?provider=MOCK").await, ["g1"]);
    s.sql("INSERT INTO generations (id, model, provider, media_type, status, org_id, app_id) SELECT 'kept', 'gonevendor/model-2', 'gonevendor', 'image', 'completed', org_id, app_id FROM request_logs WHERE id = 'g1'").await;
    assert_eq!(s.ids(&master(), "/v1/generations?model=gonevendor/model-2").await, ["kept"], "its log row is gone, and it is there");
    let r = s.get(&master(), "/v1/logs?provider=opneai").await;
    assert_eq!(r.refusal(), (400, "unknown_provider"), "{}", r.text);
    assert!(r.message().contains("openai"), "it lists the ones there are: {}", r.text);
    assert_eq!(s.get(&master(), "/v1/logs?format=csv&status=error").await.refusal(), (400, "invalid_status"));
    // One that litegen no longer has is in old rows.
    assert_eq!(s.ids(&master(), "/v1/logs?provider=gonevendor").await, ["old"]);
    assert_eq!(s.ids(&master(), "/v1/logs?provider=openai").await, Vec::<String>::new(), "one that nobody asked yet");
}

/// A filter that a list doesn't have was taken for none, so a misspelt one brought every row, as if all of them matched.
#[tokio::test]
async fn a_filter_that_a_list_does_not_have_is_refused() {
    let s = server(Mode::SingleTenant).await;
    s.logged(&deployment(), "r1", LOGGED).await;
    for (asked, unknown, says) in [
        ("/v1/logs?statsu=failed", "statsu", "status"),
        ("/v1/logs?format=csv&statsu=failed", "statsu", "status"),
        ("/v1/generations?status=failed&provider=fal", "provider", "media_type"),
        ("/v1/spend/report?group=key", "group", "group_by"),
        ("/v1/logs/r1?verbose=1", "verbose", "org_id"),
        ("/v1/limits/me?key_id=1", "key_id", "takes none"),
        // A pair of `metadata` is written in two ways, and this is neither.
        ("/v1/logs?metadata=project:castle", "metadata", "metadata[<key>]"),
        ("/v1/spend/logs?metadata[project]=castle", "metadata[project]", "tag"),
    ] {
        let r = s.get(&master(), asked).await;
        assert_eq!((r.refusal(), r.body["error"]["param"].as_str()), ((400, "unknown_field"), Some(unknown)), "{asked}: {}", r.text);
        assert!(r.message().contains(says), "{asked}: it says what there is: {}", r.text);
        assert_eq!(s.send(&master(), "HEAD", asked, &[], None).await.status, 400, "{asked}, by its headers alone");
    }
    // Programs add a name of this kind so that nothing on the way answers from its memory.
    for asked in ["_=1766812345", "_cache=no&status=completed", "metadata[project]=castle", "metadata.project=castle", ""] {
        assert_eq!(s.ids(&master(), &format!("/v1/logs?{asked}")).await, ["r1"], "{asked}");
    }
    // It repeats no more of them than somebody reads.
    let many: Vec<String> = (0..500).map(|n| format!("{n}{}=1", "x".repeat(100))).collect();
    let r = s.get(&master(), &format!("/v1/logs?{}", many.join("&"))).await;
    assert_eq!(r.refusal(), (400, "unknown_field"));
    assert!(r.message().contains("and 480 more") && r.text.len() < 3000, "{}", r.text);
}

/// Ids stood where names belong, and whoever read them joined two more lists to it.
#[tokio::test]
async fn names_stand_beside_ids_for_whoever_may_read_them() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let mia = s.person(&org, "mia", Role::Member).await;
    let vic = s.person(&org, "vic", Role::Viewer).await;
    let eve = s.person(&org, "eve", Role::Member).await;
    let ios = s.key(&org, "iOS app", "generate", Some(&mia)).await;
    let batch = s.key(&org, "Batch", "generate", None).await;
    let (reader, manager) = (s.key(&org, "Reader", "read", None).await, s.key(&org, "Manager", "read,admin", None).await);
    s.logged(&org, "r1", Logged { key: Some(&ios), person: Some(&mia), ..LOGGED }).await;
    s.logged(&org, "r2", Logged { key: Some(&batch), ..LOGGED }).await;
    s.logged(&org, "r3", Logged { person: Some(&eve), ..LOGGED }).await;
    s.logged(&org, "r4", Logged { person: Some(&olga), ..LOGGED }).await;
    assert!(s.db.remove_org_member(&org.id, &eve.id, Role::Member).await.unwrap().is_some());

    let (all_keys, no_keys) = (vec![Some("iOS app"), Some("Batch")], vec![None, None]);
    let (people, nobody) = (vec![Some("mia@example.com"), None, Some("olga@example.com")], vec![None, None, None]);
    let everybody = vec![Some("mia@example.com"), Some("eve@example.com"), Some("olga@example.com")];
    for (who, by, keys, emails) in [
        ("the Owner", &olga.by, &all_keys, &people),
        // Their own key's, and nobody else's: that is what `GET /v1/keys` lists them. The people are theirs to read.
        ("a Member", &mia.by, &vec![Some("iOS app"), None], &people),
        ("a Viewer", &vic.by, &no_keys, &people),
        ("a key that reads", &reader.by, &no_keys, &nobody),
        ("a key that manages", &manager.by, &all_keys, &people),
        ("the operator", &master(), &all_keys, &everybody),
    ] {
        let of = |by_what: &str| format!("/v1/spend/report?group_by={by_what}&org_id={}", org.id);
        let named = |report: &Reply, id: &str| {
            let row = report.rows().iter().find(|row| row["group"] == id).unwrap_or_else(|| panic!("no {id}: {}", report.text)).clone();
            row.get("name").unwrap_or_else(|| panic!("no name: {row}")).as_str().map(str::to_string)
        };
        let report = s.list(by, &of("key")).await;
        let found: Vec<Option<String>> = [&ios.id, &batch.id].iter().map(|id| named(&report, id)).collect();
        assert_eq!(found.iter().map(Option::as_deref).collect::<Vec<_>>(), *keys, "keys, as {who}");
        let nobodys = report.rows().iter().find(|row| row["group"].is_null()).expect("those made signed in");
        assert_eq!(nobodys["name"], Value::Null);
        let report = s.list(by, &of("user")).await;
        let found: Vec<Option<String>> = [&mia.id, &eve.id, &olga.id].iter().map(|id| named(&report, id)).collect();
        assert_eq!(found.iter().map(Option::as_deref).collect::<Vec<_>>(), *emails, "people, as {who}");
        assert_eq!(named(&s.list(by, &of("app")).await, &org.app).as_deref(), Some("Acme app"), "{who}");
        assert_eq!(named(&s.list(by, &of("org")).await, &org.id).as_deref(), Some("Acme"), "{who}");
        assert_eq!(s.list(by, &of("model")).await.rows()[0]["name"], Value::Null, "a model is its own name");

        let log = s.list(by, &format!("/v1/spend/logs?org_id={}", org.id)).await;
        let found = [&log.row("r1")["key_name"], &log.row("r2")["key_name"]].map(Value::as_str);
        assert_eq!(found.to_vec(), *keys, "the spend log's keys, as {who}: {}", log.text);
        let found = ["r1", "r3", "r4"].map(|id| log.row(id)["user_email"].as_str());
        assert_eq!(found.to_vec(), *emails, "the spend log's people, as {who}: {}", log.text);
    }
    // Across organizations, whoever runs the gateway.
    let other = s.org("Globex").await;
    s.logged(&other, "r9", LOGGED).await;
    let log = s.list(&master(), "/v1/spend/logs").await;
    let place = |id: &str| [&log.row(id)["org_name"], &log.row(id)["app_name"]].map(|name| name.as_str().unwrap().to_string());
    assert_eq!((place("r1"), place("r9")), (["Acme", "Acme app"].map(String::from), ["Globex", "Globex app"].map(String::from)));
    let report = s.list(&master(), "/v1/spend/report?group_by=org").await;
    let mut names: Vec<&str> = report.rows().iter().map(|row| row["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Acme", "Globex"]);
}

/// The limits of an organization are a list of ids too.
#[tokio::test]
async fn a_limit_names_whom_it_holds() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let mia = s.person(&org, "mia", Role::Member).await;
    let ios = s.key(&org, "iOS app", "generate,read", Some(&mia)).await;
    let batch = s.key(&org, "Batch", "generate", None).await;
    let limits = || Some(json!({ "max_budget_usd": 5 }));
    for (method, path, body) in [
        ("PUT", format!("/v1/keys/{}/limits", ios.id), limits()),
        ("PUT", format!("/v1/keys/{}/limits", batch.id), limits()),
        ("PUT", format!("/v1/orgs/{}/limits", org.id), limits()),
        ("PUT", format!("/v1/apps/{}/limits", org.app), limits()),
        ("PUT", format!("/v1/orgs/{}/members/{}/limits", org.id, mia.id), limits()),
        ("POST", "/v1/end-users".into(), Some(json!({ "id": "cust-1", "alias": "Jane & Co", "limits": { "max_budget_usd": 5 } }))),
        ("POST", "/v1/end-users".into(), Some(json!({ "id": "cust-2", "limits": { "max_budget_usd": 5 } }))),
    ] {
        let r = s.send(&olga.by, method, &path, &[], body).await;
        assert!((200..300).contains(&r.status), "{path}: {}", r.text);
    }
    let r = s.send(&master(), "PUT", &format!("/v1/admin/orgs/{}/limits", org.id), &[], limits()).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let names = async |by: &By| {
        let list = s.list(by, "/v1/limits").await;
        let mut names: Vec<(String, Option<String>)> =
            list.rows().iter().map(|row| (row["entity_type"].as_str().unwrap().to_string(), row["entity_name"].as_str().map(str::to_string))).collect();
        names.sort();
        names
    };
    let said = |rows: &[(&str, Option<&str>)]| rows.iter().map(|(t, n)| (t.to_string(), n.map(str::to_string))).collect::<Vec<_>>();
    let shared = [("end_user", Some("Jane & Co")), ("end_user", Some("cust-2"))];
    assert_eq!(
        names(&olga.by).await,
        said(
            &[
                &[("app", Some("Acme app"))][..],
                &shared,
                &[("key", Some("Batch")), ("key", Some("iOS app")), ("member", Some("mia@example.com")), ("org", Some("Acme")), ("org_cap", Some("Acme"))]
            ]
            .concat()
        )
    );
    assert_eq!(
        names(&mia.by).await,
        said(
            &[
                &[("app", Some("Acme app"))][..],
                &shared,
                &[("key", None), ("key", Some("iOS app")), ("member", Some("mia@example.com")), ("org", Some("Acme")), ("org_cap", Some("Acme"))]
            ]
            .concat()
        )
    );
    let mine = s.list(&ios.by, "/v1/limits/me").await;
    let of =
        |kind: &str| mine.rows().iter().find(|row| row["entity_type"] == kind).unwrap_or_else(|| panic!("no {kind}: {}", mine.text))["entity_name"].clone();
    assert_eq!([of("key"), of("app"), of("org")], ["iOS app", "Acme app", "Acme"], "what holds a key, by name: {}", mine.text);
}

/// The spend log says who, and now why it failed. The words of a failure can repeat the request, so they go to whoever
/// may read that request.
#[tokio::test]
async fn the_spend_log_says_why_a_request_failed_to_whoever_may_read_it() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let mia = s.person(&org, "mia", Role::Member).await;
    let ios = s.key(&org, "iOS app", "generate", Some(&mia)).await;
    let reader = s.key(&org, "Reader", "read", None).await;
    let hers = s.key(&org, "Hers", "read", Some(&mia)).await;
    let long = "\u{e9}".repeat(3000);
    s.logged(&org, "hers", Logged { key: Some(&ios), status: "failed", error: Some("no foxes today"), ..LOGGED }).await;
    s.logged(&org, "theirs", Logged { person: Some(&olga), status: "failed", error: Some(&long), ..LOGGED }).await;
    s.logged(&org, "fine", LOGGED).await;
    for (who, by, theirs) in [
        ("the Owner", &olga.by, true),
        ("a Member", &mia.by, false),
        ("a Member's key", &hers.by, false),
        ("a key that reads", &reader.by, true),
        ("the operator", &master(), true),
    ] {
        let log = s.list(by, &format!("/v1/spend/logs?org_id={}", org.id)).await;
        let error = |id: &str| log.row(id).get("error").unwrap_or_else(|| panic!("no error: {}", log.text)).clone();
        assert_eq!((error("hers"), error("fine")), (json!("no foxes today"), Value::Null), "{who}");
        match error("theirs") {
            Value::String(cut) if theirs => assert!(cut.len() <= 2048 && cut.ends_with('…') && cut.starts_with('é'), "at most 2 KB: {}", cut.len()),
            found => assert!(!theirs && found.is_null(), "{who}: {found}"),
        }
    }
    assert_eq!(s.ids(&olga.by, "/v1/spend/logs?status=FAILED").await, ["hers", "theirs"]);
    let other = s.org("Globex").await;
    s.logged(&other, "elsewhere", Logged { status: "failed", error: Some("vendor down"), ..LOGGED }).await;
    // An id a customer quotes is enough for whoever runs the gateway.
    let found = s.list(&master(), "/v1/spend/logs?id=elsewhere").await;
    assert_eq!((found.rows().len(), &found.rows()[0]["org_id"], &found.rows()[0]["error"]), (1, &json!(other.id), &json!("vendor down")));
    assert_eq!(s.ids(&olga.by, "/v1/spend/logs?id=elsewhere").await, Vec::<String>::new());
}

/// Whoever runs a hosted gateway read a customer's log by SQL. They read its rows now, and nothing of what was asked for.
#[tokio::test]
async fn the_operator_reads_a_customers_rows_and_not_their_requests() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let ios = s.key(&org, "iOS app", "generate,read,admin", Some(&olga)).await;
    let long = "x".repeat(5000);
    s.generated(
        &org,
        "g1",
        Logged { key: Some(&ios), person: Some(&olga), end_user: Some("alice"), tags: &["web"], status: "failed", error: Some(&long), ..LOGGED },
    )
    .await;
    s.generated(&org, "g2", Logged { key: Some(&ios), at: "2026-10-02 10:00:00", ..LOGGED }).await;
    s.all_of_it_yesterday().await;
    let of = format!("org_id={}", org.id);
    let private = ["castle", "secret", "a secret garden"];

    let log = s.list(&master(), &format!("/v1/logs?{of}")).await;
    let row = log.row("g1");
    assert_eq!(
        (&row["key_name"], &row["user_email"], &row["end_user"], &row["tags"]),
        (&json!("iOS app"), &json!("olga@example.com"), &json!("alice"), &json!(["web"]))
    );
    let one = s.get(&master(), &format!("/v1/logs/g1?{of}")).await;
    for (what, row) in [("in the list", row), ("by itself", &one.body)] {
        assert_eq!((row["status"].as_str(), row.get("metadata")), (Some("failed"), None), "{what}: {row}");
        assert!(row["error"].as_str().is_some_and(|e| e.len() <= 2048 && e.starts_with("xxx")), "{what}, at most 2 KB of why: {row}");
    }
    let csv = s.get(&master(), &format!("/v1/logs?format=csv&{of}")).await;
    assert!(csv.text.lines().count() == 3 && !csv.text.contains(&"x".repeat(2100)), "{}", csv.text.len());

    let generations = s.list(&master(), &format!("/v1/generations?{of}&status=failed")).await;
    let row = generations.row("g1");
    assert_eq!(
        (row["model"].as_str(), &row["metadata"], &row["result_url"], &row["key_id"]),
        (Some("mock/image-gen"), &Value::Null, &Value::Null, &json!(ios.id))
    );
    assert!(row["error_message"].as_str().is_some_and(|e| e.len() <= 2048), "{row}");
    for (what, answer) in [("the log", &log), ("one of it", &one), ("its export", &csv), ("the generations", &generations)] {
        assert!(!private.iter().any(|p| answer.text.contains(p)), "{what} repeats a customer's request: {}", answer.text);
    }
    let stats = s.get(&master(), &format!("/v1/stats?days=365&{of}")).await;
    assert_eq!((stats.status, &stats.body["total_requests"], &stats.body["failed_requests"]), (200, &json!(2), &json!(1)), "{}", stats.text);

    for path in ["/v1/logs", "/v1/logs/g1", "/v1/stats", "/v1/generations"] {
        let r = s.get(&master(), path).await;
        assert_eq!(r.refusal(), (403, "no_active_org"), "{path}: {}", r.text);
        assert!(r.message().contains("org_id"), "it says how to name one: {}", r.text);
        // Anybody else reads their own organization, and hears that another isn't theirs.
        for by in [&olga.by, &ios.by] {
            assert_eq!(s.get(by, &format!("{path}?{of}")).await.status, 200, "{path}");
            let r = s.get(by, &format!("{path}?org_id=org-other")).await;
            assert_eq!(r.refusal(), (403, "forbidden"), "{path}: {}", r.text);
        }
    }
    // Its own rows, it reads whole.
    let own = s.list(&olga.by, "/v1/logs").await;
    assert_eq!((&own.row("g1")["metadata"]["project"], own.row("g1")["error"].as_str().map(str::len)), (&json!("castle"), Some(5000)));
    assert_eq!(s.list(&olga.by, "/v1/generations").await.row("g1")["metadata"]["request"]["prompt"], "a secret garden");
    // A picture and a prompt aren't the operator's, whatever they name.
    for path in ["/v1/generations/g1", "/v1/generations/g1/assets", "/v1/logs/g1/artifact"] {
        assert_eq!(s.get(&master(), &format!("{path}?{of}")).await.refusal(), (400, "unknown_field"), "{path}: there is nobody to name");
        let r = s.get(&master(), path).await;
        assert_eq!(r.refusal(), (403, "no_active_org"), "{path}: {}", r.text);
    }
}

/// What a row withholds, a filter told: how many requests carry a value. The operator, who isn't shown what a customer's
/// requests carry, counted them by it, and so did a Member and a Viewer, in the statistics, those of everybody else.
#[tokio::test]
async fn a_filter_tells_nobody_what_the_rows_withhold() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let mia = s.person(&org, "mia", Role::Member).await;
    let vic = s.person(&org, "vic", Role::Viewer).await;
    let (hers, reader, manager) =
        (s.key(&org, "Hers", "read", Some(&mia)).await, s.key(&org, "Reader", "read", None).await, s.key(&org, "Manager", "admin", None).await);
    s.logged(&org, "olgas", Logged { person: Some(&olga), ..LOGGED }).await;
    s.logged(&org, "mias", Logged { person: Some(&mia), ..LOGGED }).await;
    s.logged(&org, "moat", Logged { person: Some(&mia), ..LOGGED }).await;
    s.sql(r#"UPDATE request_logs SET metadata = '{"project":"moat"}' WHERE id = 'moat'"#).await;
    s.all_of_it_yesterday().await;

    for castle in ["metadata[project]=castle", "metadata.project=castle"] {
        for path in ["/v1/logs?", "/v1/logs?format=csv&", "/v1/stats?days=365&"] {
            let r = s.get(&master(), &format!("{path}org_id={}&{castle}", org.id)).await;
            assert_eq!(r.refusal(), (403, "forbidden"), "{path}: {}", r.text);
            assert!(r.message().contains("metadata"), "it says what for: {}", r.text);
        }
        for (who, by, theirs) in [
            ("the Owner", &olga.by, vec!["mias", "olgas"]),
            ("a key that reads", &reader.by, vec!["mias", "olgas"]),
            ("a key that manages", &manager.by, vec!["mias", "olgas"]),
            ("a Member", &mia.by, vec!["mias"]),
            ("a Member's key", &hers.by, vec!["mias"]),
            ("a Viewer", &vic.by, vec![]),
        ] {
            assert_eq!(s.ids(by, &format!("/v1/logs?{castle}")).await, theirs, "{who}");
            let stats = s.get(by, &format!("/v1/stats?days=365&{castle}")).await;
            assert_eq!((stats.status, stats.body["total_requests"].as_u64()), (200, Some(theirs.len() as u64)), "{who}: {}", stats.text);
        }
    }
    // The figures over all of it are everybody's to read, as the spend is.
    for by in [&vic.by, &mia.by, &hers.by, &olga.by] {
        let stats = s.get(by, "/v1/stats?days=365").await;
        assert_eq!((stats.status, stats.body["total_requests"].as_u64()), (200, Some(3)), "{}", stats.text);
    }
    let stats = s.get(&master(), &format!("/v1/stats?days=365&org_id={}", org.id)).await;
    assert_eq!((stats.status, stats.body["total_requests"].as_u64()), (200, Some(3)), "{}", stats.text);
}

/// The generations came all together, newest first, and no other way.
#[tokio::test]
async fn generations_are_narrowed_to_what_somebody_looks_for() {
    let s = server(Mode::SingleTenant).await;
    let org = deployment();
    let ann = s.person(&org, "ann", Role::Member).await;
    let ios = s.key(&org, "iOS app", "generate", Some(&ann)).await;
    s.generated(&org, "g1", Logged { key: Some(&ios), person: Some(&ann), end_user: Some("alice"), tags: &["web", "spring"], ..LOGGED }).await;
    s.generated(&org, "g2", Logged { status: "failed", error: Some("no"), end_user: Some("alice"), tags: &["spring"], at: "2026-10-02 09:00:00", ..LOGGED })
        .await;
    s.generated(&org, "g3", Logged { model: "mock/video-gen", media_type: "video", status: "processing", at: "2026-10-03 09:00:00", ..LOGGED }).await;
    for (filter, want) in [
        ("".to_string(), vec!["g1", "g2", "g3"]),
        ("status=failed".into(), vec!["g2"]),
        ("status=processing".into(), vec!["g3"]),
        ("media_type=video".into(), vec!["g3"]),
        ("model=mock/image-gen".into(), vec!["g1", "g2"]),
        (format!("key_id={}", ios.id), vec!["g1"]),
        ("end_user=alice".into(), vec!["g1", "g2"]),
        ("end_user=alice&status=completed".into(), vec!["g1"]),
        (format!("user_id={}", ann.id), vec!["g1"]),
        ("user_id=somebody-else".into(), vec![]),
        ("tag=spring".into(), vec!["g1", "g2"]),
        ("tag=web".into(), vec!["g1"]),
        ("tag=spring&end_user=alice&status=failed".into(), vec!["g2"]),
        ("tag=nobodys".into(), vec![]),
        ("from=2026-10-02&to=2026-10-02".into(), vec!["g2"]),
        ("from=2026-10-02T09:30:00Z".into(), vec!["g3"]),
        ("status=&media_type=&model=&key_id=&user_id=&end_user=&tag=&from=&to=".into(), vec!["g1", "g2", "g3"]),
    ] {
        let list = s.list(&master(), &format!("/v1/generations?{filter}")).await;
        let mut ids: Vec<&str> = list.rows().iter().map(|row| row["id"].as_str().unwrap()).collect();
        ids.sort_unstable();
        assert_eq!((ids, list.body["total"].as_u64()), (want.clone(), Some(want.len() as u64)), "{filter}");
    }
    assert_eq!(s.ids(&ann.by, "/v1/generations?end_user=alice").await, ["g1"], "a Member's own, narrowed");
    assert_eq!(s.ids(&ann.by, "/v1/generations?tag=spring").await, ["g1"], "a tag shows a Member nobody else's");
    let r = s.get(&master(), "/v1/generations?from=yesterday").await;
    assert_eq!(r.refusal(), (400, "invalid_date"), "{}", r.text);
}

/// The gateway's models are hundreds, and whoever asked which of them are switched off read them all.
#[tokio::test]
async fn the_gateways_models_are_narrowed() {
    let s = server(Mode::SingleTenant).await;
    let ids = async |filter: &str| s.ids(&master(), &format!("/v1/admin/models?{filter}")).await;
    let all = ids("").await;
    let (openai, meshes) = (ids("provider=openai").await, ids("media_type=model3d").await);
    assert!(!openai.is_empty() && openai.iter().all(|id| id.starts_with("openai/")) && openai.len() < all.len());
    assert!(meshes.contains(&"mock/mesh-3d".to_string()) && meshes.len() < all.len());
    assert_eq!((ids("disabled=true").await, ids("source=runtime").await), (vec![], vec![]));

    let mut mine = s.get(&master(), "/v1/admin/models/mock/image-gen").await.body["schema"].clone();
    mine["id"] = json!("mock/mine");
    let made = s.send(&master(), "POST", "/v1/admin/models", &[], Some(mine)).await;
    assert_eq!(made.status, 201, "{}", made.text);
    let off = s.send(&master(), "PATCH", "/v1/admin/models/mock/video-gen", &[], Some(json!({ "disabled": true }))).await;
    assert_eq!(off.status, 200, "{}", off.text);
    assert_eq!((ids("disabled=true").await, ids("source=runtime").await), (vec!["mock/video-gen".into()], vec!["mock/mine".into()]));
    assert_eq!((ids("disabled=false").await.len(), ids("source=catalog").await.len()), (all.len(), all.len()));
    assert_eq!(ids("provider=MOCK&media_type=video&disabled=true&source=catalog").await, ["mock/video-gen"]);
    for (filter, code) in [("provider=opneai", "unknown_provider"), ("media_type=picture", "invalid_media_type"), ("source=yaml", "invalid_source")] {
        let r = s.get(&master(), &format!("/v1/admin/models?{filter}")).await;
        assert_eq!(r.refusal(), (400, code), "{filter}: {}", r.text);
    }
}

/// A list of keys said neither whose each is nor whether anybody still uses it.
#[tokio::test]
async fn a_key_says_whose_it_is_and_when_it_was_used() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let mia = s.person(&org, "mia", Role::Member).await;
    let (ios, batch) = (s.key(&org, "iOS app", "generate", Some(&mia)).await, s.key(&org, "Nightly batch", "generate", None).await);
    let (unused, manager) = (s.key(&org, "Unused 100%", "generate", Some(&olga)).await, s.key(&org, "Manager", "admin", None).await);
    s.logged(&org, "r1", Logged { key: Some(&ios), at: "2026-10-01 10:00:00", ..LOGGED }).await;
    s.logged(&org, "r2", Logged { key: Some(&ios), at: "2026-10-03 11:12:13", status: "failed", ..LOGGED }).await;
    s.logged(&org, "r3", Logged { key: Some(&batch), at: "2026-09-01 00:00:00", ..LOGGED }).await;
    for by in [&olga.by, &manager.by] {
        let keys = s.list(by, "/v1/keys").await;
        let used = |k: &Key| keys.row(&k.id).get("last_used_at").unwrap_or_else(|| panic!("no last_used_at: {}", keys.text)).clone();
        assert_eq!([used(&ios), used(&batch), used(&unused)], [json!("2026-10-03T11:12:13Z"), json!("2026-09-01T00:00:00Z"), Value::Null]);
        let owner = |k: &Key| keys.row(&k.id).get("owner").unwrap_or_else(|| panic!("no owner: {}", keys.text)).clone();
        assert_eq!([owner(&ios), owner(&batch)], [json!({ "user_id": mia.id, "email": "mia@example.com" }), Value::Null]);
    }

    let gone = s.key(&org, "Old one", "generate", Some(&mia)).await;
    let blocked = s.key(&org, "Paused", "generate", Some(&mia)).await;
    let over = s.key(&org, "Trial", "generate", Some(&mia)).await;
    s.sql(&format!("UPDATE api_keys SET expires_at = '2026-01-01T00:00:00+00:00' WHERE id = '{}'", over.id)).await;
    for (method, path) in [("DELETE", format!("/v1/keys/{}", gone.id)), ("POST", format!("/v1/keys/{}/block", blocked.id))] {
        assert_eq!(s.send(&olga.by, method, &path, &[], None).await.status, 200, "{path}");
    }
    let named = |keys: &[&Key]| {
        let mut ids: Vec<String> = keys.iter().map(|k| k.id.clone()).collect();
        ids.sort();
        ids
    };
    for (filter, want) in [
        ("status=active".to_string(), named(&[&ios, &batch, &unused, &manager])),
        ("status=Blocked".into(), named(&[&blocked])),
        ("status=revoked".into(), named(&[&gone])),
        ("status=expired".into(), named(&[&over])),
        ("q=IOS".into(), named(&[&ios])),
        ("q=100%25".into(), named(&[&unused])),
        ("q=%25".into(), named(&[&unused])),
        ("q=_".into(), named(&[&ios, &batch, &unused, &manager, &gone, &blocked, &over])),
        (format!("q={}", &batch.public_id[8..20]), named(&[&batch])),
        // What the list shows of a secret somebody found.
        (format!("q={}", batch.prefix), named(&[&batch])),
        ("q=nightly&status=active".into(), named(&[&batch])),
        ("q=nightly&status=revoked".into(), vec![]),
        ("q=&status=".into(), named(&[&ios, &batch, &unused, &manager, &gone, &blocked, &over])),
    ] {
        assert_eq!(s.ids(&olga.by, &format!("/v1/keys?{filter}")).await, want, "{filter}");
    }
    assert_eq!(s.ids(&mia.by, "/v1/keys?q=nightly").await, Vec::<String>::new(), "it isn't one of a Member's own");
    assert_eq!(s.ids(&mia.by, "/v1/keys?status=active").await, named(&[&ios]));
    let r = s.get(&olga.by, "/v1/keys?status=off").await;
    assert_eq!(r.refusal(), (400, "invalid_status"), "{}", r.text);
}

/// A webhook that is no address was stored for a key that may reach the deployment's own network, and an expiry that has
/// passed made a key that never worked.
#[tokio::test]
async fn a_key_is_not_given_a_webhook_or_an_expiry_that_cannot_work() {
    let s = server(Mode::SingleTenant).await;
    let ann = s.person(&deployment(), "ann", Role::Owner).await;
    let key = s.key(&deployment(), "iOS app", "generate", Some(&ann)).await;
    let path = format!("/v1/keys/{}", key.id);
    for by in [&master(), &ann.by] {
        for (field, value, code) in [
            ("webhook_url", "example.com/hook", "invalid_webhook_url"),
            ("webhook_url", "not a url", "invalid_webhook_url"),
            ("webhook_url", "ftp://example.com/hook", "invalid_webhook_url"),
            ("expires_at", "2020-01-01T00:00:00Z", "invalid_expires_at"),
        ] {
            let made = s.send(by, "POST", "/v1/keys", &[], Some(json!({ "name": "new", field: value }))).await;
            assert_eq!(made.refusal(), (400, code), "{value}: {}", made.text);
            let changed = s.send(by, "PATCH", &path, &[], Some(json!({ field: value }))).await;
            assert_eq!(changed.refusal(), (400, code), "{value}: {}", changed.text);
        }
        for value in [json!("http://10.0.0.7:9000/hook"), json!("https://hooks.example.com/x"), json!(""), Value::Null] {
            let changed = s.send(by, "PATCH", &path, &[], Some(json!({ "webhook_url": value }))).await;
            assert_eq!(changed.status, 200, "{value}: {}", changed.text);
        }
    }
    // One stored before still loads, and what else it has can be changed.
    s.sql(&format!("UPDATE api_keys SET webhook_url = 'example.com/hook', expires_at = '2020-01-01T00:00:00+00:00' WHERE id = '{}'", key.id)).await;
    let same = json!({ "name": "iPad app", "webhook_url": "example.com/hook", "expires_at": "2020-01-01T00:00:00Z" });
    let changed = s.send(&ann.by, "PATCH", &path, &[], Some(same)).await;
    assert_eq!(
        (changed.status, &changed.body["name"], &changed.body["webhook_url"]),
        (200, &json!("iPad app"), &json!("example.com/hook")),
        "{}",
        changed.text
    );
}

/// A key said nothing of itself: whoever was handed one found out by being refused.
#[tokio::test]
async fn a_key_is_told_who_it_is() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let mia = s.person(&org, "mia", Role::Member).await;
    let vic = s.person(&org, "vic", Role::Viewer).await;
    let (org_said, app_said) = (json!({ "id": org.id, "name": "Acme" }), json!({ "id": org.app, "name": "Acme app" }));
    let has = |r: &Reply, permission: &str| r.body["permissions"].as_array().unwrap_or_else(|| panic!("{}", r.text)).iter().any(|p| p == permission);
    // Its name, what it was made with, what it holds, and what it may and may not do.
    for (key, scopes, may, may_not) in [
        (
            s.key(&org, "AI", "generate", Some(&mia)).await,
            json!(["generate"]),
            vec!["generation:create", "generation:read:own"],
            vec!["generation:read:any", "org:read", "key:read:any", "audit:read", "system:config"],
        ),
        (
            s.key(&org, "Reader", "read", None).await,
            json!(["read"]),
            vec!["generation:read:any", "org:read"],
            vec!["generation:create", "key:read:any", "org:write"],
        ),
        (
            s.key(&org, "Manager", "generate,read,admin", None).await,
            json!(["generate", "read", "admin"]),
            vec!["generation:create", "org:write", "key:write:any", "audit:read"],
            vec!["system:config", "cache:clear", "user:read:any", "member:read"],
        ),
        // As far as whoever it belongs to may hold them.
        (
            s.key(&org, "Viewer's", "generate,read,admin", Some(&vic)).await,
            json!(["read"]),
            vec!["org:read", "generation:read:own"],
            vec!["generation:create", "generation:read:any", "key:write:any"],
        ),
    ] {
        let said = s.get(&key.by, "/v1/auth/key").await;
        assert_eq!(said.status, 200, "{}", said.text);
        assert_eq!(
            (&said.body["id"], &said.body["scopes"], &said.body["org"], &said.body["app"], &said.body["operator"]),
            (&json!(key.id), &scopes, &org_said, &app_said, &json!(false)),
            "{}",
            said.text
        );
        assert!(may.iter().all(|p| has(&said, p)) && !may_not.iter().any(|p| has(&said, p)), "{}", said.text);
    }
    let operator = s.get(&master(), "/v1/auth/key").await;
    assert_eq!(
        (&operator.body["id"], &operator.body["name"], &operator.body["org"], &operator.body["app"], &operator.body["operator"]),
        (&Value::Null, &Value::Null, &Value::Null, &Value::Null, &json!(true)),
        "{}",
        operator.text
    );
    assert!(has(&operator, "system:config") && has(&operator, "user:read:any") && !has(&operator, "generation:create"), "{}", operator.text);
    let person = s.get(&mia.by, "/v1/auth/key").await;
    assert_eq!(person.refusal(), (403, "key_required"), "{}", person.text);
    assert!(person.message().contains("/v1/auth/me"), "{}", person.text);
    assert_eq!(s.get(&By::Key("sk_live_nobodys".into()), "/v1/auth/key").await.status, 401);

    // A deployment of one: its admin keys run the gateway too, but for the accounts.
    let s = server(Mode::SingleTenant).await;
    let admin = s.key(&deployment(), "Ops", "admin", None).await;
    let said = s.get(&admin.by, "/v1/auth/key").await;
    assert_eq!((&said.body["name"], &said.body["operator"]), (&json!("Ops"), &json!(true)), "{}", said.text);
    assert!(has(&said, "system:config") && has(&said, "cache:clear") && !has(&said, "user:read:any"), "{}", said.text);
    let master = s.get(&master(), "/v1/auth/key").await;
    assert_eq!((&master.body["org"]["id"], &master.body["operator"]), (&json!(deployment().id), &json!(true)), "{}", master.text);
    assert!(has(&master, "generation:create") && has(&master, "user:read:any") && has(&master, "key:write:any"), "{}", master.text);
}

/// An audit log is read when something is gone, and said only the id of what went.
#[tokio::test]
async fn the_audit_log_names_what_is_gone_and_finds_who_did_what() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let adam = s.person(&org, "adam", Role::Admin).await;
    let vic = s.person(&org, "vic", Role::Viewer).await;
    let manager = s.key(&org, "Manager", "generate,read,admin", None).await;
    let ios = s.key(&org, "iOS app", "generate", Some(&adam)).await;
    s.generated(&org, "g1", LOGGED).await;
    let app = s.send(&olga.by, "POST", &format!("/v1/orgs/{}/apps", org.id), &[], Some(json!({ "name": "Old mobile app" }))).await;
    let app = app.body["id"].as_str().unwrap().to_string();
    for (by, method, path, body) in [
        (&adam.by, "POST", format!("/v1/keys/{}/block", ios.id), None),
        (&olga.by, "POST", format!("/v1/keys/{}/unblock", ios.id), None),
        (&manager.by, "DELETE", format!("/v1/keys/{}", ios.id), None),
        (&adam.by, "DELETE", format!("/v1/orgs/{}/members/{}", org.id, vic.id), None),
        (&olga.by, "DELETE", format!("/v1/apps/{app}"), None),
        (&olga.by, "DELETE", "/v1/generations/g1".into(), None),
        (&olga.by, "POST", format!("/v1/orgs/{}/transfer-owner", org.id), Some(json!({ "new_owner_user_id": adam.id }))),
    ] {
        let r = s.send(by, method, &path, &[], body).await;
        assert!((200..300).contains(&r.status), "{method} {path}: {}", r.text);
    }
    s.db.audited(&org.id, "org.transfer_owner", 1).await;
    let log = s.list(&adam.by, "/v1/audit").await;
    let before = |action: &str| -> Value {
        let entry = log.rows().iter().find(|e| e["action"] == action).unwrap_or_else(|| panic!("no {action}: {}", log.text));
        serde_json::from_str(entry["before_json"].as_str().unwrap_or_else(|| panic!("{action} says nothing of what was there: {entry}"))).unwrap()
    };
    let key = json!({ "name": "iOS app", "public_id": ios.public_id });
    assert_eq!([before("key.block"), before("key.unblock"), before("key.revoke")], [key.clone(), key.clone(), key]);
    assert_eq!(before("org.member.remove"), json!({ "email": "vic@example.com", "role": "viewer" }));
    assert_eq!(before("org.app.delete"), json!({ "name": "Old mobile app" }));
    assert_eq!(before("org.transfer_owner"), json!({ "owner": "olga@example.com" }));
    let deleted = before("generation.delete");
    assert_eq!((&deleted["model"], &deleted["media_type"]), (&json!("mock/image-gen"), &json!("image")), "{deleted}");
    assert!(!deleted.to_string().contains("garden"), "what was asked for is what was deleted: {deleted}");

    let actions = async |filter: &str| {
        let list = s.list(&adam.by, &format!("/v1/audit?{filter}")).await;
        let mut actions: Vec<String> = list.rows().iter().map(|e| e["action"].as_str().unwrap().to_string()).collect();
        actions.sort();
        actions
    };
    assert_eq!(actions("actor=adam@example.com").await, ["key.block", "org.member.remove"]);
    assert_eq!(actions("actor=Adam@Example.com&action=key.block").await, ["key.block"]);
    assert_eq!(actions(&format!("actor={}", manager.id)).await, ["key.revoke"]);
    assert_eq!(actions(&format!("target_id={}", ios.id)).await, ["key.block", "key.revoke", "key.unblock"]);
    assert_eq!(actions(&format!("target_id={}&actor=olga@example.com", ios.id)).await, ["key.unblock"]);
    assert_eq!(actions("actor=&target_id=").await.len(), log.rows().len());
    let csv = s.get(&adam.by, &format!("/v1/audit?format=csv&target_id={}", vic.id)).await;
    assert_eq!(csv.text.lines().count(), 2, "{}", csv.text);
    assert_eq!(csv.headers["content-type"], "text/csv; charset=utf-8");

    // An account deleted by whoever runs the gateway.
    let gone = s.send(&master(), "DELETE", &format!("/v1/users/{}", vic.id), &[], None).await;
    assert!((200..300).contains(&gone.status), "{}", gone.text);
    let entry = s.db.audited(&org.id, "user.delete", 1).await.remove(0);
    let before: Value = serde_json::from_str(entry.before_json.as_deref().expect("whose account it was")).unwrap();
    assert_eq!((&before["email"], &before["role"]), (&json!("vic@example.com"), &json!("viewer")));
}

/// An address changes, and may become somebody else's; the account doesn't. An entry leads to the person who acted,
/// signed in or with a key of their own, whatever their address is by now.
#[tokio::test]
async fn an_audit_entry_leads_to_the_person_who_acted() {
    let s = server(Mode::Hosted).await;
    let org = s.org("Acme").await;
    let olga = s.person(&org, "olga", Role::Owner).await;
    let hers = s.key(&org, "Olga's", "generate,read,admin", Some(&olga)).await;
    let shared = s.key(&org, "Manager", "generate,read,admin", None).await;
    let ios = s.key(&org, "iOS app", "generate", None).await;
    for (by, method, path) in [(&olga.by, "POST", "/block"), (&hers.by, "POST", "/unblock"), (&shared.by, "DELETE", "")] {
        let r = s.send(by, method, &format!("/v1/keys/{}{path}", ios.id), &[], None).await;
        assert!((200..300).contains(&r.status), "{path}: {}", r.text);
    }
    s.db.audited(&org.id, "key.revoke", 1).await;
    s.sql(&format!("UPDATE users SET email = 'olga.new@example.com' WHERE id = '{}'", olga.id)).await;
    let log = s.list(&olga.by, "/v1/audit").await;
    let who = |action: &str| {
        let entry = log.rows().iter().find(|e| e["action"] == action).unwrap_or_else(|| panic!("no {action}: {}", log.text));
        (entry["actor_user_id"].clone(), entry["actor_label"].as_str().unwrap_or_default().to_string())
    };
    assert_eq!(who("key.block"), (json!(olga.id), "olga@example.com".to_string()));
    assert_eq!(who("key.unblock"), (json!(olga.id), hers.id.clone()));
    assert_eq!(who("key.revoke"), (Value::Null, shared.id.clone()));
    let found = s.list(&olga.by, &format!("/v1/audit?actor={}", olga.id)).await;
    assert_eq!(found.rows().len(), 2, "{}", found.text);
    let csv = s.get(&olga.by, &format!("/v1/audit?format=csv&actor={}", olga.id)).await;
    let column = csv.text.lines().next().unwrap().split(',').position(|c| c == "actor_user_id").expect("a column of the export");
    assert!(csv.text.lines().skip(1).all(|line| line.split(',').nth(column).is_none() || line.contains(&olga.id)), "{}", csv.text);
}
