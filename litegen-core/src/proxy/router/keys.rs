//! A provider's keys, as one request goes through them.
//!
//! No key that can't be used fails a request that another one can serve. A call that is turned down for its key's sake goes
//! out at once on the next that this request hasn't tried, and that key rests (`proxy::key_rests`), so that later requests
//! start on another. Only once every key was tried does the request fail, or wait as it waits for any vendor that is busy.

use super::*;
use crate::providers::{KeyTrouble, PoolKey, Shunned};
use crate::proxy::key_rests::Rest;
use std::time::Duration;

/// The keys that a request's calls to one provider, for one row there, may go out on.
pub(super) struct KeyRing {
    provider: String,
    model: String,
    /// Whether they are the gateway's own, and not the caller's organization's.
    gateways: bool,
    /// The one that the request can't leave: what it works on is on that account alone.
    bound: Option<JobKey>,
    keys: Vec<Held>,
    /// What the vendor said on the keys that were tried, by the trouble that passes first.
    told: Option<Told>,
}

struct Held {
    key: PoolKey,
    /// It is left alone until then, while another will do.
    until: Option<Instant>,
    /// What this request met on it.
    met: Option<KeyTrouble>,
    /// It was tried since the request last waited.
    tried: bool,
}

impl Held {
    /// Whether another call of this request has nothing to look for on it.
    fn spent(&self) -> bool {
        self.tried || self.met.is_some_and(|met| !met.passes())
    }
}

/// A key's trouble, until when it was told to rest for it, and the vendor's own words.
struct Told {
    trouble: KeyTrouble,
    until: Instant,
    error: ProviderError,
}

impl KeyRing {
    /// Choose the key that `job`, whose next call is a new start, goes out on: not one of those that turned this request
    /// down, and not one that rests, while there is another.
    pub(super) fn choose(&self, job: &JobKey) {
        if self.bound.is_some() {
            return;
        }
        let now = Instant::now();
        let left = |held: &Held| if held.spent() { Duration::MAX } else { held.until.map_or(Duration::ZERO, |until| until.saturating_duration_since(now)) };
        let shunned: Shunned = self.keys.iter().map(|held| (held.key.mark.clone(), left(held))).filter(|(_, left)| !left.is_zero()).collect();
        job.start_over(shunned);
    }

    /// The key of the request's next call.
    pub(super) fn next(&self) -> JobKey {
        let job = self.bound.clone().unwrap_or_default();
        self.choose(&job);
        job
    }

    fn held(&self, job: &JobKey) -> Option<&Held> {
        let mark = job.mark()?;
        self.keys.iter().find(|held| held.key.mark == mark)
    }

    /// What the log calls the key that `job` went out on.
    pub(super) fn name_of(&self, job: &JobKey) -> &str {
        self.held(job).map_or("-", |held| held.key.name.as_str())
    }

    /// The request waited, so that a key that was busy may be asked again.
    pub(super) fn waited(&mut self) {
        self.keys.iter_mut().for_each(|held| held.tried = false);
    }

    /// What the vendor said on the keys that turned the request down, by the trouble that passes first.
    pub(super) fn told(&mut self) -> Option<(KeyTrouble, ProviderError)> {
        self.told.take().map(|told| (told.trouble, told.error))
    }

    /// Whether no call to the provider can be served on these keys, whichever row it runs.
    fn of_no_use(&self) -> bool {
        self.keys.iter().all(|held| held.met.is_some_and(|met| met != KeyTrouble::NotAllowed))
    }

    /// The names that `key` rests under: for every row, and for this one alone.
    fn rest_names(&self, key: &PoolKey) -> [String; 2] {
        let everywhere = format!("{}#{}", self.provider, key.mark);
        let here = format!("{everywhere}#{}", self.model);
        [everywhere, here]
    }
}

impl ProxyRouter {
    /// The keys that calls to `provider` for its row `model` may go out on: the org's own (`creds`), else the gateway's;
    /// `bound` alone, when the request is tied to that one.
    pub(super) async fn ring_of(&self, provider: &str, model: &str, creds: Option<&ProviderCredentials>, bound: Option<JobKey>) -> KeyRing {
        let keys = self.registry.keys_of(provider, creds).await;
        let keys = keys.into_iter().map(|key| Held { key, until: None, met: None, tried: false }).collect();
        let mut ring = KeyRing { provider: provider.to_string(), model: model.to_string(), gateways: creds.is_none(), bound, keys, told: None };
        // One key alone is asked whether or not it rests.
        if ring.keys.len() > 1 && ring.bound.is_none() {
            let names: Vec<String> = ring.keys.iter().flat_map(|held| ring.rest_names(&held.key)).collect();
            let rests = self.key_rests.resting(&names).await;
            let now = Instant::now();
            for (held, rests) in ring.keys.iter_mut().zip(rests.chunks(2)) {
                held.until = rests.iter().flatten().map(|rest| now + rest.left).max();
            }
        }
        ring
    }

    /// The vendor turned a call on `job`'s key down with `error`, for that key's sake (`trouble`), and made nothing. The
    /// key rests now. `true`: there is another, and the same call may go out on it at once. Otherwise every key was tried,
    /// and [`KeyRing::told`] is what came of it. So it is of a key that isn't one of these, or that was tried already: its
    /// operator changed them while the request was under way, and the pool has no other to give.
    pub(super) async fn turned_down(&self, ring: &mut KeyRing, job: &JobKey, trouble: KeyTrouble, error: ProviderError) -> bool {
        let rest = Rest { why: trouble, left: trouble.rest(&error) };
        let until = Instant::now() + rest.left;
        let at = job.mark().and_then(|mark| ring.keys.iter().position(|held| held.key.mark == mark));
        let another = at.is_some_and(|at| !ring.keys[at].spent());
        if let Some(at) = at {
            // The only one is asked whether or not it rests.
            if ring.keys.len() > 1 && !rest.left.is_zero() {
                let [everywhere, here] = ring.rest_names(&ring.keys[at].key);
                self.key_rests.rest(if trouble == KeyTrouble::NotAllowed { &here } else { &everywhere }, rest).await;
            }
            let held = &mut ring.keys[at];
            (held.met, held.until, held.tried) = (Some(trouble), Some(until), true);
            // An org's own key is the org's to see to, and a busy one is nobody's yet.
            if ring.gateways && !trouble.passes() {
                let model = (trouble == KeyTrouble::NotAllowed).then(|| ring.model.clone());
                self.tell(News::KeyTrouble { provider: ring.provider.clone(), key: held.key.name.clone(), trouble, model, error: error.words() });
            }
        }
        let first = |told: &Told| trouble > told.trouble || (trouble == told.trouble && until < told.until);
        if ring.told.as_ref().is_none_or(first) {
            ring.told = Some(Told { trouble, until, error });
        }
        if another && ring.bound.is_none() && ring.keys.iter().any(|held| !held.spent()) {
            info!(provider = %ring.provider, trouble = trouble.as_str(), "another of the provider's keys is asked");
            return true;
        }
        if let Some(told) = ring.told.as_ref().filter(|told| ring.gateways && told.trouble != KeyTrouble::NotAllowed && ring.of_no_use()) {
            let busy = told.trouble.passes();
            // Of a key that is refused or can't pay the operator has heard.
            if let Some(news) = self.failed_again(&ring.provider, None, &told.error.words()).await.filter(|_| busy) {
                self.tell(news);
            }
        }
        false
    }

    /// How each of the gateway's own keys at `provider` rests now, whichever model it is for, in the pool's order.
    pub async fn gateways_keys_at_rest(&self, provider: &str) -> Vec<Option<Rest>> {
        let keys = self.registry.keys_of(provider, None).await;
        let names: Vec<String> = keys.iter().map(|key| format!("{provider}#{}", key.mark)).collect();
        self.key_rests.resting(&names).await
    }

    /// A call on `job`'s key was served: a key that was to rest needn't any more.
    pub(super) async fn served_on(&self, ring: &KeyRing, job: &JobKey) {
        if let Some(held) = ring.held(job).filter(|held| held.until.is_some()) {
            for name in ring.rest_names(&held.key) {
                self.key_rests.wake(&name).await;
            }
        }
    }
}

