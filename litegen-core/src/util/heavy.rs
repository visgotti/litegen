//! The memory that heavy work shares. A picture decoded and put together
//! again, or a mesh read, turned and written, takes many times what its file
//! does, for a moment. Each kind of such work runs in slots of its own, by the
//! cores; this is what keeps all kinds together from taking more than the
//! machine has. Whoever runs the engine says once how much there is
//! ([`set_aside`]). Until then the slots alone count.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// What one piece of work holds of the memory, until it is dropped. It goes
/// with the work, not with whoever waits for that: a blocking thread can't be
/// stopped, and holds what it holds.
#[derive(Debug, Default)]
pub struct Share {
    _held: Option<OwnedSemaphorePermit>,
}

/// Memory that pieces of work take turns in, counted in MiB.
struct SetAside {
    free: Arc<Semaphore>,
    in_all: u32,
}

impl SetAside {
    fn of(bytes: u64) -> Self {
        let in_all = u32::try_from(bytes >> 20).unwrap_or(u32::MAX).max(1);
        Self { free: Arc::new(Semaphore::new(in_all as usize)), in_all }
    }

    fn mib(&self, bytes: u64) -> u32 {
        u32::try_from(bytes.div_ceil(1 << 20)).unwrap_or(u32::MAX).min(self.in_all)
    }

    /// Whether there are so many `bytes` in all.
    fn has(&self, bytes: usize) -> bool {
        bytes as u64 <= u64::from(self.in_all) << 20
    }

    async fn share(&self, bytes: u64) -> Share {
        // Nobody closes it, so nobody waits in vain.
        Share { _held: self.free.clone().acquire_many_owned(self.mib(bytes)).await.ok() }
    }

    /// [`in_shares`], of this memory.
    async fn in_shares<T: Send + 'static, E: Send + 'static>(
        &self,
        first: u64,
        wait: Duration,
        more: fn(&E) -> Option<usize>,
        work: impl Fn(Option<usize>) -> Result<T, E> + Send + Sync + 'static,
    ) -> Result<Result<T, E>, NotDone> {
        let work = Arc::new(work);
        let mut bytes = first;
        loop {
            let mib = self.mib(bytes).max(1);
            let share = tokio::time::timeout(wait, self.share(bytes)).await.map_err(|_| NotDone::NoRoom)?;
            let has = usize::try_from(u64::from(mib) << 20).unwrap_or(usize::MAX);
            let done = on_a_thread(share, work.clone(), Some(has)).await?;
            let takes = match &done {
                Err(e) if mib < self.in_all => more(e),
                _ => None,
            };
            // Run with everything, one that takes more would only be refused
            // again, once nothing else runs.
            let Some(takes) = takes.filter(|takes| self.has(*takes)) else { return Ok(done) };
            bytes = takes.max(has.saturating_mul(4)) as u64;
        }
    }
}

/// Run `work` on a blocking thread, with its share until it ends.
async fn on_a_thread<T: Send + 'static, E: Send + 'static>(
    share: Share,
    work: Arc<impl Fn(Option<usize>) -> Result<T, E> + Send + Sync + 'static>,
    has: Option<usize>,
) -> Result<Result<T, E>, NotDone> {
    let done = tokio::task::spawn_blocking(move || {
        let _held = share;
        work(has)
    });
    done.await.map_err(NotDone::Broke)
}

static SET_ASIDE: OnceLock<SetAside> = OnceLock::new();

/// Let heavy work take `bytes` of memory together, from now on. Said once: a
/// second word changes nothing.
pub fn set_aside(bytes: u64) {
    let _ = SET_ASIDE.set(SetAside::of(bytes));
}

/// A share of `bytes` for one piece of work, once there is as much: whoever
/// asks first has it first, however small what others ask is. Work that takes
/// more than there is in all has all of it, and runs alone.
pub async fn share(bytes: u64) -> Share {
    match SET_ASIDE.get() {
        Some(set_aside) => set_aside.share(bytes).await,
        None => Share::default(),
    }
}

/// How much memory was set aside, in bytes, if anything was said.
pub fn in_all() -> Option<u64> {
    SET_ASIDE.get().map(|set_aside| u64::from(set_aside.in_all) << 20)
}

/// Why [`in_shares`] came to nothing.
#[derive(Debug)]
pub enum NotDone {
    /// No share came free for as long as the caller waits.
    NoRoom,
    /// The work broke off: a bug in it.
    Broke(tokio::task::JoinError),
}

/// Run `work` on a blocking thread in a share of the memory: work that finds
/// out what it takes only as it goes, and holds itself to the bytes that it is
/// told it has. It has `first` bytes to begin with. Where its error says that it
/// would take `more`, it is run again in a share of that, or of four times the
/// last where that is more, until it has all there is; then its error stands,
/// and so does one that asks for more than all. `None` stands for no bound, where nothing was set aside. Nobody waits longer
/// than `wait` for a share.
pub async fn in_shares<T: Send + 'static, E: Send + 'static>(
    first: u64,
    wait: Duration,
    more: fn(&E) -> Option<usize>,
    work: impl Fn(Option<usize>) -> Result<T, E> + Send + Sync + 'static,
) -> Result<Result<T, E>, NotDone> {
    match SET_ASIDE.get() {
        Some(set_aside) => set_aside.in_shares(first, wait, more, work).await,
        None => on_a_thread(Share::default(), Arc::new(work), None).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    async fn soon(set_aside: &SetAside, bytes: u64) -> Option<Share> {
        tokio::time::timeout(Duration::from_millis(50), set_aside.share(bytes)).await.ok()
    }

    #[tokio::test]
    async fn work_waits_until_the_memory_it_takes_is_free() {
        let set_aside = SetAside::of(100 * MIB);
        let first = soon(&set_aside, 60 * MIB).await.expect("there is as much");
        assert!(soon(&set_aside, 60 * MIB).await.is_none(), "both don't fit");
        let small = soon(&set_aside, 40 * MIB).await.expect("these do");
        assert!(soon(&set_aside, 1).await.is_none(), "all of it is taken");
        drop(first);
        assert!(soon(&set_aside, 60 * MIB).await.is_some(), "and free again");
        drop(small);
        assert_eq!(set_aside.free.available_permits(), 100);
    }

    /// The largest file a small machine is asked to work on may take more than
    /// there is set aside: it is worked on all the same, with nothing beside it.
    #[tokio::test]
    async fn work_that_takes_more_than_there_is_runs_alone() {
        let set_aside = SetAside::of(100 * MIB);
        let large = soon(&set_aside, 2_000 * MIB).await.expect("nothing else runs");
        assert!(soon(&set_aside, MIB).await.is_none(), "and nothing does beside it");
        drop(large);
        let small = soon(&set_aside, MIB).await.expect("now it does");
        assert!(soon(&set_aside, u64::MAX).await.is_none());
        drop(small);
        assert!(soon(&set_aside, u64::MAX).await.is_some());
    }

    /// A large piece isn't passed over for ever by small ones that come later.
    #[tokio::test]
    async fn who_asks_first_has_it_first() {
        let set_aside = Arc::new(SetAside::of(100 * MIB));
        let held = set_aside.share(10 * MIB).await;
        let large = tokio::spawn({
            let set_aside = set_aside.clone();
            async move { set_aside.share(100 * MIB).await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(soon(&set_aside, MIB).await.is_none(), "there is room for it, and somebody before it");
        drop(held);
        let large = tokio::time::timeout(Duration::from_secs(5), large).await.expect("its turn").unwrap();
        assert!(soon(&set_aside, MIB).await.is_none());
        drop(large);
        assert!(soon(&set_aside, MIB).await.is_some());
    }

    /// Whoever gives up waiting takes nothing with it.
    #[tokio::test]
    async fn giving_up_leaves_the_memory_to_others() {
        let set_aside = SetAside::of(10 * MIB);
        let held = set_aside.share(4 * MIB).await;
        assert!(soon(&set_aside, 10 * MIB).await.is_none());
        assert!(soon(&set_aside, 6 * MIB).await.is_some());
        drop(held);
        assert_eq!(set_aside.free.available_permits(), 10);
    }

    /// What the work was told it has, each time it ran, and what came of it:
    /// it takes `needs` MiB, and says so.
    async fn run(set_aside: &SetAside, first: u64, needs: usize) -> (Vec<Option<usize>>, Result<(), usize>) {
        let told = Arc::new(std::sync::Mutex::new(Vec::new()));
        let work = {
            let told = told.clone();
            move |has: Option<usize>| {
                told.lock().unwrap().push(has.map(|bytes| bytes >> 20));
                if has.is_some_and(|bytes| bytes >> 20 < needs) {
                    Err(needs << 20)
                } else {
                    Ok(())
                }
            }
        };
        let done = set_aside.in_shares(first * MIB, Duration::from_secs(5), |needs: &usize| Some(*needs), work).await.unwrap();
        let told = told.lock().unwrap().clone();
        (told, done.map_err(|needs| needs >> 20))
    }

    /// A small file has a small share. One that turns out to take more has more,
    /// up to all there is, and one that takes more than that is refused.
    #[tokio::test]
    async fn work_has_as_much_as_it_turns_out_to_take() {
        let set_aside = SetAside::of(100 * MIB);
        assert_eq!(run(&set_aside, 4, 3).await, (vec![Some(4)], Ok(())));
        assert_eq!(run(&set_aside, 4, 5).await, (vec![Some(4), Some(16)], Ok(())), "four times as much: it may take more yet");
        assert_eq!(run(&set_aside, 4, 50).await, (vec![Some(4), Some(50)], Ok(())), "what it says, where that is more");
        assert_eq!(run(&set_aside, 4, 100).await, (vec![Some(4), Some(100)], Ok(())));
        assert_eq!(run(&set_aside, 4, 101).await, (vec![Some(4)], Err(101)), "nobody has to wait until it has been refused with everything");
        assert_eq!(run(&set_aside, 200, 1).await, (vec![Some(100)], Ok(())));
        assert_eq!(set_aside.free.available_permits(), 100);
    }

    /// It takes no more than that from others, and waits for its own.
    #[tokio::test]
    async fn work_runs_beside_others_that_leave_it_its_share() {
        let set_aside = SetAside::of(100 * MIB);
        let others = set_aside.share(90 * MIB).await;
        assert_eq!(run(&set_aside, 10, 10).await.1, Ok(()));
        let waits = |first: u64| set_aside.in_shares(first * MIB, Duration::from_millis(50), |_: &()| None, |_| Ok(()));
        assert!(matches!(waits(11).await, Err(NotDone::NoRoom)));
        drop(others);
        assert!(matches!(waits(11).await, Ok(Ok(()))));
    }

    /// An error that no memory helps against ends it, and so does a bug.
    #[tokio::test]
    async fn only_memory_has_the_work_run_again() {
        let set_aside = SetAside::of(100 * MIB);
        let times = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let broken = {
            let times = times.clone();
            move |_| -> Result<(), &str> {
                times.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err("no such file")
            }
        };
        assert_eq!(set_aside.in_shares(MIB, Duration::from_secs(5), |_: &&str| None, broken).await.unwrap(), Err("no such file"));
        assert_eq!(times.load(std::sync::atomic::Ordering::SeqCst), 1);
        let panics = set_aside.in_shares(MIB, Duration::from_secs(5), |_: &()| None, |_| -> Result<(), ()> { panic!("a bug") }).await;
        assert!(matches!(panics, Err(NotDone::Broke(_))));
        assert_eq!(set_aside.free.available_permits(), 100, "its share is free again");
    }

    #[test]
    fn the_least_there_is_holds_one_piece_of_work() {
        for bytes in [0, 1, MIB - 1, u64::MAX] {
            let set_aside = SetAside::of(bytes);
            assert!(set_aside.in_all >= 1 && set_aside.mib(u64::MAX) == set_aside.in_all, "{bytes}");
        }
        assert_eq!((SetAside::of(100 * MIB).mib(0), SetAside::of(100 * MIB).mib(1)), (0, 1));
    }
}
