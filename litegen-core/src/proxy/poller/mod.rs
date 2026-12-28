use std::collections::hash_map::{Entry, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::task::JoinSet;
use tokio::time::Instant;
use tracing::instrument::WithSubscriber as _;
use tracing::{info, warn};

use crate::access::present::Presenting;
use crate::config::Mode;
use crate::db::DatabaseStore;
use crate::proxy::delivery_lease::Observer;
use crate::proxy::registry::ProviderRegistry;
use crate::proxy::storage::ImageStorage;
use crate::proxy::webhook::dispatch_webhook_logged;
use crate::types::{Generation, GenerationStatus};
use crate::util::shares::{Share, Shares};

mod budget;
mod credentials;
mod row;
mod terminal;
pub(crate) use self::{budget::*, credentials::*, terminal::*};
use row::*;

/// Maximum time a generation may sit in `pending`/`processing` before the
/// poller reaps it as `failed`. Without this, a row that never reports a
/// terminal status — revoked key, purged job, removed provider, missing job id,
/// or an endlessly-retryable upstream error — stays active forever and takes a
/// share of every round's claim (each round takes the rows polled longest ago).
/// Set generously so a genuinely slow provider job is never reaped
/// prematurely.
const MAX_ACTIVE_AGE_SECS: i64 = 2 * 60 * 60; // 2 hours

/// How long a new row of an org may go without its vendor account recorded
/// before the poller reads it as a row from before litegen recorded one. A
/// submit writes the account with the row; a replica of an older version, in
/// an upgrade under way, adds it just after (`resolve_job_credential`).
const ACCOUNT_RECORD_GRACE_SECS: i64 = 60;

/// How often the poller warns of a row it skips for want of a key of the
/// account its job ran on: it warns at its first skip, then at the first poll
/// past each multiple of this in the row's age (on the database's clock), so
/// about once every 10 minutes. The other polls log the skip at debug. The
/// row records the mark it last warned at (`note_poll_skip_warning`), not
/// the process: no mark is missed or warned twice however the polls fall,
/// replicas share it, and a restart repeats none.
const SKIP_WARNING_EVERY_SECS: i64 = 10 * 60;

/// How long the poller waits between two rounds ([`spawn_poller`]).
const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// How long a replica's claim on an active row holds. Each round renews the
/// claims on the rows being polled or delivered, so a replica keeps a row for
/// as long as it is at it; a dead one's rows pass to another replica this long
/// after its last claim or renewal. A row that waited its turn for a third of
/// the hold is re-claimed before it is polled, and skipped if another replica
/// took it once its hold lapsed. No row is ever stranded: a claim only delays
/// the other replicas, never blocks them for good.
pub const POLL_CLAIM_HOLD: chrono::Duration = chrono::Duration::seconds(30);

/// Rows one round claims at most.
const CLAIMED_A_ROUND: u32 = 100;

/// Rows whose vendors are asked at once, in all and of one vendor: a vendor
/// that hangs holds its own turns, an answer budget each, and no other's.
const POLLS_AT_ONCE: usize = 32;
const POLLS_OF_A_VENDOR: usize = 8;

/// How long a row's poll may take once its turn has come: longer than its
/// vendor's answer, its wait for a delivery slot and its delivery (20 minutes)
/// together, which each have a limit of their own.
const ROW_LIMIT: Duration = Duration::from_secs(40 * 60);

/// How long a replica leaves a row it can't ask about ([`Polled::NotMine`]) to
/// the others: long enough that each has had some rounds to take it.
const LEFT_TO_OTHERS: Duration = Duration::from_secs(60);

/// How often the log says of a job that nothing came of its polls, while the
/// reason is the same: a store that is away for an hour would else have a line
/// every [`POLL_INTERVAL`] for each job that waits for it.
const WAITING_SAID_EVERY: Duration = Duration::from_secs(60);

/// What a terminal transition notifies with: the key's webhook, its URLs
/// handed out in the app's access mode when `presenting` is given.
pub(crate) struct Notify<'a> {
    pub wh_client: &'a reqwest::Client,
    pub mode: Mode,
    pub presenting: Option<&'a Presenting>,
}

/// One replica's poller. It asks the vendors about the active jobs this
/// replica claims, and delivers and ends those that finished.
///
/// It works in rounds ([`round`](Self::round)). A round renews the claims on
/// the rows in hand, claims active rows that aren't, the ones polled longest
/// ago first, and starts each on a task of its own. It waits for none of them:
/// a vendor that hangs, or a delivery that takes minutes, holds up its own row
/// and no other.
///
/// A row waits for its [`Turn`] at its vendor, keeps it until the vendor has
/// answered, and then, if its job has finished, waits for one of its org's
/// delivery slots (`delivery_lease`).
pub(crate) struct Poller {
    /// Whom its claims name: this replica.
    claimant: String,
    hold: chrono::Duration,
    /// How long a vendor has to answer each status check.
    answer_budget: Duration,
    /// [`ROW_LIMIT`], which only tests shorten.
    row_limit: Duration,
    observer: Observer,
    db: Arc<dyn DatabaseStore>,
    registry: Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: Mode,
    model3d_store: Arc<dyn ImageStorage>,
    presenting: Option<Presenting>,
    /// A hardened (no-redirect) client, whose connections every webhook this
    /// poller sends shares. In hosted mode it connects only to public
    /// addresses, on every retry.
    wh_client: reqwest::Client,
    /// The turns at the vendors, a share for each.
    turns: Shares,
    rows: Mutex<Rows>,
    /// Set by the stop: a row that gets its turn from then on isn't polled.
    stopping: AtomicBool,
}

/// The rows a poller knows of.
#[derive(Default)]
struct Rows {
    /// The ones it has in hand, by their ids.
    in_hand: HashMap<String, Row>,
    /// The ones it leaves to the other replicas, each until then.
    aside: HashMap<String, Instant>,
    /// What the log was last told of the ones whose polls came to nothing.
    waiting: HashMap<String, Waiting>,
}

/// A job whose polls come to nothing.
struct Waiting {
    why: String,
    /// When the log was last told.
    said: Instant,
    /// How many polls came to nothing since.
    since: u32,
}

impl Rows {
    /// Whether the log is to be told now that nothing came of a poll of job `id`, and of how many since it last was: at the
    /// first, then once a minute, and when it is for another reason than before.
    fn say_it_waits(&mut self, id: &str, why: &str) -> Option<u32> {
        let now = Instant::now();
        let told = self.waiting.get_mut(id).filter(|told| told.why == why);
        if let Some(told) = told {
            told.since += 1;
            if now.duration_since(told.said) < WAITING_SAID_EVERY {
                return None;
            }
            told.said = now;
            return Some(std::mem::take(&mut told.since));
        }
        self.waiting.insert(id.to_string(), Waiting { why: why.to_string(), said: now, since: 0 });
        Some(1)
    }
}

struct Row {
    provider: String,
    at: Stage,
}

#[derive(PartialEq)]
enum Stage {
    /// Waiting for its turn. Its claim is not renewed, so another replica that
    /// has a turn free may take it once the claim lapses.
    Waiting,
    /// Its vendor is being asked.
    Asking,
    /// Its vendor has answered.
    Answered,
}

/// A row in a poller's hand: taken out again however its task ends.
struct InHand {
    poller: Arc<Poller>,
    id: String,
}

impl Drop for InHand {
    fn drop(&mut self) {
        self.poller.rows().in_hand.remove(&self.id);
    }
}

/// A row's turn at its vendor, which is over once this is dropped.
pub(crate) struct Turn {
    poller: Arc<Poller>,
    id: String,
    _slot: Share,
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.poller.at(&self.id, Stage::Answered);
    }
}

/// When a round claimed its rows, and what the database's clock said then: a
/// row's age is judged on that clock, which stamped its `created_at`, never
/// on this replica's own, which may be off. It is read once a round and
/// carried forward on this process's monotonic clock.
#[derive(Clone, Copy)]
struct Claimed {
    at: Instant,
    db_now: chrono::DateTime<chrono::Utc>,
}

impl Claimed {
    /// How old `gen` is now.
    fn age_of(&self, gen: &Generation) -> Age {
        let since = chrono::Duration::from_std(self.at.elapsed()).unwrap_or_else(|_| chrono::Duration::zero());
        Age { secs: (self.db_now + since - gen.created_at).num_seconds() }
    }
}

/// A row's age, on the database's clock.
#[derive(Clone, Copy)]
struct Age {
    secs: i64,
}

impl Age {
    /// Whether it is past the age at which a row that can't advance is reaped.
    fn over(self) -> bool {
        self.secs > MAX_ACTIVE_AGE_SECS
    }

    /// Whether it may still be waiting for its vendor account.
    fn just_made(self) -> bool {
        self.secs < ACCOUNT_RECORD_GRACE_SECS
    }

    /// The multiple of [`SKIP_WARNING_EVERY_SECS`] it has passed.
    fn skip_mark(self) -> i64 {
        self.secs.max(0) / SKIP_WARNING_EVERY_SECS
    }
}

impl Poller {
    fn new(
        claimant: &str,
        db: Arc<dyn DatabaseStore>,
        registry: Arc<ProviderRegistry>,
        secrets_key: Option<[u8; 32]>,
        mode: Mode,
        model3d_store: Arc<dyn ImageStorage>,
        presenting: Option<Presenting>,
    ) -> Self {
        Self {
            claimant: claimant.to_string(),
            hold: POLL_CLAIM_HOLD,
            answer_budget: STATUS_ANSWER_BUDGET,
            row_limit: ROW_LIMIT,
            observer: Observer::POLLER,
            db,
            registry,
            secrets_key,
            mode,
            model3d_store,
            presenting,
            wh_client: crate::proxy::webhook::webhook_client(mode),
            turns: Shares::new(POLLS_AT_ONCE, POLLS_OF_A_VENDOR),
            rows: Mutex::default(),
            stopping: AtomicBool::new(false),
        }
    }

    fn rows(&self) -> MutexGuard<'_, Rows> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Row `id`, if it is still in hand, is at `stage`.
    fn at(&self, id: &str, stage: Stage) {
        if let Some(row) = self.rows().in_hand.get_mut(id) {
            row.at = stage;
        }
    }

    /// What the files of generation `id` are called ([`ProxyRouter::file_names`](crate::proxy::router::ProxyRouter)). A
    /// poller without a router is a test's: its names are its own.
    fn file_names(&self, id: &str, medium: &str, path_prefix: Option<&str>) -> crate::store::FileNames {
        match &self.presenting {
            Some(with) => with.router.file_names(id, medium, path_prefix),
            None => crate::store::FileNames::of(id, medium, path_prefix, &crate::access::signing::LinkSigner::from_secrets_key(None)),
        }
    }

    fn notify(&self) -> Notify<'_> {
        Notify { wh_client: &self.wh_client, mode: self.mode, presenting: self.presenting.as_ref() }
    }

    /// One round: up to [`CLAIMED_A_ROUND`] active rows that nobody holds are
    /// claimed, and each starts on a task in `tasks`. With several replicas a
    /// job's vendor is so asked about it once a round, not once per replica.
    /// The rows polled longest ago go first (a new one counts from its
    /// creation), so with more active rows than that each is polled at least
    /// once every `ceil(active / 100)` rounds.
    async fn round(self: &Arc<Self>, tasks: &mut JoinSet<()>) {
        while tasks.try_join_next().is_some() {}
        self.renew_claims().await;
        let pass_over = self.pass_over();
        let claimed = match self.db.claim_active_generations(CLAIMED_A_ROUND, &self.claimant, self.hold, &pass_over).await {
            Ok(claimed) => claimed,
            Err(e) => {
                warn!(error = %e, "poller: failed to claim active generations");
                return;
            }
        };
        if claimed.is_empty() {
            return;
        }
        let db_now = self.db.clock_now().await.unwrap_or_else(|e| {
            warn!(error = %e, "poller: could not read the database's clock; judging ages on this replica's");
            chrono::Utc::now()
        });
        let when = Claimed { at: Instant::now(), db_now };
        for gen in claimed {
            match self.rows().in_hand.entry(gen.id.clone()) {
                Entry::Vacant(row) => row.insert(Row { provider: gen.provider.clone(), at: Stage::Waiting }),
                // Its task goes on. (Only a test's store, which makes no
                // claims, hands out a row that was to be passed over.)
                Entry::Occupied(_) => continue,
            };
            let in_hand = InHand { poller: self.clone(), id: gen.id.clone() };
            tasks.spawn(self.clone().poll(gen, in_hand, when).with_current_subscriber());
        }
    }

    /// What a round's claim passes over: the rows in hand, the rows left to
    /// the other replicas, and the vendors that have a whole round's rows
    /// waiting for an answer already, so that a vendor that hangs can't have
    /// its rows take every claim.
    fn pass_over(&self) -> crate::db::PassOver {
        let mut rows = self.rows();
        let now = Instant::now();
        rows.aside.retain(|_, until| *until > now);
        // One that isn't said again has ended, or another replica asks about it.
        rows.waiting.retain(|_, told| now.duration_since(told.said) < 3 * WAITING_SAID_EVERY);
        let mut unanswered: HashMap<&str, usize> = HashMap::new();
        for row in rows.in_hand.values().filter(|row| row.at != Stage::Answered) {
            *unanswered.entry(&row.provider).or_default() += 1;
        }
        crate::db::PassOver {
            providers: unanswered.into_iter().filter(|(_, n)| *n >= CLAIMED_A_ROUND as usize).map(|(p, _)| p.to_string()).collect(),
            ids: rows.in_hand.keys().chain(rows.aside.keys()).cloned().collect(),
        }
    }

    /// Renew the claims on the rows being polled or delivered, so another
    /// replica never polls a row this one still is.
    async fn renew_claims(&self) {
        let ids: Vec<String> = self.rows().in_hand.iter().filter(|(_, row)| row.at != Stage::Waiting).map(|(id, _)| id.clone()).collect();
        if let Err(e) = self.db.renew_poll_claims(&self.claimant, &ids, self.hold).await {
            warn!(error = %e, rows = ids.len(), "poller: could not renew the claims on the rows being polled");
        }
    }

    fn renew_every(&self) -> Duration {
        (self.hold.to_std().unwrap_or_default() / 3).max(Duration::from_millis(1))
    }

    /// Until no row is in hand, keeping the claims on those that are.
    async fn finish(&self, tasks: &mut JoinSet<()>) {
        let mut renewals = tokio::time::interval_at(Instant::now() + self.renew_every(), self.renew_every());
        renewals.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                done = tasks.join_next() => if done.is_none() { return },
                _ = renewals.tick() => self.renew_claims().await,
            }
        }
    }

    /// One round, and every row it claimed to its end.
    async fn run_once(self: Arc<Self>) {
        let mut tasks = JoinSet::new();
        self.round(&mut tasks).await;
        self.finish(&mut tasks).await;
    }

    /// One row: its turn at its vendor, its poll, and what becomes of this
    /// replica's claim on it.
    async fn poll(self: Arc<Self>, gen: Generation, in_hand: InHand, claimed: Claimed) {
        let id = in_hand.id.as_str();
        let turn = Turn { poller: self.clone(), id: id.to_string(), _slot: self.turns.take(&gen.provider).await };
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        // A row that waited this long may have passed its hold and been taken
        // by another replica, or have ended (a client's poll): 0 rows
        // re-claimed means it is not this replica's to poll any more. A
        // database error polls it all the same; its writes are guarded.
        if claimed.at.elapsed() > self.renew_every() {
            match self.db.renew_poll_claims(&self.claimant, std::slice::from_ref(&in_hand.id), self.hold).await {
                Ok(0) => {
                    info!(generation_id = %id, "poller: this generation was taken by another replica or ended while it waited; skipping it");
                    return;
                }
                Ok(_) => {}
                Err(e) => warn!(generation_id = %id, error = %e, "poller: could not re-claim a generation that waited; polling it all the same"),
            }
        }
        self.at(id, Stage::Asking);
        let age = claimed.age_of(&gen);
        let asking = Asking::by_poller(self.answer_budget, turn);
        // Its vendor is asked on the key the submit recorded.
        let key = crate::providers::JobKey::of_row(&gen);
        let polled = std::panic::AssertUnwindSafe(key.scope(poll_row(&self, &gen, age, &asking)));
        let polled = futures::FutureExt::catch_unwind(polled);
        // Given up, the row is in nobody's hand, and is polled again once this
        // replica's claim on it lapses.
        let Some(polled) = crate::supervise::within(self.row_limit, &format!("the poll of generation {id}"), polled).await else { return };
        match polled {
            Ok(Polled::Asked) => {}
            Ok(Polled::StoodAside) => self.give_back(id).await,
            Ok(Polled::NotMine) => {
                self.rows().aside.insert(id.to_string(), Instant::now() + LEFT_TO_OTHERS);
                self.give_back(id).await;
            }
            // A panic polling one row (an adapter, a rehost, a delivery) is
            // that row's alone.
            Err(payload) => {
                tracing::error!(generation_id = %id, panic = %crate::supervise::panic_text(&*payload), "poller: polling this generation panicked");
                // A row that panics on every poll would never reach a terminal
                // status: past the maximum age it is failed like a stuck one
                // (refunded, its webhook sent). A younger one is tried again.
                if age.over() {
                    reap_generation(&self.db, &gen, "polling this generation kept failing inside litegen".into(), &self.notify(), None).await;
                }
            }
        }
    }

    /// Give up the claim on row `id`: whichever replica's round comes next may
    /// take it. A claim that held until a moment ago has lapsed, and the row
    /// keeps its place among the ones polled longest ago. (Until just now would
    /// still be a claim for the rest of this millisecond, which is as finely as
    /// SQLite tells the time.)
    async fn give_back(&self, id: &str) {
        if let Err(e) = self.db.renew_poll_claims(&self.claimant, &[id.to_string()], chrono::Duration::milliseconds(-1)).await {
            warn!(generation_id = %id, error = %e, "poller: could not give a generation back; another replica takes it once the claim lapses");
        }
    }
}

/// One round of this replica's poller, and the rows it claimed to their ends
/// (tests drive it directly). Webhooks carry the files' URLs as `presenting`
/// hands them out (`docs/storage-access.md`), or as they were stored.
pub async fn poll_once_presenting(
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: Mode,
    model3d_store: &Arc<dyn ImageStorage>,
    presenting: Option<&Presenting>,
) {
    poll_once_as(crate::shared::replica_id(), db, registry, secrets_key, mode, model3d_store, presenting).await
}

/// [`poll_once_presenting`] by `claimant`: tests give each simulated replica
/// an id of its own.
pub async fn poll_once_as(
    claimant: &str,
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: Mode,
    model3d_store: &Arc<dyn ImageStorage>,
    presenting: Option<&Presenting>,
) {
    let poller = Poller::new(claimant, db.clone(), registry.clone(), secrets_key, mode, model3d_store.clone(), presenting.cloned());
    Arc::new(poller).run_once().await
}

/// [`poll_once_presenting`], its webhooks with the URLs as they were stored.
#[cfg(test)]
pub(crate) async fn poll_once(
    db: &Arc<dyn DatabaseStore>,
    registry: &Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: Mode,
    model3d_store: &Arc<dyn ImageStorage>,
) {
    poll_once_presenting(db, registry, secrets_key, mode, model3d_store, None).await
}

/// Spawn the background poller: a round at once, and then one every
/// [`POLL_INTERVAL`].
///
/// Once `shutdown` fires, no new round and no new row starts, and the task
/// ends when the rows being polled and delivered are done. The caller bounds
/// that wait; aborting the task cuts them. A panic in a round, or in one
/// row's poll, is logged and the loop goes on (`crate::supervise`).
pub fn spawn_poller(
    db: Arc<dyn DatabaseStore>,
    registry: Arc<ProviderRegistry>,
    secrets_key: Option<[u8; 32]>,
    mode: Mode,
    model3d_store: Arc<dyn ImageStorage>,
    presenting: Option<Presenting>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let poller = Arc::new(Poller::new(crate::shared::replica_id(), db, registry, secrets_key, mode, model3d_store, presenting));
    tokio::spawn(async move {
        let mut shutdown = std::pin::pin!(shutdown);
        // Dropped with this task, and its rows with it.
        let mut tasks = JoinSet::new();
        let mut rounds = tokio::time::interval(POLL_INTERVAL);
        // After a round the database held up, wait the interval out: the
        // default `Burst` would fire every missed round back to back.
        rounds.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // The stop first: a round that is due as well must not start.
                biased;
                () = &mut shutdown => break,
                _ = rounds.tick() => {
                    crate::supervise::Loop::POLLER.round(poller.round(&mut tasks)).await;
                }
            }
        }
        info!("the poller got the stop signal: it finishes the rows in hand and claims no other");
        poller.stopping.store(true, Ordering::SeqCst);
        poller.finish(&mut tasks).await;
    })
}

// ─── Poller integration tests ─────────────────────────────────────────────────

#[cfg(test)]
mod poller_tests;
