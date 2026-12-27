//! CPU work proportional to a request's size, kept off the async workers
//! (P15): hashing and decoding a body of up to 25 MiB holds a worker for tens
//! of milliseconds in release, over a second in debug, and every task queued
//! behind it waits.

/// From this size up, work is handed off; below it, the hand-off costs more
/// than the work.
const HAND_OFF_FROM: usize = 1024 * 1024;

/// Run `f`, CPU work proportional to `bytes`, without stalling the async
/// runtime: on a multi-thread runtime and from 1 MiB up, through
/// [`tokio::task::block_in_place`], so the worker's other tasks move to
/// another thread while `f` runs. Otherwise inline: on a current-thread
/// runtime (every `#[tokio::test]`, where `block_in_place` panics), outside
/// a runtime, or for a small input. Synchronous, so callers and their
/// borrows don't change, and nothing is copied.
///
/// Not for a `LocalSet` on a multi-thread runtime, where `block_in_place`
/// panics too; litegen has none.
pub fn cpu_heavy<T>(bytes: usize, f: impl FnOnce() -> T) -> T {
    let multi_thread = tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
    if multi_thread && bytes >= HAND_OFF_FROM {
        tokio::task::block_in_place(f)
    } else {
        f()
    }
}

/// Run `work` on pictures (`util::content::decode_image`) on a blocking
/// thread, one of as many at once as there are cores, 2 to 8, and once there is
/// the `memory` it takes (`util::content::picture_memory`, [`super::heavy`]).
/// Its turn and its memory last until the work ends, whoever still waits for
/// it.
pub async fn image_work<T: Send + 'static>(memory: u64, work: impl FnOnce() -> T + Send + 'static) -> Result<T, tokio::task::JoinError> {
    let turn = turns().clone().acquire_owned().await.expect("the semaphore is never closed");
    let memory = super::heavy::share(memory).await;
    tokio::task::spawn_blocking(move || {
        let _held = (turn, memory);
        work()
    })
    .await
}

/// How many work on pictures at once.
fn turns() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static TURNS: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    TURNS.get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(at_once())))
}

fn at_once() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8)
}

/// Test support: others' pictures in every turn there is, until `ended` says so.
#[cfg(test)]
pub(crate) async fn every_turn_for_pictures(mut ended: tokio::sync::watch::Receiver<bool>) -> impl std::future::Future<Output = ()> {
    let all = turns().clone().acquire_many_owned(at_once() as u32).await.expect("the semaphore is never closed");
    let held = tokio::spawn(async move {
        let _ = ended.wait_for(|over| *over).await;
        drop(all);
    });
    async move { held.await.unwrap() }
}

/// Test support for P15's timing tests: the longest a task on the runtime's
/// one worker waited to run while `work` ran in a task of its own on that
/// worker, and `work`'s value. Call it from
/// `#[tokio::test(flavor = "multi_thread", worker_threads = 1)]`: the test's
/// own body runs on its main thread, every spawned task on the one worker.
/// The ticker runs before the work starts, and wakes once after it ends, so a
/// stall the work caused is always recorded.
#[cfg(test)]
pub(crate) async fn longest_stall_while<T: Send + 'static>(work: impl std::future::Future<Output = T> + Send + 'static) -> (T, std::time::Duration) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let (gap_us, ticks) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let ticker = tokio::spawn({
        let (gap_us, ticks) = (gap_us.clone(), ticks.clone());
        async move {
            let mut last = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_millis(1)).await;
                let now = Instant::now();
                gap_us.fetch_max((now - last).as_micros() as u64, Ordering::Relaxed);
                ticks.fetch_add(1, Ordering::Relaxed);
                last = now;
            }
        }
    });
    while ticks.load(Ordering::Relaxed) < 3 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    gap_us.store(0, Ordering::Relaxed);
    let value = tokio::spawn(work).await.expect("the work ran");
    tokio::time::sleep(Duration::from_millis(50)).await;
    ticker.abort();
    (value, Duration::from_micros(gap_us.load(Ordering::Relaxed)))
}

#[cfg(test)]
mod tests {
    use super::cpu_heavy;

    /// A current-thread runtime (every `#[tokio::test]`) has no other thread
    /// to hand the work to, and a small input isn't worth one: the work runs
    /// where it is, and its value comes back.
    #[tokio::test]
    async fn inline_on_a_current_thread_runtime_and_for_small_inputs() {
        assert_eq!(cpu_heavy(64 * 1024 * 1024, || 7), 7);
        assert_eq!(cpu_heavy(16, || "small"), "small");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn small_inputs_run_inline_on_a_multi_thread_runtime() {
        let here = std::thread::current().id();
        let ran_on = tokio::spawn(async { cpu_heavy(16, || std::thread::current().id()) }).await.unwrap();
        assert_ne!(ran_on, here, "spawned work runs on the worker");
        assert_eq!(cpu_heavy(16, || 1 + 1), 2);
    }

    /// Outside any runtime it just runs.
    #[test]
    fn outside_a_runtime_it_runs_inline() {
        assert_eq!(cpu_heavy(64 * 1024 * 1024, || "outside"), "outside");
    }
}
