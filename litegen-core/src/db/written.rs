//! What has to be in the database whatever becomes of that meanwhile: the row of a picture that somebody has, of a job that its
//! vendor works on, of a request that is paid for.

use std::future::Future;
use std::time::Duration;

use tokio::time::{sleep, Instant};

use super::is_away;
use crate::management::reservations::{again_after, SETTLE_RETRY_DELAYS};

/// How it stands with a write, for whoever waits for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SoFar {
    /// It is there.
    Stands,
    /// It couldn't be written, or nobody knows whether it was. It is tried again until it is there.
    NotYet,
    /// It can't be written: the database says what is wrong with it.
    Never,
}

/// Have `write` write what has to be there, under an id that nobody else has.
///
/// A write that failed may stand all the same, its answer lost. So it is asked for again until it stands, which a row that is
/// there already says as well, or until the database says what is wrong with it: after each wait of a charge that couldn't be
/// settled ([`again_after`]). Nothing that goes with it may be undone before.
///
/// `told` hears how it stands: as soon as that is decided, or by when the next try would come later than `for_so_long` after the
/// first. `not_yet` hears of the first try that failed for now, and of no other: while the database is away thousands may wait.
pub(crate) async fn until_it_stands<W>(
    for_so_long: Duration,
    told: impl FnOnce(SoFar),
    not_yet: impl FnOnce(&sqlx::Error),
    mut write: impl FnMut() -> W,
) -> Result<(), sqlx::Error>
where
    W: Future<Output = Result<(), sqlx::Error>>,
{
    let (began, mut told, mut not_yet) = (Instant::now(), Some(told), Some(not_yet));
    let mut tell = |so_far| {
        if let Some(told) = told.take() {
            told(so_far);
        }
    };
    for wait in again_after(&SETTLE_RETRY_DELAYS) {
        match write().await {
            Ok(()) => break,
            // By an earlier try, whose answer was lost.
            Err(e) if e.as_database_error().is_some_and(|e| e.is_unique_violation()) => break,
            Err(e) if is_away(&e) => {
                if let Some(not_yet) = not_yet.take() {
                    not_yet(&e);
                }
            }
            Err(e) => {
                tell(SoFar::Never);
                return Err(e);
            }
        }
        if began.elapsed() + wait > for_so_long {
            tell(SoFar::NotYet);
        }
        sleep(wait).await;
    }
    tell(SoFar::Stands);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::db::testing::TestStore;
    use crate::db::{RequestLogStore, SqliteDatabase};

    fn answer_lost() -> sqlx::Error {
        std::io::Error::from(std::io::ErrorKind::ConnectionReset).into()
    }

    /// The answer to the first try is lost. The second finds that it stands, and nothing is there twice.
    #[tokio::test]
    async fn a_write_whose_answer_was_lost_is_found_to_stand() {
        let db = SqliteDatabase::connect("sqlite::memory:").await.unwrap();
        let request =
            crate::db::LoggedRequest { id: "made", model: "m", provider: "p", status: "completed", media_type: "image", cost_usd: 0.1, ..Default::default() };
        let (tries, heard) = (Cell::new(0), RefCell::new(Vec::new()));
        let write = || {
            tries.set(tries.get() + 1);
            let written = db.log(&request);
            let lost = tries.get() == 1;
            async move { written.await.and_then(|()| if lost { Err(answer_lost()) } else { Ok(()) }) }
        };
        until_it_stands(Duration::from_secs(60), |so_far| heard.borrow_mut().push(so_far), |_| {}, write).await.unwrap();
        assert_eq!((tries.get(), heard.into_inner()), (2, vec![SoFar::Stands]));
        assert_eq!(db.get_request_logs(1, 10).await.unwrap().1, 1);
    }

    /// Whoever waits is told by when they said, and once. The write goes on.
    #[tokio::test(start_paused = true)]
    async fn whoever_waits_is_told_in_time() {
        for (for_so_long, fails, then, says, after) in [
            (0, 0, Ok(()), SoFar::Stands, 0),
            (0, 1, Ok(()), SoFar::NotYet, 0),
            (0, 0, Err(()), SoFar::Never, 0),
            (0, 3, Err(()), SoFar::NotYet, 0),
            (30, 3, Ok(()), SoFar::Stands, 7),
            (30, 3, Err(()), SoFar::Never, 7),
            // The next try would come after 1 + 2 + 4 + 8 + 15 + 30 s.
            (30, 9, Ok(()), SoFar::NotYet, 30),
        ] {
            let (tries, warned, began, heard) = (Cell::new(0), Cell::new(0), Instant::now(), RefCell::new(Vec::new()));
            let write = || {
                tries.set(tries.get() + 1);
                let answer = if tries.get() <= fails { Err(sqlx::Error::PoolTimedOut) } else { then.map_err(|()| sqlx::Error::RowNotFound) };
                std::future::ready(answer)
            };
            let tell = |so_far| heard.borrow_mut().push((so_far, began.elapsed().as_secs()));
            let written = until_it_stands(Duration::from_secs(for_so_long), tell, |_| warned.set(warned.get() + 1), write).await;
            // In an hour without a database each of thousands would say it at every try.
            assert_eq!(warned.get(), usize::from(fails > 0), "it is said once that it can't be written yet: {fails} tries");
            assert_eq!(
                (written.is_ok(), tries.get(), heard.into_inner()),
                (then.is_ok(), fails + 1, vec![(says, after)]),
                "{for_so_long} s, {fails} failures, then {then:?}"
            );
        }
    }
}
