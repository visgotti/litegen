//! The vendor keys at rest that all replicas know of: the Redis side of `proxy::key_rests::KeyRests` (`docs/scaling.md`).
//!
//! Each is a string under `key(["key-rest", name])` that holds why the key rests and expires when its rest is over, by
//! Redis's own clock. `name` holds the provider and a mark made of the key, never the key.
//!
//! While Redis can't be reached, a replica goes by what it met itself: everything is written down in this process too
//! ([`LocalKeyRests`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;

use super::{SharedError, SharedRedis, Throttle};
use crate::providers::KeyTrouble;
use crate::proxy::key_rests::{KeyRests, LocalKeyRests, Rest};

/// Why each of `KEYS` rests and for how many milliseconds yet, as `why left`, or an empty text for one that doesn't: in one
/// step, so that no key's rest ends between the two questions. Nothing is written.
const RESTING_SCRIPT_SOURCE: &str = r#"
local found = {}
for i, key in ipairs(KEYS) do
  local why = redis.call('GET', key)
  found[i] = why and (why .. ' ' .. redis.call('PTTL', key)) or ''
end
return found
"#;

static RESTING: std::sync::LazyLock<redis::Script> = std::sync::LazyLock::new(|| redis::Script::new(RESTING_SCRIPT_SOURCE));

/// The keys at rest that the replicas know of through Redis. See the module docs.
pub struct RedisKeyRests {
    shared: Arc<SharedRedis>,
    /// What this replica met itself: the answer while Redis is out.
    local: LocalKeyRests,
    fallback_warning: Throttle,
}

impl RedisKeyRests {
    pub fn new(shared: Arc<SharedRedis>) -> Self {
        Self { shared, local: LocalKeyRests::default(), fallback_warning: Throttle::new() }
    }

    fn key(&self, name: &str) -> String {
        self.shared.key(&["key-rest", name])
    }

    /// Say, at most once a minute, that the replicas don't hear of one another's keys.
    fn note_fallback(&self, error: &SharedError) {
        if self.fallback_warning.due(Instant::now()) {
            tracing::warn!(%error, "Redis did not answer about the vendor keys at rest; this replica goes by what it met itself until it does");
        }
    }
}

fn read(said: &str) -> Option<Rest> {
    let (why, left) = said.split_once(' ')?;
    let left = Duration::from_millis(left.parse().ok()?);
    Some(Rest { why: KeyTrouble::named(why)?, left }).filter(|rest| !rest.left.is_zero())
}

#[async_trait]
impl KeyRests for RedisKeyRests {
    async fn resting(&self, names: &[String]) -> Vec<Option<Rest>> {
        if names.is_empty() {
            return Vec::new();
        }
        let keys: Vec<String> = names.iter().map(|name| self.key(name)).collect();
        let asked: Result<Vec<String>, SharedError> = self
            .shared
            .run(|mut connection| async move {
                let mut invocation = RESTING.prepare_invoke();
                keys.iter().for_each(|key| {
                    invocation.key(key.as_str());
                });
                invocation.invoke_async(&mut connection).await
            })
            .await;
        match asked {
            Ok(said) => said.iter().map(|said| read(said)).collect(),
            Err(error) => {
                self.note_fallback(&error);
                self.local.resting(names).await
            }
        }
    }

    async fn rest(&self, name: &str, rest: Rest) {
        self.local.rest(name, rest).await;
        let (key, left) = (self.key(name), (rest.left.as_millis() as u64).max(1));
        let written: Result<(), SharedError> = self
            .shared
            .run(|mut connection| async move { redis::cmd("SET").arg(&key).arg(rest.why.as_str()).arg("PX").arg(left).query_async(&mut connection).await })
            .await;
        if let Err(error) = written {
            self.note_fallback(&error);
        }
    }

    async fn wake(&self, name: &str) {
        self.local.wake(name).await;
        let key = self.key(name);
        let forgotten: Result<(), SharedError> =
            self.shared.run(|mut connection| async move { redis::cmd("DEL").arg(&key).query_async(&mut connection).await }).await;
        if let Err(error) = forgotten {
            self.note_fallback(&error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::testing::{dead_redis, flush_keys, two_shared};

    fn refused(left: Duration) -> Rest {
        Rest { why: KeyTrouble::Refused, left }
    }

    /// What one replica met on a key, the others needn't: and one on which it serves again is awake for all.
    #[tokio::test]
    async fn the_replicas_know_of_one_anothers_keys_at_rest() {
        let Some((sa, sb)) = two_shared().await else { return };
        let (a, b) = (RedisKeyRests::new(sa.clone()), RedisKeyRests::new(sb));
        let names = ["openai#1", "openai#2", "openai#3"].map(String::from);
        a.rest(&names[0], refused(Duration::from_secs(300))).await;
        a.rest(&names[2], Rest { why: KeyTrouble::Busy, left: Duration::from_millis(400) }).await;
        let seen = b.resting(&names).await;
        assert_eq!(seen.iter().map(|rest| rest.map(|rest| rest.why)).collect::<Vec<_>>(), [Some(KeyTrouble::Refused), None, Some(KeyTrouble::Busy)]);
        assert!((Duration::from_secs(290)..=Duration::from_secs(300)).contains(&seen[0].unwrap().left), "{seen:?}");
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert_eq!(b.resting(&names[2..]).await, [None], "its rest is over");
        b.wake(&names[0]).await;
        assert_eq!(a.resting(&names).await, [None, None, None]);
        flush_keys(&sa).await;
    }

    #[tokio::test]
    async fn without_redis_a_replica_goes_by_what_it_met_itself() {
        for fail_closed in [false, true] {
            let rests = RedisKeyRests::new(dead_redis(fail_closed).await);
            let names = ["openai#1".to_string(), "openai#2".to_string()];
            rests.rest(&names[0], refused(Duration::from_secs(300))).await;
            assert_eq!(rests.resting(&names).await.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false]);
            rests.wake(&names[0]).await;
            assert_eq!(rests.resting(&names).await, [None, None]);
        }
    }
}
