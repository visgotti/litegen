//! `GET /v1/models` lists the models the caller may use (the org's pool and
//! the app's model access). `?all=true` lists every model the gateway serves:
//! the dashboard's Providers page edits the org's pool from it, and couldn't
//! re-enable a model the pool left out. Generations still enforce the pool.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use litegen::config::Mode;
use litegen::db::sqlite::SqliteDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::harness;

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

/// What a client that reads gzip is sent, whole: its status, headers and bytes.
async fn fetched(app: &Router, path: &str, key: &str, headers: &[(&str, &str)]) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut req = Request::builder().uri(path).header("authorization", format!("Bearer {key}"));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    (status, headers, axum::body::to_bytes(resp.into_body(), 10 * 1024 * 1024).await.unwrap().to_vec())
}

fn unpacked(gzip: &[u8]) -> Vec<u8> {
    // Ten bytes of head, the deflated text, and eight of checks.
    miniz_oxide::inflate::decompress_to_vec(&gzip[10..gzip.len() - 8]).unwrap()
}

/// The catalog is 1.4 MB of JSON, and every page and every agent that chooses a model asks for it.
#[tokio::test]
async fn the_catalog_is_sent_compressed_and_only_when_it_has_changed() {
    let (app, _owner, _dir) = app_and_owner().await;
    for path in ["/v1/models", "/v1/models/openai/gpt-image-2.6-sunburst", "/v1/providers", "/openapi.json"] {
        let (status, headers, plain) = fetched(&app, path, MASTER_KEY, &[]).await;
        assert_eq!((status, headers.contains_key("content-encoding")), (StatusCode::OK, false), "{path}: whoever says nothing gets it as it is");
        let (status, headers, packed) = fetched(&app, path, MASTER_KEY, &[("accept-encoding", "gzip, deflate, br")]).await;
        assert_eq!((status, headers["content-encoding"].to_str().unwrap()), (StatusCode::OK, "gzip"), "{path}");
        assert!(headers.get_all("vary").iter().any(|v| v.to_str().unwrap().contains("accept-encoding")), "{path}: {headers:?}");
        assert_eq!(headers["content-length"].to_str().unwrap(), packed.len().to_string(), "{path}");
        assert_eq!(unpacked(&packed), plain, "{path}");
        assert!(packed.len() * 2 < plain.len(), "{path}: {} of {}", packed.len(), plain.len());

        // Whoever has it is told so in a few bytes, compressed or not.
        let tag = headers["etag"].to_str().unwrap().to_string();
        for reads in ["gzip", "identity"] {
            let (status, headers, body) = fetched(&app, path, MASTER_KEY, &[("accept-encoding", reads), ("if-none-match", &tag)]).await;
            assert_eq!((status, body.len(), headers["etag"].to_str().unwrap()), (StatusCode::NOT_MODIFIED, 0, tag.as_str()), "{path}");
        }
    }

    // One caller's list is another's no answer.
    let tag = fetched(&app, "/v1/models", MASTER_KEY, &[]).await.1["etag"].to_str().unwrap().to_string();
    let (id, key) = made_key(&app, "one model").await;
    allow_only(&app, &format!("/v1/keys/{id}/limits"), json!(["mock/image-gen"])).await;
    let (status, _, body) = fetched(&app, "/v1/models", &key, &[("if-none-match", &tag)]).await;
    assert_eq!((status, serde_json::from_slice::<Value>(&body).unwrap()["data"].as_array().unwrap().len()), (StatusCode::OK, 1));
}

/// Other lists shrink too, but a browser isn't asked to keep them: they are people's work, not the catalog.
#[tokio::test]
async fn a_list_of_rows_is_compressed_and_not_kept() {
    let (app, _owner, _dir) = app_and_owner().await;
    for i in 0..12 {
        made_key(&app, &format!("a key of the same kind as the others, number {i}")).await;
    }
    let (_, headers, packed) = fetched(&app, "/v1/keys", MASTER_KEY, &[("accept-encoding", "gzip")]).await;
    assert_eq!(headers["content-encoding"], "gzip");
    assert_eq!(serde_json::from_slice::<Value>(&unpacked(&packed)).unwrap(), send(&app, "GET", "/v1/keys", None, &[("authorization", &format!("Bearer {MASTER_KEY}"))]).await.body);
    assert!(!headers.contains_key("etag") && !headers.contains_key("cache-control"), "{headers:?}");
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

/// A setting that is there and can't work serves nobody: a region Alibaba
/// doesn't have, a bucket's address that is none. Set in the config file, it is
/// refused by no save, so the listing and the quote look too, in the words the
/// generation would refuse it with.
#[tokio::test]
async fn a_model_whose_setting_cannot_work_is_neither_offered_nor_quoted() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let configure = |c: &mut litegen::config::AppConfig| {
        for (name, config) in [
            ("alibaba", json!({ "enabled": true, "api_key": "k", "region": "cn-bejing" })),
            ("bedrock", json!({ "enabled": true, "key_id": "AKIA", "key_secret": "s", "options": { "s3_output_uri": "my-bucket" } })),
        ] {
            c.providers.insert(name.into(), serde_json::from_value(config).unwrap());
        }
    };
    let app = harness::app_over_with(db, dir.path(), configure, Some(MASTER_KEY), Mode::SingleTenant).await;
    let bearer = format!("Bearer {MASTER_KEY}");
    let admin = [("authorization", bearer.as_str())];
    let listed = send(&app, "GET", "/v1/models?all=true", None, &admin).await;
    let models = listed.body.as_array().or(listed.body["data"].as_array()).unwrap_or_else(|| panic!("{}", listed.body)).clone();
    let available = |id: &str| models.iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("no {id}"))["is_available"].as_bool();
    for (id, path, says) in [("alibaba/qwen-image-3.0", "images", "cn-beijing"), ("bedrock/luma.ray-v2:0", "videos", "s3://")] {
        assert_eq!(available(id), Some(false), "{id}");
        let quote = send(&app, "POST", &format!("/v1/{path}/cost"), Some(json!({ "model": id, "prompt": "a lighthouse" })), &admin).await;
        assert_eq!((quote.status, quote.body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("provider_not_configured")), "{id}: {}", quote.body);
        assert!(quote.body["error"]["message"].as_str().unwrap().contains(says), "{id}: {}", quote.body);
    }
    // The bucket is for its videos alone.
    let image = models.iter().find(|m| m["provider"] == "bedrock" && m["media_type"] == "image").expect("Bedrock makes images");
    assert_eq!(image["is_available"], true, "{image}");
}

/// Whoever wants a transparent logo finds the models that make one. An agent tried twelve of them, one after the other.
#[tokio::test]
async fn models_are_found_by_what_they_can_do() {
    let (app, _owner, _dir) = app_and_owner().await;
    let (_, key) = made_key(&app, "agent").await;
    let bearer = format!("Bearer {key}");
    let everything = send(&app, "GET", "/v1/models", None, &[("authorization", &bearer)]).await.body["data"].as_array().unwrap().clone();
    let that = |fields: &[&str]| -> Vec<String> {
        let can = |m: &&Value| fields.iter().all(|f| m["capabilities"][*f] == true);
        everything.iter().filter(can).map(|m| m["id"].as_str().unwrap().to_string()).collect()
    };
    for (named, fields) in [
        ("transparent_background", &["supports_transparent_background"][..]),
        // By the name the row has for it, too.
        ("supports_loop", &["supports_loop"]),
        ("native_pixel_art", &["native_pixel_art"]),
        ("transparent_background,image_to_image", &["supports_transparent_background", "supports_image_to_image"]),
        ("%20Keyframes%20,%20last_frame,", &["supports_keyframes", "supports_last_frame"]),
    ] {
        let found = listed(&app, &key, &format!("?supports={named}")).await;
        assert!(!found.is_empty() && found.len() < everything.len(), "{named}: {}", found.len());
        assert_eq!(found, that(fields), "{named}");
    }
    let rigs = listed(&app, &key, "?task=rig").await;
    assert!(!rigs.is_empty() && rigs.iter().all(|id| everything.iter().any(|m| m["id"] == **id && m["capabilities"]["task"] == "rig")), "{rigs:?}");
    let made_here = listed(&app, &key, "?supports=transparent_background&provider=mock&media_type=image&available=true").await;
    assert_eq!(made_here, ["mock/format-image"], "with the other filters");
    assert_eq!(listed(&app, &key, "?supports=&task=").await.len(), everything.len(), "blank filters nothing");

    for (query, code, names) in [
        ("supports=transparency", "unknown_capability", ["transparent_background", "keyframes"]),
        ("supports=loop,transparency", "unknown_capability", ["transparency", "image_to_3d"]),
        ("task=upscale", "invalid_task", ["background_swap", "video_edit"]),
    ] {
        let r = send(&app, "GET", &format!("/v1/models?{query}"), None, &[("authorization", &bearer)]).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some(code)), "{query}: {:?}", r.body);
        let message = r.body["error"]["message"].as_str().unwrap();
        assert!(names.iter().all(|name| message.contains(name)), "{query}: it names what there is: {message}");
    }
}

/// OpenAI's clients read these of each model they list; the typed ones fail without them.
#[tokio::test]
async fn a_listed_model_has_the_fields_openais_clients_read() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let list = send(&app, "GET", "/v1/models", None, &[]).await;
    assert_eq!(list.body["object"], "list");
    for m in list.body["data"].as_array().unwrap() {
        assert_eq!((&m["object"], &m["owned_by"], m["created"].is_i64() || m["created"].is_u64()), (&json!("model"), &m["provider"], true), "{}", m["id"]);
    }
}

/// "$7.38" doesn't say that it is for 30 seconds, and the same model costs $2.46 elsewhere, for 10.
#[tokio::test]
async fn a_videos_price_says_what_a_second_costs_and_how_many_it_is_for() {
    let (app, _db) = harness::app_with_mock_3d().await;
    let list = send(&app, "GET", "/v1/models", None, &[]).await;
    let pricing = |id: &str| list.body["data"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("no {id}"))["pricing"].clone();

    let by_the_second = pricing("mock/priced-video");
    assert_eq!((by_the_second["usd_per_second"].as_f64(), by_the_second["default_seconds"].as_f64()), (Some(0.1), Some(5.0)), "{by_the_second}");
    let quote = send(&app, "POST", "/v1/videos/cost", Some(json!({ "model": "mock/priced-video", "prompt": "a wave", "duration_seconds": 8 })), &[]).await;
    assert!((quote.body["base_cost_usd"].as_f64().unwrap() - 0.8).abs() < 1e-9, "eight of them: {:?}", quote.body);
    // An edit is as long as its source, whatever that is.
    let edit = pricing("mock/priced-edit-video");
    assert!((edit["usd_per_second"].as_f64().unwrap() - 0.06).abs() < 1e-9 && edit["default_seconds"].is_null(), "{edit}");
    // The same whatever the length, and no video at all.
    for id in ["mock/expensive-video", "mock/priced-image", "mock/priced-3d"] {
        let whole = pricing(id);
        assert!(whole["usd_per_second"].is_null() && whole["default_seconds"].is_null(), "{id}: {whole}");
    }
    for m in list.body["data"].as_array().unwrap() {
        let p = &m["pricing"];
        if let (Some(rate), Some(seconds)) = (p["usd_per_second"].as_f64(), p["default_seconds"].as_f64()) {
            assert!((rate * seconds - p["base_cost_usd"].as_f64().unwrap()).abs() < 1e-6, "{}: {p}", m["id"]);
        }
    }
}
