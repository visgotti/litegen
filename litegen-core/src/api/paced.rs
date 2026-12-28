//! Sending a large answer that holds something while it is sent: a conversion
//! slot, or room in memory. It goes no slower than [`limit_for`] says, so
//! whoever reads it slowly, or not at all, can't keep what it holds.

use axum::body::Body;
use std::time::Duration;

/// How long any answer has, however small.
const GRACE: Duration = Duration::from_secs(120);

/// The slowest average a large one is sent at, once the grace is over.
const MIN_BYTES_PER_SEC: usize = 1024 * 1024;

/// It goes to the connection in pieces of this size, each a copy: a stalled
/// connection then holds a piece or two, never the whole.
pub(crate) const CHUNK: usize = 64 * 1024;

/// How long the caller has to take an answer of `len` bytes.
pub(crate) fn limit_for(len: usize) -> Duration {
    GRACE + Duration::from_secs((len / MIN_BYTES_PER_SEC) as u64)
}

/// `answer` as it comes, keeping `held` until its reader has taken the last of
/// it. Each piece of it, which may be a whole file, is handed on a [`CHUNK`] at
/// a time and has [`limit_for`] its length to be taken in. Past that the rest is
/// let go, and `held` with it: the reader sees a failed transfer. One that hangs
/// up ends the answer, as it would have without this.
pub(crate) fn as_it_comes<T: Send + 'static>(answer: Body, held: T) -> Body {
    use futures::StreamExt as _;
    // `None` says that this was all.
    let (tx, rx) = tokio::sync::mpsc::channel::<Option<Result<bytes::Bytes, axum::Error>>>(1);
    tokio::spawn(async move {
        let mut pieces = answer.into_data_stream();
        let mut last = 0;
        loop {
            let piece = tokio::select! {
                piece = pieces.next() => piece,
                () = tx.closed() => break,
            };
            let Some(piece) = piece else {
                let all_read = async {
                    let _ = tx.send(None).await;
                    tx.closed().await;
                };
                let _ = tokio::time::timeout(limit_for(last), all_read).await;
                break;
            };
            last = piece.as_ref().map_or(0, bytes::Bytes::len);
            let taking = async {
                match piece {
                    Ok(piece) => {
                        for chunk in piece.chunks(CHUNK) {
                            tx.send(Some(Ok(bytes::Bytes::copy_from_slice(chunk)))).await?;
                        }
                        Ok(())
                    }
                    broken => tx.send(Some(broken)).await,
                }
            };
            match tokio::time::timeout(limit_for(last), taking).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => break, // the body was dropped: the client went away
                Err(_) => {
                    tracing::warn!(bytes = last, limit_s = limit_for(last).as_secs(), "an answer was not taken in time; transfer dropped");
                    break;
                }
            }
        }
        drop((pieces, held));
    });
    let pieces = futures::stream::unfold(Some(rx), |reading| async move {
        let mut rx = reading?;
        match rx.recv().await {
            Some(piece) => Some((piece?, Some(rx))),
            // Let go before its end.
            None => Some((Err(axum::Error::new(late_error())), None)),
        }
    });
    Body::from_stream(pieces)
}

fn late_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, "the answer was not taken in time")
}

/// `file` as a response body that keeps `held` until the connection has taken
/// the last byte, or the client hangs up.
///
/// A task owns the two, and hands the file to the body a [`CHUNK`] at a time
/// through a one-slot channel, so the connection's own flow control paces it.
/// When `limit` passes first, the task drops the unsent rest and `held` at
/// once, whether or not the connection is still polling the body, and the body
/// then ends with an error. With the `Content-Length` its caller sets, the
/// client sees a failed transfer, never a short file.
pub(crate) fn body<T: Send + 'static>(file: Vec<u8>, held: T, limit: Duration) -> Body {
    let total = file.len();
    let (tx, rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(1);
    tokio::spawn(async move {
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        let mut expired = false;
        for chunk in file.chunks(CHUNK) {
            tokio::select! {
                sent = tx.send(bytes::Bytes::copy_from_slice(chunk)) => {
                    if sent.is_err() {
                        break; // the body was dropped: the client went away
                    }
                }
                () = &mut deadline => {
                    expired = true;
                    break;
                }
            }
        }
        drop(file);
        if expired {
            tracing::warn!(bytes = total, limit_s = limit.as_secs(), "an answer was not taken in time; transfer dropped");
        } else {
            // Every piece is queued: what it holds is held until the body is
            // done with them, or the deadline.
            tokio::select! {
                () = tx.closed() => {}
                () = &mut deadline => {}
            }
        }
        drop(held);
    });
    whole(rx, total)
}

/// The body made of what `pieces` brings, `total` bytes in all: with fewer it
/// ends in an error, and its client sees a failed transfer. It ends at its last
/// byte, without waiting for the channel to close, whose other end may wait for
/// this body to be dropped.
pub(crate) fn whole(pieces: tokio::sync::mpsc::Receiver<bytes::Bytes>, total: usize) -> Body {
    let pieces = futures::stream::unfold((pieces, 0usize), move |(mut pieces, sent)| async move {
        if sent == total {
            return None;
        }
        match pieces.recv().await {
            Some(piece) => {
                let n = piece.len();
                Some((Ok(piece), (pieces, sent + n)))
            }
            None if sent < total => Some((Err(late_error()), (pieces, total))),
            None => None,
        }
    });
    Body::from_stream(pieces)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt as _;
    use std::sync::Arc;

    fn pieces(sizes: &[usize]) -> Body {
        let sent: Vec<_> = sizes.iter().map(|len| Ok::<_, std::io::Error>(bytes::Bytes::from(vec![7u8; *len]))).collect();
        Body::from_stream(futures::stream::iter(sent))
    }

    /// An answer in several pieces, small ones and a file, arrives whole. What
    /// it holds goes once that has been read, and not before.
    #[tokio::test(start_paused = true)]
    async fn an_answer_that_comes_in_pieces_holds_on_until_it_is_read() {
        let began = tokio::time::Instant::now();
        let held = Arc::new(());
        let sizes = [10, 3 * CHUNK + 5, 20];
        let mut body = as_it_comes(pieces(&sizes), held.clone()).into_data_stream();
        let mut read = body.next().await.unwrap().unwrap().len();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(Arc::strong_count(&held), 2, "most of it is still to come");
        while let Some(piece) = body.next().await {
            read += piece.unwrap().len();
        }
        assert_eq!(read, sizes.iter().sum::<usize>());
        tokio::time::timeout(Duration::from_secs(5), async {
            while Arc::strong_count(&held) > 1 {
                tokio::time::sleep(Duration::from_millis(5)).await
            }
        })
        .await
        .expect("it is let go");
        assert!(began.elapsed() < Duration::from_secs(1), "a reader is told at once that this was all: {:?}", began.elapsed());
    }

    /// A reader that stops reading keeps nothing past its time, and is told the
    /// transfer failed; one that hangs up keeps nothing at all.
    #[tokio::test(start_paused = true)]
    async fn an_answer_nobody_takes_is_let_go() {
        let held = Arc::new(());
        let mut stalled = as_it_comes(pieces(&[3 * CHUNK]), held.clone()).into_data_stream();
        assert!(stalled.next().await.unwrap().is_ok());
        tokio::time::sleep(limit_for(3 * CHUNK) + Duration::from_secs(1)).await;
        assert_eq!(Arc::strong_count(&held), 1);
        let rest: Vec<_> = stalled.collect().await;
        assert!(rest.last().is_some_and(Result::is_err), "{rest:?}");

        let gone = as_it_comes(Body::from_stream(futures::stream::pending::<Result<bytes::Bytes, std::io::Error>>()), held.clone());
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(Arc::strong_count(&held), 2);
        drop(gone);
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(Arc::strong_count(&held), 1);
    }
}
