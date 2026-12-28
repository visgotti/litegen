//! Background loops that outlive a panic, or a database that never answers, in
//! one round of their work.
//!
//! A tokio task that panics ends, and a loop running in it stops for good:
//! nothing restarts it, and nothing looks at its handle before shutdown. So
//! each round of litegen's background loops (a poller tick and each row in
//! it, a retention sweep, a config sync, an OAuth purge) runs under
//! [`guarded`]: a panic is logged with its text, and the loop goes on to its
//! next round.
//!
//! A round that hangs stops its loop as well. Each statement to a Postgres that
//! has gone silent has its end (`db::postgres`), and a round of many of them
//! has as many, while requests on new connections are answered and all looks
//! well. So a loop's
//! round runs under [`Loop::round`], which gives it up in the end, and
//! [`LAST_ROUND`] says when each loop last finished one. What a round starts
//! on a task of its own (a job's poll, a webhook's attempt) runs [`within`] a
//! limit as well, or the job would stay in this replica's hands for good.

use std::any::Any;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures::FutureExt as _;

/// The text a panic carried, for the log.
pub fn panic_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no text".to_string()
    }
}

/// Run one round of a loop's work. A panic in it is logged as `what`
/// panicking, with its text, and gives `None`: the caller's loop goes on.
///
/// Whatever the round held (a permit, a claim) is dropped as the panic
/// unwinds, as it would be when a task ends.
pub async fn guarded<T>(what: &'static str, round: impl Future<Output = T>) -> Option<T> {
    match AssertUnwindSafe(round).catch_unwind().await {
        Ok(value) => Some(value),
        Err(payload) => {
            tracing::error!(panic = %panic_text(&*payload), "{what} panicked; the next round runs at its time");
            None
        }
    }
}

/// The waits before each further try at what a start needs from its database,
/// about 8 s in all.
pub const BOOT_RETRY_WAITS: [Duration; 5] =
    [Duration::from_millis(250), Duration::from_millis(500), Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)];

/// What a start needs from its database, asked for again after each of `waits`
/// when the database answers with an error. What it holds and this version
/// can't read stays so, and isn't asked for again.
pub async fn from_database<T>(waits: &[Duration], mut ask: impl AsyncFnMut() -> Result<T, sqlx::Error>) -> Result<T, sqlx::Error> {
    for wait in waits {
        match ask().await {
            Err(e) if !matches!(e, sqlx::Error::Decode(_)) => {
                tracing::warn!(error = %e, "the database answered a start with an error: asking again in {} ms", wait.as_millis());
                tokio::time::sleep(*wait).await;
            }
            answer => return answer,
        }
    }
    ask().await
}

/// Run `work`, for `limit` at most. `None` when it was given up there: dropped
/// where it stood, as a panic would drop it, and logged as `what`.
///
/// Whatever a loop's work asks of others has limits of its own, which end it
/// long before. What this ends is one that waits for a database gone silent.
pub async fn within<T>(limit: Duration, what: &str, work: impl Future<Output = T>) -> Option<T> {
    let ended = tokio::time::timeout(limit, work).await.ok();
    if ended.is_none() {
        tracing::error!(
            limit_secs = limit.as_secs(),
            "{what} did not end in time and is given up: the database it waited for may have gone silent; it is tried again at its time"
        );
    }
    ended
}

/// The gauge of when each of this replica's loops last finished a round, in
/// Unix seconds, by its `loop`: `time() - litegen_loop_last_round_timestamp_seconds`
/// is how long ago.
pub const LAST_ROUND: &str = "litegen_loop_last_round_timestamp_seconds";

/// One of litegen's background loops: its label on [`LAST_ROUND`], and how long
/// one round of it may take, which is longer than any that gets its answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loop {
    pub name: &'static str,
    /// What the log calls a round of it.
    round: &'static str,
    pub limit: Duration,
}

impl Loop {
    const fn new(name: &'static str, round: &'static str, limit_secs: u64) -> Self {
        Self { name, round, limit: Duration::from_secs(limit_secs) }
    }

    /// Claims the jobs that are due for a poll; each is asked about and
    /// delivered on its own.
    pub const POLLER: Self = Self::new("poller", "a poller round", 120);
    /// Claims the webhook deliveries that are due; each is sent on its own.
    pub const WEBHOOKS: Self = Self::new("webhooks", "a webhook outbox tick", 60);
    /// Renews the leases of the requests under way, which lapse 2 minutes after
    /// their last renewal, and gives back those of a replica that died.
    pub const RESERVATIONS: Self = Self::new("reservations", "a round of the reservations' upkeep", 45);
    /// Reads what other replicas saved.
    pub const SETTINGS: Self = Self::new("settings", "a runtime configuration refresh", 60);
    /// Deletes a batch of the files that are due, each in a time of its own.
    pub const FILES: Self = Self::new("files", "a pass over the files to delete", crate::proxy::tenant_files::HOLD.as_secs());
    /// Works through hours of deletes when many are due, within budgets.
    pub const RETENTION: Self = Self::new("retention", "a retention sweep", 3 * 3600);
    /// Counts what waits, for the metrics.
    pub const METRICS: Self = Self::new("metrics", "a count for the metrics", 15);
    /// Deletes the expired rows of MCP sign-ins.
    pub const MCP_SIGN_INS: Self = Self::new("mcp_sign_ins", "an MCP OAuth purge", 600);

    /// Run one round of this loop's work. `None` when it panicked
    /// ([`guarded`]) or was given up at its limit ([`within`]). The next round
    /// runs at its time.
    pub async fn round<T>(self, work: impl Future<Output = T>) -> Option<T> {
        let ended = within(self.limit, self.round, guarded(self.round, work)).await.flatten();
        if ended.is_some() {
            metrics::gauge!(LAST_ROUND, "loop" => self.name).set(chrono::Utc::now().timestamp() as f64);
        }
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call to a database that has gone silent never returns, and the loop that made it never went on, with nothing in
    /// the log and nothing on the metrics.
    #[tokio::test(start_paused = true)]
    async fn a_round_that_hangs_is_given_up_and_the_loop_goes_on() {
        let handle = crate::api::metrics::init_prometheus();
        let each = Loop { name: "test_hangs", round: "a test's round", limit: Duration::from_secs(60) };
        let finished = || handle.render().lines().any(|line| line.starts_with(LAST_ROUND) && line.contains("test_hangs"));
        let started = tokio::time::Instant::now();
        assert_eq!(each.round(std::future::pending::<u8>()).await, None);
        assert_eq!(started.elapsed(), each.limit);
        assert!(!finished(), "it did not finish a round");
        let panicked: Option<u8> = each.round(async { panic!("a round that panics") }).await;
        assert!(panicked.is_none() && !finished());
        assert_eq!(each.round(async { 7 }).await, Some(7));
        assert!(finished(), "{}", handle.render());
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_asks_a_database_that_fails_again_but_not_one_whose_answer_it_cannot_read() {
        let asked = async |fails: usize, with: fn() -> sqlx::Error| {
            let mut times = 0;
            let answer = from_database(&BOOT_RETRY_WAITS, async || {
                times += 1;
                if times <= fails {
                    Err(with())
                } else {
                    Ok(times)
                }
            })
            .await;
            (answer.ok(), times)
        };
        assert_eq!(asked(0, || sqlx::Error::PoolTimedOut).await, (Some(1), 1));
        assert_eq!(asked(3, || sqlx::Error::PoolTimedOut).await, (Some(4), 4));
        assert_eq!(asked(9, || sqlx::Error::PoolTimedOut).await, (None, 6), "it gives up after the last wait");
        assert_eq!(asked(9, || sqlx::Error::Decode("unreadable".into())).await, (None, 1));
    }

    #[tokio::test]
    async fn a_round_that_panics_gives_none_and_one_that_ends_gives_its_value() {
        assert_eq!(guarded("a round", async { 7 }).await, Some(7));
        let panicked: Option<u8> = guarded("a round", async { panic!("a round that panics") }).await;
        assert_eq!(panicked, None);
    }

    #[test]
    fn a_panics_text_is_read_whether_it_was_formatted_or_not() {
        let fixed = std::panic::catch_unwind(|| panic!("fixed text")).unwrap_err();
        assert_eq!(panic_text(&*fixed), "fixed text");
        let formatted = std::panic::catch_unwind(|| panic!("formatted {}", 7)).unwrap_err();
        assert_eq!(panic_text(&*formatted), "formatted 7");
        let other = std::panic::catch_unwind(|| std::panic::panic_any(7_u8)).unwrap_err();
        assert_eq!(panic_text(&*other), "a panic with no text");
    }
}
