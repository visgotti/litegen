//! A job's row, from its submit to its end, on the SQLite and Postgres stores
//! ([`DatabaseStore::record_job`], [`DatabaseStore::end_job`]).
//!
//! Each step is one transaction over every row it touches, so the money and
//! the rows can't disagree, whatever stops the process or the database in
//! between:
//!
//! - **The submit:** the request-log row and the generation row, whole: who
//!   pays for it, what it keeps and how it is polled are there from the start,
//!   so no poll, cancel or refund ever reads a row without them. A picture
//!   that is there at once has only the generation's, in one statement.
//! - **The end:** the generation's last write, its request log's, and for a job
//!   that ended `failed` or `cancelled` its price given back, to its key's
//!   quota and to every limits row it was charged against
//!   (`metadata.billing`). A step that fails leaves the job in flight,
//!   and the next observer ends it.
//! - **The end of its application:** the delete ends the jobs that still run as a
//!   cancel does ([`cancel_jobs`](SqliteDatabase::cancel_jobs)), in its own
//!   transaction, before the rows go that say whom each was charged to.
//!
//! The rows are always taken in one order: the log's, the generation's (as an
//! org's or app's delete takes them), then the key's and the limits rows in the
//! order every give-back of a reservation takes them. Two transactions that
//! meet then never each hold a row the other waits for.
//!
//! One body serves both stores: sqlx reads `$1` on SQLite as Postgres does.
//!
//! [`DatabaseStore::record_job`]: crate::db::DatabaseStore::record_job
//! [`DatabaseStore::end_job`]: crate::db::DatabaseStore::end_job

use super::enforce::{owed_back, ChargedLimit};
use super::reservations_sql::{charged_to, give_back_pg, give_back_sqlite};
use crate::api::middleware::{DEFAULT_APP_ID, DEFAULT_ORG_ID};
use crate::db::rows::{generation_from_row, storable, GenerationRow};
use crate::db::rows::GENERATION_COLS;
use crate::db::{lease_is_free, merge_metadata, GenerationStore, JobEnd, JobEnded, JobStart, NewJob, PostgresDatabase, SqliteDatabase};
use crate::providers::Made;
use crate::types::GenerationStatus;

/// How often an end is tried when the row's metadata changes between its read
/// and its write. Only a burst of writers can sustain that.
const ATTEMPTS: usize = 32;

/// A job that was cancelled with its application ([`SqliteDatabase::cancel_jobs`]).
pub(crate) struct Cancelled {
    pub(crate) id: String,
    /// Whom its price goes back to beside its key.
    pub(crate) owed_to: Vec<ChargedLimit>,
    key_id: Option<uuid::Uuid>,
    usd: f64,
}

macro_rules! job_rows {
    // `done`: when a job that is over from the start ended, as SQL over what `$clock` answers: the database's clock is read
    // in the statement itself.
    // `lock`: what makes a `SELECT` hold its rows. SQLite has one writer, whom nobody can disturb.
    ($store:ty, $db:ty, now: $now:literal, done: $clock:ident, $done:literal, latency: $latency:literal, lock: $lock:literal, give_back: $give_back:path) => {
        impl $store {
            /// [`DatabaseStore::record_job`](crate::db::DatabaseStore::record_job).
            pub(crate) async fn insert_job(&self, job: &NewJob<'_>) -> Result<(), sqlx::Error> {
                let JobStart::Submitted { latency_ms, metadata } = job.start else {
                    return self.insert_job_row(self.pool(), job).await;
                };
                let mut tx = self.pool().begin().await?;
                Self::insert_logged_request(&mut *tx, &job.logged(latency_ms, metadata)).await?;
                Self::insert_tags(&mut *tx, job.id, &job.attributed.tags).await?;
                self.insert_job_row(&mut *tx, job).await?;
                tx.commit().await
            }

            async fn insert_job_row<'e, E: sqlx::Executor<'e, Database = $db>>(&self, executor: E, job: &NewJob<'_>) -> Result<(), sqlx::Error> {
                let (status, progress, result_url, done) = match job.start {
                    JobStart::Submitted { .. } => ("pending", 0, None, None),
                    JobStart::Completed { result_url } => ("completed", 100, result_url, Some(self.$clock())),
                };
                sqlx::query(concat!(
                    "INSERT INTO generations (id, key_id, user_id, model, provider, media_type, status, progress, provider_job_id, result_url, \
                                              cost_usd, metadata, org_id, app_id, completed_at, created_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, ", $done, ", ", $now, ")"
                ))
                .bind(job.id)
                .bind(job.attributed.key_id.as_deref())
                .bind(job.attributed.user_id.as_deref())
                .bind(job.model)
                .bind(job.provider)
                .bind(job.media_type)
                .bind(status)
                .bind(progress)
                .bind(job.provider_job_id)
                .bind(result_url)
                .bind(job.cost_usd)
                .bind(job.metadata.to_string())
                .bind(job.org_id.unwrap_or(DEFAULT_ORG_ID))
                .bind(job.app_id.unwrap_or(DEFAULT_APP_ID))
                .bind(done)
                .execute(executor)
                .await?;
                Ok(())
            }

            /// [`DatabaseStore::end_job`](crate::db::DatabaseStore::end_job).
            pub(crate) async fn finish_job(&self, id: &str, end: &JobEnd<'_>) -> Result<JobEnded, sqlx::Error> {
                for _ in 0..ATTEMPTS {
                    let found: Option<GenerationRow> = sqlx::query_as(&format!("SELECT {GENERATION_COLS} FROM generations WHERE id = $1"))
                        .bind(id)
                        .fetch_optional(self.pool())
                        .await?;
                    let Some(found) = found else { return Ok(JobEnded::Missing) };
                    // Exactly as stored: what the write below checks it still is.
                    let read = found.metadata.clone();
                    let job = generation_from_row(found);
                    if job.status.is_terminal() {
                        return Ok(JobEnded::Before(Box::new(job)));
                    }
                    let now = self.clock_now().await?;
                    if end.yields_to.is_some_and(|w| !lease_is_free(job.metadata.as_ref(), w.work, w.claimant, w.ttl, now)) {
                        return Ok(JobEnded::Busy);
                    }
                    let metadata = match end.metadata {
                        Some(patch) => Some(merge_metadata(job.metadata.as_ref(), patch).to_string()),
                        None => read.clone(),
                    };
                    let undelivered = matches!(end.status, GenerationStatus::Failed | GenerationStatus::Cancelled);
                    let refund = if undelivered { job.cost_usd.max(0.0) } else { 0.0 };
                    let status = end.status.to_string();

                    let mut tx = self.pool().begin().await?;
                    // An async row's latency is its submit's until it ends, and
                    // from then on how long its caller waited for a result, which
                    // `/v1/stats` reads for every kind of request alike.
                    sqlx::query(concat!(
                        "UPDATE request_logs SET status = $1, error = $2, cost_usd = CASE WHEN $3 THEN 0 ELSE cost_usd END, \
                                latency_ms = CASE WHEN status = 'pending' THEN ", $latency, " ELSE latency_ms END \
                         WHERE id = $4"
                    ))
                    .bind(&status)
                    .bind(end.error().map(storable))
                    .bind(refund > 0.0)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                    let ended: Option<GenerationRow> = sqlx::query_as(&format!(
                        "UPDATE generations SET status = $1, progress = COALESCE($2, progress), result_url = $3, error_message = $4, \
                                completed_at = $5, metadata = $6, cost_usd = CASE WHEN $7 THEN 0 ELSE cost_usd END \
                         WHERE id = $8 AND status IN ('pending', 'processing') AND metadata IS NOT DISTINCT FROM $9 \
                         RETURNING {GENERATION_COLS}"
                    ))
                    .bind(&status)
                    .bind(end.progress)
                    .bind(end.result_url.map(storable))
                    .bind(end.error().map(storable))
                    .bind(now)
                    .bind(metadata)
                    .bind(refund > 0.0)
                    .bind(id)
                    .bind(read)
                    .fetch_optional(&mut *tx)
                    .await?;
                    let Some(ended) = ended else {
                        // Another observer wrote the row since it was read.
                        tx.rollback().await?;
                        continue;
                    };
                    if refund > 0.0 {
                        $give_back(&mut tx, &charged_to(job.key_id.as_ref(), &owed_back(job.metadata.as_ref(), end.made()), refund)).await?;
                    }
                    tx.commit().await?;
                    return Ok(JobEnded::Here { row: Box::new(generation_from_row(ended)), refunded_usd: refund });
                }
                Err(sqlx::Error::Protocol(format!("generation {id} kept changing under {ATTEMPTS} attempts to end it")))
            }

            /// Cancel, in `tx`, the jobs that still run of those `which` picks, a condition on the columns that a generation
            /// shares with its request's log (`app_id = $1`, given `ids`). The log then says that each was cancelled, at $0.
            /// The rest is the caller's, in the same transaction: to delete their rows, and to give each back what it was
            /// charged ([`Self::give_back_jobs`]) once it holds their keys.
            pub(crate) async fn cancel_jobs(tx: &mut crate::db::Held<$db>, which: &str, ids: &[&str]) -> Result<Vec<Cancelled>, sqlx::Error> {
                // Whoever ends a job begins with its log's row: from here on nobody ends one of these, and one that just
                // ended is seen as it ended.
                let held = format!("SELECT id FROM request_logs WHERE status = 'pending' AND {which}{}", $lock);
                let mut held = sqlx::query(&held);
                for id in ids {
                    held = held.bind(*id);
                }
                held.execute(&mut *tx).await?;
                let running = format!("generations WHERE status IN ('pending', 'processing') AND {which}");
                let found = format!("SELECT id, key_id, cost_usd, metadata FROM {running} ORDER BY id{}", $lock);
                let mut found = sqlx::query_as::<_, (String, Option<String>, f64, Option<String>)>(&found);
                for id in ids {
                    found = found.bind(*id);
                }
                let jobs: Vec<Cancelled> = found
                    .fetch_all(&mut *tx)
                    .await?
                    .into_iter()
                    .map(|(id, key_id, usd, metadata)| {
                        let metadata: Option<serde_json::Value> = metadata.and_then(|text| serde_json::from_str(&text).ok());
                        // Its vendor may go on with it, and bill the gateway.
                        Cancelled { id, owed_to: owed_back(metadata.as_ref(), Made::Maybe), key_id: key_id.and_then(|key| key.parse().ok()), usd: usd.max(0.0) }
                    })
                    .collect();
                if !jobs.is_empty() {
                    let ended = format!(
                        "UPDATE request_logs SET status = 'cancelled', cost_usd = 0, latency_ms = CASE WHEN status = 'pending' THEN {} ELSE latency_ms END \
                         WHERE id IN (SELECT id FROM {running})",
                        $latency
                    );
                    let mut ended = sqlx::query(&ended);
                    for id in ids {
                        ended = ended.bind(*id);
                    }
                    ended.execute(&mut *tx).await?;
                }
                Ok(jobs)
            }

            /// Give back, in `tx`, what cancelled `jobs` were charged.
            pub(crate) async fn give_back_jobs(tx: &mut crate::db::Held<$db>, jobs: &[Cancelled]) -> Result<(), sqlx::Error> {
                let owed: Vec<_> = jobs.iter().filter(|job| job.usd > 0.0).flat_map(|job| charged_to(job.key_id.as_ref(), &job.owed_to, job.usd)).collect();
                $give_back(tx, &owed).await
            }
        }
    };
}

job_rows!(
    SqliteDatabase,
    sqlx::Sqlite,
    now: "datetime('now')",
    done: now,
    "$15",
    latency: "MAX(0, CAST((julianday('now') - julianday(created_at)) * 86400000.0 AS INTEGER))",
    lock: "",
    give_back: give_back_sqlite
);
job_rows!(
    PostgresDatabase,
    sqlx::Postgres,
    now: "NOW()",
    done: clock_offset_secs,
    "NOW() + make_interval(secs => $15)",
    latency: "GREATEST(0, (EXTRACT(EPOCH FROM (NOW() - created_at)) * 1000)::BIGINT)",
    lock: " FOR UPDATE",
    give_back: give_back_pg
);
