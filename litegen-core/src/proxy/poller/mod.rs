use std::sync::Arc;
use futures::StreamExt;
use tracing::{info, warn};

use crate::db::DatabaseStore;
use crate::proxy::registry::ProviderRegistry;
use crate::providers::VideoGenerationHandle;
use crate::proxy::webhook::dispatch_webhook_logged;
use crate::types::GenerationStatus;

mod budget;
mod credentials;
mod row;
mod terminal;
pub(crate) use self::{terminal::*, credentials::*, budget::*};
use row::*;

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
