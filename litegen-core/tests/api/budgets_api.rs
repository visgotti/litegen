//! Budgets, end users and spend reports over HTTP, where many of each meet.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use litegen::config::Mode;
use litegen::db::prelude::*;
use litegen::db::sqlite::SqliteDatabase;
use litegen::db::{DatabaseStore, LoggedRequest};
use litegen::management::types::{Attribution, EntityType};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

const MASTER: &str = "budgets-master-key";
/// $0.50 a video, held for as long as nobody polls it.
const PAID: &str = "mock/expensive-video";

async fn gateway() -> (Router, Arc<SqliteDatabase>) {
    let dir = harness::a_folder();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    (harness::app_over_with(db.clone(), &dir, |_| {}, Some(MASTER), Mode::SingleTenant).await, db)
}

async fn send(app: &Router, method: &str, uri: &str, bearer: &str, body: Option<Value>, headers: &[(&str, &str)]) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {bearer}")).header("content-type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = app.clone().oneshot(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// A key that may generate and read, made with `extra` fields: its id and secret.
async fn key(app: &Router, name: &str, extra: Value) -> (String, String) {
    let mut body = json!({ "name": name, "scopes": "generate,read" });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    let (s, k) = send(app, "POST", "/v1/keys", MASTER, Some(body), &[]).await;
    assert!(s.is_success(), "{k}");
    (k["id"].as_str().unwrap().to_string(), k["key"].as_str().unwrap().to_string())
}

/// The end users come a page at a time, newest first, each
/// with its limits. They used to come all at once, with a query for each.
#[tokio::test]
async fn end_users_come_a_page_at_a_time_with_their_limits() {
    let (app, _db) = gateway().await;
    for i in 0..5 {
        let body = json!({ "id": format!("cust-{i}"), "limits": { "max_budget_usd": i } });
        assert_eq!(send(&app, "POST", "/v1/end-users", MASTER, Some(body), &[]).await.0, StatusCode::CREATED);
    }
    let mut seen = Vec::new();
    for page in 1..=3 {
        let (s, b) = send(&app, "GET", &format!("/v1/end-users?page={page}&per_page=2"), MASTER, None, &[]).await;
        assert_eq!(s, StatusCode::OK, "{b}");
        assert_eq!(
            (b["total"].as_u64(), b["page"].as_u64(), b["per_page"].as_u64(), b["total_pages"].as_u64()),
            (Some(5), Some(page), Some(2), Some(3)),
            "{b}"
        );
        for u in b["data"].as_array().unwrap() {
            let id = u["id"].as_str().unwrap().to_string();
            assert_eq!(u["limits"]["max_budget_usd"].as_f64().unwrap(), id[5..].parse::<f64>().unwrap(), "{u}");
            seen.push(id);
        }
    }
    let mut every: Vec<String> = seen.clone();
    every.sort();
    every.dedup();
    assert_eq!((seen.len(), every.len()), (5, 5), "each end user once: {seen:?}");
}

/// The limits list pages the same way, and shows a lapsed window as the next
/// request will find it: spent nothing, ending in the future.
#[tokio::test]
async fn limits_come_a_page_at_a_time_as_their_windows_stand_now() {
    let (app, db) = gateway().await;
    for i in 0..3 {
        let (id, _) = key(&app, &format!("k{i}"), json!({})).await;
        let body = json!({ "max_budget_usd": 5, "budget_duration": "1s" });
        assert_eq!(send(&app, "PUT", &format!("/v1/keys/{id}/limits"), MASTER, Some(body), &[]).await.0, StatusCode::OK);
        db.management().unwrap().charge_limits_spend(EntityType::Key, &id, 2.0).await.unwrap();
    }
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let (s, b) = send(&app, "GET", "/v1/limits?entity_type=key&per_page=2", MASTER, None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!((b["total"].as_u64(), b["total_pages"].as_u64(), b["data"].as_array().unwrap().len()), (Some(3), Some(2), 2), "{b}");
    for l in b["data"].as_array().unwrap() {
        assert_eq!(l["spend_usd"], 0.0, "a lapsed window's spend: {l}");
        let ends = chrono::DateTime::parse_from_rfc3339(l["budget_reset_at"].as_str().unwrap()).unwrap();
        assert!(ends > chrono::Utc::now() - chrono::Duration::seconds(5), "the window that runs now: {l}");
    }
}

/// `n` finished requests, each for an end user of its own, at one cent.
async fn a_request_for_each_of(db: &SqliteDatabase, n: usize) {
    for i in 0..n {
        let id = format!("req-{i}");
        let who = Attribution { end_user: Some(format!("cust-{i:05}")), ..Default::default() };
        let request = LoggedRequest {
            id: &id,
            model: "mock/image-gen",
            provider: "mock",
            status: "completed",
            media_type: "image",
            cost_usd: 0.01,
            latency_ms: 5,
            attributed: Some(&who),
            ..Default::default()
        };
        db.log(&request).await.unwrap();
    }
}

/// A report's total counts every group, and says when it left some
/// out. It added up the thousand it was given.
#[tokio::test]
async fn a_reports_total_counts_the_groups_it_leaves_out() {
    let (app, db) = gateway().await;
    a_request_for_each_of(&db, 1003).await;
    let (s, b) = send(&app, "GET", "/v1/spend/report?group_by=end_user", MASTER, None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!((b["total_requests"].as_u64(), b["data"].as_array().unwrap().len(), b["truncated"].as_bool()), (Some(1003), 1000, Some(true)));
    assert!((b["total_cost_usd"].as_f64().unwrap() - 10.03).abs() < 1e-6, "{}", b["total_cost_usd"]);
    let (_, b) = send(&app, "GET", "/v1/spend/report?group_by=model", MASTER, None, &[]).await;
    assert_eq!((b["total_requests"].as_u64(), b["truncated"].as_bool()), (Some(1003), Some(false)), "{b}");
}

/// Spend by the hour, for a chart of the last day.
#[tokio::test]
async fn spend_can_be_read_by_the_hour() {
    let (app, db) = gateway().await;
    a_request_for_each_of(&db, 2).await;
    let (s, b) = send(&app, "GET", "/v1/spend/report?group_by=hour", MASTER, None, &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let hours = b["data"].as_array().unwrap();
    let hour = hours[0]["group"].as_str().unwrap();
    let at = chrono::DateTime::parse_from_rfc3339(hour).expect("an RFC 3339 hour");
    assert!(hour.ends_with(":00:00Z") && hour.len() == 20, "{hour}");
    assert!((chrono::Utc::now() - at.to_utc()).num_minutes() < 121, "{hour}");
    assert_eq!(hours.iter().map(|h| h["requests"].as_u64().unwrap()).sum::<u64>(), 2, "{b}");
}

/// A new end user's default budget is written once, by whichever of
/// its first requests comes first. The trigger is the other one, landing
/// between this request's look for a budget and its own write of one: it has
/// written the default and reserved $0.50 on it. This request used to write the
/// budget anew over that, with nothing spent.
#[tokio::test]
async fn a_new_end_users_default_budget_is_not_written_over_another_requests() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
    let side = sqlx::SqlitePool::connect(&url).await.unwrap();
    let app = harness::app_over_with(db.clone(), dir.path(), |_| {}, Some(MASTER), Mode::SingleTenant).await;
    let (s, b) = send(&app, "PUT", "/v1/admin/settings", MASTER, Some(json!({ "default_end_user_max_budget_usd": 1.0 })), &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, secret) = key(&app, "app", json!({})).await;
    sqlx::query(
        "CREATE TRIGGER another_first_request BEFORE INSERT ON entity_limits \
         WHEN NOT EXISTS (SELECT 1 FROM entity_limits WHERE entity_type = NEW.entity_type AND entity_id = NEW.entity_id) \
         BEGIN INSERT INTO entity_limits (entity_type, entity_id, org_id, max_budget_usd, spend_usd) \
               VALUES (NEW.entity_type, NEW.entity_id, NEW.org_id, 1.0, 0.5); END",
    )
    .execute(&side)
    .await
    .unwrap();

    let mut answers = Vec::new();
    for _ in 0..2 {
        let video = json!({ "model": PAID, "prompt": "a wave" });
        answers.push(send(&app, "POST", "/v1/videos/generations", &secret, Some(video), &[("x-litegen-end-user", "cust-1")]).await.0.as_u16());
    }
    let limits =
        db.management().unwrap().get_limits(EntityType::EndUser, &format!("{}:cust-1", litegen::api::middleware::DEFAULT_ORG_ID)).await.unwrap().unwrap();
    assert_eq!((answers, limits.spend_usd), (vec![200, 402], 1.0), "$0.50 each, under a $1 budget with $0.50 reserved");
}

/// Saving a budget leaves alone the spend that moves meanwhile. It
/// read the row, then wrote all of it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saving_a_budget_leaves_the_spend_that_moves_meanwhile() {
    let (app, db) = gateway().await;
    let (id, _) = key(&app, "busy", json!({})).await;
    let uri = format!("/v1/keys/{id}/limits");
    assert_eq!(send(&app, "PUT", &uri, MASTER, Some(json!({ "max_budget_usd": 100 })), &[]).await.0, StatusCode::OK);
    let charging = tokio::spawn({
        let (db, id) = (db.clone(), id.clone());
        async move {
            for _ in 0..300 {
                db.management().unwrap().charge_limits_spend(EntityType::Key, &id, 0.25).await.unwrap();
            }
        }
    });
    for i in 0..100 {
        assert_eq!(send(&app, "PUT", &uri, MASTER, Some(json!({ "max_budget_usd": 100, "rpm_limit": 100 + i })), &[]).await.0, StatusCode::OK);
    }
    charging.await.unwrap();
    let spent = db.management().unwrap().get_limits(EntityType::Key, &id).await.unwrap().unwrap().spend_usd;
    assert!((spent - 75.0).abs() < 1e-6, "300 charges of $0.25: {spent}");
}

/// Changing an end user's alias doesn't undo a block that lands
/// meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renaming_an_end_user_does_not_unblock_it() {
    let (app, _db) = gateway().await;
    for round in 0..40 {
        let uri = format!("/v1/end-users/cust-{round}");
        assert_eq!(send(&app, "POST", "/v1/end-users", MASTER, Some(json!({ "id": format!("cust-{round}") })), &[]).await.0, StatusCode::CREATED);
        let (rename, block) = (json!({ "alias": "Jane" }), format!("{uri}/block"));
        let (a, b) = tokio::join!(send(&app, "PATCH", &uri, MASTER, Some(rename), &[]), send(&app, "POST", &block, MASTER, None, &[]));
        assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
        let (_, user) = send(&app, "GET", &uri, MASTER, None, &[]).await;
        assert_eq!((user["blocked"].as_bool(), user["alias"].as_str()), (Some(true), Some("Jane")), "round {round}: {user}");
    }
}

/// Changing a budget's window starts a fresh one, as the API says:
/// nothing spent, ending a window from now.
#[tokio::test]
async fn a_budget_with_a_new_window_starts_with_nothing_spent() {
    let (app, db) = gateway().await;
    let (id, _) = key(&app, "weekly", json!({})).await;
    let uri = format!("/v1/keys/{id}/limits");
    send(&app, "PUT", &uri, MASTER, Some(json!({ "max_budget_usd": 10 })), &[]).await;
    db.management().unwrap().charge_limits_spend(EntityType::Key, &id, 9.0).await.unwrap();
    let (_, kept) = send(&app, "PUT", &uri, MASTER, Some(json!({ "max_budget_usd": 12 })), &[]).await;
    assert_eq!(kept["spend_usd"], 9.0, "the same window keeps its spend");
    let (_, fresh) = send(&app, "PUT", &uri, MASTER, Some(json!({ "max_budget_usd": 12, "budget_duration": "1w" })), &[]).await;
    assert_eq!(fresh["spend_usd"], 0.0, "{fresh}");
}

/// A budget of a month that was set on the 31st starts again on the last day of a shorter month, and on the 31st after it. It
/// stayed on the 28th from the first February on.
#[tokio::test]
async fn a_months_budget_keeps_the_day_it_was_set_on() {
    use chrono::{Datelike, Duration, Utc};
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite:{}?mode=rwc", dir.path().join("litegen.db").display());
    let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
    let side = sqlx::SqlitePool::connect(&url).await.unwrap();
    let app = harness::app_over_with(db.clone(), dir.path(), |_| {}, Some(MASTER), Mode::SingleTenant).await;
    // Its window ran out at `day`: when the one that runs now ends, as it is shown and as the next request finds it.
    let ended = async |(id, secret): &(String, String), day: &str| {
        let ran_out = format!("UPDATE entity_limits SET budget_reset_at = '{day}T09:00:00+00:00' WHERE entity_id = '{id}'");
        sqlx::query(&ran_out).execute(&side).await.unwrap();
        let shown = async || {
            send(&app, "GET", &format!("/v1/keys/{id}/limits"), MASTER, None, &[]).await.1["budget_reset_at"]
                .as_str()
                .expect("its end")
                .parse::<chrono::DateTime<Utc>>()
                .unwrap()
        };
        let ends = shown().await;
        assert_eq!(
            send(&app, "POST", "/v1/images/generations", secret, Some(json!({ "model": "mock/image-gen", "prompt": "x" })), &[]).await.0,
            StatusCode::OK
        );
        assert_eq!(shown().await, ends);
        assert!(ends > Utc::now() && ends < Utc::now() + Duration::days(32), "{ends}");
        ends
    };
    let set = async |name: &str| key(&app, name, json!({ "limits": { "max_budget_usd": 5, "budget_duration": "1mo" } })).await;
    let last_of_its_month = |day: chrono::DateTime<Utc>| (day + Duration::days(1)).month() != day.month();

    let late = set("of the 31st").await;
    for day in ["2026-01-31", "2026-02-28", "2026-04-30"] {
        let ends = ended(&late, day).await;
        assert!(last_of_its_month(ends), "from {day} on: {ends}");
    }
    for (day, months) in [(1, ["2026-01", "2026-02"]), (15, ["2026-02", "2026-04"]), (28, ["2026-01", "2026-04"])] {
        let early = set("earlier").await;
        // On that day, whatever day this is: of a budget of the 31st, an end on the 28th is what a February made of it.
        let set_on = format!("UPDATE entity_limits SET budget_day = {day} WHERE entity_id = '{}'", early.0);
        sqlx::query(&set_on).execute(&side).await.unwrap();
        for month in months {
            assert_eq!(ended(&early, &format!("{month}-{day:02}")).await.day(), day, "{month}-{day:02}");
        }
    }
}

/// The budget alert webhook hears of a hard budget too, once per
/// window. Only the soft one was ever sent.
#[tokio::test]
async fn a_spent_hard_budget_alerts_once_per_window() {
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};
    let hook = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&hook).await;
    let (app, _db) = gateway().await;
    let (s, b) = send(&app, "PUT", "/v1/admin/settings", MASTER, Some(json!({ "alert_webhook_url": hook.uri() })), &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (id, secret) = key(&app, "capped", json!({})).await;
    send(&app, "PUT", &format!("/v1/keys/{id}/limits"), MASTER, Some(json!({ "max_budget_usd": 0.75 })), &[]).await;
    let mut answers = Vec::new();
    for _ in 0..4 {
        answers.push(send(&app, "POST", "/v1/videos/generations", &secret, Some(json!({ "model": PAID, "prompt": "a wave" })), &[]).await.0.as_u16());
    }
    assert_eq!(answers, [200, 402, 402, 402]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while hook.received_requests().await.unwrap().is_empty() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let sent = hook.received_requests().await.unwrap();
    assert_eq!(sent.len(), 1, "one alert, however many requests it refuses");
    let alert: Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert_eq!(
        (alert["type"].as_str(), alert["entity_id"].as_str(), alert["max_budget_usd"].as_f64()),
        (Some("budget.hard_limit_reached"), Some(id.as_str()), Some(0.75)),
        "{alert}"
    );
}

/// Reads an alert as Slack and Discord read what is posted to their webhooks, by their documents: a message with no
/// `text`, or no `content`, is turned away.
struct Chat;

impl wiremock::Respond for Chat {
    fn respond(&self, request: &wiremock::Request) -> wiremock::ResponseTemplate {
        let sent: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let says = |field: &str| sent[field].as_str().is_some_and(|text| !text.is_empty());
        match (says("text"), says("content")) {
            (true, true) => wiremock::ResponseTemplate::new(200).set_body_string("ok"),
            (false, _) => wiremock::ResponseTemplate::new(400).set_body_string("no_text"),
            (_, false) => wiremock::ResponseTemplate::new(400).set_body_json(json!({ "message": "Cannot send an empty message", "code": 50006 })),
        }
    }
}

/// A budget alert is a message that Slack and Discord take as it is, and that a person can read: whose budget, by its
/// name, and what it means. The name is a customer's, and calls nobody.
#[tokio::test]
async fn a_budget_alert_is_a_message_for_people() {
    use wiremock::{matchers::method, Mock, MockServer};
    let hook = MockServer::start().await;
    Mock::given(method("POST")).respond_with(Chat).mount(&hook).await;
    let (app, _db) = gateway().await;
    let (s, b) = send(&app, "PUT", "/v1/admin/settings", MASTER, Some(json!({ "alert_webhook_url": hook.uri() })), &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (id, secret) = key(&app, "Tom & <!channel> @everyone", json!({})).await;
    send(&app, "PUT", &format!("/v1/keys/{id}/limits"), MASTER, Some(json!({ "max_budget_usd": 0.75, "soft_budget_usd": 0.5 })), &[]).await;
    for status in [200, 402] {
        assert_eq!(send(&app, "POST", "/v1/videos/generations", &secret, Some(json!({ "model": PAID, "prompt": "a wave" })), &[]).await.0.as_u16(), status);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while hook.received_requests().await.unwrap().len() < 2 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let mut alerts: Vec<Value> = hook.received_requests().await.unwrap().iter().map(|r| serde_json::from_slice(&r.body).unwrap()).collect();
    alerts.sort_by_key(|alert| alert["type"].as_str().unwrap().to_string());
    assert_eq!(alerts.len(), 2, "each once: {alerts:#?}");
    for (alert, event, says) in [
        (&alerts[0], "budget.hard_limit_reached", "has spent $0.50 of its $0.75 budget"),
        (&alerts[1], "budget.soft_limit_reached", "has spent $0.50 and reached its alert threshold of $0.50"),
    ] {
        assert_eq!((alert["type"].as_str(), alert["entity_id"].as_str()), (Some(event), Some(id.as_str())), "{alert}");
        let (slack, discord) = (alert["text"].as_str().unwrap_or_default(), alert["content"].as_str().unwrap_or_default());
        assert!(slack.starts_with("litegen: the key 'Tom &amp; &lt;!channel&gt; @everyone' ") && slack.contains(says), "{slack}");
        assert!(discord.starts_with("litegen: the key 'Tom & <!channel> @everyone' ") && discord.contains(says), "{discord}");
        assert_eq!(alert["allowed_mentions"], json!({ "parse": [] }), "Discord calls everybody whom a message names, unless told not to");
    }
}

/// A key whose quota is spent still reads, polls and cancels what it
/// paid for. Every one of its requests used to be refused with 402.
#[tokio::test]
async fn a_key_at_its_quota_still_reads_and_cancels_what_it_paid_for() {
    let (app, _db) = gateway().await;
    let (_, secret) = key(&app, "spent", json!({ "token_quota": 0.25 })).await;
    let held = json!({ "model": "mock/held-video", "prompt": "a wave" });
    let (s, made) = send(&app, "POST", "/v1/videos/generations", &secret, Some(held.clone()), &[]).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    let id = made["id"].as_str().unwrap();
    let (s, b) = send(&app, "POST", "/v1/videos/generations", &secret, Some(held), &[]).await;
    assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::PAYMENT_REQUIRED, Some("quota_exceeded")), "nothing is left to generate with");
    for uri in [format!("/v1/videos/{id}"), format!("/v1/generations/{id}"), "/v1/models".to_string()] {
        let (s, b) = send(&app, "GET", &uri, &secret, None, &[]).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {b}");
    }
    let (s, b) = send(&app, "PATCH", &format!("/v1/generations/{id}"), &secret, Some(json!({ "status": "cancelled" })), &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
}

/// A request its limits refuse is refused before the clip or mesh it
/// names is read. The source here can't be read, so its error is what a
/// request that got that far would be told.
#[tokio::test]
async fn a_request_its_limits_refuse_never_reads_its_source() {
    let (app, db) = gateway().await;
    let (id, secret) = key(&app, "refused", json!({})).await;
    let uri = format!("/v1/keys/{id}/limits");
    let clip = json!({ "model": "mock/edit-video", "prompt": "x", "source_video": { "type": "generation", "value": "no-such-clip" } });
    let mesh = json!({ "model": "mock/remesh-3d", "source_model": { "type": "generation", "value": "no-such-mesh" } });
    for (path, body) in [("/v1/videos/generations", clip), ("/v1/models3d/generations", mesh)] {
        send(&app, "PUT", &uri, MASTER, Some(json!({ "allowed_models": ["mock/image-gen"] })), &[]).await;
        let (s, b) = send(&app, "POST", path, &secret, Some(body.clone()), &[]).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("model_not_allowed")), "{path}: {b}");
        // A caller nothing refuses is told about its source.
        send(&app, "PUT", &uri, MASTER, Some(json!({})), &[]).await;
        let (s, b) = send(&app, "POST", path, &secret, Some(body.clone()), &[]).await;
        assert!(s.is_client_error() && b["error"]["code"] != "model_not_allowed", "{path}: {s} {b}");
        // An end user that is blocked is refused first too.
        send(&app, "POST", "/v1/end-users/mallory/block", MASTER, None, &[]).await;
        let (s, b) = send(&app, "POST", path, &secret, Some(body), &[("x-litegen-end-user", "mallory")]).await;
        assert_eq!((s, b["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("end_user_blocked")), "{path}: {b}");
    }
    assert_eq!(db.management().unwrap().get_limits(EntityType::Key, &id).await.unwrap().unwrap().spend_usd, 0.0);
}

/// An end user is who the header says, whatever alphabet their name is
/// in. One with an accent was read as no end user at all: neither its block
/// nor its budget applied, and its files were nobody's.
#[tokio::test]
async fn an_end_user_is_known_by_its_name_in_any_alphabet() {
    let (app, db) = gateway().await;
    let (_, secret) = key(&app, "app", json!({})).await;
    let image = || Some(json!({ "model": "mock/image-gen", "prompt": "x" }));
    let as_user = |name: &str| {
        Request::post("/v1/images/generations")
            .header("authorization", format!("Bearer {secret}"))
            .header("content-type", "application/json")
            .header("x-litegen-end-user", axum::http::HeaderValue::from_bytes(name.as_bytes()).unwrap())
            .body(Body::from(image().unwrap().to_string()))
            .unwrap()
    };
    let answer = |req: Request<Body>| {
        let app = app.clone();
        async move {
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
        }
    };
    let (status, body) = answer(as_user("jos\u{e9}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (known, _) = db.management().unwrap().list_end_users(litegen::api::middleware::DEFAULT_ORG_ID, 1, 10).await.unwrap();
    assert_eq!(known.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["jos\u{e9}"]);

    let (status, body) = send(&app, "POST", "/v1/end-users/jos%C3%A9/block", MASTER, None, &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = answer(as_user("jos\u{e9}")).await;
    assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("end_user_blocked")), "{body}");
}

/// A header litegen can't use is refused, never left out or cut short
/// without a word.
#[tokio::test]
async fn an_end_user_or_tags_it_cannot_use_are_refused() {
    let (app, _db) = gateway().await;
    let (_, secret) = key(&app, "app", json!({})).await;
    let tag = "t".repeat(65);
    let many = (0..21).map(|i| format!("t{i}")).collect::<Vec<_>>().join(",");
    let refused: [(&str, &[u8], &str); 5] = [
        ("x-litegen-end-user", b"jos\xe9", "invalid_end_user"),
        ("x-litegen-end-user", &[b'a'; 257], "invalid_end_user"),
        ("x-litegen-tags", tag.as_bytes(), "invalid_tags"),
        ("x-litegen-tags", many.as_bytes(), "invalid_tags"),
        ("x-litegen-tags", b"caf\xe9", "invalid_tags"),
    ];
    for (header, value, code) in refused {
        for path in ["/v1/images/generations", "/v1/videos/generations", "/v1/models3d/generations"] {
            let model = match path {
                "/v1/images/generations" => "mock/image-gen",
                "/v1/videos/generations" => "mock/video-gen",
                _ => "mock/mesh-3d",
            };
            let req = Request::post(path)
                .header("authorization", format!("Bearer {secret}"))
                .header("content-type", "application/json")
                .header(header, axum::http::HeaderValue::from_bytes(value).unwrap())
                .body(Body::from(json!({ "model": model, "prompt": "x" }).to_string()))
                .unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some(code)), "{path} {header}: {body}");
        }
    }
    let (status, body) = send(&app, "POST", "/v1/end-users", MASTER, Some(json!({ "id": "a".repeat(257) })), &[]).await;
    assert_eq!(
        (status, body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (StatusCode::BAD_REQUEST, Some("param_too_long"), Some("id")),
        "{body}"
    );
}

/// `null` clears an end user's alias and metadata, as it does on the
/// other PATCH routes. It answered 200 and changed nothing.
#[tokio::test]
async fn null_clears_an_end_users_alias_and_metadata() {
    let (app, _db) = gateway().await;
    let made = json!({ "id": "cust-1", "alias": "Ada", "metadata": { "plan": "pro" } });
    assert_eq!(send(&app, "POST", "/v1/end-users", MASTER, Some(made), &[]).await.0, StatusCode::CREATED);
    let (status, body) = send(&app, "PATCH", "/v1/end-users/cust-1", MASTER, Some(json!({ "alias": null })), &[]).await;
    assert_eq!((status, &body["alias"], &body["metadata"]), (StatusCode::OK, &Value::Null, &json!({ "plan": "pro" })), "{body}");
    let (status, body) = send(&app, "PATCH", "/v1/end-users/cust-1", MASTER, Some(json!({ "metadata": null })), &[]).await;
    assert_eq!((status, &body["metadata"]), (StatusCode::OK, &Value::Null), "{body}");
    let (_, read) = send(&app, "GET", "/v1/end-users/cust-1", MASTER, None, &[]).await;
    assert_eq!((&read["alias"], &read["metadata"]), (&Value::Null, &Value::Null), "{read}");
}

/// "Budget exceeded", for a picture that costs $5 when $0 of $1 is spent, says neither: the refusal has what the request
/// needs, what is left, and whose budget it is.
#[tokio::test]
async fn a_refusal_for_money_says_what_is_needed_and_what_is_left() {
    let (app, _db) = gateway().await;
    let clip = || Some(json!({ "model": PAID, "prompt": "a wave" }));
    let (id, secret) = key(&app, "small", json!({ "token_quota": 0.75 })).await;
    let (s, b) = send(&app, "POST", "/v1/videos/generations", &secret, clip(), &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, b) = send(&app, "POST", "/v1/videos/generations", &secret, clip(), &[]).await;
    assert_eq!((s, &b["error"]["code"]), (StatusCode::PAYMENT_REQUIRED, &json!("quota_exceeded")));
    assert_eq!(b["error"]["message"], "this request needs $0.50, and the API key has $0.25 left of its quota of $0.75. A quota is for the key's whole life and doesn't start again: for so much a month, set a budget");
    send(&app, "PATCH", &format!("/v1/keys/{id}"), MASTER, Some(json!({ "token_quota": 0.5 })), &[]).await;
    let (_, b) = send(&app, "POST", "/v1/videos/generations", &secret, clip(), &[]).await;
    assert_eq!(
        b["error"]["message"],
        "the API key's quota of $0.50 is used up. A quota is for the key's whole life and doesn't start again: for so much a month, set a budget"
    );

    let (id, secret) = key(&app, "windowed", json!({ "limits": { "max_budget_usd": 0.75, "budget_duration": "1d" } })).await;
    let (s, b) = send(&app, "POST", "/v1/videos/generations", &secret, clip(), &[]).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, limits) = send(&app, "GET", &format!("/v1/keys/{id}/limits"), MASTER, None, &[]).await;
    let (s, b) = send(&app, "POST", "/v1/videos/generations", &secret, clip(), &[]).await;
    assert_eq!((s, &b["error"]["code"]), (StatusCode::PAYMENT_REQUIRED, &json!("budget_exceeded")));
    let again = chrono::DateTime::parse_from_rfc3339(limits["budget_reset_at"].as_str().unwrap()).unwrap().to_utc().format("%Y-%m-%d %H:%M UTC");
    assert_eq!(b["error"]["message"], format!("this request needs $0.50, and the API key's budget of $0.75 has $0.25 left. It starts again on {again}"));

    let org = litegen::api::middleware::DEFAULT_ORG_ID;
    let (_, secret) = key(&app, "of the organization", json!({})).await;
    send(&app, "PUT", &format!("/v1/orgs/{org}/limits"), MASTER, Some(json!({ "max_budget_usd": 0 })), &[]).await;
    let (_, b) = send(&app, "POST", "/v1/videos/generations", &secret, clip(), &[]).await;
    assert_eq!(b["error"]["message"], "the organization's budget of $0.00 is used up");
}

/// "What limits me here?" A key has a quota and a rate of its own, and its organization or application may allow some models
/// only. None of that is a row of limits, and the answer had no word of it.
#[tokio::test]
async fn a_key_reads_everything_that_limits_it() {
    use litegen::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
    let (app, _db) = gateway().await;
    let mine = async |secret: &str| send(&app, "GET", "/v1/limits/me", secret, None, &[]).await.1;
    let (_, free) = key(&app, "free", json!({})).await;
    let nothing = mine(&free).await;
    assert_eq!((&nothing["total"], &nothing["models_restricted_by"]), (&json!(0), &json!([])), "{nothing}");
    assert_eq!(nothing["key"], json!({ "token_quota": null, "tokens_used": 0.0, "rpm_limit": null }), "{nothing}");

    let (id, held) = key(&app, "held", json!({ "token_quota": 6, "rpm_limit": 30 })).await;
    assert_eq!(send(&app, "POST", "/v1/videos/generations", &held, Some(json!({ "model": PAID, "prompt": "a wave" })), &[]).await.0, StatusCode::OK);
    assert_eq!(send(&app, "PUT", &format!("/v1/keys/{id}/limits"), MASTER, Some(json!({ "max_budget_usd": 5 })), &[]).await.0, StatusCode::OK);
    let some = json!({ "mode": "select", "models": ["mock/image-gen", PAID] });
    for (whose, by) in [(format!("/v1/apps/{DEFAULT_APP_ID}"), json!(["app"])), (format!("/v1/orgs/{DEFAULT_ORG_ID}"), json!(["org", "app"]))] {
        let (s, set) = send(&app, "PUT", &format!("{whose}/allowed-models"), MASTER, Some(some.clone()), &[]).await;
        assert_eq!(s, StatusCode::OK, "{set}");
        let told = mine(&held).await;
        assert_eq!(told["models_restricted_by"], by, "{told}");
        assert_eq!(told["key"], json!({ "token_quota": 6.0, "tokens_used": 0.5, "rpm_limit": 30 }), "{told}");
        assert_eq!((&told["total"], &told["data"][0]["max_budget_usd"]), (&json!(1), &json!(5.0)), "the rows are beside it: {told}");
    }
    // The master key is no key with a quota, and a list of limits is not about its reader.
    assert!(mine(MASTER).await.get("key").is_none());
    let (_, list) = send(&app, "GET", "/v1/limits", MASTER, None, &[]).await;
    assert!(list.get("key").is_none() && list.get("models_restricted_by").is_none(), "{list}");
}
