use std::path::{Path, PathBuf};
use std::str::FromStr;

use sqlx::migrate::MigrateError;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::QueryBuilder;
use tracing::info;
use uuid::Uuid;

use crate::types::*;

use super::rows::*;
use super::sums;
use super::traits::*;
use crate::store::KeptFile;

mod connections;
pub(crate) use connections::Connections;

/// SQLite-backed database implementation.
pub struct SqliteDatabase {
    pool: Connections,
    /// Tests only: how far "the database's clock" is set from this process's,
    /// standing in for a replica whose own clock is off.
    #[cfg(test)]
    clock_offset: chrono::Duration,
}

impl SqliteDatabase {
    /// Connect to SQLite and run migrations.
    ///
    /// A SQLite URL (`sqlite:…`) with `mode=rwc` creates its database, and the
    /// directory it goes in; without `mode=rwc` the file must exist, as SQLite
    /// has it. A database litegen can't open, or that the first migration
    /// can't write, is refused with an error that names its file and the fix.
    ///
    /// A URL for another database (`mysql://…`) is refused before sqlx reads
    /// it, naming only its scheme. A value with no scheme at all is read as a
    /// file name, as sqlx does, but it may be no path (a Postgres `host=…
    /// password=…` string), so no directory is made for it and errors don't
    /// repeat it.
    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        refuse_other_schemes(database_url)?;
        let options = SqliteConnectOptions::from_str(database_url)?;
        let named = database_url.starts_with("sqlite:");
        let file = DatabaseFile {
            path: options.get_filename().to_path_buf(),
            creates: named && asks_to_create(database_url),
            named,
        };
        if file.creates {
            // Empty for an in-memory database, and for a file in the working directory.
            if let Some(dir) = file.path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                tokio::fs::create_dir_all(dir).await.map_err(|e| file.cannot_open(&format!("cannot create {}: {e}", absolute(dir))))?;
            }
        }
        let pool = Connections::open(options).await.map_err(|e| file.of_no_use(&e).unwrap_or_else(|| file.cannot_open(&cause(&e))))?;
        let log = pool.log_ahead().await;
        sqlx::migrate!("./migrations/sqlite").run(pool.writer()).await.map_err(|e| file.migration_failed(e))?;
        info!("SQLite database connected and migrations applied");
        if let Err(why) = log {
            tracing::warn!(
                "the SQLite database keeps no write-ahead log ({why}), so whoever writes waits for whoever reads: its file belongs on a \
                 disk of this machine, and nothing else may have it open while litegen starts (docs/RUNBOOK.md)"
            );
        }

        Ok(Self {
            pool,
            #[cfg(test)]
            clock_offset: chrono::Duration::zero(),
        })
    }

    /// Tests only: this database's clock, `offset` from this process's.
    #[cfg(test)]
    pub(crate) fn with_clock_offset(mut self, offset: chrono::Duration) -> Self {
        self.clock_offset = offset;
        self
    }

    /// The database's clock. SQLite runs in this process, on this host's
    /// clock, so it is the process's own (moved by the tests' offset).
    pub(crate) fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::Utc::now() + self.clock_offset()
    }

    #[cfg(test)]
    fn clock_offset(&self) -> chrono::Duration {
        self.clock_offset
    }

    #[cfg(not(test))]
    fn clock_offset(&self) -> chrono::Duration {
        chrono::Duration::zero()
    }

    /// The connections: used by the management store
    /// (`crate::management::sql`) and by unit tests that stamp rows directly.
    pub(crate) fn pool(&self) -> &Connections {
        &self.pool
    }

    /// Write `after` as generation `id`'s metadata only if it is still `before`
    /// and the row is in flight: one compare-and-swap step. `true` when it took.
    async fn swap_metadata(&self, id: &str, before: Option<&str>, after: &serde_json::Value) -> Result<bool, sqlx::Error> {
        let res = sqlx::query(
            "UPDATE generations SET metadata = ? \
                 WHERE id = ? AND status IN ('pending', 'processing') AND metadata IS ?",
        )
        .bind(serde_json::to_string(after).unwrap_or_else(|_| "{}".into()))
        .bind(id)
        .bind(before)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// A row's status and its `metadata` exactly as stored: the "before" a
    /// compare-and-swap on the column compares against.
    async fn status_and_metadata(&self, id: &str) -> Result<Option<(String, Option<String>)>, sqlx::Error> {
        sqlx::query_as("SELECT status, metadata FROM generations WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
    }
}

/// Whether a SQLite URL asks for its database to be created: `mode=rwc` in its
/// query, which is how sqlx reads it.
fn asks_to_create(url: &str) -> bool {
    url.split_once('?').is_some_and(|(_, query)| query.split('&').any(|pair| pair == "mode=rwc"))
}

/// The database URLs litegen opens, as an error that refuses one says.
const URL_FORMS: &str = "use sqlite:// for SQLite, or postgres:// (postgresql://) for Postgres";

/// Refuse a URL for another database before sqlx reads it. sqlx takes all of
/// a URL but a `sqlite:` prefix as a file name, so `mysql://user:password@host/db`
/// would be a path: named in errors, password and all, and with `?mode=rwc`
/// made into folders and a new, empty SQLite database. The error names the
/// scheme only when RFC 3986 allows it (a letter, then letters, digits, `+`,
/// `-` or `.`; 32 at most), and nothing after it, which may hold a password.
fn refuse_other_schemes(url: &str) -> Result<(), sqlx::Error> {
    if url.starts_with("sqlite:") {
        return Ok(());
    }
    let Some((scheme, _)) = url.split_once("://") else { return Ok(()) };
    let is_scheme = scheme.len() <= 32
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    let which = if is_scheme { format!("the database URL's scheme `{scheme}`") } else { "this database URL's scheme".to_string() };
    Err(sqlx::Error::Configuration(format!("{which} is not one litegen opens: {URL_FORMS}").into()))
}

/// SQLite's primary codes for a file it can't write: SQLITE_READONLY,
/// SQLITE_IOERR and SQLITE_FULL. Their extended ones share the low byte:
/// SQLITE_READONLY_DIRECTORY (1544) is a directory where the journal can't be
/// made.
const NOT_TO_BE_WRITTEN: [i32; 3] = [8, 10, 13];

/// SQLITE_CANTOPEN and SQLITE_NOTADB.
const NOT_TO_BE_OPENED: i32 = 14;
const NO_DATABASE: i32 = 26;

/// The primary SQLite result code of `e`: the low byte of the extended code
/// sqlx reports.
fn primary_code(e: &sqlx::Error) -> Option<i32> {
    e.as_database_error()?.code()?.parse::<i32>().ok().map(|code| code & 0xff)
}

/// What went wrong, without sqlx's "error returned from database" around it.
fn cause(e: &sqlx::Error) -> String {
    e.as_database_error().map_or_else(|| e.to_string(), |db| db.to_string())
}

/// `path`, absolute, as an operator finds it.
fn absolute(path: &Path) -> String {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).display().to_string()
}

/// The file of a SQLite database, as an error about it names it: SQLite's own
/// errors ("unable to open database file") say neither which file nor what to
/// do.
struct DatabaseFile {
    path: PathBuf,
    /// A SQLite URL with `mode=rwc`: litegen creates the file and its directory.
    creates: bool,
    /// A SQLite URL (`sqlite:…`), so errors name its file. A value with no
    /// scheme is read as a file name too, but it may be no path at all, so
    /// errors never repeat it ([`READ_AS_A_FILE`]).
    named: bool,
}

/// What an error says, in place of the file, about a database value that is
/// read as a file name without being a SQLite URL.
const READ_AS_A_FILE: &str = "the database URL starts with neither sqlite: nor postgres://, so litegen read it as a SQLite \
     file name (not repeated here: it may hold a password)";

impl DatabaseFile {
    /// The file can't be opened, or its directory made.
    fn cannot_open(&self, cause: &str) -> sqlx::Error {
        if !self.named {
            return sqlx::Error::Configuration(
                format!("litegen cannot open its SQLite database ({cause}): {READ_AS_A_FILE}; {URL_FORMS}").into(),
            );
        }
        let create = if self.creates { "" } else { "; add ?mode=rwc to the URL to have litegen create it" };
        sqlx::Error::Configuration(
            format!(
                "litegen cannot open its SQLite database {} ({cause}); its directory must exist and be writable by the user \
                 litegen runs as (uid 1000 in the Docker image){create}, or set LITEGEN_DATABASE_URL",
                absolute(&self.path)
            )
            .into(),
        )
    }

    /// What `e` says of the file itself, whatever it was asked: it can't be
    /// written, or it is no database. SQLite's own words name no file. `None`
    /// where it says nothing of that.
    fn of_no_use(&self, e: &sqlx::Error) -> Option<sqlx::Error> {
        let (code, cause) = (primary_code(e)?, cause(e));
        let (file, why) = if self.named { (format!(" {}", absolute(&self.path)), String::new()) } else { (String::new(), format!(": {READ_AS_A_FILE}")) };
        let said = if code == NO_DATABASE {
            format!("litegen cannot use{file} as its SQLite database ({cause}){why}: it is another kind of file. Name the database in LITEGEN_DATABASE_URL")
        } else if NOT_TO_BE_WRITTEN.contains(&code) {
            format!(
                "litegen cannot write its SQLite database{file} ({cause}){why}; the disk must have room, and the file and its directory be \
                 writable by the user litegen runs as (uid 1000 in the Docker image), or set LITEGEN_DATABASE_URL"
            )
        } else {
            return None;
        };
        Some(sqlx::Error::Configuration(said.into()))
    }

    /// A migration failed, at the first write to a file that can't be written
    /// or for want of room at a later one. Any other failure is the migration's
    /// own.
    fn migration_failed(&self, e: MigrateError) -> sqlx::Error {
        let the_files = match &e {
            MigrateError::Execute(inner) | MigrateError::ExecuteMigration(inner, _) => {
                self.of_no_use(inner).or_else(|| (primary_code(inner) == Some(NOT_TO_BE_OPENED)).then(|| self.cannot_open(&cause(inner))))
            }
            _ => None,
        };
        the_files.unwrap_or_else(|| super::not_migrated(e))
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

/// Claim an `Idempotency-Key` ([`IdempotencyStore::idempotency_begin_held`]),
/// the record held by `held_by` for `lease`. A record in progress is free once
/// its lease lapsed; one with no lease (an older replica's, or one from before
/// migration 030) once it is older than `IDEMPOTENCY_IN_PROGRESS_STALE`. The
/// lease is SQLite's own `strftime` text, written and compared in SQL only.
async fn begin_idempotency(
    db: &SqliteDatabase,
    scope: &str,
    key: &str,
    request_hash: &str,
    held_by: &str,
    lease: chrono::Duration,
) -> Result<crate::db::IdempotencyBegin, sqlx::Error> {
    use crate::db::IdempotencyBegin;
    // The database's clock, as every replica's records are judged on it.
    let now = db.now();
    for _ in 0..4 {
        let inserted = sqlx::query(
            "INSERT INTO idempotency_keys (scope, idem_key, request_hash, state, created_at, held_by, held_until) \
             VALUES (?, ?, ?, 'in_progress', ?, ?, strftime('%Y-%m-%d %H:%M:%f', 'now', ?)) ON CONFLICT (scope, idem_key) DO NOTHING",
        )
        .bind(scope)
        .bind(key)
        .bind(request_hash)
        .bind(now)
        .bind(held_by)
        .bind(sqlite_seconds(lease))
        .execute(&db.pool)
        .await?;
        if inserted.rows_affected() > 0 {
            return Ok(IdempotencyBegin::Started);
        }
        #[allow(clippy::type_complexity)]
        let row: Option<(String, String, Option<i64>, Option<String>, Option<Vec<u8>>, chrono::DateTime<chrono::Utc>, Option<bool>)> = sqlx::query_as(
            "SELECT request_hash, state, CAST(response_status AS BIGINT), response_headers, response_body, created_at, \
                    held_until < strftime('%Y-%m-%d %H:%M:%f', 'now') \
             FROM idempotency_keys WHERE scope = ? AND idem_key = ?",
        )
        .bind(scope)
        .bind(key)
        .fetch_optional(&db.pool)
        .await?;
        let Some((hash, state, status, headers, body, created_at, lapsed)) = row else { continue };
        // In progress: a leased record until its lease lapses, one with
        // no lease (NULL) for the stale window.
        let abandoned = match lapsed {
            Some(lapsed) => lapsed,
            None => now - created_at > crate::db::IDEMPOTENCY_IN_PROGRESS_STALE,
        };
        let expired = now - created_at > crate::db::IDEMPOTENCY_TTL || (state == "in_progress" && abandoned);
        if expired {
            // Only the record we looked at: a fresh one a racer just made stays.
            sqlx::query("DELETE FROM idempotency_keys WHERE scope = ? AND idem_key = ? AND created_at = ?")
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

/// The statements that SQLite needs in words of its own: `db::stores` calls each from the trait it belongs to.
#[allow(clippy::too_many_arguments)]
impl SqliteDatabase {
    pub(super) async fn lease_generation_work(&self, id: &str, work: &str, claimant: &str, ttl: chrono::Duration) -> Result<bool, sqlx::Error> {
        for _ in 0..METADATA_CAS_ATTEMPTS {
            let Some((status, before)) = self.status_and_metadata(id).await? else { return Ok(true) };
            if !is_in_flight(&status) {
                return Ok(false);
            }
            let meta = parse_metadata(before.as_deref());
            let now = self.now();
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
            let Some((status, before)) = self.status_and_metadata(id).await? else { return Ok(()) };
            let meta = parse_metadata(before.as_deref());
            let held = meta.as_ref().and_then(|m| m.get("leases")).and_then(|l| l.get(work)).and_then(|l| l.get("by")).and_then(|b| b.as_str());
            if !is_in_flight(&status) || held != Some(claimant) {
                return Ok(());
            }
            let merged = crate::db::merge_metadata(meta.as_ref(), &crate::db::leases_patch(meta.as_ref(), work, None, self.now()));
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
                let Some((current, before)) = self.status_and_metadata(id).await? else {
                    return Ok(crate::db::GenerationWrite::Missing);
                };
                if !is_in_flight(&current) {
                    return Ok(crate::db::GenerationWrite::AlreadyTerminal);
                }
                let merged = crate::db::merge_metadata(parse_metadata(before.as_deref()).as_ref(), patch);
                let res = sqlx::query(
                    r#"
                    UPDATE generations
                    SET status = ?, progress = ?, result_url = ?,
                        error_message = ?, completed_at = ?, metadata = ?
                    WHERE id = ? AND status IN ('pending', 'processing') AND metadata IS ?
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
        // `COALESCE(?, metadata)` leaves the column alone when no metadata is
        // supplied, so status and assets still land in ONE statement.
        let meta = metadata.map(|m| serde_json::to_string(m).unwrap_or_else(|_| "null".into()));
        let res = sqlx::query(
            r#"
            UPDATE generations
            SET status = ?, progress = ?, result_url = ?,
                error_message = ?, completed_at = ?, metadata = COALESCE(?, metadata)
            WHERE id = ? AND status IN ('pending', 'processing')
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
        let exists: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM generations WHERE id = ?")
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
        // One statement, so SQLite's single writer makes the claim atomic.
        // `poll_claimed_until` is only ever written and compared as
        // strftime's millisecond text on SQLite's own clock (never one bound
        // from the app), so both sides of the comparison share one format.
        // The rows polled longest ago go first (a row never polled counts as
        // claimed at its creation), so a replica with more active rows than
        // `limit` takes them in turn instead of re-taking the oldest every
        // tick; `julianday` reads both columns' text.
        let sql = format!(
            "UPDATE generations \
             SET poll_claimed_by = ?1, \
                 poll_claimed_until = strftime('%Y-%m-%d %H:%M:%f', 'now', ?2) \
             WHERE id IN ( \
                 SELECT id FROM generations \
                 WHERE status IN ('pending', 'processing') \
                   AND (poll_claimed_until IS NULL \
                        OR poll_claimed_until < strftime('%Y-%m-%d %H:%M:%f', 'now') \
                        OR poll_claimed_by = ?1) \
                   AND id NOT IN (SELECT value FROM json_each(?4)) \
                   AND provider NOT IN (SELECT value FROM json_each(?5)) \
                 ORDER BY COALESCE(julianday(poll_claimed_until), julianday(created_at, ?2)) ASC, \
                          created_at ASC \
                 LIMIT ?3) \
             RETURNING {}",
            unasked_generation_cols(SQLITE_UNASKED)
        );
        // A date-time modifier of fractional seconds, e.g. `+30.000 seconds`.
        let hold = format!("{:+.3} seconds", hold.num_milliseconds() as f64 / 1000.0);
        let rows = sqlx::query_as::<_, GenerationRow>(&sql)
            .bind(claimant)
            .bind(hold)
            .bind(limit as i64)
            .bind(serde_json::json!(pass_over.ids).to_string())
            .bind(serde_json::json!(pass_over.providers).to_string())
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(unasked_from_row).collect())
    }

    pub(super) async fn renew_poll_claims(&self, claimant: &str, ids: &[String], hold: chrono::Duration) -> Result<u64, sqlx::Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        // On SQLite's own clock and in the claim's text format; the ids go in
        // as one JSON array.
        let hold = format!("{:+.3} seconds", hold.num_milliseconds() as f64 / 1000.0);
        let renewed = sqlx::query(
            "UPDATE generations SET poll_claimed_until = strftime('%Y-%m-%d %H:%M:%f', 'now', ?2) \
             WHERE poll_claimed_by = ?1 AND status IN ('pending', 'processing') \
               AND id IN (SELECT value FROM json_each(?3))",
        )
            .bind(claimant)
            .bind(hold)
            .bind(serde_json::Value::from(ids.to_vec()).to_string())
            .execute(&self.pool)
            .await?;
        Ok(renewed.rows_affected())
    }

    pub(super) async fn ping(&self) -> Result<(), sqlx::Error> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    pub(super) async fn clock_now(&self) -> Result<chrono::DateTime<chrono::Utc>, sqlx::Error> {
        Ok(self.now())
    }

    pub(super) async fn list_active_generations_for_tenant(&self, org_id: &str, app_id: Option<&str>) -> Result<Vec<Generation>, sqlx::Error> {
        // The `+` keeps SQLite from an index on the organization, by which it would read all that was ever made there for the few
        // that run.
        let sql = format!(
            "SELECT {} FROM generations WHERE +org_id = ? AND (? IS NULL OR app_id = ?) \
             AND status IN ('pending', 'processing') ORDER BY created_at ASC",
            unasked_generation_cols(SQLITE_UNASKED)
        );
        // As many as there are, so a row at a time.
        let mut rows = sqlx::query_as::<_, GenerationRow>(&sql)
            .bind(org_id)
            .bind(app_id)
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
        let done = sqlx::query("DELETE FROM idempotency_keys WHERE rowid IN (SELECT rowid FROM idempotency_keys WHERE created_at < ? ORDER BY created_at LIMIT ?)")
            .bind(self.now() - crate::db::IDEMPOTENCY_TTL)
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
        // Re-stamp the latency of an ASYNC row when it settles.
        //
        // `/v1/stats` percentiles sample `latency_ms` over rows with
        // `status = 'completed'`. A video/3D submit logs `pending` with the
        // ENQUEUE time (a few ms) as its latency; once those rows settle they
        // join that window and drag p50/p95/p99 down to submit time, which is
        // not a latency anyone asked for. Recording the end-to-end time instead
        // keeps ONE meaning for the metric across every family: how long the
        // caller waited for a usable result. A row that was never `pending` —
        // every sync image row — keeps the latency its handler measured, so
        // `status` here is the pre-update value (SQL evaluates SET expressions
        // against the old row).
        sqlx::query(
            r#"
            UPDATE request_logs
            SET status = ?, error = ?,
                latency_ms = CASE WHEN status = 'pending'
                    THEN MAX(0, CAST((julianday('now') - julianday(created_at)) * 86400000.0 AS INTEGER))
                    ELSE latency_ms END
            WHERE id = ?
            "#,
        )
            .bind(status)
            .bind(error.map(storable))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // Both tables' `created_at` is `datetime('now')` text, so a cutoff in
    // that form compares by the `created_at` index (`request_log_time`).

    pub(super) async fn purge_request_artifacts(&self, before: chrono::DateTime<chrono::Utc>, limit: u32) -> Result<u64, sqlx::Error> {
        let done = sqlx::query(&delete_artifacts("created_at < ?1 ORDER BY created_at", "?2"))
        .bind(request_log_time(before))
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    pub(super) async fn purge_request_logs(&self, before: chrono::DateTime<chrono::Utc>, limit: u32) -> Result<u64, sqlx::Error> {
        // The rows first, then the tags of exactly those rows, in one
        // transaction: SQLite has no foreign key to take the tags.
        let mut tx = self.pool.begin().await?;
        let ids: Vec<String> = sqlx::query_scalar(
            "DELETE FROM request_logs WHERE id IN ( \
                 SELECT id FROM request_logs WHERE created_at < ?1 ORDER BY created_at LIMIT ?2) RETURNING id",
        )
        .bind(request_log_time(before))
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await?;
        delete_tags_of(&mut tx, &ids).await?;
        // And what stands in for the rows of deleted applications.
        sqlx::query("DELETE FROM request_log_sums WHERE day < ?").bind(sums::day_of(before)).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(ids.len() as u64)
    }

    /// Delete request `id` from the log, in `tx`, and add up what stays of it.
    pub(super) async fn delete_log(tx: &mut sqlx::SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
        let logged: Vec<String> = sqlx::query_scalar("SELECT id FROM request_logs WHERE id = ?").bind(id).fetch_all(&mut *tx).await?;
        delete_logs(tx, &logged).await
    }

    pub(super) async fn insert_request_artifact(&self, a: &RequestArtifact) -> Result<(), sqlx::Error> {
        let params_str = a.params_json.as_ref().map(|v| v.to_string());
        let refs_str = a.refs_meta_json.as_ref().map(|v| v.to_string());
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO request_artifacts
                (request_id, media_type, prompt, negative_prompt, params_json, refs_meta_json,
                 output_kind, output_value, output_mime, output_truncated, error_message, created_at,
                 org_id, app_id)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, datetime('now'),
                    COALESCE(?, ?), COALESCE(?, ?))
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
        .bind(a.output_truncated as i32)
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
        // Wrap the increment-and-read in a single transaction so concurrent
        // charges don't double-read the same intermediate state. The
        // RETURNING clause hands us the post-update value atomically.
        let mut tx = self.pool.begin().await?;
        let row: Option<(f64,)> = sqlx::query_as(
            "UPDATE api_keys SET tokens_used = tokens_used + ? \
             WHERE id = ? RETURNING tokens_used"
        )
        .bind(cost_usd)
        .bind(id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        row.map(|r| r.0).ok_or(sqlx::Error::RowNotFound)
    }

    pub(super) async fn queue_webhook_alert(&self, id: &str, org_id: Option<&str>, alert: &crate::db::OutboxAlert, after: chrono::Duration) -> Result<bool, sqlx::Error> {
        let made = sqlx::query(
            "INSERT INTO webhook_outbox (id, generation_id, key_id, org_id, event, payload_json, next_attempt_at, created_at) \
             VALUES (?1, ?1, '', ?2, ?3, ?4, strftime('%Y-%m-%d %H:%M:%f', 'now', ?5), strftime('%Y-%m-%d %H:%M:%f', 'now')) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(org_id)
        .bind(&alert.event)
        .bind(&alert.payload_json)
        .bind(sqlite_seconds(after))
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
        let row = sqlx::query_as::<_, OutboxClaimRow>(
            "UPDATE webhook_outbox \
             SET claimed_by = ?2, claimed_until = strftime('%Y-%m-%d %H:%M:%f', 'now', ?3) \
             WHERE generation_id = ?1 AND status = 'pending' AND attempts = 0 \
               AND (claimed_until IS NULL OR claimed_until < strftime('%Y-%m-%d %H:%M:%f', 'now')) \
             RETURNING id, generation_id, key_id, org_id, attempts, redelivered_at IS NOT NULL AS redelivered, \
                       event, CASE WHEN event IS NOT NULL THEN payload_json END AS alert_json",
        )
        .bind(generation_id)
        .bind(claimant)
        .bind(sqlite_seconds(hold))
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
        // One statement, so SQLite's single writer makes the claim atomic.
        // The due deliveries nobody holds are ranked within their org, the
        // ones `claimant` holds already counted, so it takes at most `per_org`
        // of one org; then the longest due go first.
        let rows = sqlx::query_as::<_, OutboxClaimRow>(
            "UPDATE webhook_outbox \
             SET claimed_by = ?1, claimed_until = strftime('%Y-%m-%d %H:%M:%f', 'now', ?2) \
             WHERE id IN ( \
                 WITH held AS ( \
                     SELECT COALESCE(org_id, '') AS org, COUNT(*) AS n FROM webhook_outbox \
                     WHERE claimed_by = ?1 AND status = 'pending' AND claimed_until >= strftime('%Y-%m-%d %H:%M:%f', 'now') \
                     GROUP BY COALESCE(org_id, '') \
                 ), due AS ( \
                     SELECT o.id, o.next_attempt_at, o.created_at, \
                            ROW_NUMBER() OVER (PARTITION BY COALESCE(o.org_id, '') ORDER BY o.next_attempt_at, o.created_at, o.id) \
                              + COALESCE((SELECT h.n FROM held h WHERE h.org = COALESCE(o.org_id, '')), 0) AS place \
                     FROM webhook_outbox o \
                     WHERE o.status = 'pending' \
                       AND o.next_attempt_at <= strftime('%Y-%m-%d %H:%M:%f', 'now') \
                       AND (o.claimed_until IS NULL OR o.claimed_until < strftime('%Y-%m-%d %H:%M:%f', 'now')) \
                 ) \
                 SELECT id FROM due WHERE place <= ?4 ORDER BY next_attempt_at, created_at, id LIMIT ?3) \
             RETURNING id, generation_id, key_id, org_id, attempts, redelivered_at IS NOT NULL AS redelivered, \
                       event, CASE WHEN event IS NOT NULL THEN payload_json END AS alert_json",
        )
        .bind(claimant)
        .bind(sqlite_seconds(hold))
        .bind(limit as i64)
        .bind(per_org as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(super) async fn webhook_delivery_due(&self) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM webhook_outbox \
             WHERE status = 'pending' AND next_attempt_at <= strftime('%Y-%m-%d %H:%M:%f', 'now') \
               AND (claimed_until IS NULL OR claimed_until < strftime('%Y-%m-%d %H:%M:%f', 'now')))",
        )
        .fetch_one(&self.pool)
        .await
    }

    pub(super) async fn renew_webhook_claims(&self, claimant: &str, ids: &[String], hold: chrono::Duration) -> Result<u64, sqlx::Error> {
        if ids.is_empty() {
            return Ok(0);
        }
        let renewed = sqlx::query(
            "UPDATE webhook_outbox SET claimed_until = strftime('%Y-%m-%d %H:%M:%f', 'now', ?2) \
             WHERE claimed_by = ?1 AND status = 'pending' AND id IN (SELECT value FROM json_each(?3))",
        )
        .bind(claimant)
        .bind(sqlite_seconds(hold))
        .bind(serde_json::Value::from(ids.to_vec()).to_string())
        .execute(&self.pool)
        .await?;
        Ok(renewed.rows_affected())
    }

    pub(super) async fn release_webhook_claims(&self, claimant: &str, keep: &[String]) -> Result<u64, sqlx::Error> {
        let freed = sqlx::query(
            "UPDATE webhook_outbox SET claimed_by = NULL, claimed_until = NULL \
             WHERE claimed_by = ?1 AND status = 'pending' AND id NOT IN (SELECT value FROM json_each(?2))",
        )
        .bind(claimant)
        .bind(serde_json::Value::from(keep.to_vec()).to_string())
        .execute(&self.pool)
        .await?;
        Ok(freed.rows_affected())
    }

    pub(super) async fn finish_webhook_attempt(&self, id: &str, claimant: &str, attempt: &crate::db::OutboxAttempt<'_>) -> Result<bool, sqlx::Error> {
        let (status, after) = (attempt.outcome.status(), attempt.outcome.retry_after());
        let done = sqlx::query(
            "UPDATE webhook_outbox \
             SET status = ?3, attempts = ?4, \
                 next_attempt_at = CASE WHEN ?5 IS NULL THEN next_attempt_at ELSE strftime('%Y-%m-%d %H:%M:%f', 'now', ?5) END, \
                 claimed_by = NULL, claimed_until = NULL, \
                 last_status_code = ?6, last_error = ?7, payload_json = COALESCE(?8, payload_json), \
                 finished_at = CASE WHEN ?3 = 'pending' THEN NULL ELSE strftime('%Y-%m-%d %H:%M:%f', 'now') END \
             WHERE id = ?1 AND claimed_by = ?2 AND status = 'pending'",
        )
        .bind(id)
        .bind(claimant)
        .bind(status)
        .bind(attempt.attempts)
        .bind(after.map(sqlite_seconds))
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
             SET status = 'pending', attempts = 0, next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now'), \
                 claimed_by = NULL, claimed_until = NULL, last_status_code = NULL, last_error = NULL, finished_at = NULL, \
                 redelivered_at = strftime('%Y-%m-%d %H:%M:%f', 'now') \
             WHERE id = ?1 AND key_id = ?2 AND status IN ('delivered', 'failed') \
               AND (redelivered_at IS NULL OR redelivered_at <= strftime('%Y-%m-%d %H:%M:%f', 'now', ?3)) \
             RETURNING {WEBHOOK_OUTBOX_COLS}"
        );
        let redelivered = sqlx::query_as::<_, WebhookOutboxRow>(&sql)
            .bind(delivery_id)
            .bind(key_id)
            .bind(sqlite_seconds(-cooldown))
            .fetch_optional(&self.pool)
            .await?;
        if let Some(row) = redelivered {
            return Ok(crate::db::Redelivery::Redelivered(webhook_outbox_from_row(row)));
        }
        let sql = format!("SELECT {WEBHOOK_OUTBOX_COLS} FROM webhook_outbox WHERE id = ? AND key_id = ?");
        let row = sqlx::query_as::<_, WebhookOutboxRow>(&sql).bind(delivery_id).bind(key_id).fetch_optional(&self.pool).await?;
        Ok(crate::db::traits::redelivery_refused(row.map(webhook_outbox_from_row), cooldown))
    }

    pub(super) async fn purge_webhook_log(&self, days: u32, limit: u32) -> Result<crate::db::WebhookLogPurged, sqlx::Error> {
        let before = format!("-{days} days");
        // Each by its index: a delivery's end and an attempt's time are
        // written and compared in one text form each.
        let deliveries = sqlx::query(
            "DELETE FROM webhook_outbox WHERE id IN ( \
                 SELECT id FROM webhook_outbox \
                 WHERE finished_at < strftime('%Y-%m-%d %H:%M:%f', 'now', ?1) AND status IN ('delivered', 'failed') LIMIT ?2)",
        )
        .bind(&before)
        .bind(i64::from(limit))
        .execute(&self.pool)
        .await?
        .rows_affected();
        let attempts = sqlx::query(
            "DELETE FROM webhook_deliveries WHERE id IN ( \
                 SELECT id FROM webhook_deliveries WHERE created_at < datetime('now', ?1) LIMIT ?2)",
        )
        .bind(&before)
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
        let (guard, sign_in) = live_sign_in_guard(from);
        let sql = format!(
            "INSERT INTO invitations (id, email, role, token, token_hash, invited_by, org_id, expires_at, used_at, created_at) \
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?{guard}"
        );
        let mut q = sqlx::query(&sql)
            .bind(&inv.id)
            .bind(&inv.email)
            .bind(inv.role.as_str())
            .bind(&hash)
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
        self.delete_in_batches(Tenant::Org(id)).await?;
        // Cascade in one transaction, in FK-dependency order. Several tenant
        // tables reference organizations/applications WITHOUT ON DELETE CASCADE
        // (and on sqlite the ADD COLUMN tenant refs carry no FK at all), so a
        // bare `DELETE FROM organizations` fails the FK check once an org has its
        // auto-created default app + owner membership. Delete children first.
        let mut tx = self.pool.begin().await?;
        // What came in since the batches: this takes the write lock, and
        // nothing more comes.
        sqlx::query("DELETE FROM request_artifacts WHERE org_id = ?").bind(id).execute(&mut *tx).await?;
        // Its running jobs are given back to nobody: every budget they were
        // charged to goes with it.
        Self::cancel_jobs(&mut tx, Tenant::Org(id).rows(), &[id]).await?;
        delete_logs_of(&mut tx, Tenant::Org(id), None).await?;
        // generations references api_keys → before api_keys.
        delete_jobs(&mut tx, Tenant::Org(id), None).await?;
        uploads_are_due(&mut tx, "org", id).await?;
        for stmt in [
            "DELETE FROM webhook_deliveries WHERE org_id = ?1",
            "DELETE FROM webhook_deliveries WHERE key_id IN (SELECT id FROM api_keys WHERE org_id = ?1)",
            "DELETE FROM webhook_outbox WHERE org_id = ?1",
            "DELETE FROM api_keys WHERE org_id = ?1",
            // Its own budget, and its apps', keys', members' and end users'.
            "DELETE FROM entity_limits WHERE org_id = ?1",
            "DELETE FROM audit_log WHERE org_id = ?1",
            "DELETE FROM invitations WHERE org_id = ?1",
            "DELETE FROM org_provider_credentials WHERE org_id = ?1",
            "DELETE FROM org_allowed_models WHERE org_id = ?1",
            // Migrations 042/043's triggers delete unused reset links here (see 043's header).
            "DELETE FROM organization_members WHERE org_id = ?1",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        // app-scoped rows for this org's apps, then the apps themselves.
        for stmt in [
            "DELETE FROM app_model_access_ids WHERE app_id IN (SELECT id FROM applications WHERE org_id = ?)",
            "DELETE FROM app_model_access WHERE app_id IN (SELECT id FROM applications WHERE org_id = ?)",
            "DELETE FROM app_storage_credentials WHERE app_id IN (SELECT id FROM applications WHERE org_id = ?)",
            "DELETE FROM app_file_access WHERE app_id IN (SELECT id FROM applications WHERE org_id = ?)",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        sqlx::query("DELETE FROM applications WHERE org_id = ?").bind(id).execute(&mut *tx).await?;
        let deleted = delete_org_row(&mut tx, id, entry).await?;
        tx.commit().await?;
        Ok(deleted)
    }

    pub(super) async fn delete_application(&self, id: &str) -> Result<Option<Vec<String>>, sqlx::Error> {
        let Some(app) = self.get_application(id).await? else { return Ok(None) };
        // With its org: the indexes on what a tenant has begin with the org.
        let tenant = Tenant::App(&app.org_id, id);
        self.delete_in_batches(tenant).await?;
        // Cascade in one transaction, in FK-dependency order. On Postgres the
        // app_id columns reference applications WITHOUT ON DELETE CASCADE, so a
        // bare `DELETE FROM applications` fails once the app has been used; on
        // sqlite (no FK) it instead orphans the children. Either way we delete
        // the app-scoped children first (generations references api_keys →
        // before api_keys), mirroring delete_organization.
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM request_artifacts WHERE org_id = ?1 AND app_id = ?2").bind(&app.org_id).bind(id).execute(&mut *tx).await?;
        let jobs = Self::cancel_jobs(&mut tx, tenant.rows(), &[&app.org_id, id]).await?;
        delete_logs_of(&mut tx, tenant, None).await?;
        delete_jobs(&mut tx, tenant, None).await?;
        // The budgets of its organization, of people and of end users stay.
        Self::give_back_jobs(&mut tx, &jobs).await?;
        uploads_are_due(&mut tx, "app", id).await?;
        for stmt in ["DELETE FROM webhook_deliveries WHERE org_id = ?1 AND app_id = ?2", "DELETE FROM webhook_outbox WHERE org_id = ?1 AND app_id = ?2"] {
            sqlx::query(stmt).bind(&app.org_id).bind(id).execute(&mut *tx).await?;
        }
        for stmt in [
            "DELETE FROM webhook_deliveries WHERE key_id IN (SELECT id FROM api_keys WHERE app_id = ?1)",
            "DELETE FROM entity_limits WHERE (entity_type = 'app' AND entity_id = ?1) \
                OR (entity_type = 'key' AND entity_id IN (SELECT id FROM api_keys WHERE app_id = ?1))",
            "DELETE FROM api_keys WHERE app_id = ?1",
            "DELETE FROM app_model_access_ids WHERE app_id = ?1",
            "DELETE FROM app_model_access WHERE app_id = ?1",
            "DELETE FROM app_storage_credentials WHERE app_id = ?1",
            "DELETE FROM app_file_access WHERE app_id = ?1",
        ] {
            sqlx::query(stmt).bind(id).execute(&mut *tx).await?;
        }
        let result = sqlx::query("DELETE FROM applications WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((result.rows_affected() > 0).then(|| jobs.into_iter().map(|job| job.id).collect()))
    }

    // Times are SQLite's own strftime millisecond text, as the outbox's.

    pub(super) async fn claim_tenant_file_deletions(
        &self,
        of: Option<(&str, &str)>,
        limit: u32,
        hold: chrono::Duration,
    ) -> Result<Vec<crate::db::TenantFileDeletion>, sqlx::Error> {
        // One statement, so SQLite's single writer makes the claim atomic.
        let (scope, tenant) = of.unzip();
        let rows = sqlx::query_as::<_, TenantFileDeletionRow>(
            "UPDATE tenant_file_deletions \
             SET attempts = attempts + 1, next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now', ?3) \
             WHERE id IN ( \
                 SELECT id FROM tenant_file_deletions \
                 WHERE next_attempt_at <= strftime('%Y-%m-%d %H:%M:%f', 'now') \
                   AND (?1 IS NULL OR (scope = ?1 AND tenant_id = ?2)) \
                 ORDER BY next_attempt_at, id LIMIT ?4) \
             RETURNING id, scope, tenant_id, generation_id, url, store, object_key, attempts",
        )
        .bind(scope)
        .bind(tenant)
        .bind(sqlite_seconds(hold))
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(super) async fn retry_tenant_file_deletion(&self, id: i64, attempts: i32, after: chrono::Duration, error: &str) -> Result<bool, sqlx::Error> {
        let done = sqlx::query(
            "UPDATE tenant_file_deletions SET next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now', ?3), last_error = ?4 \
             WHERE id = ?1 AND attempts = ?2",
        )
        .bind(id)
        .bind(attempts)
        .bind(sqlite_seconds(after))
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
        // One statement, so SQLite's single writer checks and takes the room at once.
        let reserved: Option<i64> = sqlx::query_scalar(
            "INSERT INTO tenant_file_deletions (scope, tenant_id, generation_id, url, size_bytes, attempts, next_attempt_at, created_at, store, object_key) \
             SELECT ?1, ?2, ?3, ?4, ?5, 0, strftime('%Y-%m-%d %H:%M:%f', 'now', ?6), strftime('%Y-%m-%d %H:%M:%f', 'now'), ?8, ?9 \
             WHERE NOT EXISTS (SELECT 1 FROM tenant_file_deletions WHERE scope = ?1 AND tenant_id = ?2 AND generation_id = ?3) \
               AND (SELECT COALESCE(SUM(size_bytes), 0) FROM tenant_file_deletions WHERE scope = ?1 AND tenant_id = ?2) + ?5 <= ?7 \
             RETURNING id",
        )
        .bind(scope)
        .bind(tenant_id)
        .bind(upload_id)
        .bind(&file.url)
        .bind(size)
        .bind(sqlite_seconds(keep))
        .bind(cap)
        .bind(file.place.as_ref().map(|p| &p.store))
        .bind(file.place.as_ref().map(|p| &p.key))
        .fetch_optional(&self.pool)
        .await?;
        if let Some(id) = reserved {
            return Ok(UploadReservation::Reserved(id));
        }
        let used: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tenant_file_deletions WHERE scope = ? AND tenant_id = ? AND generation_id = ?)")
            .bind(scope)
            .bind(tenant_id)
            .bind(upload_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(if used { UploadReservation::Used } else { UploadReservation::Full })
    }

    pub(super) async fn settle_upload(&self, id: i64, size: i64) -> Result<bool, sqlx::Error> {
        let done = sqlx::query(
            "UPDATE tenant_file_deletions SET size_bytes = ?2 \
             WHERE id = ?1 AND attempts = 0 AND next_attempt_at > strftime('%Y-%m-%d %H:%M:%f', 'now')",
        )
        .bind(id)
        .bind(size)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub(super) fn request_rows_reference_their_tenant(&self) -> bool {
        false
    }

    pub(super) async fn generations_due_for_retention(
        &self,
        app_id: Option<&str>,
        cutoff: chrono::DateTime<chrono::Utc>,
        limit: i64,
    ) -> Result<Vec<crate::db::FilesDue>, sqlx::Error> {
        let cols = format!("id, app_id, result_url, {SQLITE_FILES} AS metadata");
        let rows = match app_id {
            Some(app) => {
                let sql = format!("SELECT {cols} FROM generations WHERE app_id = ? AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store') AND status IN ('completed', 'failed', 'cancelled') AND julianday(created_at) < julianday(?) ORDER BY files_delete_attempted_at ASC NULLS FIRST, created_at ASC LIMIT ?");
                sqlx::query_as::<_, FilesDueRow>(&sql).bind(app).bind(cutoff.to_rfc3339()).bind(limit).fetch_all(&self.pool).await?
            }
            None => {
                let sql = format!("SELECT {cols} FROM generations WHERE (app_id IS NULL OR app_id NOT IN (SELECT app_id FROM app_file_access WHERE retention_days IS NOT NULL)) AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store') AND status IN ('completed', 'failed', 'cancelled') AND julianday(created_at) < julianday(?) ORDER BY files_delete_attempted_at ASC NULLS FIRST, created_at ASC LIMIT ?");
                sqlx::query_as::<_, FilesDueRow>(&sql).bind(cutoff.to_rfc3339()).bind(limit).fetch_all(&self.pool).await?
            }
        };
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub(super) async fn note_files_delete_failed(&self, id: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE generations SET files_delete_attempted_at = strftime('%Y-%m-%d %H:%M:%f', 'now') WHERE id = ? AND (files_deleted_at IS NULL OR files_deleted_reason = 'local_store')")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(super) async fn revoke_links(&self, scope: &str, scope_id: &str, at: chrono::DateTime<chrono::Utc>) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO link_revocations (scope, scope_id, revoked_at) VALUES (?, ?, ?) ON CONFLICT (scope, scope_id) DO UPDATE SET revoked_at = max(link_revocations.revoked_at, excluded.revoked_at)")
            .bind(scope)
            .bind(scope_id)
            .bind(at)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(super) fn single_writer(&self) -> bool {
        true
    }
}

/// Compute p50/p95/p99 from a sorted vec of (latency_ms,) rows.
pub(crate) fn compute_percentiles(rows: Vec<(i64,)>, window_minutes: i64) -> LatencyPercentiles {
    let n = rows.len();
    if n == 0 {
        return LatencyPercentiles { p50_ms: 0.0, p95_ms: 0.0, p99_ms: 0.0, sample_count: 0, window_minutes };
    }
    let values: Vec<f64> = rows.into_iter().map(|(v,)| v as f64).collect();
    let percentile = |pct: f64| -> f64 {
        // Nearest-rank method
        let rank = ((pct / 100.0) * n as f64).ceil() as usize;
        let idx = rank.saturating_sub(1).min(n - 1);
        values[idx]
    };
    LatencyPercentiles {
        p50_ms: percentile(50.0),
        p95_ms: percentile(95.0),
        p99_ms: percentile(99.0),
        sample_count: n as u64,
        window_minutes,
    }
}

/// `t` as the request log writes its `created_at` (`datetime('now')`:
/// `2026-11-15 08:05:09`, UTC), so a comparison with it uses the index.
fn request_log_time(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// `d` as a SQLite date-time modifier of fractional seconds, e.g. `+30.000 seconds`.
fn sqlite_seconds(d: chrono::Duration) -> String {
    format!("{:+.3} seconds", d.num_milliseconds() as f64 / 1000.0)
}

/// The last writes of an org's delete, in its transaction: the org's own row,
/// and who deleted it. Whether there was such an org.
async fn delete_org_row(tx: &mut sqlx::SqliteConnection, id: &str, entry: Option<&AuditLogEntry>) -> Result<bool, sqlx::Error> {
    if sqlx::query("DELETE FROM organizations WHERE id = ?").bind(id).execute(&mut *tx).await?.rows_affected() == 0 {
        return Ok(false);
    }
    if let Some(entry) = entry {
        // An org that isn't there is none: on Postgres a foreign key would
        // refuse the entry, and the delete with it.
        let org_id = sqlx::query_scalar("SELECT id FROM organizations WHERE id = ?").bind(&entry.org_id).fetch_optional(&mut *tx).await?;
        SqliteDatabase::insert_audit_entry(&mut *tx, &AuditLogEntry { org_id, ..entry.clone() }).await?;
    }
    Ok(true)
}

/// An org, or an app of an org (org, app), whose rows a delete takes.
#[derive(Clone, Copy)]
pub(super) enum Tenant<'a> {
    Org(&'a str),
    App(&'a str, &'a str),
}

impl<'a> Tenant<'a> {
    /// The rows it has in a table with an org and an app, as SQL that the
    /// tables' indexes serve: org `?1`, app `?2`.
    fn rows(self) -> &'static str {
        match self {
            Tenant::Org(_) => "org_id = ?1",
            Tenant::App(..) => "org_id = ?1 AND app_id = ?2",
        }
    }

    /// What [`Self::rows`] binds.
    fn ids(self) -> (&'a str, Option<&'a str>) {
        match self {
            Tenant::Org(org) => (org, None),
            Tenant::App(org, app) => (org, Some(app)),
        }
    }

    /// It as a file deletion names it: scope and id.
    fn scope(self) -> (&'static str, &'a str) {
        match self {
            Tenant::Org(org) => ("org", org),
            Tenant::App(_, app) => ("app", app),
        }
    }
}

/// The generations one batch of a tenant's delete takes: each is read for its
/// files.
const JOBS_PER_BATCH: u32 = 1000;

impl SqliteDatabase {
    /// Delete the rows of `tenant` that are as many as its requests, a batch at
    /// a time and with a pause in between, before the transaction that deletes
    /// the tenant itself. SQLite takes one writer at a time, and one that
    /// deleted them all at once would hold up everyone else's requests for
    /// seconds. A stop in the middle leaves the tenant without some of its
    /// history, and its delete can be asked for again.
    pub(super) async fn delete_in_batches(&self, tenant: Tenant<'_>) -> Result<(), sqlx::Error> {
        use crate::proxy::retention::{REQUEST_LOG_BATCH, SINGLE_WRITER_PAUSE};
        let ((org, app), rows) = (tenant.ids(), tenant.rows());
        let artifacts = delete_artifacts(rows, "?3");
        loop {
            let done = sqlx::query(&artifacts).bind(org).bind(app).bind(REQUEST_LOG_BATCH.artifacts).execute(&self.pool).await?.rows_affected();
            if !more_artifacts(done, REQUEST_LOG_BATCH.artifacts) {
                break;
            }
            tokio::time::sleep(SINGLE_WRITER_PAUSE).await;
        }
        loop {
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let done = delete_logs_of(&mut tx, tenant, Some(REQUEST_LOG_BATCH.logs)).await?;
            tx.commit().await?;
            if done < REQUEST_LOG_BATCH.logs as usize {
                break;
            }
            tokio::time::sleep(SINGLE_WRITER_PAUSE).await;
        }
        loop {
            let mut tx = self.pool.begin().await?;
            let done = delete_jobs(&mut tx, tenant, Some(JOBS_PER_BATCH)).await?;
            tx.commit().await?;
            if done < JOBS_PER_BATCH as usize {
                return Ok(());
            }
            tokio::time::sleep(SINGLE_WRITER_PAUSE).await;
        }
    }
}

/// Delete, in `tx`, the requests of `tenant` from the log ([`delete_logs`]). Returns how many went.
///
/// With a `limit`, at most as many, of those that have ended: what a running job
/// comes to is known once it ends, or goes with its tenant.
async fn delete_logs_of(tx: &mut sqlx::SqliteConnection, tenant: Tenant<'_>, limit: Option<u32>) -> Result<usize, sqlx::Error> {
    let ((org, app), rows) = (tenant.ids(), tenant.rows());
    let ended = if limit.is_some() { " AND status <> 'pending'" } else { "" };
    // A limit of -1 is none.
    let ids: Vec<String> = sqlx::query_scalar(&format!("SELECT id FROM request_logs WHERE {rows}{ended} LIMIT ?3"))
        .bind(org)
        .bind(app)
        .bind(limit.map_or(-1, i64::from))
        .fetch_all(&mut *tx)
        .await?;
    delete_logs(tx, &ids).await?;
    Ok(ids.len())
}

/// Delete, in `tx`, the requests `ids` from the log, with their spend tags, and
/// add up what stays of them ([`sums`]).
async fn delete_logs(tx: &mut sqlx::SqliteConnection, ids: &[String]) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    let these = serde_json::to_string(ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    let rows = "request_logs WHERE id IN (SELECT value FROM json_each(?1))";
    for stmt in [sums::add_up(rows, "substr(created_at, 1, 10)"), format!("DELETE FROM {rows}")] {
        sqlx::query(&stmt).bind(&these).execute(&mut *tx).await?;
    }
    delete_tags_of(tx, ids).await
}

/// Delete the spend tags of the requests `ids`, whose log rows went in `tx`:
/// SQLite has no foreign key to take them.
async fn delete_tags_of(tx: &mut sqlx::SqliteConnection, ids: &[String]) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids = serde_json::to_string(ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
    sqlx::query("DELETE FROM request_log_tags WHERE request_id IN (SELECT value FROM json_each(?1))").bind(ids).execute(tx).await?;
    Ok(())
}

/// Delete, in `tx`, the generations of `tenant`, and record each file litegen
/// kept for one whose files aren't deleted yet ([`files_of`]), for
/// `proxy::tenant_files` to delete from litegen's store (migration 031).
/// Returns how many went. The delete itself reads them, so none changes in
/// between.
///
/// With a `limit`, at most as many, of those that have ended: one that runs
/// goes with its tenant, or it could end, and store files, with its row gone
/// and its app still standing.
async fn delete_jobs(tx: &mut sqlx::SqliteConnection, tenant: Tenant<'_>, limit: Option<u32>) -> Result<usize, sqlx::Error> {
    use futures::TryStreamExt;
    let ((org, app), rows) = (tenant.ids(), tenant.rows());
    let which = if limit.is_some() { " AND status IN ('completed', 'failed', 'cancelled')" } else { "" };
    let sql = format!(
        "DELETE FROM generations WHERE id IN (SELECT id FROM generations WHERE {rows}{which} LIMIT ?3) \
         RETURNING id, result_url, metadata, files_deleted_at IS NOT NULL"
    );
    // Read as a stream: only the files are kept, never every row's metadata.
    let (mut deleted, mut files) = (0, Vec::new());
    {
        // A limit of -1 is none.
        let mut gone = sqlx::query_as::<_, (String, Option<String>, Option<String>, bool)>(&sql).bind(org).bind(app).bind(limit.map_or(-1, i64::from)).fetch(&mut *tx);
        while let Some((generation, result_url, metadata, files_deleted)) = gone.try_next().await? {
            deleted += 1;
            if !files_deleted {
                files.extend(files_of(&generation, result_url.as_deref(), metadata.as_deref()));
            }
        }
    }
    let (scope, id) = tenant.scope();
    for chunk in files.chunks(TENANT_FILES_PER_INSERT) {
        file_deletions(scope, id, chunk, chrono::Duration::zero()).build().execute(&mut *tx).await?;
    }
    Ok(deleted)
}

/// The uploads (migration 045) of org or app `id`, an org's apps' too, are its
/// files to delete now, whatever was left of their day.
async fn uploads_are_due(tx: &mut sqlx::SqliteConnection, scope: &str, id: &str) -> Result<(), sqlx::Error> {
    let apps = if scope == "org" { "tenant_id IN (SELECT id FROM applications WHERE org_id = ?2)" } else { "tenant_id = ?2" };
    sqlx::query(&format!(
        "UPDATE tenant_file_deletions SET scope = ?1, tenant_id = ?2, next_attempt_at = strftime('%Y-%m-%d %H:%M:%f', 'now') \
         WHERE size_bytes IS NOT NULL AND ((scope = 'app' AND {apps}) OR (scope = ?1 AND tenant_id = ?2))"
    ))
    .bind(scope)
    .bind(id)
    .execute(tx)
    .await?;
    Ok(())
}

/// The insert that records `files`, each with its generation, as files to
/// delete, of `scope` `tenant` and due `after` from now. Up to
/// [`TENANT_FILES_PER_INSERT`] of them.
fn file_deletions<'a>(scope: &'a str, tenant: &'a str, files: &'a [(String, KeptFile)], after: chrono::Duration) -> QueryBuilder<'a, sqlx::Sqlite> {
    let mut insert = QueryBuilder::new(
        "INSERT INTO tenant_file_deletions (scope, tenant_id, generation_id, url, store, object_key, attempts, next_attempt_at, created_at) ",
    );
    insert.push_values(files, |mut row, (generation, file)| {
        row.push_bind(scope)
            .push_bind(tenant)
            .push_bind(generation.as_str())
            .push_bind(file.url.as_str())
            .push_bind(file.place.as_ref().map(|p| p.store.as_str()))
            .push_bind(file.place.as_ref().map(|p| p.key.as_str()))
            .push("0, strftime('%Y-%m-%d %H:%M:%f', 'now', ")
            .push_bind_unseparated(sqlite_seconds(after))
            .push_unseparated("), strftime('%Y-%m-%d %H:%M:%f', 'now')");
    });
    insert
}

/// The clause that makes an insert (`INSERT … SELECT <values>`) land only
/// while the sign-in `from` is live (review round 6, finding 2), and the id
/// it binds after the values; nothing for the master key. SQLite runs one
/// writer at a time, so a reset, a deactivation or a password change commits
/// wholly before or after the statement.
fn live_sign_in_guard(from: crate::db::SignIn<'_>) -> (&'static str, Option<&str>) {
    use crate::db::SignIn;
    match from {
        SignIn::MasterKey => ("", None),
        SignIn::Session(id) => (
            " WHERE EXISTS (SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id \
             WHERE s.id = ? AND u.is_active AND s.sign_in_epoch = u.sign_in_epoch)",
            Some(id),
        ),
        SignIn::Grant(id) => (
            " WHERE EXISTS (SELECT 1 FROM mcp_oauth_grants g JOIN users u ON u.id = g.user_id \
             WHERE g.id = ? AND g.revoked_at IS NULL AND u.is_active AND g.sign_in_epoch = u.sign_in_epoch)",
            Some(id),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `while executing migrations: … database or disk is full`: which file that is, and that it wants room or rights, was for
    /// whoever read it to find out.
    #[tokio::test]
    async fn a_migration_that_finds_no_room_names_the_file() {
        let small = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        let mut connection = small.pool().writer().acquire().await.unwrap();
        let pages: i64 = sqlx::query_scalar("PRAGMA page_count").fetch_one(&mut *connection).await.unwrap();
        sqlx::query(&format!("PRAGMA max_page_count = {pages}")).execute(&mut *connection).await.unwrap();
        for (named, says) in [(true, "/data/litegen.db"), (false, READ_AS_A_FILE)] {
            let full = sqlx::query("CREATE TABLE t AS SELECT randomblob(1000000) AS x").execute(&mut *connection).await.unwrap_err();
            let file = DatabaseFile { path: PathBuf::from("/data/litegen.db"), creates: true, named };
            let refused = file.migration_failed(MigrateError::ExecuteMigration(full, 1)).to_string();
            assert!(refused.contains(says) && refused.contains("disk is full") && refused.contains("must have room"), "{refused}");
        }
        // Without room for the files beside it SQLite can't open it any more.
        let gone = sqlx::ConnectOptions::connect(&SqliteConnectOptions::from_str("sqlite:///nowhere/at/all.db").unwrap()).await.map(|_| ()).unwrap_err();
        let file = DatabaseFile { path: PathBuf::from("/data/litegen.db"), creates: true, named: true };
        let refused = file.migration_failed(MigrateError::Execute(gone)).to_string();
        assert!(refused.contains("/data/litegen.db") && refused.contains("unable to open"), "{refused}");
    }

    #[tokio::test]
    async fn org_provider_credential_roundtrip() {
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        // org FK target
        sqlx::query("INSERT INTO organizations (id, name, slug, created_at) VALUES ('o1','Org1','org1',datetime('now'))")
            .execute(db.pool()).await.unwrap();

        db.upsert_org_provider_credential("o1", "openai", "CT", "NONCE", Some("…1234")).await.unwrap();
        assert_eq!(db.get_org_provider_credential("o1", "openai").await.unwrap(), Some(("CT".into(), "NONCE".into())));

        let list = db.list_org_provider_credentials("o1").await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].provider, "openai");
        assert_eq!(list[0].display_hint.as_deref(), Some("…1234"));

        // upsert overwrites
        db.upsert_org_provider_credential("o1", "openai", "CT2", "N2", Some("…9999")).await.unwrap();
        assert_eq!(db.get_org_provider_credential("o1", "openai").await.unwrap(), Some(("CT2".into(), "N2".into())));

        assert!(db.delete_org_provider_credential("o1", "openai").await.unwrap());
        assert_eq!(db.get_org_provider_credential("o1", "openai").await.unwrap(), None);
        assert!(!db.delete_org_provider_credential("o1", "openai").await.unwrap());
    }

    #[tokio::test]
    async fn resolves_org_credential_for_request() {
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        sqlx::query("INSERT INTO organizations (id, name, slug, created_at) VALUES ('o1','O','o1',datetime('now'))")
            .execute(db.pool()).await.unwrap();
        db.upsert_org_provider_credential("o1", "mock", "CT", "N", Some("…1")).await.unwrap();
        // get_org_provider_credential is what the resolver now calls:
        assert!(db.get_org_provider_credential("o1", "mock").await.unwrap().is_some());
        assert!(db.get_org_provider_credential("o2", "mock").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn migration_creates_org_cred_table_and_drops_app_table() {
        // Fresh in-memory DB with all migrations (incl. 013) applied.
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        let pool = db.pool();

        // New org-scoped table exists and starts empty.
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM org_provider_credentials").fetch_one(pool).await.unwrap();
        assert_eq!(n, 0, "fresh org cred table starts empty");

        // Old per-app table is gone.
        let dropped = sqlx::query("SELECT 1 FROM provider_credentials LIMIT 1").fetch_optional(pool).await;
        assert!(dropped.is_err(), "provider_credentials table should be dropped by migration 013");
    }
}
