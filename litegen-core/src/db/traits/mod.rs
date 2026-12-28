use async_trait::async_trait;
use super::Listed;
use uuid::Uuid;

use crate::auth::lockout::PasswordCheck;
use super::GenerationText;
use crate::store::KeptFile;
use crate::types::*;

mod accounts;
mod api_keys;
mod audit;
mod exports;
mod files;
mod generations;
mod idempotency;
mod orgs;
mod request_logs;
mod webhooks;

pub use accounts::*;
pub use api_keys::*;
pub use audit::*;
pub use exports::*;
pub use files::*;
pub use generations::*;
pub use idempotency::*;
pub use orgs::*;
pub use request_logs::*;
pub use webhooks::*;

/// Trait defining the database operations. Implementations exist for SQLite and PostgreSQL.
#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait DatabaseStore: GenerationStore + IdempotencyStore + RequestLogStore + StatsStore + AuditStore + ApiKeyStore + WebhookStore + AccountStore + OrgStore + FileStore + Send + Sync {
    /// The active key with hash `key_hash`, where the person who made it
    /// stands in the key's org ([`KeyOwner`]), and whether that org is
    /// suspended: what authenticating a key needs, in one statement where the
    /// store can (review 2026-11-11, P14).
    /// A key with no org counts as `null_org`'s (`None`: no org at all, so an
    /// owned key with no org is [`KeyOwner::Gone`]). This default runs the
    /// lookups it replaces.
    async fn lookup_api_key_with_owner(&self, key_hash: &str, null_org: Option<&str>) -> Result<Option<FoundKey>, sqlx::Error> {
        key_owner_by_lookups(self, key_hash, null_org).await
    }

    /// Whether the database takes one writer at a time (SQLite), so a long
    /// run of writes holds up every other: the retention sweep's purges of
    /// the request log and the webhook log then wait between their batches
    /// (`proxy::retention::SINGLE_WRITER_PAUSE`). Postgres locks only the rows
    /// a write touches.
    fn single_writer(&self) -> bool {
        false
    }

    // ─── Management ─────────────────────────────────────────────────────

    /// The management-API store (limits, end users, spend, runtime config),
    /// when this backend has one. Test doubles keep the `None` default and the
    /// management endpoints answer 501 against them.
    fn management(&self) -> Option<&dyn crate::management::store::ManagementStore> {
        None
    }

    /// The MCP OAuth store (clients, requests, grants, tokens), when this
    /// backend has one. Test doubles keep the `None` default, and MCP then
    /// offers no OAuth.
    fn mcp_oauth(&self) -> Option<&dyn crate::mcp::oauth::store::McpOAuthStore> {
        None
    }

    /// Where billed requests record what they reserve (migration 030), when
    /// this backend keeps it. Test doubles keep the `None` default, and their
    /// requests reserve unrecorded, as before 030.
    fn reservations(&self) -> Option<&dyn crate::management::reservations::ReservationStore> {
        None
    }

    // ─── A job's row, from its submit to its end ────────────────────────

    /// Write `job`'s row whole and, for a submitted one, its request log's, in
    /// one transaction: a submit is recorded with everything a poll, a cancel
    /// or a refund needs, or not at all.
    ///
    /// The default writes them one after another, which is all a test double
    /// needs; both stores override it (`management::job_rows`).
    async fn record_job(&self, job: &NewJob<'_>) -> Result<(), sqlx::Error> {
        if let JobStart::Submitted { latency_ms, metadata } = job.start {
            self.log(&job.logged(latency_ms, metadata)).await?;
        }
        let key_id = job.attributed.key_id.as_deref().and_then(|id| Uuid::parse_str(id).ok());
        self.insert_generation(job.id, key_id.as_ref(), job.model, job.provider, job.media_type, job.provider_job_id, job.cost_usd, job.org_id, job.app_id)
            .await?;
        match job.start {
            JobStart::Submitted { .. } => self.update_generation_metadata(job.id, job.metadata).await,
            JobStart::Completed { result_url } => self
                .update_generation_if_active(job.id, "completed", 100, result_url, None, Some(self.clock_now().await?), Some(job.metadata))
                .await
                .map(|_| ()),
        }
    }

    /// End job `id`, if it is still in flight, in one transaction: its row and
    /// its request log's take the outcome, and a job that ended `failed` or
    /// `cancelled` gives its price back to its key's quota and to every limits
    /// row it was charged against (`metadata.billing`; the gateway's own only
    /// where its vendor made nothing: [`JobEnd::made`]), its own cost and
    /// its log's reading 0 from then on. One observer ends a job, however many
    /// see it end, and an error leaves it in flight for the next.
    ///
    /// The terminal webhook is recorded with it, by the trigger of migration
    /// 029. The default is not atomic, for test doubles; both stores override
    /// it (`management::job_rows`).
    async fn end_job(&self, id: &str, end: &JobEnd<'_>) -> Result<JobEnded, sqlx::Error> {
        let Some(job) = self.get_generation(id).await? else { return Ok(JobEnded::Missing) };
        if job.status.is_terminal() {
            return Ok(JobEnded::Before(Box::new(job)));
        }
        let now = self.clock_now().await?;
        if end.yields_to.is_some_and(|w| !lease_is_free(job.metadata.as_ref(), w.work, w.claimant, w.ttl, now)) {
            return Ok(JobEnded::Busy);
        }
        let status = end.status.to_string();
        self.update_generation_if_active(id, &status, end.progress.unwrap_or(job.progress), end.result_url, end.error(), Some(now), end.metadata).await?;
        self.update_request_log_status(id, &status, end.error()).await?;
        let undelivered = matches!(end.status, GenerationStatus::Failed | GenerationStatus::Cancelled);
        let refunded_usd = if undelivered { job.cost_usd.max(0.0) } else { 0.0 };
        if let Some(key) = job.key_id.filter(|_| refunded_usd > 0.0) {
            self.atomic_charge_tokens(&key, -refunded_usd).await?;
        }
        let row = self.get_generation(id).await?.unwrap_or(job);
        Ok(JobEnded::Here { row: Box::new(row), refunded_usd })
    }

    /// This process's connections to the database. A test double has none.
    fn connections(&self) -> PoolUse {
        PoolUse::default()
    }

    /// Let go of the database, once nothing asks it for anything any more.
    async fn close(&self) {}

    // ─── Liveness ───────────────────────────────────────────────────────

    /// Whether the database answers, and, where one question tells that too, whether it takes writes: Postgres says so. What a
    /// SQLite whose disk is full can still write shows only when something is written.
    /// Default impl returns Ok(()) (for mock/test implementations).
    async fn ping(&self) -> Result<(), sqlx::Error> {
        Ok(())
    }

    // ─── Server secrets ─────────────────────────────────────────────────

    /// The server secret `name`: stored from `generate()` if nobody has stored
    /// one yet, and the same stored value ever after, whichever replica asks
    /// and however many ask at once (the first write wins; `generate` runs on
    /// every call, and its output is dropped when a value is already stored).
    ///
    /// The default makes a new value on every call, which is all a test double
    /// needs. A production store must override it, or every replica keeps its
    /// own secret.
    async fn server_secret(&self, _name: &str, generate: &(dyn Fn() -> String + Send + Sync)) -> Result<String, sqlx::Error> {
        Ok(generate())
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait GenerationStore: Send + Sync {
    // ─── Generations ────────────────────────────────────────────────────────────

    /// Insert a new generation row when a video generation is submitted.
    /// `org_id`/`app_id` stamp the tenant; pass `None` when there is no tenant context.
    async fn insert_generation(
        &self,
        id: &str,
        key_id: Option<&Uuid>,
        model: &str,
        provider: &str,
        media_type: &str,
        provider_job_id: Option<&str>,
        cost_usd: f64,
        org_id: Option<&str>,
        app_id: Option<&str>,
    ) -> Result<(), sqlx::Error>;

    /// Update the status (and related fields) of an existing generation.
    async fn update_generation_status(
        &self,
        id: &str,
        status: &str,
        progress: i32,
        result_url: Option<&str>,
        error: Option<&str>,
        completed_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), sqlx::Error>;

    /// Replace a generation's `metadata` JSON blob. Used by the 3D path to
    /// persist the re-hosted asset list; `metadata` is already a nullable TEXT
    /// column in both backends, so this needs no migration.
    async fn update_generation_metadata(
        &self,
        id: &str,
        metadata: &serde_json::Value,
    ) -> Result<(), sqlx::Error>;

    /// Note how far a job that still runs has come, in one UPDATE that writes
    /// only a row still `pending` or `processing`: what a poll saw a moment ago
    /// never reopens a job that a cancel, or another observer, has ended since.
    /// What it found is its [`GenerationWrite`]. A job's end is
    /// [`Self::end_job`]'s, with its log and its refund.
    ///
    /// `metadata` is `None` to leave the column untouched, and otherwise a patch
    /// MERGED into it ([`merge_metadata`]), never a replacement: what the submit
    /// recorded survives.
    ///
    /// The default implementation is the unguarded, non-atomic pair, for test
    /// doubles; both SQLite and Postgres override it.
    async fn update_generation_if_active(
        &self,
        id: &str,
        status: &str,
        progress: i32,
        result_url: Option<&str>,
        error: Option<&str>,
        completed_at: Option<chrono::DateTime<chrono::Utc>>,
        metadata: Option<&serde_json::Value>,
    ) -> Result<GenerationWrite, sqlx::Error> {
        let existing = self.get_generation(id).await?.and_then(|g| g.metadata);
        self.update_generation_status(id, status, progress, result_url, error, completed_at).await?;
        if let Some(patch) = metadata {
            self.update_generation_metadata(id, &merge_metadata(existing.as_ref(), patch)).await?;
        }
        Ok(GenerationWrite::Written)
    }

    /// Lease the work named `work` on an in-flight generation for `ttl`: the
    /// way one observer, of the several that can see the same job finish,
    /// does its expensive follow-up (a 3D delivery's conversion and re-host)
    /// while the others stand aside.
    ///
    /// `true` when [`lease_is_free`] says `claimant` may take it; the grant
    /// records `metadata.leases.<work> = {by, at}`, so of racing claimants
    /// exactly one wins. `false` while another claimant's lease is live, and
    /// for a row no longer in flight, whose work is done. A generation with no
    /// row is granted without a write: nobody else works on what no poller can
    /// list.
    ///
    /// The default implementation is not atomic (test doubles only); SQLite
    /// and Postgres override it with a compare-and-swap.
    async fn lease_generation_work(&self, id: &str, work: &str, claimant: &str, ttl: chrono::Duration) -> Result<bool, sqlx::Error> {
        let Some(g) = self.get_generation(id).await? else { return Ok(true) };
        let now = self.clock_now().await?;
        if g.status.is_terminal() || !lease_is_free(g.metadata.as_ref(), work, claimant, ttl, now) {
            return Ok(false);
        }
        let patch = leases_patch(g.metadata.as_ref(), work, Some(claimant), now);
        self.update_generation_metadata(id, &merge_metadata(g.metadata.as_ref(), &patch)).await?;
        Ok(true)
    }

    /// Release `claimant`'s lease on `work`, so the next observer need not
    /// wait for it to lapse: for work that ended without settling the row. A
    /// lease held by someone else, or on a row no longer in flight, is left.
    async fn release_generation_work(&self, id: &str, work: &str, claimant: &str) -> Result<(), sqlx::Error> {
        let Some(g) = self.get_generation(id).await? else { return Ok(()) };
        let held = g.metadata.as_ref().and_then(|m| m.get("leases")).and_then(|l| l.get(work)).and_then(|l| l.get("by")).and_then(|b| b.as_str());
        if g.status.is_terminal() || held != Some(claimant) {
            return Ok(());
        }
        let patch = leases_patch(g.metadata.as_ref(), work, None, self.clock_now().await?);
        self.update_generation_metadata(id, &merge_metadata(g.metadata.as_ref(), &patch)).await
    }

    /// Fetch a generation by its local ID: all of it, which may be megabytes.
    async fn get_generation(&self, id: &str) -> Result<Option<Generation>, sqlx::Error>;

    /// Who made generation `id`: its small columns, to settle who may see it
    /// before any more of it is read.
    async fn generation_owner(&self, id: &str) -> Result<Option<crate::access::present::FileOwner>, sqlx::Error> {
        Ok(self.get_generation(id).await?.as_ref().map(crate::access::present::FileOwner::of))
    }

    /// [`Self::get_generation`] without what was asked for (`metadata.request`),
    /// which is most of a large row: for whoever does something with its job or
    /// its files.
    async fn generation_without_request(&self, id: &str) -> Result<Option<Generation>, sqlx::Error> {
        self.get_generation(id).await
    }

    /// List pending/processing generations for the background poller (capped at `limit`).
    async fn list_active_generations(&self, limit: u32) -> Result<Vec<Generation>, sqlx::Error>;

    /// Claim up to `limit` pending/processing generations for `claimant`'s
    /// poller, least recently polled first (a row never polled counts from its
    /// creation), and return them. A row is free when nobody holds it, its hold
    /// has run out on the database's clock, or `claimant` holds it already (a
    /// replica re-takes its own rows while it has room for them; with more
    /// than `limit`, its claims take them in turn), and `pass_over` doesn't
    /// name it. Claiming sets
    /// the holder to `claimant` and the hold to `hold` from the database's now,
    /// so a dead replica's rows pass to another one once its last claim lapses.
    /// They come without what was asked for, as
    /// [`Self::generation_without_request`] has one: asking a vendor about a job,
    /// delivering and ending it need the rest alone, and a webhook reads its row
    /// again when it is sent.
    /// Postgres skips rows another claimer has locked (`FOR UPDATE SKIP
    /// LOCKED`); SQLite serializes its writers.
    ///
    /// `hold` should be positive and modest (the poller uses 30 s): a hold
    /// under a millisecond lapses at once, and a huge one can overflow SQLite's
    /// date range.
    ///
    /// The default makes no claims: it lists every active row, which is all a
    /// test double with a single poller needs. A production store must
    /// override it, or every replica polls every row.
    async fn claim_active_generations(
        &self,
        limit: u32,
        _claimant: &str,
        _hold: chrono::Duration,
        _pass_over: &PassOver,
    ) -> Result<Vec<Generation>, sqlx::Error> {
        self.list_active_generations(limit).await
    }

    /// Give back every poll claim `claimant` holds: its rows have no holder
    /// from now on, so another replica's next claim takes them at once, not
    /// after the hold lapses. Returns how many rows it freed. A replica calls
    /// this when its poller has stopped for good (a graceful shutdown); a
    /// replica that dies leaves its claims to lapse instead.
    ///
    /// The default has no claims to free and returns 0, like the default of
    /// [`Self::claim_active_generations`]; a store that overrides that must
    /// override this.
    async fn release_poll_claims(&self, _claimant: &str) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    /// Extend `claimant`'s poll claims on those of `ids` it still holds and
    /// that are still active, to `hold` from the database's now. Returns how
    /// many it extended: a row another replica took after this claim lapsed,
    /// or one that has ended, is not counted. The poller calls it for the rows
    /// it is polling or delivering, and before polling a row that waited. With
    /// a `hold` of zero it gives them back: any replica may claim them next.
    ///
    /// The default makes no claims, like [`Self::claim_active_generations`]'s,
    /// so it counts every row as still held.
    async fn renew_poll_claims(&self, _claimant: &str, ids: &[String], _hold: chrono::Duration) -> Result<u64, sqlx::Error> {
        Ok(ids.len() as u64)
    }

    /// Record that the poller warns, at 10-minute `mark` of row `id`'s age (0
    /// from its creation, 1 from ten minutes on, and so on), that it skips the
    /// row for want of a key of the vendor account its job ran on. `true` when
    /// no warning at this mark or a later one was recorded yet, so this caller
    /// warns; `false` when one was (an earlier poll at this mark, on any
    /// replica, warned). Only an in-flight row is marked
    /// (`poll_skip_warned_mark`, migration 035), so each mark warns once
    /// however the polls fall.
    ///
    /// The default records nothing and says `true`: a test double warns at
    /// every skip.
    async fn note_poll_skip_warning(&self, _id: &str, _mark: i64) -> Result<bool, sqlx::Error> {
        Ok(true)
    }

    /// The database's clock: the one time every replica shares, so leases,
    /// idempotency records and the poller's ages are stamped and judged on it,
    /// never on a replica's own clock (which may be off).
    ///
    /// The default is this process's clock, which is right for a store in
    /// this process (the test doubles).
    async fn clock_now(&self) -> Result<chrono::DateTime<chrono::Utc>, sqlx::Error> {
        Ok(chrono::Utc::now())
    }

    // ─── Tenant-scoped reads ────────────────────────────────────────────

    /// One page of the org's generations (with `app_id`, one app's) that
    /// `filter` leaves, newest first, and how many there are. What is large is
    /// left out of its row ([`crate::db::listed`]).
    async fn list_generations_page(
        &self,
        _org_id: &str,
        _app_id: Option<&str>,
        _filter: &GenerationFilter<'_>,
        _page: u32,
        _per_page: u32,
    ) -> Result<(Vec<GenerationText>, u64), sqlx::Error> {
        Ok((Vec::new(), 0))
    }

    /// The generations of these ids, in any order, each as
    /// [`Self::list_generations_page`] has it.
    async fn listed_generations(&self, _ids: &[String]) -> Result<Vec<GenerationText>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// Whether `user_id` made generation `id`, as
    /// [`GenerationFilter::made_by`] counts it: signed in, or with an API
    /// key they own.
    async fn generation_made_by(&self, _id: &str, _user_id: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// The org's generations still `pending` or `processing` (with `app_id`,
    /// one app's), without what was asked for: the jobs deleting it would leave
    /// running (SEC-INMEM).
    async fn list_active_generations_for_tenant(
        &self,
        _org_id: &str,
        _app_id: Option<&str>,
    ) -> Result<Vec<Generation>, sqlx::Error> {
        Ok(vec![])
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait IdempotencyStore: Send + Sync {
    // ─── Idempotency keys ───────────────────────────────────────────────

    /// Claim `key` for the request hashing to `request_hash`, within `scope`
    /// (the owner: one org, app and key), the record held by `held_by` for
    /// `lease` from the database's now, which the request renews while it
    /// runs (migration 030). The first caller gets `Started` and then calls
    /// [`idempotency_complete_held`](Self::idempotency_complete_held) or
    /// [`idempotency_release_held`](Self::idempotency_release_held). Records
    /// older than [`IDEMPOTENCY_TTL`] are forgotten, and so is a record in
    /// progress whose lease lapsed, or, with no lease (an older replica's),
    /// one older than [`IDEMPOTENCY_IN_PROGRESS_STALE`]. The default (test
    /// doubles) keeps nothing.
    async fn idempotency_begin_held(
        &self,
        _scope: &str,
        _key: &str,
        _request_hash: &str,
        _held_by: &str,
        _lease: chrono::Duration,
    ) -> Result<IdempotencyBegin, sqlx::Error> {
        Ok(IdempotencyBegin::Started)
    }

    /// Store the response of the request that holds `key` as `held_by`, only
    /// while it still holds it: once its lease lapsed and a retry took the
    /// key over, the first request's response is not stored over the retry's
    /// record. The default (test doubles) keeps nothing.
    /// Delete up to `limit` records that are past their day
    /// ([`IDEMPOTENCY_TTL`]), the oldest first: one batch of the hourly round.
    /// Returns how many it deleted.
    async fn purge_idempotency_keys(&self, _limit: u32) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    async fn idempotency_complete_held(&self, _scope: &str, _key: &str, _held_by: &str, _response: &StoredResponse) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Forget `key`, which its request (`held_by`) was refused before it ran
    /// anything, only while that request still holds it, so a retry's record
    /// is not deleted. The default (test doubles) keeps nothing.
    async fn idempotency_release_held(&self, _scope: &str, _key: &str, _held_by: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait RequestLogStore: Send + Sync {
    // ─── Request Logs ───────────────────────────────────────────────────

    /// Write `request`'s row, with its tags or not at all. Of one whose
    /// application was deleted while it ran, Postgres takes no row: it is added
    /// to what stays of that application's ([`OrgStore::delete_application`]).
    async fn log(&self, request: &LoggedRequest<'_>) -> Result<(), sqlx::Error>;

    /// Move an async (`video`/`model3d`) request's log row — written `pending`
    /// at submit, under the generation's id — to its terminal status:
    /// `completed`, `failed` or `cancelled`, the vocabulary the log reader
    /// parses, with the error when it failed. Only `status` and `error` change.
    /// Called on every terminal transition; callers log a failure and carry on,
    /// since a stale log row must never fail a request or a poller tick.
    async fn update_request_log_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), sqlx::Error>;

    /// Delete up to `limit` request artifacts (`request_artifacts`: a
    /// request's prompt, params and output) made before `before`, the oldest
    /// first: one batch of the retention sweep's purge of the request log
    /// (`logs.artifact_retention_days`). A tenth as many while pictures
    /// themselves are among them (`db::rows::delete_artifacts`). Their log rows
    /// stay. Returns how many it deleted.
    async fn purge_request_artifacts(&self, _before: chrono::DateTime<chrono::Utc>, _limit: u32) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    /// Delete up to `limit` request log rows made before `before`, the oldest
    /// first, each with its spend tags (`request_log_tags`): one batch of the
    /// retention sweep's purge of the request log (`logs.retention_days`).
    /// Never a generation row, though an async job's log row has its id.
    /// Returns how many log rows it deleted.
    async fn purge_request_logs(&self, _before: chrono::DateTime<chrono::Utc>, _limit: u32) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    // ─── Request Artifacts ──────────────────────────────────────────────

    /// Store a request artifact (fire-and-forget; spawned async).
    /// Default impl is a no-op so test mocks don't break.
    async fn insert_request_artifact(&self, _a: &RequestArtifact) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Look up a request artifact by its request_id.
    /// Default impl returns None (for mock/test implementations).
    async fn get_request_artifact(&self, _request_id: &str) -> Result<Option<RequestArtifact>, sqlx::Error> {
        Ok(None)
    }

    /// Tenant-scoped, filtered, paginated request logs — filtered and counted at
    /// the DB so a filtered or deep-page query returns the true matching set and
    /// total, not a slice of a truncated in-memory window. `from`/`to` are bound
    /// as real timestamps (correct on Postgres TIMESTAMPTZ; lexicographic on the
    /// fixed-width SQLite text column).
    async fn get_request_logs_for_tenant_filtered(
        &self,
        _org_id: &str,
        _app_id: Option<&str>,
        _filter: &RequestLogFilter<'_>,
        _page: u32,
        _per_page: u32,
    ) -> Result<(Vec<RequestLog>, u64), sqlx::Error> {
        Ok((Vec::new(), 0))
    }

    /// The next batch of an export of these logs, of `most` rows at the most,
    /// each as the list has it.
    async fn export_request_logs(
        &self,
        _org_id: &str,
        _app_id: Option<&str>,
        _filter: &RequestLogFilter<'_>,
        _from: &ExportFrom,
        _most: u32,
    ) -> Result<ExportBatch<RequestLog>, sqlx::Error> {
        Ok(ExportBatch::default())
    }

    /// Whether `user_id` made request `id`, as [`RequestLogFilter::made_by`]
    /// counts it.
    async fn request_made_by(&self, _id: &str, _user_id: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }
}

/// How many connections to the database are open, how many of those nobody uses just now, and how many may be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolUse {
    pub open: u32,
    pub idle: u32,
    pub most: u32,
}

/// The requests lately sent to one provider for one media type.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct RecentOf {
    pub provider: String,
    pub media_type: String,
    pub requests: i64,
    pub failed: i64,
}

/// What the whole deployment has yet to finish ([`StatsStore::backlog`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Backlog {
    pub jobs: Vec<JobsUnderWay>,
    /// Webhook deliveries that have yet to arrive.
    pub webhooks: i64,
    /// How long the next attempt at one of them has been overdue.
    pub webhooks_overdue_secs: f64,
}

/// The jobs of one kind of media that are pending or processing.
#[derive(Debug, Clone, PartialEq)]
pub struct JobsUnderWay {
    pub media: String,
    pub count: i64,
    /// How old the oldest is, by the database's clock.
    pub oldest_secs: f64,
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait StatsStore: Send + Sync {
    /// What has yet to be finished. A test double has nothing.
    async fn backlog(&self) -> Result<Backlog, sqlx::Error> {
        Ok(Backlog::default())
    }

    /// What came of the requests of the last `minutes`, of every organization,
    /// by provider and media type; answers from the cache are left out. A test
    /// double has none.
    async fn recent_requests(&self, _minutes: u32) -> Result<Vec<RecentOf>, sqlx::Error> {
        Ok(Vec::new())
    }

    // ─── Stats ──────────────────────────────────────────────────────────

    /// The usage of `org_id` (of `app_id`, and of what `made_by` made as
    /// [`RequestLogFilter::made_by`] counts it, when `Some`) in the last `days`
    /// days, of requests whose `metadata` holds every `(key, value)` pair given (L17).
    /// What deleted applications came to counts in an organization's as a whole.
    /// The latency percentiles are of the newest 10,000 of them completed in
    /// the last hour. Default impl returns empty stats so mock/test
    /// implementations still compile.
    async fn get_stats_for_tenant(
        &self,
        _org_id: &str,
        _app_id: Option<&str>,
        _made_by: Option<&str>,
        _metadata: &[(String, String)],
        days: u32,
    ) -> Result<ProxyStats, sqlx::Error> {
        Ok(ProxyStats {
            since: chrono::Utc::now() - chrono::Duration::days(i64::from(days)),
            total_requests: 0,
            successful_requests: 0,
            failed_requests: 0,
            total_cost_usd: 0.0,
            avg_latency_ms: 0.0,
            requests_per_minute: 0.0,
            models_used: Vec::new(),
            providers_used: Vec::new(),
            latency_percentiles: LatencyPercentiles {
                p50_ms: 0.0,
                p95_ms: 0.0,
                p99_ms: 0.0,
                sample_count: 0,
                window_minutes: 60,
            },
        })
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait AuditStore: Send + Sync {
    // ─── Audit Log ──────────────────────────────────────────────────────

    /// Insert a single audit log entry, under the org it names; `org_id` None
    /// files it under no org. The server picks the org (`api::audit::audit_org`).
    /// Default impl is a no-op (for mock/test implementations).
    async fn insert_audit_log(&self, _entry: &AuditLogEntry) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Move the audit entries filed under `org_id` that the master key wrote
    /// (no `actor_key_id`, `actor_label` `"master-key"`, as every audit writer
    /// records it) for one of `actions` to no org (`org_id` NULL). Returns
    /// how many moved; a second call moves none. The hosted start-up step
    /// `api::audit::move_operator_entries_out_of_the_default_org`.
    /// Default impl moves nothing (for mock/test implementations).
    async fn move_master_key_audit_entries_to_no_org(&self, _org_id: &str, _actions: &[&str]) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    /// Tenant-scoped, filtered, paginated audit log (see
    /// `get_request_logs_for_tenant_filtered`): the entries filed under one
    /// org, or under none ([`AuditLogOrg`]).
    async fn list_audit_log_for_tenant_filtered(
        &self,
        _org: AuditLogOrg<'_>,
        _filter: &TenantAuditFilter<'_>,
        _page: u32,
        _per_page: u32,
    ) -> Result<(Vec<AuditLogEntry>, u64), sqlx::Error> {
        Ok((Vec::new(), 0))
    }

    /// The next batch of an export of these entries, as
    /// [`RequestLogStore::export_request_logs`].
    async fn export_audit_log(
        &self,
        _org: AuditLogOrg<'_>,
        _filter: &TenantAuditFilter<'_>,
        _from: &ExportFrom,
        _most: u32,
    ) -> Result<ExportBatch<AuditLogEntry>, sqlx::Error> {
        Ok(ExportBatch::default())
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait ApiKeyStore: Send + Sync {
    // ─── API Keys ───────────────────────────────────────────────────────

    async fn get_api_key(&self, id: &Uuid) -> Result<Option<ApiKey>, sqlx::Error>;

    /// Change a key as `req` says, all of it or nothing: `is_active` switches it
    /// as [`switch_api_key`](Self::switch_api_key) does, and what somebody else
    /// set the person it belongs to doesn't loosen
    /// ([`set_by_others`](crate::management::set_by_others)). `None` when there is
    /// no such key.
    async fn update_api_key(
        &self,
        id: &Uuid,
        req: &UpdateApiKeyRequest,
        by: KeyWriter<'_>,
    ) -> Result<Option<ApiKey>, KeyRefusal>;

    /// Look up a key by its SHA-256 hash. Only returns active, non-expired keys.
    async fn lookup_api_key_by_hash(&self, key_hash: &str) -> Result<Option<ApiKey>, sqlx::Error>;

    /// Atomically add `cost_usd` to `tokens_used`.
    /// Returns the new `tokens_used` value.
    /// Returns `sqlx::Error::RowNotFound` if the key doesn't exist.
    async fn atomic_charge_tokens(
        &self,
        id: &Uuid,
        cost_usd: f64,
    ) -> Result<f64, sqlx::Error>;

    /// Atomically reserve `amount` of quota against a key BEFORE dispatching a
    /// (billable) generation. Adds `amount` to `tokens_used` in a single
    /// conditional statement, but only if the key has no quota or the new total
    /// would stay within `token_quota`. Returns `true` if the reservation
    /// succeeded, `false` if it would exceed the quota (or the key is missing).
    ///
    /// This is what actually enforces the quota: because the check-and-increment
    /// is one atomic UPDATE, concurrent requests cannot all pass a stale
    /// pre-flight read, and a single oversized request is rejected up front.
    /// The caller reconciles the delta (or releases the hold) after the
    /// generation completes via [`atomic_charge_tokens`].
    async fn reserve_tokens(
        &self,
        _id: &Uuid,
        _amount: f64,
    ) -> Result<bool, sqlx::Error> {
        // Default is permissive so lightweight test doubles need not implement
        // quota logic. The production SqliteDatabase/PostgresDatabase impls
        // override this with the atomic conditional reservation.
        Ok(true)
    }

    async fn list_api_keys(&self) -> Result<Vec<ApiKey>, sqlx::Error>;

    /// Revoke a key for good: it is off, and nothing switches it on again.
    /// `false` when there is none by that id.
    async fn revoke_api_key(&self, id: &Uuid) -> Result<bool, sqlx::Error>;

    /// Switch a key on or off (unblock or block it) for `by`: the id of the
    /// account, or of the key that belongs to its org, whose block it is, or
    /// `master-key`. The person a key belongs to lifts only a block of their
    /// own, unless they are its org's Owner; one from before blocks were
    /// signed, anyone who may write `any` key of the org. `None` when there is
    /// no such key.
    async fn switch_api_key(&self, _id: &Uuid, _on: bool, _by: &str, _any: bool) -> Result<Option<KeySwitch>, sqlx::Error> {
        Err(sqlx::Error::Protocol("switch_api_key is not implemented by this store".into()))
    }

    /// Rotate an existing key's secret in place: replace `key_hash`/`key_prefix`
    /// (and `public_id`) on the same row id, keeping all other settings.
    /// `owner`, when given, becomes the key's `owner_user_id` in the same
    /// statement: whoever receives the new secret is who the key acts for.
    /// `None` keeps the owner the key had.
    /// Returns the updated key, or `None` if the id doesn't exist or the key
    /// was revoked. Default impl returns None (for mock/test implementations).
    async fn rotate_api_key(
        &self,
        _id: &Uuid,
        _public_id: &str,
        _key_hash: &str,
        _key_prefix: &str,
        _owner: Option<&str>,
    ) -> Result<Option<ApiKey>, sqlx::Error> {
        Ok(None)
    }

    // ─── API Keys (tenant-scoped create / list) ─────────────────────────

    /// Make a key, with its owner and its limits, or nothing at all: one that
    /// was there first would work without them until they came.
    async fn make_api_key(&self, _key: &NewApiKey<'_>) -> Result<ApiKey, sqlx::Error> {
        Err(sqlx::Error::RowNotFound)
    }

    /// The app's keys that `_filter` leaves, the newest first: the `_page`th
    /// `_per_page` of them, and how many there are.
    async fn list_api_keys_for_app(&self, _app_id: &str, _filter: &ApiKeyFilter<'_>, _page: u32, _per_page: u32) -> Result<(Vec<ListedApiKey>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait WebhookStore: Send + Sync {
    // ─── Webhook Delivery Log ────────────────────────────────────────────

    /// Record an attempt to send a webhook, under its key's org and app. A key
    /// that is gone (its app or org was deleted while the attempt was under
    /// way) has none recorded.
    async fn insert_webhook_delivery(&self, _delivery: &WebhookDelivery) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// One attempt of a key's, by its own id: all of it.
    async fn webhook_delivery(&self, _key_id: &str, _id: &str) -> Result<Option<WebhookDelivery>, sqlx::Error> {
        Ok(None)
    }

    /// Paginated list of webhook deliveries for a specific key.
    /// Returns `(deliveries, total_count)`.
    /// Default impl returns an empty list (for mock/test implementations).
    async fn list_webhook_deliveries(
        &self,
        _key_id: &str,
        _page: u32,
        _per_page: u32,
    ) -> Result<(Vec<WebhookDelivery>, i64), sqlx::Error> {
        Ok((Vec::new(), 0))
    }

    // ─── Webhook outbox (migration 029) ─────────────────────────────────

    /// Whether this store keeps the durable webhook outbox: its terminal
    /// writes record each terminal webhook as a pending delivery
    /// (`webhook_outbox`, by the trigger of migration 029), which a
    /// dispatcher claims and sends (`proxy::webhook::Outbox`). The default
    /// keeps none, so a test double's webhooks go out from memory.
    fn keeps_webhook_outbox(&self) -> bool {
        false
    }

    /// Record `alert`, a gateway alert, about org `org_id` if it is about one,
    /// as the pending delivery `id`, due `after` from the database's now. Its
    /// `generation_id` is `id` too, for the claims. `false` when there is one of
    /// that id already, which stays as it is.
    async fn queue_webhook_alert(&self, _id: &str, _org_id: Option<&str>, _alert: &OutboxAlert, _after: chrono::Duration) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// The outbox delivery of `generation_id`, as stored; `None` when its
    /// terminal write recorded none.
    async fn webhook_outbox_of(&self, _generation_id: &str) -> Result<Option<OutboxRecord>, sqlx::Error> {
        Ok(None)
    }

    /// Claim the pending delivery of `generation_id` whose first attempt
    /// hasn't been sent, for `claimant`, for `hold` from the database's now,
    /// whatever its due time: the terminal observer's first attempt, sent at
    /// once, within the delivery's first-attempt grace (migration 032) when
    /// no dispatcher's tick takes it. `None` when it has none, its first
    /// attempt has gone (a dispatcher's, after the grace), or another
    /// claimant's lease on it is live.
    async fn claim_webhook_delivery_of(
        &self,
        _generation_id: &str,
        _claimant: &str,
        _hold: chrono::Duration,
    ) -> Result<Option<OutboxDelivery>, sqlx::Error> {
        Ok(None)
    }

    /// Claim up to `limit` pending deliveries that are due and that nobody
    /// holds a live lease on, for `claimant`, for `hold` from the database's
    /// now, the longest due first. Of one org, `claimant` holds at most
    /// `per_org` at once, the ones it holds already counted, so one org's
    /// backlog can't take every claim.
    async fn claim_due_webhook_deliveries(
        &self,
        _claimant: &str,
        _limit: u32,
        _per_org: u32,
        _hold: chrono::Duration,
    ) -> Result<Vec<OutboxDelivery>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// Whether a delivery is due: one pending, whose next attempt is due and
    /// that nobody holds a live lease on, on the database's clock. A read, so
    /// an idle dispatcher's tick writes nothing (on SQLite a claim takes the
    /// write lock). The default says yes, so a store that overrides only the
    /// claim still claims every tick.
    async fn webhook_delivery_due(&self) -> Result<bool, sqlx::Error> {
        Ok(true)
    }

    /// Whether an attempt at `generation_id`'s webhook was answered 2xx, as
    /// `webhook_deliveries` records it, whatever its delivery: a replica from
    /// before the outbox (migration 029) records its attempts with no
    /// delivery id.
    async fn webhook_answered_for(&self, _generation_id: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// Extend `claimant`'s leases on those of `ids` it still holds and that
    /// are still pending, to `hold` from the database's now. Returns how many.
    async fn renew_webhook_claims(&self, _claimant: &str, _ids: &[String], _hold: chrono::Duration) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    /// Give back every lease `claimant` holds on a pending delivery but
    /// those of `keep` (attempts still sending), so any dispatcher may claim
    /// those at once. Returns how many it freed.
    async fn release_webhook_claims(&self, _claimant: &str, _keep: &[String]) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    /// Record what an attempt of delivery `id` decided and give its lease
    /// back, only while `claimant` holds it and the delivery is pending.
    /// Returns whether it did: `false` means another claimant took the
    /// delivery after this one's lease lapsed, and its attempt decides.
    async fn finish_webhook_attempt(&self, _id: &str, _claimant: &str, _attempt: &OutboxAttempt<'_>) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// Make key `key_id`'s delivery `delivery_id` due again now, if it has
    /// ended (`delivered` or `failed`) and wasn't redelivered within
    /// `cooldown`, on the database's clock: a fresh series of attempts under
    /// the same id (`attempts` back to 0, so its attempts are numbered from 1
    /// again and it gets the whole retry schedule), its last outcome
    /// cleared, `redelivered_at` now. Anything else changes nothing.
    async fn redeliver_webhook_delivery(&self, _key_id: &str, _delivery_id: &str, _cooldown: chrono::Duration) -> Result<Redelivery, sqlx::Error> {
        Ok(Redelivery::NotFound)
    }

    /// Delete up to `limit` outbox deliveries that ended (`delivered` or
    /// `failed`) more than `days` days ago, and up to `limit` attempt rows
    /// (`webhook_deliveries`) made more than `days` days ago, on the
    /// database's clock: the retention sweep's batch. A pending delivery is
    /// never deleted, however old. Returns how many of each it deleted.
    async fn purge_webhook_log(&self, _days: u32, _limit: u32) -> Result<WebhookLogPurged, sqlx::Error> {
        Ok(WebhookLogPurged::default())
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait AccountStore: Send + Sync {
    // ─── Users ──────────────────────────────────────────────────────────

    async fn create_user(&self, _user: &User) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn get_user_by_email(&self, _email: &str) -> Result<Option<User>, sqlx::Error> {
        Ok(None)
    }

    async fn get_user_by_id(&self, _id: &str) -> Result<Option<User>, sqlx::Error> {
        Ok(None)
    }

    async fn get_user_by_oauth(&self, _provider: &str, _oauth_id: &str) -> Result<Option<User>, sqlx::Error> {
        Ok(None)
    }

    async fn update_user(
        &self,
        _id: &str,
        _role: Option<Role>,
        _is_active: Option<bool>,
        _password_hash: Option<&str>,
    ) -> Result<Option<User>, sqlx::Error> {
        Ok(None)
    }

    /// Change an account, handing back too, for the audit
    /// log, the pending invitations it revoked: those the account sent, in
    /// every org when it is deactivated. `judged` names the org the caller
    /// judged this by, and the account's role there then (`None`: no member
    /// of it). The membership takes `role` too, in the same transaction, and
    /// the invitations it sent there go when that role may send none. A new
    /// address ends the account's sign-ins and the unused reset links for it.
    /// Fails with `RowNotFound`, writing nothing, when the role there is another by
    /// now, or when it is Owner and this would move or deactivate it: judge
    /// again. And with a unique violation when another account has the address.
    async fn update_account(&self, _id: &str, _change: AccountChange<'_>, _judged: Option<(&str, Option<Role>)>) -> Result<Option<(User, Vec<Invitation>)>, sqlx::Error> {
        Err(sqlx::Error::Protocol("update_account is not implemented by this store".into()))
    }

    /// [`update_account`](Self::update_account), for all but the address.
    async fn update_user_with_revoked(
        &self,
        id: &str,
        role: Option<Role>,
        is_active: Option<bool>,
        password_hash: Option<&str>,
        judged: Option<(&str, Option<Role>)>,
    ) -> Result<Option<(User, Vec<Invitation>)>, sqlx::Error> {
        self.update_account(id, AccountChange { role, is_active, password_hash, email: None }, judged).await
    }

    async fn touch_last_login(&self, _id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn count_users(&self) -> Result<i64, sqlx::Error> {
        Ok(0)
    }

    /// The first single-tenant signup: `user`, the deployment's Owner, and
    /// its Owner membership of `org_id`, made together and only while no
    /// account exists. `Ok(false)`, with nothing written, when an account
    /// exists or another first signup won; a failed write leaves no account,
    /// so signup stays open. The SQL stores do it in one transaction that
    /// first claims the one row of `first_owner` (migration 034): of first
    /// signups at once, on any replica, the later claims conflict. This
    /// default, for stores without one, takes the steps one at a time.
    async fn create_first_owner(&self, user: &User, org_id: &str) -> Result<bool, sqlx::Error> {
        if self.count_users().await? > 0 {
            return Ok(false);
        }
        self.create_user(user).await?;
        self.add_org_member(org_id, &user.id, Role::Owner).await?;
        Ok(true)
    }

    /// The accounts, the newest first: the `_page`th `_per_page` of them, and
    /// how many there are.
    async fn list_users(&self, _page: u32, _per_page: u32) -> Result<(Vec<Listed<User>>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }

    /// The ids of those who are Owner by their membership of `_org_id`, and of
    /// those whose account says Owner.
    async fn owners_of(&self, _org_id: &str) -> Result<(Vec<String>, Vec<String>), sqlx::Error> {
        Ok((vec![], vec![]))
    }

    async fn link_oauth(&self, _user_id: &str, _provider: &str, _oauth_id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Take `provider` (`github` or `google`) off an account, for the session
    /// `asking` (its stored id), unless the account would be left with none of
    /// the `ways` this deployment lets people sign in. Its other sign-ins end
    /// with it, as a password change ends them: whoever holds that GitHub or
    /// Google account may have made one.
    async fn disconnect_oauth(&self, _user_id: &str, _provider: &str, _ways: SignInWays, _asking: &str) -> Result<Disconnected, sqlx::Error> {
        Ok(Disconnected::NotConnected)
    }

    // ─── Sessions ───────────────────────────────────────────────────────
    //
    // A session is kept by its token's hash (migration 044), so a copy of
    // the database holds no session that works. Only `create_session`,
    // `create_session_at_epoch` (handed the fresh token, as `Session::id`)
    // and `get_session_with_user` (handed the cookie) hash. Every other
    // method, and `SignIn::Session`, takes the stored id that
    // `get_session_with_user` hands back, and hashes nothing.

    /// Store `s`, kept by the hash of its token: `s.id` is the token the
    /// `litegen_session` cookie carries, and the row's id is its
    /// [`token_hash`](crate::auth::tokens::token_hash).
    async fn create_session(&self, _s: &Session) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Insert `s` stamped with the sign-in epoch its sign-in began under
    /// (read when it began, before checking the password): a reset, a
    /// deactivation or a password change that committed meanwhile moved the
    /// account's epoch on, and the session check refuses it (review round 4,
    /// finding 2). [`create_session`](Self::create_session) stamps the epoch
    /// the account has at the insert.
    async fn create_session_at_epoch(&self, s: &Session, _epoch: i64) -> Result<(), sqlx::Error> {
        self.create_session(s).await
    }

    /// The account's sign-in epoch (`None`: no such account). It moves on,
    /// in the same transaction, with every confirmed reset, deactivation and
    /// change of one's own password.
    async fn sign_in_epoch(&self, _user_id: &str) -> Result<Option<i64>, sqlx::Error> {
        Ok(Some(0))
    }

    /// The sign-in epoch session `id` was stamped with (`None`: no such
    /// session); an OAuth approval records its session's.
    async fn session_epoch(&self, _id: &str) -> Result<Option<i64>, sqlx::Error> {
        Ok(Some(0))
    }

    /// Change one's own password, address or both (review round 4, finding 6;
    /// round 5, finding 1): write what is given, only while the account still holds
    /// `verified_hash` (the one the current password was checked against), is
    /// active, and is at the sign-in epoch of `keep_session` (the stored id
    /// of the session sending the change); move the epoch on and end the other sign-ins
    /// (sessions but `keep_session`, OAuth grants with their tokens, codes
    /// not yet redeemed, unused links it issued) in the same transaction,
    /// re-stamping `keep_session` with the new epoch so it stays valid. With a new
    /// address the unused reset links for the account go too, which were
    /// handed to whoever has the old one.
    async fn change_own_account(&self, user_id: &str, password_hash: Option<&str>, _email: Option<&str>, _verified_hash: &str, keep_session: &str) -> Result<OwnChange, sqlx::Error> {
        if self.update_user(user_id, None, None, password_hash).await?.is_none() {
            return Ok(OwnChange::SignInEnded);
        }
        self.delete_user_sessions(user_id, Some(keep_session)).await?;
        Ok(OwnChange::Done)
    }

    /// [`change_own_account`](Self::change_own_account), for a new password alone.
    async fn change_own_password(&self, user_id: &str, password_hash: &str, verified_hash: &str, keep_session: &str) -> Result<OwnChange, sqlx::Error> {
        self.change_own_account(user_id, Some(password_hash), None, verified_hash, keep_session).await
    }

    /// The session stored as `id` (the hash of its token).
    async fn get_session(&self, _id: &str) -> Result<Option<Session>, sqlx::Error> {
        Ok(None)
    }

    /// The session whose token is `cookie` (the `litegen_session` cookie),
    /// found by the cookie's hash and handed back with its stored id, and
    /// its user (`None` when the user is gone): what authenticating a
    /// session needs, in one statement where the store can (review
    /// 2026-11-11, P14). A stored id sent as the cookie finds nothing; there
    /// is no fallback to the plain value, which would make a leaked hash (64
    /// hex digits, like a token) a cookie. This default runs the two lookups.
    async fn get_session_with_user(&self, cookie: &str) -> Result<Option<(Session, Option<User>)>, sqlx::Error> {
        let Some(session) = self.get_session(&crate::auth::tokens::token_hash(cookie)).await? else { return Ok(None) };
        let user = self.get_user_by_id(&session.user_id).await?;
        Ok(Some((session, user)))
    }

    async fn delete_session(&self, _id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn delete_user_sessions(&self, _user_id: &str, _except_id: Option<&str>) -> Result<u64, sqlx::Error> {
        Ok(0)
    }

    /// The sessions `user_id` is signed in with, newest first: neither expired
    /// nor ended by a reset, a deactivation or a password change. The `_page`th
    /// `_per_page` of them, and how many there are.
    async fn list_user_sessions(&self, _user_id: &str, _page: u32, _per_page: u32) -> Result<(Vec<Session>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }

    async fn bump_session_expiry(
        &self,
        _id: &str,
        _new_expires_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), sqlx::Error> {
        Ok(())
    }

    // ─── Invitations ────────────────────────────────────────────────────

    /// Store `inv`, unconditionally: for the master key's invitations (and
    /// tests). A person's request stores its invitation with
    /// [`create_invitation_from`](Self::create_invitation_from).
    async fn create_invitation(&self, _inv: &Invitation) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Store `inv` only while `from` is live, checked in the statement that
    /// stores it (review round 6, finding 2): `Ok(false)`, with nothing
    /// stored, when it has ended. This default checks nothing.
    async fn create_invitation_from(&self, inv: &Invitation, _from: SignIn<'_>) -> Result<bool, sqlx::Error> {
        self.create_invitation(inv).await.map(|()| true)
    }

    async fn get_invitation(&self, _token: &str) -> Result<Option<Invitation>, sqlx::Error> {
        Ok(None)
    }

    /// The org's invitations that can still be accepted at `_now`, newest first.
    /// The caller's clock says when that is, as it does where one is accepted.
    /// The `_page`th `_per_page` of them, and how many there are.
    async fn list_unused_invitations(&self, _org_id: &str, _now: chrono::DateTime<chrono::Utc>, _page: u32, _per_page: u32) -> Result<(Vec<Listed<Invitation>>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }

    /// Delete the org's invitation `id` while it is not yet accepted, and
    /// return it; `None` when the org has no such invitation.
    async fn revoke_invitation(&self, _org_id: &str, _id: &str) -> Result<Option<Invitation>, sqlx::Error> {
        Ok(None)
    }

    /// Whether the org's invitation `id` was accepted (a revoke answers 409
    /// for it, 404 for one the org doesn't have).
    async fn invitation_accepted(&self, _org_id: &str, _id: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// Accept the invitation of `token` (as handed out; the store looks it
    /// up by its hash): use it up, with the invitee's new account
    /// (`new_user`, when they had none) and their membership of its org in
    /// its role, all in one transaction, and only while it is neither
    /// accepted, revoked nor expired, its sender may still send it, and the
    /// account is active. Anything but [`Accepted::Joined`] wrote nothing.
    async fn accept_invitation(&self, _token: &str, _new_user: Option<&User>, _user_id: &str) -> Result<Accepted, sqlx::Error> {
        Err(sqlx::Error::Protocol("accept_invitation is not implemented by this store".into()))
    }

    // ─── Password Resets ────────────────────────────────────────────────

    /// Store the reset link `r`, voiding the account's older unused ones,
    /// unconditionally: for the master key's links, the email self-service
    /// flow's (and tests). A person's request stores its link with
    /// [`create_password_reset_from`](Self::create_password_reset_from).
    async fn create_password_reset(&self, _r: &PasswordReset) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Store the reset link `r`, voiding the account's older unused ones,
    /// only while `from` is live, checked in the statement that stores it
    /// (review round 6, finding 2): `Ok(false)`, with nothing changed, when
    /// it has ended. This default checks nothing.
    async fn create_password_reset_from(&self, r: &PasswordReset, _from: SignIn<'_>) -> Result<bool, sqlx::Error> {
        self.create_password_reset(r).await.map(|()| true)
    }

    /// Use the reset link of `token` (as handed out): use it up, set the
    /// account's password to `password_hash`, reactivate it and end its
    /// sign-ins, in one transaction, and only while the link is neither used
    /// nor expired and its issuer may still issue it. This default takes the
    /// steps one at a time, writing the password first.
    async fn confirm_password_reset(&self, token: &str, password_hash: &str, _mode: crate::config::Mode) -> Result<ResetConfirm, sqlx::Error> {
        let Some(reset) = self.get_password_reset(token).await? else { return Ok(ResetConfirm::Unusable) };
        self.update_user(&reset.user_id, None, None, Some(password_hash)).await?;
        Ok(if self.mark_password_reset_used(token).await? { ResetConfirm::Done { user_id: reset.user_id, reactivated: false, revoked_invitations: vec![] } } else { ResetConfirm::Unusable })
    }

    async fn get_password_reset(&self, _token: &str) -> Result<Option<PasswordReset>, sqlx::Error> {
        Ok(None)
    }

    /// Atomically mark a reset token used. Returns `true` if this call won the
    /// transition (token was unused), `false` if it was already used — callers
    /// must only apply the password change when this returns `true`.
    async fn mark_password_reset_used(&self, _token: &str) -> Result<bool, sqlx::Error> {
        Ok(true)
    }

    // ─── Password checks (`auth::lockout`) ──────────────────────────────

    /// Record a password about to be checked, delete the ones from before
    /// `since`, and hand back the email's others. Recorded first, so checks
    /// made side by side see one another. This default keeps none.
    async fn record_password_check(&self, _check: &PasswordCheck, _since: chrono::DateTime<chrono::Utc>) -> Result<Vec<PasswordCheck>, sqlx::Error> {
        Ok(vec![])
    }

    /// The password of check `id` was the right one: it starts the email's
    /// count again, where a recorded check otherwise counts as a wrong one.
    async fn password_check_passed(&self, _id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Check `id` didn't run after all, so it counts for nothing.
    async fn forget_password_check(&self, _id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    // ─── Members ────────────────────────────────────────────────────────

    async fn add_org_member(
        &self,
        _org_id: &str,
        _user_id: &str,
        _role: Role,
    ) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn get_membership(
        &self,
        _org_id: &str,
        _user_id: &str,
    ) -> Result<Option<Role>, sqlx::Error> {
        Ok(None)
    }

    /// The org's members, the newest last: the `_page`th `_per_page` of them, and
    /// how many there are.
    async fn list_org_members(&self, _org_id: &str, _page: u32, _per_page: u32) -> Result<(Vec<Listed<OrganizationMember>>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }

    /// Move a member of `org_id` from the role `from`, by which the caller
    /// judged this, to `to`. Hands back the pending invitations it revoked,
    /// for the audit log: those they sent there, when `to` may send none.
    /// `None`, with nothing written, when their role there is another by now,
    /// or Owner, which moves only by a transfer: judge again.
    async fn change_member_role(&self, _org_id: &str, _user_id: &str, _from: Role, _to: Role) -> Result<Option<Vec<Invitation>>, sqlx::Error> {
        Err(sqlx::Error::Protocol("change_member_role is not implemented by this store".into()))
    }

    /// Remove a member of `org_id` whose role there is `role`, by which the
    /// caller judged this. Hands back the pending invitations it revoked, for
    /// the audit log: those they sent there, and those to them. `None`, with
    /// nothing written, as [`change_member_role`](Self::change_member_role).
    async fn remove_org_member(&self, _org_id: &str, _user_id: &str, _role: Role) -> Result<Option<Vec<Invitation>>, sqlx::Error> {
        Err(sqlx::Error::Protocol("remove_org_member is not implemented by this store".into()))
    }

    /// Hand `org_id` to its member `new_owner_user_id`: the Owner becomes an
    /// Admin, in one transaction. `false`, with nothing written, when the new
    /// Owner's account is deactivated; `RowNotFound` when they are no member.
    async fn transfer_org_owner(&self, _org_id: &str, _new_owner_user_id: &str) -> Result<bool, sqlx::Error> {
        Err(sqlx::Error::Protocol("transfer_org_owner is not implemented by this store".into()))
    }

    /// Single-tenant: [`transfer_org_owner`](Self::transfer_org_owner) for the
    /// deployment's org, whose Owner is recorded in `users.role` too: both
    /// places move in the one transaction.
    async fn transfer_deployment_owner(&self, _org_id: &str, _new_owner_user_id: &str) -> Result<bool, sqlx::Error> {
        Err(sqlx::Error::Protocol("transfer_deployment_owner is not implemented by this store".into()))
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait OrgStore: AccountStore + Send + Sync {
    // ─── Organizations ──────────────────────────────────────────────────
    // Default impls return empty/Ok/None/false so mock/test implementations
    // (and backends not yet migrated) still compile.

    async fn create_organization(&self, _o: &Organization) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// `org`, its Owner's membership and its first `app`, made together,
    /// with the Owner's account too when `owner` is [`OrgOwner::New`] (a
    /// hosted signup): a failed write leaves none of them. With `cap_usd`,
    /// what the gateway's operator lets it use of the gateway's vendor keys is
    /// that, from the start, and not the gateway's default. This default takes
    /// the steps one at a time, and has no limits to set.
    async fn create_org_with_owner(&self, org: &Organization, app: &Application, owner: OrgOwner<'_>, _cap_usd: Option<f64>) -> Result<(), sqlx::Error> {
        if let OrgOwner::New(user) = owner {
            self.create_user(user).await?;
        }
        self.create_organization(org).await?;
        self.add_org_member(&org.id, owner.user_id(), Role::Owner).await?;
        self.create_application(app).await?;
        Ok(())
    }

    async fn get_organization(&self, _id: &str) -> Result<Option<Organization>, sqlx::Error> {
        Ok(None)
    }

    async fn get_org_by_slug(&self, _slug: &str) -> Result<Option<Organization>, sqlx::Error> {
        Ok(None)
    }

    /// Organizations the user belongs to, or only `_org_id` if it is one of
    /// them, paired with their role in each. The oldest first: the `_page`th
    /// `_per_page` of them, and how many there are.
    async fn list_orgs_for_user(
        &self,
        _user_id: &str,
        _org_id: Option<&str>,
        _page: u32,
        _per_page: u32,
    ) -> Result<(Vec<(Listed<Organization>, Role)>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }

    /// What these ids are called, those there are. With `within`, only what is
    /// that org's: its own keys and apps, itself, and the accounts that belong
    /// to it now. (An end user is always some org's.)
    async fn names_of(&self, _what: Named, _ids: &[String], _within: Option<&str>) -> Result<Vec<NameOf>, sqlx::Error> {
        Ok(vec![])
    }

    /// The first `_most` of the same as ids, each with the user's role there.
    async fn memberships_of(&self, _user_id: &str, _most: u32) -> Result<Vec<(String, Role)>, sqlx::Error> {
        Ok(vec![])
    }

    /// Where a person stands in `_org_id`, or, without one, in the first of
    /// their organizations; `None` where they belong to none.
    async fn standing(&self, user_id: &str, org_id: Option<&str>) -> Result<Option<Standing>, sqlx::Error> {
        let stands = match org_id {
            Some(org) => self.get_membership(org, user_id).await?.map(|role| (org.to_string(), role)),
            None => self.memberships_of(user_id, 1).await?.into_iter().next(),
        };
        let Some((org_id, role)) = stands else { return Ok(None) };
        let suspended = self.suspensions_of(std::slice::from_ref(&org_id)).await?.remove(&org_id);
        Ok(Some(Standing { org_id, role, suspended }))
    }

    /// Suspend an organization, or say anew why one is: since when it is stays.
    /// `None` when there is none by this id.
    async fn suspend_organization(&self, _id: &str, _reason: Option<&str>) -> Result<Option<Suspension>, sqlx::Error> {
        Ok(None)
    }

    /// End an organization's suspension: what it was, `None` when there was
    /// none to end.
    async fn resume_organization(&self, _id: &str) -> Result<Option<Suspension>, sqlx::Error> {
        Ok(None)
    }

    /// Those of these organizations that are suspended.
    async fn suspensions_of(&self, _ids: &[String]) -> Result<std::collections::HashMap<String, Suspension>, sqlx::Error> {
        Ok(Default::default())
    }

    async fn update_organization(
        &self,
        _id: &str,
        _name: Option<&str>,
    ) -> Result<Option<Organization>, sqlx::Error> {
        Ok(None)
    }

    /// Delete org `id` and everything of its. `entry`, the audit log's record
    /// of who did it, is written in the same transaction, filed under the org
    /// it names if there is one, else under none: never the one deleted, whose
    /// own log goes with it.
    async fn delete_organization(&self, _id: &str, _entry: Option<&AuditLogEntry>) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    // ─── Applications ───────────────────────────────────────────────────

    async fn create_application(&self, _a: &Application) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn get_application(&self, _id: &str) -> Result<Option<Application>, sqlx::Error> {
        Ok(None)
    }

    /// The org's applications, the oldest first: the `_page`th `_per_page` of
    /// them, and how many there are.
    async fn list_apps_for_org(&self, _org_id: &str, _page: u32, _per_page: u32) -> Result<(Vec<Listed<Application>>, u64), sqlx::Error> {
        Ok((vec![], 0))
    }

    /// The id of the first of them, in which whoever names none acts.
    async fn first_app_of(&self, _org_id: &str) -> Result<Option<String>, sqlx::Error> {
        Ok(None)
    }

    /// The slugs of the org's applications that begin with `_base`.
    async fn app_slugs(&self, _org_id: &str, _base: &str) -> Result<Vec<String>, sqlx::Error> {
        Ok(vec![])
    }

    async fn update_application(
        &self,
        _id: &str,
        _name: Option<&str>,
    ) -> Result<Option<Application>, sqlx::Error> {
        Ok(None)
    }

    /// Delete application `id` and everything of its. What its requests came to
    /// stays in the spend reports (migration 067), and says nothing of whose they
    /// were. The jobs that still ran are cancelled: every budget that stays has
    /// what they were charged back, but for the one that counts what a vendor may
    /// bill the gateway for. Their ids, or `None` when there is no such application.
    async fn delete_application(&self, _id: &str) -> Result<Option<Vec<String>>, sqlx::Error> {
        Ok(None)
    }

    // ─── Provider Credentials (org-scoped; store opaque ciphertext only) ────

    async fn upsert_org_provider_credential(
        &self,
        _org_id: &str,
        _provider: &str,
        _ciphertext: &str,
        _nonce: &str,
        _display_hint: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Returns `(ciphertext, nonce)` for the stored credential, if any.
    async fn get_org_provider_credential(
        &self,
        _org_id: &str,
        _provider: &str,
    ) -> Result<Option<(String, String)>, sqlx::Error> {
        Ok(None)
    }

    async fn list_org_provider_credentials(
        &self,
        _org_id: &str,
    ) -> Result<Vec<ProviderCredentialInfo>, sqlx::Error> {
        Ok(vec![])
    }

    /// Every org's own credentials, as they are kept.
    async fn every_org_provider_credential(&self) -> Result<Vec<KeptCredential>, sqlx::Error> {
        Ok(vec![])
    }

    async fn delete_org_provider_credential(
        &self,
        _org_id: &str,
        _provider: &str,
    ) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    // ─── Model Allowlists ───────────────────────────────────────────────────────

    /// The models that org `org_id` allows, and app `app_id`: every one,
    /// until either names some.
    async fn models_allowed(&self, _org_id: Option<&str>, _app_id: Option<&str>) -> Result<(OrgAllowedModels, AppModelAccess), sqlx::Error> {
        Ok(Default::default())
    }

    /// The org's alone.
    async fn org_model_pool(&self, org_id: &str) -> Result<OrgAllowedModels, sqlx::Error> {
        Ok(self.models_allowed(Some(org_id), None).await?.0)
    }

    async fn set_org_model_pool(&self, _org_id: &str, _pool: &OrgAllowedModels) -> Result<(), sqlx::Error> {
        Err(sqlx::Error::Protocol("set_org_model_pool is not implemented by this store".into()))
    }

    /// The app's alone.
    async fn app_model_access(&self, app_id: &str) -> Result<AppModelAccess, sqlx::Error> {
        Ok(self.models_allowed(None, Some(app_id)).await?.1)
    }

    async fn set_app_model_access(
        &self,
        _app_id: &str,
        _mode: &str,
        _models: &[String],
    ) -> Result<(), sqlx::Error> {
        Ok(())
    }
}

#[async_trait]
#[allow(clippy::too_many_arguments)] // DB trait methods need many params; would need wrapper structs to reduce
pub trait FileStore: GenerationStore + Send + Sync {
    // ─── Per-app BYO storage config ─────────────────────────────────────

    async fn upsert_app_storage(&self, _input: &AppStorageUpsert) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn get_app_storage(&self, _app_id: &str) -> Result<Option<AppStorageRow>, sqlx::Error> {
        Ok(None)
    }

    async fn delete_app_storage(&self, _app_id: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    // ─── Per-app stored-file access overrides ───────────────────────────

    async fn get_app_file_access(&self, _app_id: &str) -> Result<Option<crate::types::AppFileAccessRow>, sqlx::Error> {
        Ok(None)
    }

    /// Generation `id`'s app, that app's file access settings and the files the
    /// generation names, or `None` when there is no such generation: what
    /// serving a stored file goes by, in one statement where the store can
    /// (review 2026-11-11, P14). This default runs the two lookups.
    async fn generation_file_access(&self, id: &str) -> Result<Option<FileAccess>, sqlx::Error> {
        let Some(gen) = self.get_generation(id).await? else { return Ok(None) };
        let settings = match gen.app_id.as_deref() {
            Some(app) => self.get_app_file_access(app).await?,
            None => None,
        };
        let files = if gen.files_deleted_at.is_some() { Vec::new() } else { crate::store::kept_files(gen.result_url.as_deref(), gen.metadata.as_ref()) };
        Ok(Some(FileAccess { app_id: gen.app_id, settings, files }))
    }

    /// Replace the app's overrides: every field, `None` included.
    async fn put_app_file_access(&self, _input: &crate::types::AppFileAccessUpsert) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn delete_app_file_access(&self, _app_id: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    // ─── Retention ──────────────────────────────────────────────────────

    /// Apps with a `retention_days` of their own (0 included: kept until deleted).
    async fn apps_with_retention(&self) -> Result<Vec<(String, i64)>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// Up to `limit` finished generations created before `cutoff` whose files
    /// are still kept, or went from litegen's own disk for want of a retention
    /// ([`LET_GO_BY_THE_DISK`]): `app_id`'s, or with `None`, those of every app without
    /// a retention of its own (and of no app). The rows the sweep has not
    /// tried come first, oldest first; then those whose delete failed
    /// ([`Self::note_files_delete_failed`]), least recently tried first.
    async fn generations_due_for_retention(
        &self,
        _app_id: Option<&str>,
        _cutoff: chrono::DateTime<chrono::Utc>,
        _limit: i64,
    ) -> Result<Vec<FilesDue>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// The next `limit` finished generations after the id `after` that were
    /// created before `cutoff`, whose files nobody deleted and whose app has no
    /// retention of its own, in the order of their ids: what litegen's own disk
    /// may have kept for its days.
    async fn generations_without_a_retention(&self, _after: &str, _cutoff: chrono::DateTime<chrono::Utc>, _limit: i64) -> Result<Vec<FilesDue>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// The files that each of these generations still names, none once they
    /// were deleted. One that isn't there isn't in the answer.
    async fn files_named_by(&self, _ids: &[String]) -> Result<Vec<(String, Vec<KeptFile>)>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// When the oldest generation there is was made.
    async fn first_generation_at(&self) -> Result<Option<chrono::DateTime<chrono::Utc>>, sqlx::Error> {
        Ok(None)
    }

    /// Record that a generation's kept files were deleted, why, and how many of
    /// them were out of reach and are `left` where they are. Of files that
    /// litegen's own disk had let go ([`LET_GO_BY_THE_DISK`]) only the reason
    /// changes: they went when they went.
    async fn mark_files_deleted(&self, _id: &str, _at: chrono::DateTime<chrono::Utc>, _reason: &str, _left: usize) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Clear the request log's copy of request `request_id`'s output, whose
    /// files were deleted: its artifact's `output_value` goes and its
    /// `output_kind` becomes `deleted`. Its prompt and params stay. Only an
    /// output that holds something (`b64`: an image's base64, up to 2 MiB;
    /// `url`) changes.
    async fn clear_artifact_output(&self, _request_id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Record that the retention sweep failed to delete a generation's files
    /// just now, on the database's clock.
    async fn note_files_delete_failed(&self, _id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Remove a generation's request (its prompt and params) from the row, from
    /// what its webhook sent (`webhook_outbox`, `webhook_deliveries`), and its
    /// request log's copies (`request_artifacts`): its own artifact and
    /// those of the cache hits it answered (`output_kind` `generation` naming
    /// it), which carry the same prompt and params. The rest of the row stays,
    /// and so do the log rows (the billing records).
    async fn redact_generation_request(&self, _id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    // ─── Files to delete (migration 031) ────────────────────────────────

    /// Claim up to `limit` of the due file deletions (with `of`, `(scope,
    /// id)`, only those a deleted org or app left),
    /// the longest due first. In one statement each one's attempts count up
    /// and its next attempt moves `hold` ahead on the database's clock, so no
    /// other claim takes it until then: a worker that dies leaves it due again
    /// once `hold` has passed.
    async fn claim_tenant_file_deletions(
        &self,
        _of: Option<(&str, &str)>,
        _limit: u32,
        _hold: chrono::Duration,
    ) -> Result<Vec<TenantFileDeletion>, sqlx::Error> {
        Ok(Vec::new())
    }

    /// The file of deletion `id` is gone: remove its record. Returns whether
    /// there was one.
    async fn finish_tenant_file_deletion(&self, _id: i64) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// The delete of deletion `id` failed: due again `after` from the
    /// database's now, with `error`. Only while its attempts are still
    /// `attempts`, the claim's: one another worker has claimed since is that
    /// worker's. Returns whether it did.
    async fn retry_tenant_file_deletion(&self, _id: i64, _attempts: i32, _after: chrono::Duration, _error: &str) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// Record `files`, of generation `generation_id` of `scope` `tenant_id`, as
    /// files to delete `after` from the database's now, and return the
    /// records: what a job's delivery stored after its org or app was deleted,
    /// or for a job that ended without it.
    async fn record_tenant_file_deletions(
        &self,
        _scope: &str,
        _tenant_id: &str,
        _generation_id: &str,
        _files: &[KeptFile],
        _after: chrono::Duration,
    ) -> Result<Vec<TenantFileDeletion>, sqlx::Error> {
        Err(sqlx::Error::Protocol("record_tenant_file_deletions is not implemented by this store".into()))
    }

    // ─── Uploads (migration 045, docs/uploads.md) ───────────────────────

    /// Before the first byte of upload `upload_id`: record the `file` it will
    /// be as one to delete `keep` from now, holding `size` of the `cap`
    /// bytes that `scope` `tenant_id`'s uploads may take at once. One row is
    /// the reservation, the mark that the link was used and the clean-up, so
    /// a crash at any point leaves no file behind and no room taken for good.
    /// [`Self::finish_tenant_file_deletion`] gives it back.
    #[allow(clippy::too_many_arguments)]
    async fn reserve_upload(
        &self,
        _scope: &str,
        _tenant_id: &str,
        _upload_id: &str,
        _file: &KeptFile,
        _size: i64,
        _keep: chrono::Duration,
        _cap: i64,
    ) -> Result<UploadReservation, sqlx::Error> {
        Ok(UploadReservation::Full)
    }

    /// The file of reservation `id` is stored, and is `size` bytes. False when
    /// the row is gone or its delete is due or claimed (the owner was deleted
    /// while the file arrived): nothing would delete the file any more, so the
    /// caller does.
    async fn settle_upload(&self, _id: i64, _size: i64) -> Result<bool, sqlx::Error> {
        Ok(false)
    }

    /// Remove what one request of a deleted org or app wrote after the delete
    /// (it ran while the tenant was deleted): its request-log row, tags and
    /// artifact (`request_id`), and its generation row (`generation_id`), in
    /// one transaction. What the request came to is added to what stays of that
    /// tenant's, as the delete itself does. A job that still runs is cancelled,
    /// and gives back what it was charged: its caller is told that it failed.
    async fn forget_request_rows(&self, _generation_id: Option<&str>, _request_id: &str) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// Whether every row a request writes references its org and app through
    /// a foreign key: its log row, artifact and generation name them, and
    /// each spend tag its log row (Postgres, migration 037). A row written
    /// after its tenant's delete is then refused, and one written while the
    /// delete runs makes it start again and take it. SQLite's tenant columns
    /// carry no keys.
    fn request_rows_reference_their_tenant(&self) -> bool {
        false
    }

    // ─── Revoked links ──────────────────────────────────────────────────

    /// Refuse every link litegen signed before `at` in a scope: `gateway`
    /// (scope_id `""`), `app` or `generation`. An earlier time never replaces
    /// a later one.
    async fn revoke_links(&self, _scope: &str, _scope_id: &str, _at: chrono::DateTime<chrono::Utc>) -> Result<(), sqlx::Error> {
        Ok(())
    }

    /// The latest revocation that covers a link to `generation_id`'s files:
    /// the gateway's, its app's (when it has one) and its own.
    async fn links_revoked_at(&self, _app_id: Option<&str>, _generation_id: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>, sqlx::Error> {
        Ok(None)
    }
}
