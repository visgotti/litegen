//! A write whose answer is lost: the wire to the database is cut right after the server has done it. Nobody knows then whether it
//! stands, so it is asked for again before anything is undone. And one that finds nobody there, which is undone no more. These run
//! against a real Postgres.

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::super::*;
use super::tenant_scoping_tests::build_state;
use crate::config::{AppConfig, Mode};
use crate::db::door::Door;
use crate::db::prelude::*;
use crate::db::{PostgresDatabase, PostgresSettings, StatementLimits};
use crate::types::{Generation, GenerationStatus};

/// litegen with the mock vendor, its Postgres behind a door, and a key with a quota of $100.
struct Behind {
    app: axum::Router,
    db: Arc<PostgresDatabase>,
    door: Door,
    key: uuid::Uuid,
    secret: String,
}

impl Behind {
    /// `None` without a Postgres, for `test`.
    async fn a_door(test: &str) -> Option<Self> {
        use sha2::Digest;
        let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
            eprintln!("skipping {test}: set LITEGEN_PG_TEST_URL");
            return None;
        };
        let door = Door::before(&url).await;
        // Nobody waits here for as long as they would.
        let limits = StatementLimits { connection: Duration::from_millis(500), ..StatementLimits::DEFAULT };
        let db = Arc::new(PostgresDatabase::connect_with(&door.url, limits, PostgresSettings::default()).await.expect("connect + migrate through the door"));
        let state = build_state(db.clone(), Mode::SingleTenant, Some("a-master-key-of-the-tests".into())).await;
        let mut config = AppConfig::default();
        config.providers.insert("mock".into(), serde_json::from_value(json!({ "enabled": true })).unwrap());
        state.router.registry.init_from_config(&config).await;
        let secret = format!("lg-{}", Uuid::new_v4().simple());
        let hash = hex::encode(sha2::Sha256::digest(secret.as_bytes()));
        let key = db.create_api_key(test, &hash, "lg-", Some(100.0), None, "generate,read", None).await.unwrap().id;
        Some(Self { app: crate::api::create_router(state), db, door, key, secret })
    }

    async fn ask(&self, method: &str, uri: &str, body: Option<Value>, headers: &[(&str, &str)]) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {}", self.secret));
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let req = match body {
            Some(body) => req.header("content-type", "application/json").body(Body::from(body.to_string())),
            None => req.body(Body::empty()),
        };
        let answer = self.app.clone().oneshot(req.unwrap()).await.unwrap();
        let status = answer.status();
        let said = axum::body::to_bytes(answer.into_body(), 64 << 20).await.unwrap();
        (status, serde_json::from_slice(&said).unwrap_or(Value::Null))
    }

    /// The row of `id`, once it is there.
    async fn row(&self, id: &Value) -> Generation {
        for _ in 0..100 {
            // Whoever asks while nobody is known to be there is told so.
            if let Ok(Some(row)) = self.db.get_generation(id.as_str().expect("an id")).await {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{id} has no row");
    }

    /// What the key was charged.
    async fn charged(&self) -> f64 {
        self.db.get_api_key(&self.key).await.unwrap().unwrap().tokens_used
    }

    /// How often `id` is in the log, and at what.
    async fn logged(&self, id: &Value) -> Vec<(String, f64)> {
        sqlx::query_as("SELECT status, cost_usd FROM request_logs WHERE id = $1").bind(id.as_str()).fetch_all(self.db.pool()).await.unwrap()
    }
}

/// The picture was taken for one without a row, and its file deleted. But the row stood, with a link that led nowhere.
#[tokio::test]
async fn a_picture_whose_rows_answer_is_lost_is_there_against_postgres() {
    let Some(litegen) = Behind::a_door("a_picture_whose_rows_answer_is_lost_is_there_against_postgres").await else { return };
    litegen.door.lose_the_answer("INSERT INTO generations", "");
    let (status, answer) =
        litegen.ask("POST", "/v1/images/generations", Some(json!({ "model": "mock/priced-image", "prompt": "a fox", "response_format": "url" })), &[]).await;
    assert_eq!((status, litegen.door.has_lost_it()), (StatusCode::OK, true), "{answer}");
    let row = litegen.row(&answer["id"]).await;
    assert_eq!(row.status, GenerationStatus::Completed);
    let (file, said) = litegen.ask("GET", &format!("/v1/generations/{}/assets/0", row.id), None, &[]).await;
    assert_eq!(file, StatusCode::OK, "the file that its row names: {said}");
    let shown = &answer["data"][0];
    assert!(shown["url"].is_string(), "the link it asked for: {shown}");
    assert_eq!((litegen.logged(&answer["id"]).await, litegen.charged().await), (vec![("completed".to_string(), 0.1)], 0.1));
}

/// The connection breaks as litegen looks up where the application keeps its files, before the vendor is asked. It is asked for again once
/// the picture is made.
#[tokio::test]
async fn a_picture_is_kept_though_its_applications_settings_are_read_at_the_second_try_against_postgres() {
    let Some(litegen) = Behind::a_door("a_picture_is_kept_though_its_applications_settings_are_read_at_the_second_try_against_postgres").await else { return };
    litegen.door.lose_the_answer("FROM app_storage_credentials", "");
    let (status, answer) =
        litegen.ask("POST", "/v1/images/generations", Some(json!({ "model": "mock/priced-image", "prompt": "a fox", "response_format": "url" })), &[]).await;
    assert_eq!((status, litegen.door.has_lost_it()), (StatusCode::OK, true), "{answer}");
    assert!(answer["data"][0]["url"].is_string(), "the link it asked for: {}", answer["data"][0]);
    let row = litegen.row(&answer["id"]).await;
    let (file, said) = litegen.ask("GET", &format!("/v1/generations/{}/assets/0", row.id), None, &[]).await;
    assert_eq!(file, StatusCode::OK, "{said}");
}

/// The vendor had the job and its row stood. The caller was told that it couldn't be written, the vendor to stop, and nobody was
/// charged: the job was then followed all the same, and given back when it failed.
#[tokio::test]
async fn a_clip_whose_commits_answer_is_lost_is_its_callers_against_postgres() {
    let Some(litegen) = Behind::a_door("a_clip_whose_commits_answer_is_lost_is_its_callers_against_postgres").await else { return };
    litegen.door.lose_the_answer("INSERT INTO generations", "COMMIT");
    let (status, answer) = litegen.ask("POST", "/v1/videos/generations", Some(json!({ "model": "mock/held-video", "prompt": "a fox runs" })), &[]).await;
    assert_eq!((status, litegen.door.has_lost_it()), (StatusCode::OK, true), "{answer}");
    let id = answer["id"].as_str().unwrap();
    let (status, now) = litegen.ask("GET", &format!("/v1/videos/{id}"), None, &[]).await;
    assert_eq!((status, now["status"].as_str()), (StatusCode::OK, Some("processing")), "its vendor goes on with it: {now}");
    assert_eq!((litegen.logged(&answer["id"]).await, litegen.charged().await), (vec![("pending".to_string(), 0.25)], 0.25));
}

/// A request of an application that was deleted meanwhile has no row, only its part in the sums, where nobody can tell it from the others:
/// asked for again it was counted twice.
#[tokio::test]
async fn a_deleted_applications_request_is_added_up_once_though_the_answer_is_lost_against_postgres() {
    let Some(litegen) = Behind::a_door("a_deleted_applications_request_is_added_up_once_though_the_answer_is_lost_against_postgres").await else { return };
    let model = format!("mock/{}", Uuid::new_v4().simple());
    let id = format!("litegen-img-{}", Uuid::new_v4());
    let request = crate::db::LoggedRequest {
        id: &id,
        model: &model,
        provider: "mock",
        status: "completed",
        media_type: "image",
        cost_usd: 0.053,
        org_id: Some(crate::api::middleware::DEFAULT_ORG_ID),
        app_id: Some("an-application-that-is-gone"),
        ..Default::default()
    };
    litegen.door.lose_the_answer("INSERT INTO request_log_sums", "");
    crate::db::until_it_stands(Duration::ZERO, |_| {}, |_| {}, || litegen.db.log(&request)).await.unwrap();
    assert!(litegen.door.has_lost_it());
    let (requests, usd): (i64, f64) = sqlx::query_as("SELECT SUM(requests)::BIGINT, SUM(cost_usd) FROM request_log_sums WHERE model = $1")
        .bind(&model)
        .fetch_one(litegen.db.pool())
        .await
        .unwrap();
    assert_eq!((requests, usd), (1, 0.053));
}

/// Its row was written and the answer lost, and then its application was deleted, which put the row into the sums. The next try found no
/// application, and put it there once more. A job's too, which is logged as one that failed when it can't be recorded.
#[tokio::test]
async fn a_request_whose_application_goes_between_two_tries_is_added_up_once_against_postgres() {
    use crate::db::{DatabaseStore, JobStart, LoggedRequest, NewJob};
    let Some(litegen) = Behind::a_door("a_request_whose_application_goes_between_two_tries_is_added_up_once_against_postgres").await else { return };
    let (org, now) = (crate::api::middleware::DEFAULT_ORG_ID, chrono::Utc::now());
    for what in ["a picture", "a clip"] {
        let named = |what: &str| format!("{what}-{}", Uuid::new_v4().simple());
        let (app, model, id) = (named("app"), named("mock/m"), named("litegen"));
        let goes = crate::types::Application {
            id: app.clone(),
            org_id: org.into(),
            name: app.clone(),
            slug: app.clone(),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        litegen.db.create_application(&goes).await.unwrap();
        let request = LoggedRequest {
            id: &id,
            model: &model,
            provider: "mock",
            status: "completed",
            media_type: "image",
            cost_usd: 0.053,
            org_id: Some(org),
            app_id: Some(&app),
            ..Default::default()
        };
        let (nobody, nothing) = (crate::management::types::Attribution::default(), json!({}));
        let job = NewJob {
            id: &id,
            attributed: &nobody,
            model: &model,
            provider: "mock",
            media_type: "video",
            provider_job_id: Some("j"),
            cost_usd: 0.25,
            org_id: Some(org),
            app_id: Some(&app),
            metadata: &nothing,
            start: JobStart::Submitted { latency_ms: 1, metadata: None },
        };
        let first = if what == "a picture" {
            litegen.door.lose_the_answer("INSERT INTO request_logs", "");
            litegen.db.log(&request).await
        } else {
            litegen.door.lose_the_answer("INSERT INTO generations", "COMMIT");
            litegen.db.record_job(&job).await
        };
        assert!(first.is_err() && litegen.door.has_lost_it(), "{what}: {first:?}");
        assert!(litegen.db.delete_application(&app).await.unwrap().is_some(), "{what}");
        // Each as whoever has to have it written asks for it again.
        if what == "a clip" {
            litegen.db.record_job(&job).await.expect_err("its application is gone");
        }
        let (status, cost_usd) = if what == "a picture" { ("completed", 0.053) } else { ("failed", 0.0) };
        for _ in 0..2 {
            litegen.db.log(&LoggedRequest { status, cost_usd, ..request }).await.unwrap();
        }
        let (requests, usd): (i64, f64) = sqlx::query_as("SELECT SUM(requests)::BIGINT, SUM(cost_usd) FROM request_log_sums WHERE model = $1")
            .bind(&model)
            .fetch_one(litegen.db.pool())
            .await
            .unwrap();
        assert_eq!((requests, usd), (1, cost_usd), "{what}");
    }
}

/// The job was cancelled and given back. Its caller was told that nobody knows, and its vendor was told nothing.
#[tokio::test]
async fn a_cancel_whose_answer_is_lost_is_told_to_the_vendor_against_postgres() {
    let Some(litegen) = Behind::a_door("a_cancel_whose_answer_is_lost_is_told_to_the_vendor_against_postgres").await else { return };
    let (status, answer) = litegen.ask("POST", "/v1/videos/generations", Some(json!({ "model": "mock/held-video", "prompt": "a fox runs" })), &[]).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    litegen.door.lose_the_answer("UPDATE generations SET status", "COMMIT");
    let (status, cancelled) =
        litegen.ask("PATCH", &format!("/v1/generations/{}", answer["id"].as_str().unwrap()), Some(json!({ "status": "cancelled" })), &[]).await;
    assert_eq!((status, litegen.door.has_lost_it()), (StatusCode::OK, true), "{cancelled}");
    assert_eq!((cancelled["status"].as_str(), cancelled["vendor_cancelled"].as_bool()), (Some("cancelled"), Some(true)), "{cancelled}");
    assert_eq!((litegen.logged(&answer["id"]).await, litegen.charged().await), (vec![("cancelled".to_string(), 0.0)], 0.0));
}

/// A key's record that was made and whose answer was lost belonged to a request that never ran. Whoever sent it again was told for
/// two minutes that it still runs.
#[tokio::test]
async fn an_idempotency_key_whose_records_answer_is_lost_is_free_again_against_postgres() {
    let Some(litegen) = Behind::a_door("an_idempotency_key_whose_records_answer_is_lost_is_free_again_against_postgres").await else { return };
    let key = Uuid::new_v4().to_string();
    let send = async || {
        litegen.ask("POST", "/v1/images/generations", Some(json!({ "model": "mock/priced-image", "prompt": "a fox" })), &[("idempotency-key", &key)]).await
    };
    litegen.door.lose_the_answer("INSERT INTO idempotency_keys", "");
    let (status, first) = send().await;
    assert_eq!(
        (status, first["error"]["code"].as_str(), litegen.door.has_lost_it()),
        (StatusCode::SERVICE_UNAVAILABLE, Some("idempotency_unavailable"), true),
        "{first}"
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let (status, second) = send().await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(litegen.charged().await, 0.1, "one picture");
}

/// A picture that was made when its row finds nobody there is kept all the same. Its key is answered with it as soon as both can be
/// written, to the letter as it was at first.
#[tokio::test]
async fn a_picture_made_while_nobody_is_there_is_kept_with_its_key_against_postgres() {
    let Some(litegen) = Behind::a_door("a_picture_made_while_nobody_is_there_is_kept_with_its_key_against_postgres").await else { return };
    let key = Uuid::new_v4().to_string();
    let send = async || {
        litegen
            .ask(
                "POST",
                "/v1/images/generations",
                Some(json!({ "model": "mock/priced-image", "prompt": "a fox", "response_format": "url" })),
                &[("idempotency-key", &key)],
            )
            .await
    };
    litegen.door.shut_at("INSERT INTO generations");
    let (status, first) = send().await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let shown = &first["data"][0];
    assert!(shown["url"].is_string() && shown["b64_json"].is_string(), "its link, and the picture while that leads nowhere: {shown}");
    litegen.door.is_shut(false);
    let row = litegen.row(&first["id"]).await;
    let (file, said) = litegen.ask("GET", &format!("/v1/generations/{}/assets/0", row.id), None, &[]).await;
    assert_eq!((row.status, file), (GenerationStatus::Completed, StatusCode::OK), "{said}");
    let mut again = send().await;
    for _ in 0..100 {
        if again.0 != StatusCode::CONFLICT {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        again = send().await;
    }
    assert_eq!(again, (StatusCode::OK, first.clone()), "the same picture");
    assert_eq!((litegen.logged(&first["id"]).await, litegen.charged().await), (vec![("completed".to_string(), 0.1)], 0.1));
}

/// A job that can't be recorded for longer than its caller waits: the caller is told which generation will have it, and not to send
/// it again. Its vendor goes on, and the row and the charge follow.
#[tokio::test]
async fn a_job_that_cannot_be_recorded_in_time_is_recorded_later_against_postgres() {
    let Some(litegen) = Behind::a_door("a_job_that_cannot_be_recorded_in_time_is_recorded_later_against_postgres").await else { return };
    litegen.door.shut_at("INSERT INTO generations");
    let (status, answer) = litegen.ask("POST", "/v1/videos/generations", Some(json!({ "model": "mock/held-video", "prompt": "a fox runs" })), &[]).await;
    let error = &answer["error"];
    assert_eq!(
        (status, error["code"].as_str(), error["status"].as_str()),
        (StatusCode::INTERNAL_SERVER_ERROR, Some("generation_record_failed"), Some("processing")),
        "{answer}"
    );
    assert_eq!((error["retryable"].as_bool(), error["vendor_job_id"].is_string()), (Some(false), true), "{answer}");
    litegen.door.is_shut(false);
    let row = litegen.row(&error["generation_id"]).await;
    let (status, now) = litegen.ask("GET", &format!("/v1/videos/{}", row.id), None, &[]).await;
    assert_eq!((status, now["status"].as_str()), (StatusCode::OK, Some("processing")), "its vendor goes on with it: {now}");
    for _ in 0..100 {
        if litegen.charged().await > 0.0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!((litegen.logged(&error["generation_id"]).await, litegen.charged().await), (vec![("pending".to_string(), 0.25)], 0.25));
}

/// An app that is signed in trades its refresh token for new ones. That was done and its answer lost: the app was told to try again,
/// and when it did, with the only token it has, it was taken for somebody who had stolen it, and its sign-in ended.
#[tokio::test]
async fn an_app_whose_new_tokens_are_lost_stays_signed_in_against_postgres() {
    use crate::db::DatabaseStore;
    use crate::mcp::oauth::store::{Grant, OAuthClient, Registration, TokenKind, TokenRow};
    use crate::types::{Role, User};
    let Some(litegen) = Behind::a_door("an_app_whose_new_tokens_are_lost_stays_signed_in_against_postgres").await else { return };
    let (now, org) = (chrono::Utc::now(), crate::api::middleware::DEFAULT_ORG_ID);
    let named = |what: &str| format!("{what}-{}", Uuid::new_v4().simple());
    let ann = User {
        id: named("ann"),
        email: format!("{}@example.com", named("ann")),
        password_hash: None,
        role: Role::Member,
        oauth_github_id: None,
        oauth_google_id: None,
        created_at: now,
        updated_at: now,
        last_login_at: None,
        is_active: true,
        sign_in_epoch: 0,
    };
    litegen.db.create_user(&ann).await.unwrap();
    litegen.db.add_org_member(org, &ann.id, Role::Admin).await.unwrap();
    let store = litegen.db.mcp_oauth().expect("Postgres keeps apps' sign-ins");
    let app = OAuthClient {
        client_id: named("lgc"),
        registration: Registration::Dcr,
        client_name: "An app".into(),
        redirect_uris: vec!["http://127.0.0.1/callback".into()],
        logo_uri: None,
        client_uri: None,
        metadata: json!({}),
        created_at: now,
        refreshed_at: now,
        last_used_at: None,
    };
    store.upsert_client(&app).await.unwrap();
    let grant = Grant {
        id: named("grant"),
        client_id: app.client_id.clone(),
        user_id: ann.id.clone(),
        org_id: org.into(),
        app_id: None,
        surface: crate::mcp::Surface::Ai,
        scopes: vec!["ai:read".into()],
        created_at: now,
        last_used_at: None,
        revoked_at: None,
        sign_in_epoch: 0,
    };
    store.insert_grant(&grant).await.unwrap();
    let refresh = named("lgr");
    let row = TokenRow {
        token_hash: crate::util::content::sha256_hex(refresh.as_bytes()),
        grant_id: grant.id.clone(),
        kind: TokenKind::Refresh,
        created_at: now,
        expires_at: now + chrono::Duration::hours(1),
        rotated_at: None,
        revoked_at: None,
    };
    store.insert_token(&row).await.unwrap();
    let trade = async |token: &str| {
        let form = format!("grant_type=refresh_token&refresh_token={token}&client_id={}", app.client_id);
        let req = Request::post("/oauth/token").header("content-type", "application/x-www-form-urlencoded").body(Body::from(form)).unwrap();
        let answer = litegen.app.clone().oneshot(req).await.unwrap();
        let status = answer.status();
        let said = axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice::<Value>(&said).unwrap_or_default())
    };
    litegen.door.lose_the_answer("UPDATE mcp_oauth_tokens SET rotated_at", "COMMIT");
    let (status, first) = trade(&refresh).await;
    assert_eq!((status, litegen.door.has_lost_it()), (StatusCode::OK, true), "{first}");
    let (status, second) = trade(first["refresh_token"].as_str().expect("a new one")).await;
    assert_eq!(status, StatusCode::OK, "the one that it was given: {second}");
    assert!(store.get_grant(&grant.id).await.unwrap().unwrap().revoked_at.is_none());
}

/// Where an app's pictures go is asked before its vendor is. That question found its connection gone, and the picture, made and paid
/// for, was kept nowhere.
#[tokio::test]
async fn a_picture_whose_place_could_not_be_told_at_first_is_kept_against_postgres() {
    let Some(litegen) = Behind::a_door("a_picture_whose_place_could_not_be_told_at_first_is_kept_against_postgres").await else { return };
    litegen.door.lose_the_answer("app_storage_credentials", "");
    let (status, answer) =
        litegen.ask("POST", "/v1/images/generations", Some(json!({ "model": "mock/priced-image", "prompt": "a fox", "response_format": "url" })), &[]).await;
    assert_eq!((status, litegen.door.has_lost_it()), (StatusCode::OK, true), "{answer}");
    let (file, said) = litegen.ask("GET", &format!("/v1/generations/{}/assets/0", answer["id"].as_str().unwrap()), None, &[]).await;
    assert_eq!(file, StatusCode::OK, "{said}");
}
