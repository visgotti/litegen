use super::*;

/// How long the poller waits for a vendor to answer one status check of a
/// row's job. A vendor that takes longer is asked again next tick, and the
/// row's slot goes to the next row meanwhile. A finished job's download is
/// not counted ([`AnswerBudget`]).
pub(crate) const STATUS_ANSWER_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// One vendor call about a row's job, and how long the vendor has to answer
/// it ([`STATUS_ANSWER_BUDGET`]). It is also the call's gate: hand it to the
/// adapter in place of the gate it wraps, which answers for it.
///
/// The budget stops counting once the adapter asks the gate: the vendor has
/// answered that the job finished, and what follows is the download of its
/// files (or the check of their links), which has limits of its own (the
/// delivery slots, the download clients' timeouts). Whether the gate was
/// asked is all that counts, never what it answered. A late image's adapter
/// has no gate: it stops counting once the adapter starts downloading the
/// finished image (`providers::image::fetch_result`, through
/// `providers::noting_result_download`).
pub(crate) struct AnswerBudget<'g> {
    budget: Option<std::time::Duration>,
    gate: &'g dyn crate::providers::FetchGate,
    asked: Arc<std::sync::atomic::AtomicBool>,
}

impl<'g> AnswerBudget<'g> {
    /// The budget of a call that is handed `gate` (through this).
    pub(crate) fn gated(budget: Option<std::time::Duration>, gate: &'g dyn crate::providers::FetchGate) -> Self {
        Self { budget, gate, asked: Arc::new(std::sync::atomic::AtomicBool::new(false)) }
    }

    /// The budget of a call with no gate to ask: it counts to the call's
    /// end, or until the call starts downloading a finished job's result.
    pub(crate) fn whole(budget: Option<std::time::Duration>) -> AnswerBudget<'static> {
        AnswerBudget::gated(budget, &crate::providers::AlwaysFetch)
    }

    /// `call`'s answer, or a retryable timeout once the budget has passed
    /// with the gate unasked and no result's download started (`call` is
    /// dropped, which cancels a request in flight). Once either has
    /// happened, `call` runs to its end. With no budget, `call` takes as
    /// long as it takes.
    pub(crate) async fn answer<T>(
        &self,
        call: impl std::future::Future<Output = Result<T, crate::providers::ProviderError>>,
    ) -> Result<T, crate::providers::ProviderError> {
        let Some(budget) = self.budget else { return call.await };
        let mut call = std::pin::pin!(crate::providers::noting_result_download(self.asked.clone(), call));
        tokio::select! {
            // An answer that is in wins over a budget that ran out with it.
            biased;
            out = &mut call => out,
            () = tokio::time::sleep(budget) => {
                if self.asked.load(std::sync::atomic::Ordering::SeqCst) {
                    call.await
                } else {
                    Err(crate::providers::ProviderError::Timeout { timeout_ms: budget.as_millis() as u64 })
                }
            }
        }
    }
}

#[async_trait::async_trait]
impl<'g> crate::providers::FetchGate for AnswerBudget<'g> {
    async fn ask(&self) -> crate::providers::Fetch {
        // Noted before the gate answers: its wait for a delivery slot is
        // not the vendor's either.
        self.asked.store(true, std::sync::atomic::Ordering::SeqCst);
        self.gate.ask().await
    }
}
