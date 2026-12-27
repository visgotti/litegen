use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::sync::RwLock;

/// Where a [`CircuitBreaker`] keeps each streak of failures and the time its
/// breaker opened, by name: a model at a provider, or the gateway's own key
/// there (`ProxyRouter::let_be`). [`LocalBreakerStore`] keeps them in this process.
/// The server can supply a store that several replicas share (`docs/scaling.md`);
/// the engine neither knows nor names it.
///
/// The rules every store follows:
///
/// - `record_failure` counts one more consecutive failure. When the streak
///   has reached `threshold` and no open window is running (none yet, or the
///   last one ended), the breaker opens for a window of `open_for`. So a
///   failed half-open probe opens it again, and a failure during a window
///   leaves the window's end where it was.
/// - `record_success` clears the streak and a window that has ended. While a
///   window of `open_for` is running it changes nothing: the success is from
///   a request sent before the breaker opened, and says nothing about the
///   vendor now (a vendor that sheds new requests while it finishes the
///   ones it accepted would otherwise make the breaker flap). So an open
///   window always runs its full length.
/// - `is_open` is true while a window is running.
/// - `open_remaining` is how long the running window has left, `None` when
///   none runs, and `open` has every name whose window runs.
#[async_trait]
pub trait BreakerStore: Send + Sync {
    async fn is_open(&self, name: &str, open_for: Duration) -> bool;

    /// Whether this closed a breaker: its window had ended, and nothing had
    /// gone well since.
    async fn record_success(&self, name: &str, open_for: Duration) -> bool;

    /// How long the streak is, if this opened a window.
    async fn record_failure(&self, name: &str, threshold: u32, open_for: Duration) -> Option<u32>;

    /// Every name whose window runs now, with how long each has left.
    async fn open(&self, open_for: Duration) -> Vec<(String, Duration)>;

    /// How long the window running for `name` has left: `None` when none
    /// runs. A store that can only say whether one runs answers the whole
    /// window, an upper bound.
    async fn open_remaining(&self, name: &str, open_for: Duration) -> Option<Duration> {
        self.is_open(name, open_for).await.then_some(open_for)
    }
}

struct BreakerState {
    consecutive_failures: u32,
    opened_at: Option<Instant>,
}

impl BreakerState {
    fn new() -> Self {
        Self {
            consecutive_failures: 0,
            opened_at: None,
        }
    }

    fn is_open(&self, open_for: Duration) -> bool {
        self.remaining(open_for).is_some()
    }

    /// How long the running window has left: `None` when none runs. Once
    /// open_for has elapsed, calls go through again. The streak still
    /// stands, so the first failure opens another window, and a success
    /// clears it.
    fn remaining(&self, open_for: Duration) -> Option<Duration> {
        let opened_at = self.opened_at?;
        Some(open_for.saturating_sub(opened_at.elapsed())).filter(|left| !left.is_zero())
    }
}

/// The streaks of this process alone: one map, behind one lock.
#[derive(Default)]
pub struct LocalBreakerStore {
    state: RwLock<HashMap<String, BreakerState>>,
}

#[async_trait]
impl BreakerStore for LocalBreakerStore {
    async fn is_open(&self, name: &str, open_for: Duration) -> bool {
        let state = self.state.read().await;
        state.get(name).map(|s| s.is_open(open_for)).unwrap_or(false)
    }

    async fn open_remaining(&self, name: &str, open_for: Duration) -> Option<Duration> {
        let state = self.state.read().await;
        state.get(name).and_then(|s| s.remaining(open_for))
    }

    async fn open(&self, open_for: Duration) -> Vec<(String, Duration)> {
        let state = self.state.read().await;
        state.iter().filter_map(|(name, s)| Some((name.clone(), s.remaining(open_for)?))).collect()
    }

    async fn record_success(&self, name: &str, open_for: Duration) -> bool {
        let mut state = self.state.write().await;
        let entry = state.entry(name.to_string()).or_insert_with(BreakerState::new);
        // A success during a window ends nothing (see the trait's rules).
        if entry.is_open(open_for) {
            return false;
        }
        entry.consecutive_failures = 0;
        entry.opened_at.take().is_some()
    }

    async fn record_failure(&self, name: &str, threshold: u32, open_for: Duration) -> Option<u32> {
        let mut state = self.state.write().await;
        let entry = state.entry(name.to_string()).or_insert_with(BreakerState::new);
        entry.consecutive_failures += 1;
        // Opens when the streak is long enough and no window is running: none
        // yet, or the last one ended (a failed half-open probe opens it again).
        if entry.consecutive_failures >= threshold && entry.opened_at.is_none_or(|t| t.elapsed() >= open_for) {
            entry.opened_at = Some(Instant::now());
            return Some(entry.consecutive_failures);
        }
        None
    }
}

/// Tracks streaks of failures by name and opens that one's circuit after
/// `threshold` failures in a row, preventing calls for `open_for`.
pub struct CircuitBreaker {
    store: Arc<dyn BreakerStore>,
    /// Both live: gateway settings change them (`docs/gateway-settings.md`).
    threshold: AtomicU32,
    open_for_ms: AtomicU64,
}

impl CircuitBreaker {
    /// A breaker whose streaks live in this process.
    pub fn new(threshold: u32, open_for: Duration) -> Self {
        Self::with_store(threshold, open_for, Arc::new(LocalBreakerStore::default()))
    }

    /// A breaker whose streaks live in `store`.
    pub fn with_store(threshold: u32, open_for: Duration, store: Arc<dyn BreakerStore>) -> Self {
        Self {
            store,
            threshold: AtomicU32::new(threshold),
            open_for_ms: AtomicU64::new(open_for.as_millis() as u64),
        }
    }

    /// New settings: the threshold counts from the next failure, the open
    /// time from the next check, for streaks already tracked too.
    pub fn reconfigure(&self, threshold: u32, open_for: Duration) {
        self.threshold.store(threshold, Ordering::SeqCst);
        self.open_for_ms.store(open_for.as_millis() as u64, Ordering::SeqCst);
    }

    fn open_for(&self) -> Duration {
        Duration::from_millis(self.open_for_ms.load(Ordering::SeqCst))
    }

    /// Returns `true` if the breaker of this name is open (skip the call).
    pub async fn is_open(&self, name: &str) -> bool {
        self.store.is_open(name, self.open_for()).await
    }

    /// How long the breaker of this name stays open: `None` when it is
    /// closed (make the call). One check, like [`Self::is_open`].
    pub async fn open_remaining(&self, name: &str) -> Option<Duration> {
        self.store.open_remaining(name, self.open_for()).await
    }

    /// Every name whose breaker is open, with how long each stays so.
    pub async fn open(&self) -> Vec<(String, Duration)> {
        self.store.open(self.open_for()).await
    }

    /// Call after a successful provider response. Resets the failure counter,
    /// unless a window is running: a request sent before the breaker opened
    /// that comes back fine during the window ends nothing. Whether this closed
    /// a breaker that had opened.
    pub async fn record_success(&self, name: &str) -> bool {
        self.store.record_success(name, self.open_for()).await
    }

    /// Call after a failed provider response. Opens the breaker once threshold
    /// is hit. A failure after an open window has ended (half-open) opens it
    /// again, since the streak is still over the threshold; a failure while the
    /// window is running does not extend it. How many failures there were in a
    /// row, if this opened the breaker.
    pub async fn record_failure(&self, name: &str) -> Option<u32> {
        self.store.record_failure(name, self.threshold.load(Ordering::SeqCst), self.open_for()).await
    }
}

#[cfg(test)]
#[path = "circuit_breaker_tests.rs"]
mod circuit_breaker_tests;
