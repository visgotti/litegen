//! What a start sets going and what a stop leaves behind, on the real binary:
//! `main.rs` alone does either, so no test of the library can miss it.

#[path = "harness/program.rs"]
mod program;

use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use program::*;
use serde_json::{json, Value};

/// litegen on `dir`'s own database and asset folder, with the mock vendor.
fn on_disk(dir: &Path, port: u16) -> Command {
    let mut cmd = served(dir, port);
    cmd.env("LITEGEN__DATABASE_URL", database(dir))
        .env("LITEGEN_ASSET_DIR", dir.join("assets"))
        .env("LITEGEN__SERVER__PUBLIC_BASE_URL", PUBLIC)
        .env("LITEGEN__PROVIDERS__MOCK__API_KEY", "");
    cmd
}

fn database(dir: &Path) -> String {
    format!("sqlite://{}/litegen.db?mode=rwc", dir.display())
}

/// What the stored files' URLs start with, on whatever port litegen runs.
const PUBLIC: &str = "http://localhost:9";

async fn call(server: &Server, method: &str, path: &str, body: Option<Value>) -> Value {
    let mut request = reqwest::Client::new().request(method.parse().unwrap(), format!("{}{path}", server.base)).bearer_auth(MASTER);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    let (status, text) = (answer.status(), answer.text().await.unwrap());
    assert!(status.is_success(), "{method} {path}: {status} {text}\n{}", server.log());
    serde_json::from_str(&text).unwrap()
}

/// A line gone from `main.rs` would leave each of these undone, with
/// every other test green: a finished job nobody asks about is collected, what
/// a crashed request held is given back, a deleted app's file goes, and so
/// does a file past its retention.
#[tokio::test]
async fn what_a_start_sets_going_needs_no_one_to_ask() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| on_disk(dir.path(), port)).await.up("an empty database");
    let key = call(&server, "POST", "/v1/keys", Some(json!({ "name": "held" }))).await["id"].as_str().unwrap().to_string();
    drop(server);

    let file = |name: &str| {
        let path = dir.path().join("assets/litegen/3d").join(name).join("model.glb");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"glTF").unwrap();
        path
    };
    let (orphan, old) = (file("of-a-deleted-app"), file("long-ago"));
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(400 * 86_400);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();
    let pool = sqlx::SqlitePool::connect(&database(dir.path())).await.unwrap();
    // Its generation says that its files are deleted: nobody wants this one.
    sqlx::query(
        "INSERT INTO generations (id, model, provider, media_type, status, created_at, files_deleted_at, files_deleted_reason) \
         VALUES ('long-ago', 'mock/mesh-3d', 'mock', 'model3d', 'completed', datetime('now', '-400 days'), datetime('now', '-390 days'), 'retention')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let at = |ago: &str| format!("strftime('%Y-%m-%d %H:%M:%f', 'now', '-{ago}')");
    sqlx::query(&format!(
        "INSERT INTO reservations (id, holder, target, entity_id, amount, created_at, expires_at) \
         VALUES ('r-1', 'a-replica-that-died', 'api_key', ?, 2.5, {}, {})",
        at("10 minutes"),
        at("5 minutes"),
    ))
    .bind(&key)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(&format!(
        "INSERT INTO tenant_file_deletions (scope, tenant_id, generation_id, url, next_attempt_at, created_at) \
         VALUES ('app', 'app-gone', 'g-1', ?, {0}, {0})",
        at("1 minutes"),
    ))
    .bind(format!("{PUBLIC}/v1/models3d/assets/litegen/3d/of-a-deleted-app/model.glb"))
    .execute(&pool)
    .await
    .unwrap();
    let held: f64 = sqlx::query_scalar("SELECT tokens_used FROM api_keys WHERE id = ?").bind(&key).fetch_one(&pool).await.unwrap();
    assert_eq!(held, 2.5, "the reservation holds its amount until it is given back");
    pool.close().await;

    let server = start(dir.path(), |port| on_disk(dir.path(), port)).await.up("a database with work in it");
    let job = call(&server, "POST", "/v1/videos/generations", Some(json!({ "model": "mock/visual-video-gen", "prompt": "a fox" }))).await;
    let job = job["id"].as_str().unwrap().to_string();
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        // Read from the database: neither asks the vendor.
        let status = call(&server, "GET", &format!("/v1/generations/{job}"), None).await["status"].clone();
        let held = call(&server, "GET", &format!("/v1/keys/{key}"), None).await["tokens_used"].as_f64();
        let left = (status.as_str() != Some("completed"), held != Some(0.0), orphan.exists(), old.exists());
        if left == (false, false, false, false) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "still to do: collect the job {}, give back what was held {}, delete the deleted app's file {}, delete the old file {}\n{}",
            left.0,
            left.1,
            left.2,
            left.3,
            server.log()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Give `path` the date it would have if it were `days` old.
fn aged(path: &Path, days: u64) {
    let then = std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(then).unwrap();
}

/// Every start deleted each file over a week old from litegen's own disk, whatever time somebody had set. What a generation still
/// names is not the disk's to throw away, and neither is what a database knows nothing of: litegen may have been started
/// on another one by mistake.
#[tokio::test]
async fn a_start_deletes_no_file_that_somebody_may_still_want() {
    let dir = site(&[]);
    let server = start(dir.path(), |port| on_disk(dir.path(), port)).await.up("an empty database");
    call(&server, "PUT", "/v1/admin/settings", Some(json!({ "storage_access_retention_days": 365 }))).await;
    let made = call(&server, "POST", "/v1/images/generations", Some(json!({ "model": "mock/image-gen", "prompt": "a fox" }))).await;
    let id = made["id"].as_str().unwrap().to_string();
    drop(server);

    let images = dir.path().join("assets/litegen/images");
    let picture = std::fs::read_dir(images.join(&id)).unwrap().next().unwrap().unwrap().path();
    aged(&picture, 8);
    let file = |folder: &str| {
        let path = images.join(folder).join("image_0.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
        path
    };
    // Of the same generation, and named by nobody: what a delivery that was cut left.
    let stray = images.join(&id).join("image_9.png");
    std::fs::write(&stray, b"x").unwrap();
    aged(&stray, 8);
    let unknown = file("litegen-img-of-another-database");
    aged(&unknown, 400);

    let server = start(dir.path(), |port| on_disk(dir.path(), port)).await.up("a disk with files on it");
    let deadline = Instant::now() + Duration::from_secs(40);
    while stray.exists() {
        assert!(Instant::now() < deadline, "the stray file is still there:\n{}", server.log());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The sweep that took it has looked at the others too, or is about to.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(picture.exists(), "365 days are set:\n{}", server.log());
    assert!(unknown.exists(), "nobody here can say whose it is:\n{}", server.log());
    let answer = reqwest::Client::new().get(format!("{}/v1/generations/{id}/assets/0", server.base)).bearer_auth(MASTER).send().await.unwrap();
    assert_eq!(answer.status(), 200, "it can still be fetched");
}

/// Nobody is surprised by the week: a start says how long the disk keeps a file, and what to set.
#[tokio::test]
async fn a_start_says_how_long_its_own_disk_keeps_a_file() {
    let told = async |env: &[(&str, &str)]| {
        let dir = site(&[]);
        let server = start(dir.path(), |port| {
            let mut cmd = on_disk(dir.path(), port);
            cmd.env("RUST_LOG", "info").envs(env.iter().copied());
            cmd
        })
        .await
        .up("a gateway on its own disk");
        let lines: Vec<String> = server.log().lines().filter(|line| line.contains("retention_days")).map(str::to_string).collect();
        (lines, dir.path().join("assets").display().to_string())
    };
    let (lines, assets) = told(&[]).await;
    let [line] = &lines[..] else { panic!("told once: {lines:?}") };
    assert!(line.contains("7 days") && line.contains(&assets) && line.contains("LITEGEN_ASSET_RETENTION_DAYS") && line.contains("bucket"), "{line}");
    let (lines, _) = told(&[("LITEGEN__STORAGE_ACCESS__RETENTION_DAYS", "0")]).await;
    assert!(!lines.iter().any(|line| line.contains("7 days")), "somebody set a time: {lines:?}");
}

/// A gateway on the files in `dir`, and the lines of its start's log that name the setting which holds an organization back.
async fn told_of_the_default(dir: &Path, env: &[(&str, &str)]) -> (Server, Vec<String>) {
    let server = start(dir, |port| {
        let mut cmd = on_disk(dir, port);
        cmd.env("LITEGEN__SECRETS_KEY", "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=").envs(env.iter().copied());
        cmd
    })
    .await
    .up("a gateway");
    let told = server.log().lines().filter(|line| line.contains("default_org_max_budget_usd")).map(str::to_string).collect();
    (server, told)
}

const HOSTED: (&str, &str) = ("LITEGEN__MODE", "hosted");
const VENDOR_KEY: (&str, &str) = ("OPENAI_API_KEY", "sk-nothing-is-called");
const NO_PASSWORDS: (&str, &str) = ("LITEGEN__AUTH__ALLOW_PASSWORD", "false");

/// Everybody may sign up to a hosted gateway, and generates on its vendor keys: with nothing to hold them there, the operator is told
/// so, once, and by which setting.
#[tokio::test]
async fn a_start_says_that_whoever_signs_up_can_spend_without_end() {
    let dir = site(&[]);
    let (open, told) = told_of_the_default(dir.path(), &[HOSTED, VENDOR_KEY]).await;
    let [line] = &told[..] else { panic!("told once: {}", open.log()) };
    assert!(line.contains("WARN") && line.contains("openai") && !line.contains("mock") && !line.contains("sk-nothing"), "{line}");
    call(&open, "PUT", "/v1/admin/settings", Some(json!({ "default_org_max_budget_usd": 5 }))).await;
    drop(open);
    assert_eq!(told_of_the_default(dir.path(), &[HOSTED, VENDOR_KEY]).await.1, Vec::<String>::new(), "it has a default now");
}

/// Without passwords, whoever signs in with GitHub or Google for the first time signs up.
#[tokio::test]
async fn a_start_counts_a_sign_in_with_github_as_a_sign_up() {
    let dir = site(&[]);
    let github = [("LITEGEN__OAUTH__GITHUB__CLIENT_ID", "id"), ("LITEGEN__OAUTH__GITHUB__CLIENT_SECRET", "not-a-secret")];
    let (server, told) = told_of_the_default(dir.path(), &[HOSTED, VENDOR_KEY, NO_PASSWORDS, github[0], github[1]]).await;
    assert_eq!(told.len(), 1, "{}", server.log());
}

/// Nothing to say where there is nothing to spend, where the only organization is the operator's own, and where nobody can sign up.
#[tokio::test]
async fn a_start_is_quiet_about_a_gateway_nobody_can_spend_on() {
    for quiet in [&[HOSTED][..], &[VENDOR_KEY][..], &[HOSTED, VENDOR_KEY, NO_PASSWORDS][..]] {
        assert_eq!(told_of_the_default(site(&[]).path(), quiet).await.1, Vec::<String>::new(), "{quiet:?}");
    }
}

/// Nor does the disk of a replica that keeps its files in a bucket,
/// where nothing else sweeps what a killed run left on its way there.
#[tokio::test]
async fn a_start_in_s3_mode_sweeps_what_a_killed_run_left() {
    let dir = site(&[]);
    let left_behind = dir.path().join("assets/litegen/.spool/litegen-video-killed.part");
    std::fs::create_dir_all(left_behind.parent().unwrap()).unwrap();
    std::fs::write(&left_behind, b"half a video").unwrap();
    let yesterday = std::time::SystemTime::now() - Duration::from_secs(86_400);
    std::fs::File::options().write(true).open(&left_behind).unwrap().set_modified(yesterday).unwrap();
    let server = start(dir.path(), |port| {
        let mut cmd = on_disk(dir.path(), port);
        cmd.env("LITEGEN__IMAGE_STORAGE__BACKEND", "s3")
            .env("LITEGEN_S3_BUCKET", "none")
            .env("LITEGEN_S3_REGION", "us-east-1")
            .env("LITEGEN_S3_ENDPOINT_URL", "http://127.0.0.1:1")
            .env("LITEGEN_S3_ACCESS_KEY_ID", "none")
            .env("LITEGEN_S3_SECRET_ACCESS_KEY", "none");
        cmd
    })
    .await
    .up("a bucket nobody asks for anything");
    let deadline = Instant::now() + Duration::from_secs(20);
    while left_behind.exists() {
        assert!(Instant::now() < deadline, "still there:\n{}", server.log());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A start that is refused has taken no work. A job it had claimed
/// waited half a minute for another replica, a webhook a minute, and an
/// orchestrator that kept restarting it kept both waiting.
#[cfg(unix)]
#[tokio::test]
async fn a_start_that_is_refused_has_claimed_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = site(&[("hook.py", ""), ("slow.sh", "#!/bin/sh\nsleep 3\nexit 1\n")]);
    std::fs::set_permissions(dir.path().join("slow.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut server = start(dir.path(), |port| on_disk(dir.path(), port)).await.up("an empty database");
    // It runs until it is cancelled.
    call(&server, "POST", "/v1/videos/generations", Some(json!({ "model": "mock/held-video", "prompt": "a fox" }))).await;
    server.terminate();
    assert!(server.exited(Duration::from_secs(30)).await.success());

    let claimed = async || {
        let pool = sqlx::SqlitePool::connect(&database(dir.path())).await.unwrap();
        let claimed: (i64, i64) = sqlx::query_as("SELECT COUNT(*), COUNT(poll_claimed_by) FROM generations").fetch_one(&pool).await.unwrap();
        pool.close().await;
        claimed
    };
    assert_eq!(claimed().await, (1, 0), "a stop gives its claims back");
    std::fs::write(dir.path().join("litegen.yaml"), format!("hooks:\n  - path: hook.py\n    command: {}/slow.sh\n", dir.path().display())).unwrap();
    let (status, out) = start(dir.path(), |port| on_disk(dir.path(), port)).await.exited("a hook that doesn't load");
    assert!(!status.success() && out.contains("hook.py"), "{status}: {out}");
    assert_eq!(claimed().await, (1, 0), "nor does a refused start hold one");
}

/// With `server.drain_delay_secs`, a stop first says so on
/// `/health/ready` and goes on serving, new connections too, so a load
/// balancer can take the replica out before it refuses any.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_is_told_to_the_balancer_before_connections_are_refused() {
    let dir = site(&[]);
    let mut server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("LITEGEN__SERVER__DRAIN_DELAY_SECS", "4");
        cmd
    })
    .await
    .up("a drain delay");
    // Each request on a connection of its own.
    let client = reqwest::Client::builder().pool_max_idle_per_host(0).timeout(Duration::from_secs(2)).build().unwrap();
    let status = async |path: &str| client.get(format!("{}{path}", server.base)).send().await.map(|r| r.status().as_u16()).map_err(|e| e.to_string());
    assert_eq!(status("/health/ready").await, Ok(200));
    let told = Instant::now();
    server.terminate();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(status("/health/ready").await, Ok(503), "it says that it is stopping");
    assert_eq!(status("/health/live").await, Ok(200), "and serves meanwhile");
    assert!(server.exited(Duration::from_secs(30)).await.success());
    assert!(told.elapsed() >= Duration::from_secs(4), "it waited {:?}", told.elapsed());
}

/// The traces of the last requests leave before litegen does. They
/// wait up to five seconds to be sent, and a stop threw them away.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_sends_the_traces_still_waiting() {
    // A collector that keeps what it is sent, and hangs up once it has the
    // span it is here for.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let collector = format!("http://{}", listener.local_addr().unwrap());
    let sent = Arc::new(Mutex::new(Vec::<u8>::new()));
    let holds = |sent: &Mutex<Vec<u8>>, text: &str| sent.lock().unwrap().windows(text.len()).any(|part| part == text.as_bytes());
    std::thread::spawn({
        let sent = sent.clone();
        move || {
            for mut tcp in listener.incoming().flatten() {
                let mut buffer = [0u8; 16 * 1024];
                while let Ok(n @ 1..) = std::io::Read::read(&mut tcp, &mut buffer) {
                    sent.lock().unwrap().extend_from_slice(&buffer[..n]);
                    if holds(&sent, "/v1/auth/config") {
                        break;
                    }
                }
            }
        }
    });
    let dir = site(&[]);
    let mut server = start(dir.path(), |port| {
        let mut cmd = served(dir.path(), port);
        cmd.env("OTEL_EXPORTER_OTLP_ENDPOINT", &collector).env("RUST_LOG", "litegen=debug");
        cmd
    })
    .await
    .up("a trace collector");
    assert!(reqwest::get(format!("{}/v1/auth/config", server.base)).await.unwrap().status().is_success());
    server.terminate();
    assert!(server.exited(Duration::from_secs(40)).await.success(), "{}", server.log());
    assert!(holds(&sent, "service.name") && holds(&sent, "/v1/auth/config"), "the last request's trace never came:\n{}", server.log());
}
