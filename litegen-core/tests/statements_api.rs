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
            // What a connection sets when it is opened is nobody's request.
            if !said.0.starts_with("PRAGMA") {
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
    let key = call(&app, "POST", "/v1/keys", MASTER, &[], Some(json!({ "name": "all day", "scopes": "generate,read" }))).await["key"].as_str().unwrap().to_string();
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
        // The key; the models it may use; its limits; what its app says of files; its app's bucket; the log's row, the
        // picture's and what was asked for; and whether its app is still there, which Postgres knows by itself.
        ("a picture", "POST", "/v1/images/generations".into(), &[], Some(picture.clone()), 9),
        // And that customer; and the tags.
        ("a picture for somebody, with tags", "POST", "/v1/images/generations".into(), &for_somebody, Some(picture), 11),
        ("a clip", "POST", "/v1/videos/generations".into(), &[], Some(clip), 8),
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
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(litegen::db::sqlite::SqliteDatabase::connect(&url).await.unwrap());
    let app = harness::app_over_with(db, dir.path(), |_| {}, Some(MASTER), litegen::config::Mode::SingleTenant).await;
    let own = sqlx::SqlitePool::connect(&url).await.unwrap();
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
    ] {
        statements.take().await;
        call(&app, "GET", read, MASTER, &[], None).await;
        let figures: Vec<String> = statements.take().await.into_iter().filter(|sql| sql.contains("FROM request_logs") && sql.contains("COUNT(*)")).collect();
        assert!(!figures.is_empty(), "{read} counts nothing");
        for sql in figures {
            let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!("EXPLAIN QUERY PLAN {sql}")).fetch_all(&own).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
            let plan: Vec<String> = plan.into_iter().map(|(.., step)| step).collect();
            if !plan.iter().any(|step| step.contains("USING COVERING INDEX")) {
                looked_up.push(format!("{read}: {}\n    {sql}", plan.join("; ")));
            }
        }
    }
    assert!(looked_up.is_empty(), "{}", looked_up.join("\n"));
}
