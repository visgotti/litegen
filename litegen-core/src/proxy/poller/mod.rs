use std::sync::Arc;
use futures::StreamExt;
use tracing::{info, warn};

use crate::db::DatabaseStore;
use crate::proxy::registry::ProviderRegistry;
use crate::providers::VideoGenerationHandle;
use crate::proxy::webhook::dispatch_webhook_logged;
use crate::types::GenerationStatus;

/// Maximum time a generation may sit in `pending`/`processing` before the
/// poller reaps it as `failed`. Without this, a row that never reports a
/// terminal status — revoked key, purged job, removed provider, missing job id,
/// or an endlessly-retryable upstream error — stays active forever and takes a
/// share of every tick's claim (each tick takes the rows polled longest ago).
/// Set generously so a genuinely slow provider job is never reaped
/// prematurely.
const MAX_ACTIVE_AGE_SECS: i64 = 2 * 60 * 60; // 2 hours

/// How long a new row of an org may go without its vendor account recorded
/// before the poller reads it as a row from before litegen recorded one: the
/// submit merges `vendor_account` into the row just after inserting it, so a
/// tick can claim the row in between (`resolve_job_credential`).
const ACCOUNT_RECORD_GRACE_SECS: i64 = 60;

/// How often the poller warns of a row it skips for want of a key of the
/// account its job ran on: it skips the row every tick, for up to
/// MAX_ACTIVE_AGE_SECS, and warns at its first skip, then at the first poll
/// past each multiple of this in the row's age (on the database's clock), so
/// about once every 10 minutes. The other polls log the skip at debug. The
/// row records the mark it last warned at (`note_poll_skip_warning`), not
/// the process: no mark is missed or warned twice however the ticks fall,
/// replicas share it, and a restart repeats none.
const SKIP_WARNING_EVERY_SECS: i64 = 10 * 60;

/// How often the poller ticks ([`spawn_poller`]).
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// What a terminal transition notifies with: the key's webhook, its URLs
/// handed out in the app's access mode when `presenting` is given.
pub(crate) struct Notify<'a> {
    pub wh_client: &'a reqwest::Client,
    pub mode: crate::config::Mode,
    pub presenting: Option<&'a crate::access::present::Presenting>,
}

/// Terminalise a stuck generation as `failed` so it leaves the active window.
///
/// Guarded on the row still being in flight: a reap decision is made from a row
/// list fetched at the top of the tick, and `GET /v1/models3d/{id}` can have
/// terminalised the row since. Without the guard a generation that already
/// returned a mesh to its caller is flipped to `failed` with `result_url` NULL.
async fn reap_generation(db: &Arc<dyn DatabaseStore>, gen_id: &str, reason: &str, notify: &Notify<'_>) {
    match db
        .update_generation_if_active(
            gen_id, "failed", 0, None, Some(reason), Some(chrono::Utc::now()), None,
        )
        .await
    {
        Ok(w) if w.owns_outcome() => {}
        Ok(_) => {
            // Another observer terminalised it first; it owns the log update.
            info!(generation_id = %gen_id, "poller: not reaping an already-terminal generation");
            return;
        }
        Err(e) => {
            // Still active, so the next tick reaps it again — and marks the log then.
            warn!(generation_id = %gen_id, error = %e, "poller: failed to reap stuck generation");
            return;
        }
    }
    // A reap is a terminal transition like any other: the request log (same
    // id) must not keep reading `pending` for a generation that has failed,
    // and what it was billed goes back.
    settle_terminal(db, gen_id, "failed", Some(reason)).await;
    forget_router_job(notify.presenting, gen_id).await;
    // And its webhook goes out, as for any other end: a caller waiting on it
    // would otherwise wait forever.
    if let Ok(Some(row)) = db.get_generation(gen_id).await {
        dispatch_terminal_webhook(db, notify.wh_client, notify.mode, row, notify.presenting.cloned()).await;
    }
}

/// Result of polling one row, normalised across modalities so the reaper, DB
/// update, and webhook dispatch stay modality-agnostic. A completed video or
/// 3D row always carries `assets`: the clip `rehost_video` kept, or every
/// mesh (see the mesh guard in the `model3d` branch below).
struct PollOutcome {
    status: GenerationStatus,
    progress: u8,
    result_url: Option<String>,
    error: Option<String>,
    /// Video and 3D: the re-hosted asset list, persisted to `metadata.assets`.
    assets: Option<serde_json::Value>,
}

/// Shared poll-error policy: a non-retryable upstream error fails the row now
/// (the job is gone and retrying cannot recover it); a retryable one is left
/// alone unless the row is past MAX_ACTIVE_AGE.
async fn handle_poll_error(
    db: &Arc<dyn DatabaseStore>,
    gen: &crate::types::Generation,
    e: &crate::providers::ProviderError,
    over_age: bool,
    notify: &Notify<'_>,
) {
    if !e.is_retryable() {
        warn!(generation_id = %gen.id, error = %e, "poller: non-retryable poll error, marking failed");
        reap_generation(db, &gen.id, &e.to_string(), notify).await;
    } else if over_age {
        warn!(generation_id = %gen.id, error = %e, "poller: poll failing past max age, reaping");
        reap_generation(db, &gen.id, "timed out awaiting provider", notify).await;
    } else {
        warn!(generation_id = %gen.id, error = %e, "poller: poll_status failed, will retry");
    }
}

/// Run one polling iteration.
///
/// Claims up to 100 `pending`/`processing` rows, the ones polled longest ago,
/// polls each provider, updates the DB row, and dispatches webhooks on
/// terminal transitions.
///
/// Made `pub(crate)` so tests can call it directly. Its webhooks carry the
/// URLs as they were stored; [`spawn_poller`] passes a [`Presenting`] so
/// they follow each app's access mode (`docs/storage-access.md`).
///
/// [`Presenting`]: crate::access::present::Presenting
#[cfg(test)]
pub(crate) async fn poll_once(
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
) {
    poll_once_presenting(db, registry, secrets_key, mode, model3d_store, None).await
}

/// [`poll_once`], with webhooks' file URLs handed out by `presenting`: one
/// tick of this replica's poller (tests drive it directly).
pub async fn poll_once_presenting(
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    presenting: Option<&crate::access::present::Presenting>,
) {
    poll_once_as(crate::shared::replica_id(), db, registry, secrets_key, mode, model3d_store, presenting).await
}

/// How long a replica's claim on an active row holds. Each tick claims the rows
/// it polls and, while it runs, renews the ones it is polling every third of
/// the hold, so a replica keeps a row for as long as it is polling it; a dead
/// one's rows pass to another replica this long after its last claim or
/// renewal. A row still waiting for a slot a third of the hold into the tick is
/// re-claimed before it is polled, and skipped if another replica took it once
/// its hold lapsed. No row is ever stranded: a claim only delays the other
/// replicas, never blocks them for good.
pub const POLL_CLAIM_HOLD: chrono::Duration = chrono::Duration::seconds(30);

/// One tick of the poller run by `claimant` (a replica's id): it claims up to
/// 100 `pending`/`processing` rows no other replica holds, so with several
/// replicas each job's vendor is polled once per tick, not once per replica.
/// The rows polled longest ago go first (a new one counts from its creation),
/// so with more than 100 active rows every one is polled at least once every
/// `ceil(active / 100)` ticks. Tests give each simulated replica its own
/// `claimant`.
pub async fn poll_once_as(
    claimant: &str,
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    presenting: Option<&crate::access::present::Presenting>,
) {
    poll_once_until(claimant, db, registry, secrets_key, mode, model3d_store, presenting, std::future::pending()).await
}

/// [`poll_once_as`], until `stop`: once it has fired, the tick starts no new
/// row (and claims none if it fired before the tick began). The rows already
/// being polled go on; the shutdown's grace bounds them.
// The tick's shared handles plus the stop, from its two call sites.
#[allow(clippy::too_many_arguments)]
pub async fn poll_once_until(
    claimant: &str,
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    presenting: Option<&crate::access::present::Presenting>,
    stop: impl std::future::Future<Output = ()>,
) {
    poll_tick(claimant, POLL_CLAIM_HOLD, STATUS_ANSWER_BUDGET, db, registry, secrets_key, mode, model3d_store, presenting, stop).await
}

/// [`poll_once_as`] with claims that hold for `hold` (tests shorten it).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn poll_once_with_hold(
    claimant: &str,
    hold: chrono::Duration,
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    presenting: Option<&crate::access::present::Presenting>,
) {
    poll_tick(claimant, hold, STATUS_ANSWER_BUDGET, db, registry, secrets_key, mode, model3d_store, presenting, std::future::pending()).await
}

/// One tick of [`poll_once`] that gives a vendor `budget` to answer each
/// status check (tests shorten it).
#[cfg(test)]
pub(crate) async fn poll_once_with_answer_budget(
    budget: std::time::Duration,
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
) {
    let claimant = crate::shared::replica_id();
    poll_tick(claimant, POLL_CLAIM_HOLD, budget, db, registry, None, crate::config::Mode::SingleTenant, model3d_store, None, std::future::pending()).await
}

/// One tick: claim rows for `hold`, then poll them until `stop`, giving a
/// vendor `answer_budget` to answer each status check.
#[allow(clippy::too_many_arguments)]
async fn poll_tick(
    claimant: &str,
    hold: chrono::Duration,
    answer_budget: std::time::Duration,
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    presenting: Option<&crate::access::present::Presenting>,
    stop: impl std::future::Future<Output = ()>,
) {
    let mut stop = std::pin::pin!(stop);
    if futures::poll!(stop.as_mut()).is_ready() {
        return;
    }
    let rows = match db.claim_active_generations(100, claimant, hold).await {
        Ok(r) => r,
        Err(e) => {
            warn!(error = %e, "poller: failed to claim active generations");
            return;
        }
    };
    // The rows take turns by provider, each provider's in claim order, so a
    // vendor that hangs can't have its rows take every slot, an answer
    // budget at a time, while another vendor's rows wait behind them.
    let rows = take_turns_by(rows, |gen| gen.provider.as_str());

    // One hardened (no-redirect) webhook client per tick, cloned into each
    // dispatch task — `reqwest::Client` clones share a connection pool, so this
    // avoids building (and discarding) a fresh pool per terminal generation.
    // In hosted mode it connects only to public addresses, on every retry.
    let wh_client = crate::proxy::webhook::webhook_client(mode);

    // A row's age is judged on the database's clock, which stamped its
    // `created_at`, never on this replica's own, which may be off: read once
    // a tick and carried forward on this process's monotonic clock. If it
    // can't be read, this replica's clock stands in.
    let db_now = match db.clock_now().await {
        Ok(now) => now,
        Err(e) => {
            warn!(error = %e, "poller: could not read the database's clock; judging ages on this replica's");
            chrono::Utc::now()
        }
    };
    // A tick can outlast its claims' hold: rows wait for a slot, and one row
    // can take as long as a large download (a vendor has `answer_budget` to
    // answer each status check, STATUS_ANSWER_BUDGET). So the
    // rows being polled are renewed every third of the hold while the tick
    // runs, and another replica never polls a row this one still is. A row
    // that starts after that long is re-claimed first (below).
    let claimed_at = tokio::time::Instant::now();
    let now = move || db_now + chrono::Duration::from_std(claimed_at.elapsed()).unwrap_or_else(|_| chrono::Duration::zero());
    let renew_every = (hold.to_std().unwrap_or_default() / 3).max(std::time::Duration::from_millis(1));
    let in_progress = std::sync::Mutex::new(std::collections::HashSet::<String>::new());
    let in_progress = &in_progress;
    let in_progress_now = || in_progress.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

    // Rows are polled side by side, so one that is slow to answer (a vendor
    // that hangs, a large 3D delivery) does not hold every row behind it
    // until the next tick, and a vendor that hangs gives its rows' slots up
    // at the answer budget. 3D deliveries are bounded on their own
    // (`delivery_lease::delivery_slots`). A row starts only while the stop
    // has not fired: `take_until` asks it before handing out each row.
    let wh_client = &wh_client;
    let polling = futures::stream::iter(rows)
        .take_until(stop)
        .for_each_concurrent(POLL_CONCURRENCY, |gen| async move {
            let id = gen.id.clone();
            // A row that waited for a slot this long may have passed its
            // hold and been taken by another replica, or have ended (a
            // client's poll): 0 rows re-claimed means it is not this
            // replica's to poll any more. A database error polls it as
            // before; its writes are guarded.
            if claimed_at.elapsed() > renew_every {
                match db.renew_poll_claims(claimant, std::slice::from_ref(&id), hold).await {
                    Ok(0) => {
                        info!(generation_id = %id, "poller: this generation was taken by another replica or ended while it waited; skipping it");
                        return;
                    }
                    Ok(_) => {}
                    Err(e) => warn!(generation_id = %id, error = %e, "poller: could not re-claim a generation that waited; polling it all the same"),
                }
            }
            in_progress_now().insert(id.clone());
            let age_secs = (now() - gen.created_at).num_seconds();
            let over_age = age_secs > MAX_ACTIVE_AGE_SECS;
            let just_made = age_secs < ACCOUNT_RECORD_GRACE_SECS;
            // The multiple of SKIP_WARNING_EVERY_SECS the row's age has
            // passed, for its skip warning.
            let skip_mark = age_secs.max(0) / SKIP_WARNING_EVERY_SECS;
            let polled = std::panic::AssertUnwindSafe(poll_row(db, registry, secrets_key, mode, model3d_store, wh_client, presenting, gen, over_age, answer_budget, just_made, skip_mark));
            // A panic polling one row (an adapter, a rehost, a delivery) is
            // that row's alone: the other rows, and the next ticks, go on.
            if let Err(payload) = futures::FutureExt::catch_unwind(polled).await {
                tracing::error!(generation_id = %id, panic = %crate::supervise::panic_text(&*payload), "poller: polling this generation panicked");
                // A row that panics on every poll would never reach a terminal
                // status: past the maximum age it is failed like a stuck one
                // (refunded, its webhook sent). A younger one is tried again.
                if over_age {
                    let notify = Notify { wh_client, mode, presenting };
                    reap_generation(db, &id, "polling this generation kept failing inside litegen", &notify).await;
                }
            }
            in_progress_now().remove(&id);
        });
    let renewing = async {
        let mut every = tokio::time::interval_at(claimed_at + renew_every, renew_every);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let ids: Vec<String> = in_progress_now().iter().cloned().collect();
            if ids.is_empty() {
                continue;
            }
            if let Err(e) = db.renew_poll_claims(claimant, &ids, hold).await {
                warn!(error = %e, rows = ids.len(), "poller: could not renew the claims on the rows being polled");
            }
        }
    };
    // The renewal never ends: the tick ends when its rows are done.
    tokio::select! {
        _ = polling => {}
        _ = renewing => {}
    }
}

/// Rows one tick polls at once.
const POLL_CONCURRENCY: usize = 8;

/// `items` taking turns by `key`: the first item of each key (in the order
/// the keys first appear), then the second of each, and so on, each key's
/// items in their order. Items of one key stay as they are.
fn take_turns_by<T>(items: Vec<T>, key: impl Fn(&T) -> &str) -> Vec<T> {
    let total = items.len();
    // One queue per key, in the order the keys first appear.
    let mut queues: Vec<std::collections::VecDeque<T>> = Vec::new();
    for item in items {
        match queues.iter_mut().find(|q| q.front().is_some_and(|first| key(first) == key(&item))) {
            Some(queue) => queue.push_back(item),
            None => queues.push(std::collections::VecDeque::from([item])),
        }
    }
    let mut turns = Vec::with_capacity(total);
    while turns.len() < total {
        for queue in &mut queues {
            turns.extend(queue.pop_front());
        }
    }
    turns
}

/// How long the poller waits for a vendor to answer one status check of a
/// row's job. A vendor that takes longer is asked again next tick, and the
/// row's slot goes to the next row meanwhile. A finished job's download is
/// not counted ([`AnswerBudget`]).
pub(crate) const STATUS_ANSWER_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// One vendor call about a row's job, and how long the vendor has to answer
/// it ([`STATUS_ANSWER_BUDGET`]). It is also the call's gate: hand it to the
/// adapter in place of the gate it wraps, which answers for it.
///
/// The budget stops counting once the adapter asks the gate: the vendor has
/// answered that the job finished, and what follows is the download of its
/// files (or the check of their links), which has limits of its own (the
/// delivery slots, the download clients' timeouts). Whether the gate was
/// asked is all that counts, never what it answered. A late image's adapter
/// has no gate: it stops counting once the adapter starts downloading the
/// finished image (`providers::image::fetch_result`, through
/// `providers::noting_result_download`).
pub(crate) struct AnswerBudget<'g> {
    budget: Option<std::time::Duration>,
    gate: &'g dyn crate::providers::FetchGate,
    asked: Arc<std::sync::atomic::AtomicBool>,
}

impl<'g> AnswerBudget<'g> {
    /// The budget of a call that is handed `gate` (through this).
    pub(crate) fn gated(budget: Option<std::time::Duration>, gate: &'g dyn crate::providers::FetchGate) -> Self {
        Self { budget, gate, asked: Arc::new(std::sync::atomic::AtomicBool::new(false)) }
    }

    /// The budget of a call with no gate to ask: it counts to the call's
    /// end, or until the call starts downloading a finished job's result.
    pub(crate) fn whole(budget: Option<std::time::Duration>) -> AnswerBudget<'static> {
        AnswerBudget::gated(budget, &crate::providers::AlwaysFetch)
    }

    /// `call`'s answer, or a retryable timeout once the budget has passed
    /// with the gate unasked and no result's download started (`call` is
    /// dropped, which cancels a request in flight). Once either has
    /// happened, `call` runs to its end. With no budget, `call` takes as
    /// long as it takes.
    pub(crate) async fn answer<T>(
        &self,
        call: impl std::future::Future<Output = Result<T, crate::providers::ProviderError>>,
    ) -> Result<T, crate::providers::ProviderError> {
        let Some(budget) = self.budget else { return call.await };
        let mut call = std::pin::pin!(crate::providers::noting_result_download(self.asked.clone(), call));
        tokio::select! {
            // An answer that is in wins over a budget that ran out with it.
            biased;
            out = &mut call => out,
            () = tokio::time::sleep(budget) => {
                if self.asked.load(std::sync::atomic::Ordering::SeqCst) {
                    call.await
                } else {
                    Err(crate::providers::ProviderError::Timeout { timeout_ms: budget.as_millis() as u64 })
                }
            }
        }
    }
}

#[async_trait::async_trait]
impl<'g> crate::providers::FetchGate for AnswerBudget<'g> {
    async fn ask(&self) -> crate::providers::Fetch {
        // Noted before the gate answers: its wait for a delivery slot is
        // not the vendor's either.
        self.asked.store(true, std::sync::atomic::Ordering::SeqCst);
        self.gate.ask().await
    }
}

/// One row's poll: its vendor's status, and on a terminal one the guarded
/// write, the log update and the webhook.
// The tick's shared handles plus the row, from its one call site.
#[allow(clippy::too_many_arguments)]
async fn poll_row(
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    wh_client: &reqwest::Client,
    presenting: Option<&crate::access::present::Presenting>,
    gen: crate::types::Generation,
    // Whether the row is older than MAX_ACTIVE_AGE on the database's clock.
    // Rows that can never advance are reaped once they are, so they stop
    // taking a share of every tick's claim (see reap_generation).
    over_age: bool,
    // How long a vendor has to answer each status check (STATUS_ANSWER_BUDGET).
    answer_budget: std::time::Duration,
    // Whether the row is younger than ACCOUNT_RECORD_GRACE_SECS on the
    // database's clock.
    just_made: bool,
    // The multiple of SKIP_WARNING_EVERY_SECS the row's age has passed.
    skip_mark: i64,
) {
    // A reap notifies as every other terminal transition does.
    let notify = &Notify { wh_client, mode, presenting };

    // A new row of an org may not carry its vendor account yet: the submit
    // records it just after the insert. Read as a row from before litegen
    // recorded one, it would be polled on a guessed key, so it waits for the
    // next tick. A row that can only run on the gateway's key (no org, or no
    // secrets key to read an org's key with) has nothing to guess and is
    // polled at once. (The database gives a row with no org the default
    // org, so here the secrets key is what usually decides.)
    if just_made && gen.org_id.is_some() && secrets_key.is_some() && recorded_vendor_account(&gen).is_none() {
        info!(generation_id = %gen.id, "poller: a new generation's vendor account isn't recorded yet, skipping it this tick");
        return;
    }

    // The key of the vendor account this job ran on (`resolve_job_credential`):
    // `None` is the gateway's own instance. With no key of that account to
    // use now, the job is not asked about on another account's, which would
    // answer 404 and fail a job the vendor ran: it is skipped this tick, and
    // past the maximum age reaped with the reason.
    // Skipped every tick, such a row warns at its first skip and at the first
    // poll past each SKIP_WARNING_EVERY_SECS mark of its age, with what failed,
    // and logs at debug between them; its reap always warns. The row records
    // the mark it warned at, so each mark warns once whichever replica polls.
    let mut loud = over_age;
    let mut resolved = resolve_job_credential_logging(db, secrets_key, &gen, loud).await;
    // A database that can't record the mark warns: never a skip unsaid.
    if !loud && matches!(resolved, JobCredential::Unavailable(_)) && db.note_poll_skip_warning(&gen.id, skip_mark).await.unwrap_or(true) {
        // This poll warns: the key is asked for again, out loud, so the
        // warning says what failed (a lookup, a decrypt, a parse).
        loud = true;
        resolved = resolve_job_credential_logging(db, secrets_key, &gen, loud).await;
    }
    let app_creds = match resolved.into_request_credentials() {
        Ok(creds) => creds,
        Err(why) => {
            if over_age {
                warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on past max age, reaping");
                reap_generation(db, &gen.id, &why, notify).await;
            } else if loud {
                warn!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on, skipping it until there is one (this warns at the first skip and at each 10 minutes of the job's age)");
            } else {
                tracing::debug!(generation_id = %gen.id, provider = %gen.provider, reason = %why, "poller: no key of the account this job ran on, skipping it this tick");
            }
            return;
        }
    };

    // A finished 3D job's delivery claim, or a finished video's, held until
    // the outcome is written.
    let mut delivery_claim: Option<crate::proxy::delivery_lease::DeliveryClaim> = None;

    let outcome: Option<PollOutcome> = match gen.media_type.as_str() {
        "video" => {
            let provider = match registry
                .video_provider_for_request(&gen.provider, app_creds)
                .await
            {
                Some(p) => p,
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: provider not found past max age, reaping");
                        reap_generation(db, &gen.id, "provider no longer configured", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: provider not found, skipping");
                    }
                    return;
                }
            };

            let provider_job_id = match &gen.provider_job_id {
                Some(id) => id.clone(),
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id past max age, reaping");
                        reap_generation(db, &gen.id, "no provider job id was recorded", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id, skipping");
                    }
                    return;
                }
            };

            let handle = VideoGenerationHandle {
                provider_job_id,
                provider: gen.provider.clone(),
                model: gen.model.clone(),
            };

            // Kept or not as the request decided at submit. A finished video
            // that is kept is claimed before any of it is downloaded: one
            // observer keeps it; the others stand aside and write `processing`.
            let keep = crate::access::row_keeps_outputs(gen.metadata.as_ref());
            let mut poll = match crate::proxy::router::poll_video_claimed(
                &provider, &handle, keep, db, &gen.id, crate::proxy::delivery_lease::Observer::Poller, Some(answer_budget),
            ).await {
                Ok((p, claim)) => {
                    delivery_claim = claim;
                    p
                }
                Err(e) => {
                    handle_poll_error(db, &gen, &e, over_age, notify).await;
                    return;
                }
            };

            // Keep a finished video on litegen storage now, in the tick that
            // saw it finish: the vendor's URL may expire within the hour.
            if poll.status == GenerationStatus::Completed {
                let default_aws = crate::config::AwsConfig::default();
                let aws = presenting.map_or(&default_aws, |p| &p.router.config.aws);
                let (store, prefix) = match gen.app_id.as_deref().filter(|_| keep) {
                    Some(app_id) => match crate::api::handlers::app_store_for_writing(db, secrets_key, aws, tenant_bucket(mode, presenting), app_id).await {
                        Ok(found) => found.unwrap_or_else(|| (model3d_store.clone(), None)),
                        // Its bucket is down and litegen's store may not stand
                        // in: the video waits for it, up to the maximum age.
                        Err(reason) => {
                            if over_age {
                                reap_generation(db, &gen.id, &format!("the video finished but could not be kept: {reason}"), notify).await;
                            } else {
                                warn!(generation_id = %gen.id, reason = %reason, "poller: finished video has nowhere to be kept yet, will retry");
                            }
                            return;
                        }
                    },
                    None => (model3d_store.clone(), None),
                };
                // The bytes move on: no copy of a video that may be 1 GiB.
                let data = poll.video_data.take();
                let public_only = !presenting.is_some_and(|p| p.router.config.storage_access.unchecked_vendor_hosts);
                let keeping = crate::proxy::router::rehost_video(
                    &store, prefix.as_deref(), &gen.id,
                    data, poll.video_url.as_deref(), poll.content_type.as_deref(), keep, public_only,
                );
                let stored = match delivery_claim.as_ref() {
                    Some(claim) => claim.renewing_while(keeping).await,
                    None => keeping.await,
                };
                match stored {
                    Ok(stored) => Some(PollOutcome {
                        status: poll.status,
                        progress: poll.progress,
                        result_url: Some(stored.url),
                        error: poll.error,
                        assets: Some(serde_json::json!({ "assets": [stored.asset] })),
                    }),
                    // Nothing litegen can keep: the generation has failed, and
                    // it ends now as any vendor failure does (refund, webhook).
                    Err(crate::proxy::router::RehostError::Permanent(why)) => Some(PollOutcome {
                        status: GenerationStatus::Failed,
                        progress: poll.progress,
                        result_url: None,
                        error: Some(format!("the video finished but could not be kept: {why}")),
                        assets: None,
                    }),
                    Err(e) => {
                        if over_age {
                            warn!(generation_id = %gen.id, error = %e, "poller: video still could not be kept past max age, reaping");
                            reap_generation(db, &gen.id, &format!("the video finished but could not be kept: {e}"), notify).await;
                        } else {
                            warn!(generation_id = %gen.id, error = %e, "poller: finished video could not be kept, will retry");
                        }
                        return;
                    }
                }
            } else {
                Some(PollOutcome {
                    status: poll.status,
                    progress: poll.progress,
                    result_url: poll.video_url,
                    error: poll.error,
                    assets: None,
                })
            }
        }
        "model3d" => {
            let provider = match registry
                .model3d_provider_for_request(&gen.provider, app_creds)
                .await
            {
                Some(p) => p,
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: 3d provider not found past max age, reaping");
                        reap_generation(db, &gen.id, "provider no longer configured", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: 3d provider not found, skipping");
                    }
                    return;
                }
            };
            let provider_job_id = match gen.provider_job_id.clone() {
                Some(id) => id,
                None => {
                    if over_age {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id past max age, reaping");
                        reap_generation(db, &gen.id, "no provider job id was recorded", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, "poller: no provider_job_id, skipping");
                    }
                    return;
                }
            };
            let mut handle = crate::providers::Model3dGenerationHandle {
                provider_job_id,
                provider: gen.provider.clone(),
                model: gen.model.clone(),
                stage_context: gen
                    .metadata
                    .as_ref()
                    .and_then(|m| m.get("stage_context").cloned()),
            };
            // What the delivery must do, read off the row: the poller cannot
            // see the router's job map.
            let delivery = crate::proxy::model3d_deliver::DeliveryPlan::from_row(&gen);
            // An adapter that downloads a finished job's files asks the gate
            // first, so the poller downloads only what it delivers, and holds
            // no files while it waits for a slot. A job that keeps nothing
            // hands out the vendor's links, so its adapter only checks them.
            let gate = crate::proxy::delivery_lease::DeliveryGate::new(db, &gen.id, crate::proxy::delivery_lease::Observer::Poller)
                .links_only(delivery.keep_nothing);
            // The vendor has STATUS_ANSWER_BUDGET to answer, until the
            // adapter asks the gate (AnswerBudget).
            let check = AnswerBudget::gated(Some(answer_budget), &gate);
            let mut poll = match check.answer(provider.poll_status_gated(&handle, &check)).await {
                Ok(p) => p,
                Err(e) => {
                    handle_poll_error(db, &gen, &e, over_age, notify).await;
                    return;
                }
            };
            // A vendor flow's next billed stage, or its new continuation
            // state — the same bookkeeping the client's poll applies. A
            // start the vendor is slow to answer leaves this poll at the
            // budget, and goes on, on a task of its own, to be recorded.
            let advanced = AnswerBudget::whole(Some(answer_budget)).answer(async {
                crate::proxy::model3d_stages::advance(db, &provider, &gen.id, &mut handle, &mut poll, "poller").await;
                Ok::<(), crate::providers::ProviderError>(())
            }).await;
            if let Err(e) = advanced {
                handle_poll_error(db, &gen, &e, over_age, notify).await;
                return;
            }

            // A finished job is delivered by one observer: the poller only
            // if it claims the delivery. It waits for a slot; a lease
            // another observer holds makes it stand aside this tick. An
            // adapter that never asked the gate is claimed for here.
            match gate.into_outcome() {
                crate::proxy::delivery_lease::GateState::Claimed(claim) => delivery_claim = Some(claim),
                crate::proxy::delivery_lease::GateState::Refused => {
                    info!(generation_id = %gen.id, "poller: another observer is delivering this 3d job");
                    crate::proxy::model3d_deliver::stand_aside(&mut poll);
                }
                crate::proxy::delivery_lease::GateState::NotAsked if crate::proxy::model3d_deliver::needs_delivery(&poll) => {
                    delivery_claim = crate::proxy::delivery_lease::claim_delivery(
                        db, &gen.id, crate::proxy::delivery_lease::Observer::Poller,
                    ).await;
                    if delivery_claim.is_none() {
                        info!(generation_id = %gen.id, "poller: another observer is delivering this 3d job");
                        crate::proxy::model3d_deliver::stand_aside(&mut poll);
                    }
                }
                crate::proxy::delivery_lease::GateState::NotAsked => {}
            }

            // Re-host NOW, in the same tick that observed completion: several
            // vendors expire their download URLs within minutes, so the bytes
            // `poll` already carries must be moved to litegen-owned storage
            // before the next poll cycle rather than deferred.
            // Normalise, measure and fill in the promised containers BEFORE
            // rehost — the step the client's poll runs too, by the plan read
            // off the row above.
            let requested = delivery.requested_formats.clone();
            let keep = !delivery.keep_nothing;
            // The server's `mesh.draco` settings, from the router's config,
            // as the client's poll reads them.
            let draco = presenting.map_or_else(|| crate::config::DracoConfig::default().options(), |p| p.router.config.mesh.draco.options());
            crate::proxy::model3d_deliver::deliver_poll(&mut poll, delivery, &gen.id, draco).await;
            // Keeping nothing: the vendor's own files are the answer, or there is none.
            let handed_out = if !keep && poll.status == GenerationStatus::Completed {
                match crate::proxy::router::keep_nothing_model3d_assets(&poll.files) {
                    Ok(a) => Some(a),
                    Err(why) => {
                        poll.status = GenerationStatus::Failed;
                        poll.error = Some(why);
                        None
                    }
                }
            } else {
                None
            };

            let assets = if handed_out.is_some() {
                handed_out
            } else if poll.status == GenerationStatus::Completed && !poll.files.is_empty() {
                // Per-app BYO bucket (and its configured prefix) if the app set
                // one up, else the shared global store passed in by the caller.
                let default_aws = crate::config::AwsConfig::default();
                let aws = presenting.map_or(&default_aws, |p| &p.router.config.aws);
                let (store, prefix) = match gen.app_id.as_deref() {
                    Some(app_id) => match crate::api::handlers::app_store_for_writing(db, secrets_key, aws, tenant_bucket(mode, presenting), app_id).await {
                        Ok(found) => found.unwrap_or_else(|| (model3d_store.clone(), None)),
                        // Its bucket is down and litegen's store may not stand
                        // in: the mesh waits for it, up to the maximum age.
                        Err(reason) => {
                            if over_age {
                                reap_generation(db, &gen.id, &format!("could not store the 3d assets: {reason}"), notify).await;
                            } else {
                                warn!(generation_id = %gen.id, reason = %reason, "poller: finished 3d job has nowhere to be kept yet, will retry");
                            }
                            return;
                        }
                    },
                    None => (model3d_store.clone(), None),
                };
                // The files move on to the store, never copied.
                match crate::proxy::router::rehost_model3d_files(
                    &store, prefix.as_deref(), &gen.id, std::mem::take(&mut poll.files),
                ).await {
                    Ok(a) => Some(a),
                    Err(e) => {
                        // Storage failure is retryable — leave the row
                        // non-terminal so the next tick tries again rather
                        // than reporting a completed generation with no mesh.
                        // But not forever: this `continue` skips the
                        // over-age reap at the end of the loop, so a store
                        // that never recovers (revoked BYO bucket key) would
                        // keep the row re-downloading and re-converting every
                        // tick and holding a slot in every tick's claim.
                        if over_age {
                            warn!(generation_id = %gen.id, error = %e, "poller: 3d asset upload still failing past max age, reaping");
                            reap_generation(db, &gen.id, &format!("could not store the 3d assets: {e}"), notify).await;
                        } else {
                            warn!(generation_id = %gen.id, error = %e, "poller: 3d asset upload failed, will retry");
                        }
                        return;
                    }
                }
            } else {
                None
            };

            // Contract: a completed generation ALWAYS carries a mesh. If the
            // provider reported success without one, that is a failure, not a
            // degraded success — a paid generation the caller cannot use. This
            // mirrors `get_3d_status` exactly so the two paths that can observe
            // completion never disagree about the same job.
            //
            // This is routed through the normal terminal `PollOutcome` tail
            // (status: Failed) rather than `reap_generation` + `continue`.
            // `reap_generation` is for rows that are stuck or unreachable —
            // no provider configured, no job id recorded, over-age with no
            // terminal status — which genuinely have no provider verdict to
            // report. A provider that answered `Completed` without a mesh DID
            // give a verdict; it's just a failed one. Treating it as a normal
            // terminal `Failed` (rather than a reap) is the more correct
            // classification on its own, and it has the side effect of
            // running the same webhook-dispatch path a provider-reported
            // `Failed` gets — a caller watching webhooks, not polling, must
            // still learn this generation failed. Do not "simplify" this back
            // to `reap_generation`; that would silently drop the webhook.
            // GLB first, matching `Model3dGenerationResponse::mesh()` — with
            // several containers delivered, `result_url` must not depend on
            // which one the adapter happened to push first.
            let mesh_url = assets.as_ref().and_then(|a| {
                let meshes = || a.iter().filter(|x| x.kind == crate::types::Model3dAssetKind::Mesh);
                meshes()
                    .find(|x| x.format.eq_ignore_ascii_case(crate::types::DEFAULT_MODEL3D_FORMAT))
                    .or_else(|| meshes().next())
                    .map(|m| m.url.clone())
            });
            let mesh_missing = poll.status == GenerationStatus::Completed && mesh_url.is_none();

            // The second half of the same contract: every container the
            // caller was promised at submit must be present, not merely one
            // mesh. Read back off the row because the poller cannot see the
            // router's in-flight job map. Same reasoning as the mesh guard
            // above — a partial delivery is a paid generation the caller
            // cannot use, so it takes the terminal `Failed` tail (and thus
            // the webhook) rather than being reported as success. `requested`
            // is the same binding the synthesis step above read, so what is
            // enforced here is exactly what was attempted there.
            let missing = if poll.status == GenerationStatus::Completed {
                let delivered: Vec<String> = assets.as_ref().map(|a| {
                    a.iter()
                        .filter(|x| x.kind == crate::types::Model3dAssetKind::Mesh)
                        .map(|x| x.format.to_ascii_lowercase())
                        .collect()
                }).unwrap_or_default();
                crate::types::missing_model3d_formats(&requested, &delivered)
            } else {
                Vec::new()
            };

            if mesh_missing || !missing.is_empty() {
                let reason = if mesh_missing {
                    "provider reported success without a mesh asset".to_string()
                } else {
                    format!(
                        "provider did not return the requested format(s): {}",
                        missing.join(", ")
                    )
                };
                warn!(generation_id = %gen.id, reason = %reason, "poller: failing the 3d row");
                Some(PollOutcome {
                    status: GenerationStatus::Failed,
                    progress: poll.progress,
                    result_url: None,
                    error: Some(reason),
                    assets: None,
                })
            } else {
                Some(PollOutcome {
                    status: poll.status,
                    progress: poll.progress,
                    result_url: mesh_url,
                    error: poll.error,
                    // The terminal write merges into metadata, so submit's
                    // keys survive; `requested_formats` is re-stated so a row
                    // whose submit-time write was lost still carries it.
                    assets: assets.map(|a| serde_json::json!({
                        "assets": a,
                        "requested_formats": requested,
                    })),
                })
            }
        }
        "image" => {
            // A late image (docs/async-images.md): a job the vendor took
            // after the call that submitted it had answered.
            let provider = match registry.image_provider_for_request(&gen.provider, app_creds).await {
                Some(p) => p,
                None => {
                    if over_age {
                        reap_generation(db, &gen.id, "provider no longer configured", notify).await;
                    } else {
                        warn!(generation_id = %gen.id, provider = %gen.provider, "poller: image provider not found, skipping");
                    }
                    return;
                }
            };
            // A row written `completed` at once that lost that write has no
            // job to ask about: past max age it is reaped, not skipped forever.
            let Some(job) = gen.provider_job_id.clone() else {
                if over_age {
                    reap_generation(db, &gen.id, "no provider job id was recorded", notify).await;
                } else {
                    warn!(generation_id = %gen.id, "poller: image row with no vendor job, skipping");
                }
                return;
            };
            let resume = gen
                .metadata
                .as_ref()
                .and_then(|m| m.pointer("/image_job/resume"))
                .filter(|v| !v.is_null())
                .cloned();
            // The vendor hands the image over in the same call: it has
            // STATUS_ANSWER_BUDGET to say whether the image is done, and the
            // image's download, once it starts, is not counted (AnswerBudget).
            match AnswerBudget::whole(Some(answer_budget)).answer(provider.poll_job(&gen.model, &job, resume.as_ref())).await {
                Ok(crate::providers::ImageJobPoll::Running) => Some(PollOutcome {
                    status: GenerationStatus::Processing,
                    progress: 50,
                    result_url: None,
                    error: None,
                    assets: None,
                }),
                Ok(crate::providers::ImageJobPoll::Failed(why)) => Some(PollOutcome {
                    status: GenerationStatus::Failed,
                    progress: 0,
                    result_url: None,
                    error: Some(why),
                    assets: None,
                }),
                Ok(crate::providers::ImageJobPoll::Done(output)) => {
                    let default_aws = crate::config::AwsConfig::default();
                    let aws = presenting.map_or(&default_aws, |p| &p.router.config.aws);
                    match keep_late_image(db, secrets_key, aws, tenant_bucket(mode, presenting), model3d_store, &gen, output).await {
                        Ok(assets) => Some(PollOutcome {
                            status: GenerationStatus::Completed,
                            progress: 100,
                            result_url: assets.first().map(|a| a.url.clone()),
                            error: None,
                            assets: Some(serde_json::json!({ "assets": assets })),
                        }),
                        // Its bucket is down and litegen's store may not stand
                        // in: the image waits for it, up to the maximum age.
                        Err(reason) => {
                            if over_age {
                                reap_generation(db, &gen.id, &format!("the image finished but could not be kept: {reason}"), notify).await;
                            } else {
                                warn!(generation_id = %gen.id, reason = %reason, "poller: finished image has nowhere to be kept yet, will retry");
                            }
                            return;
                        }
                    }
                }
                Err(e) => {
                    handle_poll_error(db, &gen, &e, over_age, notify).await;
                    return;
                }
            }
        }
        other => {
            // Only video, 3D and late images are async; a row of any other
            // kind still active here lost its write, and past max age it is
            // reaped rather than skipped forever.
            if over_age {
                warn!(generation_id = %gen.id, media_type = %other, "poller: a row with no async provider is past max age, reaping");
                reap_generation(db, &gen.id, "no async provider drives this generation", notify).await;
            } else {
                warn!(generation_id = %gen.id, media_type = %other, "poller: no async provider for media type, skipping");
            }
            return;
        }
    };
    let Some(outcome) = outcome else { return };

    let is_terminal = matches!(
        outcome.status,
        GenerationStatus::Completed | GenerationStatus::Failed | GenerationStatus::Cancelled
    );

    // A row that is reachable and polling cleanly but still hasn't reached a
    // terminal state after MAX_ACTIVE_AGE is treated as stuck and reaped.
    if !is_terminal && over_age {
        warn!(generation_id = %gen.id, "poller: still non-terminal past max age, reaping");
        reap_generation(db, &gen.id, "timed out: no terminal status within max active age", notify).await;
        return;
    }
    let completed_at = if is_terminal {
        Some(chrono::Utc::now())
    } else {
        None
    };

    let status_str = outcome.status.to_string();
    // ONE guarded, atomic write: status + result_url + assets together, and
    // only while the row is still in flight. `GET /v1/models3d/{id}` is the
    // other terminal observer and the SDK polls it faster than this loop
    // ticks, so an unguarded write here would overturn a decided outcome
    // (resurrect a cancel, revert a completed row to `processing`) and a
    // split write could leave a row `completed` with no mesh.
    let write = match db.update_generation_if_active(
        &gen.id,
        &status_str,
        outcome.progress as i32,
        outcome.result_url.as_deref(),
        outcome.error.as_deref(),
        completed_at,
        outcome.assets.as_ref(),
    ).await {
        Ok(w) => w,
        Err(e) => {
            warn!(generation_id = %gen.id, error = %e, "poller: update_generation_if_active failed");
            return;
        }
    };
    // The outcome is written (or lost to another observer's): the claim
    // has done its job, and releasing it now frees a row this write did
    // not settle for the next tick.
    drop(delivery_claim);
    if !write.owns_outcome() {
        // The other observer terminalised this row between this tick's claim
        // of it and now. It owns the log update and the webhook; doing
        // either here would duplicate them.
        info!(generation_id = %gen.id, "poller: row already terminal, leaving it to the observer that wrote it");
        return;
    }
    // This tick read the row, so a row gone now went with its org or app,
    // deleted while the job was delivered: what the delivery stored is
    // recorded for deletion (migration 031).
    if write == crate::db::GenerationWrite::Missing && is_terminal {
        crate::proxy::tenant_files::record_files_of_a_vanished_generation(
            &**db, &gen.id, gen.org_id.as_deref(), gen.app_id.as_deref(), outcome.result_url.as_deref(), outcome.assets.as_ref(),
        )
        .await;
    }

    // The submit handler logged this request `pending` under the same id;
    // move that row to the outcome too, or `/v1/logs` reads `pending`
    // forever. Best-effort: the generation row above is the source of truth.
    if is_terminal {
        settle_terminal(db, &gen.id, &status_str, outcome.error.as_deref()).await;
        forget_router_job(presenting, &gen.id).await;
    }

    info!(
        generation_id = %gen.id,
        status = %status_str,
        progress = %outcome.progress,
        "poller: updated generation status"
    );

    // Dispatch webhook if terminal and the key has a webhook_url. Reaching
    // here means THIS observer wrote the terminal row (`wrote` above), so
    // the delivery fires exactly once whichever path won the race.
    if is_terminal {
        // The webhook payload must carry the assets the same row now has:
        // building it from the pre-poll snapshot with `..gen` shipped
        // `metadata: None`, so a webhook consumer got `result_url` and no
        // preview/polycount while `GET /v1/generations/{id}` had both.
        let metadata = outcome.assets.clone().or_else(|| gen.metadata.clone());
        let updated_gen = crate::types::Generation {
            status: outcome.status,
            progress: outcome.progress as i32,
            result_url: outcome.result_url,
            error_message: outcome.error,
            completed_at,
            metadata,
            ..gen
        };
        dispatch_terminal_webhook(db, wh_client, mode, updated_gen, presenting.cloned()).await;
    }
}

/// The job has ended, by this replica's own terminal write: if this replica's
/// router took its submit, the router lets it go now. A client's poll then
/// answers from the row, as on any other replica, and the map holds no job
/// (and no provider instance) that has ended. The router also lets any job go
/// past its maximum age.
async fn forget_router_job(presenting: Option<&crate::access::present::Presenting>, id: &str) {
    if let Some(presenting) = presenting {
        presenting.router.forget_video_job(id).await;
        presenting.router.forget_model3d_job(id).await;
    }
}

/// Whose this deployment's app buckets are (`handlers::tenant_bucket`): by the
/// poller's mode, with the tests' switch read from the router's config when
/// the poller has one.
fn tenant_bucket(mode: crate::config::Mode, presenting: Option<&crate::access::present::Presenting>) -> crate::api::handlers::TenantBucket {
    crate::api::handlers::tenant_bucket(mode, presenting.map(|p| p.router.config.as_ref()))
}

/// A late image's files, kept where the call would have kept them: the app's
/// own bucket, else litegen's store, at `{prefix}/{id}/image_{i}.{format}`.
async fn keep_late_image(
    db: &Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    aws: &crate::config::AwsConfig,
    tenant: crate::api::handlers::TenantBucket,
    litegen_store: &Arc<dyn crate::proxy::storage::ImageStorage>,
    gen: &crate::types::Generation,
    mut output: crate::providers::GenerationOutput,
) -> Result<Vec<crate::types::GenerationAsset>, String> {
    let (store, prefix) = match gen.app_id.as_deref() {
        Some(app_id) => crate::api::handlers::app_store_for_writing(db, secrets_key, aws, tenant, app_id)
            .await?
            .unwrap_or_else(|| (litegen_store.clone(), None)),
        None => (litegen_store.clone(), None),
    };
    let root = prefix.as_deref().unwrap_or(crate::proxy::storage::IMAGE_RESULT_PATH_PREFIX).trim_matches('/').to_string();
    let more = std::mem::take(&mut output.more);
    let mut assets = Vec::with_capacity(1 + more.len());
    for (i, image) in std::iter::once(output).chain(more).enumerate() {
        // The bytes say what they are; an adapter's label can be wrong (L9).
        let content_type = crate::proxy::router::image_content_type(&image.data).map_or_else(|| image.content_type.clone(), str::to_string);
        let format = crate::proxy::storage::image_format(&content_type);
        let key = format!("{root}/{}/image_{i}.{format}", gen.id);
        // Measured first: the bytes then move into the store, never copied.
        let size = image::ImageReader::new(std::io::Cursor::new(&image.data))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        let (len, sha256) = (image.data.len() as u64, crate::proxy::router::sha256_hex(&image.data));
        let url = store
            .put(&key, &bytes::Bytes::from(image.data), &content_type)
            .await
            .map_err(|e| format!("storing image {i}: {e}"))?;
        assets.push(crate::types::GenerationAsset {
            expires_at: None,
            index: i as u32,
            kind: "image".into(),
            format: format.into(),
            url,
            size_bytes: Some(len),
            sha256: Some(sha256),
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
            duration_s: None,
            fps: None,
            has_audio: None,
            kept: true,
        });
    }
    Ok(assets)
}

/// Deliver the terminal-generation webhook for `gen`, if its key has one.
///
/// Extracted from the poller because the poller is no longer the only terminal
/// observer: `GET /v1/models3d/{id}` terminalises a 3D row too, and whenever it
/// won the race the row never came up among the poller's active rows again, so
/// the only dispatch site never ran and the caller got no delivery at all.
/// Both callers dispatch only when their guarded UPDATE actually wrote the row,
/// which is what makes "at most once" hold.
///
/// It reads the job's key first: a key with no `webhook_url` gets nothing,
/// and its job costs that one read (no outbox claim). Otherwise it hands the
/// delivery to this process's dispatcher
/// ([`deliveries`](crate::proxy::webhook::deliveries)) and returns at once: a
/// webhook endpoint's latency must not stall a poll tick or an HTTP response.
/// It runs within its org's share of the dispatcher.
///
/// The delivery is durable (the webhook outbox, migration 029): the guarded
/// terminal write that came before this call already recorded it in
/// `webhook_outbox`, in the same statement, by a trigger on `generations`.
/// The trigger fires where this is called: a move from `pending` or
/// `processing` to `completed`, `failed` or `cancelled`, of a job whose key
/// has a `webhook_url` then, other than a sync image result (an image with
/// no vendor job id, completed by its own request, which calls no webhook).
/// See the migration's header (029, and 032, which replaced the trigger: a
/// key whose `webhook_url` is `""` has none, and a new delivery is due after
/// its first-attempt grace). Here, after the caller settled the job, this
/// replica claims that delivery and sends its first attempt at once
/// ([`Outbox::send_first`]); a retry, or a delivery a replica recorded and
/// never sent (it died), goes out from the outbox's dispatcher on any
/// replica once due, and a stop leaves it due rather than waiting for it. Where none was recorded (a store that keeps no outbox, or
/// a database restored without the trigger, which then warns) the webhook
/// goes out from memory, as before 029: its retries wait in this process,
/// and a graceful stop waits for them within the grace.
///
/// [`Outbox::send_first`]: crate::proxy::webhook::Outbox::send_first
pub(crate) async fn dispatch_terminal_webhook(
    db: &Arc<dyn DatabaseStore>,
    wh_client: &reqwest::Client,
    mode: crate::config::Mode,
    gen: crate::types::Generation,
    presenting: Option<crate::access::present::Presenting>,
) {
    let Some(key_id) = gen.key_id else { return };
    // Only a key with a webhook gets one: the terminal moment of every other
    // key's job costs this one read, and no outbox claim (review 2026-11-15
    // round 2, finding 7).
    let key = match db.get_api_key(&key_id).await {
        Ok(Some(key)) if key.webhook_url.as_deref().is_some_and(|u| !u.is_empty()) => key,
        Ok(Some(_)) => return,
        Ok(None) => {
            warn!(generation_id = %gen.id, key_id = %key_id, "key not found for webhook");
            return;
        }
        Err(e) => {
            warn!(generation_id = %gen.id, error = %e, "failed to lookup key for webhook; a delivery its terminal write recorded is sent once its grace is over");
            return;
        }
    };
    // Who may reach the deployment's network: the deployment's setting, or
    // its default when there is no state to read it from.
    let internal = presenting.as_ref().map(|p| p.router.config.webhooks.internal_targets).unwrap_or_default();
    let db2 = db.clone();
    let wh_client = wh_client.clone();
    let gen_id = gen.id.clone();
    let org = gen.org_id.clone().unwrap_or_else(|| crate::api::middleware::DEFAULT_ORG_ID.to_string());
    let delivery_of = gen.id.clone();

    crate::proxy::webhook::deliveries().spawn(&org, &delivery_of, async move {
        // The outbox's delivery, which the terminal write recorded: its first
        // attempt goes out now, from this task. Only where none was recorded
        // does the webhook go out from memory, below.
        let mut unrecorded = false;
        if db2.keeps_webhook_outbox() {
            let sending = crate::proxy::webhook::SendContext::new(mode, presenting.clone(), wh_client.clone());
            match crate::proxy::webhook::outbox().send_first(&db2, &sending, &gen_id).await {
                crate::proxy::webhook::FirstAttempt::Unrecorded => unrecorded = true,
                crate::proxy::webhook::FirstAttempt::Sent | crate::proxy::webhook::FirstAttempt::LeftToTheOutbox => return,
            }
        }
        // The payload is the row as its terminal write and settlement left it,
        // re-read: the caller's `metadata` and every other part of the row are
        // what `GET /v1/generations/{id}` answers, and a refunded job reads
        // `cost_usd: 0`. The observer's own copy stands in if the read fails.
        let mut gen = match db2.get_generation(&gen_id).await {
            Ok(Some(row)) if row.status.is_terminal() => row,
            _ => gen,
        };
        // The key's own webhook gets the files as that key may open them:
        // signed links in a `signed` app, the file route in a `private` one.
        if let Some(presenting) = presenting {
            use crate::access::present::{FileOwner, Viewer};
            presenting.presenter(&FileOwner::of(&gen), Viewer::Owner).await.present_row(&mut gen).await;
        }
        if unrecorded {
            warn!(
                generation_id = %gen_id,
                "no outbox delivery was recorded for a terminal webhook (the database lacks migration 029's trigger \
                 webhook_outbox_on_terminal); sending it from memory, as before 029, where a crash or a stop loses it"
            );
        }
        let url = key.webhook_url.clone().unwrap_or_default();
        // SSRF re-validation: re-check the URL at dispatch time, for the
        // key's owner now, so a key whose webhook_url predates the
        // create/patch validation, a demoted or departed owner's key, or a
        // host that now resolves to an internal address can't be used as an
        // SSRF vector. Only a key of the deployment's may reach its network
        // (SEC-STWEBHOOK); every other key goes out on a public-only client.
        let inside = crate::proxy::webhook::may_reach_inside(&*db2, mode, internal, key.owner_user_id.as_deref()).await.unwrap_or_else(|e| {
            warn!(generation_id = %gen_id, error = %e, "could not look up a webhook key's owner; holding it to public addresses");
            false
        });
        let wh_client = if inside {
            wh_client
        } else {
            if let Err(reason) = crate::util::ssrf::validate_public_url(&url).await {
                warn!(generation_id = %gen_id, reason = %reason, "skipping webhook dispatch: disallowed url");
                return;
            }
            crate::util::ssrf::public_only_client()
        };
        let secret = key.key_hash.clone();
        let key_id_str = key_id.to_string();
        // SSRF hardening: dispatch with the no-redirect client so a public
        // webhook host can't 3xx-redirect the POST into an internal target.
        if let Err(e) = dispatch_webhook_logged(&wh_client, &url, Some(&secret), &gen, db2, &key_id_str).await {
            warn!(generation_id = %gen_id, error = %e, "webhook dispatch failed");
        }
    });
}

/// Settle a generation's terminal transition, by the observer whose guarded
/// write decided it: its request log takes the outcome, and a job that ended
/// `failed` or `cancelled` gives back what it was billed (L18). Returns the
/// amount refunded.
///
/// Every terminal path calls this — the poller, a reap, `GET /v1/videos/{id}`,
/// `GET /v1/models3d/{id}` and a cancel — and only after winning the write, so
/// a generation is settled once; the refund's own claim keeps it once even so.
pub(crate) async fn settle_terminal(db: &Arc<dyn DatabaseStore>, id: &str, status: &str, error: Option<&str>) -> f64 {
    if let Err(e) = db.update_request_log_status(id, status, error).await {
        warn!(generation_id = %id, error = %e, "failed to settle the request log");
    }
    if status != "failed" && status != "cancelled" {
        return 0.0;
    }
    refund_generation(db, id).await
}

/// Give back what a failed or cancelled generation was billed: to its key's
/// quota, and to every principal's limits it was charged against (recorded
/// on the row at submit as `billing.limits`). The row's cost and its log's
/// go to 0, so `usage`, `/v1/logs` and `/v1/stats` read what was kept.
async fn refund_generation(db: &Arc<dyn DatabaseStore>, id: &str) -> f64 {
    let gen = match db.get_generation(id).await {
        Ok(Some(gen)) if gen.cost_usd > 0.0 => gen,
        Ok(_) => return 0.0,
        Err(e) => {
            warn!(generation_id = %id, error = %e, "refund: could not read the generation");
            return 0.0;
        }
    };
    match db.claim_generation_refund(id, gen.cost_usd).await {
        Ok(true) => {}
        Ok(false) => return 0.0, // refunded already, or never billed
        Err(e) => {
            warn!(generation_id = %id, error = %e, "refund: could not claim it");
            return 0.0;
        }
    }
    if let Some(key_id) = gen.key_id {
        if let Err(e) = db.atomic_charge_tokens(&key_id, -gen.cost_usd).await {
            warn!(generation_id = %id, error = %e, "refund: the key's quota could not be credited");
        }
    }
    let charged: Vec<crate::management::enforce::ChargedLimit> = gen
        .metadata
        .as_ref()
        .and_then(|m| serde_json::from_value(m.get("billing")?.get("limits")?.clone()).ok())
        .unwrap_or_default();
    crate::management::enforce::refund_limits(db, &charged, gen.cost_usd).await;
    info!(generation_id = %id, refunded_usd = gen.cost_usd, "refunded a generation that did not deliver");
    gen.cost_usd
}

/// The key a generation's vendor job is reached with: that of the vendor
/// account the job ran on. A vendor knows a job only on the account that made
/// it; asked on another key it answers 401 or 404, and the poller would fail
/// and refund a job the vendor ran, and billed.
pub(crate) enum JobCredential {
    /// The gateway's own key for the provider.
    Platform,
    /// The org's own stored key for the provider.
    Org(crate::providers::ProviderCredentials),
    /// No key the job may be reached with now. Never stands in for the
    /// gateway's key: the reason is what a reaped row says.
    Unavailable(String),
}

impl JobCredential {
    /// What the registry's `*_provider_for_request` takes: `None` for the
    /// gateway's own instance, else the org's key; `Err` with the reason
    /// when there is no key the job may be reached with.
    pub(crate) fn into_request_credentials(self) -> Result<Option<crate::providers::ProviderCredentials>, String> {
        match self {
            JobCredential::Platform => Ok(None),
            JobCredential::Org(creds) => Ok(Some(creds)),
            JobCredential::Unavailable(why) => Err(why),
        }
    }
}

/// Choose the key `gen`'s vendor job is reached with ([`JobCredential`]), by
/// the account its row records it ran on (`metadata.vendor_account`, written
/// at submit):
///
/// - `"platform"`: the gateway's key, even after the org stores one of its own.
/// - `"org:{id}"` of the row's own org: that org's stored key for the row's
///   provider. A key removed since, or one that can't be read (no secrets
///   key, or a failed lookup, decrypt or parse), is `Unavailable`.
/// - nothing recorded (rows from before the submit recorded it): the org's
///   key if it stores one, else the gateway's. One that can't be read is
///   `Unavailable`. (The poller first gives a brand-new row
///   ACCOUNT_RECORD_GRACE_SECS to get its record: see `poll_row`.)
/// - any other account, another org's included: `Unavailable`.
///
/// `Unavailable` never falls back to the gateway's key, which knows no such
/// job: the poller skips the row, and a cancel leaves the vendor job running.
pub(crate) async fn resolve_job_credential(
    db: &Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    gen: &crate::types::Generation,
) -> JobCredential {
    resolve_job_credential_logging(db, secrets_key, gen, true).await
}

/// [`resolve_job_credential`], warning of a key that can't be read (no
/// secrets key, or a failed lookup, decrypt or parse) only when `loud`, and
/// logging it at debug otherwise: the poller asks about a skipped row every
/// tick, and warns of it at its first skip and at each SKIP_WARNING_EVERY_SECS
/// mark of its age (`poll_row`).
async fn resolve_job_credential_logging(
    db: &Arc<dyn DatabaseStore>,
    secrets_key: Option<[u8; 32]>,
    gen: &crate::types::Generation,
    loud: bool,
) -> JobCredential {
    let unreadable = || {
        JobCredential::Unavailable(format!(
            "timed out: the org's own key for {} could not be read, so litegen could not ask the vendor about this job",
            gen.provider
        ))
    };
    match recorded_vendor_account(gen) {
        Some("platform") => JobCredential::Platform,
        // Nothing recorded: the org's key if it stores one, else the gateway's.
        None => {
            let (Some(org_id), Some(key)) = (gen.org_id.as_deref(), secrets_key) else {
                return JobCredential::Platform;
            };
            match stored_org_credential(db, key, org_id, gen, loud).await {
                Ok(Some(creds)) => JobCredential::Org(creds),
                Ok(None) => JobCredential::Platform,
                Err(()) => unreadable(),
            }
        }
        // The org's own account: the org's key, or none at all. Any other
        // account (another org's, or one litegen doesn't know) gets no key.
        Some(account) => {
            let Some(org_id) = gen.org_id.as_deref().filter(|org| account.strip_prefix("org:") == Some(*org)) else {
                return JobCredential::Unavailable(
                    "this job ran on a vendor account that is neither its org's nor the gateway's, so litegen could not ask the vendor about it".into(),
                );
            };
            let Some(key) = secrets_key else {
                if loud {
                    warn!(generation_id = %gen.id, provider = %gen.provider, "poller: no secrets key is configured to read the org's provider credential");
                } else {
                    tracing::debug!(generation_id = %gen.id, provider = %gen.provider, "poller: no secrets key is configured to read the org's provider credential");
                }
                return unreadable();
            };
            match stored_org_credential(db, key, org_id, gen, loud).await {
                Ok(Some(creds)) => JobCredential::Org(creds),
                Ok(None) => JobCredential::Unavailable(format!(
                    "the org's own key for {} was removed, so litegen could not ask the vendor about this job",
                    gen.provider
                )),
                Err(()) => unreadable(),
            }
        }
    }
}

/// The vendor account `gen`'s row records its job ran on
/// (`metadata.vendor_account`), if the submit has recorded one.
fn recorded_vendor_account(gen: &crate::types::Generation) -> Option<&str> {
    gen.metadata.as_ref().and_then(|m| m.get("vendor_account")).and_then(|v| v.as_str())
}

/// `org_id`'s own stored key for `gen.provider`, decrypted: `Ok(None)` when
/// the org stores none, `Err` when the lookup, the decrypt or the parse
/// failed (each logged here).
async fn stored_org_credential(
    db: &Arc<dyn DatabaseStore>,
    key: [u8; 32],
    org_id: &str,
    gen: &crate::types::Generation,
    // Warn of a failure, else log it at debug (`resolve_job_credential_logging`).
    loud: bool,
) -> Result<Option<crate::providers::ProviderCredentials>, ()> {
    let failed = |what: &str, error: &dyn std::fmt::Display| {
        if loud {
            warn!(generation_id = %gen.id, provider = %gen.provider, error = %error, "poller: the org's provider credential {what}");
        } else {
            tracing::debug!(generation_id = %gen.id, provider = %gen.provider, error = %error, "poller: the org's provider credential {what}");
        }
    };
    let (ct, nonce) = match db.get_org_provider_credential(org_id, &gen.provider).await {
        Ok(Some(sealed)) => sealed,
        Ok(None) => return Ok(None),
        Err(e) => {
            failed("could not be looked up", &e);
            return Err(());
        }
    };
    let plaintext = crate::auth::secrets::decrypt(&key, &ct, &nonce).map_err(|e| failed("could not be decrypted", &e))?;
    let val = serde_json::from_slice::<serde_json::Value>(&plaintext).map_err(|e| failed("is corrupt", &e))?;
    Ok(Some(crate::providers::ProviderCredentials::from_json(&val)))
}

/// Spawn a background task that polls every 5 seconds. The returned
/// JoinHandle can be awaited at shutdown to drain in-flight work; cancellation
/// happens via the `shutdown` future (e.g. tokio-util's CancellationToken).
///
/// Once `shutdown` fires, no new tick and no new row starts; the rows being
/// polled finish (the caller bounds that wait). A panic in a tick, or in one
/// row's poll, is logged and the loop goes on (`crate::supervise`).
pub fn spawn_poller(
    db: Arc<dyn DatabaseStore>,
    registry: Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: crate::config::Mode,
    model3d_store: Arc<dyn crate::proxy::storage::ImageStorage>,
    presenting: Option<crate::access::present::Presenting>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    use futures::FutureExt as _;
    tokio::spawn(async move {
        // One stop, asked both between ticks and before each row of a tick.
        let stop = shutdown.boxed().shared();
        let mut interval = tokio::time::interval(POLL_INTERVAL);
        // A tick that completes 3D jobs (downloads, conversion, uploads) can
        // run far past 5 s; the default `Burst` would then fire every missed
        // tick back to back, re-polling each active row's vendor in a burst.
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // The stop first: after a long tick an overdue tick is ready
                // at once too, and must not start another round of polls.
                biased;
                _ = stop.clone() => {
                    tracing::info!("poller received shutdown signal, exiting loop");
                    return;
                }
                _ = interval.tick() => {
                    let tick = poll_once_until(
                        crate::shared::replica_id(), &db, &registry, secrets_key, mode, &model3d_store, presenting.as_ref(), stop.clone(),
                    );
                    crate::supervise::guarded("a poller tick", tick).await;
                }
            }
        }
    })
}

// ─── Poller integration tests ─────────────────────────────────────────────────

#[cfg(test)]
mod poller_tests;
