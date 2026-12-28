//! Who delivers a finished job: downloads what its vendor made, converts a 3D
//! job's files, and stores them. A delivery takes a slot of this process's
//! ([`delivery_slots`], [`video_delivery_slots`]; a check of links takes
//! none), of which each org has a share, and then a lease on the generation's
//! row that every process respects, so the client's poll and the poller never
//! deliver the same job twice. Server state (the database); the delivery
//! itself is model3d_deliver.rs
//! (docs/superpowers/specs/2026-11-07-engine-boundary-design.md D3), and
//! keeping a video is `proxy::router::rehost_video`.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::time::Instant;

use crate::db::DatabaseStore;
use crate::util::shares::{Share, Shares};

/// How long a delivery's lease holds the other observers off, counted from
/// its last renewal. The claim renews it for as long as it is held
/// ([`DeliveryClaim`]), so it lapses only on a holder that died or lost the
/// database: the job then waits this long for its next observer. Every
/// observer uses this one length, since a lease is judged by its own.
pub const DELIVERY_LEASE: chrono::Duration = chrono::Duration::minutes(3);

/// How long one delivery may take in all, counted from its claim: every
/// download, conversion and upload of the job's files. One that takes longer
/// is stopped and tried again at a later poll, as any delivery that failed
/// is. So a bucket or a CDN that is slow with one job's files holds a slot
/// this long at most.
pub const DELIVERY_LIMIT: Duration = Duration::from_secs(20 * 60);

/// The work a delivery's lease is recorded under, `metadata.leases.delivery`.
const DELIVERY_WORK: &str = "delivery";

/// The 3D deliveries this process runs at once, by either observer: how many
/// jobs' files are on their way in or out. What takes far more memory, to read
/// and convert them, they do in turns, with the other heavy work
/// (`model3d_deliver::deliver_poll`). So there are as many slots on a small
/// machine, and one org's slow bucket holds up nobody else's jobs there either.
pub fn delivery_slots() -> &'static Arc<Shares> {
    static SLOTS: OnceLock<Arc<Shares>> = OnceLock::new();
    SLOTS.get_or_init(|| shared_by_orgs(delivery_slot_count()))
}

/// How many [`delivery_slots`] there are: the cores, three or four.
pub fn delivery_slot_count() -> usize {
    std::thread::available_parallelism().map_or(3, |n| n.get()).clamp(3, 4)
}

/// Finished videos and late images this process keeps at once, by either
/// observer. A video streams to disk and then to the store a chunk at a time,
/// so this bounds bandwidth, and the bytes of what vendors hand over whole
/// (Bedrock, up to 1 GiB each), rather than memory per download.
pub const VIDEO_DELIVERY_SLOTS: usize = 8;

/// The [`VIDEO_DELIVERY_SLOTS`]: apart from the 3D ones, so a burst of
/// finished videos never holds up a 3D delivery, nor the other way round.
pub fn video_delivery_slots() -> &'static Arc<Shares> {
    static SLOTS: OnceLock<Arc<Shares>> = OnceLock::new();
    SLOTS.get_or_init(|| shared_by_orgs(VIDEO_DELIVERY_SLOTS))
}

/// `slots` delivery slots, of which one org's jobs may hold three quarters.
/// However slow one org's bucket or vendor is, the others' finished jobs have
/// the rest.
fn shared_by_orgs(slots: usize) -> Arc<Shares> {
    Arc::new(Shares::new(slots, slots * 3 / 4))
}

/// An observer of jobs, and how it claims a delivery.
#[derive(Debug, Clone, Copy)]
pub struct Observer {
    /// The name its leases are recorded under.
    name: &'static str,
    /// How long it waits for a slot, and then stands aside.
    slot_wait: Duration,
    /// [`DELIVERY_LEASE`] and [`DELIVERY_LIMIT`], which only tests shorten.
    lease: chrono::Duration,
    limit: Duration,
}

impl Observer {
    /// The client's `GET /v1/models3d/{id}` or `GET /v1/videos/{id}`. It waits
    /// a moment for a slot, so one that is only briefly busy still answers the
    /// poll that saw the job finish. Then it says the job is still processing:
    /// a client polls again, and the poller delivers a job no client could.
    pub const CLIENT: Self = Self { name: "client", slot_wait: Duration::from_secs(2), lease: DELIVERY_LEASE, limit: DELIVERY_LIMIT };

    /// The background poller. Past its wait it gives the job back, so that a
    /// replica with a slot free may have it, and a later round asks again.
    pub const POLLER: Self = Self { name: "poller", slot_wait: Duration::from_secs(30), lease: DELIVERY_LEASE, limit: DELIVERY_LIMIT };

    #[cfg(test)]
    pub(crate) fn waiting(self, slot_wait: Duration) -> Self {
        Self { slot_wait, ..self }
    }

    #[cfg(test)]
    pub(crate) fn leasing(self, lease: chrono::Duration, limit: Duration) -> Self {
        Self { lease, limit, ..self }
    }
}

/// A job whose delivery an observer asks for.
#[derive(Clone, Copy)]
pub struct Delivery<'a> {
    pub db: &'a Arc<dyn DatabaseStore>,
    pub id: &'a str,
    /// The org it is made for, one of whose slots its delivery takes. A row
    /// that names none is the default org's.
    pub org_id: Option<&'a str>,
}

/// The right to deliver one finished job: the lease on its row and, unless
/// the job only has its links checked ([`DeliveryGate::links_only`]), a
/// delivery slot of its org's.
///
/// Hold it until the observation's outcome is written, then drop it. The
/// lease is renewed every third of its length for as long as the claim is
/// held, whatever the delivery is at (a download in the vendor's adapter, a
/// conversion, an upload), but no longer than the whole delivery may take
/// ([`in_time`]). Dropping the claim frees the slot and gives the lease back:
/// a no-op once the row is settled, and otherwise (a store that failed, a stop,
/// a write that did not land) what lets the next observer deliver at once
/// rather than after [`DELIVERY_LEASE`]. Dropping it before the write would let
/// a second observer deliver in between.
///
/// Both wait for a conversion that is still running ([`Self::hold`]).
pub struct DeliveryClaim {
    /// The holder recorded on the lease: the observer and a token of its own,
    /// so two observers in one process exclude each other too. `None` when no
    /// lease was taken (the store could not be asked).
    holder: Option<String>,
    /// When the delivery's time is up.
    until: Instant,
    hold: Arc<DeliveryHold>,
}

impl DeliveryClaim {
    /// What work that nothing can stop keeps until it ends: a conversion runs
    /// on when its delivery is dropped (its time ran out, or litegen stops).
    /// Were the slot free and the lease given back meanwhile, the next observer
    /// would download the same files and convert them beside it.
    pub fn hold(&self) -> Arc<DeliveryHold> {
        self.hold.clone()
    }
}

/// A delivery's slot and its lease, which go back once nobody holds this.
pub struct DeliveryHold {
    /// `None` for a check of links, which holds no bytes.
    _slot: Option<Share>,
    /// Gone with the hold, which is how the lease's keeper ([`keep_lease`])
    /// learns of it: nothing in that task holds it.
    _lease: tokio::sync::oneshot::Sender<()>,
}

/// A delivery that took longer than [`DELIVERY_LIMIT`], and was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("it took more than {} minutes", DELIVERY_LIMIT.as_secs() / 60)]
pub struct OutOfTime;

/// `work`, a part of the delivery `claim` is for, if it ends within what is
/// left of the delivery's time; it is dropped when that runs out. Without a
/// claim (a job that keeps nothing) nothing is stored, and nothing is timed.
pub async fn in_time<T>(claim: Option<&DeliveryClaim>, work: impl std::future::Future<Output = T>) -> Result<T, OutOfTime> {
    match claim {
        Some(claim) => tokio::time::timeout_at(claim.until, work).await.map_err(|_| OutOfTime),
        None => Ok(work.await),
    }
}

tokio::task_local! {
    /// Set once the client's poll running in this task goes for its job's
    /// delivery ([`client_poll`]).
    static DELIVERS: Arc<std::sync::atomic::AtomicBool>;
}

/// Run a client's `poll` of a job, on a task of its own. The first poll to see
/// its job finished claims the delivery, and then goes on to its end though
/// the client hangs up: the client's next poll finds the job completed, and
/// nobody downloads its files twice. Before that a client that hangs up ends
/// its poll, as any request: nobody waits for the vendor's answer. The task
/// keeps the request's span.
///
/// A stop cuts a poll still running when its grace ends, as it cuts a billed
/// request ([`cut_at_stop`](crate::shutdown::cut_at_stop)): its claim goes with
/// it, and another replica delivers the job. `None` then, and when the poll
/// panicked.
pub async fn client_poll<T: Send + 'static>(poll: impl std::future::Future<Output = T> + Send + 'static) -> Option<T> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tracing::Instrument;
    let delivers = Arc::new(AtomicBool::new(false));
    // Dropped with this future, when the client hangs up.
    let (_client, gone) = tokio::sync::oneshot::channel::<()>();
    let polling = {
        let poll = DELIVERS.scope(delivers.clone(), poll);
        async move {
            let mut poll = std::pin::pin!(poll);
            tokio::select! {
                biased;
                polled = &mut poll => return Some(polled),
                _ = gone => {}
            }
            if delivers.load(Ordering::SeqCst) {
                Some(poll.await)
            } else {
                None
            }
        }
    };
    match tokio::spawn(crate::shutdown::cut_at_stop(polling.instrument(tracing::Span::current()))).await {
        Ok(polled) => polled.flatten(),
        Err(e) => {
            tracing::error!(error = %e, "a client's poll of a job failed");
            None
        }
    }
}

/// Claim the delivery of a finished 3D job for `observer`. `None` when another
/// observer has it, or when no slot of its org's comes free within the
/// observer's wait: report [`stand_aside`](super::model3d_deliver::stand_aside)
/// instead of delivering.
///
/// A store that cannot be asked does not stop a delivery: the terminal write
/// is guarded either way, so the worst case is the duplicate work the lease
/// exists to save.
pub async fn claim_delivery(job: Delivery<'_>, observer: Observer) -> Option<DeliveryClaim> {
    claim_from(delivery_slots(), job, observer).await
}

/// Claim the keeping of a finished video or late image for `observer`, from
/// the [`video_delivery_slots`]; as [`claim_delivery`] otherwise. The lease is
/// the same record: a row is of one kind.
pub async fn claim_file_delivery(job: Delivery<'_>, observer: Observer) -> Option<DeliveryClaim> {
    claim_from(video_delivery_slots(), job, observer).await
}

async fn claim_from(slots: &Shares, job: Delivery<'_>, observer: Observer) -> Option<DeliveryClaim> {
    let org = job.org_id.unwrap_or(crate::api::middleware::DEFAULT_ORG_ID);
    let slot = tokio::time::timeout(observer.slot_wait, slots.take(org)).await.ok()?;
    lease(job, observer, Some(slot)).await
}

/// The delivery another observer may be at: what an end that didn't see the
/// job end itself (a cancel, a reap) leaves the job to. A delivery held through
/// `own` is no other's.
pub fn delivery_of_another(own: Option<&DeliveryClaim>) -> crate::db::LeasedWork<'_> {
    crate::db::LeasedWork { work: DELIVERY_WORK, claimant: own.and_then(|c| c.holder.as_deref()).unwrap_or_default(), ttl: DELIVERY_LEASE }
}

/// The delivery's lease for `observer`, the claim holding `slot` if it took
/// one; `None` when another observer holds the lease, or the job has ended.
async fn lease(job: Delivery<'_>, observer: Observer, slot: Option<Share>) -> Option<DeliveryClaim> {
    // Before the lease is asked for: one granted to a poll that is dropped
    // meanwhile would be nobody's until it lapsed.
    let _ = DELIVERS.try_with(|delivers| delivers.store(true, std::sync::atomic::Ordering::SeqCst));
    let until = Instant::now() + observer.limit;
    let holder = format!("{}:{}", observer.name, uuid::Uuid::new_v4());
    let (held, let_go) = tokio::sync::oneshot::channel();
    let hold = Arc::new(DeliveryHold { _slot: slot, _lease: held });
    match job.db.lease_generation_work(job.id, DELIVERY_WORK, &holder, observer.lease).await {
        Ok(true) => {
            // Tracked: a stop that cuts a delivery waits for its lease to go
            // back, so another replica delivers the job at its next round.
            crate::shutdown::spawn_tracked(keep_lease(job.db.clone(), job.id.to_string(), holder.clone(), observer.lease, until, let_go));
            Some(DeliveryClaim { holder: Some(holder), until, hold })
        }
        Ok(false) => None,
        Err(e) => {
            tracing::warn!(generation_id = %job.id, error = %e, "could not lease a delivery; delivering unleased");
            Some(DeliveryClaim { holder: None, until, hold })
        }
    }
}

/// Renew `holder`'s lease on job `id`'s delivery until nobody holds it
/// ([`DeliveryHold`]), and then give it back. One task does both, one after the
/// other: a renewal still under way when the hold goes can't land after the
/// release and take the lease for nobody.
async fn keep_lease(
    db: Arc<dyn DatabaseStore>,
    id: String,
    holder: String,
    lease: chrono::Duration,
    until: Instant,
    let_go: tokio::sync::oneshot::Receiver<()>,
) {
    let mut let_go = std::pin::pin!(let_go);
    let every = (lease / 3).to_std().unwrap_or_default().max(Duration::from_millis(1));
    let mut renewals = tokio::time::interval_at(Instant::now() + every, every);
    renewals.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut renewing = true;
    loop {
        tokio::select! {
            biased;
            _ = &mut let_go => break,
            // Past its time the delivery is being stopped. Should that hang,
            // the job is another observer's once the lease lapses.
            () = tokio::time::sleep_until(until), if renewing => renewing = false,
            _ = renewals.tick(), if renewing => match db.lease_generation_work(&id, DELIVERY_WORK, &holder, lease).await {
                Ok(true) => {}
                // The job has ended, or the lease had lapsed and another
                // observer took it: it is theirs.
                Ok(false) => renewing = false,
                Err(e) => tracing::warn!(generation_id = %id, error = %e, "could not renew a delivery's lease; it is tried again"),
            },
        }
    }
    if let Err(e) = db.release_generation_work(&id, DELIVERY_WORK, &holder).await {
        tracing::warn!(generation_id = %id, error = %e, "could not give a delivery's lease back; it lapses");
    }
}

/// What a [`DeliveryGate`] decided.
pub enum GateState {
    /// The adapter never asked: it does not download in its poll (a mock),
    /// so the caller claims after the poll.
    NotAsked,
    /// This observer delivers: hold the claim until the outcome is written.
    Claimed(DeliveryClaim),
    /// Another observer delivers, or no slot came free; the adapter
    /// downloaded nothing.
    Refused,
}

/// The server's answer to an adapter's [`FetchGate`](crate::providers::FetchGate)
/// question: the delivery claim ([`claim_delivery`]), taken when the adapter
/// first asks, before it downloads a finished job's files. So an observer
/// that will stand aside never downloads them, and the poller holds no
/// files while it waits for a slot. Asked again, it gives the same answer.
pub struct DeliveryGate<'a> {
    job: Delivery<'a>,
    observer: Observer,
    slots: &'a Shares,
    /// The job keeps nothing (`keep_outputs: false`): see [`Self::links_only`].
    links_only: bool,
    state: tokio::sync::Mutex<GateState>,
}

impl<'a> DeliveryGate<'a> {
    /// The gate for a 3D job's delivery by `observer`, from this process's
    /// [`delivery_slots`].
    pub fn new(job: Delivery<'a>, observer: Observer) -> Self {
        Self::with_slots(delivery_slots(), job, observer)
    }

    /// The gate for keeping a finished video, from the [`video_delivery_slots`].
    pub fn for_video(job: Delivery<'a>, observer: Observer) -> Self {
        Self::with_slots(video_delivery_slots(), job, observer)
    }

    fn with_slots(slots: &'a Shares, job: Delivery<'a>, observer: Observer) -> Self {
        Self { job, observer, slots, links_only: false, state: tokio::sync::Mutex::new(GateState::NotAsked) }
    }

    /// A gate for a job that keeps nothing when `keeps_nothing`: it takes the
    /// delivery's lease as any gate does, so one observer still writes the
    /// outcome, but answers [`Fetch::LinksOnly`](crate::providers::Fetch::LinksOnly),
    /// so the adapter checks each file's link instead of downloading it. It
    /// takes no delivery slot: the slots bound the bytes and bandwidth of
    /// real deliveries, and a check of links holds no bytes.
    pub fn links_only(mut self, keeps_nothing: bool) -> Self {
        self.links_only = keeps_nothing;
        self
    }

    /// What the gate decided, with the claim when it took one.
    pub fn into_outcome(self) -> GateState {
        self.state.into_inner()
    }

    /// The claim the gate took, if it took one: for a poll that failed after
    /// it was asked, and may end the job.
    pub fn into_claim(self) -> Option<DeliveryClaim> {
        match self.into_outcome() {
            GateState::Claimed(claim) => Some(claim),
            GateState::NotAsked | GateState::Refused => None,
        }
    }
}

#[async_trait::async_trait]
impl crate::providers::FetchGate for DeliveryGate<'_> {
    fn spool_dir(&self) -> std::path::PathBuf {
        crate::proxy::storage::video_spool_dir()
    }

    async fn ask(&self) -> crate::providers::Fetch {
        use crate::providers::Fetch;
        // This observer delivers: a job that keeps nothing has its links
        // checked, one that keeps its files has them downloaded.
        let deliver = |waited| if self.links_only { Fetch::LinksOnly { waited } } else { Fetch::Go { waited } };
        let mut state = self.state.lock().await;
        match &*state {
            GateState::Claimed(_) => return deliver(Duration::ZERO),
            GateState::Refused => return Fetch::StandAside,
            GateState::NotAsked => {}
        }
        let started = Instant::now();
        let claim = if self.links_only {
            // A check of links holds no bytes: the lease alone, no slot.
            lease(self.job, self.observer, None).await
        } else {
            claim_from(self.slots, self.job, self.observer).await
        };
        match claim {
            Some(claim) => {
                *state = GateState::Claimed(claim);
                deliver(started.elapsed())
            }
            None => {
                *state = GateState::Refused;
                Fetch::StandAside
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::TestStore;
    use crate::providers::{Fetch, FetchGate};

    /// An in-memory database with a 3D job in flight under each of `ids`.
    async fn jobs(ids: &[&str]) -> Arc<dyn DatabaseStore> {
        let db: Arc<dyn DatabaseStore> = Arc::new(crate::db::SqliteDatabase::connect("sqlite::memory:").await.unwrap());
        for id in ids {
            db.insert_generation(id, None, "mock/mesh-3d", "mock", "model3d", Some("j"), 0.0, None, None).await.unwrap();
        }
        db
    }

    fn job<'a>(db: &'a Arc<dyn DatabaseStore>, id: &'a str) -> Delivery<'a> {
        Delivery { db, id, org_id: None }
    }

    const SHORT: Duration = Duration::from_millis(100);

    /// Review 2026-11-11 P5: the gate claims once, however often it is
    /// asked, stands aside while another observer holds the lease or (for a
    /// client) while every slot stays busy, and reports when nobody asked.
    #[tokio::test]
    async fn a_gate_claims_once_and_remembers_its_answer() {
        let db = jobs(&["g-gate", "g-held", "g-busy"]).await;
        let slots = Shares::new(1, 1);
        let (client, poller) = (Observer::CLIENT.waiting(SHORT), Observer::POLLER.waiting(SHORT));

        let gate = DeliveryGate::with_slots(&slots, job(&db, "g-gate"), client);
        assert!(matches!(gate.ask().await, Fetch::Go { .. }));
        assert!(matches!(gate.ask().await, Fetch::Go { .. }), "asked again: the same answer");
        let elsewhere = Shares::new(1, 1);
        let other = DeliveryGate::with_slots(&elsewhere, job(&db, "g-gate"), poller);
        assert_eq!(other.ask().await, Fetch::StandAside, "one claim: the lease is the first gate's");
        assert!(matches!(other.into_outcome(), GateState::Refused));
        assert!(matches!(gate.into_outcome(), GateState::Claimed(_)), "the claim is handed back");

        assert!(db.lease_generation_work("g-held", DELIVERY_WORK, "elsewhere", DELIVERY_LEASE).await.unwrap());
        let held = DeliveryGate::with_slots(&slots, job(&db, "g-held"), poller);
        assert_eq!(held.ask().await, Fetch::StandAside, "another observer holds the lease");

        let never = DeliveryGate::with_slots(&slots, job(&db, "g-busy"), client);
        assert!(matches!(never.into_outcome(), GateState::NotAsked));
        let _busy = slots.take("someone").await;
        let late = DeliveryGate::with_slots(&slots, job(&db, "g-busy"), client);
        assert_eq!(late.ask().await, Fetch::StandAside, "every slot busy past the client's wait");
    }

    /// A job that keeps nothing hands out the vendor's own links, so its gate
    /// tells the adapter to check them instead of downloading the files. It
    /// claims the delivery all the same, so one observer writes the outcome,
    /// but takes no slot: a check holds no bytes, and it neither waits behind
    /// the real deliveries nor holds one up (Follow-ups 2026-11-15).
    #[tokio::test]
    async fn a_keep_nothing_gate_answers_links_only_and_takes_the_lease_alone() {
        let db = jobs(&["g-links", "g-keeps"]).await;
        let slots = Shares::new(1, 1);
        let (client, poller) = (Observer::CLIENT.waiting(SHORT), Observer::POLLER.waiting(SHORT));
        let held = slots.take("someone").await;

        let gate = DeliveryGate::with_slots(&slots, job(&db, "g-links"), client).links_only(true);
        let first = gate.ask().await;
        assert!(matches!(first, Fetch::LinksOnly { .. }), "a check of links waited for a busy delivery slot: {first:?}");
        assert!(matches!(gate.ask().await, Fetch::LinksOnly { .. }), "asked again: the same answer");
        drop(held);
        assert_eq!(slots.free(), 1, "the links-only claim holds a delivery slot");
        let other = DeliveryGate::with_slots(&slots, job(&db, "g-links"), poller).links_only(true);
        assert_eq!(other.ask().await, Fetch::StandAside, "two observers checked one job's links");
        assert!(matches!(gate.into_outcome(), GateState::Claimed(_)), "the claim is handed back");

        let keeps = DeliveryGate::with_slots(&slots, job(&db, "g-keeps"), poller).links_only(false);
        assert!(matches!(keeps.ask().await, Fetch::Go { .. }), "a job that keeps its files downloads them");
    }

    /// An observer that finds every delivery slot busy waits a moment for one,
    /// and stands aside only when they stay busy past its wait, having taken
    /// no lease. A slot pool of its own: the process's is shared with every
    /// test that delivers.
    #[tokio::test]
    async fn an_observer_waits_its_own_time_for_a_busy_delivery_slot() {
        let db = jobs(&["g-wait", "g-busy"]).await;
        let slots = Arc::new(Shares::new(1, 1));
        let held = slots.take("someone").await;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(held);
        });
        let claim = claim_from(&slots, job(&db, "g-wait"), Observer::CLIENT.waiting(Duration::from_secs(5))).await;
        assert!(claim.is_some(), "a slot freed within the wait is taken");
        drop(claim);

        let _held = slots.take("someone").await;
        let started = std::time::Instant::now();
        for observer in [Observer::CLIENT, Observer::POLLER] {
            assert!(claim_from(&slots, job(&db, "g-busy"), observer.waiting(SHORT)).await.is_none(), "{observer:?}: slots busy past the wait");
        }
        assert!(started.elapsed() >= 2 * SHORT);
        assert!(
            db.lease_generation_work("g-busy", DELIVERY_WORK, "client:another", DELIVERY_LEASE).await.unwrap(),
            "an observer that stood aside holds the delivery's lease"
        );
    }

    /// The row's delivery lease: who holds it, if anybody does.
    async fn holder(db: &Arc<dyn DatabaseStore>, id: &str) -> Option<String> {
        let meta = db.get_generation(id).await.unwrap().expect("the row").metadata?;
        meta.pointer("/leases/delivery/by").and_then(|by| by.as_str()).map(str::to_string)
    }

    /// The lease lasts as long as the claim does, whatever the
    /// delivery is at. Only a video's upload renewed it: a 3D job's files, up
    /// to 600 s each, outlasted it on a slow CDN, and a second observer
    /// downloaded and converted them all again.
    #[tokio::test]
    async fn a_claim_keeps_its_lease_until_it_is_dropped() {
        let db = jobs(&["g-long"]).await;
        let slots = Shares::new(1, 1);
        // Leases of 600 ms, and a delivery of 2 s.
        let observer = Observer::CLIENT.leasing(chrono::Duration::milliseconds(600), Duration::from_secs(60));
        let claim = claim_from(&slots, job(&db, "g-long"), observer).await.expect("claimed");
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let other = lease(job(&db, "g-long"), observer, None).await;
            assert!(other.is_none(), "another observer took a delivery that was still going on");
        }
        assert_eq!(holder(&db, "g-long").await, claim.holder, "it is still the first one's");
        drop(claim);
        let freed = async {
            while holder(&db, "g-long").await.is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_millis(400), freed).await.expect("a claim let go is free at once, not once its lease lapses");
    }

    /// A conversion that is still running when its claim is dropped
    /// keeps the slot and the lease, and they go back as soon as it ends.
    #[tokio::test]
    async fn a_dropped_claims_slot_and_lease_wait_for_its_conversion() {
        let db = jobs(&["g-left"]).await;
        let slots = Shares::new(1, 1);
        let claim = claim_from(&slots, job(&db, "g-left"), Observer::CLIENT).await.expect("claimed");
        let converting = claim.hold();
        drop(claim);
        tokio::time::sleep(SHORT).await;
        assert_eq!(slots.free(), 0, "its slot bounds what conversions hold in memory");
        assert!(lease(job(&db, "g-left"), Observer::POLLER, None).await.is_none(), "another observer would convert the same files");
        drop(converting);
        assert_eq!(slots.free(), 1);
        let next = async {
            while lease(job(&db, "g-left"), Observer::POLLER, None).await.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), next).await.expect("the lease goes back at once, not when it lapses");
    }

    /// A client's poll goes on without its client only to deliver
    /// the job. Otherwise nobody waits for its answer, and an impatient client
    /// would pile up questions at a vendor that is slow to answer.
    #[tokio::test]
    async fn a_poll_outlives_its_client_only_to_deliver_the_job() {
        let db = jobs(&["g-asked", "g-finished"]).await;
        let (ended, mut ends) = tokio::sync::mpsc::unbounded_channel();
        for (id, finished) in [("g-asked", false), ("g-finished", true)] {
            let (db, ended) = (db.clone(), ended.clone());
            let poll = client_poll(async move {
                let claim = if finished { lease(job(&db, id), Observer::CLIENT, None).await } else { None };
                tokio::time::sleep(SHORT).await;
                ended.send((id, claim.is_some())).unwrap();
            });
            assert!(tokio::time::timeout(SHORT / 2, poll).await.is_err(), "the client hangs up half way");
        }
        drop(ended);
        let mut seen = Vec::new();
        while let Some(end) = ends.recv().await {
            seen.push(end);
        }
        assert_eq!(seen, [("g-finished", true)]);
        assert_eq!(client_poll(async { 7 }).await, Some(7));
    }

    /// A lease that lapsed (the database was away) and that another observer
    /// took is theirs: the first claim's keeper neither takes it back nor
    /// gives it back for them.
    #[tokio::test]
    async fn a_lease_another_observer_took_is_left_to_it() {
        let db = jobs(&["g-lost"]).await;
        let observer = Observer::CLIENT.leasing(chrono::Duration::milliseconds(300), Duration::from_secs(60));
        let first = lease(job(&db, "g-lost"), observer, None).await.expect("claimed");
        let theirs =
            serde_json::json!({ "leases": { DELIVERY_WORK: crate::db::lease_record("poller:other", chrono::Utc::now() + chrono::Duration::seconds(30)) } });
        db.merge_generation_metadata_if_active("g-lost", &theirs).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(holder(&db, "g-lost").await.as_deref(), Some("poller:other"), "taken back");
        drop(first);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(holder(&db, "g-lost").await.as_deref(), Some("poller:other"), "given back for its new holder");
    }

    /// A delivery has a time for the whole of it, after which its work
    /// is stopped and its lease no longer renewed, even if the claim is not
    /// let go.
    #[tokio::test]
    async fn a_delivery_has_a_time_for_the_whole_of_it() {
        let db = jobs(&["g-slow"]).await;
        let observer = Observer::POLLER.leasing(chrono::Duration::milliseconds(300), Duration::from_millis(200));
        let claim = lease(job(&db, "g-slow"), observer, None).await.expect("claimed");
        assert_eq!(in_time(Some(&claim), async { 7 }).await, Ok(7));
        let started = std::time::Instant::now();
        assert_eq!(in_time(Some(&claim), std::future::pending::<()>()).await, Err(OutOfTime));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(in_time(Some(&claim), std::future::pending::<()>()).await, Err(OutOfTime), "one time for all its parts");
        assert_eq!(in_time(None, async { 7 }).await, Ok(7));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(lease(job(&db, "g-slow"), observer, None).await.is_some(), "past its time, a claim still held keeps no one off");
        drop(claim);
        assert_eq!(OutOfTime.to_string(), "it took more than 20 minutes");
    }

    /// One org's jobs hold at most their share of either pool, however
    /// many of them have finished.
    #[test]
    fn every_pool_keeps_slots_for_other_orgs() {
        for slots in [VIDEO_DELIVERY_SLOTS, 3, 4] {
            let share = slots * 3 / 4;
            assert!(share >= 2 && share < slots, "{share} of {slots}");
        }
        assert!((3..=4).contains(&delivery_slot_count()));
    }
}
