use super::*;
use crate::proxy::delivery_lease::DELIVERY_LIMIT;

/// How long the poller waits for a vendor to answer one status check of a
/// row's job. A vendor that takes longer is asked again at the next round, and
/// the row's turn goes to the next row meanwhile. A finished job's download is
/// not counted ([`AnswerBudget`]).
pub(crate) const STATUS_ANSWER_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// How an observer asks a vendor about a job.
pub(crate) struct Asking {
    /// How long the vendor has to answer one check: the poller's
    /// [`STATUS_ANSWER_BUDGET`]. A client's poll waits as long as it takes.
    budget: Option<std::time::Duration>,
    /// The poller's turn at the vendor, given up once the vendor has answered.
    turn: std::sync::Mutex<Option<Turn>>,
}

impl Asking {
    pub(crate) fn by_client() -> Self {
        Self { budget: None, turn: std::sync::Mutex::new(None) }
    }

    pub(crate) fn by_poller(budget: std::time::Duration, turn: Turn) -> Self {
        Self { budget: Some(budget), turn: std::sync::Mutex::new(Some(turn)) }
    }

    /// The vendor has answered that the job finished. What follows is its
    /// delivery, which has slots of its own: another row may ask the vendor.
    pub(crate) fn answered(&self) {
        drop(self.turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
    }
}

/// One vendor call about a row's job, and how long the vendor has to answer
/// it ([`Asking`]). It is also the call's gate: hand it to the adapter in
/// place of the gate it wraps, which answers for it.
///
/// The budget stops counting once the adapter asks the gate: the vendor has
/// answered that the job finished, and what follows is the download of its
/// files (or the check of their links), which has the time a delivery has.
/// Whether the gate was asked is all that counts, never what it answered. A
/// late image's adapter has no gate: it stops counting once the adapter
/// starts downloading the finished image (`providers::image::fetch_result`,
/// through `providers::noting_result_download`).
pub(crate) struct AnswerBudget<'g> {
    asking: &'g Asking,
    gate: &'g dyn crate::providers::FetchGate,
    asked: Arc<std::sync::atomic::AtomicBool>,
}

impl<'g> AnswerBudget<'g> {
    /// The budget of a call that is handed `gate` (through this).
    pub(crate) fn gated(asking: &'g Asking, gate: &'g dyn crate::providers::FetchGate) -> Self {
        Self { asking, gate, asked: Arc::new(std::sync::atomic::AtomicBool::new(false)) }
    }

    /// The budget of a call with no gate to ask: it counts to the call's
    /// end, or until the call starts downloading a finished job's result.
    pub(crate) fn whole(asking: &'g Asking) -> Self {
        AnswerBudget::gated(asking, &crate::providers::AlwaysFetch)
    }

    /// `call`'s answer, or a retryable timeout: once the budget has passed
    /// with the gate unasked and no result's download started, or once a
    /// download has taken as long as a whole delivery may
    /// ([`DELIVERY_LIMIT`]). `call` is dropped then, which cancels a request
    /// in flight.
    pub(crate) async fn answer<T>(
        &self,
        call: impl std::future::Future<Output = Result<T, crate::providers::ProviderError>>,
    ) -> Result<T, crate::providers::ProviderError> {
        let too_long = |limit: std::time::Duration| crate::providers::ProviderError::Timeout { timeout_ms: limit.as_millis() as u64 };
        let mut call = std::pin::pin!(crate::providers::noting_result_download(self.asked.clone(), call));
        if let Some(budget) = self.asking.budget {
            tokio::select! {
                // An answer that is in wins over a budget that ran out with it.
                biased;
                out = &mut call => return out,
                () = tokio::time::sleep(budget) => {
                    if !self.asked.load(std::sync::atomic::Ordering::SeqCst) {
                        return Err(too_long(budget));
                    }
                }
            }
        }
        tokio::time::timeout(DELIVERY_LIMIT, call).await.unwrap_or_else(|_| Err(too_long(DELIVERY_LIMIT)))
    }
}

#[async_trait::async_trait]
impl crate::providers::FetchGate for AnswerBudget<'_> {
    fn spool_dir(&self) -> std::path::PathBuf {
        self.gate.spool_dir()
    }

    async fn ask(&self) -> crate::providers::Fetch {
        // Noted before the gate answers: its wait for a delivery slot is
        // not the vendor's either.
        self.asked.store(true, std::sync::atomic::Ordering::SeqCst);
        self.asking.answered();
        self.gate.ask().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{FetchGate, ProviderError};

    /// What an adapter downloads in its poll, once the vendor has said
    /// the job is finished, has the time a delivery has, and no more.
    #[tokio::test(start_paused = true)]
    async fn a_download_inside_a_poll_ends_with_the_deliverys_time() {
        let asking = Asking::by_client();
        let check = AnswerBudget::whole(&asking);
        let started = tokio::time::Instant::now();
        let never_ends = async {
            check.ask().await;
            std::future::pending::<Result<(), ProviderError>>().await
        };
        let cut = check.answer(never_ends).await;
        assert!(matches!(cut, Err(ProviderError::Timeout { .. })), "{cut:?}");
        assert_eq!(started.elapsed(), DELIVERY_LIMIT);
    }
}
