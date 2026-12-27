//! litegen's configuration end to end, on the real binary
//! (`docs/configuration.md`): where it finds its config file, how a file is
//! named, `os.environ/` references, which of two settings wins, and values
//! that look like numbers.
//!
//! Each server runs in its own directory with a cleared environment, so a
//! developer's own `OPENAI_API_KEY` or `AWS_*` can't change a result, and is
//! bound to 127.0.0.1. Nothing else is needed: the database is SQLite in
//! memory (or a file in the server's directory), and the one vendor is
//! wiremock on 127.0.0.1.

#[path = "harness/program.rs"]
mod program;

use std::path::Path;
use std::process::Command;

use program::*;

use serde_json::{json, Value};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The status of `GET /v1/keys` with `key` as the bearer.
async fn keys_status(server: &Server, key: &str) -> u16 {
    reqwest::Client::new().get(format!("{}/v1/keys", server.base)).bearer_auth(key).send().await.unwrap().status().as_u16()
}

/// A vendor that records each call and turns it away.
async fn recording_vendor() -> MockServer {
    let vendor = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": { "message": "recorded", "type": "invalid_request_error" } })))
        .mount(&vendor)
        .await;
    vendor
}

/// The `Authorization` litegen sent `vendor` for one image generation.
async fn key_sent(server: &Server, vendor: &MockServer) -> String {
    let _ = reqwest::Client::new()
        .post(format!("{}/v1/images/generations", server.base))
        .bearer_auth(MASTER)
        .json(&json!({ "model": "openai/gpt-image-2", "prompt": "a red cube" }))
        .send()
        .await
        .unwrap();
    let requests = vendor.received_requests().await.unwrap_or_default();
    let last = requests.last().unwrap_or_else(|| panic!("the vendor was never called:\n{}", server.log()));
    last.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string()
}

// ─── S1: the config file is found by name, never by the binary's ────────────

#[tokio::test]
async fn litegen_yaml_is_read_beside_the_binary_named_litegen() {
    // The image's layout: WORKDIR /app holds the binary /app/litegen, and an
    // empty file of that name is all it takes. No master key: only the file's
    // 127.0.0.1 lets litegen start; ignored, it would bind 0.0.0.0 and refuse.
    let dir = site(&[("litegen", ""), ("litegen.yaml", "server:\n  host: \"127.0.0.1\"\n")]);
    start(dir.path(), |port| on_port(dir.path(), port)).await.up("litegen.yaml beside a file named litegen");
}

#[tokio::test]
async fn a_hook_or_storage_access_beside_the_binary_is_never_dropped() {
    let dir = site(&[("litegen", ""), ("litegen.yaml", "hooks:\n  - path: hooks/missing.py\n")]);
    let (status, out) = start(dir.path(), |port| served(dir.path(), port)).await.exited("a hook beside litegen");
    assert!(!status.success() && out.contains("hook file not found"), "{status}: {out}");

    let dir = site(&[("litegen", ""), ("litegen.yaml", "storage_access:\n  mode: privat\n")]);
    let (status, out) = start(dir.path(), |port| served(dir.path(), port)).await.exited("storage_access beside litegen");
    assert!(!status.success() && out.contains("storage_access") && out.contains("privat"), "{status}: {out}");
}

// ─── S5: naming the file, and os.environ/ references ────────────────────────

#[tokio::test]
async fn the_config_flag_and_variables_name_the_file() {
    // Neither a host nor a key in the environment: only the named file binds
    // 127.0.0.1, so litegen starts only if it read it.
    let dir = site(&[("conf/site.yaml", "server:\n  host: \"127.0.0.1\"\n")]);
    let ways: [(&str, &[&str], Option<&str>); 5] = [
        ("--config <file>", &["--config", "conf/site.yaml"], None),
        ("--config=<file>", &["--config=conf/site.yaml"], None),
        ("-c <file>", &["-c", "conf/site.yaml"], None),
        ("LITEGEN_CONFIG_FILE_PATH", &[], Some("LITEGEN_CONFIG_FILE_PATH")),
        ("LITEGEN_CONFIG_FILE", &[], Some("LITEGEN_CONFIG_FILE")),
    ];
    for (what, args, variable) in ways {
        let server = start(dir.path(), |port| {
            let mut cmd = on_port(dir.path(), port);
            cmd.args(args).env("RUST_LOG", "info");
            if let Some(variable) = variable {
                cmd.env(variable, "conf/site.yaml");
            }
            cmd
        })
        .await
        .up(what);
        assert!(server.log().contains("conf/site.yaml"), "{what}: the log must name the file read:\n{}", server.log());
    }
}

/// A start says once how much memory it found and what it made of that, with
/// the setting as the operator wrote it.
#[tokio::test]
async fn a_start_says_how_much_memory_requests_may_hold() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("RUST_LOG", "info").env("LITEGEN__BACKPRESSURE__MEMORY_MB", "345");
        cmd
    })
    .await
    .up("LITEGEN__BACKPRESSURE__MEMORY_MB=345");
    let log = server.log();
    let said: Vec<&str> = log.lines().filter(|line| line.contains("memory: litegen")).collect();
    assert!(matches!(said[..], [line] if line.contains("Requests may hold 345 MB of it together (backpressure.memory_mb)")), "{said:?} of\n{log}");
}

#[tokio::test]
async fn a_named_config_file_that_is_missing_refuses_to_start() {
    let dir = site(&[]);
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.args(["--config", "nope.yaml"]);
        cmd
    })
    .await
    .exited("--config nope.yaml");
    assert!(!status.success() && out.contains("nope.yaml") && out.contains("--config"), "{status}: {out}");

    let (status, out) = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN_CONFIG_FILE", "nope.yaml");
        cmd
    })
    .await
    .exited("LITEGEN_CONFIG_FILE=nope.yaml");
    assert!(!status.success() && out.contains("nope.yaml") && out.contains("LITEGEN_CONFIG_FILE"), "{status}: {out}");
}

#[tokio::test]
async fn an_unknown_argument_refuses_to_start() {
    // LiteLLM's --port: silently ignored, it would leave litegen on 4000.
    let dir = site(&[]);
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.args(["--port", "5000"]);
        cmd
    })
    .await
    .exited("--port 5000");
    assert_eq!(status.code(), Some(2), "{out}");
    assert!(out.contains("--port") && out.contains("--config"), "{out}");
}

#[tokio::test]
async fn help_prints_the_usage_and_exits() {
    let dir = site(&[]);
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = on_port(dir.path(), port);
        cmd.arg("--help");
        cmd
    })
    .await
    .exited("--help");
    assert!(status.success(), "{status}: {out}");
    assert!(out.contains("--config") && out.contains("LITEGEN_CONFIG_FILE_PATH"), "{out}");
}

#[tokio::test]
async fn a_hook_path_starts_in_the_config_files_folder() {
    // LiteLLM's rule: beside the file read, which for a litegen.yaml found in
    // the working directory is that directory.
    let dir = site(&[("conf/site.yaml", "hooks:\n  - path: hooks/missing.py\n")]);
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.args(["--config", "conf/site.yaml"]);
        cmd
    })
    .await
    .exited("a hook in a named file");
    assert!(!status.success() && out.contains("hook file not found") && out.contains("conf/hooks/missing.py"), "{status}: {out}");
}

#[tokio::test]
async fn os_environ_references_take_the_variables_text() {
    let dir = site(&[("litegen.yaml", "server:\n  host: \"127.0.0.1\"\nmaster_key: os.environ/E2E_MASTER_KEY\n")]);
    let server = start(dir.path(), |port| {
        let mut cmd = on_port(dir.path(), port);
        cmd.env("E2E_MASTER_KEY", "0012345");
        cmd
    })
    .await
    .up("master_key: os.environ/E2E_MASTER_KEY");
    assert_eq!(keys_status(&server, "0012345").await, 200, "{}", server.log());
}

#[tokio::test]
async fn an_os_environ_reference_to_an_unset_variable_refuses_to_start() {
    let dir = site(&[("litegen.yaml", "server:\n  host: \"127.0.0.1\"\nmaster_key: os.environ/E2E_UNSET_KEY\n")]);
    let (status, out) = start(dir.path(), |port| on_port(dir.path(), port)).await.exited("an unset reference");
    assert!(!status.success() && out.contains("master_key") && out.contains("E2E_UNSET_KEY"), "{status}: {out}");
}

// ─── S4: values are taken as written ────────────────────────────────────────

#[tokio::test]
async fn a_master_key_of_digits_is_kept_as_written() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__MASTER_KEY", "0012345");
        cmd
    })
    .await
    .up("LITEGEN__MASTER_KEY=0012345");
    assert_eq!((keys_status(&server, "0012345").await, keys_status(&server, "12345").await), (200, 401));
}

// ─── S3: ambient AWS credentials ────────────────────────────────────────────

#[tokio::test]
async fn aws_credentials_in_the_environment_leave_local_storage_alone() {
    let dir = site(&[]);
    start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("AWS_ACCESS_KEY_ID", "AKIAEXAMPLE").env("AWS_SECRET_ACCESS_KEY", "x").env("AWS_SESSION_TOKEN", "y");
        cmd
    })
    .await
    .up("AWS_* beside local storage");
}

/// A bucket that takes every request (wiremock on 127.0.0.1).
async fn recording_bucket() -> MockServer {
    let bucket = MockServer::start().await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200)).mount(&bucket).await;
    bucket
}

/// After one image generation, which stores its result in `bucket`: the key
/// id that signed each request `bucket` got, in its address
/// (`X-Amz-Credential=<key id>/…`), or `unsigned`.
async fn key_ids_signing_an_upload(server: &Server, bucket: &MockServer) -> Vec<String> {
    let response = reqwest::Client::new()
        .post(format!("{}/v1/images/generations", server.base))
        .bearer_auth(MASTER)
        .json(&json!({ "model": "mock/image-gen", "prompt": "a red cube" }))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success(), "the generation failed ({}):\n{}", response.status(), server.log());
    let requests = bucket.received_requests().await.unwrap_or_default();
    assert!(requests.iter().any(|r| r.method.as_str() == "PUT"), "nothing was stored in the bucket:\n{}", server.log());
    requests
        .iter()
        .map(|r| {
            let credential = r.url.query_pairs().find(|(name, _)| name == "X-Amz-Credential").map(|(_, value)| value.into_owned());
            credential.map_or_else(|| "unsigned".to_string(), |c| c.split('/').next().unwrap_or_default().to_string())
        })
        .collect()
}

/// M1: the old example's blank keys, with `AWS_*` set beside them, leave the
/// AWS chain to sign, as a file with no key lines does (the first case, which
/// shows the chain's key reaches the bucket). Taken as the key, a blank key
/// signs every upload with an empty key id, which S3 refuses.
#[tokio::test]
async fn blank_s3_keys_in_the_file_leave_the_aws_chain_to_sign() {
    for (what, keys) in [("no key lines", ""), ("blank keys, as the old example wrote them", "    access_key_id: \"\"\n    secret_access_key: \"\"\n")] {
        let bucket = recording_bucket().await;
        let yaml = format!("image_storage:\n  backend: s3\n  s3:\n    bucket_name: bkt\n    endpoint_url: \"{}\"\n{keys}", bucket.uri());
        let dir = site(&[("litegen.yaml", &yaml)]);
        let server = start(dir.path(), |port| {
            let mut cmd = served(dir.path(), port);
            cmd.env("LITEGEN__PROVIDERS__MOCK__API_KEY", "")
                .env("AWS_ACCESS_KEY_ID", "AKIAE2ECHAIN")
                .env("AWS_SECRET_ACCESS_KEY", "e2e-chain-secret");
            cmd
        })
        .await
        .up(what);
        let ids = key_ids_signing_an_upload(&server, &bucket).await;
        assert!(ids.iter().all(|id| id == "AKIAE2ECHAIN"), "{what}: the bucket's requests were signed by {ids:?}, not the AWS chain's AKIAE2ECHAIN");
    }
}

// ─── S6: which of two settings wins ─────────────────────────────────────────

#[tokio::test]
async fn a_litegen_variable_beats_the_vendors_own() {
    let vendor = recording_vendor().await;
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__PROVIDERS__OPENAI__API_BASE", format!("{}/v1", vendor.uri()))
            .env("LITEGEN__PROVIDERS__OPENAI__API_KEY", "sk-explicit")
            .env("OPENAI_API_KEY", "sk-bare");
        cmd
    })
    .await
    .up("both OpenAI keys");
    assert_eq!(key_sent(&server, &vendor).await, "Bearer sk-explicit");
}

#[tokio::test]
async fn an_empty_vendor_variable_does_not_blank_a_configured_key() {
    // Compose passes an unset `${OPENAI_API_KEY:-}` as "".
    let dir = site(&[("litegen.yaml", "providers:\n  openai:\n    api_key: sk-yaml\n")]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("OPENAI_API_KEY", "");
        cmd
    })
    .await
    .up("an empty OPENAI_API_KEY");
    let models: Value = reqwest::Client::new()
        .get(format!("{}/v1/models?media_type=image", server.base))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let openai: Vec<&Value> = models["data"].as_array().unwrap().iter().filter(|m| m["provider"] == "openai").collect();
    assert!(!openai.is_empty(), "{models}");
    assert!(openai.iter().all(|m| m["is_available"] == true), "the file's key must still configure OpenAI: {openai:?}");
}

/// Guard: a vendor's variable still beats the file, which the example's
/// `api_key: ""  # or set OPENAI_API_KEY` relies on.
#[tokio::test]
async fn a_vendor_variable_beats_the_file() {
    let vendor = recording_vendor().await;
    let dir = site(&[("litegen.yaml", "providers:\n  openai:\n    api_key: sk-yaml\n")]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__PROVIDERS__OPENAI__API_BASE", format!("{}/v1", vendor.uri())).env("OPENAI_API_KEY", "sk-bare");
        cmd
    })
    .await
    .up("the file's key and the vendor's variable");
    assert_eq!(key_sent(&server, &vendor).await, "Bearer sk-bare");
}

/// Guard: a `.env` file still configures litegen, now that it is loaded
/// before the runtime starts.
#[tokio::test]
async fn a_dot_env_file_still_configures_litegen() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        std::fs::write(
            dir.path().join(".env"),
            format!("LITEGEN__SERVER__HOST=127.0.0.1  # don't open it\nLITEGEN__SERVER__PORT={port}\nLITEGEN__MASTER_KEY={MASTER}\nLITEGEN__PROVIDERS__MOCK__API_KEY=  # it's the mock's\n"),
        )
        .unwrap();
        command(dir.path())
    })
    .await
    .up("a .env file");
    assert_eq!((keys_status(&server, MASTER).await, keys_status(&server, "another").await), (200, 401), "its master key holds");
}

/// Guard: LITEGEN_ASSET_DIR beats the `LITEGEN__` form of the same setting,
/// so an image's `ENV LITEGEN__IMAGE_STORAGE__LOCAL_DIR` can't beat it.
#[tokio::test]
async fn litegen_asset_dir_beats_the_double_underscore_form() {
    let dir = site(&[]);
    let _server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__IMAGE_STORAGE__LOCAL_DIR", "a").env("LITEGEN_ASSET_DIR", "b");
        cmd
    })
    .await
    .up("both asset directories");
    assert!(dir.path().join("b").is_dir(), "LITEGEN_ASSET_DIR's directory was not used");
    assert!(!dir.path().join("a").exists(), "LITEGEN__IMAGE_STORAGE__LOCAL_DIR's directory was used");
}

// ─── S2: the database when no setting names one ─────────────────────────────

/// `served` with no database setting at all, so the built-in default applies.
fn on_the_default_database(dir: &Path, port: u16) -> Command {
    let mut cmd = served(dir, port);
    cmd.env_remove("LITEGEN__DATABASE_URL");
    cmd
}

/// The status of `POST /v1/keys` for a key named `name`.
async fn create_key(server: &Server, name: &str) -> u16 {
    let client = reqwest::Client::new();
    let response = client.post(format!("{}/v1/keys", server.base)).bearer_auth(MASTER).json(&json!({ "name": name })).send().await.unwrap();
    response.status().as_u16()
}

/// The names of the keys `GET /v1/keys` lists.
async fn key_names(server: &Server) -> Vec<String> {
    let client = reqwest::Client::new();
    let keys: Value = client.get(format!("{}/v1/keys", server.base)).bearer_auth(MASTER).send().await.unwrap().json().await.unwrap();
    keys["data"].as_array().unwrap_or_else(|| panic!("{keys}")).iter().filter_map(|k| k["name"].as_str().map(String::from)).collect()
}

#[tokio::test]
async fn a_first_start_with_no_database_setting_keeps_its_database_in_data() {
    // The Docker image's case too: /app is not writable there, /app/data is.
    let dir = site(&[]);
    let server = start(dir.path(), |port| on_the_default_database(dir.path(), port)).await.up("no database setting, in an empty directory");
    assert!(dir.path().join("data/litegen.db").is_file(), "the database is data/litegen.db");
    assert!(!dir.path().join("litegen.db").exists(), "and nothing is made beside it");
    assert_eq!(create_key(&server, "survives-restart").await, 201, "{}", server.log());
    drop(server);

    let server = start(dir.path(), |port| on_the_default_database(dir.path(), port)).await.up("the same directory again");
    assert!(key_names(&server).await.contains(&"survives-restart".to_string()), "the key is gone after a restart:\n{}", server.log());
}

#[tokio::test]
async fn a_litegen_db_left_by_the_old_default_is_still_used_and_named() {
    // The old default opened ./litegen.db, which a first start could not make:
    // whoever ran on it made the file. Moving the default must not leave it.
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__DATABASE_URL", "sqlite://litegen.db?mode=rwc");
        cmd
    })
    .await
    .up("on ./litegen.db");
    assert_eq!(create_key(&server, "from-before").await, 201, "{}", server.log());
    drop(server);

    let server = start(dir.path(), |port| on_the_default_database(dir.path(), port)).await.up("no database setting, beside ./litegen.db");
    let log = server.log();
    assert!(key_names(&server).await.contains(&"from-before".to_string()), "./litegen.db is no longer the database:\n{log}");
    assert!(!dir.path().join("data/litegen.db").exists(), "an empty data/litegen.db was made beside it");
    let names_both = |line: &str| line.contains("WARN") && line.contains("data/litegen.db") && line.matches("litegen.db").count() >= 2;
    assert!(log.lines().any(names_both), "no warning names litegen.db and data/litegen.db:\n{log}");
}

/// S2 fix-up M1: a URL meant for another database refuses to start, naming
/// only its scheme. sqlx reads such a URL as a SQLite file name, so with
/// `?mode=rwc`, the fix S2's errors offered, litegen made folders named after
/// its credentials and started on a new, empty SQLite database.
#[tokio::test]
async fn a_database_url_for_another_database_refuses_to_start_naming_only_its_scheme() {
    let dir = site(&[]);
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env_remove("LITEGEN__DATABASE_URL")
            .env("LITEGEN_DATABASE_URL", "postgresql+psycopg://u:s3cret-pw@db.example:5432/litegen?mode=rwc");
        cmd
    })
    .await
    .exited("a SQLAlchemy-style Postgres URL with ?mode=rwc");
    assert!(!status.success() && out.contains("`postgresql+psycopg`") && !out.contains("s3cret-pw"), "{status}: {out}");
    let made: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("postgresql+psycopg"))
        .collect();
    assert!(made.is_empty(), "made {made:?} in {}", dir.path().display());
}

// ─── LITEGEN__OWNER_EMAIL ───────────────────────────────────────────────────

/// Follow-up item 3 (2026-11-15): only LITEGEN__OWNER_EMAIL may claim the
/// first account, and signup takes only addresses, so one that isn't an
/// address would block the first signup for good. With no account yet,
/// litegen refuses to start; an address starts. Once accounts exist the
/// setting no longer applies: it starts and says so.
#[tokio::test]
async fn an_owner_email_that_is_not_an_address_refuses_to_start_before_the_first_signup() {
    let dir = site(&[]);
    let db = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__DATABASE_URL", &db).env("LITEGEN__OWNER_EMAIL", "admin");
        cmd
    })
    .await
    .exited("LITEGEN__OWNER_EMAIL=admin, no account yet");
    assert!(!status.success() && out.contains("LITEGEN__OWNER_EMAIL"), "{status}: {out}");

    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__DATABASE_URL", &db).env("LITEGEN__OWNER_EMAIL", "owner@example.com");
        cmd
    })
    .await
    .up("an address");
    let signed_up = reqwest::Client::new()
        .post(format!("{}/v1/auth/signup", server.base))
        .json(&json!({ "email": "owner@example.com", "password": "a-long-enough-password" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(signed_up.as_u16(), 200, "{}", server.log());
    drop(server);

    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__DATABASE_URL", &db).env("LITEGEN__OWNER_EMAIL", "admin");
        cmd
    })
    .await
    .up("LITEGEN__OWNER_EMAIL=admin once an account exists");
    let log = server.log();
    assert!(log.lines().any(|line| line.contains("WARN") && line.contains("LITEGEN__OWNER_EMAIL")), "no warning names it:\n{log}");
}

/// Review A7: the dev token flags are for local tests only (the reset one
/// hands any account's reset token to whoever asks), so they refuse to start
/// in hosted mode, on a bind other than loopback, or behind a public URL that
/// isn't loopback, naming the flag.
#[tokio::test]
async fn a_dev_token_flag_refuses_to_start_where_the_public_could_reach_it() {
    let dir = site(&[]);
    for (why, extra) in [
        ("hosted", ("LITEGEN__MODE", "hosted")),
        ("a public bind", ("LITEGEN__SERVER__HOST", "0.0.0.0")),
        ("a public URL", ("LITEGEN__SERVER__PUBLIC_BASE_URL", "https://app.example.com/api")),
    ] {
        let (status, out) = start(dir.path(), |port| {
            let mut cmd = served(dir.path(), port);
            cmd.env("LITEGEN__DEV__EXPOSE_RESET_TOKENS", "true").env(extra.0, extra.1);
            cmd
        })
        .await
        .exited(why);
        assert!(!status.success() && out.contains("FATAL") && out.contains("LITEGEN__DEV__EXPOSE_RESET_TOKENS"), "{why}: {status}: {out}");
    }
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__DEV__EXPOSE_RESET_TOKENS", "true");
        cmd
    })
    .await
    .up("single-tenant on loopback, for local tests");
    let log = server.log();
    assert!(log.lines().any(|line| line.contains("WARN") && line.contains("LITEGEN__DEV__EXPOSE_RESET_TOKENS")), "no warning names it:\n{log}");
}

/// Review A5: a single-tenant deployment with no account yet lets the first
/// signup claim its Owner; reachable from outside with no owner email set,
/// it says so at start.
#[tokio::test]
async fn an_open_first_signup_on_a_public_bind_is_named_at_start() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__SERVER__HOST", "0.0.0.0");
        cmd
    })
    .await
    .up("a public bind with a master key");
    let log = server.log();
    assert!(log.lines().any(|line| line.contains("WARN") && line.contains("LITEGEN__OWNER_EMAIL")), "no warning names it:\n{log}");
}

/// With no master key every anonymous request has full admin rights,
/// and a proxy on the same host sends the public to a loopback bind. So a
/// public URL refuses to start as a public bind does, unless the operator
/// opts in; and a start with no key says so every time.
#[tokio::test]
async fn no_master_key_behind_a_public_url_refuses_to_start() {
    let dir = site(&[]);
    let keyless = |port: u16| {
        let mut cmd = on_port(dir.path(), port);
        cmd.env("LITEGEN__SERVER__HOST", "127.0.0.1");
        cmd
    };
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = keyless(port);
        cmd.env("LITEGEN__SERVER__PUBLIC_BASE_URL", "https://app.example.com/api");
        cmd
    })
    .await
    .exited("no master key behind a public URL");
    assert!(!status.success() && out.contains("FATAL") && out.contains("LITEGEN__MASTER_KEY"), "{status}: {out}");
    assert!(out.contains("https://app.example.com/api"), "it says how the public gets in: {out}");
    assert!(!out.contains("LITEGEN__SERVER__HOST=127.0.0.1"), "a loopback bind is no way out: {out}");

    for (why, opted_in) in [("a public URL with LITEGEN__ALLOW_NO_AUTH", true), ("loopback only", false)] {
        let server = start(dir.path(), |port| {
            let mut cmd = keyless(port);
            if opted_in {
                cmd.env("LITEGEN__SERVER__PUBLIC_BASE_URL", "https://app.example.com/api").env("LITEGEN__ALLOW_NO_AUTH", "true");
            }
            cmd
        })
        .await
        .up(why);
        let log = server.log();
        assert!(
            log.lines().any(|line| line.contains("WARN") && line.contains("SECURITY") && line.contains("LITEGEN__MASTER_KEY")),
            "{why}: the log does not say that nothing is asked for a key:\n{log}"
        );
    }
}

/// A blank master key, as compose passes an unset variable, is no
/// key: litegen runs as it does without one, instead of asking every caller
/// for a key nobody has.
#[tokio::test]
async fn a_blank_master_key_is_no_master_key() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__MASTER_KEY", "  ");
        cmd
    })
    .await
    .up("a blank master key on loopback");
    let status = reqwest::get(format!("{}/v1/keys", server.base)).await.unwrap().status();
    assert_eq!(status.as_u16(), 200, "no key is asked for: {}", server.log());
}

/// A `.env` line litegen can't read would drop every variable after
/// it, `LITEGEN__STORAGE_ACCESS__MODE=private` among them. It refuses to
/// start, naming the file, the line and its variable, never what it holds.
#[tokio::test]
async fn a_dot_env_line_that_cannot_be_read_refuses_to_start() {
    let dir = site(&[(".env", "LITEGEN__MASTER_KEY=first\nNOTE=two words here\nLITEGEN__STORAGE_ACCESS__MODE=private\n")]);
    let (status, out) = start(dir.path(), |port| {
        let mut cmd = on_port(dir.path(), port);
        cmd.env("LITEGEN__SERVER__HOST", "127.0.0.1");
        cmd
    })
    .await
    .exited("a .env with an unquoted space");
    assert!(!status.success() && out.contains(".env, line 2: NOTE") && out.contains("single quotes"), "{status}: {out}");
    assert!(!out.contains("two words") && !out.contains("words here"), "the line's text stays out of it: {out}");
}

/// The first of two lines for one variable counts. A new key that somebody put
/// at the file's end did nothing, and nothing said so.
#[tokio::test]
async fn a_variable_that_stands_twice_in_the_env_file_is_said() {
    let twice = format!("LITEGEN__MASTER_KEY={MASTER}\nNOTE=one\nNOTE=one\nLITEGEN__MASTER_KEY=the-new-one\n");
    let dir = site(&[(".env", &twice)]);
    let server = start(dir.path(), |port| {
        let mut cmd = on_port(dir.path(), port);
        cmd.env("LITEGEN__SERVER__HOST", "127.0.0.1");
        cmd
    })
    .await
    .up("a .env that sets its key twice");
    assert_eq!((keys_status(&server, MASTER).await, keys_status(&server, "the-new-one").await), (200, 401));
    let log = server.log();
    assert!(log.contains(".env sets LITEGEN__MASTER_KEY more than once") && !log.contains("NOTE") && !log.contains("the-new-one"), "{log}");
}

/// A blank `RUST_LOG`, as compose passes an unset one, leaves the
/// configured level in force. It used to switch the whole log off.
#[tokio::test]
async fn a_blank_rust_log_leaves_the_configured_level_in_force() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("RUST_LOG", "").env("LITEGEN__OBSERVABILITY__LOG_LEVEL", "warn").env("LITEGEN__DEV__EXPOSE_RESET_TOKENS", "true");
        cmd
    })
    .await
    .up("a blank RUST_LOG");
    let log = server.log();
    assert!(log.contains("LITEGEN__DEV__EXPOSE_RESET_TOKENS"), "the warnings are gone from the log:\n{log}");
}

/// The file's routes are held to the rules `PUT /v1/admin/routes`
/// has: a strategy litegen doesn't know quietly meant `fallback`, and a
/// timeout of 0 answered 504 to every request.
#[tokio::test]
async fn a_route_in_the_file_that_cannot_work_refuses_to_start() {
    for (route, says) in [
        ("    strategy: weighted\n    deployments:\n      - provider: mock\n", "strategy"),
        ("    deployments:\n      - provider: mock\n        timeout_seconds: 0\n", "timeout_seconds"),
        ("    deployments:\n      - provider: opnai\n", "opnai"),
        ("    deployments: []\n", "deployment"),
    ] {
        let dir = site(&[("litegen.yaml", &format!("model_routes:\n  - model: mock/image-gen\n{route}"))]);
        let (status, out) = start(dir.path(), |port| served(dir.path(), port)).await.exited(route);
        assert!(!status.success() && out.contains("model_routes[0]") && out.contains(says), "{route}: {status}: {out}");
    }
}

/// A route in the file that names no model, or sends a vendor one it
/// doesn't have, is named at the start with the reason. It loaded, and said
/// nothing until the day it was needed.
#[tokio::test]
async fn a_route_in_the_file_that_names_no_model_is_warned_of() {
    let routes = "model_routes:\n  - model: gpt-image-2\n    deployments:\n      - provider: openai\n  - model: openai/gpt-image-2\n    deployments:\n      - provider: openai\n      - provider: bfl\n";
    let dir = site(&[("litegen.yaml", routes)]);
    let server = start(dir.path(), |port| served(dir.path(), port)).await.up("two routes that can't work");
    let log = server.log();
    let warned = |of: &str, says: &str| log.lines().any(|l| l.contains("WARN") && l.contains(of) && l.contains(says));
    assert!(warned("'gpt-image-2'", "openai/gpt-image-2"), "it names no model, and litegen can say which was meant:\n{log}");
    assert!(warned("'openai/gpt-image-2'", "bfl"), "a vendor without the model:\n{log}");
}

/// A URL can hold a credential (a signed link, an OAuth code, an
/// invitation's token), so no request's URL is logged at any level: its
/// method and the route it matched are.
#[tokio::test]
async fn a_debug_log_holds_no_requests_url() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("RUST_LOG", "debug");
        cmd
    })
    .await
    .up("RUST_LOG=debug");
    for path in ["/v1/models3d/assets/litegen/3d/g/model.glb?signature=s3cret-signature", "/v1/auth/invitations/s3cret-token", "/no/such/s3cret-path?code=s3cret-code"] {
        reqwest::get(format!("{}{path}", server.base)).await.unwrap();
    }
    let log = server.log();
    assert!(!log.contains("s3cret"), "{}", log.lines().filter(|l| l.contains("s3cret")).collect::<Vec<_>>().join("\n"));
    assert!(log.contains("/v1/auth/invitations/{token}"), "the route a request matched is there:\n{log}");
}

/// Settings the admin API stored that this version can't read are no
/// reason to start on the file's: `storage_access` may be `public` there.
#[tokio::test]
async fn stored_settings_that_cannot_be_read_refuse_to_start() {
    let dir = site(&[]);
    let db = format!("sqlite://{}/litegen.db?mode=rwc", dir.path().display());
    let on_db = |port: u16| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__DATABASE_URL", &db);
        cmd
    };
    let server = start(dir.path(), on_db).await.up("an empty database");
    let saved = reqwest::Client::new()
        .put(format!("{}/v1/admin/settings", server.base))
        .bearer_auth(MASTER)
        .json(&json!({ "storage_access_mode": "private" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(saved.as_u16(), 200, "{}", server.log());
    drop(server);
    start(dir.path(), on_db).await.up("settings it can read");

    let pool = sqlx::SqlitePool::connect(&db).await.unwrap();
    let changed = sqlx::query("UPDATE gateway_settings SET value_json = replace(value_json, 'private', 'vault')").execute(&pool).await.unwrap();
    assert_eq!(changed.rows_affected(), 1);
    pool.close().await;
    let (status, out) = start(dir.path(), on_db).await.exited("an access mode this version doesn't know");
    assert!(!status.success() && out.contains("FATAL") && out.contains("gateway_settings"), "{status}: {out}");
}
