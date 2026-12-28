//! Vendor keys that are left alone for a while. What one request met on a key of a provider's pool, the next ones needn't
//! meet too: they go out on another, as long as there is one that doesn't rest. A key alone in its pool, or with the others
//! at rest as well, is asked all the same. What it met is written down for the health report too: a vendor takes many a key
//! that it is only asked about, whatever its account can pay.
//!
//! That is not the circuit breaker's matter ([`super::circuit_breaker`]), which keeps requests from a model, or from a
//! provider, that nothing can be had from.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::providers::{KeyTrouble, PoolKey};

/// A key at rest: for what, and how long yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rest {
    pub why: KeyTrouble,
    pub left: Duration,
}

/// The name that `key` of `provider`'s rests under, for every model there.
pub fn name_of(provider: &str, key: &PoolKey) -> String {
    format!("{provider}#{}", key.whole)
}

/// Where the keys that rest are written down, each under a name its caller gives it: never the key itself.
/// [`LocalKeyRests`] keeps them in this process; the server can supply a store that several replicas share.
#[async_trait]
pub trait KeyRests: Send + Sync {
    /// How each of `names` rests now, in their order.
    async fn resting(&self, names: &[String]) -> Vec<Option<Rest>>;

    /// `name` rests from now on, whatever was written of it before.
    async fn rest(&self, name: &str, rest: Rest);

    /// `name` served a call though it was to rest, and rests no more.
    async fn wake(&self, name: &str);
}

/// The keys that rest, as this process alone knows them.
#[derive(Default)]
pub struct LocalKeyRests(Mutex<HashMap<String, (KeyTrouble, Instant)>>);

#[async_trait]
impl KeyRests for LocalKeyRests {
    async fn resting(&self, names: &[String]) -> Vec<Option<Rest>> {
        let now = Instant::now();
        let kept = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let left = |name: &String| kept.get(name).map(|(why, until)| Rest { why: *why, left: until.saturating_duration_since(now) });
        names.iter().map(|name| left(name).filter(|rest| !rest.left.is_zero())).collect()
    }

    async fn rest(&self, name: &str, rest: Rest) {
        let now = Instant::now();
        let mut kept = self.0.lock().unwrap_or_else(|p| p.into_inner());
        // Those whose rest is over go here, so that the map holds no more than the keys in trouble now.
        kept.retain(|_, (_, until)| *until > now);
        kept.insert(name.to_string(), (rest.why, now + rest.left));
    }

    async fn wake(&self, name: &str) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_rests_as_long_as_it_was_told_to_or_until_it_serves() {
        let rests = LocalKeyRests::default();
        let names = ["a", "b", "c"].map(String::from);
        let whys = async || rests.resting(&names).await.into_iter().map(|rest| rest.map(|rest| rest.why)).collect::<Vec<_>>();
        assert_eq!(whys().await, [None, None, None]);
        rests.rest("a", Rest { why: KeyTrouble::Busy, left: Duration::from_millis(60) }).await;
        rests.rest("c", Rest { why: KeyTrouble::Refused, left: Duration::from_secs(300) }).await;
        assert_eq!(whys().await, [Some(KeyTrouble::Busy), None, Some(KeyTrouble::Refused)]);
        let left = rests.resting(&names[2..]).await[0].unwrap().left;
        assert!((Duration::from_secs(295)..=Duration::from_secs(300)).contains(&left), "{left:?}");

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(whys().await, [None, None, Some(KeyTrouble::Refused)]);
        // What is over is forgotten once another one is written down.
        rests.rest("b", Rest { why: KeyTrouble::NoCredit, left: Duration::from_secs(300) }).await;
        assert_eq!(rests.0.lock().unwrap().len(), 2);
        rests.wake("c").await;
        assert_eq!(whys().await, [None, Some(KeyTrouble::NoCredit), None]);
    }
}
