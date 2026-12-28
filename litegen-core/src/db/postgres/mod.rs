use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::QueryBuilder;
use tracing::info;
use uuid::Uuid;

use crate::store::KeptFile;
use crate::types::*;

use super::rows::*;
use super::sums;
use super::traits::*;

/// Whether a transaction may write, in SQL.
macro_rules! takes_writes {
    () => {
        "current_setting('transaction_read_only') = 'off'"
    };
}

mod connections;
pub(crate) use connections::{Connection, Connections, Transaction};

/// PostgreSQL-backed database implementation.
pub struct PostgresDatabase {
    pool: Connections,
    /// Tests only: how far "the database's clock" is set from the server's,
    /// standing in for a replica whose own clock is off.
    #[cfg(test)]
    clock_offset: chrono::Duration,
}

/// How long a statement on one of litegen's pooled Postgres connections may
/// run, and wait for a lock ([`PostgresDatabase::connect`]). Without them a
/// statement blocked behind another transaction's lock waits for as long as
/// that transaction runs, holding a pool connection (and in the poller, a
/// slot) all the while. The server sees to both; for a server that says
/// nothing any more there is `patience`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StatementLimits {
    /// `statement_timeout`.
    pub statement: std::time::Duration,
    /// `lock_timeout`.
    pub lock: std::time::Duration,
    /// How long an answer may take before the server is asked whether it is
    /// still at work on it.
    pub patience: std::time::Duration,
    /// `idle_in_transaction_session_timeout`: how long a transaction may lie
    /// open with nothing asked in it. litegen asks one thing after the other in
    /// each. One that was lost on the way, with its connection or its whole
    /// replica, would keep the rows it holds from everybody else, for hours.
    pub open: std::time::Duration,
    /// How long whoever needs a connection waits for one.
    pub connection: std::time::Duration,
}

impl StatementLimits {
    /// 5 minutes leaves room for the longest statements litegen runs, the
    /// bulk deletes when an org or an app with many rows is deleted. 30
    /// seconds is as long as the poller gives a vendor to answer; only a long
    /// delete, a migration or a transaction left open holds a lock that long.
    /// The migrations run without either ([`PostgresDatabase::connect`]).
    pub(crate) const DEFAULT: Self = Self {
        statement: std::time::Duration::from_secs(5 * 60),
        lock: std::time::Duration::from_secs(30),
        patience: std::time::Duration::from_secs(10),
        open: std::time::Duration::from_secs(15),
        connection: super::WAIT_FOR_A_CONNECTION,
    };

    /// Set the limits on `conn`, each only where nothing else has set it: a
    /// limit of the URL's `options`, of `PGOPTIONS`, or of the role, the
    /// database or the server's configuration wins, a `0` too
    /// (`pg_settings.source` is `default` only when none set it). Which of the
    /// server's processes is at its other end, and whether it takes writes.
    async fn apply(self, conn: &mut sqlx::PgConnection) -> Result<(i32, bool), sqlx::Error> {
        let (process, takes_writes, _set): (i32, bool, i64) = sqlx::query_as(concat!(
            "SELECT pg_backend_pid(), ", takes_writes!(), ", \
                    COUNT(set_config(name, CASE name WHEN 'statement_timeout' THEN $1 WHEN 'lock_timeout' THEN $2 ELSE $3 END, false)) \
             FROM pg_settings WHERE name IN ('statement_timeout', 'lock_timeout', 'idle_in_transaction_session_timeout') AND source = 'default'",
        ))
        .bind(format!("{}ms", self.statement.as_millis()))
        .bind(format!("{}ms", self.lock.as_millis()))
        .bind(format!("{}ms", self.open.as_millis()))
        .fetch_one(conn)
        .await?;
        Ok((process, takes_writes))
    }
}

/// Refuse a database litegen has never been in that already holds tables, in
/// the schema `public`: another application's. Migrations 009 and 014 turn
/// every `timestamp` column of that schema into `timestamptz`, whosever table
/// it is in. An extension's own tables (PostGIS has one) don't count. Checked
/// before anything is written.
async fn refuse_other_tables(pool: &PgPool) -> Result<(), sqlx::Error> {
    let others: Vec<String> = sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p') AND to_regclass('_sqlx_migrations') IS NULL \
           AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'e') \
         ORDER BY c.relname",
    )
    .fetch_all(pool)
    .await?;
    if others.is_empty() {
        return Ok(());
    }
    let some = others.iter().take(5).map(String::as_str).collect::<Vec<_>>().join(", ");
    let more = if others.len() > 5 { ", …" } else { "" };
    Err(sqlx::Error::Configuration(
        format!(
            "this Postgres database already holds another application's tables ({some}{more}), and nothing was changed in it. \
             litegen needs a database of its own: its migrations change every timestamp column of the schema public. Create an \
             empty one for it (CREATE DATABASE litegen) and name that in LITEGEN_DATABASE_URL, or set \
             LITEGEN_DATABASE_ALLOW_OTHER_TABLES=true if those tables may be changed"
        )
        .into(),
    ))
}

/// No statement limit for the rest of `tx`: deleting an org or an app, whose
/// statements take as long as its rows are many, and which a limit would
/// otherwise leave undeletable. `SET LOCAL` ends with the transaction, so the
/// pooled connection keeps its [`StatementLimits`]; the lock limit stays.
async fn lift_statement_timeout(tx: &mut Connection) -> Result<(), sqlx::Error> {
    sqlx::query("SET LOCAL statement_timeout = 0").execute(tx).await?;
    Ok(())
}

/// Record, in `tx`, each file litegen kept for the generations of org
/// (`scope` "org") or app ("app") `id` whose files aren't deleted yet, for
/// `proxy::tenant_files` to delete from litegen's store once their rows are
/// gone (migration 031), as SQLite's does. The generations are read FOR
/// UPDATE: a job finishing meanwhile waits for this transaction, and then
/// finds its row gone, so no generation's files change between this read and
/// its delete.
async fn record_tenant_files(tx: &mut Connection, scope: &str, id: &str) -> Result<(), sqlx::Error> {
    use futures::TryStreamExt;
    let column = if scope == "org" { "org_id" } else { "app_id" };
    let sql = format!("SELECT id, result_url, metadata FROM generations WHERE {column} = $1 AND files_deleted_at IS NULL FOR UPDATE");
    // Read as a stream: only the files are kept, never every row's metadata.
    let mut files: Vec<(String, KeptFile)> = Vec::new();
    {
        let mut rows = sqlx::query_as::<_, (String, Option<String>, Option<String>)>(&sql).bind(id).fetch(&mut *tx);
        while let Some((generation, result_url, metadata)) = rows.try_next().await? {
            files.extend(files_of(&generation, result_url.as_deref(), metadata.as_deref()));
        }
    }
    for chunk in files.chunks(TENANT_FILES_PER_INSERT) {
        file_deletions(scope, id, chunk, chrono::Duration::zero()).build().execute(&mut *tx).await?;
    }
    // Its uploads (migration 045), as SQLite's does.
    let apps = if scope == "org" { "tenant_id IN (SELECT id FROM applications WHERE org_id = $2)" } else { "tenant_id = $2" };
    sqlx::query(&format!(
        "UPDATE tenant_file_deletions SET scope = $1, tenant_id = $2, next_attempt_at = now() \
         WHERE size_bytes IS NOT NULL AND ((scope = 'app' AND {apps}) OR (scope = $1 AND tenant_id = $2))"
    ))
    .bind(scope)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Delete, in `tx`, the requests that `which` picks by `id` from the log, with
/// their spend tags, and add up what stays of them ([`sums`]), in one statement:
/// what it adds up is what it deletes.
async fn delete_logs(tx: &mut Connection, which: &str, id: &str) -> Result<(), sqlx::Error> {
    let tags = format!("DELETE FROM request_log_tags WHERE request_id IN (SELECT id FROM request_logs WHERE {which})");
    let logs = format!(
        "WITH gone AS (DELETE FROM request_logs WHERE {which} RETURNING {}) {}",
        sums::SUMMED,
        sums::add_up("gone", "to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD')")
    );
    for stmt in [tags, logs] {
        sqlx::query(&stmt).bind(id).execute(&mut *tx).await?;
    }
    Ok(())
}

/// The insert that records `files`, each with its generation, as files to
/// delete, of `scope` `tenant` and due `after` from now, as SQLite's does.
fn file_deletions<'a>(scope: &'a str, tenant: &'a str, files: &'a [(String, KeptFile)], after: chrono::Duration) -> QueryBuilder<'a, sqlx::Postgres> {
    let mut insert = QueryBuilder::new("INSERT INTO tenant_file_deletions (scope, tenant_id, generation_id, url, store, object_key, next_attempt_at) ");
    insert.push_values(files, |mut row, (generation, file)| {
        row.push_bind(scope)
            .push_bind(tenant)
            .push_bind(generation.as_str())
            .push_bind(file.url.as_str())
            .push_bind(file.place.as_ref().map(|p| p.store.as_str()))
            .push_bind(file.place.as_ref().map(|p| p.key.as_str()))
            .push("now() + make_interval(secs => ")
            .push_bind_unseparated(after.num_milliseconds() as f64 / 1000.0)
            .push_unseparated(")");
    });
    insert
}

/// The last writes of an org's delete, in its transaction: the org's own row,
/// and who deleted it. Whether there was such an org.
async fn delete_org_row(tx: &mut Connection, id: &str, entry: Option<&AuditLogEntry>) -> Result<bool, sqlx::Error> {
    if sqlx::query("DELETE FROM organizations WHERE id = $1").bind(id).execute(&mut *tx).await?.rows_affected() == 0 {
        return Ok(false);
    }
    if let Some(entry) = entry {
        // An org that isn't there is none: on Postgres a foreign key would
        // refuse the entry, and the delete with it.
        let org_id = sqlx::query_scalar("SELECT id FROM organizations WHERE id = $1").bind(&entry.org_id).fetch_optional(&mut *tx).await?;
        PostgresDatabase::insert_audit_entry(&mut *tx, &AuditLogEntry { org_id, ..entry.clone() }).await?;
    }
    Ok(true)
}

/// How many times an org's or app's delete runs, at most, when rows written
/// meanwhile get in its way ([`a_row_arrived`]).
const TENANT_DELETE_TRIES: u32 = 5;

/// Whether `e` is a tenant delete that a row written while it ran got in the
/// way of: a request in flight committed a row of the org or app (its log
/// row, say) after the delete's child deletes and before the parent's, which
/// then hit it (23503), or the two deadlocked (40P01). Run again from the
/// start, the delete takes that row too.
fn a_row_arrived(e: &sqlx::Error) -> bool {
    matches!(e.as_database_error().and_then(|d| d.code()).as_deref(), Some("23503") | Some("40P01"))
}

impl PostgresDatabase {
    /// One try of `delete_organization`: its rows in one transaction.
    async fn delete_organization_once(&self, id: &str, entry: Option<&AuditLogEntry>) -> Result<bool, sqlx::Error> {
        // Cascade in one transaction, in FK-dependency order. On Postgres the
        // tenant columns DO carry FKs to organizations/applications without
        // ON DELETE CASCADE, so a bare `DELETE FROM organizations` fails once the
        // org has its auto-created default app + owner membership. Delete the
        // children first (generations references api_keys → before api_keys).
        let mut tx = self.pool.begin().await?;
        lift_statement_timeout(&mut tx).await?;
        sqlx::query("DELETE FROM request_artifacts WHERE org_id = $1").bind(id).execute(&mut *tx).await?;
        // Its running jobs are given back to nobody: every budget they were
        // charged to goes with it.
        Self::cancel_jobs(&mut tx, "org_id = $1", &[id]).await?;
        delete_logs(&mut tx, "org_id = $1", id).await?;
        // The files its generations kept, recorded before their rows go
        // (migration 031): deleted from litegen's store after the commit,
        // until they're gone.
        record_tenant_files(&mut tx, "org", id).await?;
        for stmt in [
            "DELETE FROM generations WHERE org_id = $1",
            // After the generations: one that ended until now recorded a
            // delivery (migration 029's trigger), and none ends from here on.
            "DELETE FROM webhook_deliveries WHERE org_id = $1",
            "DELETE FROM webhook_deliveries WHERE key_id IN (SELECT id FROM api_keys WHERE org_id = $1)",
            "DELETE FROM webhook_outbox WHERE org_id = $1",
            "DELETE FROM api_keys WHERE org_id = $1",
            // Its own budget, and its apps', keys', members' and end users'.
            "DELETE FROM entity_limits WHERE org_id = $1",
            "DELETE FROM audit_log WHERE org_id = $1",
            // The org and then its accounts, by id: the order every account
            // write locks them in (db/accounts.rs), and before the invitations
            // and links those go on to. Not sooner, so that nobody's sign-in
            // waits for the big deletes above.
            "SELECT 1 FROM organizations WHERE id = $1 FOR NO KEY UPDATE",
            "SELECT 1 FROM users WHERE id IN (SELECT user_id FROM organization_members WHERE org_id = $1) \
             ORDER BY id COLLATE \"C\" FOR NO KEY UPDATE",
            "DELETE FROM invitations WHERE org_id = $1",
            "DELETE FROM org_provider_credentials WHERE org_id = $1",
            "DELETE FROM org_allowed_models WHERE org_id = $1",
            // Migrations 042/043's triggers delete unused reset links here (see 043's header).
            "DELETE FROM organization_members WHERE org_id = $1",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        for stmt in [
            "DELETE FROM app_model_access_ids WHERE app_id IN (SELECT id FROM applications WHERE org_id = $1)",
            "DELETE FROM app_model_access WHERE app_id IN (SELECT id FROM applications WHERE org_id = $1)",
            "DELETE FROM app_storage_credentials WHERE app_id IN (SELECT id FROM applications WHERE org_id = $1)",
            "DELETE FROM app_file_access WHERE app_id IN (SELECT id FROM applications WHERE org_id = $1)",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        sqlx::query("DELETE FROM applications WHERE org_id = $1").bind(id).execute(&mut *tx).await?;
        let deleted = delete_org_row(&mut tx, id, entry).await?;
        tx.commit().await?;
        Ok(deleted)
    }

    /// One try of `delete_application`: its rows in one transaction.
    async fn delete_application_once(&self, id: &str) -> Result<Option<Vec<String>>, sqlx::Error> {
        // Cascade in one transaction, in FK-dependency order. The app_id columns
        // on api_keys/generations/request_logs/request_artifacts/webhook_deliveries
        // and app_storage_credentials reference applications WITHOUT ON DELETE
        // CASCADE, so a bare `DELETE FROM applications` fails the FK check once the
        // app has issued a key or run a generation, leaving used apps permanently
        // undeletable. Delete the app-scoped children first (generations
        // references api_keys → before api_keys), mirroring delete_organization.
        let mut tx = self.pool.begin().await?;
        lift_statement_timeout(&mut tx).await?;
        sqlx::query("DELETE FROM request_artifacts WHERE app_id = $1").bind(id).execute(&mut *tx).await?;
        let jobs = Self::cancel_jobs(&mut tx, "app_id = $1", &[id]).await?;
        delete_logs(&mut tx, "app_id = $1", id).await?;
        // The files its generations kept, recorded before their rows go, as
        // delete_organization does.
        record_tenant_files(&mut tx, "app", id).await?;
        for stmt in [
            "DELETE FROM generations WHERE app_id = $1",
            // After the generations, as in delete_organization.
            "DELETE FROM webhook_deliveries WHERE app_id = $1",
            "DELETE FROM webhook_deliveries WHERE key_id IN (SELECT id FROM api_keys WHERE app_id = $1)",
            "DELETE FROM webhook_outbox WHERE app_id = $1",
            // A budget is always taken after its key (`management::job_rows`).
            "SELECT 1 FROM api_keys WHERE app_id = $1 ORDER BY id FOR UPDATE",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        // The budgets that go, and those that stay and get back what its
        // running jobs were charged: all in the order that whoever gives back
        // takes them (`management::reservations_sql`).
        let (kinds, owners): (Vec<&str>, Vec<&str>) = jobs.iter().flat_map(|job| &job.owed_to).map(|owed| (owed.entity_type.as_str(), owed.entity_id.as_str())).unzip();
        sqlx::query(
            "SELECT 1 FROM entity_limits WHERE (entity_type = 'app' AND entity_id = $1) \
                OR (entity_type = 'key' AND entity_id IN (SELECT id FROM api_keys WHERE app_id = $1)) \
                OR (entity_type, entity_id) IN (SELECT * FROM unnest($2::text[], $3::text[])) \
             ORDER BY entity_type COLLATE \"C\", entity_id COLLATE \"C\" FOR UPDATE",
        )
        .bind(id)
        .bind(kinds)
        .bind(owners)
        .execute(&mut *tx)
        .await?;
        Self::give_back_jobs(&mut tx, &jobs).await?;
        for stmt in [
            "DELETE FROM entity_limits WHERE (entity_type = 'app' AND entity_id = $1) \
                OR (entity_type = 'key' AND entity_id IN (SELECT id FROM api_keys WHERE app_id = $1))",
            "DELETE FROM api_keys WHERE app_id = $1",
            "DELETE FROM app_model_access_ids WHERE app_id = $1",
            "DELETE FROM app_model_access WHERE app_id = $1",
            "DELETE FROM app_storage_credentials WHERE app_id = $1",
            "DELETE FROM app_file_access WHERE app_id = $1",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        let result = sqlx::query("DELETE FROM applications WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((result.rows_affected() > 0).then(|| jobs.into_iter().map(|job| job.id).collect()))
    }

    /// Delete request `id` from the log, in `tx`, and add up what stays of it.
    pub(super) async fn delete_log(tx: &mut Connection, id: &str) -> Result<(), sqlx::Error> {
        delete_logs(tx, "id = $1", id).await
    }
}

impl PostgresDatabase {
    /// Connect to PostgreSQL and run migrations.
    ///
    /// The migrations run first, on a connection of their own without
    /// [`StatementLimits`], so a long one (an index built on a large table)
    /// is never cut. Every connection of the pool then has the limits.
    ///
    /// The first time, a database that holds other applications' tables is
    /// refused ([`refuse_other_tables`]).
    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        Self::connect_as(database_url, super::PostgresSettings::default()).await
    }

    /// [`connect`](Self::connect), as its operator said to.
    pub async fn connect_as(database_url: &str, settings: super::PostgresSettings) -> Result<Self, sqlx::Error> {
        Self::connect_with(database_url, StatementLimits::DEFAULT, settings).await
    }

    /// [`connect`](Self::connect), with `limits` (tests shorten them).
    #[cfg(test)]
    pub(crate) async fn connect_with_limits(database_url: &str, limits: StatementLimits) -> Result<Self, sqlx::Error> {
        Self::connect_with(database_url, limits, super::PostgresSettings::default()).await
    }

    pub(crate) async fn connect_with(database_url: &str, limits: StatementLimits, settings: super::PostgresSettings) -> Result<Self, sqlx::Error> {
        let options: sqlx::postgres::PgConnectOptions = database_url.parse()?;
        // A pool of one connection, not a bare one: a migration run on a
        // `&mut PgConnection` makes a future that `tokio::spawn` refuses.
        let migrating = PgPoolOptions::new().max_connections(1).connect_with(options.clone()).await?;
        if !settings.other_tables {
            refuse_other_tables(&migrating).await?;
        }
        sqlx::migrate!("./migrations/postgres").run(&migrating).await.map_err(super::not_migrated)?;
        migrating.close().await;

        let pool = Connections::open(settings.max_connections, options, limits).await?;
        info!("PostgreSQL database connected and migrations applied");

        Ok(Self {
            pool,
            #[cfg(test)]
            clock_offset: chrono::Duration::zero(),
        })
    }

    /// Tests only: this database's clock, `offset` from the server's.
    #[cfg(test)]
    pub(crate) fn with_clock_offset(mut self, offset: chrono::Duration) -> Self {
        self.clock_offset = offset;
        self
    }

    /// Seconds added to `now()` wherever the database's clock is read: the
    /// tests' offset, 0 outside tests. The SQL is the same in both.
    #[cfg(test)]
    pub(crate) fn clock_offset_secs(&self) -> f64 {
        self.clock_offset.num_milliseconds() as f64 / 1000.0
    }

    #[cfg(not(test))]
    pub(crate) fn clock_offset_secs(&self) -> f64 {
        0.0
    }

    pub(crate) fn pool(&self) -> &Connections {
        &self.pool
    }

    /// Write `after` as generation `id`'s metadata only if it is still `before`
    /// and the row is in flight: one compare-and-swap step. `true` when it took.
    async fn swap_metadata(&self, id: &str, before: Option<&str>, after: &serde_json::Value) -> Result<bool, sqlx::Error> {
        let res = sqlx::query(
            "UPDATE generations SET metadata = $1 \
                 WHERE id = $2 AND status IN ('pending', 'processing') AND metadata IS NOT DISTINCT FROM $3",
        )
        .bind(serde_json::to_string(after).unwrap_or_else(|_| "{}".into()))
        .bind(id)
        .bind(before)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// A row's status and its `metadata` exactly as stored: the "before" a
    /// compare-and-swap on the column compares against. Also the database's
    /// clock as it read them, which leases are stamped and judged with, at no
    /// extra round trip.
    async fn status_and_metadata(&self, id: &str) -> Result<Option<(String, Option<String>, chrono::DateTime<chrono::Utc>)>, sqlx::Error> {
        sqlx::query_as("SELECT status, metadata, now() + make_interval(secs => $2) FROM generations WHERE id = $1")
            .bind(id)
            .bind(self.clock_offset_secs())
            .fetch_optional(&self.pool)
            .await
    }
}

/// Attempts a compare-and-swap on `generations.metadata` makes before giving
/// up. Each failed attempt means another writer changed the column between
/// the read and the write, which only a burst of writers can sustain.
const METADATA_CAS_ATTEMPTS: usize = 32;

fn parse_metadata(text: Option<&str>) -> Option<serde_json::Value> {
    text.and_then(|t| serde_json::from_str(t).ok())
}

fn is_in_flight(status: &str) -> bool {
    status == "pending" || status == "processing"
}

fn metadata_cas_exhausted(id: &str) -> sqlx::Error {
    sqlx::Error::Protocol(format!(
        "metadata of generation {id} kept changing under {METADATA_CAS_ATTEMPTS} write attempts"
    ))
}

/// The query that finds the sign-in `from` live (review round 6, finding
/// 2), with its id bound as `$param`; none for the master key, which always
/// is. Under READ COMMITTED a plain read would see a snapshot, so it takes a
/// share lock on the sender's row: a reset, a deactivation or a password
/// change of that account (each an `UPDATE` of the row, its first write)
/// that is under way makes the query wait for its commit, then re-check the
/// row, and fail; one that starts after waits for this transaction's
/// commit, and its cleanup then sees what was stored. A session's row is
/// locked too, after the account's (the order those changes write them in,
/// so the two never deadlock): its own password change re-stamps the session
/// it keeps, and the re-check then reads that new row, not the one from
/// before the wait (review round 7, finding 5).
fn live_sign_in_query(from: crate::db::SignIn<'_>, param: usize) -> Option<(String, &str)> {
    use crate::db::SignIn;
    match from {
        SignIn::MasterKey => None,
        SignIn::Session(id) => Some((
            format!(
                "SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id \
                 WHERE s.id = ${param} AND u.is_active AND s.sign_in_epoch = u.sign_in_epoch FOR SHARE OF u, s"
            ),
            id,
        )),
        SignIn::Grant(id) => Some((
            format!(
                "SELECT 1 FROM mcp_oauth_grants g JOIN users u ON u.id = g.user_id \
                 WHERE g.id = ${param} AND g.revoked_at IS NULL AND u.is_active AND g.sign_in_epoch = u.sign_in_epoch FOR SHARE OF u"
            ),
            id,
        )),
    }
}

/// The clause that makes an insert (`INSERT … SELECT <values>`) land only
/// while the sign-in `from` is live ([`live_sign_in_query`]), with its id
/// bound as `$param`; nothing for the master key.
fn live_sign_in_guard(from: crate::db::SignIn<'_>, param: usize) -> (String, Option<&str>) {
    match live_sign_in_query(from, param) {
        Some((query, id)) => (format!(" WHERE EXISTS ({query})"), Some(id)),
        None => (String::new(), None),
    }
}

/// Claim an `Idempotency-Key` ([`IdempotencyStore::idempotency_begin_held`]),
/// the record held by `held_by` for `lease`. A record in progress is free once
/// its lease lapsed; one with no lease (an older replica's, or one from before
/// migration 030) once it is older than `IDEMPOTENCY_IN_PROGRESS_STALE`.
async fn begin_idempotency(
    db: &PostgresDatabase,
    scope: &str,
    key: &str,
    request_hash: &str,
    held_by: &str,
    lease: chrono::Duration,
) -> Result<crate::db::IdempotencyBegin, sqlx::Error> {
    use crate::db::IdempotencyBegin;
    // Every time here is the database's clock (`now()`), never this
    // replica's: a replica whose clock runs fast would otherwise judge
    // another's in-flight run stale and run the request again. No extra
    // round trip: the insert uses `now()` itself, and the record is read with
    // it.
    let offset = db.clock_offset_secs();
    for _ in 0..4 {
        let inserted = sqlx::query(
            "INSERT INTO idempotency_keys (scope, idem_key, request_hash, state, created_at, held_by, held_until) \
             VALUES ($1, $2, $3, 'in_progress', now() + make_interval(secs => $4), $5, now() + make_interval(secs => $4 + $6)) \
             ON CONFLICT (scope, idem_key) DO NOTHING",
        )
        .bind(scope)
        .bind(key)
        .bind(request_hash)
        .bind(offset)
        .bind(held_by)
        .bind(lease.num_milliseconds() as f64 / 1000.0)
        .execute(&db.pool)
        .await?;
        if inserted.rows_affected() > 0 {
            return Ok(IdempotencyBegin::Started);
        }
        #[allow(clippy::type_complexity)]
        let row: Option<(String, String, Option<i64>, Option<String>, Option<Vec<u8>>, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>, Option<bool>)> = sqlx::query_as(
            "SELECT request_hash, state, CAST(response_status AS BIGINT), response_headers, response_body, created_at, \
                    now() + make_interval(secs => $3), held_until < now() + make_interval(secs => $3) \
             FROM idempotency_keys WHERE scope = $1 AND idem_key = $2",
        )
        .bind(scope)
        .bind(key)
        .bind(offset)
        .fetch_optional(&db.pool)
        .await?;
        let Some((hash, state, status, headers, body, created_at, now, lapsed)) = row else { continue };
        // In progress: a leased record until its lease lapses, one with
        // no lease (NULL) for the stale window.
        let abandoned = match lapsed {
            Some(lapsed) => lapsed,
            None => now - created_at > crate::db::IDEMPOTENCY_IN_PROGRESS_STALE,
        };
        let expired = now - created_at > crate::db::IDEMPOTENCY_TTL || (state == "in_progress" && abandoned);
        if expired {
            // Only the record we looked at: a fresh one a racer just made stays.
            sqlx::query("DELETE FROM idempotency_keys WHERE scope = $1 AND idem_key = $2 AND created_at = $3")
                .bind(scope)
                .bind(key)
                .bind(created_at)
                .execute(&db.pool)
                .await?;
            continue;
        }
        if hash != request_hash {
            return Ok(IdempotencyBegin::Conflict);
        }
        let in_files = state == IN_FILES;
        if state != "completed" && !in_files {
            return Ok(IdempotencyBegin::InProgress);
        }
        let headers: Vec<(String, String)> = headers
            .and_then(|h| serde_json::from_str(&h).ok())
            .unwrap_or_default();
        return Ok(IdempotencyBegin::Replay(crate::db::StoredResponse {
            status: status.unwrap_or(200).clamp(100, 599) as u16,
            headers,
            body: body.unwrap_or_default(),
            in_files,
        }));
    }
    Err(sqlx::Error::Protocol(format!("idempotency key {key} kept changing under four claim attempts")))
}

/// The statements that Postgres needs in words of its own: `db::stores` calls each from the trait it belongs to.
#[allow(clippy::too_many_arguments)]
impl PostgresDatabase {
    pub(super) async fn lease_generation_work(&self, id: &str, work: &str, claimant: &str, ttl: chrono::Duration) -> Result<bool, sqlx::Error> {
        for _ in 0..METADATA_CAS_ATTEMPTS {
            let Some((status, before, now)) = self.status_and_metadata(id).await? else { return Ok(true) };
            if !is_in_flight(&status) {
                return Ok(false);
            }
            let meta = parse_metadata(before.as_deref());
            if !crate::db::lease_is_free(meta.as_ref(), work, claimant, ttl, now) {
                return Ok(false);
            }
            let merged = crate::db::merge_metadata(meta.as_ref(), &crate::db::leases_patch(meta.as_ref(), work, Some(claimant), now));
            if self.swap_metadata(id, before.as_deref(), &merged).await? {
                return Ok(true);
            }
        }
        Err(metadata_cas_exhausted(id))
    }

    pub(super) async fn release_generation_work(&self, id: &str, work: &str, claimant: &str) -> Result<(), sqlx::Error> {
        for _ in 0..METADATA_CAS_ATTEMPTS {
            let Some((status, before, now)) = self.status_and_metadata(id).await? else { return Ok(()) };
            let meta = parse_metadata(before.as_deref());
            let held = meta.as_ref().and_then(|m| m.get("leases")).and_then(|l| l.get(work)).and_then(|l| l.get("by")).and_then(|b| b.as_str());
            if !is_in_flight(&status) || held != Some(claimant) {
                return Ok(());
            }
            let merged = crate::db::merge_metadata(meta.as_ref(), &crate::db::leases_patch(meta.as_ref(), work, None, now));
            if self.swap_metadata(id, before.as_deref(), &merged).await? {
                return Ok(());
            }
        }
        Err(metadata_cas_exhausted(id))
    }

    pub(super) async fn update_generation_if_active(
        &self,
        id: &str,
        status: &str,
        progress: i32,
        result_url: Option<&str>,
        error: Option<&str>,
        completed_at: Option<chrono::DateTime<chrono::Utc>>,
        metadata: Option<&serde_json::Value>,
    ) -> Result<crate::db::GenerationWrite, sqlx::Error> {
        // A metadata patch is MERGED into the column (`merge_metadata`), so it
        // goes through the same compare-and-swap as every other metadata write;
        // status, result and the merged metadata still land in ONE statement.
        if let Some(patch) = metadata {
            for _ in 0..METADATA_CAS_ATTEMPTS {
                let Some((current, before, _)) = self.status_and_metadata(id).await? else {
                    return Ok(crate::db::GenerationWrite::Missing);
                };
                if !is_in_flight(&current) {
                    return Ok(crate::db::GenerationWrite::AlreadyTerminal);
                }
                let merged = crate::db::merge_metadata(parse_metadata(before.as_deref()).as_ref(), patch);
                let res = sqlx::query(
                    r#"
                    UPDATE generations
                    SET status = $1, progress = $2, result_url = $3,
                        error_message = $4, completed_at = $5, metadata = $6
                    WHERE id = $7 AND status IN ('pending', 'processing') AND metadata IS NOT DISTINCT FROM $8
                    "#,
                )
                .bind(status)
                .bind(progress)
                .bind(result_url)
                .bind(error.map(storable))
                .bind(completed_at)
                .bind(serde_json::to_string(&merged).unwrap_or_else(|_| "{}".into()))
                .bind(id)
                .bind(before.as_deref())
                .execute(&self.pool)
                .await?;
                if res.rows_affected() > 0 {
                    return Ok(crate::db::GenerationWrite::Written);
                }
            }
            return Err(metadata_cas_exhausted(id));
        }
        // `COALESCE($6, metadata)` leaves the column alone when no metadata is
        // supplied, so status and assets still land in ONE statement.
        let meta = metadata.map(|m| serde_json::to_string(m).unwrap_or_else(|_| "null".into()));
        let res = sqlx::query(
            r#"
            UPDATE generations
            SET status = $1, progress = $2, result_url = $3,
                error_message = $4, completed_at = $5, metadata = COALESCE($6, metadata)
            WHERE id = $7 AND status IN ('pending', 'processing')
            "#,
        )
        .bind(status)
        .bind(progress)
        .bind(result_url)
        .bind(error.map(storable))
        .bind(completed_at)
        .bind(meta)
        .bind(id)
        .execute(&self.pool)
        .await?;
        if res.rows_affected() > 0 {
            return Ok(crate::db::GenerationWrite::Written);
        }
        // Zero rows: the job has ended, or there is no such row.
        let exists: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM generations WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(if exists.is_some() {
            crate::db::GenerationWrite::AlreadyTerminal
        } else {
            crate::db::GenerationWrite::Missing
        })
    }

    pub(super) async fn claim_active_generations(
        &self,
        limit: u32,
        claimant: &str,
        hold: chrono::Duration,
        pass_over: &crate::db::PassOver,
    ) -> Result<Vec<Generation>, sqlx::Error> {
        // One statement on the database's clock (`now()`, never a time bound
        // from the app). `SKIP LOCKED` hands rows another claimer is taking
        // right now to nobody, so concurrent replicas never wait on or share
        // a row. The picking query is a MATERIALIZED CTE so it runs exactly
        // once: inside `id IN (SELECT ... LIMIT n)` the planner may rerun it
        // per row (a nested loop) and claim more than `limit` rows. Its column
        // is not called `id`, so the unqualified RETURNING columns stay
        // unambiguous. The rows polled longest ago go first (a row never
        // polled counts as claimed at its creation), so a replica with more
        // active rows than `limit` takes them in turn instead of re-taking
        // the oldest every tick.
        let sql = format!(
            "WITH picked AS MATERIALIZED ( \
                 SELECT id AS picked_id FROM generations \
                 WHERE status IN ('pending', 'processing') \
                   AND (poll_claimed_until IS NULL \
                        OR poll_claimed_until < now() \
                        OR poll_claimed_by = $1) \
                   AND NOT (id = ANY($4)) \
                   AND NOT (provider = ANY($5)) \
                 ORDER BY COALESCE(poll_claimed_until, created_at + make_interval(secs => $2)) ASC, \
                          created_at ASC \
                 LIMIT $3 \
                 FOR UPDATE SKIP LOCKED) \
             UPDATE generations g \
             SET poll_claimed_by = $1, \
                 poll_claimed_until = now() + make_interval(secs => $2) \
             FROM picked \
             WHERE g.id = picked.picked_id \
             RETURNING {}",
            unasked_generation_cols(PG_UNASKED)
        );
        let rows = sqlx::query_as::<_, GenerationRow>(&sql)
            .bind(claimant)
            .bind(hold.num_milliseconds() as f64 / 1000.0)
            .bind(limit as i64)
            .bind(&pass_over.ids)
            .bind(&pass_over.providers)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(unasked_from_row).collect())
    }

    pub(super) async fn renew_poll_claims(&self, claimant: &str, ids: &[String], hold: chrono::Duration) -> Result<u64, sqlx::Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        // On the database's clock, as the claim is.
        let renewed = sqlx::query(
            "UPDATE generations SET poll_claimed_until = now() + make_interval(secs => $3) \
             WHERE poll_claimed_by = $1 AND id = ANY($2) AND status IN ('pending', 'processing')",
        )
            .bind(claimant)
            .bind(ids.to_vec())
            .bind(hold.num_milliseconds() as f64 / 1000.0)
            .execute(&self.pool)
            .await?;
        Ok(renewed.rows_affected())
    }

    pub(super) async fn ping(&self) -> Result<(), sqlx::Error> {
        let answer = connections::takes_writes(&self.pool).await?;
        answer.then_some(()).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::ReadOnlyFilesystem, "Postgres takes no writes just now").into())
    }

    pub(super) async fn clock_now(&self) -> Result<chrono::DateTime<chrono::Utc>, sqlx::Error> {
        sqlx::query_scalar("SELECT now() + make_interval(secs => $1)")
            .bind(self.clock_offset_secs())
            .fetch_one(&self.pool)
            .await
    }

    pub(super) async fn list_active_generations_for_tenant(&self, org_id: &str, app_id: Option<&str>) -> Result<Vec<Generation>, sqlx::Error> {
        let sql = format!(
            "SELECT {} FROM generations WHERE org_id = $1 AND ($2::text IS NULL OR app_id = $2) \
             AND status IN ('pending', 'processing') ORDER BY created_at ASC",
            unasked_generation_cols(PG_UNASKED)
        );
        // As many as there are, so a row at a time.
        let mut rows = sqlx::query_as::<_, GenerationRow>(&sql)
            .bind(org_id)
            .bind(app_id)
            .fetch(&self.pool);
        let mut jobs = Vec::new();
        while let Some(row) = futures::TryStreamExt::try_next(&mut rows).await? {
            jobs.push(unasked_from_row(row));
        }
        Ok(jobs)
    }

    pub(super) async fn idempotency_begin_held(
        &self,
        scope: &str,
        key: &str,
        request_hash: &str,
        held_by: &str,
        lease: chrono::Duration,
    ) -> Result<crate::db::IdempotencyBegin, sqlx::Error> {
        begin_idempotency(self, scope, key, request_hash, held_by, lease).await
    }

    pub(super) async fn purge_idempotency_keys(&self, limit: u32) -> Result<u64, sqlx::Error> {
        let done = sqlx::query(
            "DELETE FROM idempotency_keys WHERE (scope, idem_key) IN ( \
                 SELECT scope, idem_key FROM idempotency_keys WHERE created_at < now() + make_interval(secs => $1) ORDER BY created_at LIMIT $2)",
        )
        .bind(self.clock_offset_secs() - crate::db::IDEMPOTENCY_TTL.num_milliseconds() as f64 / 1000.0)
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    pub(super) async fn update_request_log_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        // See the SQLite twin: an async row that settles is re-stamped with its
        // end-to-end latency so `/v1/stats` percentiles keep one meaning; a row
        // that was never `pending` keeps the latency its handler measured.
        sqlx::query(
            r#"
            UPDATE request_logs
            SET status = $1, error = $2,
                latency_ms = CASE WHEN status = 'pending'
                    THEN GREATEST(0, (EXTRACT(EPOCH FROM (NOW() - created_at)) * 1000)::BIGINT)
                    ELSE latency_ms END
            WHERE id = $3
            "#,
        )
            .bind(status)
            .bind(error.map(storable))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(super) async fn purge_request_artifacts(&self, before: chrono::DateTime<chrono::Utc>, limit: u32) -> Result<u64, sqlx::Error> {
        let done = sqlx::query(&delete_artifacts("created_at < $1 ORDER BY created_at", "$2"))
        .bind(before)
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    pub(super) async fn purge_request_logs(&self, before: chrono::DateTime<chrono::Utc>, limit: u32) -> Result<u64, sqlx::Error> {
        // Their tags go by the foreign key (migration 037, ON DELETE CASCADE).
        let done = sqlx::query(
            "DELETE FROM request_logs WHERE id IN ( \
                 SELECT id FROM request_logs WHERE created_at < $1 ORDER BY created_at LIMIT $2)",
        )
        .bind(before)
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?;
        // And what stands in for the rows of deleted applications.
        sqlx::query("DELETE FROM request_log_sums WHERE day < $1").bind(sums::day_of(before)).execute(&self.pool).await?;
        Ok(done.rows_affected())
    }

    pub(super) async fn insert_request_artifact(&self, a: &RequestArtifact) -> Result<(), sqlx::Error> {
        let params_str = a.params_json.as_ref().map(|v| v.to_string());
        let refs_str = a.refs_meta_json.as_ref().map(|v| v.to_string());
        sqlx::query(
            r#"
            INSERT INTO request_artifacts
                (request_id, media_type, prompt, negative_prompt, params_json, refs_meta_json,
                 output_kind, output_value, output_mime, output_truncated, error_message, created_at,
                 org_id, app_id)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW(),
                    COALESCE($12, $13), COALESCE($14, $15))
            ON CONFLICT (request_id) DO UPDATE SET
                output_kind = EXCLUDED.output_kind,
                output_value = EXCLUDED.output_value,
                output_mime = EXCLUDED.output_mime,
                output_truncated = EXCLUDED.output_truncated,
                error_message = EXCLUDED.error_message
            "#,
        )
        .bind(&a.request_id)
        .bind(&a.media_type)
        .bind(a.prompt.as_deref().map(storable))
        .bind(a.negative_prompt.as_deref().map(storable))
        .bind(params_str.as_deref())
        .bind(refs_str.as_deref())
        .bind(&a.output_kind)
        .bind(a.output_value.as_deref().map(storable))
        .bind(&a.output_mime)
        .bind(a.output_truncated)
        .bind(a.error_message.as_deref().map(storable))
        .bind(a.org_id.as_deref())
        .bind(crate::api::middleware::DEFAULT_ORG_ID)
        .bind(a.app_id.as_deref())
        .bind(crate::api::middleware::DEFAULT_APP_ID)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(super) async fn atomic_charge_tokens(
        &self,
        id: &Uuid,
        cost_usd: f64,
    ) -> Result<f64, sqlx::Error> {
        // Single-statement UPDATE ... RETURNING is atomic in Postgres; no
        // need for an explicit BEGIN/COMMIT around one query.
        let row: Option<(f64,)> = sqlx::query_as(
            "UPDATE api_keys SET tokens_used = tokens_used + $1 \
             WHERE id = $2 RETURNING tokens_used"
        )
        .bind(cost_usd)
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| r.0).ok_or(sqlx::Error::RowNotFound)
    }

    pub(super) async fn queue_webhook_alert(&self, id: &str, org_id: Option<&str>, alert: &crate::db::OutboxAlert, after: chrono::Duration) -> Result<bool, sqlx::Error> {
        let made = sqlx::query(
            "INSERT INTO webhook_outbox (id, generation_id, key_id, org_id, event, payload_json, next_attempt_at) \
             VALUES ($1, $1, '', $2, $3, $4, now() + make_interval(secs => $5)) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(org_id)
        .bind(&alert.event)
        .bind(&alert.payload_json)
        .bind(after.num_milliseconds() as f64 / 1000.0)
        .execute(&self.pool)
        .await?;
        Ok(made.rows_affected() > 0)
    }

    pub(super) async fn claim_webhook_delivery_of(
        &self,
        generation_id: &str,
        claimant: &str,
        hold: chrono::Duration,
    ) -> Result<Option<crate::db::OutboxDelivery>, sqlx::Error> {
        let row = sqlx::query_as::<_, crate::db::rows::OutboxClaimRow>(
            "UPDATE webhook_outbox \
             SET claimed_by = $2, claimed_until = now() + make_interval(secs => $3) \
             WHERE generation_id = $1 AND status = 'pending' AND attempts = 0 \
               AND (claimed_until IS NULL OR claimed_until < now()) \
             RETURNING id, generation_id, key_id, org_id, attempts, redelivered_at IS NOT NULL AS redelivered, \
                       event, CASE WHEN event IS NOT NULL THEN payload_json END AS alert_json",
        )
        .bind(generation_id)
        .bind(claimant)
        .bind(hold.num_milliseconds() as f64 / 1000.0)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }

    pub(super) async fn claim_due_webhook_deliveries(
        &self,
        claimant: &str,
        limit: u32,
        per_org: u32,
        hold: chrono::Duration,
    ) -> Result<Vec<crate::db::OutboxDelivery>, sqlx::Error> {
        // Ranked within each org (a window function, which can't share a
        // SELECT with FOR UPDATE), the deliveries `claimant` holds already
        // counted; then the chosen rows are locked with SKIP LOCKED, so a
        // row another claimer is taking right now goes to nobody here, and
        // re-checked, so one another claimer took since this statement began
        // is left out. Concurrent claims never wait on or share a delivery.
        let rows = sqlx::query_as::<_, crate::db::rows::OutboxClaimRow>(
            "WITH held AS ( \
                 SELECT COALESCE(org_id, '') AS org, COUNT(*) AS n FROM webhook_outbox \
                 WHERE claimed_by = $1 AND status = 'pending' AND claimed_until >= now() \
                 GROUP BY 1 \
             ), ranked AS ( \
                 SELECT o.id AS ranked_id, o.next_attempt_at AS due_at, o.created_at AS made_at, \
                        ROW_NUMBER() OVER (PARTITION BY COALESCE(o.org_id, '') ORDER BY o.next_attempt_at, o.created_at, o.id) \
                          + COALESCE(h.n, 0) AS place \
                 FROM webhook_outbox o LEFT JOIN held h ON h.org = COALESCE(o.org_id, '') \
                 WHERE o.status = 'pending' AND o.next_attempt_at <= now() \
                   AND (o.claimed_until IS NULL OR o.claimed_until < now()) \
             ), chosen AS ( \
                 SELECT ranked_id FROM ranked WHERE place <= $4 ORDER BY due_at, made_at, ranked_id LIMIT $3 \
             ), locked AS MATERIALIZED ( \
                 SELECT o.id AS locked_id FROM webhook_outbox o \
                 WHERE o.id IN (SELECT ranked_id FROM chosen) \
                   AND o.status = 'pending' AND (o.claimed_until IS NULL OR o.claimed_until < now()) \
                 FOR UPDATE SKIP LOCKED \
             ) \
             UPDATE webhook_outbox w \
             SET claimed_by = $1, claimed_until = now() + make_interval(secs => $2) \
             FROM locked \
             WHERE w.id = locked.locked_id \
             RETURNING w.id, w.generation_id, w.key_id, w.org_id, w.attempts, w.redelivered_at IS NOT NULL AS redelivered, \
                       w.event, CASE WHEN w.event IS NOT NULL THEN w.payload_json END AS alert_json",
        )
        .bind(claimant)
        .bind(hold.num_milliseconds() as f64 / 1000.0)
        .bind(limit as i64)
        .bind(per_org as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(super) async fn webhook_delivery_due(&self) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM webhook_outbox \
             WHERE status = 'pending' AND next_attempt_at <= now() AND (claimed_until IS NULL OR claimed_until < now()))",
        )
        .fetch_one(&self.pool)
        .await
    }

    pub(super) async fn renew_webhook_claims(&self, claimant: &str, ids: &[String], hold: chrono::Duration) -> Result<u64, sqlx::Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        let renewed = sqlx::query(
            "UPDATE webhook_outbox SET claimed_until = now() + make_interval(secs => $3) \
             WHERE claimed_by = $1 AND id = ANY($2) AND status = 'pending'",
        )
        .bind(claimant)
        .bind(ids.to_vec())
        .bind(hold.num_milliseconds() as f64 / 1000.0)
        .execute(&self.pool)
        .await?;
        Ok(renewed.rows_affected())
    }

    pub(super) async fn release_webhook_claims(&self, claimant: &str, keep: &[String]) -> Result<u64, sqlx::Error> {
        let freed = sqlx::query(
            "UPDATE webhook_outbox SET claimed_by = NULL, claimed_until = NULL \
             WHERE claimed_by = $1 AND status = 'pending' AND NOT (id = ANY($2))",
        )
        .bind(claimant)
        .bind(keep.to_vec())
        .execute(&self.pool)
        .await?;
        Ok(freed.rows_affected())
    }

    pub(super) async fn finish_webhook_attempt(&self, id: &str, claimant: &str, attempt: &crate::db::OutboxAttempt<'_>) -> Result<bool, sqlx::Error> {
        let after = attempt.outcome.retry_after().map(|d| d.num_milliseconds() as f64 / 1000.0);
        let done = sqlx::query(
            "UPDATE webhook_outbox \
             SET status = $3, attempts = $4, \
                 next_attempt_at = CASE WHEN $5::float8 IS NULL THEN next_attempt_at ELSE now() + make_interval(secs => $5::float8) END, \
                 claimed_by = NULL, claimed_until = NULL, \
                 last_status_code = $6, last_error = $7, payload_json = COALESCE($8, payload_json), \
                 finished_at = CASE WHEN $3 = 'pending' THEN NULL ELSE now() END \
             WHERE id = $1 AND claimed_by = $2 AND status = 'pending'",
        )
        .bind(id)
        .bind(claimant)
        .bind(attempt.outcome.status())
        .bind(attempt.attempts)
        .bind(after)
        .bind(attempt.status_code)
        .bind(attempt.error.map(storable))
        .bind(attempt.payload_json.map(storable))
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub(super) async fn redeliver_webhook_delivery(&self, key_id: &str, delivery_id: &str, cooldown: chrono::Duration) -> Result<crate::db::Redelivery, sqlx::Error> {
        let sql = format!(
            "UPDATE webhook_outbox \
             SET status = 'pending', attempts = 0, next_attempt_at = now(), \
                 claimed_by = NULL, claimed_until = NULL, last_status_code = NULL, last_error = NULL, finished_at = NULL, \
                 redelivered_at = now() \
             WHERE id = $1 AND key_id = $2 AND status IN ('delivered', 'failed') \
               AND (redelivered_at IS NULL OR redelivered_at <= now() - make_interval(secs => $3)) \
             RETURNING {}",
            crate::db::rows::WEBHOOK_OUTBOX_COLS
        );
        let redelivered = sqlx::query_as::<_, crate::db::rows::WebhookOutboxRow>(&sql)
            .bind(delivery_id)
            .bind(key_id)
            .bind(cooldown.num_milliseconds() as f64 / 1000.0)
            .fetch_optional(&self.pool)
            .await?;
        if let Some(row) = redelivered {
            return Ok(crate::db::Redelivery::Redelivered(crate::db::rows::webhook_outbox_from_row(row)));
        }
        let sql = format!("SELECT {} FROM webhook_outbox WHERE id = $1 AND key_id = $2", crate::db::rows::WEBHOOK_OUTBOX_COLS);
        let row = sqlx::query_as::<_, crate::db::rows::WebhookOutboxRow>(&sql).bind(delivery_id).bind(key_id).fetch_optional(&self.pool).await?;
        Ok(crate::db::traits::redelivery_refused(row.map(crate::db::rows::webhook_outbox_from_row), cooldown))
    }

    pub(super) async fn purge_webhook_log(&self, days: u32, limit: u32) -> Result<crate::db::WebhookLogPurged, sqlx::Error> {
        let days = i32::try_from(days).unwrap_or(i32::MAX);
        let deliveries = sqlx::query(
            "DELETE FROM webhook_outbox WHERE id IN ( \
                 SELECT id FROM webhook_outbox \
                 WHERE finished_at < now() - make_interval(days => $1) AND status IN ('delivered', 'failed') LIMIT $2)",
        )
        .bind(days)
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?
        .rows_affected();
        let attempts = sqlx::query(
            "DELETE FROM webhook_deliveries WHERE id IN ( \
                 SELECT id FROM webhook_deliveries WHERE created_at < now() - make_interval(days => $1) LIMIT $2)",
        )
        .bind(days)
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(crate::db::WebhookLogPurged { deliveries, attempts })
    }

    pub(super) async fn create_invitation_from(&self, inv: &Invitation, from: crate::db::SignIn<'_>) -> Result<bool, sqlx::Error> {
        // Only the token's hash is kept (migration 041), in both columns. The
        // sender's sign-in is checked in this statement (review round 6,
        // finding 2).
        let hash = crate::auth::tokens::token_hash(&inv.token);
        let (guard, sign_in) = live_sign_in_guard(from, 10);
        let sql = format!(
            "INSERT INTO invitations (id, email, role, token, token_hash, invited_by, org_id, expires_at, used_at, created_at) \
             SELECT $1, $2, $3, $4, $4, $5, $6, $7, $8, $9{guard}"
        );
        let mut q = sqlx::query(&sql)
            .bind(&inv.id)
            .bind(&inv.email)
            .bind(inv.role.as_str())
            .bind(&hash)
            .bind(&inv.invited_by)
            .bind(&inv.org_id)
            .bind(inv.expires_at)
            .bind(inv.used_at)
            .bind(inv.created_at);
        if let Some(id) = sign_in {
            q = q.bind(id);
        }
        Ok(q.execute(&self.pool).await?.rows_affected() == 1)
    }

    pub(super) async fn delete_organization(&self, id: &str, entry: Option<&AuditLogEntry>) -> Result<bool, sqlx::Error> {
        let mut tries = 1;
        loop {
            match self.delete_organization_once(id, entry).await {
                Err(e) if tries < TENANT_DELETE_TRIES && a_row_arrived(&e) => tries += 1,
                done => return done,
            }
        }
    }

    pub(super) async fn delete_application(&self, id: &str) -> Result<Option<Vec<String>>, sqlx::Error> {
        let mut tries = 1;
        loop {
            match self.delete_application_once(id).await {
                Err(e) if tries < TENANT_DELETE_TRIES && a_row_arrived(&e) => tries += 1,
                done => return done,
            }
        }
    }

    pub(super) async fn claim_tenant_file_deletions(
        &self,
        of: Option<(&str, &str)>,
        limit: u32,
        hold: chrono::Duration,
    ) -> Result<Vec<crate::db::TenantFileDeletion>, sqlx::Error> {
        // The due rows are locked with SKIP LOCKED, so a row another claim is
        // taking right now goes to nobody here, and the lock re-checks that
        // each is still due, so one another claim took since this statement
        // began is left out. Concurrent claims never wait on or share a row.
        let (scope, tenant) = of.unzip();
        let rows = sqlx::query_as::<_, TenantFileDeletionRow>(
            "WITH due AS MATERIALIZED ( \
                 SELECT id FROM tenant_file_deletions \
                 WHERE next_attempt_at <= now() \
                   AND ($1::text IS NULL OR (scope = $1 AND tenant_id = $2)) \
                 ORDER BY next_attempt_at, id \
                 LIMIT $4 \
                 FOR UPDATE SKIP LOCKED \
             ) \
             UPDATE tenant_file_deletions t \
             SET attempts = t.attempts + 1, next_attempt_at = now() + make_interval(secs => $3) \
             FROM due \
             WHERE t.id = due.id \
             RETURNING t.id, t.scope, t.tenant_id, t.generation_id, t.url, t.store, t.object_key, t.attempts",
        )
        .bind(scope)
        .bind(tenant)
        .bind(hold.num_milliseconds() as f64 / 1000.0)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(super) async fn retry_tenant_file_deletion(&self, id: i64, attempts: i32, after: chrono::Duration, error: &str) -> Result<bool, sqlx::Error> {
        let done = sqlx::query(
            "UPDATE tenant_file_deletions SET next_attempt_at = now() + make_interval(secs => $3), last_error = $4 \
             WHERE id = $1 AND attempts = $2",
        )
        .bind(id)
        .bind(attempts)
        .bind(after.num_milliseconds() as f64 / 1000.0)
        .bind(storable(error))
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub(super) async fn record_tenant_file_deletions(
        &self,
        scope: &str,
        tenant_id: &str,
        generation_id: &str,
        files: &[KeptFile],
        after: chrono::Duration,
    ) -> Result<Vec<crate::db::TenantFileDeletion>, sqlx::Error> {
        let files: Vec<(String, KeptFile)> = files.iter().map(|file| (generation_id.to_string(), file.clone())).collect();
        let mut recorded = Vec::with_capacity(files.len());
        for chunk in files.chunks(TENANT_FILES_PER_INSERT) {
            let mut insert = file_deletions(scope, tenant_id, chunk, after);
            insert.push(format!(" RETURNING {TENANT_FILE_DELETION_COLS}"));
            let rows: Vec<TenantFileDeletionRow> = insert.build_query_as().fetch_all(&self.pool).await?;
            recorded.extend(rows.into_iter().map(Into::into));
        }
        Ok(recorded)
    }

    pub(super) async fn reserve_upload(
        &self,
        scope: &str,
        tenant_id: &str,
        upload_id: &str,
        file: &KeptFile,
        size: i64,
        keep: chrono::Duration,
        cap: i64,
    ) -> Result<UploadReservation, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        // One owner's reservations one at a time: two at once would each see
        // the room the other is about to take.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('uploads:' || $1 || ':' || $2, 0))").bind(scope).bind(tenant_id).execute(&mut *tx).await?;
        let (used, held): (bool, i64) = sqlx::query_as(
            "SELECT COALESCE(BOOL_OR(generation_id = $3), FALSE), COALESCE(SUM(size_bytes), 0)::BIGINT \
             FROM tenant_file_deletions WHERE scope = $1 AND tenant_id = $2",
        )
        .bind(scope)
        .bind(tenant_id)
        .bind(upload_id)
        .fetch_one(&mut *tx)
        .await?;
        if used {
            return Ok(UploadReservation::Used);
        }
        if held + size > cap {
            return Ok(UploadReservation::Full);
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO tenant_file_deletions (scope, tenant_id, generation_id, url, size_bytes, next_attempt_at, store, object_key) \
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6), $7, $8) RETURNING id",
        )
        .bind(scope)
        .bind(tenant_id)
        .bind(upload_id)
        .bind(&file.url)
        .bind(size)
        .bind(keep.num_milliseconds() as f64 / 1000.0)
        .bind(file.place.as_ref().map(|p| &p.store))
        .bind(file.place.as_ref().map(|p| &p.key))
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(UploadReservation::Reserved(id))
    }

    pub(super) async fn settle_upload(&self, id: i64, size: i64) -> Result<bool, sqlx::Error> {
        let done = sqlx::query("UPDATE tenant_file_deletions SET size_bytes = $2 WHERE id = $1 AND attempts = 0 AND next_attempt_at > now()")
            .bind(id)
            .bind(size)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// request_logs, request_artifacts and generations reference their org
    /// and app (migration 008), and request_log_tags its log row (037).
    pub(super) fn request_rows_reference_their_tenant(&self) -> bool {
        true
    }

    pub(super) async fn generations_due_for_retention(
        &self,
        app_id: Option<&str>,
        cutoff: chrono::DateTime<chrono::Utc>,
        limit: i64,
    ) -> Result<Vec<crate::db::FilesDue>, sqlx::Error> {
        let cols = format!("id, app_id, result_url, {PG_FILES} AS metadata");
        let rows = match app_id {
            Some(app) => {
                let sql = format!("SELECT {cols} FROM generations WHERE app_id = $1 AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store') AND status IN ('completed', 'failed', 'cancelled') AND created_at < $2 ORDER BY files_delete_attempted_at ASC NULLS FIRST, created_at ASC LIMIT $3");
                sqlx::query_as::<_, FilesDueRow>(&sql).bind(app).bind(cutoff).bind(limit).fetch_all(&self.pool).await?
            }
            None => {
                let sql = format!("SELECT {cols} FROM generations WHERE (app_id IS NULL OR app_id NOT IN (SELECT app_id FROM app_file_access WHERE retention_days IS NOT NULL)) AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store') AND status IN ('completed', 'failed', 'cancelled') AND created_at < $1 ORDER BY files_delete_attempted_at ASC NULLS FIRST, created_at ASC LIMIT $2");
                sqlx::query_as::<_, FilesDueRow>(&sql).bind(cutoff).bind(limit).fetch_all(&self.pool).await?
            }
        };
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(super) async fn note_files_delete_failed(&self, id: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE generations SET files_delete_attempted_at = now() WHERE id = $1 AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store')")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(super) async fn revoke_links(&self, scope: &str, scope_id: &str, at: chrono::DateTime<chrono::Utc>) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO link_revocations (scope, scope_id, revoked_at) VALUES ($1, $2, $3) ON CONFLICT (scope, scope_id) DO UPDATE SET revoked_at = GREATEST(link_revocations.revoked_at, excluded.revoked_at)")
            .bind(scope)
            .bind(scope_id)
            .bind(at)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(super) fn single_writer(&self) -> bool {
        false
    }
}
