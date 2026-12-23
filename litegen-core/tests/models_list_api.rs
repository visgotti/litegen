//! `GET /v1/models` lists the models the caller may use (the org's pool and
//! the app's model access). `?all=true` lists every model the gateway serves:
//! the dashboard's Providers page edits the org's pool from it, and couldn't
//! re-enable a model the pool left out. Generations still enforce the pool.

mod harness;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use litegen::config::Mode;
use litegen::db::sqlite::SqliteDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

const MASTER_KEY: &str = "test-master-key";
const PASSWORD: &str = "a-long-test-password-1";

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

async fn send(app: &Router, method: &str, path: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Reply {
    let mut req = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = match body {
        Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 10 * 1024 * 1024).await.unwrap();
    Reply { status, headers, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) }
}

/// The owner's signed-in session: its cookie and CSRF token.
struct Session {
    cookie: String,
    csrf: String,
}

impl Session {
    async fn call(&self, app: &Router, method: &str, path: &str, body: Option<Value>) -> Reply {
        send(app, method, path, body, &[("cookie", &self.cookie), ("x-csrf-token", &self.csrf)]).await
    }
}

async fn app_and_owner() -> (Router, Session, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let app = harness::app_over_with(db, dir.path(), |_| {}, Some(MASTER_KEY), Mode::SingleTenant).await;
    let signup = send(&app, "POST", "/v1/auth/signup", Some(json!({ "email": "owner@example.com", "password": PASSWORD })), &[]).await;
    assert_eq!(signup.status, StatusCode::OK, "signup: {:?}", signup.body);
    let cookie = signup
        .headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|s| s.split(';').next())
        .find(|kv| kv.starts_with("litegen_session="))
        .expect("litegen_session cookie")
        .to_string();
    let csrf = send(&app, "GET", "/v1/auth/csrf", None, &[("cookie", &cookie)]).await;
    let csrf = csrf.body["csrf_token"].as_str().expect("csrf token").to_string();
    (app, Session { cookie, csrf }, dir)
}

fn ids(r: &Reply) -> Vec<String> {
    r.body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("a model list: {:?}", r.body))
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn all_lists_the_models_outside_the_org_pool_and_generations_still_refuse_them() {
    let (app, owner, _dir) = app_and_owner().await;
    let orgs = owner.call(&app, "GET", "/v1/orgs", None).await;
    let org = orgs.body[0]["id"].as_str().expect("the owner's org").to_string();
    let put = owner
        .call(&app, "PUT", &format!("/v1/orgs/{org}/allowed-models"), Some(json!({ "models": ["mock/image-gen"] })))
        .await;
    assert_eq!(put.status, StatusCode::OK, "{:?}", put.body);

    let pooled = owner.call(&app, "GET", "/v1/models", None).await;
    assert_eq!(ids(&pooled), vec!["mock/image-gen".to_string()], "the pool narrows the default list");

    let all = ids(&owner.call(&app, "GET", "/v1/models?all=true", None).await);
    assert!(all.contains(&"mock/image-gen".to_string()) && all.contains(&"mock/video-gen".to_string()), "{all:?}");

    let videos = owner.call(&app, "GET", "/v1/models?all=true&media_type=video", None).await;
    assert!(ids(&videos).contains(&"mock/video-gen".to_string()), "{:?}", videos.body);
    assert!(
        videos.body["data"].as_array().unwrap().iter().all(|m| m["media_type"] == "video"),
        "media_type still narrows: {:?}",
        videos.body
    );

    let key = owner.call(&app, "POST", "/v1/keys", Some(json!({ "name": "gen", "scopes": "generate" }))).await;
    assert_eq!(key.status, StatusCode::CREATED, "{:?}", key.body);
    let key = key.body["key"].as_str().unwrap().to_string();
    let refused = send(
        &app,
        "POST",
        "/v1/videos/generations",
        Some(json!({ "model": "mock/video-gen", "prompt": "a lighthouse" })),
        &[("authorization", &format!("Bearer {key}"))],
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:?}", refused.body);
    assert_eq!(refused.body["error"]["code"], "model_not_allowed", "{:?}", refused.body);
}

/// A key made with the master key; its id and secret.
async fn made_key(app: &Router, name: &str) -> (String, String) {
    let master = format!("Bearer {MASTER_KEY}");
    let r = send(app, "POST", "/v1/keys", Some(json!({ "name": name, "scopes": "generate" })), &[("authorization", &master)]).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    (r.body["id"].as_str().unwrap().to_string(), r.body["key"].as_str().unwrap().to_string())
}

/// Set `path`'s model allowlist with the master key.
async fn allow_only(app: &Router, path: &str, models: Value) {
    let master = format!("Bearer {MASTER_KEY}");
    let r = send(app, "PUT", path, Some(json!({ "allowed_models": models })), &[("authorization", &master)]).await;
    assert_eq!(r.status, StatusCode::OK, "{path}: {:?}", r.body);
}

async fn listed(app: &Router, key: &str, query: &str) -> Vec<String> {
    ids(&send(app, "GET", &format!("/v1/models{query}"), None, &[("authorization", &format!("Bearer {key}"))]).await)
}

/// A generation refuses a model outside any allowlist the caller's limits
/// set, so the listing leaves it out: the key's own, its org's and its app's
/// all narrow it, and `all=true` still lists the rest.
#[tokio::test]
async fn the_listing_keeps_to_every_allowlist_the_callers_limits_set() {
    let (app, _owner, _dir) = app_and_owner().await;
    let (id, key) = made_key(&app, "limited").await;
    let (_, other) = made_key(&app, "unlimited").await;
    let org = litegen::api::middleware::DEFAULT_ORG_ID;
    let app_id = litegen::api::middleware::DEFAULT_APP_ID;

    allow_only(&app, &format!("/v1/keys/{id}/limits"), json!(["mock/image-gen", "mock/video-gen", "mock/mesh-3d"])).await;
    assert_eq!(listed(&app, &key, "").await, ["mock/image-gen", "mock/mesh-3d", "mock/video-gen"], "the key's allowlist");
    assert!(listed(&app, &other, "").await.len() > 3, "another key's listing is its own");

    allow_only(&app, &format!("/v1/orgs/{org}/limits"), json!(["mock/image-gen", "mock/mesh-3d", "mock/svg-image"])).await;
    assert_eq!(listed(&app, &key, "").await, ["mock/image-gen", "mock/mesh-3d"], "and the org's");
    assert_eq!(listed(&app, &other, "").await, ["mock/image-gen", "mock/mesh-3d", "mock/svg-image"], "which narrows every key of the org");

    allow_only(&app, &format!("/v1/apps/{app_id}/limits"), json!(["mock/image-gen"])).await;
    assert_eq!(listed(&app, &key, "").await, ["mock/image-gen"], "and the app's");
    assert!(listed(&app, &key, "?all=true").await.contains(&"mock/video-gen".to_string()), "all=true lists every model");

    // What the listing left out is what a generation refuses.
    let refused = send(
        &app,
        "POST",
        "/v1/images/generations",
        Some(json!({ "model": "mock/svg-image", "prompt": "a lighthouse" })),
        &[("authorization", &format!("Bearer {key}"))],
    )
    .await;
    assert_eq!((refused.status, refused.body["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("model_not_allowed")), "{:?}", refused.body);
}

/// The limits of the person behind a call count too: a session's own, and
/// those of the person who made a key.
#[tokio::test]
async fn the_listing_keeps_to_the_members_allowlist() {
    let (app, owner, _dir) = app_and_owner().await;
    let me = owner.call(&app, "GET", "/v1/auth/me", None).await;
    let user = me.body["user"]["id"].as_str().or(me.body["id"].as_str()).unwrap_or_else(|| panic!("my id: {:?}", me.body)).to_string();
    let org = litegen::api::middleware::DEFAULT_ORG_ID;
    let key = owner.call(&app, "POST", "/v1/keys", Some(json!({ "name": "mine", "scopes": "generate" }))).await;
    let key = key.body["key"].as_str().unwrap_or_else(|| panic!("a key: {:?}", key.body)).to_string();

    allow_only(&app, &format!("/v1/orgs/{org}/members/{user}/limits"), json!(["mock/image-gen"])).await;
    assert_eq!(ids(&owner.call(&app, "GET", "/v1/models", None).await), ["mock/image-gen"], "their session");
    assert_eq!(listed(&app, &key, "").await, ["mock/image-gen"], "a key they made");
}

/// `available=true` keeps the models a generation would reach a vendor for:
/// here only the mock provider is set up.
#[tokio::test]
async fn available_lists_only_models_whose_provider_is_set_up() {
    let (app, _owner, _dir) = app_and_owner().await;
    let (_, key) = made_key(&app, "agent").await;

    let everything = listed(&app, &key, "").await;
    assert!(everything.iter().any(|m| m.starts_with("openai/")), "the default lists models with no provider too: {everything:?}");
    let usable = listed(&app, &key, "?available=true").await;
    assert!(usable.contains(&"mock/image-gen".to_string()), "{usable:?}");
    assert!(usable.iter().all(|m| m.starts_with("mock/")), "{usable:?}");
    assert_eq!(listed(&app, &key, "?available=false").await, everything, "false filters nothing");

    let images = listed(&app, &key, "?available=true&media_type=image").await;
    assert!(images.contains(&"mock/image-gen".to_string()) && !images.contains(&"mock/video-gen".to_string()), "{images:?}");
    assert_eq!(listed(&app, &key, "?all=true&available=true").await, usable, "all=true widens access, not availability");
}

/// A medium litegen doesn't know is refused, not answered with an empty list
/// that reads as "no such models".
#[tokio::test]
async fn an_unknown_media_type_is_refused() {
    let (app, _owner, _dir) = app_and_owner().await;
    let (_, key) = made_key(&app, "agent").await;
    let bearer = format!("Bearer {key}");
    for wrong in ["images", "3d", "Image"] {
        let r = send(&app, "GET", &format!("/v1/models?media_type={wrong}"), None, &[("authorization", &bearer)]).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_media_type")), "{wrong}: {:?}", r.body);
        assert!(r.body["error"]["message"].as_str().unwrap().contains("model3d"), "{:?}", r.body);
    }
    assert_eq!(listed(&app, &key, "?media_type=").await, listed(&app, &key, "").await, "blank filters nothing");
}

/// One vendor's models: a hub such as fal has hundreds, among hundreds more.
#[tokio::test]
async fn a_provider_lists_only_its_own_models() {
    let (app, _owner, _dir) = app_and_owner().await;
    let (_, key) = made_key(&app, "agent").await;
    let everything = listed(&app, &key, "").await;
    let of = |provider: &str| everything.iter().filter(|m| m.starts_with(&format!("{provider}/"))).cloned().collect::<Vec<_>>();
    assert!(of("fal").len() > 200, "{}", of("fal").len());
    assert_eq!(listed(&app, &key, "?provider=fal").await, of("fal"));
    let images = listed(&app, &key, "?provider=openai&media_type=image").await;
    assert!(!images.is_empty() && images.iter().all(|m| m.starts_with("openai/")), "{images:?}");
    assert_eq!(listed(&app, &key, "?provider=").await, everything, "blank filters nothing");

    let bearer = format!("Bearer {key}");
    let r = send(&app, "GET", "/v1/models?provider=stability", None, &[("authorization", &bearer)]).await;
    assert_eq!((r.status, r.body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("unknown_provider")), "{:?}", r.body);
    assert!(r.body["error"]["message"].as_str().unwrap().contains("bfl"), "it names the ones there are: {:?}", r.body);
}

#[tokio::test]
async fn a_retired_model_answers_410_naming_its_replacement() {
    let (app, _owner, _dir) = app_and_owner().await;
    let master = [("authorization", "Bearer test-master-key")];
    let row = json!({
        "id": "mock/e2e-retired",
        "provider": "mock",
        "media_type": "image",
        "display_name": "Retired mock",
        "pricing": { "base_cost_usd": 0.01 },
        "capabilities": { "text_to_image": true },
        "prompt": { "required": true, "max_length": 100 },
        "deprecated_at": "2020-01-01",
        "retires_at": "2020-06-01",
        "replaced_by": "mock/image-gen"
    });
    let created = send(&app, "POST", "/v1/admin/models", Some(row), &master).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);

    let r = send(&app, "POST", "/v1/images/generations", Some(json!({ "model": "mock/e2e-retired", "prompt": "a lighthouse" })), &master).await;
    assert_eq!(r.status, StatusCode::GONE, "{:?}", r.body);
    assert_eq!(r.body["error"]["code"], "model_retired", "{:?}", r.body);
    assert_eq!(r.body["error"]["replaced_by"], "mock/image-gen", "{:?}", r.body);
    assert!(r.body["error"]["message"].as_str().unwrap().contains("mock/image-gen"), "{:?}", r.body);

    let unknown = send(&app, "POST", "/v1/images/generations", Some(json!({ "model": "mock/never-was", "prompt": "a lighthouse" })), &master).await;
    assert_eq!((unknown.status, unknown.body["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("model_not_found")), "{:?}", unknown.body);

    let schema = send(&app, "GET", "/v1/models/mock/e2e-retired", None, &master).await;
    assert_eq!(schema.status, StatusCode::GONE, "{:?}", schema.body);
    assert_eq!(schema.body["error"]["replaced_by"], "mock/image-gen", "{:?}", schema.body);
}

/// N2: every listed model says how large a request to it may be, and that is
/// the limit the server holds a body to: a quote body of exactly that many
/// bytes is read, one byte more is 413 `body_too_large`. The playground sizes
/// its uploads from it instead of a copied 25 MiB.
#[tokio::test]
async fn the_listing_serves_the_largest_request_body_the_server_reads() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let list = send(&app, "GET", "/v1/models", None, &[]).await;
    assert_eq!(list.status, StatusCode::OK, "{:?}", list.body);
    let models = list.body["data"].as_array().unwrap();
    let max = models[0]["capabilities"]["max_request_bytes"]
        .as_u64()
        .unwrap_or_else(|| panic!("served on every model: {}", models[0]["capabilities"]));
    for m in models {
        assert_eq!(m["capabilities"]["max_request_bytes"].as_u64(), Some(max), "{}", m["id"]);
    }
    // A JSON body padded with whitespace to exactly `len` bytes.
    let body_of = |len: usize| {
        let mut b = br#"{"model":"mock/image-gen","prompt":"a red fox""#.to_vec();
        b.resize(len - 1, b' ');
        b.push(b'}');
        b
    };
    let quote = |bytes: Vec<u8>| {
        let app = app.clone();
        async move {
            let req = Request::post("/v1/images/cost").header("content-type", "application/json").body(Body::from(bytes)).unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
        }
    };
    let max = usize::try_from(max).unwrap();
    let (s, resp) = quote(body_of(max)).await;
    assert_eq!(s, StatusCode::OK, "{resp}");
    let (s, resp) = quote(body_of(max + 1)).await;
    assert_eq!((s, resp["error"]["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("body_too_large")), "{resp}");

    // Dashboard-server review #1: a request with an `Idempotency-Key` is read
    // first by the idempotency layer, which must take every body the listing
    // says the server reads, and refuse one byte more as the route does.
    let keyed = |bytes: Vec<u8>, key: &'static str| {
        let app = app.clone();
        async move {
            let req = Request::post("/v1/images/generations")
                .header("content-type", "application/json")
                .header("idempotency-key", key)
                .body(Body::from(bytes))
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
        }
    };
    let (s, resp) = keyed(body_of(max), "n2-at-the-limit").await;
    assert_eq!(s, StatusCode::OK, "a keyed generation of the served size: {resp}");
    let (s, resp) = keyed(body_of(max + 1), "n2-past-the-limit").await;
    assert_eq!((s, resp["error"]["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("body_too_large")), "{resp}");
}
