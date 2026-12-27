//! Slots shared out among owners, so that no one of them takes them all.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Slots that several owners share: at most `all` of them are taken at once,
/// and at most `each` by one owner. Who finds none free waits in line, first
/// for one of its owner's, then for one of all. So an owner whose work is
/// slow holds its own share and no more, and its queue is in nobody else's
/// way.
pub struct Shares {
    all: Arc<Semaphore>,
    each: usize,
    /// The slots of every owner that has one taken, or waits for one.
    owners: Mutex<HashMap<String, Weak<Semaphore>>>,
}

/// One slot of [`Shares`], free again once it is dropped.
#[derive(Debug)]
pub struct Share {
    _of_its_owner: OwnedSemaphorePermit,
    _of_all: OwnedSemaphorePermit,
}

const NEVER_CLOSED: &str = "these semaphores are never closed";

impl Shares {
    /// `all` slots, at most `each` of them for one owner (at least one).
    pub fn new(all: usize, each: usize) -> Self {
        Self { all: Arc::new(Semaphore::new(all.max(1))), each: each.max(1), owners: Mutex::default() }
    }

    /// A slot for `owner`, as soon as one is free for it.
    pub async fn take(&self, owner: &str) -> Share {
        let of_its_owner = self.slots_of(owner).acquire_owned().await.expect(NEVER_CLOSED);
        let of_all = self.all.clone().acquire_owned().await.expect(NEVER_CLOSED);
        Share { _of_its_owner: of_its_owner, _of_all: of_all }
    }

    /// How many slots nobody has taken.
    pub fn free(&self) -> usize {
        self.all.available_permits()
    }

    fn slots_of(&self, owner: &str) -> Arc<Semaphore> {
        let mut owners = self.owners.lock().unwrap_or_else(PoisonError::into_inner);
        // A slot taken and a wait for one both hold their owner's semaphore:
        // one that nobody holds has every slot free, as a new one has.
        owners.retain(|_, slots| slots.strong_count() > 0);
        if let Some(slots) = owners.get(owner).and_then(Weak::upgrade) {
            return slots;
        }
        let slots = Arc::new(Semaphore::new(self.each));
        owners.insert(owner.to_string(), Arc::downgrade(&slots));
        slots
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    async fn soon(shares: &Shares, owner: &str) -> Option<Share> {
        tokio::time::timeout(Duration::from_millis(50), shares.take(owner)).await.ok()
    }

    #[tokio::test]
    async fn an_owner_takes_its_share_and_leaves_the_rest() {
        let shares = Shares::new(4, 3);
        let mut a = Vec::new();
        for _ in 0..3 {
            a.push(soon(&shares, "a").await.expect("within its share"));
        }
        assert!(soon(&shares, "a").await.is_none(), "a has its share");
        let b = soon(&shares, "b").await.expect("the slot a can't take is b's");
        assert_eq!(shares.free(), 0);
        assert!(soon(&shares, "c").await.is_none(), "all four are taken");
        drop(b);
        assert!(soon(&shares, "c").await.is_some());
        a.pop();
        assert!(soon(&shares, "a").await.is_some(), "a slot given back is there to take again");
    }

    /// An owner's long queue waits for its own slots, not at the head of the
    /// line for the others': whoever comes later goes first.
    #[tokio::test]
    async fn an_owners_queue_is_in_nobody_elses_way() {
        let shares = Arc::new(Shares::new(2, 1));
        let held = shares.take("a").await;
        let waiting: Vec<_> = (0..5)
            .map(|_| {
                let shares = shares.clone();
                tokio::spawn(async move { shares.take("a").await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(soon(&shares, "b").await.is_some(), "b waited behind a's queue");
        for one in &waiting {
            one.abort();
        }
        for one in waiting {
            let _ = one.await;
        }
        drop(held);
        assert!(soon(&shares, "a").await.is_some());
        assert_eq!((shares.free(), shares.owners.lock().unwrap().len()), (2, 1), "nothing is left taken, nor kept for owners long gone");
    }
}
