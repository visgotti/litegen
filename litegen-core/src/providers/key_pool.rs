//! A provider's pool of keys, and the one key each job runs on.
//!
//! A pool spreads work over several keys of one vendor, by weight. The keys may
//! be of several accounts, and a vendor knows a job, and the files it was sent
//! for it, only on the account that made them. So the pool turns from job to
//! job, never within one: everything litegen sends for a job goes out in its
//! [`JobKey`]'s scope, where every pool hands out the job's own key.
//!
//! A new job's key is the next in turn of those that aren't known to be in
//! trouble ([`Shunned`]): whoever makes the call finds that out and says so.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::types::{ApiKeyEntry, CredentialEntry};

// ─── The key one job runs on ────────────────────────────────────────────────

tokio::task_local! {
    /// The job the vendor calls running in this task are for.
    static JOB_KEY: JobKey;
}

/// Which key of a provider's pool one job runs on.
///
/// Run each vendor call for the job in [`scope`](Self::scope): the uploads and
/// the checks before the submit, the submit, the polls and the cancel. The
/// adapters ask their pool for a key as ever, and get the job's. A new job's
/// key is the rotation's next, taken by the first call that asks. A job read
/// back from its row starts from what the submit recorded there
/// ([`recorded`](Self::recorded)), on any replica and after a restart.
///
/// A clone is the same job. Never the key itself: only what it goes by.
#[derive(Debug, Clone, Default)]
pub struct JobKey(Arc<Mutex<Choice>>);

/// What is known of the key a job runs on.
#[derive(Debug, Default)]
struct Choice {
    /// What its row records of it ([`JobKey::fingerprint`]).
    fingerprint: Option<String>,
    /// What it goes by outside this job ([`JobKey::mark`]), once a pool was asked.
    mark: Option<String>,
    /// What the pool is to leave alone when it is asked for a key.
    shunned: Shunned,
}

/// Keys that a job had better not start on, by their marks, and for how long
/// each is to be left alone yet. A pool gives one of them only when it has no
/// other: the one that has the least left.
pub type Shunned = HashMap<String, Duration>;

impl JobKey {
    /// The key a row recorded (`metadata.vendor_key`). When the pool no longer
    /// has it, or none was recorded, the first call takes the rotation's next:
    /// a replaced key is most often the same account's.
    pub fn recorded(fingerprint: Option<&str>) -> Self {
        Self(Arc::new(Mutex::new(Choice { fingerprint: fingerprint.map(str::to_string), ..Default::default() })))
    }

    /// Let go of the key the job was on, whose vendor made nothing of it there:
    /// the next call takes another, and none of `shunned` while there is one.
    pub fn start_over(&self, shunned: Shunned) {
        *self.choice() = Choice { shunned, ..Default::default() };
    }

    fn choice(&self) -> std::sync::MutexGuard<'_, Choice> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The key the submit recorded on `row`, if it did.
    pub fn of_row(row: &crate::types::Generation) -> Self {
        Self::recorded(row.metadata.as_ref().and_then(|m| m[Self::RECORDED_AS].as_str()))
    }

    /// Where a row's metadata keeps [`fingerprint`](Self::fingerprint).
    pub const RECORDED_AS: &'static str = "vendor_key";

    /// Run `call`, a vendor call for this job, on the job's key.
    pub async fn scope<F: std::future::Future>(&self, call: F) -> F::Output {
        JOB_KEY.scope(self.clone(), call).await
    }

    /// What to record of the key the job runs on: salted, so it tells the
    /// pool's entry again and says nothing about the key, nor that two jobs
    /// ran on one. `None` until a pool has been asked.
    pub fn fingerprint(&self) -> Option<String> {
        self.choice().fingerprint.clone()
    }

    /// What the key goes by outside this job ([`PoolKey::mark`]): the same for
    /// every job on it. `None` until a pool has been asked.
    pub fn mark(&self) -> Option<String> {
        self.choice().mark.clone()
    }

    /// The job the running vendor call is for, if it runs in a scope.
    pub(crate) fn current() -> Option<Self> {
        JOB_KEY.try_with(Clone::clone).ok()
    }

    /// Which of a pool's `entries` this job runs on: its own if the pool has
    /// it, else the one whose turn it is, which the job then keeps.
    fn among<T: PoolEntry>(&self, entries: &[T], turn: impl FnOnce() -> usize) -> usize {
        let mut mine = self.choice();
        let known = mine.fingerprint.as_deref().and_then(|fingerprint| entries.iter().position(|e| is_of(fingerprint, &e.identity())));
        let at = known.unwrap_or_else(|| whose_turn(entries, &mine.shunned, turn()));
        if let Some(entry) = entries.get(at) {
            if known.is_none() {
                mine.fingerprint = Some(fingerprint_of(&entry.identity()));
            }
            mine.mark = Some(mark_of(&entry.identity()));
        }
        at
    }
}

/// Which of `entries` has turn `turn`, by weight, of those that aren't
/// `shunned`; with all of them shunned, the one that has the least time left.
fn whose_turn<T: PoolEntry>(entries: &[T], shunned: &Shunned, turn: usize) -> usize {
    let left = |entry: &T| if shunned.is_empty() { None } else { shunned.get(&mark_of(&entry.identity())).copied() };
    let left: Vec<Option<Duration>> = entries.iter().map(left).collect();
    let free: Vec<usize> = (0..entries.len()).filter(|&at| left[at].is_none()).collect();
    if free.is_empty() {
        return (0..entries.len()).min_by_key(|&at| left[at]).unwrap_or(0);
    }
    free[weighted_turn(free.iter().map(|&at| entries[at].weight()), turn)]
}

/// A new fingerprint of a pool entry: a random salt, and that salt signed
/// with the entry's identity.
fn fingerprint_of(identity: &str) -> String {
    let salt = format!("{:016x}", rand::random::<u64>());
    let signed = sign(identity, &salt);
    format!("{salt}.{signed}")
}

/// Whether `fingerprint` is of the entry with this identity.
fn is_of(fingerprint: &str, identity: &str) -> bool {
    fingerprint.split_once('.').is_some_and(|(salt, signed)| sign(identity, salt) == signed)
}

/// What a key goes by outside its jobs: the same in every process that has it,
/// so that the replicas can tell one another of it, and nothing of the key.
fn mark_of(identity: &str) -> String {
    sign(identity, "a mark")
}

fn sign(identity: &str, salt: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(identity.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(b"litegen vendor key ");
    mac.update(salt.as_bytes());
    hex::encode(&mac.finalize().into_bytes()[..16])
}

// ─── The pool ───────────────────────────────────────────────────────────────

/// One key of a pool.
pub trait PoolEntry {
    /// What tells this key from the pool's others.
    fn identity(&self) -> Cow<'_, str>;
    /// All of it: a pair's secret too.
    fn whole(&self) -> Cow<'_, str>;
    /// How many turns in a row it takes.
    fn weight(&self) -> u32;
    /// Give it `more` turns.
    fn add_weight(&mut self, more: u32);
    /// Its label, and the part of it that may be shown shortened.
    fn shown(&self) -> (Option<&str>, &str);
}

impl PoolEntry for ApiKeyEntry {
    fn identity(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.key)
    }
    fn whole(&self) -> Cow<'_, str> {
        self.identity()
    }
    fn weight(&self) -> u32 {
        self.weight
    }
    fn add_weight(&mut self, more: u32) {
        self.weight = self.weight.saturating_add(more);
    }
    fn shown(&self) -> (Option<&str>, &str) {
        (self.label.as_deref(), &self.key)
    }
}

impl PoolEntry for CredentialEntry {
    /// The key's id, and its region: a vendor's jobs live in the region they
    /// were made in.
    fn identity(&self) -> Cow<'_, str> {
        Cow::Owned(format!("{}\n{}", self.key_id, self.region.as_deref().unwrap_or_default()))
    }
    fn whole(&self) -> Cow<'_, str> {
        Cow::Owned(format!("{}\n{}", self.identity(), self.key_secret))
    }
    fn weight(&self) -> u32 {
        self.weight
    }
    fn add_weight(&mut self, more: u32) {
        self.weight = self.weight.saturating_add(more);
    }
    fn shown(&self) -> (Option<&str>, &str) {
        (self.label.as_deref(), &self.key_id)
    }
}

/// A key of a pool, as the log, a health report and an alert tell of it: never
/// the key itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolKey {
    /// The same wherever the key is, and nothing of it ([`JobKey::mark`]).
    pub mark: String,
    /// The same, and another one for a pair with the same id and another
    /// secret: one of the two is mistyped, and what a vendor says of that is
    /// no word on the other.
    pub whole: String,
    /// Its label, else its last characters ([`key_hint`]).
    pub name: String,
    /// Its last characters, for who isn't to know how its owner calls it.
    pub ends: String,
}

impl PoolKey {
    fn of(entry: &impl PoolEntry) -> Self {
        let (label, key) = entry.shown();
        let label = label.map(str::trim).filter(|label| !label.is_empty()).map(str::to_string);
        let ends = key_hint(key).unwrap_or_default();
        Self { mark: mark_of(&entry.identity()), whole: mark_of(&entry.whole()), name: label.unwrap_or_else(|| ends.clone()), ends }
    }

    /// The keys that calls with `config` go out on, as its adapters' pools have
    /// them ([`ApiKeyPool::of`], [`CredentialPool::of`]).
    pub fn all_of(config: &super::ProviderInstanceConfig) -> Vec<Self> {
        let one = config.credentials.api_key.as_deref().unwrap_or(&config.api_key);
        if let Some(pool) = ApiKeyPool::of(&config.api_keys, Some(one)) {
            return pool.entries.iter().map(Self::of).collect();
        }
        CredentialPool::of(&config.credentials).map_or_else(Vec::new, |pool| pool.entries.iter().map(Self::of).collect())
    }
}

/// `…a1b2` for a secret, never more than its last four characters.
pub fn key_hint(secret: &str) -> Option<String> {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() < 8 {
        return Some("…".to_string());
    }
    Some(format!("…{}", chars[chars.len() - 4..].iter().collect::<String>()))
}

/// A weighted rotation over several keys of one provider.
pub struct KeyPool<T> {
    entries: Vec<T>,
    cursor: Arc<AtomicUsize>,
}

/// A pool of API keys.
pub type ApiKeyPool = KeyPool<ApiKeyEntry>;

/// A pool of signing credentials (SigV4, TC3).
pub type CredentialPool = KeyPool<CredentialEntry>;

impl<T: PoolEntry> KeyPool<T> {
    /// A pool with a rotation of its own, starting at its first key.
    pub fn new(entries: Vec<T>) -> Self {
        Self::turning(entries, Arc::new(AtomicUsize::new(0)))
    }

    /// A pool that shares its place in the rotation with every pool of the
    /// same keys in this process: the registry builds an adapter, and so a
    /// pool, for each call on an org's own keys, and each would otherwise
    /// start at the first key.
    pub fn shared(entries: Vec<T>) -> Self {
        use std::hash::{Hash, Hasher};
        let mut keys = std::collections::hash_map::DefaultHasher::new();
        for e in &entries {
            (e.identity(), e.weight()).hash(&mut keys);
        }
        Self::turning(entries, shared_cursor(keys.finish()))
    }

    /// A key that is listed twice is in the pool once, with the turns of both: whoever tells the keys apart, by what they go
    /// by, would otherwise wait for ever for the second.
    fn turning(entries: Vec<T>, cursor: Arc<AtomicUsize>) -> Self {
        assert!(!entries.is_empty(), "a key pool holds at least one key");
        let mut places: HashMap<String, usize> = HashMap::with_capacity(entries.len());
        let mut each: Vec<T> = Vec::with_capacity(entries.len());
        for entry in entries {
            match places.entry(entry.identity().into_owned()) {
                std::collections::hash_map::Entry::Occupied(at) => each[*at.get()].add_weight(entry.weight()),
                std::collections::hash_map::Entry::Vacant(free) => {
                    free.insert(each.len());
                    each.push(entry);
                }
            }
        }
        Self { entries: each, cursor }
    }

    /// The key this call goes out on: the job's own inside a [`JobKey`]'s
    /// scope, else the rotation's next.
    fn entry(&self) -> &T {
        let turn = || self.cursor.fetch_add(1, Ordering::Relaxed);
        let at = match JobKey::current() {
            Some(job) => job.among(&self.entries, turn),
            None => whose_turn(&self.entries, &Shunned::new(), turn()),
        };
        &self.entries[at]
    }

    pub fn size(&self) -> usize {
        self.entries.len()
    }
}

/// One key is a pool too: a job's row then names it as it would one of many,
/// and once another key is added beside it, the job is still asked about on
/// its own.
impl ApiKeyPool {
    /// The pool of a provider that has the list `keys`, or `one` key and no
    /// list. `None` when it has neither.
    pub(crate) fn of(keys: &[ApiKeyEntry], one: Option<&str>) -> Option<Self> {
        if !keys.is_empty() {
            return Some(Self::shared(keys.to_vec()));
        }
        let key = one.filter(|key| !key.is_empty())?.to_string();
        Some(Self::new(vec![ApiKeyEntry { key, weight: 1, label: None }]))
    }

    /// The key for this call ([`KeyPool::entry`]).
    pub fn next(&self) -> &str {
        &self.entry().key
    }
}

impl CredentialPool {
    /// The pool of the credentials a signing provider has: its sets, or the
    /// one it has and no list ([`ApiKeyPool::of`]).
    pub(crate) fn of(creds: &super::ProviderCredentials) -> Option<Self> {
        if !creds.credential_sets.is_empty() {
            return Some(Self::shared(creds.credential_sets.clone()));
        }
        let given = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
        let (key_id, key_secret) = (given(&creds.key_id)?, given(&creds.key_secret)?);
        Some(Self::new(vec![CredentialEntry { key_id, key_secret, region: given(&creds.region), weight: 1, label: None }]))
    }

    /// The credential for this call ([`KeyPool::entry`]).
    pub fn next(&self) -> &CredentialEntry {
        self.entry()
    }
}

/// Which of `weights` has turn `turn` of a weighted rotation: the first has as
/// many turns in a row as its weight, then the second, and so on, round and
/// round. A weight of 0 still has one, so a key is never silently dropped. The
/// key pools and a model route's deployments all choose by it.
///
/// Worked out from the running total, so what a weight costs doesn't depend on
/// its size: an org sets those of its own keys.
pub(crate) fn weighted_turn(weights: impl Iterator<Item = u32> + Clone, turn: usize) -> usize {
    let turns = |weight: u32| u64::from(weight.max(1));
    let round: u64 = weights.clone().map(turns).sum();
    let mut left = turn as u64 % round.max(1);
    for (i, weight) in weights.enumerate() {
        match left.checked_sub(turns(weight)) {
            Some(rest) => left = rest,
            None => return i,
        }
    }
    0
}

// ─── Places in the rotation, shared by the process ──────────────────────────

/// Each pool's place in its rotation, by a hash of its keys and weights.
/// Editing a pool starts it afresh; the place of one that is gone is a number
/// nobody reads.
static POOL_CURSORS: std::sync::OnceLock<std::sync::RwLock<std::collections::HashMap<u64, PoolCursor>>> = std::sync::OnceLock::new();

/// A shared place in a rotation, and when a pool last took it.
struct PoolCursor {
    at: Arc<AtomicUsize>,
    /// [`CURSOR_CLOCK`] when a pool last took this cursor.
    taken: AtomicU64,
}

/// Counts the pools built on shared cursors: a cursor's `taken` is the count
/// when a pool last took it.
static CURSOR_CLOCK: AtomicU64 = AtomicU64::new(0);

/// How many cursors the process keeps. Every org's own keys are a pool, so
/// they would otherwise pile up for the life of the process: past this, each
/// new one drops the one that a pool took longest ago and none holds now.
const MAX_POOL_CURSORS: usize = 1024;

fn shared_cursor(pool: u64) -> Arc<AtomicUsize> {
    let map = POOL_CURSORS.get_or_init(Default::default);
    let now = CURSOR_CLOCK.fetch_add(1, Ordering::Relaxed);
    if let Some(c) = map.read().unwrap_or_else(|p| p.into_inner()).get(&pool) {
        c.taken.store(now, Ordering::Relaxed);
        return Arc::clone(&c.at);
    }
    let mut cursors = map.write().unwrap_or_else(|p| p.into_inner());
    // An org's pool lives for one call, so an org that keeps calling holds
    // its cursor only during each call: the cursor taken longest ago goes,
    // not every one no pool holds this instant, and the org keeps its place.
    while cursors.len() >= MAX_POOL_CURSORS && !cursors.contains_key(&pool) {
        let idle = cursors.iter().filter(|(_, c)| Arc::strong_count(&c.at) == 1);
        let Some(oldest) = idle.min_by_key(|(_, c)| c.taken.load(Ordering::Relaxed)).map(|(pool, _)| *pool) else { break };
        cursors.remove(&oldest);
    }
    let c = cursors.entry(pool).or_insert_with(|| PoolCursor { at: Default::default(), taken: AtomicU64::new(now) });
    c.taken.store(now, Ordering::Relaxed);
    Arc::clone(&c.at)
}

/// Parse an env-style key string: "key1:weight1,key2:weight2,key3".
pub fn parse_api_keys(raw: &str) -> Vec<ApiKeyEntry> {
    let entry = |key: &str, weight| ApiKeyEntry { key: key.to_string(), weight, label: None };
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match part.rsplit_once(':').map(|(key, weight)| (key, weight.parse::<u32>())) {
            Some((key, Ok(weight))) if weight > 0 => entry(key, weight),
            // No weight: a colon can be part of the key.
            _ => entry(part, 1),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(entries: &[(&str, u32)]) -> Vec<ApiKeyEntry> {
        entries.iter().map(|(key, weight)| ApiKeyEntry { key: key.to_string(), weight: *weight, label: None }).collect()
    }

    fn signing(entries: &[(&str, Option<&str>)]) -> Vec<CredentialEntry> {
        entries
            .iter()
            .map(|(id, region)| CredentialEntry {
                key_id: id.to_string(),
                key_secret: "secret".into(),
                region: region.map(str::to_string),
                weight: 1,
                label: None,
            })
            .collect()
    }

    /// A rotation gives each key as many turns in a row as its
    /// weight, and what a weight costs doesn't depend on its size. The pool
    /// used to hold a list with an entry for each unit of weight, and an org
    /// stores its own keys' weights: this pool's was over 60 GB, so the test
    /// was never run against it.
    #[test]
    fn a_keys_turns_follow_its_weight_whatever_its_size() {
        let turns = |weights: &[u32], round: std::ops::Range<usize>| -> Vec<usize> { round.map(|turn| weighted_turn(weights.iter().copied(), turn)).collect() };
        assert_eq!(turns(&[3, 1], 0..9), [0, 0, 0, 1, 0, 0, 0, 1, 0]);
        assert_eq!(turns(&[0, 2], 0..6), [0, 1, 1, 0, 1, 1], "a weight of 0 keeps one turn");
        assert_eq!(turns(&[5], 0..7), [0; 7]);

        let max = u32::MAX as usize;
        let huge = [u32::MAX, u32::MAX, 1];
        let at = |turn: usize| weighted_turn(huge.iter().copied(), turn);
        assert_eq!([at(0), at(max - 1), at(max), at(2 * max - 1), at(2 * max), at(2 * max + 1)], [0, 0, 1, 1, 2, 0]);

        let pool = ApiKeyPool::new(keys(&[("light", 1), ("heavy", u32::MAX)]));
        assert_eq!([pool.next(), pool.next(), pool.next()], ["light", "heavy", "heavy"]);
        let pool = CredentialPool::new(signing(&[("a", None), ("b", None)]));
        assert_eq!([pool.next(), pool.next(), pool.next()].map(|e| e.key_id.as_str()), ["a", "b", "a"]);
    }

    /// A key that is listed twice is one key, with the turns of both, wherever the pool's keys are told apart: by what goes
    /// out on them, in a health report, and by what turned a request down.
    #[test]
    fn a_key_listed_twice_is_one_key() {
        let pool = ApiKeyPool::new(keys(&[("a", 2), ("b", 1), ("a", 1)]));
        assert_eq!(pool.size(), 2);
        assert_eq!([pool.next(), pool.next(), pool.next(), pool.next(), pool.next()], ["a", "a", "a", "b", "a"]);
        let config = crate::providers::ProviderInstanceConfig { api_keys: keys(&[("key-of-an-account", 1), ("key-of-an-account", 1)]), ..Default::default() };
        assert_eq!(PoolKey::all_of(&config).len(), 1);
        let pool = CredentialPool::new(signing(&[("a", None), ("a", Some("eu-west-1")), ("a", None)]));
        assert_eq!(pool.size(), 2, "an id in another region is another one");
    }

    /// Every call of one job gets one key, whatever runs beside
    /// it, and the next job gets the next.
    #[tokio::test]
    async fn a_job_keeps_the_key_it_started_on() {
        let pool = ApiKeyPool::new(keys(&[("a", 1), ("b", 1), ("c", 1)]));
        let (first, second) = (JobKey::default(), JobKey::default());
        assert_eq!(first.fingerprint(), None, "no pool has been asked yet");
        assert_eq!(first.scope(async { pool.next().to_string() }).await, "a");
        assert_eq!(second.scope(async { [pool.next().to_string(), pool.next().to_string()] }).await, ["b", "b"]);
        assert_eq!(pool.next(), "c", "outside a job, the rotation's next");
        assert_eq!(first.clone().scope(async { pool.next().to_string() }).await, "a", "a clone is the same job");
        assert_eq!(pool.next(), "a", "a job's later calls take no turn");
    }

    /// Read back from its row, a job finds its key in a pool built anew.
    #[tokio::test]
    async fn a_recorded_job_finds_its_key_again() {
        let job = JobKey::default();
        let entries = keys(&[("key-of-account-a", 1), ("key-of-account-b", 1)]);
        let pool = ApiKeyPool::new(entries.clone());
        let _ = pool.next();
        assert_eq!(job.scope(async { pool.next().to_string() }).await, "key-of-account-b");
        let recorded = job.fingerprint().expect("a pool was asked");
        assert!(!recorded.contains("account"), "{recorded} shows the key");

        let anew = ApiKeyPool::new(entries);
        for _ in 0..3 {
            assert_eq!(JobKey::recorded(Some(&recorded)).scope(async { anew.next().to_string() }).await, "key-of-account-b");
        }
        // Its key replaced since: the rotation's next, kept for the call.
        let replaced = ApiKeyPool::new(keys(&[("new-1", 1), ("new-2", 1)]));
        let polled = JobKey::recorded(Some(&recorded)).scope(async { [replaced.next().to_string(), replaced.next().to_string()] }).await;
        assert_eq!(polled, ["new-1", "new-1"]);
        // Rows from before keys were recorded, and what isn't a fingerprint.
        for odd in [None, Some(""), Some("not a fingerprint"), Some(".")] {
            assert_eq!(JobKey::recorded(odd).scope(async { anew.next().to_string() }).await.len(), "key-of-account-a".len(), "{odd:?}");
        }
    }

    /// A new job starts on no key that is known to be in trouble while the pool
    /// has another; those that are left keep their weights. With every key in
    /// trouble it takes the one that is left alone for the shortest time yet.
    #[tokio::test]
    async fn a_new_job_starts_on_a_key_that_is_not_in_trouble() {
        let entries = keys(&[("a", 1), ("b", 2), ("c", 1)]);
        let marks: Vec<String> = PoolKey::all_of(&crate::providers::ProviderInstanceConfig { api_keys: entries.clone(), ..Default::default() })
            .into_iter()
            .map(|key| key.mark)
            .collect();
        let pool = ApiKeyPool::new(entries);
        let started = async |shunned: &[(usize, u64)]| {
            let job = JobKey::default();
            job.start_over(shunned.iter().map(|(at, secs)| (marks[*at].clone(), Duration::from_secs(*secs))).collect());
            let took = job.scope(async { [pool.next().to_string(), pool.next().to_string()] }).await;
            assert_eq!(took[0], took[1], "it stays where it started");
            assert_eq!(job.mark(), marks.iter().zip(["a", "b", "c"]).find(|(_, key)| **key == took[0]).map(|(mark, _)| mark.clone()));
            took[0].clone()
        };
        let mut took = Vec::new();
        for _ in 0..6 {
            took.push(started(&[(0, 30)]).await);
        }
        assert_eq!(took, ["b", "b", "c", "b", "b", "c"]);
        assert_eq!(started(&[(0, 30), (1, 9), (2, 20)]).await, "b");
        // What a row recorded is the job's, in trouble or not; let go of, it is not taken again.
        let job = JobKey::default();
        job.start_over(HashMap::from([(marks[1].clone(), Duration::MAX), (marks[2].clone(), Duration::MAX)]));
        assert_eq!(job.scope(async { pool.next().to_string() }).await, "a");
        assert_eq!(JobKey::recorded(job.fingerprint().as_deref()).scope(async { pool.next().to_string() }).await, "a");
        job.start_over(HashMap::from([(marks[0].clone(), Duration::MAX)]));
        assert_eq!((job.fingerprint(), job.mark()), (None, None));
        assert_ne!(job.scope(async { pool.next().to_string() }).await, "a");
    }

    /// What is told of a key: a mark that is the same everywhere, and its label
    /// or its last four characters.
    #[test]
    fn a_key_is_told_of_by_a_mark_and_a_name() {
        let config = |api_key: &str, api_keys: Vec<ApiKeyEntry>, credentials: crate::providers::ProviderCredentials| crate::providers::ProviderInstanceConfig {
            api_key: api_key.into(),
            api_keys,
            credentials,
            ..Default::default()
        };
        let names = |config: &crate::providers::ProviderInstanceConfig| PoolKey::all_of(config).into_iter().map(|key| key.name).collect::<Vec<_>>();
        let mut pool = keys(&[("sk-a-long-key-wxyz", 1), ("short", 1), ("sk-another-key-abcd", 1)]);
        pool[2].label = Some("the second account".into());
        let pooled = config("sk-a-long-key-wxyz", pool, Default::default());
        assert_eq!(names(&pooled), ["…wxyz", "…", "the second account"]);
        assert_eq!(names(&config("sk-a-long-key-wxyz", Vec::new(), Default::default())), ["…wxyz"]);
        assert_eq!(names(&config("", Vec::new(), Default::default())), Vec::<String>::new());
        let signing = crate::providers::ProviderCredentials { key_id: Some("AKIAEXAMPLE1234".into()), key_secret: Some("secret".into()), ..Default::default() };
        assert_eq!(names(&config("", Vec::new(), signing)), ["…1234"]);
        let marks: Vec<String> = PoolKey::all_of(&pooled).into_iter().map(|key| key.mark).collect();
        let alone = PoolKey::all_of(&config("sk-a-long-key-wxyz", Vec::new(), Default::default()));
        assert_eq!(marks[0], alone[0].mark, "the same key in another pool");
        assert!(marks[0] != marks[1] && !marks[0].contains("wxyz"), "{marks:?}");
    }

    /// Two jobs on one key can't be told to have shared it.
    #[tokio::test]
    async fn a_fingerprint_is_salted() {
        let pool = ApiKeyPool::new(keys(&[("only", 1)]));
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..8 {
            let job = JobKey::default();
            job.scope(async { pool.next().to_string() }).await;
            seen.insert(job.fingerprint().unwrap());
        }
        assert_eq!(seen.len(), 8);
    }

    /// A signing pool keeps a job on its key and in its region.
    #[tokio::test]
    async fn a_signing_job_keeps_its_credential_and_region() {
        let entries = signing(&[("id-a", Some("us-east-1")), ("id-a", Some("us-west-2")), ("id-b", None)]);
        let pool = CredentialPool::new(entries.clone());
        let _ = pool.next();
        let job = JobKey::default();
        let of = |e: &CredentialEntry| (e.key_id.clone(), e.region.clone());
        let made = job.scope(async { of(pool.next()) }).await;
        assert_eq!(made, ("id-a".to_string(), Some("us-west-2".to_string())));
        let anew = CredentialPool::new(entries);
        let polled = JobKey::recorded(job.fingerprint().as_deref()).scope(async { of(anew.next()) }).await;
        assert_eq!(polled, made);
    }

    /// The process's cursors are bounded: one is added for every distinct pool,
    /// each org's own keys included. A pool still in use keeps its place in the
    /// rotation across the pruning.
    #[test]
    fn the_shared_cursors_are_bounded_and_a_live_pool_keeps_its_place() {
        let _one = CURSOR_BOUND_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        let live = ApiKeyPool::shared(keys(&[("new2-live-a", 1), ("new2-live-b", 1)]));
        assert_eq!(live.next(), "new2-live-a");
        for i in 0..3000 {
            let _ = ApiKeyPool::shared(keys(&[(&format!("new2-gone-{i}"), 1)]));
        }
        let n = cursor_count();
        assert!(n <= 1025, "the process holds {n} rotation cursors after 3000 one-off pools");
        let again = ApiKeyPool::shared(keys(&[("new2-live-a", 1), ("new2-live-b", 1)]));
        assert_eq!(again.next(), "new2-live-b", "a pool in use kept its place in the rotation");
        drop(live);
    }

    /// The cursor map is the process's: the tests that fill it to its bound
    /// take turns, so one's thousands of pools never push out the other's.
    static CURSOR_BOUND_TESTS: Mutex<()> = Mutex::new(());

    fn cursor_count() -> usize {
        POOL_CURSORS.get().map_or(0, |m| m.read().unwrap().len())
    }

    /// Past the bound, the cursors used longest ago go, not every cursor no
    /// pool holds this instant. An org's pool lives for one call, so an org
    /// that keeps calling holds its cursor only during each call; it must keep
    /// its place in the rotation however many other pools come and go, instead
    /// of starting again at its first key at every prune.
    #[test]
    fn an_org_that_keeps_calling_keeps_its_place_past_the_bound() {
        let _one = CURSOR_BOUND_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        // More keys than calls, so a rotation that starts again shows at once.
        let org: Vec<String> = (0..512).map(|n| format!("r6-org-{n}")).collect();
        let entries = || org.iter().map(|k| ApiKeyEntry { key: k.clone(), weight: 1, label: None }).collect();
        let call = || ApiKeyPool::shared(entries()).next().to_string();
        let mut seen = vec![call()];
        for i in 0..3000 {
            let _ = ApiKeyPool::shared(keys(&[(&format!("r6-gone-{i}"), 1)]));
            if i % 10 == 9 {
                seen.push(call());
            }
        }
        // Each call takes the next key, in order, with no restart.
        let restarted: Vec<usize> = (0..seen.len()).filter(|&n| seen[n] != org[n]).collect();
        assert!(restarted.is_empty(), "the org's rotation started again at its first key at calls {restarted:?} of {}", seen.len());
        let n = cursor_count();
        assert!(n <= MAX_POOL_CURSORS + 1, "the process holds {n} rotation cursors");
    }

    #[test]
    fn a_key_string_reads_its_weights() {
        let parsed = |raw: &str| parse_api_keys(raw).into_iter().map(|e| (e.key, e.weight)).collect::<Vec<_>>();
        let pair = |key: &str, weight| (key.to_string(), weight);
        assert_eq!(parsed("sk-a:3, sk-b ,sk-c:1"), [pair("sk-a", 3), pair("sk-b", 1), pair("sk-c", 1)]);
        assert_eq!(parsed("id:secret,id:secret:2,sk-z:0"), [pair("id:secret", 1), pair("id:secret", 2), pair("sk-z:0", 1)]);
        assert_eq!(parsed(" , "), []);
    }
}
