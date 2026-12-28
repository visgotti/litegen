//! `POST /v1/admin/providers/import-keys`: provider keys copied from a file on
//! the server into the database, encrypted, for whoever sets a gateway up
//! without handling the keys themselves (an agent on `/admin/mcp`, say). No
//! key may show anywhere on the way: not in the answer, the audit log or the
//! database's bytes.

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use base64::Engine;
use litegen::config::{AppConfig, Mode};
use litegen::db::sqlite::SqliteDatabase;
use mcp_support::{Mcp, MASTER_KEY};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::{harness, mcp_support};

const IMPORT: &str = "/v1/admin/providers/import-keys";

/// Every secret the test files hold. None may ever be seen again.
const SECRETS: [&str; 9] = [
    "sk-openai-first-1111aaaa",
    "sk-openai-second-2222bbbb",
    "fal-id-7777:fal-secret-3333cccc",
    "bedrock-key-id-4444",
    "bedrock-secret-5555dddd",
    "sk_live_stripe_6666eeee",
    "broken-line-secret-8888ffff",
    "bfl-good-key-1212eeee",
    "bfl-bad-key-3434abcd",
];

fn assert_no_secret(what: &str, text: &str) {
    for secret in SECRETS {
        assert!(!text.contains(secret), "{what} shows {secret}");
    }
}

/// A gateway over a database on disk, that may import from `files` (paths
/// under its own directory).
struct Gateway {
    app: Router,
    dir: tempfile::TempDir,
}

impl Gateway {
    async fn new(files: &[&str]) -> Self {
        Self::with(files, Mode::SingleTenant, |_| {}).await
    }

    async fn with(files: &[&str], mode: Mode, tweak: impl FnOnce(&mut AppConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.path().join("litegen.db").display());
        let db = Arc::new(SqliteDatabase::connect(&url).await.unwrap());
        let listed: Vec<String> = files.iter().map(|f| dir.path().join(f).display().to_string()).collect();
        let configure = |c: &mut AppConfig| {
            c.secrets_key = Some(base64::engine::general_purpose::STANDARD.encode([7u8; 32]));
            c.provider_key_files = listed;
            tweak(c);
        };
        let app = harness::app_over_with(db, &dir.path().join("assets"), configure, Some(MASTER_KEY), mode).await;
        Gateway { app, dir }
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).display().to_string()
    }

    fn write(&self, name: &str, text: &str) -> String {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        path.display().to_string()
    }

    async fn call(&self, method: &str, path: &str, bearer: &str, body: Option<Value>) -> (StatusCode, String) {
        let req = Request::builder().method(method).uri(path).header("authorization", format!("Bearer {bearer}"));
        let req = match body {
            Some(b) => req.header("content-type", "application/json").body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        };
        let resp = self.app.clone().oneshot(req.unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024).await.unwrap();
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    /// An import with the master key: its status and answer, which holds no
    /// key. The vendors aren't asked about the made-up keys unless `body` says so.
    async fn import(&self, mut body: Value) -> (StatusCode, Value) {
        if body.get("check").is_none() {
            body["check"] = json!(false);
        }
        self.import_as_sent(body).await
    }

    /// [`Self::import`], with nothing added to `body`.
    async fn import_as_sent(&self, body: Value) -> (StatusCode, Value) {
        let (status, text) = self.call("POST", IMPORT, MASTER_KEY, Some(body)).await;
        assert_no_secret("the answer", &text);
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn provider(&self, name: &str) -> Value {
        let (status, text) = self.call("GET", &format!("/v1/admin/providers/{name}"), MASTER_KEY, None).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        serde_json::from_str(&text).unwrap()
    }

    /// Every byte the database keeps on disk, as text.
    fn stored_bytes(&self) -> String {
        std::fs::read_dir(self.dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|f| f.file_name().to_string_lossy().starts_with("litegen.db"))
            .filter_map(|f| match std::fs::read(f.path()) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && f.file_name() != "litegen.db" => None,
                read => Some(String::from_utf8_lossy(&read.unwrap()).to_string()),
            })
            .collect()
    }
}

/// The outcome for `provider`.
fn outcome<'a>(answer: &'a Value, provider: &str) -> &'a Value {
    let data = answer["data"].as_array().unwrap_or_else(|| panic!("outcomes: {answer}"));
    data.iter().find(|p| p["provider"] == provider).unwrap_or_else(|| panic!("no outcome for {provider}: {answer}"))
}

fn error_code(answer: &Value) -> &str {
    answer["error"]["code"].as_str().unwrap_or_else(|| panic!("an error: {answer}"))
}

const KEYS_ENV: &str = r#"
# provider keys, among others
export OPENAI_API_KEY="sk-openai-first-1111aaaa"
FAL_KEY=fal-id-7777:fal-secret-3333cccc
BEDROCK_ACCESS_KEY_ID='bedrock-key-id-4444'
BEDROCK_SECRET_ACCESS_KEY=bedrock-secret-5555dddd
BEDROCK_REGION=us-west-2
STRIPE_SECRET_KEY=sk_live_stripe_6666eeee
MY_RUNWAY_THING=unused
RECRAFT_API_TOKEN=
"#;

#[tokio::test]
async fn keys_are_copied_from_the_file_into_the_database_encrypted() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write("keys.env", KEYS_ENV);
    assert_eq!(g.provider("openai").await["active"], false, "not set up before");

    let (status, answer) = g.import(json!({ "file": file })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["dry_run"], false);
    let names: Vec<&str> = answer["data"].as_array().unwrap().iter().map(|p| p["provider"].as_str().unwrap()).collect();
    assert_eq!(names, ["bedrock", "fal", "openai"], "a blank variable is no key: {answer}");
    let openai = outcome(&answer, "openai");
    assert_eq!(openai["status"], "imported", "{answer}");
    assert_eq!(openai["variables"], json!(["OPENAI_API_KEY"]));
    assert_eq!(openai["key_hint"], "…aaaa");
    assert_eq!(outcome(&answer, "bedrock")["variables"], json!(["BEDROCK_ACCESS_KEY_ID", "BEDROCK_REGION", "BEDROCK_SECRET_ACCESS_KEY"]));

    // A variable that names a provider is offered for mapping; any other is
    // only counted, so the answer doesn't say what else the file holds.
    assert_eq!(answer["unmatched"], json!(["MY_RUNWAY_THING"]), "{answer}");
    assert_eq!(answer["other_variables"], 1, "{answer}");
    assert!(!answer.to_string().contains("STRIPE"), "{answer}");

    for (name, hint) in [("openai", "…aaaa"), ("fal", "…cccc"), ("bedrock", "…4444")] {
        let view = g.provider(name).await;
        assert_eq!((view["active"].as_bool(), view["source"].as_str(), view["key_hint"].as_str()), (Some(true), Some("runtime"), Some(hint)), "{view}");
    }
    assert_eq!(g.provider("bedrock").await["region"], "us-west-2");

    let stored = g.stored_bytes();
    assert!(stored.contains("…aaaa") && stored.contains("us-west-2"), "the bytes read are the ones it was stored in");
    assert_no_secret("the database", &stored);
    let mut entries = String::new();
    for _ in 0..50 {
        entries = g.call("GET", "/v1/audit", MASTER_KEY, None).await.1;
        if entries.contains("provider.import_keys") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(entries.contains("provider.import_keys") && entries.contains("keys.env"), "{entries}");
    assert_no_secret("the audit log", &entries);
}

#[tokio::test]
async fn a_dry_run_says_what_would_be_imported_and_stores_nothing() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write("keys.env", KEYS_ENV);
    let (status, answer) = g.import(json!({ "file": file, "dry_run": true })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["dry_run"], true);
    assert_eq!(outcome(&answer, "openai")["status"], "imported", "{answer}");
    assert_eq!(g.provider("openai").await["source"], "none", "nothing was stored");
}

/// What a file sets beside a key can't work: the key is left out, and the
/// answer says why; the file's other keys go in.
#[tokio::test]
async fn a_key_whose_region_is_none_of_its_vendors_is_left_out() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write("keys.env", "DASHSCOPE_API_KEY=sk-alibaba-4444dddd\nDASHSCOPE_REGION=cn-bejing\nOPENAI_API_KEY=sk-openai-first-1111aaaa\n");
    for dry_run in [true, false] {
        let (status, answer) = g.import(json!({ "file": file, "dry_run": dry_run })).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let left_out = outcome(&answer, "alibaba");
        assert_eq!(left_out["status"], "incomplete", "{answer}");
        assert!(left_out["detail"].as_str().unwrap().contains("cn-beijing"), "it lists the regions there are: {answer}");
        assert_eq!(outcome(&answer, "openai")["status"], "imported", "{answer}");
    }
    assert_eq!(g.provider("alibaba").await["source"], "none");
}

#[tokio::test]
async fn a_key_already_stored_is_kept_unless_told_to_overwrite() {
    let g = Gateway::new(&["keys"]).await;
    let first = g.write("keys/first.env", "OPENAI_API_KEY=sk-openai-first-1111aaaa\n");
    let second = g.write("keys/second.env", "OPENAI_API_KEY=sk-openai-second-2222bbbb\nFAL_KEY=fal-id-7777:fal-secret-3333cccc\n");
    g.import(json!({ "file": first })).await;

    let again = g.import(json!({ "file": first })).await.1;
    assert_eq!(outcome(&again, "openai")["status"], "unchanged", "{again}");

    let kept = g.import(json!({ "file": second })).await.1;
    assert_eq!(outcome(&kept, "openai")["status"], "kept", "{kept}");
    assert!(outcome(&kept, "openai")["detail"].as_str().unwrap().contains("overwrite"), "{kept}");
    assert_eq!(outcome(&kept, "fal")["status"], "imported", "the others still go in: {kept}");
    assert_eq!(g.provider("openai").await["key_hint"], "…aaaa");

    let replaced = g.import(json!({ "file": second, "overwrite": true, "providers": ["openai"] })).await.1;
    assert_eq!(replaced["data"].as_array().unwrap().len(), 1, "only the provider asked for: {replaced}");
    assert_eq!(outcome(&replaced, "openai")["status"], "replaced", "{replaced}");
    assert_eq!(g.provider("openai").await["key_hint"], "…bbbb");
    assert_no_secret("the database", &g.stored_bytes());
}

/// A pool stored before is not left beside the imported key, where it would
/// go on being used.
#[tokio::test]
async fn an_imported_key_replaces_a_stored_pool() {
    let g = Gateway::new(&["keys.env"]).await;
    let vendor = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any()).respond_with(wiremock::ResponseTemplate::new(500)).mount(&vendor).await;
    let (status, _) =
        g.call("PUT", "/v1/admin/providers/openai", MASTER_KEY, Some(json!({ "api_keys": "sk-old-pool-1:1,sk-old-pool-2:1", "api_base": vendor.uri() }))).await;
    assert_eq!(status, StatusCode::OK);
    let file = g.write("keys.env", "OPENAI_API_KEY=sk-openai-first-1111aaaa\n");
    let (_, answer) = g.import(json!({ "file": file, "overwrite": true })).await;
    assert_eq!(outcome(&answer, "openai")["status"], "replaced", "{answer}");
    assert_eq!(g.provider("openai").await["api_base"].as_str(), Some(vendor.uri().as_str()), "a base the file doesn't set stays");

    g.call("POST", "/v1/images/generations", MASTER_KEY, Some(json!({ "model": "openai/gpt-image-2", "prompt": "x" }))).await;
    let calls = vendor.received_requests().await.unwrap();
    assert!(!calls.is_empty(), "the vendor was called");
    for call in calls {
        assert_eq!(call.headers["authorization"], "Bearer sk-openai-first-1111aaaa");
    }
}

/// A provider an operator switched off stays off, and the answer says that is
/// why its new key does nothing yet.
#[tokio::test]
async fn a_switched_off_provider_stays_off_and_says_so() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write("keys.env", KEYS_ENV);
    let (status, _) = g.call("PUT", "/v1/admin/providers/fal", MASTER_KEY, Some(json!({ "enabled": false }))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, answer) = g.import(json!({ "file": file })).await;
    assert_eq!(outcome(&answer, "fal")["status"], "imported", "{answer}");
    assert!(outcome(&answer, "fal")["detail"].as_str().unwrap().contains("switched off"), "{answer}");
    assert_eq!(outcome(&answer, "openai")["detail"], Value::Null, "{answer}");
    let fal = g.provider("fal").await;
    assert_eq!((fal["active"].as_bool(), fal["key_hint"].as_str()), (Some(false), Some("…cccc")), "{fal}");
}

/// Nor does a pool from the environment go on serving over the key that was
/// just imported: what is stored at runtime wins.
#[tokio::test]
async fn an_imported_key_wins_over_the_environments_pool() {
    let vendor = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any()).respond_with(wiremock::ResponseTemplate::new(500)).mount(&vendor).await;
    let base = vendor.uri();
    let g = Gateway::with(&["keys.env"], Mode::SingleTenant, |c| {
        c.providers.insert("openai".into(), serde_json::from_value(json!({ "api_keys": "sk-env-pool-1:1,sk-env-pool-2:1", "api_base": base })).unwrap());
    })
    .await;
    let file = g.write("keys.env", "OPENAI_API_KEY=sk-openai-first-1111aaaa\n");
    let (_, answer) = g.import(json!({ "file": file })).await;
    assert_eq!(outcome(&answer, "openai")["status"], "imported", "{answer}");
    g.call("POST", "/v1/images/generations", MASTER_KEY, Some(json!({ "model": "openai/gpt-image-2", "prompt": "x" }))).await;
    let calls = vendor.received_requests().await.unwrap();
    assert!(!calls.is_empty(), "the vendor was called");
    for call in calls {
        assert_eq!(call.headers["authorization"], "Bearer sk-openai-first-1111aaaa");
    }
}

/// The API can't be used to read the server's disk: only a file the operator
/// listed, or one inside a directory they listed, once symlinks and `..` are
/// resolved.
#[tokio::test]
async fn only_files_the_operator_listed_are_read() {
    let none = Gateway::new(&[]).await;
    let file = none.write("keys.env", KEYS_ENV);
    let (status, answer) = none.import(json!({ "file": file })).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::FORBIDDEN, "key_import_disabled"), "{answer}");
    assert!(answer["error"]["message"].as_str().unwrap().contains("provider_key_files"), "{answer}");

    let g = Gateway::new(&["keys"]).await;
    let outside = g.write("elsewhere/other.env", KEYS_ENV);
    let inside = g.write("keys/mine.env", KEYS_ENV);
    let link = g.dir.path().join("keys/link.env");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    for refused in [outside.clone(), g.path("keys/../elsewhere/other.env"), link.display().to_string(), g.path("keys/missing.env"), "/etc/hosts".into()] {
        let (status, answer) = g.import(json!({ "file": refused })).await;
        // A file that isn't there is answered as one that isn't listed, so
        // the API doesn't say which files exist.
        assert_eq!((status, error_code(&answer)), (StatusCode::FORBIDDEN, "key_file_not_allowed"), "{refused}: {answer}");
    }
    let (status, answer) = g.import(json!({ "file": g.path("keys") })).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "key_file_unreadable"), "a directory: {answer}");
    assert_eq!(g.import(json!({ "file": inside })).await.0, StatusCode::OK);
}

/// Left out, `file` is the one the operator listed; with a choice to make,
/// the answer names the choices.
#[tokio::test]
async fn the_only_listed_file_needs_no_naming() {
    let one = Gateway::new(&["keys.env"]).await;
    one.write("keys.env", KEYS_ENV);
    let (status, answer) = one.import(json!({ "dry_run": true })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let two = Gateway::new(&["a.env", "b.env"]).await;
    two.write("a.env", KEYS_ENV);
    let (status, answer) = two.import(json!({})).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "key_file_required"), "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("a.env") && message.contains("b.env"), "{message}");
}

/// A file with names of its own: the caller says which variable is whose.
#[tokio::test]
async fn variables_with_other_names_are_mapped_by_the_caller() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write(
        "keys.env",
        "IMAGES=sk-openai-first-1111aaaa\nAWS_ACCESS_KEY_ID=bedrock-key-id-4444\nAWS_SECRET_ACCESS_KEY=bedrock-secret-5555dddd\nGEMINI_API_KEY=fal-id-7777:fal-secret-3333cccc\n",
    );
    let (_, plain) = g.import(json!({ "file": file, "dry_run": true })).await;
    let names: Vec<&str> = plain["data"].as_array().unwrap().iter().map(|p| p["provider"].as_str().unwrap()).collect();
    assert_eq!(names, ["google"], "Google's SDK name is known; AWS's ambient names are never taken for Bedrock's unasked: {plain}");

    let map = json!({ "IMAGES": "openai", "AWS_ACCESS_KEY_ID": "bedrock.key_id", "AWS_SECRET_ACCESS_KEY": "bedrock.key_secret" });
    let (status, answer) = g.import(json!({ "file": file, "variables": map })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(outcome(&answer, "openai")["status"], "imported", "{answer}");
    assert_eq!(outcome(&answer, "bedrock")["status"], "imported", "{answer}");

    for (map, code) in [
        (json!({ "IMAGES": "nobody" }), "unknown_provider"),
        (json!({ "IMAGES": "openai.password" }), "unknown_provider_field"),
        (json!({ "NOT_THERE": "openai" }), "variable_not_found"),
    ] {
        let (status, answer) = g.import(json!({ "file": file, "variables": map })).await;
        assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, code), "{answer}");
    }
    let (status, answer) = g.import(json!({ "file": file, "providers": ["nobody"] })).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "unknown_provider"), "{answer}");
}

/// litegen's own secrets are no provider's key, whatever the caller says: a
/// mapped one would be sent to the vendor as its API key.
#[tokio::test]
async fn litegens_own_settings_cannot_be_mapped_to_a_provider() {
    let g = Gateway::new(&["keys"]).await;
    let env = g.write("keys/litegen.env", "LITEGEN__MASTER_KEY=broken-line-secret-8888ffff\nLITEGEN_DATABASE_URL=x\nOPENAI_API_KEY=sk-openai-first-1111aaaa\n");
    for own in ["LITEGEN__MASTER_KEY", "LITEGEN_DATABASE_URL"] {
        let (status, answer) = g.import(json!({ "file": env, "variables": { own: "fal" } })).await;
        assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "variable_not_importable"), "{answer}");
    }
    assert_eq!(g.provider("openai").await["source"], "none", "a refused import stores nothing");

    let yaml = g.write("keys/litegen.yaml", "master_key: broken-line-secret-8888ffff\nproviders:\n  openai:\n    api_key: sk-openai-first-1111aaaa\n");
    let (status, answer) = g.import(json!({ "file": yaml, "variables": { "master_key": "fal" } })).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "variable_not_found"), "only a litegen.yaml's providers are read: {answer}");
    assert_eq!(g.import(json!({ "file": yaml })).await.0, StatusCode::OK);
}

/// Nor by the plain name one has in a config file, in any format
/// litegen reads its own config in, with no `providers` section to say what
/// the file is.
#[tokio::test]
async fn litegens_own_settings_cannot_be_mapped_from_any_kind_of_config_file() {
    let g = Gateway::new(&["keys"]).await;
    const SECRET: &str = "broken-line-secret-8888ffff";
    for (name, text) in [
        ("litegen.yaml", format!("master_key: {SECRET}\nsecrets_key: {SECRET}\ndatabase_url: {SECRET}\nMY_FAL_THING: {SECRET}\n")),
        ("litegen.json", format!(r#"{{ "master_key": "{SECRET}", "secrets_key": "{SECRET}", "database_url": "{SECRET}", "MY_FAL_THING": "{SECRET}" }}"#)),
        ("litegen.toml", format!("master_key = \"{SECRET}\"\nsecrets_key = \"{SECRET}\"\ndatabase_url = \"{SECRET}\"\nMY_FAL_THING = \"{SECRET}\"\n")),
        ("litegen.ini", format!("master_key = {SECRET}\nsecrets_key = {SECRET}\ndatabase_url = {SECRET}\nMY_FAL_THING = {SECRET}\n")),
        ("litegen.json5", format!("{{ master_key: '{SECRET}', secrets_key: '{SECRET}', database_url: '{SECRET}', MY_FAL_THING: '{SECRET}' }}")),
        (
            "litegen.ron",
            format!("{{ \"master_key\": \"{SECRET}\", \"secrets_key\": \"{SECRET}\", \"database_url\": \"{SECRET}\", \"MY_FAL_THING\": \"{SECRET}\" }}"),
        ),
    ] {
        let file = g.write(&format!("keys/{name}"), &text);
        for own in ["master_key", "secrets_key", "database_url"] {
            let (status, answer) = g.import(json!({ "file": file, "dry_run": true, "variables": { own: "openai" } })).await;
            assert_eq!((status, answer["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("variable_not_importable")), "{name} {own}: {answer}");
        }
        let (status, answer) = g.import(json!({ "file": file, "dry_run": true, "variables": { "MY_FAL_THING": "fal" } })).await;
        assert_eq!(status, StatusCode::OK, "{name}: another variable is still the caller's to map: {answer}");
        assert_eq!(outcome(&answer, "fal")["status"], "imported", "{name}: {answer}");
    }
    let toml = g.write("keys/mine.toml", "[providers.openai]\napi_key = \"sk-openai-first-1111aaaa\"\n");
    let (_, answer) = g.import(json!({ "file": toml })).await;
    assert_eq!(outcome(&answer, "openai")["status"], "imported", "a config file's providers come over from any format: {answer}");
}

/// One key and a pool are one setting. A key set over a stored pool
/// took the pool's place on the page while the pool, a leaked key in it, went
/// on serving.
#[tokio::test]
async fn a_key_set_over_a_stored_pool_is_the_one_that_serves() {
    for method in ["PATCH", "PUT"] {
        let g = Gateway::new(&[]).await;
        let vendor = wiremock::MockServer::start().await;
        // It refuses the request: were it failing, its circuit breaker would open before the last key's turn.
        let refusal = wiremock::ResponseTemplate::new(400).set_body_json(json!({ "error": { "message": "no", "type": "invalid_request_error" } }));
        wiremock::Mock::given(wiremock::matchers::any()).respond_with(refusal).mount(&vendor).await;
        let save = async |method: &str, mut body: Value| {
            body["api_base"] = json!(vendor.uri());
            let (status, text) = g.call(method, "/v1/admin/providers/openai", MASTER_KEY, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{method}: {text}");
            serde_json::from_str::<Value>(&text).unwrap()["key_hint"].clone()
        };
        let serving = async || {
            g.call("POST", "/v1/images/generations", MASTER_KEY, Some(json!({ "model": "openai/gpt-image-2", "prompt": "x" }))).await;
            let last = vendor.received_requests().await.unwrap().pop().expect("the vendor was called");
            last.headers["authorization"].to_str().unwrap().to_string()
        };
        assert_eq!(save("PUT", json!({ "api_keys": "sk-old-pool-1111:3,sk-old-pool-2222:1" })).await, "…1111", "{method}: a pool is known by its first key");
        assert!(serving().await.contains("sk-old-pool"), "{method}");
        assert_eq!(save(method, json!({ "api_key": "sk-new-key-3333" })).await, "…3333", "{method}");
        assert_eq!(serving().await, "Bearer sk-new-key-3333", "{method}");
        // And the other way round: a pool set over a key.
        assert_eq!(save(method, json!({ "api_keys": "sk-new-pool-4444:1" })).await, "…4444", "{method}");
        assert_eq!(serving().await, "Bearer sk-new-pool-4444", "{method}");
        // Sent together both are kept, and the hint is of the one that serves.
        assert_eq!(save(method, json!({ "api_key": "sk-spare-5555", "api_keys": "sk-both-pool-6666:1" })).await, "…6666", "{method}");
        assert_eq!(serving().await, "Bearer sk-both-pool-6666", "{method}");
    }
}

/// The vendors may take ten seconds to answer about the keys, and
/// what someone saves meanwhile stands: a provider switched off stays off,
/// and a key stored since is replaced only when told to.
#[tokio::test]
async fn an_import_keeps_what_was_saved_while_it_asked_the_vendors() {
    let vendor = wiremock::MockServer::start().await;
    let slow = wiremock::ResponseTemplate::new(200).set_body_json(json!({ "credits": 12.5 })).set_delay(std::time::Duration::from_millis(1500));
    wiremock::Mock::given(wiremock::matchers::method("GET")).respond_with(slow).mount(&vendor).await;
    let base = vendor.uri();
    for (meanwhile, status, hint, enabled) in [
        (json!({ "enabled": false, "api_base": base }), "imported", "…eeee", false),
        (json!({ "api_key": "bfl-typed-key-9999", "api_base": base }), "kept", "…9999", true),
    ] {
        let g = Gateway::new(&["keys.yaml"]).await;
        g.write("keys.yaml", &bfl_file(&format!("api_key: {GOOD}"), &base));
        let import = g.import_as_sent(json!({}));
        let save = async {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            let (status, text) = g.call("PATCH", "/v1/admin/providers/bfl", MASTER_KEY, Some(meanwhile.clone())).await;
            assert_eq!(status, StatusCode::OK, "{text}");
        };
        let ((_, done), ()) = tokio::join!(import, save);
        assert_eq!(outcome(&done, "bfl")["status"], status, "{meanwhile}: {done}");
        let after = g.provider("bfl").await;
        assert_eq!((after["key_hint"].as_str(), after["enabled"].as_bool()), (Some(hint), Some(enabled)), "{meanwhile}: {after}");
    }
}

/// What can't be used is said, never quoted.
#[tokio::test]
async fn half_a_key_pair_and_unreadable_lines_are_reported_without_their_text() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write(
        "keys.env",
        "BEDROCK_ACCESS_KEY_ID=bedrock-key-id-4444\nthis is not a line broken-line-secret-8888ffff\nOPENAI_API_KEY=sk-openai-first-1111aaaa\nFAL_KEY=os.environ/FAL_KEY\n",
    );
    let (status, answer) = g.import(json!({ "file": file })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let bedrock = outcome(&answer, "bedrock");
    assert_eq!(bedrock["status"], "incomplete", "{answer}");
    assert!(bedrock["detail"].as_str().unwrap().contains("key_secret"), "{answer}");
    assert_eq!(g.provider("bedrock").await["source"], "none", "half a pair is not stored");
    assert_eq!(outcome(&answer, "fal")["status"], "incomplete", "a reference is no key: {answer}");
    assert_eq!(answer["unreadable_lines"], 1, "{answer}");
    assert_eq!(outcome(&answer, "openai")["status"], "imported", "the good lines still count: {answer}");
}

/// Some vendors need to know more than the key: Alibaba's flagship runs only
/// on the workspace the key belongs to. A file that names it imports it with
/// the key, from a `.env` or a litegen.yaml, and it can be set on its own.
#[tokio::test]
async fn what_a_vendor_needs_beside_the_key_comes_with_it() {
    let g = Gateway::new(&["keys"]).await;
    let file = g.write("keys/.env", "DASHSCOPE_API_KEY=sk-openai-first-1111aaaa\nDASHSCOPE_WORKSPACE=llm-first1\nDASHSCOPE_REGION=eu-central-1\n");
    let (status, answer) = g.import(json!({ "file": file })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let alibaba = outcome(&answer, "alibaba");
    assert_eq!(alibaba["variables"], json!(["DASHSCOPE_API_KEY", "DASHSCOPE_REGION", "DASHSCOPE_WORKSPACE"]), "{answer}");
    let view = g.provider("alibaba").await;
    assert_eq!((&view["credentials_extra"], &view["region"]), (&json!({ "workspace_id": "llm-first1" }), &json!("eu-central-1")), "{view}");

    // The same key in another workspace is a change; one with none is not.
    let yaml = g
        .write("keys/litegen.yaml", "providers:\n  alibaba:\n    api_key: sk-openai-first-1111aaaa\n    credentials_extra:\n      workspace_id: llm-second2\n");
    let (_, answer) = g.import(json!({ "file": yaml, "overwrite": true })).await;
    assert_eq!(outcome(&answer, "alibaba")["status"], "replaced", "{answer}");
    assert_eq!(g.provider("alibaba").await["credentials_extra"], json!({ "workspace_id": "llm-second2" }));
    let bare = g.write("keys/bare.env", "DASHSCOPE_API_KEY=sk-openai-first-1111aaaa\n");
    let (_, answer) = g.import(json!({ "file": bare, "overwrite": true })).await;
    assert_eq!(outcome(&answer, "alibaba")["status"], "unchanged", "{answer}");

    let patch = async |body: Value| {
        let (status, text) = g.call("PATCH", "/v1/admin/providers/alibaba", MASTER_KEY, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["credentials_extra"].clone()
    };
    assert_eq!(patch(json!({ "enabled": true })).await, json!({ "workspace_id": "llm-second2" }), "left out, it stays");
    assert_eq!(patch(json!({ "credentials_extra": { "workspace_id": "llm-third3" } })).await, json!({ "workspace_id": "llm-third3" }));
    // Its region has no host but the workspace's, so the two go together.
    let (status, text) = g.call("PATCH", "/v1/admin/providers/alibaba", MASTER_KEY, Some(json!({ "credentials_extra": null }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert_eq!(patch(json!({ "credentials_extra": null, "region": null })).await, json!({}));
}

/// litegen's own config file, whose keys move into the database, and a JSON
/// object of variables.
#[tokio::test]
async fn yaml_and_json_files_are_read_too() {
    let g = Gateway::new(&["keys"]).await;
    let yaml = g.write(
        "keys/litegen.yaml",
        "server:\n  port: 4000\nproviders:\n  openai:\n    api_key: sk-openai-first-1111aaaa\n    api_base: https://gateway.example/v1\n  bedrock:\n    key_id: bedrock-key-id-4444\n    key_secret: bedrock-secret-5555dddd\n    region: eu-west-1\n",
    );
    let (status, answer) = g.import(json!({ "file": yaml })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(outcome(&answer, "openai")["variables"], json!(["providers.openai.api_base", "providers.openai.api_key"]), "{answer}");
    assert_eq!(g.provider("openai").await["api_base"], "https://gateway.example/v1");
    assert_eq!(g.provider("bedrock").await["region"], "eu-west-1");

    let json_file = g.write("keys/keys.json", r#"{ "FAL_KEY": "fal-id-7777:fal-secret-3333cccc", "STRIPE_SECRET_KEY": "sk_live_stripe_6666eeee" }"#);
    let (_, answer) = g.import(json!({ "file": json_file })).await;
    assert_eq!(outcome(&answer, "fal")["status"], "imported", "{answer}");

    let broken = g.write("keys/broken.json", r#"{ "FAL_KEY": "broken-line-secret-8888ffff" "#);
    let (status, answer) = g.import(json!({ "file": broken })).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "key_file_unreadable"), "{answer}");
}

#[tokio::test]
async fn an_import_needs_the_secrets_key() {
    let g = Gateway::with(&["keys.env"], Mode::SingleTenant, |c| c.secrets_key = None).await;
    let file = g.write("keys.env", KEYS_ENV);
    let (status, answer) = g.import(json!({ "file": file })).await;
    assert_eq!((status, error_code(&answer)), (StatusCode::BAD_REQUEST, "secrets_key_missing"), "{answer}");
    assert_no_secret("the database", &g.stored_bytes());
}

#[tokio::test]
async fn only_the_gateways_admin_may_import() {
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write("keys.env", KEYS_ENV);
    let reader = mcp_support::create_key(&g.app, "generate,read").await;
    let (status, _) = g.call("POST", IMPORT, &reader, Some(json!({ "file": file }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let hosted = Gateway::with(&["keys.env"], Mode::Hosted, |_| {}).await;
    let file = hosted.write("keys.env", KEYS_ENV);
    let tenant = mcp_support::org_key(&hosted.app, "generate,read,admin").await;
    let (status, _) = hosted.call("POST", IMPORT, &tenant, Some(json!({ "file": file }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a tenant's admin key is not the platform's");
}

/// A key file others on the machine can read is worth a word.
#[cfg(unix)]
#[tokio::test]
async fn a_file_others_can_read_is_warned_about() {
    use std::os::unix::fs::PermissionsExt;
    let g = Gateway::new(&["keys.env"]).await;
    let file = g.write("keys.env", KEYS_ENV);
    let (_, private) = g.import(json!({ "file": file, "dry_run": true })).await;
    assert_eq!(private["warnings"], json!([]), "{private}");
    std::fs::set_permissions(Path::new(&file), std::fs::Permissions::from_mode(0o644)).unwrap();
    let (_, open) = g.import(json!({ "file": file, "dry_run": true })).await;
    assert!(open["warnings"][0].as_str().unwrap().contains("chmod 600"), "{open}");
}

/// The whole point: an agent on `/admin/mcp` sets a provider up from the file
/// without seeing the key, and an agent on `/mcp` then finds its models and
/// generates with them.
#[tokio::test]
async fn an_agent_imports_a_key_over_mcp_then_generates_with_it() {
    let vendor = wiremock::MockServer::start().await;
    let mut png = Vec::new();
    image::RgbImage::from_pixel(64, 64, image::Rgb([200, 30, 30])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::header("authorization", "Bearer sk-openai-first-1111aaaa"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({ "created": 1, "data": [{ "b64_json": base64::engine::general_purpose::STANDARD.encode(&png) }] })),
        )
        .mount(&vendor)
        .await;

    let g = Gateway::new(&["keys.env"]).await;
    g.write("keys.env", &format!("OPENAI_API_KEY=sk-openai-first-1111aaaa\nOPENAI_API_BASE={}\n", vendor.uri()));
    let admin_key = mcp_support::create_key(&g.app, "read,admin").await;
    let ai_key = mcp_support::create_key(&g.app, "generate").await;
    let admin = Mcp::new(&g.app, "/admin/mcp").bearer(&admin_key);
    let ai = Mcp::new(&g.app, "/mcp").bearer(&ai_key);
    let openai_models = |r: &Value| r["structuredContent"]["data"].as_array().unwrap().iter().filter(|m| m["provider"] == "openai").count();

    assert_eq!(openai_models(&ai.call("list_models", json!({})).await), 0, "no OpenAI key yet");
    // The stand-in has no answer to the check, which stops nothing.
    let imported = admin.call("import_provider_keys", json!({})).await;
    assert!(!imported["isError"].as_bool().unwrap_or(false), "{imported}");
    assert_no_secret("the tool result", &imported.to_string());
    assert_eq!(outcome(&imported["structuredContent"], "openai")["status"], "imported", "{imported}");

    assert!(openai_models(&ai.call("list_models", json!({})).await) > 0, "its models are offered at once");
    let made = ai.call("generate_image", json!({ "model": "openai/gpt-image-2", "prompt": "a red square" })).await;
    assert!(!made["isError"].as_bool().unwrap_or(false), "{made}");
    assert!(made["structuredContent"]["data"][0]["url"].is_string(), "{made}");
    assert_no_secret("the generation", &made.to_string());
}

/// A key can go bad after its import. A vendor that refuses one is the health
/// report's news, not a failed tool call: the agent reads which it was.
#[tokio::test]
async fn an_agent_reads_which_imported_key_a_vendor_refuses() {
    let vendor = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(401).set_body_json(json!({ "error": { "message": "Incorrect API key provided" } })))
        .mount(&vendor)
        .await;
    let g = Gateway::new(&["keys.env"]).await;
    g.write("keys.env", &format!("OPENAI_API_KEY=sk-openai-first-1111aaaa\nOPENAI_API_BASE={}\n", vendor.uri()));
    let key = mcp_support::create_key(&g.app, "read,admin").await;
    let admin = Mcp::new(&g.app, "/admin/mcp").bearer(&key);
    admin.call("import_provider_keys", json!({ "check": false })).await;

    let health = admin.call("get_provider_health", json!({})).await;
    assert!(!health["isError"].as_bool().unwrap_or(false), "{health}");
    let report = &health["structuredContent"];
    assert_eq!(report["status"], "degraded", "{health}");
    let openai: Vec<&Value> = report["providers"].as_array().unwrap().iter().filter(|p| p["name"] == "openai" || p["provider"] == "openai").collect();
    assert!(!openai.is_empty() && openai.iter().all(|p| p["healthy"] == false && p["key"] == "refused"), "{report}");
    let mock = |p: &Value| p["healthy"] == true && p["key"] == "accepted";
    assert!(report["providers"].as_array().unwrap().iter().any(mock), "the mock provider is fine: {report}");
    assert_no_secret("the report", &health.to_string());

    // A vendor that can't be asked has said nothing about the key.
    vendor.reset().await;
    wiremock::Mock::given(wiremock::matchers::any()).respond_with(wiremock::ResponseTemplate::new(502)).mount(&vendor).await;
    let health = admin.call("get_provider_health", json!({})).await;
    let openai: Vec<&Value> = health["structuredContent"]["providers"].as_array().unwrap().iter().filter(|p| p["provider"] == "openai").collect();
    assert!(!openai.is_empty() && openai.iter().all(|p| p["healthy"] == false && p["key"] == "unknown"), "{health}");
}

// ─── Asking the vendor ───────────────────────────────────────────────────────

const GOOD: &str = "bfl-good-key-1212eeee";
const BAD: &str = "bfl-bad-key-3434abcd";

/// BFL, standing in for any vendor: its free credits call takes [`GOOD`] and
/// refuses any other key in its own words. Nothing else is there to call.
async fn bfl() -> wiremock::MockServer {
    use wiremock::matchers::{header, method, path};
    let vendor = wiremock::MockServer::start().await;
    let credits = || wiremock::Mock::given(method("GET")).and(path("/v1/credits"));
    credits().and(header("x-key", GOOD)).respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({ "credits": 12.5 }))).mount(&vendor).await;
    credits().respond_with(wiremock::ResponseTemplate::new(403).set_body_json(json!({ "detail": "Not authenticated" }))).with_priority(9).mount(&vendor).await;
    vendor
}

fn bfl_file(keys: &str, base: &str) -> String {
    format!("providers:\n  bfl:\n    {keys}\n    api_base: {base}\n")
}

async fn asked(vendor: &wiremock::MockServer) -> usize {
    vendor.received_requests().await.unwrap().len()
}

/// The vendor sees each key before it is stored, with a request that costs
/// nothing, and one it refuses never replaces a key that works.
#[tokio::test]
async fn an_import_asks_the_vendor_and_keeps_a_refused_key_out() {
    let vendor = bfl().await;
    let g = Gateway::new(&["keys.yaml"]).await;
    g.write("keys.yaml", &bfl_file(&format!("api_key: {GOOD}"), &vendor.uri()));
    let (s, done) = g.import_as_sent(json!({})).await;
    assert_eq!(s, StatusCode::OK, "{done}");
    let bfl = outcome(&done, "bfl");
    assert_eq!((bfl["status"].as_str(), bfl["vendor"]["verdict"].as_str()), (Some("imported"), Some("accepted")), "{bfl}");
    assert!(bfl["vendor"]["message"].as_str().unwrap().contains("BFL accepted the key"), "{bfl}");
    assert_eq!(asked(&vendor).await, 1, "one question, and asked by default");

    g.write("keys.yaml", &bfl_file(&format!("api_key: {BAD}"), &vendor.uri()));
    for dry_run in [true, false] {
        let (_, done) = g.import_as_sent(json!({ "overwrite": true, "dry_run": dry_run })).await;
        let bfl = outcome(&done, "bfl");
        assert_eq!(
            (bfl["status"].as_str(), bfl["vendor"]["verdict"].as_str(), bfl["key_hint"].as_str()),
            (Some("refused"), Some("refused"), Some("…abcd")),
            "{bfl}"
        );
        assert!(bfl["vendor"]["message"].as_str().unwrap().contains("Not authenticated"), "the vendor's own words: {bfl}");
        assert!(bfl["detail"].as_str().unwrap().contains("check: false"), "how to store it anyway: {bfl}");
        assert_eq!(g.provider("bfl").await["key_hint"], "…eeee", "the key that works stays");
    }

    // Another key is kept either way, and the vendor's view of it helps decide.
    let (_, kept) = g.import_as_sent(json!({})).await;
    assert_eq!((outcome(&kept, "bfl")["status"].as_str(), outcome(&kept, "bfl")["vendor"]["verdict"].as_str()), (Some("kept"), Some("refused")), "{kept}");

    let before = asked(&vendor).await;
    let (_, forced) = g.import_as_sent(json!({ "overwrite": true, "check": false })).await;
    assert_eq!((outcome(&forced, "bfl")["status"].as_str(), outcome(&forced, "bfl").get("vendor")), (Some("replaced"), None), "{forced}");
    assert_eq!(asked(&vendor).await, before, "nobody was asked");
}

/// A vendor that can't be reached says nothing about a key, so it stops no
/// import; the answer says it wasn't checked.
#[tokio::test]
async fn a_vendor_that_cannot_be_asked_stops_nothing() {
    let g = Gateway::new(&["keys.yaml"]).await;
    g.write("keys.yaml", &bfl_file(&format!("api_key: {GOOD}"), "http://127.0.0.1:1"));
    let (_, done) = g.import_as_sent(json!({})).await;
    let bfl = outcome(&done, "bfl");
    assert_eq!((bfl["status"].as_str(), bfl["vendor"]["verdict"].as_str()), (Some("imported"), Some("unknown")), "{bfl}");
    assert_eq!(g.provider("bfl").await["key_hint"], "…eeee");
}

/// A pool is stored whole, so each of its keys is asked about: one bad key
/// would fail a share of the requests long after the import.
#[tokio::test]
async fn every_key_of_a_pool_is_asked_about() {
    let vendor = bfl().await;
    let g = Gateway::new(&["keys.yaml"]).await;
    g.write("keys.yaml", &bfl_file(&format!("api_keys: \"{GOOD}:3,{BAD}:1\""), &vendor.uri()));
    let (_, done) = g.import_as_sent(json!({})).await;
    let bfl = outcome(&done, "bfl");
    assert_eq!(bfl["status"], "refused", "{bfl}");
    let said = bfl["vendor"]["message"].as_str().unwrap();
    assert!(said.contains("1 of 2 keys") && said.contains("…abcd"), "which one: {said}");
    assert_eq!(asked(&vendor).await, 2);

    g.write("keys.yaml", &bfl_file(&format!("api_keys: \"{GOOD}:3\""), &vendor.uri()));
    let (_, done) = g.import_as_sent(json!({})).await;
    assert_eq!((outcome(&done, "bfl")["status"].as_str(), outcome(&done, "bfl")["vendor"]["verdict"].as_str()), (Some("imported"), Some("accepted")), "{done}");
}

/// A key file's comments take none of its keys with them, and a key that would
/// be cut short isn't imported as another one.
#[tokio::test]
async fn a_key_is_read_as_it_stands_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.env");
    std::fs::write(
        &path,
        "# the team's\nOPENAI_API_KEY=sk-1  # Ann's\nFAL_KEY=fal-1\nMESHY_API_KEY=msy-1   # Bob's\nXAI_API_KEY=xai-$a1b2\nBFL_API_KEY=bfl-1\n",
    )
    .unwrap();
    let file = litegen::management::key_import::read(&path).unwrap_or_else(|_| panic!("it is a file of keys"));
    let read: Vec<(&str, &str)> = file.variables.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    assert_eq!(read, [("OPENAI_API_KEY", "sk-1"), ("FAL_KEY", "fal-1"), ("MESHY_API_KEY", "msy-1"), ("BFL_API_KEY", "bfl-1")]);
    assert_eq!(file.unreadable_lines, 1);
    let said = file.warnings.join(" ");
    assert!(said.contains("line 5") && said.contains("XAI_API_KEY") && !said.contains("xai-"), "{said}");
}

/// What a key file holds goes to a vendor, so a `$NAME` in it stands for
/// another line of the file and never for a variable litegen runs with, its
/// secrets key among them.
#[tokio::test]
async fn a_key_file_reaches_no_variable_of_litegens_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.env");
    std::fs::write(&path, "GOOGLE_API_KEY=goog-1\nGEMINI_API_KEY=${GOOGLE_API_KEY}\nOPENAI_API_KEY=$PATH\nFAL_KEY=${PATH}\n").unwrap();
    assert!(std::env::var("PATH").is_ok_and(|path| !path.is_empty()), "a variable that is set here");
    let file = litegen::management::key_import::read(&path).unwrap_or_else(|_| panic!("it is a file of keys"));
    let read: Vec<(&str, &str)> = file.variables.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    assert_eq!(read, [("GOOGLE_API_KEY", "goog-1"), ("GEMINI_API_KEY", "goog-1")]);
    assert_eq!(file.unreadable_lines, 2);
}

/// Which of two lines for one key was taken is said, whoever says that it is one. Nothing is said where there was no choice: a
/// file made from a template has a blank line at its top, and the key at its end.
#[tokio::test]
async fn an_import_says_when_it_chose_between_two_keys() {
    let g = Gateway::new(&["keys.env"]).await;
    let import = async |text: &str, variables: Value| {
        let file = g.write("keys.env", text);
        let (status, answer) = g.import(json!({ "file": file, "variables": variables, "dry_run": true })).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let warnings = answer["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(str::to_string));
        let twice: Vec<String> = warnings.filter(|w| w.contains("more than once")).collect();
        (answer["data"][0]["key_hint"].as_str().unwrap_or_default().to_string(), twice)
    };
    let of_two = |name: &str| vec![format!("{name} stands there more than once: the first one counts")];
    let two = "OPENAI_API_KEY=sk-openai-first-1111aaaa\nSTRIPE=a\nOPENAI_API_KEY=sk-openai-second-2222bbbb\nSTRIPE=b\n";
    assert_eq!(import(two, json!({})).await, ("…aaaa".to_string(), of_two("OPENAI_API_KEY")));
    let template = "OPENAI_API_KEY=\nFAL_KEY=\nOPENAI_API_KEY=sk-openai-second-2222bbbb\n";
    assert_eq!(import(template, json!({})).await, ("…bbbb".to_string(), vec![]));
    let own = "MY_KEY=bfl-good-key-1212eeee\nMY_KEY=bfl-bad-key-3434abcd\n";
    assert_eq!(import(own, json!({ "MY_KEY": "bfl" })).await, ("…eeee".to_string(), of_two("MY_KEY")));
}
