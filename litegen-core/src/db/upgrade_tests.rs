//! What an upgrade does to a database that is in use, from migration 047 on.

/// The migrations of `$migrations`, those before `$first` alone.
macro_rules! until {
    ($migrations:literal, $first:literal) => {{
        let mut before = sqlx::migrate!($migrations);
        before.migrations = std::borrow::Cow::Owned(before.migrations.iter().filter(|m| m.version < 20240101000000 + $first).cloned().collect());
        before
    }};
}

/// `(scope, tenant, generation, URL, bytes of an upload)`, and the key 047 gives it.
type FileBefore047 = (&'static str, &'static str, &'static str, &'static str, &'static str, Option<&'static str>);
/// Files waiting to be deleted when 047 comes. A deleted org's uploads are filed under the org, and stored under the app they were
/// sent to.
const FILES_BEFORE_047: [FileBefore047; 3] = [
    ("app", "app-1", "up-1", "https://litegen.example/v1/models3d/assets/litegen/uploads/app/app-1/up-1", "12", Some("litegen/uploads/app/app-1/up-1")),
    ("org", "org-1", "up-2", "https://files.example/litegen/uploads/app/app-2/up-2", "34", Some("litegen/uploads/app/app-2/up-2")),
    ("org", "org-1", "gen-1", "https://files.example/litegen/images/one.png", "NULL", None),
];

/// Runs the migrations before 047, puts [`FILES_BEFORE_047`] in and runs the rest: the key of each file, in their order.
macro_rules! keys_after_047 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 47).run(&pool).await.expect("the migrations before 047");
        for (scope, tenant, generation, url, bytes, _) in FILES_BEFORE_047 {
            let row = format!("INSERT INTO tenant_file_deletions (scope, tenant_id, generation_id, url, size_bytes, next_attempt_at, created_at) VALUES ('{scope}', '{tenant}', '{generation}', '{url}', {bytes}, '2026-12-25 00:00:00', '2026-12-25 00:00:00')");
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("047 and those after it");
        let keys: Vec<Option<String>> = sqlx::query_scalar("SELECT object_key FROM tenant_file_deletions ORDER BY id").fetch_all(&pool).await.unwrap();
        pool.close().await;
        keys
    }};
}

/// Entries of the audit log when 054 comes, `(id, action, after_json)`: a cancel's held the job's whole row, prompt and all. One
/// that says no more than what became of the job is of this version: the runbook has 054's statements run once more after it.
const ENTRIES_BEFORE_054: [(&str, &str, &str); 3] = [
    ("a-cancel", "generation.cancel", r#"{"status":"cancelled","metadata":{"request":{"prompt":"a secret garden"}}}"#),
    ("b-links", "generation.revoke_links", r#"{"links_revoked_at":"2026-12-01T00:00:00Z"}"#),
    ("c-cancel", "generation.cancel", r#"{"status":"cancelled","cost_usd":0.0,"vendor_cancelled":true}"#),
];

/// Runs the migrations before 054, puts [`ENTRIES_BEFORE_054`] in and runs the rest: what is left of each.
macro_rules! entries_after_054 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 54).run(&pool).await.expect("the migrations before 054");
        for (id, action, after) in ENTRIES_BEFORE_054 {
            let row = format!("INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('{id}', 'ann', '{action}', 'generation', 'g', '{after}', '2026-12-01 00:00:00')");
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("054 and those after it");
        let left: Vec<Option<String>> = sqlx::query_scalar("SELECT after_json FROM audit_log ORDER BY id").fetch_all(&pool).await.unwrap();
        pool.close().await;
        left
    }};
}

#[tokio::test]
async fn a_cancelled_jobs_prompt_is_out_of_the_audit_log_after_the_upgrade() {
    let want = [None, Some(ENTRIES_BEFORE_054[1].2.to_string()), Some(ENTRIES_BEFORE_054[2].2.to_string())];
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(entries_after_054!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), want, "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let left = entries_after_054!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(left, want, "postgres");
}

/// An org with an app and a key, their budgets and webhooks, and what the deletes of others left behind until 047.
const BESIDE_THE_LEFT_BEHIND: [&str; 15] = [
    "INSERT INTO organizations (id, name, slug) VALUES ('org-1', 'One', 'one')",
    "INSERT INTO applications (id, org_id, name, slug) VALUES ('app-1', 'org-1', 'App', 'app')",
    "INSERT INTO api_keys (id, name, key_hash, key_prefix, org_id, app_id) VALUES ('key-1', 'k', 'h', 'lg', 'org-1', 'app-1')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('org', 'org-1', 'org-1')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('app', 'app-1', 'org-1')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('key', 'key-1', 'org-1')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('end_user', 'org-1/ann', 'org-1')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('org', 'gone', 'gone')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('end_user', 'gone/ann', 'gone')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('app', 'app-gone', 'org-1')",
    "INSERT INTO entity_limits (entity_type, entity_id, org_id) VALUES ('key', 'key-gone', 'org-1')",
    "INSERT INTO webhook_outbox (id, generation_id, key_id, next_attempt_at, created_at) VALUES ('o-1', 'g-1', 'key-1', '2026-12-01 00:00:00', '2026-12-01 00:00:00')",
    "INSERT INTO webhook_outbox (id, generation_id, key_id, next_attempt_at, created_at) VALUES ('o-2', 'g-2', 'key-gone', '2026-12-01 00:00:00', '2026-12-01 00:00:00')",
    "INSERT INTO webhook_deliveries (id, key_id, generation_id, url, attempt_number, success, payload_json) VALUES ('d-1', 'key-1', 'g-1', 'https://hooks.example', 1, 1, '{}')",
    "INSERT INTO webhook_deliveries (id, key_id, generation_id, url, attempt_number, success, payload_json) VALUES ('d-2', 'key-gone', 'g-2', 'https://hooks.example', 1, 1, '{}')",
];

/// Runs the migrations before 047, puts [`BESIDE_THE_LEFT_BEHIND`] in and runs the rest: which budgets, deliveries and attempts stay.
macro_rules! what_stays_after_047 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 47).run(&pool).await.expect("the migrations before 047");
        for row in BESIDE_THE_LEFT_BEHIND {
            sqlx::query(row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("047 and those after it");
        let mut stays: Vec<String> = Vec::new();
        for ids in ["SELECT entity_id FROM entity_limits", "SELECT id FROM webhook_outbox", "SELECT id FROM webhook_deliveries"] {
            stays.extend(sqlx::query_scalar::<_, String>(ids).fetch_all(&pool).await.unwrap());
        }
        pool.close().await;
        stays.sort();
        stays
    }};
}

#[tokio::test]
async fn the_upgrade_clears_what_deleted_orgs_left_and_nothing_else() {
    let want = ["app-1", "d-1", "key-1", "o-1", "org-1", "org-1/ann"];
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(what_stays_after_047!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), want, "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let stays = what_stays_after_047!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(stays, want, "postgres");
}

/// Generations whose webhooks were sent before 054: `(id, why its files are gone, whether somebody deleted it)`. One whose files its
/// app's retention had taken before it was deleted keeps that reason.
const SENT_BEFORE_054: [(&str, &str, bool); 4] =
    [("deleted", "'deleted'", true), ("expired, then deleted", "'retention'", true), ("expired", "'retention'", false), ("there", "NULL", false)];

/// Runs the migrations before 054, puts [`SENT_BEFORE_054`] in and runs the rest: whose copies are left as they were, in the
/// deliveries, then in the attempts. One that this version's delete has cleaned stays as well: the runbook has 054's statements
/// run once more after it.
macro_rules! prompts_after_054 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 54).run(&pool).await.expect("the migrations before 054");
        let sent = r#"{"status":"completed","metadata":{"request":{"prompt":"a secret garden"}}}"#;
        let mut rows = vec!["INSERT INTO api_keys (id, name, key_hash, key_prefix) VALUES ('key-1', 'k', 'h', 'lg')".to_string()];
        for (id, reason, deleted) in SENT_BEFORE_054 {
            rows.push(format!("INSERT INTO generations (id, model, provider, status, files_deleted_reason) VALUES ('{id}', 'm', 'mock', 'completed', {reason})"));
            rows.push(format!("INSERT INTO webhook_outbox (id, generation_id, key_id, payload_json, next_attempt_at, created_at) VALUES ('o {id}', '{id}', 'key-1', '{sent}', '2026-12-01 00:00:00', '2026-12-01 00:00:00')"));
            rows.push(format!("INSERT INTO webhook_deliveries (id, key_id, generation_id, url, attempt_number, success, payload_json) VALUES ('d {id}', 'key-1', '{id}', 'https://hooks.example', 1, 1, '{sent}')"));
            if deleted {
                rows.push(format!("INSERT INTO audit_log (id, actor_label, action, target_type, target_id, created_at) VALUES ('a {id}', 'ann', 'generation.delete', 'generation', '{id}', '2026-12-01 00:00:00')"));
            }
        }
        let cleaned = r#"{"status":"completed","metadata":{}}"#;
        rows.push(format!("INSERT INTO webhook_deliveries (id, key_id, generation_id, url, attempt_number, success, payload_json) VALUES ('d cleaned', 'key-1', 'deleted', 'https://hooks.example', 1, 1, '{cleaned}')"));
        for row in rows {
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("054 and those after it");
        let mut kept: Vec<String> = Vec::new();
        for ids in ["SELECT id FROM webhook_outbox WHERE payload_json <> '{}' ORDER BY id", "SELECT id FROM webhook_deliveries WHERE payload_json <> '{}' ORDER BY id"] {
            kept.extend(sqlx::query_scalar::<_, String>(ids).fetch_all(&pool).await.unwrap());
        }
        pool.close().await;
        kept
    }};
}

#[tokio::test]
async fn what_webhooks_sent_of_deleted_generations_is_empty_after_the_upgrade() {
    let want = ["o expired", "o there", "d cleaned", "d expired", "d there"];
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(prompts_after_054!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), want, "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let kept = prompts_after_054!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(kept, want, "postgres");
}

/// An empty database on the test server: the server, its name and its URL.
pub(crate) async fn empty_database(url: &str) -> (sqlx::PgPool, String, String) {
    let server = sqlx::PgPool::connect(url).await.expect("connect to the test Postgres");
    let name = format!("litegen_upgrade_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {name}")).execute(&server).await.expect("create a scratch database");
    let mut own = reqwest::Url::parse(url).expect("LITEGEN_PG_TEST_URL is a URL");
    own.set_path(&format!("/{name}"));
    (server, name, own.to_string())
}

pub(crate) async fn drop_database(server: &sqlx::PgPool, name: &str) {
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)")).execute(server).await.expect("drop the scratch database");
}

#[tokio::test]
async fn an_upload_waiting_to_be_deleted_is_found_after_the_upgrade() {
    let want: Vec<Option<String>> = FILES_BEFORE_047.iter().map(|f| f.5.map(str::to_string)).collect();
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(keys_after_047!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), want, "sqlite");

    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let keys = keys_after_047!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(keys, want, "postgres");
}

/// Whether the upgrade comes to wait for `table`, which `caller` keeps an eye on.
async fn stands_at(caller: &mut sqlx::PgConnection, table: &str) -> bool {
    let waiting = format!("SELECT COUNT(*) FROM pg_locks WHERE NOT granted AND relation = '{table}'::regclass");
    for _ in 0..1000 {
        if sqlx::query_scalar::<_, i64>(&waiting).fetch_one(&mut *caller).await.unwrap() > 0 {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    false
}

/// A replica of the version before goes on writing while a newer one upgrades, and has one row in hand when it wants the next. A
/// step of the upgrade that has written the running jobs' rows may want nothing more, or each could wait for the other, until
/// Postgres stops one: the job's write, or the upgrade.
#[tokio::test]
async fn a_running_jobs_write_and_the_upgrade_never_wait_for_each_other() {
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let pool = sqlx::postgres::PgPoolOptions::new().max_connections(4).connect(&own).await.unwrap();
    until!("./migrations/postgres", 51).run(&pool).await.expect("the migrations before 051");
    for (id, status) in [("done", "completed"), ("running", "processing")] {
        for row in [
            format!("INSERT INTO request_logs (id, model, provider, status, user_id) VALUES ('{id}', 'm', 'mock', '{status}', 'ann')"),
            format!("INSERT INTO generations (id, model, provider, status) VALUES ('{id}', 'm', 'mock', '{status}')"),
        ] {
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
    }

    let mut old_replica = pool.begin().await.unwrap();
    sqlx::query("UPDATE generations SET progress = 100 WHERE id = 'done'").execute(&mut *old_replica).await.unwrap();
    let upgrade = tokio::spawn({
        let pool = pool.clone();
        async move { sqlx::migrate!("./migrations/postgres").run(&pool).await }
    });
    let stands = stands_at(&mut pool.acquire().await.unwrap(), "generations").await;
    let moved = sqlx::query("UPDATE generations SET progress = 50 WHERE id = 'running'").execute(&mut *old_replica).await;
    let written = old_replica.commit().await;
    let upgraded = upgrade.await.unwrap();
    pool.close().await;
    drop_database(&server, &name).await;

    assert!(stands, "the upgrade never came to the table");
    assert_eq!(moved.expect("the running job moves on").rows_affected(), 1);
    written.expect("both rows are written");
    upgraded.expect("the upgrade, once they are");
}

/// The same between tables: a step that builds indexes has one table, whose writers wait, and writes no rows. No table then waits
/// for another's build either.
#[test]
fn a_step_that_builds_indexes_has_one_table_and_writes_no_rows() {
    for step in sqlx::migrate!("./migrations/postgres").migrations.iter().filter(|m| m.version >= 20240101000049) {
        let sql: Vec<&str> = step.sql.lines().filter(|line| !line.trim_start().starts_with("--")).collect();
        let sql = sql.join("\n");
        let tables: std::collections::BTreeSet<&str> =
            sql.split("INDEX IF NOT EXISTS").skip(1).filter_map(|s| s.split(" ON ").nth(1)?.split('(').next()).collect();
        let writes = ["UPDATE ", "DELETE FROM ", "INSERT INTO "].iter().any(|word| sql.contains(word));
        assert!(tables.len() <= 1 && !(writes && tables.len() == 1), "{}: indexes on {tables:?}, rows written too: {writes}", step.version);
    }
}

/// 047 changes `generations`, which nothing can read until its transaction ends. Going through the whole log took a million jobs
/// ten seconds of that, and their callers waited: it is a migration of its own now. Here the log can't be read for as long as the
/// test holds it, so the upgrade stands where it first needs it.
#[tokio::test]
async fn jobs_are_read_and_moved_on_while_the_upgrade_goes_through_the_log() {
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let pool = sqlx::postgres::PgPoolOptions::new().max_connections(4).connect(&own).await.unwrap();
    until!("./migrations/postgres", 47).run(&pool).await.expect("the migrations before 047");
    for (id, status) in [("running", "processing"), ("done", "completed")] {
        for row in [
            format!("INSERT INTO request_logs (id, model, provider, status, user_id) VALUES ('{id}', 'm', 'mock', '{status}', 'ann')"),
            format!("INSERT INTO generations (id, model, provider, status) VALUES ('{id}', 'm', 'mock', '{status}')"),
        ] {
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
    }

    let mut log = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE request_logs IN ACCESS EXCLUSIVE MODE").execute(&mut *log).await.unwrap();
    let upgrade = tokio::spawn({
        let pool = pool.clone();
        async move { sqlx::migrate!("./migrations/postgres").run(&pool).await }
    });
    let mut caller = pool.acquire().await.unwrap();
    sqlx::query("SET lock_timeout = '2s'").execute(&mut *caller).await.unwrap();
    let stands = stands_at(&mut caller, "request_logs").await;
    let read = sqlx::query_scalar::<_, String>("SELECT status FROM generations WHERE id = 'running'").fetch_one(&mut *caller).await;
    let moved = sqlx::query("UPDATE generations SET progress = 50 WHERE id = 'running'").execute(&mut *caller).await;
    log.rollback().await.unwrap();
    let upgraded = upgrade.await.unwrap();
    let made: Vec<(String, Option<String>)> = match &upgraded {
        Ok(()) => sqlx::query_as("SELECT id, user_id FROM generations ORDER BY id").fetch_all(&pool).await.unwrap(),
        Err(_) => Vec::new(),
    };
    drop(caller);
    pool.close().await;
    drop_database(&server, &name).await;

    assert!(stands, "the upgrade never came to the log");
    assert_eq!(read.expect("a job is read meanwhile"), "processing");
    assert_eq!(moved.expect("a running job moves on meanwhile").rows_affected(), 1);
    upgraded.expect("the upgrade, once the log can be read");
    let ann = |id: &str| (id.to_string(), Some("ann".to_string()));
    assert_eq!(made, [ann("done"), ann("running")], "and every job then has its maker");
}

/// Runs the migrations before 058, puts a budget in and runs the rest: whose it is then.
macro_rules! budgets_after_058 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 58).run(&pool).await.expect("the migrations before 058");
        sqlx::query("INSERT INTO entity_limits (entity_type, entity_id, org_id, max_budget_usd, spend_usd) VALUES ('end_user', 'o:ann', 'o', 5, 2)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::migrate!($migrations).run(&pool).await.expect("058 and those after it");
        let kept: (f64, f64, bool) = sqlx::query_as("SELECT max_budget_usd, spend_usd, follows_default FROM entity_limits").fetch_one(&pool).await.unwrap();
        pool.close().await;
        kept
    }};
}

/// A budget from before may be a copy of the default an end user was given at first sight, or one somebody set. Nothing tells which, so
/// none is taken for a copy, which the next change of the default would write over.
#[tokio::test]
async fn a_budget_from_before_058_follows_no_default() {
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(budgets_after_058!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), (5.0, 2.0, false), "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let kept = budgets_after_058!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(kept, (5.0, 2.0, false), "postgres");
}

/// Budgets when 069 comes: `(whose, their window, when it was made, when it ends, the day it goes by from then on)`.
const BUDGETS_BEFORE_069: [(&str, &str, &str, &str, Option<i32>); 6] = [
    ("moved to the 28th", "1mo", "2026-01-31T09:00:00.250+00:00", "2026-03-28T09:00:00.250+00:00", Some(31)),
    ("still on its day", "3mo", "2026-01-30T09:00:00.250+00:00", "2026-04-30T09:00:00.250+00:00", Some(30)),
    ("begun anew on the 28th", "1mo", "2026-01-31T09:00:00.250+00:00", "2026-03-28T10:30:00.500+00:00", None),
    ("of a day every month has", "1mo", "2026-01-15T09:00:00.250+00:00", "2026-03-15T09:00:00.250+00:00", None),
    ("of days", "30d", "2026-01-31T09:00:00.250+00:00", "2026-04-01T09:00:00.250+00:00", None),
    ("for good", "", "2026-01-31T09:00:00.250+00:00", "", None),
];

/// Runs the migrations before 068, puts [`BUDGETS_BEFORE_069`] in and runs the rest: the day of each.
macro_rules! days_after_069 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 68).run(&pool).await.expect("the migrations before 068");
        let or_null = |text: &str| if text.is_empty() { "NULL".to_string() } else { format!("'{text}'") };
        for (id, window, made, ends, _) in BUDGETS_BEFORE_069 {
            let row = format!("INSERT INTO entity_limits (entity_type, entity_id, budget_duration, budget_reset_at, created_at) VALUES ('end_user', '{id}', {}, {}, '{made}')", or_null(window), or_null(ends));
            sqlx::query(&row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("068 and those after it");
        let mut days = Vec::new();
        for (id, ..) in BUDGETS_BEFORE_069 {
            days.push((id, sqlx::query_scalar::<_, Option<i32>>("SELECT budget_day FROM entity_limits WHERE entity_id = $1").bind(id).fetch_one(&pool).await.unwrap()));
        }
        pool.close().await;
        days
    }};
}

/// A budget of months that a short one has moved goes back to its day after the upgrade, where the row still tells which that was.
#[tokio::test]
async fn a_moved_budget_finds_its_day_again_after_the_upgrade() {
    let want = BUDGETS_BEFORE_069.map(|(id, .., day)| (id, day));
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(days_after_069!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), want, "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let days = days_after_069!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(days, want, "postgres");
}

/// Keys, and what the audit log has of them, when 064 comes. Mia is the person of all but the last.
const KEYS_BEFORE_064: &[&str] = &[
    "INSERT INTO users (id, email, role) VALUES ('u-mia', 'mia@example.com', 'member'), ('u-olga', 'olga@example.com', 'owner')",
    "INSERT INTO api_keys (id, name, key_hash, key_prefix, owner_user_id, token_quota, rpm_limit) VALUES ('theirs', 'k', 'h1', 'p', 'u-mia', 5, 60)",
    "INSERT INTO api_keys (id, name, key_hash, key_prefix, owner_user_id, token_quota) VALUES ('hers', 'k', 'h2', 'p', 'u-mia', 50), ('renamed', 'k', 'h3', 'p', 'u-mia', 7), ('new', 'k', 'h4', 'p', 'u-mia', 9), ('moved', 'k', 'h5', 'p', 'u-mia', 8)",
    "INSERT INTO api_keys (id, name, key_hash, key_prefix, owner_user_id) VALUES ('limited', 'k', 'h6', 'p', 'u-mia'), ('own limits', 'k', 'h7', 'p', 'u-mia'), ('cleared', 'k', 'h8', 'p', 'u-mia'), ('olgas', 'k', 'h9', 'p', 'u-olga')",
    "INSERT INTO api_keys (id, name, key_hash, key_prefix, token_quota) VALUES ('nobodys', 'k', 'h10', 'p', 3)",
    "INSERT INTO entity_limits (entity_type, entity_id, max_budget_usd, budget_duration, allowed_models) VALUES ('key', 'limited', 5, '1mo', '[\"mock/image-gen\"]'), ('key', 'own limits', 6, NULL, NULL), ('app', 'limited', 1, NULL, NULL)",
    // The Owner sets a quota and a rate, by her address; before that Mia had made the key, and after it she renames it.
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('a01', 'mia@example.com', 'key.create', 'api_key', 'theirs', '{\"name\":\"k\",\"token_quota\":null,\"rpm_limit\":null}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('a02', 'Olga@example.com', 'key.update', 'api_key', 'theirs', '{\"name\":\"k\",\"token_quota\":5.0,\"rpm_limit\":60}', '2026-12-01 00:00:02')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('a03', 'mia@example.com', 'key.update', 'api_key', 'theirs', '{\"name\":\"l\",\"token_quota\":5.0,\"rpm_limit\":60}', '2026-12-01 00:00:03')",
    // The last word on this one is Mia's.
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, before_json, after_json, created_at) VALUES ('b01', 'olga@example.com', 'key.update', 'api_key', 'hers', '{\"token_quota\":null}', '{\"token_quota\":5.0}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, before_json, after_json, created_at) VALUES ('b02', 'mia@example.com', 'key.update', 'api_key', 'hers', '{\"token_quota\":5.0}', '{\"token_quota\":50.0}', '2026-12-01 00:00:02')",
    // The Owner changed the name alone, of one that Mia had made with its quota; of the other nobody knows what was there before.
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('c01', 'mia@example.com', 'key.create', 'api_key', 'renamed', '{\"token_quota\":7.0}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('c02', 'olga@example.com', 'key.update', 'api_key', 'renamed', '{\"token_quota\":7.0}', '2026-12-01 00:00:02')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('d01', 'olga@example.com', 'key.update', 'api_key', 'new', '{\"token_quota\":9.0}', '2026-12-01 00:00:01')",
    // Mia, under the address she had then, and with a key of the Owner's later.
    "INSERT INTO audit_log (id, actor_user_id, actor_label, action, target_type, target_id, before_json, after_json, created_at) VALUES ('e01', 'u-mia', 'mia@old.example', 'key.update', 'api_key', 'moved', '{\"token_quota\":1.0,\"rpm_limit\":1}', '{\"token_quota\":8.0,\"rpm_limit\":null}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_key_id, actor_label, action, target_type, target_id, before_json, after_json, created_at) VALUES ('e02', 'olgas', 'olgas', 'key.update', 'api_key', 'moved', '{\"token_quota\":8.0,\"rpm_limit\":null}', '{\"token_quota\":8.0,\"rpm_limit\":null,\"name\":\"m\"}', '2026-12-01 00:00:02')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('f01', 'mia@example.com', 'limits.update', 'key_limits', 'limited', '{\"max_budget_usd\":500}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('f02', 'master-key', 'limits.update', 'key_limits', 'limited', '{\"max_budget_usd\":5}', '2026-12-01 00:00:02')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('g01', 'olga@example.com', 'limits.update', 'key_limits', 'own limits', '{\"max_budget_usd\":5}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('g02', 'mia@example.com', 'limits.update', 'key_limits', 'own limits', '{\"max_budget_usd\":6}', '2026-12-01 00:00:02')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, before_json, after_json, created_at) VALUES ('h01', 'olga@example.com', 'key.update', 'api_key', 'cleared', '{\"token_quota\":5.0}', '{\"token_quota\":null}', '2026-12-01 00:00:01')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, before_json, after_json, created_at) VALUES ('i01', 'olga@example.com', 'key.update', 'api_key', 'nobodys', '{\"token_quota\":null}', '{\"token_quota\":3.0}', '2026-12-01 00:00:01')",
    // Text that is no JSON, and a name that no database can hold.
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('j01', 'olga@example.com', 'key.update', 'api_key', 'renamed', 'not JSON', '2026-12-01 00:00:03')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json, created_at) VALUES ('j02', 'olga@example.com', 'key.update', 'api_key', 'renamed', '{\"name\":\"a\\u0000b\",\"token_quota\":7.0}', '2026-12-01 00:00:04')",
    "INSERT INTO audit_log (id, actor_label, action, target_type, target_id, created_at) VALUES ('j03', 'olga@example.com', 'key.rotate', 'api_key', 'theirs', '2026-12-01 00:00:05')",
];

/// Runs the migrations before 064, puts [`KEYS_BEFORE_064`] in and runs the rest: what others set of each key.
macro_rules! set_by_others_after_064 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 64).run(&pool).await.expect("the migrations before 064");
        for row in KEYS_BEFORE_064 {
            sqlx::query(row).execute(&pool).await.unwrap_or_else(|e| panic!("{row}: {e}"));
        }
        sqlx::migrate!($migrations).run(&pool).await.expect("064 and those after it");
        let held: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id, set_by_others FROM api_keys WHERE set_by_others IS NOT NULL ORDER BY id").fetch_all(&pool).await.unwrap();
        pool.close().await;
        held.into_iter().map(|(id, set)| (id, crate::management::set_by_others::SetByOthers::read(set.as_deref()))).collect::<Vec<_>>()
    }};
}

/// Who had set a key's limits, its quota or its rate last holds from the upgrade on, where the log says that it wasn't the key's own
/// person. In doubt nobody is held.
#[tokio::test]
async fn what_others_had_set_of_a_key_holds_after_the_upgrade() {
    let set = |id: &str, json: &str| (id.to_string(), crate::management::set_by_others::SetByOthers::read(Some(json)));
    let want = vec![
        set("limited", r#"{"limits":{"max_budget_usd":5,"budget_duration":"1mo","allowed_models":["mock/image-gen"]}}"#),
        set("theirs", r#"{"token_quota":5,"rpm_limit":60}"#),
    ];
    assert!(want.iter().all(|(_, set)| set.stored().is_some()), "{want:?}");
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    assert_eq!(set_by_others_after_064!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), want, "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let held = set_by_others_after_064!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    assert_eq!(held, want, "postgres");
}

/// Addresses in entries of the audit log when 066 comes, and what is left of each.
const HOOKS_BEFORE_066: [(&str, &str); 12] = [
    (r#""https://hooks.slack.com/services/T0/B0/SECRET""#, r#""hooks.slack.com""#),
    (r#""https://hooks.example.com?sig=SECRET""#, r#""hooks.example.com""#),
    (r#""https://hooks.example.com#SECRET""#, r#""hooks.example.com""#),
    (r#""http://ann:SECRET@hooks.example.com:8443/SECRET?a=b@c""#, r#""hooks.example.com""#),
    (r#""http://ann:SE@CRET@hooks.example.com""#, r#""hooks.example.com""#),
    (r#""http://[::1]:9000/SECRET""#, r#""[::1]""#),
    (r#""https://hooks.example.com/a\"SECRET\\b""#, r#""hooks.example.com""#),
    (r#""hooks.example.com/SECRET""#, r#""[redacted]""#),
    (r#""https:///SECRET""#, r#""[redacted]""#),
    (r#""hooks.example.com""#, r#""hooks.example.com""#),
    (r#""hooks.example.com (another address there)""#, r#""hooks.example.com (another address there)""#),
    ("null", "null"),
];

/// Runs the migrations before 066, puts [`HOOKS_BEFORE_066`] in, before and after a change, and runs the rest: what is left of them.
macro_rules! hooks_after_066 {
    ($pool:expr, $migrations:literal) => {{
        let pool = $pool;
        until!($migrations, 66).run(&pool).await.expect("the migrations before 066");
        let entry = |id: String, action: &str, before: &str, after: &str| {
            let of = |url: &str| format!(r#"{{"name":"a \"webhook_url\":\"https://x.example/kept\"","token_quota":5.0,"webhook_url":{url}}}"#);
            sqlx::query("INSERT INTO audit_log (id, actor_label, action, target_type, target_id, before_json, after_json) VALUES ($1, 'ann', $2, 'api_key', 'k', $3, $4)")
                .bind(id).bind(action.to_string()).bind(of(before)).bind(of(after))
        };
        for (n, (url, _)) in HOOKS_BEFORE_066.iter().enumerate() {
            entry(format!("{n:02}"), "key.update", url, "null").execute(&pool).await.unwrap();
            entry(format!("{n:02}-after"), "key.update", "null", url).execute(&pool).await.unwrap();
        }
        entry("other".into(), "settings.update", r#""https://hooks.example.com/of-something-else""#, "null").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO audit_log (id, actor_label, action, target_type, target_id, after_json) VALUES ('text', 'ann', 'key.update', 'api_key', 'k', 'not JSON')").execute(&pool).await.unwrap();
        sqlx::migrate!($migrations).run(&pool).await.expect("066 and those after it");
        let left: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as("SELECT id, before_json, after_json FROM audit_log ORDER BY id").fetch_all(&pool).await.unwrap();
        pool.close().await;
        left
    }};
}

#[tokio::test]
async fn a_webhooks_address_is_out_of_the_audit_log_after_the_upgrade() {
    let check = |left: Vec<(String, Option<String>, Option<String>)>, on: &str| {
        let read = |id: &str, after: bool| {
            let (_, before_json, after_json) = left.iter().find(|(entry, ..)| entry == id).unwrap_or_else(|| panic!("{on}: no {id}"));
            let entry = if after { after_json } else { before_json };
            serde_json::from_str::<serde_json::Value>(entry.as_deref().unwrap()).unwrap_or_else(|e| panic!("{on}: {id}: {e}: {entry:?}"))
        };
        for (n, (url, want)) in HOOKS_BEFORE_066.iter().enumerate() {
            for (id, after) in [(format!("{n:02}"), false), (format!("{n:02}-after"), true)] {
                let entry = read(&id, after);
                assert_eq!(entry["webhook_url"].to_string(), *want, "{on}: {url}");
                assert_eq!(
                    (entry["name"].as_str(), entry["token_quota"].as_f64()),
                    (Some(r#"a "webhook_url":"https://x.example/kept""#), Some(5.0)),
                    "{on}: {url}: the rest stays"
                );
            }
        }
        assert_eq!(read("other", false)["webhook_url"], "https://hooks.example.com/of-something-else", "{on}");
        assert!(left.iter().any(|(id, _, after)| id == "text" && after.as_deref() == Some("not JSON")), "{on}");
    };
    let one = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1);
    check(hooks_after_066!(one.connect("sqlite::memory:").await.unwrap(), "./migrations/sqlite"), "sqlite");
    let Ok(url) = std::env::var("LITEGEN_PG_TEST_URL") else {
        eprintln!("skipping the Postgres half: set LITEGEN_PG_TEST_URL");
        return;
    };
    let (server, name, own) = empty_database(&url).await;
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let left = hooks_after_066!(one.connect(&own).await.unwrap(), "./migrations/postgres");
    drop_database(&server, &name).await;
    check(left, "postgres");
}
