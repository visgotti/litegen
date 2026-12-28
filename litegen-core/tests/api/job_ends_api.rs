//! How a job ends: a cancel against a job that is being delivered, a refund the
//! database refuses, a cancel's body, and the files and charges each leaves
//! behind; and what one slow
//! delivery holds up.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::testing::TestStore;
use litegen::types::GenerationStatus;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

async fn send(app: &axum::Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(path).header("content-type", "application/json");
    let resp = app.clone().oneshot(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 32 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn cancel(app: &axum::Router, id: &str) -> (StatusCode, Value) {
    send(app, "PATCH", &format!("/v1/generations/{id}"), Some(json!({ "status": "cancelled" }))).await
}

/// A video job in flight, charged $0.50 to a key of its own.
async fn charged_video(db: &SqliteDatabase, id: &str) -> uuid::Uuid {
    let key = db.create_api_key(id, &format!("{id}-hash"), "lg-x", Some(5.0), None, "generate,read", None).await.unwrap();
    db.atomic_charge_tokens(&key.id, 0.5).await.unwrap();
    db.log_request(id, "mock/video-gen", "mock", "pending", "video", 0.5, 5, None, None, None, None).await.unwrap();
    db.insert_generation(id, Some(&key.id), "mock/video-gen", "mock", "video", Some("job"), 0.5, None, None).await.unwrap();
    key.id
}

async fn charged(db: &SqliteDatabase, key: &uuid::Uuid) -> f64 {
    db.get_api_key(key).await.unwrap().unwrap().tokens_used
}

/// The app over a database file, and a second connection to it that can make
/// a statement fail (a trigger).
async fn app_on_file() -> (axum::Router, Arc<SqliteDatabase>, sqlx::SqlitePool, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
    let side = sqlx::SqlitePool::connect(&url).await.unwrap();
    let app = harness::app_over(db.clone(), dir.path(), |_| {}).await;
    (app, db, side, dir)
}

/// While an observer is storing a finished job's file, the vendor
/// has done its part and bills it. A cancel then used to give the whole price
/// back while the file went on to be stored, and served.
#[tokio::test]
async fn a_cancel_while_the_jobs_file_is_being_stored_is_refused() {
    let (app, db) = harness::app_with_mock_3d().await;
    let key = charged_video(&db, "litegen-vid-finishing").await;
    assert!(db.lease_generation_work("litegen-vid-finishing", "delivery", "poller:1", chrono::Duration::minutes(15)).await.unwrap());

    let (status, body) = cancel(&app, "litegen-vid-finishing").await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("generation_finishing")), "{body}");
    let row = db.get_generation("litegen-vid-finishing").await.unwrap().unwrap();
    assert_eq!((row.status, row.cost_usd), (GenerationStatus::Pending, 0.5), "the job goes on, charged");
    assert_eq!(charged(&db, &key).await, 0.5);

    // The delivery came to nothing: the job can be cancelled again.
    db.release_generation_work("litegen-vid-finishing", "delivery", "poller:1").await.unwrap();
    let (status, body) = cancel(&app, "litegen-vid-finishing").await;
    assert_eq!((status, body["status"].as_str(), body["cost_usd"].as_f64()), (StatusCode::OK, Some("cancelled"), Some(0.0)), "{body}");
    assert_eq!(charged(&db, &key).await, 0.0);
}

/// The audit log says who cancelled what, and nothing of what was asked for: nobody deletes from it, so a prompt in it
/// outlived its generation, and every Admin could read it.
#[tokio::test]
async fn a_cancels_audit_entry_holds_nothing_of_the_request() {
    let (app, db) = harness::app_with_mock_3d().await;
    charged_video(&db, "litegen-vid-private").await;
    let asked = json!({ "request": { "prompt": "a secret garden", "reference_images": ["https://pictures.example/me.png"] }, "customer": "ann" });
    db.merge_generation_metadata_if_active("litegen-vid-private", &asked).await.unwrap();
    let (status, body) = cancel(&app, "litegen-vid-private").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entry = db.audited(litegen::api::middleware::DEFAULT_ORG_ID, "generation.cancel", 1).await.remove(0);
    assert_eq!((entry.target_type.as_str(), entry.target_id.as_str()), ("generation", "litegen-vid-private"));
    let left: Value = serde_json::from_str(&entry.after_json.expect("what the cancel left")).unwrap();
    assert_eq!(left, json!({ "status": "cancelled", "cost_usd": 0.0, "vendor_cancelled": body["vendor_cancelled"] }));
}

/// A lease whose holder died no longer holds a cancel off once it lapsed.
#[tokio::test]
async fn a_lapsed_delivery_does_not_hold_a_cancel_off() {
    let (app, db) = harness::app_with_mock_3d().await;
    charged_video(&db, "litegen-vid-dead").await;
    let long_ago = (chrono::Utc::now() - chrono::Duration::minutes(16)).to_rfc3339();
    let lease = json!({ "leases": { "delivery": { "by": "poller:dead", "at": long_ago } } });
    db.merge_generation_metadata_if_active("litegen-vid-dead", &lease).await.unwrap();
    let (status, body) = cancel(&app, "litegen-vid-dead").await;
    assert_eq!((status, body["status"].as_str()), (StatusCode::OK, Some("cancelled")), "{body}");
}

/// A job's end, its log and its refund are one step. The credit used
/// to be a statement of its own, after the row had been set to `cancelled` at
/// $0: when it failed, the key stayed charged and nothing showed it.
#[tokio::test]
async fn a_job_whose_refund_fails_has_not_ended() {
    let (app, db, side, _dir) = app_on_file().await;
    let key = charged_video(&db, "litegen-vid-refund").await;
    sqlx::query(
        "CREATE TRIGGER no_credit BEFORE UPDATE OF tokens_used ON api_keys WHEN NEW.tokens_used < OLD.tokens_used \
         BEGIN SELECT RAISE(ABORT, 'the key could not be credited'); END",
    )
    .execute(&side)
    .await
    .unwrap();

    let (status, body) = cancel(&app, "litegen-vid-refund").await;
    let row = db.get_generation("litegen-vid-refund").await.unwrap().unwrap();
    assert_eq!((row.status, row.cost_usd), (GenerationStatus::Pending, 0.5), "ended without its refund ({status}: {body})");
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");

    sqlx::query("DROP TRIGGER no_credit").execute(&side).await.unwrap();
    let (status, body) = cancel(&app, "litegen-vid-refund").await;
    assert_eq!((status, body["cost_usd"].as_f64()), (StatusCode::OK, Some(0.0)), "{body}");
    assert_eq!(charged(&db, &key).await, 0.0, "refunded, once");
    let (logs, _) = db.get_request_logs(1, 10).await.unwrap();
    assert_eq!((logs[0].status, logs[0].cost_usd), (GenerationStatus::Cancelled, 0.0), "the request log ends with it");
}

/// Only `cancelled` is a status a caller may set. Any other used to
/// cancel the job all the same.
#[tokio::test]
async fn only_cancelled_cancels() {
    let (app, db) = harness::app_with_mock_3d().await;
    let key = charged_video(&db, "litegen-vid-typo").await;
    for asked in ["completed", "canceled", ""] {
        let (status, body) = send(&app, "PATCH", "/v1/generations/litegen-vid-typo", Some(json!({ "status": asked }))).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_status")), "{asked:?}: {body}");
    }
    assert_eq!(db.get_generation("litegen-vid-typo").await.unwrap().unwrap().status, GenerationStatus::Pending);
    assert_eq!(charged(&db, &key).await, 0.5);
}

// ─── A delivery that takes long ─────────────────────────────────────────────

use litegen::proxy::storage::{ImageStorage, ImageStoreError};

/// A store that keeps every file of a generation whose id names it `slow`
/// waiting until it is told to go on: a tenant's bucket that takes the bytes
/// slowly. It counts the ones it was handed.
struct SlowStore {
    inner: Arc<dyn ImageStorage>,
    handed: std::sync::atomic::AtomicUsize,
    go_on: tokio::sync::watch::Receiver<bool>,
}

#[async_trait::async_trait]
impl ImageStorage for SlowStore {
    async fn put(&self, key: &str, bytes: &bytes::Bytes, content_type: &str) -> Result<String, ImageStoreError> {
        if key.contains("slow") {
            self.handed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = self.go_on.clone().wait_for(|go| *go).await;
        }
        self.inner.put(key, bytes, content_type).await
    }
    async fn delete(&self, key: &str) -> Result<(), ImageStoreError> {
        self.inner.delete(key).await
    }
}

fn slow_store(inner: &Arc<dyn ImageStorage>) -> (Arc<SlowStore>, tokio::sync::watch::Sender<bool>) {
    let (go, go_on) = tokio::sync::watch::channel(false);
    (Arc::new(SlowStore { inner: inner.clone(), handed: Default::default(), go_on }), go)
}

/// A video job of `org` the mock vendor has finished.
async fn finished_video(db: &SqliteDatabase, id: &str, org: &str) {
    db.insert_generation(id, None, "mock/video-gen", "mock", "video", Some(id), 0.0, Some(org), None).await.unwrap();
}

/// Whether job `id` completes within `secs`.
async fn completes_within(db: &SqliteDatabase, id: &str, secs: u64) -> bool {
    let done = async {
        while db.get_generation(id).await.unwrap().unwrap().status != GenerationStatus::Completed {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(secs), done).await.is_ok()
}

/// The poller waited for its round's slowest delivery before it asked
/// about any other job: one bucket that took a clip slowly stopped every job's
/// polls on that replica for up to an hour. Takes about 5 s: one real round.
#[tokio::test]
async fn a_slow_delivery_holds_up_no_other_job() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (_app, state) = harness::app_and_state_over(db.clone(), dir.path()).await;
    let (store, go) = slow_store(&state.router.model3d_store);
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    finished_video(&db, "litegen-vid-slow", "org-a").await;
    let poller =
        litegen::proxy::spawn_poller(db.clone(), state.router.registry.clone(), None, litegen::config::Mode::SingleTenant, store.clone(), None, async move {
            drop(stopped.await)
        });
    while store.handed.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    finished_video(&db, "litegen-vid-next", "org-a").await;
    let next = completes_within(&db, "litegen-vid-next", 60).await;
    let slow = db.get_generation("litegen-vid-slow").await.unwrap().unwrap();
    go.send(true).unwrap();
    stop.send(()).unwrap();
    // A stop waits for the deliveries under way.
    tokio::time::timeout(std::time::Duration::from_secs(60), poller).await.expect("the poller stopped").unwrap();
    assert!(next, "a job made after a slow delivery began wasn't asked about while that ran");
    assert!(!slow.status.is_terminal(), "the slow one was still being stored: {:?}", slow.status);
    let slow = db.get_generation("litegen-vid-slow").await.unwrap().unwrap();
    assert_eq!(slow.status, GenerationStatus::Completed, "{:?}", slow.error_message);
}

/// Each organization has a share of the delivery slots, as it has of
/// the webhook deliveries. Eight slow jobs of one held all eight video slots,
/// and everybody else's finished jobs waited behind them.
#[tokio::test]
async fn one_orgs_slow_deliveries_leave_the_others_a_slot() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let (_app, state) = harness::app_and_state_over(db.clone(), dir.path()).await;
    let (store, go) = slow_store(&state.router.model3d_store);
    for i in 0..litegen::proxy::delivery_lease::VIDEO_DELIVERY_SLOTS {
        finished_video(&db, &format!("litegen-vid-slow-{i}"), "org-slow").await;
    }
    // Younger, so it is claimed after them (times have whole seconds).
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    finished_video(&db, "litegen-vid-other", "org-other").await;
    let round = {
        let (db, registry, store): (Arc<dyn litegen::db::DatabaseStore>, _, Arc<dyn ImageStorage>) = (db.clone(), state.router.registry.clone(), store.clone());
        tokio::spawn(async move { litegen::proxy::poller::poll_once_presenting(&db, &registry, None, litegen::config::Mode::SingleTenant, &store, None).await })
    };
    let other = completes_within(&db, "litegen-vid-other", 60).await;
    go.send(true).unwrap();
    round.await.unwrap();
    assert!(other, "another org's finished video waited behind one org's slow bucket");
    for i in 0..litegen::proxy::delivery_lease::VIDEO_DELIVERY_SLOTS {
        let row = db.get_generation(&format!("litegen-vid-slow-{i}")).await.unwrap().unwrap();
        assert_ne!(row.status, GenerationStatus::Failed, "{:?}", row.error_message);
    }
}
