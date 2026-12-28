//! What people store has a length, and what a list brings has an end, whatever
//! is in its rows: nobody can fill litegen's memory, which everybody shares, by
//! storing something large and reading a list of it.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request};
use axum::Router;
use futures::StreamExt as _;
use litegen::config::Mode;
use litegen::db::sqlite::SqliteDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;
use utoipa::OpenApi as _;

use crate::harness;

const MASTER: &str = "test-master-key";
const ORG: &str = litegen::api::middleware::DEFAULT_ORG_ID;
const APP: &str = litegen::api::middleware::DEFAULT_APP_ID;
const KEY: &str = "11111111-1111-4111-8111-111111111111";
const KIB: usize = 1024;

struct Reply {
    status: u16,
    headers: HeaderMap,
    text: String,
    body: Value,
}

impl Reply {
    fn said(&self) -> (u16, &str, &str) {
        let error = &self.body["error"];
        (self.status, error["code"].as_str().unwrap_or_default(), error["param"].as_str().unwrap_or_default())
    }
}

struct Server {
    app: Router,
    /// Plain SQL on the same file: rows as they may have been written before
    /// anything had a length.
    side: sqlx::SqlitePool,
    _dir: tempfile::TempDir,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
    let side = sqlx::SqlitePool::connect(&url).await.unwrap();
    let app = harness::app_over_with(db, dir.path(), |config| config.auth.rate_limit_per_minute = 1000, Some(MASTER), Mode::SingleTenant).await;
    Server { app, side, _dir: dir }
}

impl Server {
    async fn ask(&self, method: Method, path: &str, body: Option<String>) -> axum::response::Response {
        self.ask_with(("authorization", &format!("Bearer {MASTER}")), method, path, body).await
    }

    async fn ask_with(&self, (name, credential): (&str, &str), method: Method, path: &str, body: Option<String>) -> axum::response::Response {
        let request = Request::builder().method(method).uri(path).header(name, credential).header("content-type", "application/json");
        self.app.clone().oneshot(request.body(body.map_or_else(Body::empty, Body::from)).unwrap()).await.unwrap()
    }

    /// The deployment's Owner, signed in: their session's cookie.
    async fn owner(&self) -> String {
        let account = json!({ "email": "ann@example.com", "password": "a-long-test-password-1" }).to_string();
        let answer = self.ask(Method::POST, "/v1/auth/signup", Some(account)).await;
        assert_eq!(answer.status(), 200);
        let cookies: Vec<&str> = answer.headers().get_all("set-cookie").iter().filter_map(|c| c.to_str().ok()?.split(';').next()).collect();
        cookies.join("; ")
    }

    async fn send(&self, method: Method, path: &str, body: Option<String>) -> Reply {
        Self::read(self.ask(method, path, body).await).await
    }

    async fn read(answer: axum::response::Response) -> Reply {
        let (status, headers) = (answer.status().as_u16(), answer.headers().clone());
        let bytes = axum::body::to_bytes(answer.into_body(), 64 << 20).await.unwrap();
        let text = String::from_utf8_lossy(&bytes).to_string();
        Reply { status, headers, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
    }

    async fn get(&self, path: &str) -> Reply {
        self.send(Method::GET, path, None).await
    }

    async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(&self.side).await.unwrap_or_else(|e| panic!("{}: {e}", &sql[..sql.len().min(300)]));
    }

    async fn insert(&self, table: &str, values: &[(&str, &str)]) {
        let (columns, places): (Vec<&str>, Vec<&str>) = values.iter().map(|(column, _)| (*column, "?")).unzip();
        let sql = format!("INSERT INTO {table} ({}) VALUES ({})", columns.join(", "), places.join(", "));
        let insert = values.iter().fold(sqlx::query(&sql), |q, (_, value)| q.bind(*value));
        insert.execute(&self.side).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// The one row of the list at `path` whose `id` or `entity_id` is `id`.
    async fn row(&self, path: &str, id: &str) -> Value {
        let list = self.get(path).await;
        assert_eq!(list.status, 200, "{path}: {}", list.text);
        let rows = if list.body.is_array() { &list.body } else { &list.body["data"] };
        let found = rows.as_array().unwrap().iter().find(|row| row["id"] == id || row["entity_id"] == id);
        found.unwrap_or_else(|| panic!("{path} has no {id}: {}", list.text)).clone()
    }
}

fn document() -> Value {
    serde_json::to_value(litegen::api::openapi::ApiDoc::openapi()).unwrap()
}

/// `path` with a value for each of its parameters.
fn concrete(path: &str) -> String {
    path.split('/').map(|part| if part.starts_with('{') { KEY } else { part }).collect::<Vec<_>>().join("/")
}

/// The routes that read their own requests.
fn generates(path: &str) -> bool {
    ["/generations", "/segmentations", "/cost"].iter().any(|end| path.ends_with(end))
}

/// Each operation with a JSON body that `ApiJson` reads: its method, its path
/// and the body's schema.
fn bodies(doc: &Value) -> Vec<(Method, String, Value)> {
    let mut found = Vec::new();
    for (path, methods) in doc["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            let body = &operation["requestBody"]["content"]["application/json"]["schema"];
            if !body.is_null() && !generates(path) {
                found.push((method.to_uppercase().parse().unwrap(), path.clone(), body.clone()));
            }
        }
    }
    found
}

/// Bodies that each hold one text too many: its path as a refusal names it, and the body.
fn too_long(doc: &Value, schema: &Value, at: &str, out: &mut Vec<(String, Value)>) {
    let schema = schema["$ref"].as_str().map_or(schema, |r| doc.pointer(&r[1..]).unwrap());
    for part in ["allOf", "oneOf"].iter().filter_map(|k| schema[*k].as_array()).flatten() {
        too_long(doc, part, at, out);
    }
    if let Some(most) = schema["maxLength"].as_u64() {
        out.push((at.to_string(), json!("\u{e9}".repeat(most as usize + 1))));
    }
    if let Some(most) = schema["x-max-json-bytes"].as_u64() {
        out.push((at.to_string(), json!({ "note": "x".repeat(most as usize) })));
    }
    for (name, field) in schema["properties"].as_object().into_iter().flatten() {
        let mut inside = Vec::new();
        too_long(doc, field, &if at.is_empty() { name.clone() } else { format!("{at}.{name}") }, &mut inside);
        out.extend(inside.into_iter().map(|(path, body)| (path, json!({ name: body }))));
    }
    if schema["items"].is_object() {
        let mut inside = Vec::new();
        too_long(doc, &schema["items"], &format!("{at}[0]"), &mut inside);
        out.extend(inside.into_iter().map(|(path, body)| (path, json!([body]))));
    }
    if schema["additionalProperties"].is_object() {
        let mut inside = Vec::new();
        too_long(doc, &schema["additionalProperties"], &format!("{at}.k"), &mut inside);
        out.extend(inside.into_iter().map(|(path, body)| (path, json!({ "k": body }))));
    }
}

/// Whatever somebody may store is refused by name when it is longer than it
/// may be, before anything of it is saved: on every route, sign-up and the
/// invitations among them, which ask no account.
#[tokio::test]
async fn a_text_that_is_too_long_is_refused_by_name_on_every_route() {
    let s = server().await;
    let doc = document();
    let mut tried = 0;
    for (method, path, schema) in bodies(&doc) {
        let mut each = Vec::new();
        too_long(&doc, &schema, "", &mut each);
        for (param, body) in each {
            tried += 1;
            let r = s.send(method.clone(), &concrete(&path), Some(body.to_string())).await;
            assert_eq!(r.said(), (400, "param_too_long", param.as_str()), "{method} {path}: {}", r.text);
            assert!(r.text.len() < 1000, "the refusal doesn't repeat it: {}", r.text);
        }
    }
    assert!(tried > 60, "only {tried} texts have a length");
}

/// A body is as large as its route needs: 2 MiB for the documents an operator
/// sends, 128 KiB for what any member of an organization does.
#[tokio::test]
async fn a_body_is_no_larger_than_its_route_needs() {
    let s = server().await;
    for (method, path, _) in bodies(&document()) {
        let an_operators = [
            "/v1/admin/models",
            "/v1/admin/models/{id}",
            "/v1/admin/providers/{name}",
            "/v1/admin/providers/import-keys",
            "/v1/admin/routes",
            "/v1/admin/settings",
        ]
        .contains(&path.as_str());
        let sign_in = path.starts_with("/v1/auth/");
        let most = if an_operators {
            2048 * KIB
        } else if sign_in {
            16 * KIB
        } else {
            128 * KIB
        };
        for (len, refused) in [(most, false), (most + 1, true)] {
            let body = format!("{{{}}}", " ".repeat(len - 2));
            let r = s.send(method.clone(), &concrete(&path), Some(body)).await;
            assert_eq!(r.said().1 == "body_too_large", refused, "{method} {path}, {len} bytes: {}", r.text);
            assert!(!refused || (r.status == 413 && r.text.contains(&format!("{most}-byte limit"))), "{method} {path}: {}", r.text);
        }
    }
}

/// `kib` KiB of text.
fn text(kib: usize) -> String {
    "x".repeat(kib * KIB)
}

/// A generation keeps its request, and its prompt may have 200,000 characters.
/// In a list a request of more than 16 KiB is left out of its row, and the row
/// says so; reading that one generation brings all of it.
#[tokio::test]
async fn a_list_leaves_a_large_request_out_of_its_row_and_says_so() {
    let s = server().await;
    let asset = json!([{ "index": 0, "kind": "video", "format": "mp4", "url": "https://files.example/a.mp4" }]);
    let large = json!({ "request": { "model": "mock/v", "prompt": text(20) }, "assets": asset, "end_user": "ann" });
    let small = json!({ "request": { "model": "mock/v", "prompt": text(10) }, "assets": asset });
    // No request makes this one large, and nobody bounds what does.
    let other = json!({ "request": { "prompt": "a fox" }, "source": { "url": text(40) } });
    for (id, metadata, error) in [("large", &large, ""), ("small", &small, "vendor said no"), ("other", &other, text(20).as_str())] {
        let metadata = metadata.to_string();
        s.insert(
            "generations",
            &[
                ("id", id),
                ("model", "mock/v"),
                ("provider", "mock"),
                ("media_type", "video"),
                ("status", "completed"),
                ("metadata", &metadata),
                ("error_message", error),
                ("org_id", ORG),
                ("app_id", APP),
            ],
        )
        .await;
    }
    let row = s.row("/v1/generations", "large").await;
    assert_eq!(row["left_out"], json!(["metadata.request"]), "{row}");
    assert_eq!(
        (&row["metadata"]["end_user"], &row["metadata"]["assets"][0]["kind"], &row["metadata"]["request"]),
        (&json!("ann"), &json!("video"), &Value::Null),
        "the rest of it is there"
    );
    let row = s.row("/v1/generations", "small").await;
    assert_eq!(
        (row["metadata"]["request"]["prompt"].as_str().map(str::len), row.get("left_out"), &row["error_message"]),
        (Some(10 * KIB), None, &json!("vendor said no"))
    );
    let row = s.row("/v1/generations", "other").await;
    assert_eq!(
        (&row["left_out"], &row["metadata"], &row["error_message"]),
        (&json!(["error_message", "files_kept_until", "metadata"]), &Value::Null, &Value::Null)
    );
    for (id, metadata) in [("large", &large), ("other", &other)] {
        let one = s.get(&format!("/v1/generations/{id}")).await.body;
        assert_eq!((&one["metadata"]["request"], one.get("left_out")), (&metadata["request"], None), "{id} by itself is whole");
    }
}

/// The audit log keeps a row as it was before a change and after it, and a
/// webhook's log what it sent and what came back.
#[tokio::test]
async fn a_list_leaves_out_every_text_that_is_large_and_one_row_has_it() {
    let s = server().await;
    let (large, small) = (json!({ "note": text(20) }).to_string(), r#"{"note":"x"}"#);
    s.insert(
        "audit_log",
        &[
            ("id", "a1"),
            ("actor_label", "ann@example.com"),
            ("action", "end_user.update"),
            ("target_type", "end_user"),
            ("target_id", "e1"),
            ("before_json", &large),
            ("after_json", small),
            ("org_id", ORG),
        ],
    )
    .await;
    let row = s.row("/v1/audit", "a1").await;
    assert_eq!((&row["left_out"], &row["before_json"], &row["after_json"]), (&json!(["before_json"]), &Value::Null, &json!(small)));
    let one = s.get("/v1/audit/a1").await;
    assert_eq!(
        (one.status, &one.body["before_json"], &one.body["after_json"], one.body.get("left_out")),
        (200, &json!(large), &json!(small), None),
        "{}",
        one.text
    );
    assert_eq!(s.get("/v1/audit/nobodys").await.said().0, 404);

    s.insert(
        "request_logs",
        &[
            ("id", "r1"),
            ("model", "mock/v"),
            ("provider", "mock"),
            ("status", "failed"),
            ("media_type", "video"),
            ("error", &large),
            ("org_id", ORG),
            ("app_id", APP),
        ],
    )
    .await;
    let row = s.row("/v1/logs", "r1").await;
    assert_eq!((&row["left_out"], row.get("error")), (&json!(["error"]), None));
    let one = s.get("/v1/logs/r1").await.body;
    assert_eq!((&one["error"], one.get("left_out")), (&json!(large), None));

    s.insert("api_keys", &[("id", KEY), ("name", "ci"), ("key_hash", "h"), ("key_prefix", "lg-x"), ("org_id", ORG), ("app_id", APP)]).await;
    s.insert(
        "generations",
        &[("id", "g1"), ("model", "mock/v"), ("provider", "mock"), ("media_type", "video"), ("status", "completed"), ("org_id", ORG), ("app_id", APP)],
    )
    .await;
    s.insert(
        "webhook_deliveries",
        &[
            ("id", "w1"),
            ("key_id", KEY),
            ("generation_id", "g1"),
            ("url", "https://hooks.example"),
            ("attempt_number", "1"),
            ("success", "1"),
            ("response_body", &large),
            ("error_message", &large),
            ("payload_json", &large),
        ],
    )
    .await;
    let row = s.row(&format!("/v1/keys/{KEY}/webhook-deliveries"), "w1").await;
    assert_eq!(
        (&row["response_body"], &row["error_message"], &row["left_out"]),
        (&Value::Null, &Value::Null, &json!(["error_message", "payload_json", "response_body"])),
        "{row}"
    );
    // What was sent is kept nowhere else: the generation is as it is today.
    let one = s.get(&format!("/v1/keys/{KEY}/webhook-deliveries/w1")).await;
    assert_eq!(
        (one.status, &one.body["payload_json"], &one.body["response_body"], &one.body["error_message"], one.body.get("left_out")),
        (200, &json!(large), &json!(large), &json!(large), None),
        "{}",
        &one.text[..one.text.len().min(300)]
    );
    let (nobodys, anothers) = (format!("/v1/keys/{KEY}/webhook-deliveries/w2"), "/v1/keys/22222222-2222-4222-8222-222222222222/webhook-deliveries/w1");
    assert_eq!((s.get(&nobodys).await.said().1, s.get(anothers).await.said().1), ("delivery_not_found", "key_not_found"));
}

/// A `PUT` clears what it doesn't have, and without its list a key may use any
/// model. So a row that says what it leaves out can't be sent back as if it
/// were all there is; the same row read by itself can.
#[tokio::test]
async fn a_row_that_leaves_something_out_is_not_taken_for_all_of_it() {
    let s = server().await;
    let models = json!((0..2000).map(|n| format!("mock/a-model-with-a-long-name-{n:07}")).collect::<Vec<_>>()).to_string();
    s.insert("api_keys", &[("id", KEY), ("name", "ci"), ("key_hash", "h"), ("key_prefix", "lg-x"), ("org_id", ORG), ("app_id", APP)]).await;
    let times = [("created_at", "2026-01-01T00:00:00+00:00"), ("updated_at", "2026-01-01T00:00:00+00:00")];
    s.insert("entity_limits", &[&[("entity_type", "key"), ("entity_id", KEY), ("org_id", ORG), ("allowed_models", &*models)][..], &times[..]].concat()).await;
    let limits = format!("/v1/keys/{KEY}/limits");
    let mut row = s.row("/v1/limits", KEY).await;
    assert_eq!((&row["left_out"], &row["allowed_models"]), (&json!(["allowed_models"]), &json!([])), "it says that none may, never that any may: {row}");
    row["rpm_limit"] = json!(7);
    let r = s.send(Method::PUT, &limits, Some(row.to_string())).await;
    assert_eq!((r.said().0, r.said().1), (400, "unknown_field"), "{}", r.text);

    let mut whole = s.get(&limits).await.body;
    assert_eq!((whole["allowed_models"].as_array().map(Vec::len), whole.get("left_out")), (Some(2000), None), "nothing was cleared");
    whole["rpm_limit"] = json!(7);
    // It is read as limits, up to the first model that this server doesn't have.
    let r = s.send(Method::PUT, &limits, Some(whole.to_string())).await;
    assert_eq!((r.said().0, r.said().1), (400, "unknown_model"), "{}", &r.text[..r.text.len().min(400)]);

    // A client that knows the fields of the request, and nothing of `left_out`,
    // sends those: that closes the key, and opens it to nothing.
    const OF_THE_REQUEST: [&str; 7] =
        ["max_budget_usd", "soft_budget_usd", "budget_duration", "allowed_models", "max_parallel_requests", "rpm_limit", "metadata"];
    let sent: serde_json::Map<String, Value> = OF_THE_REQUEST.iter().map(|field| (field.to_string(), row[*field].clone())).collect();
    let r = s.send(Method::PUT, &limits, Some(Value::Object(sent).to_string())).await;
    assert_eq!((r.status, &r.body["rpm_limit"], &r.body["allowed_models"]), (200, &json!(7), &json!([])), "{}", r.text);
    assert_eq!(s.get(&limits).await.body["allowed_models"], json!([]));
}

/// Which models may be used is in every row of a page, whatever the lists come
/// to together: a row without one says that any may. All the models there are,
/// for each of 400, are far more than a page brings of anything else.
#[tokio::test]
async fn every_row_of_a_page_says_which_models_may_be_used() {
    let s = server().await;
    let models: Vec<Value> = s.get("/v1/models?all=true").await.body["data"].as_array().unwrap().iter().map(|model| model["id"].clone()).collect();
    assert!(models.len() > 600, "{}", models.len());
    let allowed = json!(models).to_string();
    let rows = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400)";
    let times = "'2026-10-01T10:00:00+00:00', '2026-10-01T10:00:00+00:00'";
    s.sql(&format!(
        "INSERT INTO entity_limits (entity_type, entity_id, org_id, allowed_models, created_at, updated_at) {rows} SELECT 'end_user', '{ORG}:e' || i, '{ORG}', '{allowed}', {times} FROM n;
         INSERT INTO end_users (org_id, end_user_id, created_at, updated_at) {rows} SELECT '{ORG}', 'e' || i, {times} FROM n;
         INSERT INTO organizations (id, name, slug, created_at, updated_at) {rows} SELECT 'o' || i, 'o', 'o' || i, {times} FROM n;
         INSERT INTO entity_limits (entity_type, entity_id, org_id, allowed_models, created_at, updated_at) {rows} SELECT 'org_cap', 'o' || i, 'o' || i, '{allowed}', {times} FROM n;"
    ))
    .await;
    for (list, limits) in [("/v1/limits", ""), ("/v1/end-users", "/limits"), ("/v1/admin/orgs/limits", "/limits")] {
        let r = s.get(&format!("{list}?per_page=500")).await;
        let of: Vec<&Value> = r.body["data"].as_array().unwrap().iter().filter_map(|row| row.pointer(limits)).filter(|limits| limits.is_object()).collect();
        assert_eq!((r.status, of.len()), (200, 400), "{list}");
        for (n, limits) in of.into_iter().enumerate() {
            assert_eq!(limits["allowed_models"].as_array().map(Vec::len), Some(models.len()), "{list}, row {n}: {}", limits["left_out"]);
            assert_eq!(limits.get("left_out"), None, "{list}, row {n}");
        }
    }
}

/// What a list cuts it names as well, so that a row which came out of one isn't
/// taken for the whole row either: its webhooks would go to the address that
/// was cut, and nothing would say so.
#[tokio::test]
async fn what_a_list_cuts_is_named_like_what_it_leaves_out() {
    let s = server().await;
    let owner = s.owner().await;
    let me: String = sqlx::query_scalar("SELECT id FROM users").fetch_one(&s.side).await.unwrap();
    let long = "n".repeat(300);
    let url = format!("https://hooks.example/{}", "u".repeat(2100));
    let times = [("created_at", "2026-01-01T00:00:00+00:00"), ("updated_at", "2026-01-01T00:00:00+00:00")];
    s.insert(
        "api_keys",
        &[("id", KEY), ("name", &long), ("key_hash", "h"), ("key_prefix", "lg-x"), ("scopes", &long), ("webhook_url", &url), ("org_id", ORG), ("app_id", APP)],
    )
    .await;
    // Behind the default organization, in which the Owner acts.
    s.insert(
        "organizations",
        &[("id", "o1"), ("name", &*long), ("slug", &long), ("created_at", "2099-01-01T00:00:00+00:00"), ("updated_at", "2099-01-01T00:00:00+00:00")],
    )
    .await;
    s.insert("organization_members", &[("org_id", "o1"), ("user_id", &me), ("role", "owner")]).await;
    s.insert("applications", &[&[("id", "p1"), ("org_id", ORG), ("name", &*long), ("slug", &long)][..], &times[..]].concat()).await;
    s.insert("users", &[&[("id", "u1"), ("email", &*long), ("role", "member")][..], &times[..]].concat()).await;
    s.insert("organization_members", &[("org_id", ORG), ("user_id", "u1"), ("role", "member")]).await;
    s.insert(
        "invitations",
        &[
            ("id", "i1"),
            ("email", &long),
            ("role", "member"),
            ("token", "t"),
            ("org_id", ORG),
            ("expires_at", "2099-01-01T00:00:00+00:00"),
            ("created_at", "2026-01-01T00:00:00+00:00"),
        ],
    )
    .await;
    s.insert("end_users", &[&[("org_id", ORG), ("end_user_id", "e1"), ("alias", &*long)][..], &times[..]].concat()).await;
    s.insert("entity_limits", &[&[("entity_type", "key"), ("entity_id", KEY), ("org_id", ORG), ("budget_duration", &*long)][..], &times[..]].concat()).await;
    s.insert("audit_log", &[("id", "a1"), ("actor_label", &long), ("action", "x"), ("target_type", "x"), ("target_id", &long), ("org_id", ORG)]).await;
    s.insert(
        "webhook_deliveries",
        &[("id", "w1"), ("key_id", KEY), ("generation_id", "g1"), ("url", &url), ("attempt_number", "1"), ("success", "1"), ("payload_json", "{}")],
    )
    .await;

    let deliveries = format!("/v1/keys/{KEY}/webhook-deliveries");
    let row = async |list: &str, id: &str| {
        let r = Server::read(s.ask_with(("cookie", &owner), Method::GET, list, None).await).await;
        assert_eq!(r.status, 200, "{list}: {}", r.text);
        let rows = if r.body.is_array() { &r.body } else { &r.body["data"] };
        let named = |row: &&Value| ["id", "entity_id", "user_id"].iter().any(|field| row[*field] == id);
        rows.as_array().unwrap().iter().find(named).unwrap_or_else(|| panic!("{list} has no {id}: {}", r.text)).clone()
    };
    for (list, id, cut) in [
        ("/v1/keys", KEY, vec!["name", "scopes", "webhook_url"]),
        ("/v1/orgs", "o1", vec!["name", "slug"]),
        (&*format!("/v1/orgs/{ORG}/apps"), "p1", vec!["name", "slug"]),
        (&format!("/v1/orgs/{ORG}/members"), "u1", vec!["email"]),
        (&format!("/v1/orgs/{ORG}/invitations"), "i1", vec!["email"]),
        ("/v1/users", "u1", vec!["email"]),
        ("/v1/end-users", "e1", vec!["alias"]),
        ("/v1/limits", KEY, vec!["budget_duration"]),
        ("/v1/audit", "a1", vec!["actor_label", "target_id"]),
        (&deliveries, "w1", vec!["url"]),
    ] {
        let row = row(list, id).await;
        assert_eq!(row["left_out"], json!(cut), "{list}");
        assert!(cut.iter().all(|field| row[*field].as_str().is_some_and(|text| text.ends_with('…'))), "{list}: {row}");
    }
    let capped = s.get("/v1/admin/orgs/limits").await;
    let of = capped.body["data"].as_array().unwrap().iter().find(|org| org["org_id"] == "o1").unwrap().clone();
    assert_eq!(of["left_out"], json!(["name"]), "{of}");

    for (list, id, whole) in [("/v1/keys", KEY, format!("/v1/keys/{KEY}")), ("/v1/end-users", "e1", "/v1/end-users/e1".to_string())] {
        let mut row = row(list, id).await;
        row["rpm_limit"] = json!(7);
        let r = s.send(Method::PATCH, &whole, Some(row.to_string())).await;
        assert_eq!((r.said().0, r.said().1), (400, "unknown_field"), "{whole}: {}", r.text);
    }
    let stored: String = sqlx::query_scalar("SELECT webhook_url FROM api_keys").fetch_one(&s.side).await.unwrap();
    assert_eq!(stored, url);
}

/// Rows may be there already with texts of any size: none of them comes into
/// a list, whichever list it is.
#[tokio::test]
async fn no_row_of_any_list_is_large_whatever_is_stored() {
    let s = server().await;
    let huge = text(300);
    let notes = json!({ "note": huge }).to_string();
    s.insert("organizations", &[("id", "o1"), ("name", &huge), ("slug", &huge), ("created_at", "2099-01-01 00:00:00"), ("updated_at", "2026-01-01 00:00:00")])
        .await;
    s.insert(
        "applications",
        &[("id", "p1"), ("org_id", ORG), ("name", &huge), ("slug", &huge), ("created_at", "2026-01-01 00:00:00"), ("updated_at", "2026-01-01 00:00:00")],
    )
    .await;
    s.insert(
        "users",
        &[("id", "u1"), ("email", &huge), ("role", "member"), ("created_at", "2026-01-01T00:00:00+00:00"), ("updated_at", "2026-01-01T00:00:00+00:00")],
    )
    .await;
    s.insert("organization_members", &[("org_id", ORG), ("user_id", "u1"), ("role", "member")]).await;
    s.insert(
        "invitations",
        &[
            ("id", "i1"),
            ("email", &huge),
            ("role", "member"),
            ("token", "t"),
            ("org_id", ORG),
            ("expires_at", "2099-01-01T00:00:00+00:00"),
            ("created_at", "2026-01-01T00:00:00+00:00"),
        ],
    )
    .await;
    s.insert(
        "api_keys",
        &[("id", KEY), ("name", &huge), ("key_hash", "h"), ("key_prefix", "lg-x"), ("scopes", &huge), ("webhook_url", &huge), ("org_id", ORG), ("app_id", APP)],
    )
    .await;
    let times = [("created_at", "2026-01-01T00:00:00+00:00"), ("updated_at", "2026-01-01T00:00:00+00:00")];
    for (kind, id) in [("key", KEY.to_string()), ("end_user", format!("{ORG}:e1")), ("org_cap", "o1".to_string())] {
        let row = [("entity_type", kind), ("entity_id", &id), ("org_id", ORG), ("budget_duration", &huge), ("allowed_models", &notes), ("metadata", &notes)];
        s.insert("entity_limits", &[&row[..], &times[..]].concat()).await;
    }
    s.insert("end_users", &[&[("org_id", ORG), ("end_user_id", "e1"), ("alias", &huge), ("metadata", &notes)][..], &times[..]].concat()).await;
    let request = json!({ "request": { "prompt": huge }, "assets": [] }).to_string();
    s.insert(
        "generations",
        &[
            ("id", "g1"),
            ("model", "mock/v"),
            ("provider", "mock"),
            ("media_type", "video"),
            ("status", "completed"),
            ("provider_job_id", &huge),
            ("result_url", &huge),
            ("error_message", &huge),
            ("metadata", &request),
            ("org_id", ORG),
            ("app_id", APP),
        ],
    )
    .await;
    s.insert(
        "request_logs",
        &[
            ("id", "r1"),
            ("model", "mock/v"),
            ("provider", "mock"),
            ("status", "failed"),
            ("media_type", "video"),
            ("error", &huge),
            ("metadata", &notes),
            ("org_id", ORG),
            ("app_id", APP),
        ],
    )
    .await;
    s.insert(
        "audit_log",
        &[
            ("id", "a1"),
            ("actor_label", &huge),
            ("action", "end_user.update"),
            ("target_type", "end_user"),
            ("target_id", &huge),
            ("before_json", &notes),
            ("after_json", &notes),
            ("org_id", ORG),
        ],
    )
    .await;
    s.insert(
        "webhook_deliveries",
        &[
            ("id", "w1"),
            ("key_id", KEY),
            ("generation_id", "g1"),
            ("url", &huge),
            ("attempt_number", "1"),
            ("success", "1"),
            ("response_body", &huge),
            ("error_message", &huge),
            ("payload_json", &request),
        ],
    )
    .await;

    let lists = [
        "/v1/generations",
        "/v1/logs",
        "/v1/audit",
        "/v1/keys",
        &format!("/v1/keys/{KEY}/webhook-deliveries"),
        "/v1/limits",
        "/v1/end-users",
        "/v1/users",
        &format!("/v1/orgs/{ORG}/members"),
        &format!("/v1/orgs/{ORG}/invitations"),
        &format!("/v1/orgs/{ORG}/apps"),
        "/v1/admin/orgs/limits",
        "/v1/spend/logs",
        "/v1/logs?format=csv",
        "/v1/audit?format=csv",
    ];
    for list in lists {
        let r = s.get(list).await;
        assert_eq!(r.status, 200, "{list}: {}", &r.text[..r.text.len().min(400)]);
        assert!(
            ["g1", "r1", "a1", KEY, "w1", "e1", "u1", "i1", "p1", "o1"].iter().any(|id| r.text.contains(id)),
            "{list} has the row: {}",
            &r.text[..r.text.len().min(400)]
        );
        assert!(r.text.len() < 64 * KIB, "{list} brings {} KiB", r.text.len() / KIB);
    }
}

/// A page has an end too, whatever its rows come to together: 500 of them with
/// a text of 15 KiB, which one row may have, would be 7 MiB and more. Those that
/// there is no room for leave theirs out, and fewer rows at a time bring them all.
#[tokio::test]
async fn a_page_of_large_rows_has_an_end_too() {
    let s = server().await;
    let note = json!({ "note": text(15) }).to_string();
    let rows = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500)";
    let times = "'2026-10-01T10:00:00+00:00', '2026-10-01T10:00:00+00:00'";
    s.insert("api_keys", &[("id", KEY), ("name", "ci"), ("key_hash", "h"), ("key_prefix", "lg-x"), ("org_id", ORG), ("app_id", APP)]).await;
    s.sql(&format!(
        "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, before_json, after_json, org_id) {rows} SELECT 'r' || i, 'x', 'x', 'x', 'x', '{note}', '{note}', '{ORG}' FROM n;
         INSERT INTO request_logs (id, model, provider, status, media_type, error, org_id, app_id) {rows} SELECT 'r' || i, 'mock/v', 'mock', 'failed', 'video', '{note}', '{ORG}', '{APP}' FROM n;
         INSERT INTO generations (id, model, provider, media_type, status, metadata, org_id, app_id) {rows} SELECT 'r' || i, 'mock/v', 'mock', 'video', 'completed', '{note}', '{ORG}', '{APP}' FROM n;
         INSERT INTO webhook_deliveries (id, key_id, generation_id, url, attempt_number, success, response_body, payload_json) {rows} SELECT 'r' || i, '{KEY}', 'r' || i, 'https://hooks.example', 1, 1, '{note}', '{note}' FROM n;
         INSERT INTO entity_limits (entity_type, entity_id, org_id, metadata, created_at, updated_at) {rows} SELECT 'end_user', '{ORG}:e' || i, '{ORG}', '{note}', {times} FROM n;
         INSERT INTO end_users (org_id, end_user_id, metadata, created_at, updated_at) {rows} SELECT '{ORG}', 'e' || i, '{note}', {times} FROM n;"
    ))
    .await;
    let deliveries = format!("/v1/keys/{KEY}/webhook-deliveries");
    for (list, mib, left_out) in [
        ("/v1/audit", 5, json!(["after_json", "before_json"])),
        ("/v1/logs", 5, json!(["error"])),
        // Without it nobody can tell which files were kept.
        ("/v1/generations", 5, json!(["files_kept_until", "metadata"])),
        (&*deliveries, 5, json!(["payload_json", "response_body"])),
        ("/v1/limits", 5, json!(["metadata"])),
        // Each of them comes with its limits, which are a page of their own.
        ("/v1/end-users", 9, json!(["metadata"])),
    ] {
        let r = s.get(&format!("{list}?per_page=500")).await;
        let rows = r.body["data"].as_array().unwrap();
        assert_eq!((r.status, rows.len()), (200, 500), "{list}: every row is there");
        assert!(r.text.len() < mib << 20, "{list} brings {} KiB", r.text.len() / KIB);
        assert!(rows[..100].iter().all(|row| row.get("left_out").is_none()), "{list}: there is room for these");
        assert!(rows[300..].iter().all(|row| row["left_out"] == left_out), "{list}: {}", rows[300]["left_out"]);
        let r = s.get(&format!("{list}?per_page=100&page=5")).await;
        let rows = r.body["data"].as_array().unwrap();
        assert!(rows.len() == 100 && rows.iter().all(|row| row.get("left_out").is_none()), "{list}: a fifth of them at a time are whole");
    }
}

/// An export is read a batch at a time while it is sent: what is written
/// meanwhile neither shifts its rows nor comes twice, and what its header says
/// of the rows left out stays right.
#[tokio::test]
async fn an_export_is_read_and_sent_a_batch_at_a_time() {
    let s = server().await;
    let rows = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)";
    s.sql(&format!(
        "INSERT INTO request_logs (id, model, provider, status, org_id, app_id, created_at) {rows} SELECT printf('r%05d', i), 'mock/v', 'mock', 'completed', '{ORG}', '{APP}', '2026-10-01 10:00:' || printf('%02d', i / 100) FROM n;
         INSERT INTO audit_log (id, actor_label, action, target_type, target_id, org_id, created_at) {rows} SELECT printf('r%05d', i), 'master-key', 'key.create', 'key', 'k', '{ORG}', '2026-10-01 10:00:' || printf('%02d', i / 100) FROM n;"
    ))
    .await;
    for (list, table, column) in [("/v1/logs", "request_logs", "model"), ("/v1/audit", "audit_log", "target_id")] {
        let answer = s.ask(Method::GET, &format!("{list}?format=csv"), None).await;
        assert_eq!((answer.status().as_u16(), answer.headers().get("x-litegen-truncated")), (200, None));
        assert_eq!(answer.headers()["content-type"], "text/csv; charset=utf-8");
        let mut pieces = answer.into_body().into_data_stream();
        let mut text = pieces.next().await.unwrap().unwrap().to_vec();
        // Newer than all of them, and as old as one that is still to come.
        for (id, at) in [("new", "2026-10-01 11:00:00"), ("r00050-", "2026-10-01 10:00:00")] {
            let more = if table == "audit_log" {
                "actor_label, action, target_type, target_id) SELECT 'x', 'x', 'x', 'x'"
            } else {
                "model, provider, status) SELECT 'x', 'x', 'completed'"
            };
            s.sql(&format!("INSERT INTO {table} (org_id, id, created_at, {}", more.replace("SELECT ", &format!("SELECT '{ORG}', '{id}', '{at}', ")))).await;
        }
        s.sql(&format!("UPDATE {table} SET {column} = 'changed' WHERE id = 'r00001'")).await;
        while let Some(piece) = pieces.next().await {
            text.extend_from_slice(&piece.unwrap());
        }
        let text = String::from_utf8(text).unwrap();
        let ids: Vec<&str> = text.lines().skip(1).map(|line| line.split(',').next().unwrap()).filter(|id| *id != "r00050-").collect();
        let want: Vec<String> = (1..=3000).rev().map(|i| format!("r{i:05}")).collect();
        assert_eq!(ids.len(), want.len(), "{list}");
        assert!(ids.iter().zip(&want).all(|(id, want)| id == want), "{list}: each once, in order");
        assert!(text.lines().last().unwrap().contains("changed"), "{list}: the last row was read after the first were sent: {:?}", text.lines().last());
    }
}

/// A list that is mostly read whole has an end too: 10,000 rows at a time, or
/// fewer for whoever asks for fewer, each of them on one page. While there are
/// more it says how many in all. Whoever makes keys or applications for each of
/// their customers has more.
#[tokio::test]
async fn a_list_that_is_read_whole_brings_ten_thousand_rows_at_the_most() {
    let s = server().await;
    let owner = s.owner().await;
    let me: String = sqlx::query_scalar("SELECT id FROM users").fetch_one(&s.side).await.unwrap();
    let rows = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10001)";
    // All of one moment, so that nothing but their ids puts them in an order,
    // and behind the default organization, in which the Owner acts.
    let (then, later, past) = ("'2098-10-01T10:00:00+00:00'", "'2099-01-01T00:00:00+00:00'", "'2020-01-01T00:00:00+00:00'");
    s.sql(&format!(
        "INSERT INTO api_keys (id, name, key_hash, key_prefix, org_id, app_id, created_at) {rows} SELECT printf('%08d-1111-4111-8111-111111111111', i), 'k', 'h' || i, 'lg-' || i, '{ORG}', '{APP}', '2026-10-01 10:00:00' FROM n;
         INSERT INTO applications (id, org_id, name, slug, created_at, updated_at) {rows} SELECT 'a' || i, '{ORG}', 'a', 'a' || i, {then}, {then} FROM n;
         INSERT INTO users (id, email, role, created_at, updated_at) {rows} SELECT 'u' || i, 'u' || i || '@example.com', 'member', {then}, {then} FROM n;
         INSERT INTO organization_members (org_id, user_id, role, created_at) {rows} SELECT '{ORG}', 'u' || i, 'member', {then} FROM n;
         INSERT INTO invitations (id, email, role, token, org_id, expires_at, created_at) {rows} SELECT 'i' || i, 'i' || i || '@example.com', 'member', 't' || i, '{ORG}', {later}, {then} FROM n;
         INSERT INTO invitations (id, email, role, token, org_id, expires_at, created_at) VALUES ('expired', 'i@example.com', 'member', 'expired', '{ORG}', {past}, {later});
         INSERT INTO organizations (id, name, slug, created_at, updated_at) {rows} SELECT 'o' || i, 'o', 'o' || i, {then}, {then} FROM n;
         INSERT INTO organization_members (org_id, user_id, role, created_at) {rows} SELECT 'o' || i, '{me}', 'owner', {then} FROM n;
         INSERT INTO sessions (id, user_id, created_at, expires_at, csrf_token) {rows} SELECT 's' || i, '{me}', {then}, {later}, 'c' FROM n;
         INSERT INTO mcp_oauth_grants (id, client_id, user_id, org_id, surface, scopes, created_at) {rows} SELECT 'g' || i, 'c' || i, '{me}', '{ORG}', 'ai', 'ai:read', {then} FROM n;"
    ))
    .await;
    // The rows of each list, and the default ones that were there before.
    for (list, before) in [
        ("/v1/keys", 0),
        ("/v1/users", 1),
        (&*format!("/v1/orgs/{ORG}/apps"), 1),
        (&format!("/v1/orgs/{ORG}/members"), 1),
        (&format!("/v1/orgs/{ORG}/invitations"), 0),
        ("/v1/orgs", 1),
        ("/v1/account/sessions", 1),
        ("/v1/oauth/grants", 0),
    ] {
        let all = 10_001 + before;
        let read = async |query: &str| {
            let r = Server::read(s.ask_with(("cookie", &owner), Method::GET, &format!("{list}?{query}"), None).await).await;
            assert_eq!(r.status, 200, "{list}?{query}: {}", r.text);
            let rows = if r.body.is_array() { &r.body } else { &r.body["data"] };
            let ids: Vec<String> = rows.as_array().unwrap().iter().map(|row| row["id"].as_str().or(row["user_id"].as_str()).unwrap().to_string()).collect();
            (ids, r.headers.get("x-litegen-truncated").map(|v| v.to_str().unwrap().to_string()))
        };
        let mut each = Vec::new();
        for (page, holds, more) in [(1, 10_000, true), (2, all - 10_000, false), (3, 0, false)] {
            let (ids, says) = read(&format!("page={page}")).await;
            assert_eq!((ids.len(), says), (holds, more.then(|| format!("{holds} of {all}"))), "{list}, page {page}");
            each.extend(ids);
        }
        assert_eq!(each.iter().collect::<std::collections::HashSet<_>>().len(), all, "{list}: a row is on two pages");
        for (query, from, holds, more) in
            [("per_page=100&page=2", 100, 100, true), ("per_page=100&page=101", 10_000, all - 10_000, false), ("per_page=20000", 0, 10_000, true)]
        {
            let (ids, says) = read(query).await;
            assert_eq!((ids.as_slice(), says), (&each[from..from + holds], more.then(|| format!("{holds} of {all}"))), "{list}?{query}");
        }
    }
    // It says of each organization what the person may do there.
    let me = Server::read(s.ask_with(("cookie", &owner), Method::GET, "/v1/auth/me", None).await).await;
    assert_eq!(me.body["orgs"].as_array().map(Vec::len), Some(1000), "{}", me.status);
    assert_eq!(me.body["orgs"][0]["id"], ORG, "the oldest are there: a request that names none acts in the first");
}

/// One that has fewer rows is whole, and has nothing to add.
#[tokio::test]
async fn a_short_list_says_nothing_of_pages() {
    let s = server().await;
    let r = s.get(&format!("/v1/orgs/{ORG}/apps")).await;
    assert_eq!((r.status, r.body.as_array().map(Vec::len), r.headers.get("x-litegen-truncated")), (200, Some(1), None));
}
