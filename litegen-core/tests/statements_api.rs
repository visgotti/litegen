//! How many statements each of the requests makes that a gateway serves all day. On Postgres every one is a round trip, so together
//! they are most of what litegen adds to a request, and one more is felt by everybody: raise a number here only for what is worth it.
//!
//! They read what sqlx logs in this process, whoever asked, so they run one after the other.

#[path = "harness/mod.rs"]
mod harness;

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const MASTER: &str = "sk-statements-master";

/// The statements sqlx says it ran.
#[derive(Clone, Default)]
struct Statements(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Statements {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        /// The whole statement, or for a short one its summary, which is as much.
        #[derive(Default)]
        struct Said(String);
        impl tracing::field::Visit for Said {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                if field.name() == "db.statement" && !value.trim().is_empty() || field.name() == "summary" && self.0.is_empty() {
                    self.0 = value.split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
            fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
        }
        if event.metadata().target() == "sqlx::query" {
            let mut said = Said::default();
            event.record(&mut said);
            // What a connection sets when it is opened is nobody's request, nor is what a test asks to have explained.
            if !["PRAGMA", "EXPLAIN"].iter().any(|other| said.0.starts_with(other)) {
                self.0.lock().unwrap().push(said.0);
            }
        }
    }
}

impl Statements {
    /// Those of this process, for as long as nobody else reads them.
    async fn alone() -> (Self, tokio::sync::MutexGuard<'static, ()>) {
        static READING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        static ALL: std::sync::OnceLock<Statements> = std::sync::OnceLock::new();
        let reading = READING.lock().await;
        let all = ALL.get_or_init(|| {
            let all = Statements::default();
            tracing_subscriber::registry().with(all.clone()).init();
            all
        });
        (all.clone(), reading)
    }

    /// Those logged since the last time.
    async fn take(&self) -> Vec<String> {
        // A SQLite connection logs a statement on its own thread, a moment after its answer.
        let mut seen = 0;
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let n = self.0.lock().unwrap().len();
            if n == seen {
                return std::mem::take(&mut *self.0.lock().unwrap());
            }
            seen = n;
        }
    }
}

/// A database in a file, so that a test can ask it something of its own.
async fn in_a_file(dir: &tempfile::TempDir) -> (Arc<litegen::db::sqlite::SqliteDatabase>, sqlx::SqlitePool) {
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.unwrap());
    (db, sqlx::SqlitePool::connect(&url).await.unwrap())
}

/// The steps that SQLite takes for `sql`.
async fn steps(own: &sqlx::SqlitePool, sql: &str) -> Vec<String> {
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!("EXPLAIN QUERY PLAN {sql}")).fetch_all(own).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
    plan.into_iter().map(|(.., step)| step).collect()
}

async fn call(app: &Router, method: &str, uri: &str, bearer: &str, headers: &[(&str, &str)], body: Option<Value>) -> Value {
    let mut request = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {bearer}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = match body {
        Some(body) => request.header("content-type", "application/json").body(Body::from(body.to_string())).unwrap(),
        None => request.body(Body::empty()).unwrap(),
    };
    let answer = app.clone().oneshot(request).await.unwrap();
    let status = answer.status();
    let bytes = axum::body::to_bytes(answer.into_body(), 64 << 20).await.unwrap();
    assert!(status.is_success(), "{method} {uri}: {status} {}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_request_asks_of_the_database() {
    let (statements, _alone) = Statements::alone().await;
    let dir = tempfile::tempdir().unwrap();
    let (app, _db) = harness::app_with_hooks(dir.path(), Some(MASTER), Vec::new()).await;
    let key =
        call(&app, "POST", "/v1/keys", MASTER, &[], Some(json!({ "name": "all day", "scopes": "generate,read" }))).await["key"].as_str().unwrap().to_string();
    let picture = json!({ "model": "mock/image-gen", "prompt": "a boat" });
    let clip = json!({ "model": "mock/video-gen", "prompt": "a wave" });
    let mut jobs = Vec::new();
    for model in ["mock/held-video", "mock/video-gen"] {
        let job = call(&app, "POST", "/v1/videos/generations", &key, &[], Some(json!({ "model": model, "prompt": "a wave" }))).await;
        let state = format!("/v1/videos/{}", job["id"].as_str().unwrap());
        // Whoever asks first once it has ended has its end written.
        call(&app, "GET", &state, &key, &[], None).await;
        jobs.push(state);
    }
    let for_somebody = [("x-litegen-end-user", "customer-1"), ("x-litegen-tags", "spring,poster")];
    call(&app, "POST", "/v1/images/generations", &key, &for_somebody, Some(picture.clone())).await;

    type Asked<'a> = (&'a str, &'a str, String, &'a [(&'a str, &'a str)], Option<Value>, usize);
    let asked: [Asked<'_>; 7] = [
        // The key; the models it may use; whether its organization has a key of its own at the vendor, on which nothing may
        // go out on the gateway's; its limits; what its app says of files; its app's bucket; the log's row, the
        // picture's and what was asked for; and whether its app is still there, which Postgres knows by itself.
        ("a picture", "POST", "/v1/images/generations".into(), &[], Some(picture.clone()), 10),
        // And that customer; and the tags.
        ("a picture for somebody, with tags", "POST", "/v1/images/generations".into(), &for_somebody, Some(picture), 12),
        ("a clip", "POST", "/v1/videos/generations".into(), &[], Some(clip), 9),
        // The key; the clip; and where its app keeps files.
        ("a clip that isn't done", "GET", jobs[0].clone(), &[], None, 3),
        ("a clip that is", "GET", jobs[1].clone(), &[], None, 3),
        ("the models", "GET", "/v1/models".into(), &[], None, 3),
        ("the models one can use", "GET", "/v1/models?available=true".into(), &[], None, 3),
    ];
    let mut over = Vec::new();
    for (what, method, uri, headers, body, most) in asked {
        statements.take().await;
        call(&app, method, &uri, &key, headers, body).await;
        let made = statements.take().await;
        println!("{what}: {} statements", made.len());
        if made.len() > most {
            over.push(format!("{what}: {} statements, not {most}:\n    {}", made.len(), made.join("\n    ")));
        }
    }
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// How many requests a filter of the Logs page finds, what the Overview adds up and what a spend report says are read from
/// an index alone. Each looked every request of the organization up in the table, which with 200,000 of them took half a second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_figures_of_a_large_log_are_read_from_an_index() {
    let (statements, _alone) = Statements::alone().await;
    let dir = tempfile::tempdir().unwrap();
    let (db, own) = in_a_file(&dir).await;
    let app = harness::app_over_with(db, dir.path(), |_| {}, Some(MASTER), litegen::config::Mode::SingleTenant).await;
    call(&app, "POST", "/v1/images/generations", MASTER, &[], Some(json!({ "model": "mock/image-gen", "prompt": "a boat" }))).await;

    let mut looked_up = Vec::new();
    for read in [
        "/v1/logs?status=failed",
        "/v1/logs?model=mock/image-gen",
        "/v1/logs?provider=mock",
        "/v1/logs?media_type=video",
        "/v1/logs?key_id=00000000-0000-0000-0000-000000000009",
        "/v1/logs?user_id=somebody",
        "/v1/stats",
        "/v1/spend/report?group_by=day&from=2026-01-01",
        "/v1/spend/report?group_by=model&from=2026-01-01",
        "/v1/spend/report?group_by=provider&from=2026-01-01",
        "/v1/spend/report?group_by=media_type&from=2026-01-01",
        "/v1/spend/report?group_by=status&from=2026-01-01",
        "/v1/spend/report?group_by=key&from=2026-01-01",
        "/v1/spend/report?group_by=user&from=2026-01-01",
        "/v1/spend/report?group_by=app&from=2026-01-01",
        "/v1/spend/report?group_by=end_user&from=2026-01-01",
        // Since the first request there was.
        "/v1/spend/report?group_by=day",
        "/v1/spend/report?group_by=model",
        "/v1/spend/report?group_by=provider",
        "/v1/spend/report?group_by=media_type",
        "/v1/spend/report?group_by=status",
        "/v1/spend/report?group_by=key",
        "/v1/spend/report?group_by=user",
        "/v1/spend/report?group_by=app",
        "/v1/spend/report?group_by=end_user",
    ] {
        statements.take().await;
        call(&app, "GET", read, MASTER, &[], None).await;
        let figures: Vec<String> = statements.take().await.into_iter().filter(|sql| sql.contains("FROM request_logs") && sql.contains("COUNT(*)")).collect();
        assert!(!figures.is_empty(), "{read} counts nothing");
        for sql in figures {
            let plan = steps(&own, &sql).await;
            if !plan.iter().any(|step| step.contains("USING COVERING INDEX")) {
                looked_up.push(format!("{read}: {}\n    {sql}", plan.join("; ")));
            }
        }
    }
    assert!(looked_up.is_empty(), "{}", looked_up.join("\n"));
}

/// What is asked for of a large table is found by the index that has it together. SQLite began with another: a sweep of
/// litegen's own disk read every generation there is for each five hundred it looked at, the export of a tag that two requests
/// carry went through the whole log, and a delete read all that an organization ever made for the jobs still running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_few_that_are_asked_for_are_not_looked_for_among_all() {
    use litegen::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
    use litegen::db::prelude::*;
    use litegen::db::{ExportFrom, RequestLogFilter};
    let (statements, _alone) = Statements::alone().await;
    let dir = tempfile::tempdir().unwrap();
    let (db, own) = in_a_file(&dir).await;
    // A tag that nearly every request carries, and one of a few.
    for tagged in [
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000) INSERT INTO request_log_tags (request_id, tag) SELECT 'r-' || i, 'all' FROM n",
        "INSERT INTO request_log_tags (request_id, tag) VALUES ('r-1', 'few'), ('r-2', 'few')",
    ] {
        sqlx::query(tagged).execute(&own).await.unwrap();
    }
    let (by_id, back_in_time) = ("request_logs USING INDEX sqlite_autoindex_request_logs_1 (id=?)", "request_logs USING INDEX idx_request_logs_");
    let mut wrong = Vec::new();
    // `asked`: which of the statements it is, the steps there have to be, and those there may not be.
    let mut look = async |what: &str, asked: &str, has: &[&str], never: &[&str]| {
        let made = statements.take().await;
        let sql = made.iter().find(|sql| sql.contains(asked)).unwrap_or_else(|| panic!("{what}: none of {made:#?}"));
        let steps = steps(&own, sql).await.join("; ");
        if !has.iter().all(|step| steps.contains(step)) || never.iter().any(|step| steps.contains(step)) {
            wrong.push(format!("{what}: {steps}"));
        }
    };

    statements.take().await;
    db.generations_without_a_retention("", chrono::Utc::now(), 500).await.unwrap();
    look("a sweep of the disk", "files_deleted_at IS NULL", &["generations USING INDEX idx_generations_files_kept (id>?)"], &["TEMP B-TREE"]).await;
    db.list_active_generations_for_tenant(DEFAULT_ORG_ID, Some(DEFAULT_APP_ID)).await.unwrap();
    look("an application's running jobs", "'pending', 'processing'", &["generations USING INDEX idx_generations_", "(status=?)"], &["org_id"]).await;
    for (tag, has, never) in [("few", &[by_id][..], &[back_in_time][..]), ("all", &[by_id, back_in_time], &[])] {
        let filter = RequestLogFilter { tag: Some(tag), ..Default::default() };
        let batch = db.export_request_logs(DEFAULT_ORG_ID, None, &filter, &ExportFrom::Offset(0), 250).await.unwrap();
        assert_eq!(batch.total, 0, "the requests themselves aren't there");
        look(&format!("the export of the tag {tag:?}"), "AS read_at", has, never).await;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A page asks once for what its rows share: what their application says of files, and what is stored of the providers. It
/// asked anew for each row, which with the database in the next building was most of its time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_asks_once_for_what_its_rows_share() {
    use litegen::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
    let (statements, _alone) = Statements::alone().await;
    let dir = tempfile::tempdir().unwrap();
    let (db, own) = in_a_file(&dir).await;
    let app = harness::app_over_with(db, dir.path(), |_| {}, Some(MASTER), litegen::config::Mode::SingleTenant).await;
    let key =
        call(&app, "POST", "/v1/keys", MASTER, &[], Some(json!({ "name": "hooked", "scopes": "generate,read" }))).await["id"].as_str().unwrap().to_string();
    for n in 0..12 {
        let job = format!("litegen-vid-{n}");
        sqlx::query(
            "INSERT INTO generations (id, key_id, model, provider, media_type, status, org_id, app_id) VALUES (?, ?, 'm', 'mock', 'video', 'completed', ?, ?)",
        )
        .bind(&job)
        .bind(&key)
        .bind(DEFAULT_ORG_ID)
        .bind(DEFAULT_APP_ID)
        .execute(&own)
        .await
        .unwrap();
        sqlx::query("INSERT INTO webhook_deliveries (id, key_id, generation_id, url, attempt_number, success, payload_json, org_id, app_id) VALUES (?, ?, ?, 'https://hooks.example/h', 1, 1, '{}', ?, ?)")
            .bind(format!("wh-{n}")).bind(&key).bind(&job).bind(DEFAULT_ORG_ID).bind(DEFAULT_APP_ID).execute(&own).await.unwrap();
    }
    let mut over = Vec::new();
    for (uri, rows, most) in [
        // The key; how many there are; the page; their generations; and what the application says of files.
        (format!("/v1/keys/{key}/webhook-deliveries?per_page=50"), 12, 5),
        // What another replica has saved since, which is five; and what is stored of the providers.
        ("/v1/admin/providers".to_string(), 20, 6),
    ] {
        statements.take().await;
        let page = call(&app, "GET", &uri, MASTER, &[], None).await;
        let made = statements.take().await;
        assert!(page["data"].as_array().is_some_and(|data| data.len() >= rows), "{uri}: {page}");
        if made.len() > most {
            over.push(format!("{uri}: {} statements, not {most}:\n    {}", made.len(), made.join("\n    ")));
        }
    }
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// Between two batches of a delete others write, and SQLite waits for them each time. So a batch is as large as it can be
/// and short: what the log has of a request is a link now, and a thousand of those go at once. A hundred go of the pictures
/// that earlier versions copied there. It was a hundred of either, and an application with 5,700 requests took 24 seconds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delete_takes_as_many_at_once_as_they_are_small() {
    use litegen::api::middleware::DEFAULT_ORG_ID;
    use litegen::db::prelude::*;
    let (statements, _alone) = Statements::alone().await;
    let dir = tempfile::tempdir().unwrap();
    let (db, own) = in_a_file(&dir).await;
    let now = chrono::Utc::now();
    // Of the links two batches, one that finds no more, and the last statement of the delete; of the pictures three, and that.
    for (kind, rows, most) in [("url", 1500, 4), ("b64", 250, 4)] {
        let app = litegen::types::Application {
            id: kind.into(),
            org_id: DEFAULT_ORG_ID.into(),
            name: kind.into(),
            slug: kind.into(),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        db.create_application(&app).await.unwrap();
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) \
             INSERT INTO request_artifacts (request_id, media_type, output_kind, output_value, org_id, app_id) SELECT ?2 || i, 'image', ?2, 'x', ?3, ?2 FROM n",
        )
        .bind(rows)
        .bind(kind)
        .bind(DEFAULT_ORG_ID)
        .execute(&own)
        .await
        .unwrap();
        statements.take().await;
        assert!(db.delete_application(&app.id).await.unwrap().is_some());
        let deletes = statements.take().await.iter().filter(|sql| sql.starts_with("DELETE FROM request_artifacts")).count();
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM request_artifacts WHERE app_id = ?").bind(kind).fetch_one(&own).await.unwrap();
        assert_eq!((deletes, left), (most, 0), "{rows} of {kind}");
    }
}
